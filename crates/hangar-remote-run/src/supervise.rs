//! Quem roda o comando na executora: um processo fora do servidor, que morre sozinho quando a origem some.
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use hangar_machine_move::git::{FILTER, GitError};
use hangar_machine_move::git_copy;

use crate::copies::{self, Copy, DISK_TO_GO_ON, DISK_TO_START};
use crate::eligible::{self, Stay, Tool};
use crate::output::{Channel, Log};
use crate::packages::{self, Want};
use crate::paths::replace_root;
use crate::protocol::{FailReason, RunRequest, RunState, Status};
use crate::runs::{Order, Run};
use crate::{role, verdict};

const TICK: Duration = Duration::from_millis(100);
const DISK_EVERY: Duration = Duration::from_secs(10);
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
    let status = Status { state: RunState::Preparing, copy: String::new(), installed: Vec::new() };
    run.set_status(&status)?;
    let mut work = Work { home, run, order: run.order()?, status };
    let end = match work.go() {
        Ok(code) => RunState::Exited { code },
        Err(Stop(reason, detail)) => RunState::Failed { reason, detail },
    };
    let _ = fs::remove_file(run.bundle());
    work.enter(end)?;
    // Depois do resultado: apagar um `target` demora, e a origem não espera por isso.
    copies::sweep(home, SystemTime::now(), false);
    Ok(())
}

struct Work<'a> {
    home: &'a Path,
    run: &'a Run,
    order: Order,
    status: Status,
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
        let since = Instant::now();
        self.wait_for(|| Ok(match ready()? {
            Some(value) => Some(Ok(value)),
            None => (since.elapsed() > WAIT_LIMIT).then(|| Err(Stop(FailReason::Busy, BUSY.into()))),
        }))?
    }

    fn go(&mut self) -> Result<i32, Stop> {
        let request = self.order.request.clone();
        let tool = eligible::portable(&request.argv).map_err(|stay| Stop(FailReason::Prepare, stay.to_string()))?;
        let home = self.home;
        let copy = self.turn_for(|| copies::take(home, &request.origin))?;
        self.enter(RunState::Preparing)?;
        if let Some(last) = copy.swap_unit(&command_unit(&request.id))? { systemctl(&["stop", &last]); }
        self.make_room(&copy)?;
        self.fill(&copy)?;

        let folder = fs::canonicalize(&copy.folder)?;
        self.status.copy = folder.to_string_lossy().into_owned();
        let cwd = fs::canonicalize(folder.join(&request.cwd_rel))?;
        let inside = |path: &Path| if path.starts_with(&folder) { Ok(()) } else { Err(Stop(FailReason::Prepare, "o comando sai da cópia".into())) };
        inside(&cwd)?;
        if tool == Tool::Pinned { inside(&fs::canonicalize(cwd.join(&request.argv[0]))?)?; }
        let path = eligible::cargo_path(self.home);
        let here = eligible::cargo_version(&request.argv, &tool.folder(&folder, &cwd), &path).map_err(|error| Stop(FailReason::NoTool, error.to_string()))?;
        if here != request.toolchain { return Err(Stop(FailReason::NoTool, format!("esta máquina tem {here}; a origem, {}", request.toolchain))); }
        // A cópia chega limpa: dentro dela só há a configuração que veio com o código.
        if let Some(Stay::OutsideConfig(path)) = eligible::outside_config(&eligible::cargo_home(self.home), &folder, &cwd, |_| false) {
            return Err(Stop(FailReason::NoTool, format!("{path}, desta máquina, muda o resultado")));
        }

        // O `cargo-pinned` pega a vez sozinho, com o prazo de `HANGAR_BUILD_WAIT`.
        let turn = if tool == Tool::Cargo { Some(self.turn_for(build_turn)?) } else { None };
        self.enter(RunState::Running)?;
        self.attempts(&copy, &request, tool, &cwd, &path, turn)
    }

    /// Falta de disco apaga primeiro as cópias livres e, se não bastar, a própria.
    fn make_room(&self, copy: &Copy) -> Result<(), Stop> {
        let enough = || hangar_status::host::free_bytes(self.home).is_none_or(|free| free >= DISK_TO_START);
        if enough() { return Ok(()); }
        copies::sweep(self.home, SystemTime::now(), true);
        if role::load(self.home)?.role.installs() { packages::clean(); }
        if enough() { return Ok(()); }
        if copy.folder.exists() { hangar_core::fs::remove_tree(&copy.folder)?; }
        if enough() { Ok(()) } else { Err(Stop(FailReason::NoDisk, "menos de 15 GB livres".into())) }
    }

    /// Deixa a cópia igual ao checkout da origem.
    fn fill(&mut self, copy: &Copy) -> Result<(), Stop> {
        let (source, folder) = (self.order.source.clone(), copy.folder.as_path());
        if !folder.join(".git").exists() || git_copy::refresh(&source, folder).is_err() {
            if folder.exists() { hangar_core::fs::remove_tree(folder)?; }
            git_copy::create(&source, folder).map_err(git_stop(FailReason::Prepare))?;
        }
        let have = git_copy::tips(folder).map_err(git_stop(FailReason::Prepare))?;
        self.enter(RunState::AwaitingPackage { have })?;
        let package = self.wait_for(|| self.run.package())?;
        self.enter(RunState::Preparing)?;
        // Dos ignorados, só o compilado: um arquivo que um teste gerou aqui faria passar o que na origem falha.
        if let Err(error) = git_copy::apply(folder, &self.run.bundle(), &package.manifest, &["target"]) {
            // O pacote chegou conferido: o defeito é da cópia, e a próxima vez cria outra. Um filtro desta máquina já trocou os arquivos dela.
            hangar_core::fs::remove_tree(folder)?;
            return Err(git_stop(if error.code == FILTER { FailReason::NoTool } else { FailReason::Transfer })(error));
        }
        Ok(())
    }

    fn attempts(&mut self, copy: &Copy, request: &RunRequest, tool: Tool, cwd: &Path, path: &std::ffi::OsStr, turn: Option<File>) -> Result<i32, Stop> {
        let turn = Mutex::new(turn);
        let log = Log::create(&self.run.output())?;
        let folder = self.status.copy.clone();
        let here = std::env::vars_os().filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)));
        let env = environment(here, &request.env, &request.checkout, &folder);
        let argv: Vec<String> = request.argv.iter().map(|arg| moved(arg, &request.checkout, &folder)).collect();
        let mut repeated = false;
        loop {
            let mut command = scoped(&request.id, &argv);
            command.current_dir(cwd).env_clear().envs(env.iter().map(|(name, value)| (name, value))).env("PATH", path)
                .env("HANGAR_BUILD_WAIT", WAIT_LIMIT.as_secs().to_string());
            let (code, seen) = self.execute(command, &log, &turn)?;
            if code == 0 { return Ok(code); }
            if tool == Tool::Pinned && code == PINNED_BUSY { return Err(Stop(FailReason::Busy, BUSY.into())); }
            if !repeated && role::load(self.home)?.role.installs() {
                repeated = true;
                let toolchain = eligible::toolchain_arg(&argv).map(|arg| &arg[1..]);
                let installed = packages::install(&seen.wants, toolchain, &tool.folder(Path::new(&folder), cwd), path, || self.keep_going().is_ok());
                self.keep_going()?;
                if !installed.is_empty() {
                    log.write(Channel::Err, format!("hangar: faltava {} nesta máquina; instalado, rodando de novo\n", installed.join(", ")).as_bytes())?;
                    self.status.installed.extend(installed);
                    self.enter(RunState::Running)?;
                    continue;
                }
            }
            // O compilado não combina com os fontes: a próxima vez começa de uma cópia nova.
            if seen.stale { hangar_core::fs::remove_tree(&copy.folder)?; }
            return match seen.lacks {
                Some(line) => Err(Stop(FailReason::NoTool, line)),
                None => Ok(code),
            };
        }
    }

    /// `turn` sai quando o cargo diz que compilou: os testes não seguram quem quer compilar.
    fn execute(&self, mut command: Command, log: &Log, turn: &Mutex<Option<File>>) -> Result<(i32, Seen), Stop> {
        let unit = command_unit(&self.order.request.id);
        let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        let (out, err) = (child.stdout.take(), child.stderr.take());
        let docs_only = self.order.request.argv.iter().take_while(|arg| *arg != "--").any(|arg| arg == "--doc");
        let seen = Mutex::new(Seen { doctests: docs_only, ..Seen::default() });
        let uses_turn = turn.lock().unwrap_or_else(PoisonError::into_inner).is_some();
        let note = |line: &str| {
            let line = &*plain(line);
            let mut seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
            // Com `-q` o cargo não diz que terminou: o começo dos testes conta, menos o dos doctests, que vem antes de compilar.
            if line.starts_with("Finished `") || (!seen.doctests && tests_begin(line)) { turn.lock().unwrap_or_else(PoisonError::into_inner).take(); }
            // Os doctests compilam no fim: a vez volta se estiver livre, sem esperar, porque o cargo já começou.
            if uses_turn && line.starts_with("Doc-tests ") {
                seen.doctests = true;
                let mut turn = turn.lock().unwrap_or_else(PoisonError::into_inner);
                if turn.is_none() { *turn = build_turn().ok().flatten(); }
            }
            seen.note(line);
        };
        let (ended, copied) = thread::scope(|scope| {
            let readers = [
                scope.spawn(|| copy_all(log, Channel::Out, out, note)),
                scope.spawn(|| copy_all(log, Channel::Err, err, note)),
            ];
            let ended = self.watch(&mut child);
            // Um processo que o comando deixou para trás seguraria a saída aberta.
            systemctl(&["stop", &unit]);
            if ended.is_err() { let _ = child.kill(); let _ = child.wait(); }
            let copied: io::Result<()> = readers.into_iter().try_for_each(|reader| reader.join().unwrap_or_else(|_| Err(io::Error::other("a leitura da saída caiu"))));
            (ended, copied)
        });
        let out_of_memory = systemctl(&["show", "-p", "Result", "--value", &unit]).is_some_and(|result| result.trim() == "oom-kill");
        systemctl(&["reset-failed", &unit]);
        let status = ended?;
        copied?;
        if out_of_memory && !status.success() { return Err(Stop(FailReason::Memory, String::new())); }
        Ok((crate::exit_code(status), seen.into_inner().unwrap_or_else(PoisonError::into_inner)))
    }

    fn watch(&self, child: &mut Child) -> Result<std::process::ExitStatus, Stop> {
        let mut disk_at = Instant::now();
        loop {
            if let Some(status) = child.try_wait()? { return Ok(status); }
            self.keep_going()?;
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

/// O que a saída contou além do código.
#[derive(Default)]
struct Seen {
    wants: BTreeSet<Want>,
    lacks: Option<String>,
    stale: bool,
    doctests: bool,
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

/// A vez de compilar, a mesma trava do `cargo-pinned`.
fn build_turn() -> io::Result<Option<File>> {
    let path = std::env::var_os("HANGAR_BUILD_LOCK").map_or_else(|| PathBuf::from("/tmp/hangar-build.lock"), PathBuf::from);
    crate::try_lock(&path)
}

/// O comando no próprio escopo, com prioridade baixa e teto de memória; morre junto com o supervisor.
fn scoped(id: &str, argv: &[String]) -> Command {
    let mut command = Command::new("systemd-run");
    command.args(["--user", "--scope", "--quiet"]).arg(format!("--unit={}", command_unit(id)))
        .arg("-p").arg(format!("BindsTo={}", supervisor_unit(id)))
        .args(["-p", "MemoryMax=70%", "-p", "MemorySwapMax=2G", "-p", "CPUWeight=20", "-p", "TimeoutStopSec=5"])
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
