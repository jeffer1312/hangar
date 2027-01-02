//! Quem roda o comando na executora: um processo fora do servidor, que morre sozinho quando a origem some.
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use hangar_machine_move::git::{ALTERED, GitError};
use hangar_machine_move::{archive, git_copy};

use crate::copies::{self, Copy, DISK_TO_GO_ON, DISK_TO_START, Room};
use crate::eligible::{self, Stay, Tool};
use crate::history::{command_key, filtered};
use crate::manifest;
use crate::mirror::Mirror;
use crate::output::{Channel, Log};
use crate::packages::{self, Want};
use crate::paths::replace_root;
use crate::protocol::{FailReason, Measured, RunRequest, RunState, Status};
use crate::runs::{Order, Run};
use crate::turn::{self, Place};
use crate::written::Before;
use crate::{role, verdict};

const TICK: Duration = Duration::from_millis(100);
const DISK_EVERY: Duration = Duration::from_secs(10);
const MEMORY_EVERY: Duration = Duration::from_millis(500);
/// Conferir a vez lê a memória e a fila inteira, sob a trava de todos.
const TURN_EVERY: Duration = Duration::from_millis(500);
/// Depois disto o disco está preso, e esperar mais não o solta.
const SYNC_LIMIT: Duration = Duration::from_secs(30);
/// Depois disto sem a vez, a origem roda em casa: ela pode já estar livre.
const WAIT_LIMIT: Duration = Duration::from_secs(5 * 60);
const BUSY: &str = "outro comando não terminou a tempo";
/// A saída do `cargo-pinned` quando a vez não chega no prazo.
const PINNED_BUSY: i32 = 75;
/// O supervisor assume em milissegundos; passou disto, o systemd não o abriu.
const START_LIMIT: Duration = Duration::from_secs(15);

/// Cor, limpeza de linha e link do terminal.
static CONTROLS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"\x1b\[[0-?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)").expect("expressão fixa")
});

/// A linha como se lê na tela: sem os controles, e só o que ficou depois da barra de progresso.
fn plain(line: &str) -> String {
    let line = CONTROLS.replace_all(line.trim_end(), "");
    line.rsplit('\r').next().unwrap_or_default().trim_start().to_owned()
}

/// O que vem do ambiente desta máquina: o do servidor traz credencial, que o comando não pode ver.
const INHERITED: [&str; 12] = ["HOME", "USER", "LOGNAME", "SHELL", "TMPDIR", "TZ", "XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS",
    "SSH_AUTH_SOCK", "CARGO_HOME", "RUSTUP_HOME", "HANGAR_BUILD_LOCK"];

fn supervisor_unit(id: &str) -> String { format!("hangar-remote-sup-{id}.scope") }
fn command_unit(id: &str) -> String { format!("hangar-remote-run-{id}.scope") }

/// Abre o supervisor no próprio escopo do systemd. Erro: sem isso, reiniciar o servidor mataria o comando.
pub fn launch(server: &Path, home: &Path, run: &Run, id: &str) -> io::Result<()> {
    let log = File::create(run.dir().join("supervisor.log"))?;
    let mut child = Command::new("systemd-run").args(["--user", "--scope", "--collect", "--quiet"])
        .arg(format!("--unit={}", supervisor_unit(id))).arg("--").arg(server).arg("remote-run-supervise").arg(home).arg(run.dir())
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(log).spawn()?;
    let started = Instant::now();
    while !run.started() {
        if child.try_wait()?.is_some() || started.elapsed() > START_LIMIT {
            let _ = child.kill();
            let _ = child.wait();
            let said = fs::read_to_string(run.dir().join("supervisor.log")).unwrap_or_default();
            return Err(io::Error::other(format!("o systemd do usuário não abriu a execução: {}", said.trim())));
        }
        thread::sleep(Duration::from_millis(50));
    }
    // Só recolhe o processo; quem diz o fim é o status.
    thread::spawn(move || child.wait());
    Ok(())
}

struct Stop(FailReason, String);

impl From<io::Error> for Stop {
    fn from(error: io::Error) -> Self {
        let reason = if error.kind() == io::ErrorKind::StorageFull { FailReason::NoDisk } else { FailReason::Prepare };
        Self(reason, error.to_string())
    }
}

fn git_stop(reason: FailReason) -> impl Fn(GitError) -> Stop { move |error| Stop(reason, error.detail) }

pub fn supervise(home: &Path, run: &Run) -> io::Result<()> {
    let Some(_alive) = run.supervise()? else { return Ok(()) };
    let status = Status { state: RunState::Preparing, copy: String::new(), installed: Vec::new(), measured: Some(Measured::default()), wrote: None };
    run.set_status(&status)?;
    let mut work = Work { home, run, order: run.order()?, status, used: None, waited: Duration::ZERO };
    let end = match work.go() {
        Ok(code) => RunState::Exited { code },
        Err(Stop(reason, detail)) => RunState::Failed { reason, detail },
    };
    // O fim antes da limpeza: a parte que chegasse entre os dois ficaria no disco.
    let ended = work.enter(end);
    let _ = fs::remove_file(run.bundle());
    for folder in [run.parts(), run.arrived()] { let _ = hangar_core::fs::remove_tree(&folder); }
    ended?;
    // Depois do resultado: medir e apagar um `target` demora, e a origem não espera por isso.
    if let Some(Err(error)) = work.used.as_deref().map(copies::note_size) { eprintln!("o tamanho da cópia não foi anotado: {error}"); }
    copies::sweep(home, SystemTime::now());
    Ok(())
}

struct Work<'a> {
    home: &'a Path,
    run: &'a Run,
    order: Order,
    status: Status,
    /// A pasta da cópia que o comando usou.
    used: Option<PathBuf>,
    /// Toda a espera até aqui, mesmo a que não serve de medida para a origem.
    waited: Duration,
}

/// Como o comando divide a máquina com os outros.
struct Sharing {
    place: Place,
    /// Onde guardar a memória que ele usou e quanto durou. `None`: o script da cópia é de antes disto e abre outro escopo, fora da medida.
    key: Option<String>,
    /// A trava só deste trabalho que o `cargo-pinned` segura enquanto compila: solta, a vez da máquina também sai.
    script_turn: Option<PathBuf>,
    env: Vec<(&'static str, OsString)>,
}

impl Work<'_> {
    fn enter(&mut self, state: RunState) -> io::Result<()> {
        self.status.state = state;
        self.run.set_status(&self.status)
    }

    fn keep_going(&self) -> Result<(), Stop> {
        match self.run.stop_reason(crate::uptime()) {
            Some(reason) => Err(Stop(reason, String::new())),
            None => Ok(()),
        }
    }

    fn wait_for<T>(&self, mut ready: impl FnMut() -> io::Result<Option<T>>) -> Result<T, Stop> {
        loop {
            self.keep_going()?;
            if let Some(value) = ready()? { return Ok(value); }
            thread::sleep(TICK);
        }
    }

    /// A vez de usar algo que outro comando segura.
    fn turn_for<T>(&mut self, mut ready: impl FnMut() -> io::Result<Option<T>>) -> Result<T, Stop> {
        self.enter(RunState::Waiting)?;
        let (since, limit) = (Instant::now(), self.patience());
        let mut asked: Option<Instant> = None;
        let turn = self.wait_for(|| {
            if asked.is_some_and(|at| at.elapsed() < TURN_EVERY) { return Ok(None); }
            let turn = ready()?;
            asked = Some(Instant::now());
            Ok(match turn {
                Some(value) => Some(Ok(value)),
                None => (since.elapsed() > limit).then(|| Err(Stop(FailReason::Busy, BUSY.into()))),
            })
        });
        let waited = since.elapsed();
        self.waited += waited;
        if let Some(measured) = &mut self.status.measured {
            // Sem a pasta da cópia ainda, a espera foi por ela.
            *(if self.status.copy.is_empty() { &mut measured.copy_wait } else { &mut measured.turn_wait }) += waited.as_secs_f64();
        }
        turn?
    }

    /// O que resta do que a origem aceitou esperar: ela escolheu esta máquina contando com isso.
    fn patience(&self) -> Duration {
        let Some(promised) = self.order.request.max_wait_secs else { return WAIT_LIMIT };
        Duration::from_secs(promised.into()).saturating_sub(self.waited)
    }

    fn go(&mut self) -> Result<i32, Stop> {
        let request = self.order.request.clone();
        let tool = eligible::portable(&request.argv).map_err(|stay| Stop(FailReason::Prepare, stay.to_string()))?;
        let home = self.home;
        let key = command_key(&request, tool);
        let by_files = self.order.source.is_none();
        let copy = self.turn_for(|| copies::take(home, &request, by_files, || hangar_status::host::free_bytes(home)))?;
        self.enter(RunState::Preparing)?;
        self.used = Some(copy.folder.clone());
        if let Some(last) = copy.begin(&command_unit(&request.id), &request)? { systemctl(&["stop", &last]); }
        self.make_room(&copy)?;
        match self.order.source.clone() {
            Some(source) => self.fill(&copy, &source)?,
            None => self.fill_by_files(&copy)?,
        }
        if let Some(measured) = &mut self.status.measured { (measured.cold, measured.empty) = (copy.cold(&key), copy.empty()); }

        let folder = fs::canonicalize(&copy.folder)?;
        self.status.copy = folder.to_string_lossy().into_owned();
        let cwd = fs::canonicalize(folder.join(&request.cwd_rel))?;
        let inside = |path: &Path| if path.starts_with(&folder) { Ok(()) } else { Err(Stop(FailReason::Prepare, "o comando sai da cópia".into())) };
        inside(&cwd)?;
        let script = if tool == Tool::Pinned { Some(fs::canonicalize(cwd.join(&request.argv[0]))?) } else { None };
        if let Some(script) = &script { inside(script)?; }
        let path = eligible::cargo_path(self.home);
        let here = eligible::cargo_version(eligible::toolchain_arg(&request.argv), &tool.folder(&folder, &cwd), &path, true).map_err(|error| Stop(FailReason::NoTool, error.to_string()))?;
        if here != request.toolchain { return Err(Stop(FailReason::NoTool, format!("esta máquina tem {here}; a origem, {}", request.toolchain))); }
        // A cópia chega limpa: dentro dela só há a configuração que veio com o código.
        let cargo_home = eligible::cargo_home(self.home);
        if let Some(Stay::OutsideConfig(path)) = eligible::outside_config(&cargo_home, &folder, &cwd, |_| false) {
            return Err(Stop(FailReason::NoTool, format!("{path}, desta máquina, muda o resultado")));
        }

        let mut sharing = self.share(&request, tool, script.as_deref(), &folder, copy.cold(&key), SystemTime::now())?;
        // O script de antes espera a vez por conta própria.
        if sharing.key.is_none() { self.status.measured = None; }
        if eligible::shares_build_folder(&cargo_home, &folder) {
            // Na raiz da cópia, e não na pasta padrão do projeto: nela o `cargo-pinned` desliga o cache dele.
            for name in ["CARGO_TARGET_DIR", "CARGO_BUILD_BUILD_DIR"] { sharing.env.push((name, folder.join("target").into())); }
        }
        // Sem o `.git` da cópia, o git subiria até um repositório desta máquina que não é o do projeto.
        if let Some(above) = folder.parent().filter(|_| by_files) { sharing.env.push(("GIT_CEILING_DIRECTORIES", above.into())); }
        self.turn_for(|| sharing.place.enter(crate::uptime()))?;
        self.enter(RunState::Running)?;
        self.attempts(&copy, &request, tool, &cwd, &path, &sharing)
    }

    /// Entra na fila da memória. O `cargo-pinned` que não segue o chamador vai como um comando grande e pega a vez da
    /// máquina sozinho, com o prazo de `HANGAR_BUILD_WAIT`. Numa cópia onde ele nunca compilou inteiro (`cold`), todo comando é grande.
    fn share(&self, request: &RunRequest, tool: Tool, script: Option<&Path>, folder: &Path, cold: bool, now: SystemTime) -> Result<Sharing, Stop> {
        let machine = turn::machine_lock();
        let place = |need, takes, holds| Place::new(self.home, &request.id, machine.clone(), need, takes, holds, crate::uptime());
        if script.is_some_and(|script| !eligible::follows_caller(script, folder)) {
            return Ok(Sharing { place: place(None, None, false)?, key: None, script_turn: None, env: Vec::new() });
        }
        let key = command_key(request, tool);
        let (need, takes) = if cold { (None, None) } else { (turn::needed(self.home, &key, now)?, turn::usual_secs(self.home, &key, now)?) };
        let place = place(need, takes, true)?;
        let script_turn = script.map(|_| self.run.dir().join("build.lock"));
        let env = script_turn.iter().flat_map(|own| {
            let mut server = machine.clone().into_os_string();
            server.push(".server");
            [("HANGAR_BUILD_SCOPED", "1".into()), ("HANGAR_BUILD_LOCK", own.into()), ("HANGAR_BUILD_SERVER_LOCK", server)]
        }).collect();
        Ok(Sharing { place, key: Some(key), script_turn, env })
    }

    /// Falta de disco apaga os pacotes baixados, depois as outras cópias livres, uma por vez, e só por último a própria.
    fn make_room(&self, copy: &Copy) -> Result<(), Stop> {
        let free = || hangar_status::host::free_bytes(self.home).unwrap_or(u64::MAX);
        let (ready, wanted) = (copy.folder.exists(), copy.disk_needed());
        let mut last = None;
        loop {
            let step = copies::next_room(last, ready, wanted, free());
            match step {
                Room::Fits => return Ok(()),
                Room::Full => return Err(Stop(FailReason::NoDisk, format!("menos de {} GB livres", DISK_TO_START >> 30))),
                Room::Packages => if role::load(self.home)?.role.installs() { packages::clean(); },
                // Quem foi cancelado não apaga mais nada.
                Room::Others => { copies::evict(self.home, || self.flush().is_err() || free() >= wanted); }
                Room::Own => copy.discard()?,
            }
            self.flush()?;
            last = Some(step);
        }
    }

    /// Grava o que está pendente no disco: o btrfs só mostra livre o que foi apagado depois disso, e sairiam cópias a mais.
    /// Vencido o prazo, segue sem recolher o processo: preso no disco, ele não morre.
    fn flush(&self) -> Result<(), Stop> {
        let Ok(mut sync) = Command::new("sync").arg("-f").arg(self.home).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return Ok(()) };
        let since = Instant::now();
        self.wait_for(|| Ok((sync.try_wait()?.is_some() || since.elapsed() > SYNC_LIMIT).then_some(())))
    }

    /// Deixa a cópia igual à lista de arquivos da origem.
    fn fill_by_files(&mut self, copy: &Copy) -> Result<(), Stop> {
        if !copy.folder.exists() { copy.set_cold()?; }
        self.enter(RunState::AwaitingList)?;
        let files = self.wait_for(|| self.run.list())?;
        self.enter(RunState::Preparing)?;
        manifest::check(&files).map_err(|why| Stop(FailReason::Prepare, why))?;
        // O que falha no disco da cópia é defeito dela, e a próxima vez cria outra.
        let broken = |error: io::Error| match copy.discard() { Ok(()) => Stop::from(error), Err(error) => Stop::from(error) };
        let mirror = Mirror::begin(copy, &files, SystemTime::now()).map_err(broken)?;
        let arrived = self.run.arrived();
        if !mirror.missing.is_empty() {
            self.enter(RunState::AwaitingFiles { missing: mirror.missing.clone() })?;
            let sent = self.wait_for(|| self.run.sent())?;
            self.enter(RunState::Preparing)?;
            let transfer = |why: String| Stop(FailReason::Transfer, why);
            archive::unpack_parts(&self.run.parts(), sent.parts, &sent.sha256, &arrived).map_err(|error| transfer(error.to_string()))?;
            mirror.arrived(&arrived).map_err(transfer)?;
        }
        mirror.finish(&arrived, SystemTime::now()).map_err(broken)
    }

    /// Deixa a cópia igual ao checkout da origem, pelo pacote do git.
    fn fill(&mut self, copy: &Copy, source: &Path) -> Result<(), Stop> {
        let folder = copy.folder.as_path();
        copy.set_source(source)?;
        if !folder.join(".git").exists() || git_copy::refresh(source, folder).is_err() {
            copy.set_cold()?;
            if folder.exists() { hangar_core::fs::remove_tree(folder)?; }
            git_copy::create(source, folder).map_err(git_stop(FailReason::Prepare))?;
        }
        let have = git_copy::tips(folder).map_err(git_stop(FailReason::Prepare))?;
        self.enter(RunState::AwaitingPackage { have })?;
        let package = self.wait_for(|| self.run.package())?;
        self.enter(RunState::Preparing)?;
        // Dos ignorados, só o compilado: um arquivo que um teste gerou aqui faria passar o que na origem falha.
        if let Err(error) = git_copy::apply(folder, &self.run.bundle(), &package.manifest, &package.disk, &["target"]) {
            if error.code == ALTERED { return Err(git_stop(FailReason::Prepare)(error)); }
            // O pacote chegou conferido: o defeito é da cópia, e a próxima vez cria outra.
            copy.discard()?;
            return Err(git_stop(FailReason::Transfer)(error));
        }
        Ok(())
    }

    fn attempts(&mut self, copy: &Copy, request: &RunRequest, tool: Tool, cwd: &Path, path: &std::ffi::OsStr, sharing: &Sharing) -> Result<i32, Stop> {
        let log = Log::create(&self.run.output())?;
        let folder = self.status.copy.clone();
        let here = std::env::vars_os().filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)));
        let env = environment(here, &request.env, &request.checkout, &folder);
        let argv: Vec<String> = request.argv.iter().map(|arg| moved(arg, &request.checkout, &folder)).collect();
        // O `cargo metadata` só diz a pasta certa com o ambiente do comando.
        let set_env = |command: &mut Command| {
            command.env_clear().envs(env.iter().map(|(name, value)| (name, value))).env("PATH", path).envs(sharing.env.iter().map(|(name, value)| (name, value)));
        };
        let mut metadata = eligible::metadata_command(&argv, &tool.folder(Path::new(&folder), cwd));
        set_env(&mut metadata);
        let files = if self.order.source.is_none() { self.run.list()? } else { None };
        let before = known(build_folders(metadata, Path::new(&folder), tool).and_then(|skip| Before::take(copy, files, skip)));
        let mut repeated = false;
        loop {
            let ceiling = if sharing.script_turn.is_some() { Some(sharing.place.ceiling()?) } else { None };
            let mut command = scoped(&request.id, &argv, ceiling);
            set_env(&mut command);
            command.current_dir(cwd).env("HANGAR_BUILD_WAIT", self.patience().as_secs().to_string());
            let (code, seen) = self.execute(command, &log, tool, sharing)?;
            // O teste vermelho também compilou tudo.
            if (code == 0 || (seen.tested && !seen.stale)) && let Err(error) = copy.set_warm(&command_key(request, tool)) {
                eprintln!("a cópia continua contando como nova para este comando: {error}");
            }
            if code == 0 {
                self.status.wrote = before.as_ref().and_then(|before| known(before.written()));
                return Ok(code);
            }
            if tool == Tool::Pinned && code == PINNED_BUSY { return Err(Stop(FailReason::Busy, BUSY.into())); }
            if !repeated && role::load(self.home)?.role.installs() {
                repeated = true;
                let toolchain = eligible::toolchain_arg(&argv).map(|arg| &arg[1..]);
                let installed = packages::install(&seen.wants, toolchain, &tool.folder(Path::new(&folder), cwd), path, || self.keep_going().is_ok());
                self.keep_going()?;
                if !installed.is_empty() {
                    log.write(Channel::Err, format!("hangar: faltava {} nesta máquina; instalado, rodando de novo\n", installed.join(", ")).as_bytes())?;
                    self.status.installed.extend(installed);
                    // O script compila de novo desde o começo, e a vez pode ter saído com a compilação que falhou.
                    if sharing.script_turn.is_some() && sharing.place.large() { self.turn_for(|| sharing.place.take_turn())?; }
                    self.enter(RunState::Running)?;
                    continue;
                }
            }
            // O compilado não combina com os fontes: a próxima vez começa de uma cópia nova.
            if seen.stale { copy.discard()?; }
            return match seen.lacks {
                Some(line) => Err(Stop(FailReason::NoTool, line)),
                None => Ok(code),
            };
        }
    }

    /// A vez da máquina sai quando o cargo diz que compilou: os testes não seguram quem quer compilar. Com o `cargo-pinned`,
    /// que chama o cargo mais de uma vez, quem diz é a trava dele.
    fn execute(&self, mut command: Command, log: &Log, tool: Tool, sharing: &Sharing) -> Result<(i32, Seen), Stop> {
        let unit = command_unit(&self.order.request.id);
        let began = Instant::now();
        let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        let (out, err) = (child.stdout.take(), child.stderr.take());
        let docs_only = self.order.request.argv.iter().take_while(|arg| *arg != "--").any(|arg| arg == "--doc");
        let seen = Mutex::new(Seen { doctests: docs_only, ..Seen::default() });
        let place = &sharing.place;
        let by_line = tool == Tool::Cargo && place.holds_turn();
        let note = |line: &str| {
            let line = &*plain(line);
            let mut seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
            // Com `-q` o cargo não diz que terminou: o começo dos testes conta, menos o dos doctests, que vem antes de compilar.
            let testing = !seen.doctests && tests_begin(line);
            seen.tested |= testing;
            if by_line && (line.starts_with("Finished `") || testing) { place.release_turn(); }
            // Os doctests compilam no fim: a vez volta se estiver livre, sem esperar, porque o cargo já começou.
            if by_line && line.starts_with("Doc-tests ") {
                seen.doctests = true;
                if let Err(error) = place.take_turn() { eprintln!("os doctests compilam sem a vez: {error}"); }
            }
            seen.note(line);
        };
        let mut peak = None;
        let (ended, copied) = thread::scope(|scope| {
            let readers = [
                scope.spawn(|| copy_all(log, Channel::Out, out, note)),
                scope.spawn(|| copy_all(log, Channel::Err, err, note)),
            ];
            let ended = self.watch(&mut child, &unit, sharing, &mut peak);
            // Um processo que o comando deixou para trás seguraria a saída aberta.
            systemctl(&["stop", &unit]);
            if ended.is_err() { let _ = child.kill(); let _ = child.wait(); }
            let copied: io::Result<()> = readers.into_iter().try_for_each(|reader| reader.join().unwrap_or_else(|_| Err(io::Error::other("a leitura da saída caiu"))));
            (ended, copied)
        });
        let out_of_memory = systemctl(&["show", "-p", "Result", "--value", &unit]).is_some_and(|result| result.trim() == "oom-kill");
        systemctl(&["reset-failed", &unit]);
        if let (Some(key), Some(peak)) = (&sharing.key, peak) {
            let green = ended.as_ref().is_ok_and(|status| status.success());
            let whole = (!filtered(&self.order.request.argv)).then(|| began.elapsed().as_secs_f64());
            if let Err(error) = turn::learn(self.home, key, peak, whole, green, SystemTime::now()) { eprintln!("a memória usada não foi anotada: {error}"); }
        }
        let status = ended?;
        copied?;
        if out_of_memory && !status.success() { return Err(Stop(FailReason::Memory, String::new())); }
        Ok((crate::exit_code(status), seen.into_inner().unwrap_or_else(PoisonError::into_inner)))
    }

    /// `peak`: o maior uso de memória visto. Uma leitura que não sai não conta como zero.
    fn watch(&self, child: &mut Child, unit: &str, sharing: &Sharing, peak: &mut Option<u64>) -> Result<std::process::ExitStatus, Stop> {
        let (mut disk_at, mut memory_at) = (Instant::now(), Instant::now());
        let mut cgroup = None;
        let mut compiling = false;
        loop {
            if let Some(status) = child.try_wait()? { return Ok(status); }
            self.keep_going()?;
            if let Some(own) = sharing.script_turn.as_deref().filter(|_| sharing.place.holds_turn()) {
                if compiled(&mut compiling, crate::try_lock(own)?.is_none()) { sharing.place.release_turn(); }
            }
            if sharing.key.is_some() && memory_at.elapsed() > MEMORY_EVERY {
                memory_at = Instant::now();
                if cgroup.is_none() {
                    cgroup = control_group(unit);
                    if let Some(cgroup) = &cgroup { sharing.place.runs_in(cgroup); }
                }
                *peak = (*peak).max(cgroup.as_deref().and_then(turn::used_in));
            }
            if disk_at.elapsed() > DISK_EVERY {
                disk_at = Instant::now();
                if hangar_status::host::free_bytes(self.home).is_some_and(|free| free < DISK_TO_GO_ON) {
                    return Err(Stop(FailReason::NoDisk, "o disco encheu durante o comando".into()));
                }
            }
            thread::sleep(TICK);
        }
    }
}

/// Sem saber o que o comando gravou, ele segue, e a origem decide o que vale o verde dele.
fn known<T>(read: io::Result<T>) -> Option<T> { read.inspect_err(|error| eprintln!("não se sabe o que o comando grava: {error}")).ok() }

/// Onde o comando compila, relativo à cópia: onde o cargo diz e, com o `cargo-pinned`, também onde ele publica.
fn build_folders(mut metadata: Command, folder: &Path, tool: Tool) -> io::Result<Vec<PathBuf>> {
    // O que o cargo reclama vai para o registro do supervisor.
    metadata.arg("--no-deps").stderr(Stdio::inherit());
    let mut folders = eligible::build_folders(&eligible::read_metadata(metadata)?);
    if tool == Tool::Pinned { folders.push(folder.join("crates/target")); }
    Ok(folders.iter().filter_map(|build| build.strip_prefix(folder).ok()).filter(|build| !build.as_os_str().is_empty()).map(Path::to_path_buf).collect())
}

/// O script soltou a trava dele: acabou de compilar. Antes de ele a pegar (`began`), ela também está livre.
fn compiled(began: &mut bool, held: bool) -> bool {
    *began |= held;
    *began && !held
}

/// O que a saída contou além do código.
#[derive(Default)]
struct Seen {
    wants: BTreeSet<Want>,
    lacks: Option<String>,
    stale: bool,
    doctests: bool,
    /// Os testes começaram, e por isso a compilação acabou.
    tested: bool,
}

impl Seen {
    fn note(&mut self, line: &str) {
        packages::wanted(line, &mut self.wants);
        self.stale |= verdict::stale_build(line);
        if self.lacks.is_none() && verdict::lacks_something(line) { self.lacks = Some(line.trim().chars().take(300).collect()); }
    }
}

/// `running 3 tests` do cargo test e `Starting 3 tests across…` do nextest.
fn tests_begin(line: &str) -> bool {
    let mut words = line.split(' ');
    matches!(words.next(), Some("running" | "Starting")) && words.next().is_some_and(|count| count.parse::<u32>().is_ok())
        && matches!(words.next(), Some("test" | "tests"))
}

fn copy_all(log: &Log, channel: Channel, from: Option<impl Read>, seen: impl FnMut(&str)) -> io::Result<()> {
    from.map_or(Ok(()), |from| log.drain(channel, from, seen))
}

/// O cgroup do escopo, que o systemd só diz enquanto ele vive.
fn control_group(unit: &str) -> Option<String> {
    systemctl(&["show", "-p", "ControlGroup", "--value", unit]).map(|path| path.trim().to_owned()).filter(|path| path.len() > 1 && path.starts_with('/'))
}

/// O comando no próprio escopo, com prioridade baixa e teto de memória; morre junto com o supervisor. `ceiling`: o teto que o
/// `cargo-pinned` poria no escopo dele. Com ele o swap fica sem limite: os dois juntos quase param o build.
fn scoped(id: &str, argv: &[String], ceiling: Option<u64>) -> Command {
    let mut command = Command::new("systemd-run");
    command.args(["--user", "--scope", "--quiet"]).arg(format!("--unit={}", command_unit(id)))
        .arg("-p").arg(format!("BindsTo={}", supervisor_unit(id)))
        .arg("-p").arg(ceiling.map_or_else(|| "MemorySwapMax=2G".to_owned(), |bytes| format!("MemoryHigh={bytes}")))
        .args(["-p", "MemoryMax=70%", "-p", "CPUWeight=20", "-p", "TimeoutStopSec=5"])
        .args(["--", "nice", "-n", "19", "ionice", "-c", "3"]).args(argv);
    command
}

fn systemctl(args: &[&str]) -> Option<String> {
    let out = Command::new("systemctl").arg("--user").args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn moved(text: &str, checkout: &str, folder: &str) -> String {
    String::from_utf8_lossy(&replace_root(text.as_bytes(), checkout, folder)).into_owned()
}

/// Daqui, só o que localiza a pessoa e as ferramentas; da origem, o que muda o resultado. As mensagens saem em inglês
/// porque é pelo texto delas que se descobre o que faltou.
fn environment(here: impl Iterator<Item = (String, String)>, carried: &[(String, String)], checkout: &str, folder: &str) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = here.filter(|(name, _)| INHERITED.contains(&name.as_str())).collect();
    env.extend(carried.iter().filter(|(name, _)| name != "LC_ALL").map(|(name, value)| (name.clone(), moved(value, checkout, folder))));
    if let Some((_, all)) = carried.iter().find(|(name, _)| name == "LC_ALL") { env.push(("LANG".into(), all.clone())); }
    env.push(("LC_MESSAGES".into(), "C".into()));
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    /// O código de `checkout` por lista de arquivos até a cópia, e o que viajou. O teste faz o papel da origem.
    fn sent_by_files(home: &Path, checkout: &Path, id: char) -> Vec<String> {
        let request = RunRequest {
            id: id.to_string().repeat(32), from: "nb".into(), origin: String::new(), checkout: "/h/b".into(), argv: vec!["cargo".into(), "check".into()],
            cwd_rel: String::new(), env: Vec::new(), toolchain: String::new(), max_wait_secs: None, channel: None, project: Some("/h/b".into()),
        };
        let files = manifest::snapshot(checkout, &mut manifest::Seen::default(), SystemTime::UNIX_EPOCH, |_| false).unwrap().files;
        let order = Order { request: request.clone(), source: None };
        let run = Run::create(home, &order).unwrap().unwrap();
        let _alive = run.supervise().unwrap().unwrap();
        let copy = copies::take(home, &request, true, || Some(u64::MAX)).unwrap().unwrap();
        let status = Status { state: RunState::Preparing, copy: String::new(), installed: Vec::new(), measured: None, wrote: None };
        let mut work = Work { home, run: &run, order, status, used: None, waited: Duration::ZERO };
        let sent = thread::scope(|scope| {
            let filling = scope.spawn(|| work.fill_by_files(&copy).map_err(|Stop(_, why)| why));
            let list = run.dir().join("list.part");
            fs::write(&list, serde_json::to_vec(&files).unwrap()).unwrap();
            run.receive_list(&list).unwrap();
            let missing = loop {
                if let RunState::AwaitingFiles { missing } = run.status().unwrap().state { break missing; }
                if filling.is_finished() { break Vec::new(); }
                thread::yield_now();
            };
            let wanted = manifest::at(&files, &missing);
            if !wanted.is_empty() {
                let named: Vec<(String, PathBuf)> = wanted.iter().map(|(at, path, _)| (at.to_string(), checkout.join(path))).collect();
                let entries: Vec<(&str, &Path)> = named.iter().map(|(name, path)| (name.as_str(), path.as_path())).collect();
                fs::create_dir_all(run.parts()).unwrap();
                let packed = archive::pack_compressed(&archive::part_path(&run.parts(), 0), &entries).unwrap();
                run.receive_files(&crate::protocol::Sent { sha256: packed.sha256, bytes: packed.bytes, parts: 1 }).unwrap();
            }
            filling.join().unwrap().unwrap();
            wanted.iter().map(|(_, path, _)| (*path).to_owned()).collect()
        });
        for path in files.keys() { assert_eq!(fs::read(copy.folder.join(path)).unwrap(), fs::read(checkout.join(path)).unwrap(), "{path}"); }
        sent
    }

    #[test]
    fn listed_code_reaches_the_copy_and_only_what_changed_travels_again() {
        let dir = tempfile::tempdir().unwrap();
        let (home, checkout) = (dir.path().join("home"), dir.path().join("work"));
        fs::create_dir_all(checkout.join("src")).unwrap();
        let out = Command::new("git").arg("-C").arg(&checkout).args(["init", "-q"]).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").output().unwrap();
        assert!(out.status.success());
        for (path, text) in [("Cargo.toml", "[package]"), ("src/lib.rs", "um")] { fs::write(checkout.join(path), text).unwrap(); }
        assert_eq!(sent_by_files(&home, &checkout, 'a'), ["Cargo.toml", "src/lib.rs"]);
        assert!(sent_by_files(&home, &checkout, 'b').is_empty());
        fs::write(checkout.join("src/lib.rs"), "dois").unwrap();
        assert_eq!(sent_by_files(&home, &checkout, 'c'), ["src/lib.rs"]);
    }

    #[test]
    fn the_command_sees_the_origin_settings_and_never_the_server_secrets() {
        let pair = |name: &str, value: &str| (name.to_owned(), value.to_owned());
        let here = [pair("HOME", "/h"), pair("CP_AUTH_TOKEN", "x"), pair("RUSTFLAGS", "daqui")];
        let carried = [pair("LANG", "pt_BR.UTF-8"), pair("LC_ALL", "C.UTF-8"), pair("LC_MESSAGES", "pt_BR.UTF-8"), pair("RUSTFLAGS", "-L /w/app/lib")];
        let env: std::collections::HashMap<_, _> = environment(here.into_iter(), &carried, "/w/app", "/c/app").into_iter().collect();
        let want = [pair("HOME", "/h"), pair("LANG", "C.UTF-8"), pair("LC_MESSAGES", "C"), pair("RUSTFLAGS", "-L /c/app/lib")];
        assert_eq!(env, want.into_iter().collect());
    }

    #[test]
    fn the_turn_leaves_only_after_the_script_compiled() {
        let mut began = false;
        let over: Vec<bool> = [false, false, true, true, false, false].into_iter().map(|held| compiled(&mut began, held)).collect();
        assert_eq!(over, [false, false, false, false, true, true]);
    }

    #[test]
    fn the_scope_has_the_ceiling_of_the_script_or_little_swap() {
        let limits = |ceiling: Option<u64>| -> Vec<String> {
            scoped("x", &["cargo".into()], ceiling).get_args().filter_map(|arg| arg.to_str()).filter(|arg| arg.starts_with("Memory")).map(str::to_owned).collect()
        };
        assert_eq!(limits(Some(4096)), ["MemoryHigh=4096", "MemoryMax=70%"]);
        assert_eq!(limits(None), ["MemorySwapMax=2G", "MemoryMax=70%"]);
    }

    #[test]
    fn only_a_script_that_follows_the_caller_gets_its_own_lock_and_a_new_copy_is_unmeasured() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let request = RunRequest {
            id: "a".repeat(32), from: "nb".into(), origin: "https://example.com/a/b".into(), checkout: "/h/b".into(),
            argv: vec!["scripts/cargo-pinned".into(), "check".into()], cwd_rel: String::new(), env: Vec::new(), toolchain: String::new(), max_wait_secs: None, channel: None, project: None,
        };
        let order = Order { request: request.clone(), source: Some("/h/b".into()) };
        let run = Run::create(home, &order).unwrap().unwrap();
        let mut work = Work { home, run: &run, order, status: Status { state: RunState::Preparing, copy: String::new(), installed: Vec::new(), measured: None, wrote: None }, used: None, waited: Duration::ZERO };
        assert_eq!(work.patience(), WAIT_LIMIT);
        work.order.request.max_wait_secs = Some(40);
        work.waited = Duration::from_secs(30);
        assert_eq!(work.patience(), Duration::from_secs(10), "sem medida para a origem, o prazo conta do mesmo jeito");
        let script = home.join("scripts/cargo-pinned");
        fs::create_dir_all(home.join("scripts")).unwrap();
        fs::write(&script, "HANGAR_BUILD_SCOPED").unwrap();
        fs::write(home.join("scripts/cargo-worktree-rustc"), "").unwrap();
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        for tool in [Tool::Cargo, Tool::Pinned] { turn::learn(home, &command_key(&request, tool), 400, Some(60.0), true, now).unwrap(); }
        let share = |tool: Tool, cold: bool| work.share(&request, tool, (tool == Tool::Pinned).then_some(&*script), home, cold, now).ok().unwrap();
        let ticket = || serde_json::from_slice::<serde_json::Value>(&fs::read(crate::base_dir(home).join(format!("turn/{}.json", request.id))).unwrap()).unwrap();

        let old = share(Tool::Pinned, false);
        assert!(old.env.is_empty() && old.script_turn.is_none() && old.key.is_none());
        assert_eq!((&ticket()["need"], &ticket()["by_script"]), (&serde_json::Value::Null, &true.into()));
        drop(old);

        fs::write(home.join("scripts/cargo-worktree-rustc"), "HANGAR_BUILD_SERVER_LOCK").unwrap();
        let own = run.dir().join("build.lock");
        let mut server = turn::machine_lock().into_os_string();
        server.push(".server");
        let followed = share(Tool::Pinned, false);
        assert_eq!(followed.env, [("HANGAR_BUILD_SCOPED", "1".into()), ("HANGAR_BUILD_LOCK", own.clone().into()), ("HANGAR_BUILD_SERVER_LOCK", server)]);
        assert_eq!((followed.script_turn.as_deref(), followed.key.is_some()), (Some(&*own), true));
        assert_eq!((&ticket()["need"], ticket()["takes"].as_f64(), &ticket()["by_script"]), (&500.into(), Some(60.0), &false.into()));
        drop(followed);

        let cargo = share(Tool::Cargo, true);
        assert!(cargo.env.is_empty() && cargo.script_turn.is_none() && cargo.key.is_some());
        assert!(ticket()["need"].is_null(), "a medida da cópia quente não vale para a nova");
    }

    #[test]
    fn cargo_lines_are_read_through_colors_progress_and_links() {
        for line in ["\x1b[1m\x1b[92m    Finished\x1b[0m `test` profile\n", "Building [==> ] 1/2\r\x1b[K    Finished `test` profile\r\n",
            "    Finished \x1b]8;;https://example.com\x1b\\`test`\x1b]8;;\x1b\\ profile\n"] {
            assert_eq!(plain(line), "Finished `test` profile", "{line:?}");
        }
    }

    #[test]
    fn the_build_is_over_when_the_tests_begin() {
        for line in ["running 1 test", "running 12 tests", "Starting 3 tests across 2 binaries"] { assert!(tests_begin(line), "{line}"); }
        for line in ["running the server", "Starting server", "running x tests", "test a ... ok", ""] { assert!(!tests_begin(line), "{line}"); }
    }

    #[test]
    fn the_first_missing_piece_is_the_one_reported() {
        let mut seen = Seen::default();
        for line in ["error: failed to run custom build command for `x`\n", "No package 'gtk4' found\n", "error: linking with `cc` failed\n"] { seen.note(line); }
        assert_eq!(seen.lacks.as_deref(), Some("error: failed to run custom build command for `x`"));
        assert!(!seen.stale && seen.wants.iter().any(|want| want.name == "gtk4"));
    }
}
