//! `hangar-server remote-run -- cargo test …`: roda na máquina que termina antes, ou na de `--machine <id>`, como se fosse
//! aqui. Qualquer dúvida ou falha volta para cá, e todo resultado vermelho de lá é repetido aqui antes de valer.
use std::ffi::OsStr;
use std::fs::File;
use std::io::{IsTerminal, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use hangar_machine_move::git;
use hangar_remote_run::choose::{self, Asked, Away};
use hangar_remote_run::eligible::{self, Tool};
use hangar_remote_run::history::{self, Entry};
use hangar_remote_run::output::{self, Channel};
use hangar_remote_run::paths::replace_root;
use hangar_remote_run::protocol::{Answer, CHUNK_BYTES, Chunk, FailReason, Offer, Outgoing, Refused, RunRequest, RunState, Slot};
use hangar_remote_run::{ORIGIN_PATIENCE, carried, packages, sending, uptime};
use serde_json::Value;

use super::origin::secret_file;

const USAGE: &str = "uso: hangar-server remote-run [--machine <máquina>] -- <comando>";
/// Saída falante vem em blocos, e não num pedido por linha.
const GATHER: Duration = Duration::from_millis(100);
const RETRY: Duration = Duration::from_secs(2);
/// Acima do que o servidor daqui dá às outras máquinas para responderem.
const ASK_LIMIT: Duration = Duration::from_secs(6);
/// De quanto em quanto se confere se o comando daqui está na fila.
const LOOK_EVERY: Duration = Duration::from_millis(500);
/// Um sinal que o comando também recebeu o encerra antes disto; repassado logo, seria o segundo, que corta os testes à força.
const SIGNAL_GRACE: Duration = Duration::from_secs(1);
/// Como o `cargo-pinned` sai quando recusa o comando sem rodá-lo e quando a vez não chega.
const PINNED_REFUSED: i32 = 2;
const PINNED_BUSY: i32 = 75;
/// Chamado à mão, quem desiste do envio é a pessoa, com Ctrl+C: a outra máquina pode esperar outro comando sair da cópia.
const NO_LIMIT: Duration = Duration::from_secs(24 * 3600);
/// O prazo do envio de um comando sem medida.
const UNMEASURED_SEND: Duration = Duration::from_secs(60);
/// Segundos para a rede voltar depois que esta máquina dorme.
const WAKE_GRACE: f64 = 30.0;

/// Uma linha no stderr. Fechado, ele não derruba o comando.
fn say(text: std::fmt::Arguments<'_>) { let _ = writeln!(std::io::stderr(), "hangar: {text}"); }

/// Com `carried::AUTO` quem digitou `cargo` não sabe que isto existe: o que fica aqui fica calado, e nenhum erro impede o comando.
pub fn cli(args: &[String]) -> ExitCode {
    let (machine, argv) = match args {
        [flag, machine, sep, argv @ ..] if flag == "--machine" && sep == "--" && !argv.is_empty() => (Some(machine), argv),
        [sep, argv @ ..] if sep == "--" && !argv.is_empty() => (None, argv),
        _ => { eprintln!("{USAGE}"); return 2.into(); }
    };
    // Quem escolhe a máquina chama à mão.
    let auto = machine.is_none() && std::env::var(carried::AUTO).is_ok_and(|value| value == "1");
    // Eles já chegaram trocados: nem lá nem aqui rodaria o comando pedido.
    if std::env::args_os().any(|arg| arg.to_str().is_none()) {
        if auto { return here(&std::env::args_os().skip_while(|arg| arg.to_str() != Some("--")).skip(1).collect::<Vec<_>>()); }
        eprintln!("hangar: remote-run só aceita argumentos em UTF-8");
        return 2.into();
    }
    let stays = |why: &dyn std::fmt::Display| { explain_stay(auto, why); here(argv) };
    let known = if auto { known(argv, &std::env::home_dir().unwrap_or_default()) } else { None };
    if auto && known.is_none() { return here(argv); }
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => return stays(&error),
    };
    if let Some((request, true)) = &known { return runtime.block_on(stay(request, auto)); }
    let Prepared { request, targets, programs } = match (prepare(argv, auto), known) {
        (Ok(ready), _) => ready,
        // Medido, o curto deixa de pagar o `prepare`.
        (Err(_), Some((request, _))) => return runtime.block_on(stay(&request, auto)),
        (Err(why), None) => return stays(&why),
    };
    runtime.block_on(async {
        match (machine, Server::local()) {
            (Some(machine), Ok(server)) => run(&Outgoing { machine: machine.clone(), request }, &Trip { server: &server, auto, limit: NO_LIMIT, programs: &programs }).await,
            (Some(_), Err(why)) => stays(&why),
            (None, server) => fastest(request, &targets, &programs, server, auto).await,
        }
    })
}

/// À mão, por que o comando não sai daqui.
fn explain_stay(auto: bool, why: &dyn std::fmt::Display) { if !auto { say(format_args!("{why}; rodando aqui")); } }

/// O pedido com que o comando se mede, e se ele fica pelo que já aconteceu. Não olha o projeto: o `prepare` custa mais que um
/// comando curto. `None`: não sai daqui, e por isso não se mede.
fn known(argv: &[String], home: &Path) -> Option<(RunRequest, bool)> {
    let may_go = cfg!(target_os = "linux") && eligible::portable(argv).is_ok() && sending::load(home).is_ok_and(|config| config.send) && !sandboxed();
    if !may_go { return None; }
    let request = keyed(argv, &std::env::current_dir().ok()?)?;
    let command = command_of(&request);
    let history = history::read_of(home, &command).ok()?;
    let asked = Asked { command: &command, filtered: history::filtered(argv) };
    let settled = choose::settled(&history, asked, hangar_machine_move::now()).is_some();
    Some((request, settled))
}

/// O pedido só com o que entra na chave do histórico, que sai igual à do `prepare`. `None`: fora de um repositório.
fn keyed(argv: &[String], cwd: &Path) -> Option<RunRequest> {
    let root = git::root_of(cwd).ok()?;
    let origin = git::origin_url(&root).ok();
    let project = if origin.is_none() { Some(git::repository_of(&root).ok()?) } else { None };
    Some(RunRequest {
        id: String::new(), from: String::new(), origin: origin.unwrap_or_default(), project, checkout: root.to_str()?.to_owned(),
        argv: argv.to_vec(), cwd_rel: cwd.strip_prefix(&root).ok()?.to_str()?.to_owned(), env: Vec::new(), toolchain: String::new(), channel: None, max_wait_secs: None,
    })
}

/// O agente prendeu o comando, e daqui de dentro o Hangar não se alcança ou não devia.
fn sandboxed() -> bool {
    std::env::var_os("CODEX_SANDBOX_NETWORK_DISABLED").is_some() || std::fs::read_to_string("/proc/self/status").is_ok_and(|status| no_new_privileges(&status))
}

fn no_new_privileges(status: &str) -> bool { status.lines().any(|line| line.strip_prefix("NoNewPrivs:").is_some_and(|value| value.trim() == "1")) }

/// Sem máquina pedida, vai para quem termina antes. Erro na escolha nunca impede o comando: ele fica aqui.
async fn fastest(request: RunRequest, targets: &[PathBuf], programs: &[PathBuf], server: Result<Server, String>, auto: bool) -> ExitCode {
    match decide(&request, targets, server, auto).await {
        Ok((away, server)) => {
            if auto { say(format_args!("rodando em {}", away.machine)); } else { say(format_args!("{away}; rodando em {}", away.machine)); }
            let trip = Trip { server: &server, auto, limit: if auto { send_limit(&away) } else { NO_LIMIT }, programs };
            run(&Outgoing { request: RunRequest { max_wait_secs: Some(away.max_wait_secs), ..request }, machine: away.machine }, &trip).await
        }
        Err(why) => { explain_stay(auto, &why); stay(&request, auto).await }
    }
}

/// O envio pode ir até o tempo que o comando levaria aqui. A espera pela cópia corre junto com ele, e já foi aceita.
fn send_limit(away: &Away) -> Duration {
    let home = away.expected.and_then(|(_, here)| Duration::try_from_secs_f64(here).ok()).unwrap_or(UNMEASURED_SEND);
    home.saturating_add(Duration::from_secs(away.max_wait_secs.into()))
}

async fn decide(request: &RunRequest, targets: &[PathBuf], server: Result<Server, String>, auto: bool) -> Result<(Away, Server), String> {
    let home = std::env::home_dir().unwrap_or_default();
    let command = command_of(request);
    let asked = Asked { command: &command, filtered: history::filtered(&request.argv) };
    let history = history::read(&home).map_err(|error| format!("o histórico dos comandos não se lê ({error})"))?;
    let here = slot_here(&home, tool_of(request), targets).map_err(|error| format!("a fila desta máquina não se lê ({error})"))?;
    let now = hangar_machine_move::now();
    if let Some(stay) = choose::stays(&history, asked, now, &here) { return Err(stay.to_string()); }
    let server = server?;
    let body = serde_json::to_string(request).map_err(|error| error.to_string())?;
    let answers = server.call(reqwest::Method::POST, &["offers"], None, Some(body), ASK_LIMIT).await.map_err(|refusal| refusal.text)?;
    let mut answers: Vec<Answer> = serde_json::from_value(answers).map_err(|error| error.to_string())?;
    if auto { only_who_reports(&mut answers); }
    choose::choose(&history, asked, now, &here, &answers).map(|away| (away, server)).map_err(|stay| stay.to_string())
}

/// A versão anterior não diz o que o comando gravou lá, e o verde que deixou um arquivo para trás passaria por bom.
fn only_who_reports(answers: &mut [Answer]) {
    for offer in answers.iter_mut().filter_map(|answer| answer.offer.as_mut()) { if !offer.reports_writes { *offer = Offer::refusing(Refused::Outdated); } }
}

/// O que seguraria o comando aqui: o `cargo-pinned` espera a vez da máquina; o cargo puro, só outro cargo na mesma `target`.
#[cfg(target_os = "linux")]
fn slot_here(home: &Path, tool: Tool, targets: &[PathBuf]) -> std::io::Result<Slot> {
    use hangar_remote_run::{locks, turn};
    if tool == Tool::Pinned { return turn::turn_at_home(home, &turn::machine_lock(), uptime()); }
    for target in targets { if locks::compiling(target)? { return Ok(Slot { now: false, left_secs: None }); } }
    Ok(Slot { now: true, left_secs: Some(0.0) })
}
#[cfg(not(target_os = "linux"))]
fn slot_here(_: &Path, _: Tool, _: &[PathBuf]) -> std::io::Result<Slot> { Err(std::io::ErrorKind::Unsupported.into()) }

/// `prepare` já recusou o que não é nenhum dos dois.
fn tool_of(request: &RunRequest) -> Tool { eligible::portable(&request.argv).unwrap_or(Tool::Cargo) }

fn command_of(request: &RunRequest) -> String { history::command_key(request, tool_of(request)) }

/// Aberto pelo servidor, no próprio escopo do systemd: `remote-run-supervise <casa> <pasta do trabalho>`.
pub fn supervise(args: &[String]) -> ExitCode {
    #[cfg(target_os = "linux")]
    if let [home, dir] = args {
        return match hangar_remote_run::supervise::supervise(Path::new(home), &hangar_remote_run::runs::Run::at(dir.into())) {
            Ok(()) => 0.into(),
            Err(error) => { eprintln!("hangar-server remote-run-supervise: {error}"); 1.into() }
        };
    }
    let _ = args;
    eprintln!("hangar-server: remote-run-supervise é aberto pelo próprio servidor");
    2.into()
}

/// `sudo hangar-server remote-run-allow-packages`.
pub fn allow_packages() -> ExitCode {
    match packages::allow(&std::env::var("SUDO_USER").unwrap_or_default()) {
        Ok(()) => { println!("Pronto: o Hangar já pode instalar pacotes nesta máquina."); 0.into() }
        Err(error) => { eprintln!("hangar-server: {error}"); 1.into() }
    }
}

struct Prepared {
    request: RunRequest,
    /// As pastas em que o cargo compilaria aqui.
    targets: Vec<PathBuf>,
    /// Os executáveis que ele refaria aqui.
    programs: Vec<PathBuf>,
}

/// O que vai para a outra máquina, ou por que o comando fica.
fn prepare(argv: &[String], auto: bool) -> Result<Prepared, String> {
    if !cfg!(target_os = "linux") { return Err("por enquanto só o Linux manda comandos para outra máquina".into()); }
    let tool = eligible::portable(argv).map_err(|stay| stay.to_string())?;
    if std::fs::metadata("/dev/stdin").is_ok_and(|input| input.is_file()) { return Err("o comando lê um arquivo pela entrada, que não vai para outra máquina".into()); }
    let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    let vars = std::env::vars_os().map(|(name, value)| match (name.into_string(), value.into_string()) {
        (Ok(name), Ok(value)) => Ok((name, value)),
        (name, _) => Err(format!("a variável {} não é texto", name.unwrap_or_else(|name| name.to_string_lossy().into_owned()))),
    }).collect::<Result<Vec<_>, String>>()?;
    let root = git::root_of(&cwd).map_err(|error| error.detail)?;
    if let Some(stay) = eligible::outside_path(argv, &root) { return Err(stay.to_string()); }
    // O pacote do git não leva submódulo nem parte de um `origin` que não existe: esse projeto só vai por lista de arquivos.
    let only_files = match git::check(&root) {
        Ok(()) => false,
        Err(error) if [git::SUBMODULE, git::NO_ORIGIN].contains(&error.code) => true,
        Err(error) => return Err(error.detail),
    };
    let tree = if only_files { Some(git::tree(&root).map_err(|error| error.detail)?) } else { None };
    let repos = tree.as_ref().map_or_else(|| vec![root.clone()], |tree| tree.repos.clone());
    // Com submódulo, quem sabe do arquivo pode ser outro repositório: vale a lista do que vai.
    let listed = |tree: &git::Tree, path: &Path| path.strip_prefix(&root).ok().and_then(Path::to_str).is_some_and(|path| tree.files.contains_key(path));
    let stays_here = |path: &Path| match &tree {
        Some(tree) => !listed(tree, path),
        None => git::ignored(&root, path).unwrap_or(true),
    };
    let cited = |name: &str| repos.iter().any(|repo| git::mentions(repo, name, &["*.rs", "*.toml"]).unwrap_or(true));
    if let Some(name) = carried::left_behind(&vars, &shells_above(), cited) { return Err(format!("a variável {name} não vai para outra máquina")); }
    let folder = tool.folder(&root, &cwd);
    let cargo_home = eligible::cargo_home(&std::env::home_dir().unwrap_or_default());
    if let Some(stay) = eligible::outside_config(&cargo_home, &root, &folder, stays_here) { return Err(stay.to_string()); }
    let metadata = eligible::read_metadata(eligible::metadata_command(argv, &folder)).map_err(|error| error.to_string())?;
    if let Some(stay) = eligible::outside_package(&metadata, &root) { return Err(stay.to_string()); }
    // Sem o `Cargo.lock` daqui, lá o cargo escolheria outras versões das dependências.
    let lock = Path::new(metadata["workspace_root"].as_str().unwrap_or_default()).join("Cargo.lock");
    // O `cargo metadata` pode tê-lo criado agora, depois da lista.
    let made_now = || only_files && git::tree(&root).is_ok_and(|tree| listed(&tree, &lock));
    if lock.exists() && stays_here(&lock) && !made_now() { return Err("o Cargo.lock é ignorado pelo git e não vai para outra máquina".into()); }
    let origin = git::origin_url(&root);
    let by_files = !eligible::reads_git(&repos, &metadata);
    if only_files && !by_files { return Err("o projeto pode ler o próprio repositório, que não vai inteiro para outra máquina".into()); }
    let project = match &origin {
        _ if !by_files => None,
        Ok(origin) => Some(origin.clone()),
        Err(_) => Some(git::repository_of(&root).map_err(|error| error.detail)?),
    };
    let path = std::env::var_os("PATH").unwrap_or_default();
    let text = |path: &Path| path.to_str().map(str::to_owned).ok_or("o caminho do projeto não é texto");
    let targets = eligible::build_folders(&metadata);
    if auto {
        let new: Vec<String> = match &tree {
            Some(tree) => tree.files.iter().filter(|(_, new)| **new).map(|(path, _)| path.clone()).collect(),
            None => {
                // O pacote do git leva o que está no stage, e um segredo ali o recusaria inteiro, já com a cópia de lá reservada.
                let staged = git::staged_new(&root).map_err(|error| error.detail)?;
                if staged.iter().any(|path| secret_file(path)) { return Err("um arquivo novo no stage parece ter senha".into()); }
                git::untracked(&root).map_err(|error| error.detail)?
            }
        };
        let left: Vec<String> = new.into_iter().filter(|path| secret_file(path)).collect();
        if eligible::cites_what_stays(&repos, &left, &metadata).unwrap_or(true) { return Err("o código cita um arquivo que não vai para outra máquina".into()); }
    }
    let request = RunRequest {
        id: hangar_core::ids::random_hex(16),
        from: String::new(),
        origin: if only_files { String::new() } else { origin.map_err(|error| error.detail)? },
        project,
        checkout: text(&root)?,
        cwd_rel: text(cwd.strip_prefix(&root).map_err(|error| error.to_string())?)?,
        argv: argv.to_vec(),
        env: carried::select(vars.into_iter()),
        toolchain: eligible::cargo_version(eligible::toolchain_arg(argv), &folder, &path, true).map_err(|error| error.to_string())?,
        channel: eligible::project_channel(&root, &folder),
        max_wait_secs: None,
    };
    Ok(Prepared { request, targets, programs: eligible::programs(&metadata, argv) })
}

/// Os ambientes com que nasceram o primeiro processo acima e os shells até o agente ou o terminal, que é o primeiro
/// programa depois de um shell que não só passa o comando adiante. Sem conseguir ler, a base é vazia e a dúvida fica aqui.
#[cfg(target_os = "linux")]
fn shells_above() -> Vec<Vec<(String, String)>> {
    const SHELLS: [&str; 7] = ["bash", "dash", "fish", "ksh", "nu", "sh", "zsh"];
    const PASSES: [&str; 14] = ["env", "ionice", "just", "make", "nice", "nohup", "rtk", "script", "setsid", "stdbuf", "strace", "time", "timeout", "xargs"];
    let (mut pid, mut found) = (std::os::unix::process::parent_id(), Vec::new());
    let (mut inside_shell, mut from_script) = (false, false);
    while pid > 0 {
        let (Ok(raw), Some((name, parent))) = (std::fs::read(format!("/proc/{pid}/environ")), hangar_remote_run::locks::process(pid)) else { break };
        // Um script leva o nome do arquivo dele, e o executável trocado com a sessão aberta ganha um sufixo: vale qualquer um dos dois.
        let program = std::fs::read_link(format!("/proc/{pid}/exe")).ok().and_then(|exe| Some(exe.file_name()?.to_string_lossy().into_owned())).unwrap_or_default();
        let is_one_of = |list: &[&str]| list.contains(&&*name) || list.contains(&program.trim_end_matches(" (deleted)"));
        let shell = is_one_of(&SHELLS);
        let last = inside_shell && !shell && !is_one_of(&PASSES);
        // `bash -c 'X=1 ./script'` vira o próprio script: o ambiente de antes da variável só está no programa acima dele.
        if shell || found.is_empty() || (last && from_script) {
            found.push(String::from_utf8_lossy(&raw).split('\0').filter_map(|pair| pair.split_once('=')).map(|(name, value)| (name.to_owned(), value.to_owned())).collect());
        }
        if last { return found; }
        if shell {
            inside_shell = true;
            let command = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
            let mut args = command.split(|byte| *byte == 0).skip(1).filter(|arg| !arg.is_empty());
            from_script = args.find(|arg| !arg.starts_with(b"-") || (!arg.starts_with(b"--") && arg.contains(&b'c'))).is_some_and(|arg| !arg.starts_with(b"-"));
        }
        pid = parent;
    }
    if found.is_empty() { found.push(Vec::new()); }
    found
}
#[cfg(not(target_os = "linux"))]
fn shells_above() -> Vec<Vec<(String, String)>> { Vec::new() }

struct Server {
    http: reqwest::Client,
    base: reqwest::Url,
    token: String,
}

/// `lost`: ninguém respondeu, e tentar de novo pode resolver. `unsure`: o pedido saiu daqui e a resposta não veio.
struct Refusal { lost: bool, unsure: bool, text: String }

impl Server {
    fn local() -> Result<Self, String> {
        let (base, token) = crate::connectors_cli::local_server()?;
        let http = hangar_core::net::http_client().no_proxy().redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5)).build().map_err(|error| error.to_string())?;
        Ok(Self { http, base: reqwest::Url::parse(&base).map_err(|error| error.to_string())?, token })
    }

    async fn call(&self, method: reqwest::Method, parts: &[&str], from: Option<u64>, body: Option<String>, limit: Duration) -> Result<Value, Refusal> {
        let mut url = self.base.clone();
        if let Ok(mut path) = url.path_segments_mut() { path.pop_if_empty().extend(["api", "remote-runs", "outgoing"]).extend(parts); }
        if let Some(from) = from { url.query_pairs_mut().append_pair("from", &from.to_string()); }
        let mut request = self.http.request(method, url).bearer_auth(&self.token).timeout(limit);
        for (name, value) in hangar_send::identity_headers_from(|name| std::env::var(name).ok()) { request = request.header(name, value); }
        if let Some(body) = body { request = request.header("content-type", "application/json").body(body); }
        let lost = |error: reqwest::Error| Refusal { lost: true, unsure: !error.is_connect(), text: format!("o Hangar desta máquina não respondeu: {}", error.without_url()) };
        let response = request.send().await.map_err(lost)?;
        let status = response.status();
        let answer: Value = serde_json::from_slice(&response.bytes().await.map_err(lost)?).unwrap_or(Value::Null);
        if status.is_success() { return Ok(answer); }
        let text = answer["detail"]["msg"].as_str().map_or_else(|| format!("o Hangar desta máquina respondeu {status}"), str::to_owned);
        Err(Refusal { lost: status.is_server_error(), unsure: false, text })
    }

    async fn cancel(&self, outgoing: &Outgoing) -> Result<Value, Refusal> {
        self.call(reqwest::Method::POST, &[&outgoing.machine, &outgoing.request.id, "cancel"], None, None, Duration::from_secs(10)).await
    }

    /// O Hangar daqui caiu no meio do pedido, e o comando pode ter começado lá: espera o cancelamento ou o prazo em que ele
    /// morre sozinho, para não correr nas duas.
    async fn settle(&self, outgoing: &Outgoing) {
        let since = uptime();
        while self.cancel(outgoing).await.is_err_and(|refusal| refusal.lost) && uptime() - since <= ORIGIN_PATIENCE {
            tokio::time::sleep(RETRY).await;
        }
    }
}

enum End {
    Code(i32),
    /// Precisa rodar aqui, e por quê.
    Home(Option<FailReason>, String),
    /// Encerrado por este sinal.
    Stopped(i32),
}

/// Quem lia a saída fechou: o que o shell daria a um comando daqui.
const SIGPIPE: i32 = 13;

/// A ida a outra máquina.
struct Trip<'a> {
    server: &'a Server,
    auto: bool,
    /// Até quando o código pode demorar a chegar lá.
    limit: Duration,
    /// Os executáveis que o comando refaria aqui.
    programs: &'a [PathBuf],
}

/// A saída de lá, guardada até o resultado valer: repetido aqui, o comando mostraria tudo em dobro a quem a filtra.
struct Held { file: File, copy: String }

impl Held {
    /// `None`: alguém olha a saída agora, ou não há onde guardá-la.
    fn open() -> Option<Self> {
        if std::io::stdout().is_terminal() || std::io::stderr().is_terminal() { return None; }
        let folder = hangar_remote_run::base_dir(&std::env::home_dir()?);
        hangar_remote_run::private_dir(&folder).ok()?;
        Self::inside(&folder).ok()
    }

    /// Sem nome no disco: ele some com este processo. Fora do `/tmp`, que costuma ser memória.
    fn inside(folder: &Path) -> std::io::Result<Self> { Ok(Self { file: tempfile::tempfile_in(folder)?, copy: String::new() }) }

    fn keep(&mut self, raw: &[u8], copy: &str) -> std::io::Result<()> {
        copy.clone_into(&mut self.copy);
        self.file.write_all(raw)
    }

    /// Os registros que chegaram, na ordem. Um cortado no fim fica de fora.
    fn show(&mut self, mut each: impl FnMut(&[u8], &str) -> std::io::Result<()>) -> std::io::Result<()> {
        self.file.rewind()?;
        let mut raw = Vec::new();
        while (&mut self.file).take(CHUNK_BYTES as u64).read_to_end(&mut raw)? > 0 {
            let whole = output::decode(&raw).1;
            each(&raw[..whole], &self.copy)?;
            raw.drain(..whole);
        }
        Ok(())
    }
}

async fn run(outgoing: &Outgoing, trip: &Trip<'_>) -> ExitCode {
    let (request, server, auto) = (&outgoing.request, trip.server, trip.auto);
    let stays = |why: &dyn std::fmt::Display| { explain_stay(auto, why); here(&request.argv) };
    let mut signals = match Signals::new() { Ok(signals) => signals, Err(error) => return stays(&error) };
    let mut entry = Entry {
        at: hangar_machine_move::now(),
        machine: outgoing.machine.clone(),
        command: command_of(request),
        filtered: history::filtered(&request.argv),
        ..Entry::default()
    };
    let root = PathBuf::from(&request.checkout);
    let before = fingerprint(&root);
    // Só por lista um repositório de dentro viaja, e sem saber quais são o comando fica.
    let loose = match request.origin.is_empty().then(|| git::tree(&root)).transpose() {
        Ok(tree) => tree.map(|tree| tree.loose).unwrap_or_default(),
        Err(error) => return stays(&error.detail),
    };
    let mut held = if auto { Held::open() } else { None };
    if !loose.is_empty() { say(format_args!("também vai para {} o que está em {}, que é outro repositório dentro do projeto", outgoing.machine, loose.join(", "))); }
    let ended = tokio::select! {
        end = remote(outgoing, trip, &mut entry, &mut held) => end,
        signal = signals.next() => End::Stopped(signal),
    };
    let (code, status) = match ended {
        End::Stopped(signal) => {
            // Quem mandou o sinal pode não ler mais a saída: presa numa thread, ela não segura o cancelamento nem um segundo sinal.
            let show = async {
                let Some(mut held) = held else { return };
                let (done, shown) = tokio::sync::oneshot::channel();
                let checkout = request.checkout.clone();
                std::thread::spawn(move || done.send(held.show(|raw, copy| print(raw, copy, &checkout)).is_ok()));
                tokio::select! {
                    whole = shown => if whole == Ok(true) { say(format_args!("interrompido; a saída que veio de {} é parcial", outgoing.machine)); },
                    _ = signals.next() => {}
                }
            };
            let _ = tokio::join!(server.cancel(outgoing), show);
            entry.reason = Some(FailReason::Cancelled);
            (128 + signal, None)
        }
        End::Code(0) => {
            entry.there = Some(0);
            entry.changed = before != fingerprint(&root);
            // Quem lia a saída fechou antes de ela sair.
            if held.is_some_and(|mut held| held.show(|raw, copy| print(raw, copy, &request.checkout)).is_err()) { (128 + SIGPIPE, None) } else {
                if entry.changed { say(format_args!("o código mudou enquanto o comando rodava; o resultado vale para a versão enviada")); }
                if let Some(program) = trip.programs.iter().find(|program| auto && program.is_file()) {
                    say(format_args!("{} continua o de antes: o comando compilou em {}", program.display(), outgoing.machine));
                }
                (0, None)
            }
        }
        End::Code(code) => {
            entry.there = Some(code);
            say(format_args!("falhou em {} (código {code}); repetindo aqui para confirmar", outgoing.machine));
            repeat(&request.argv, &mut entry).await
        }
        End::Home(reason, text) => {
            // A resposta pode ter se perdido com o pedido chegando: lá o contato se renova e o comando seguiria junto com o daqui.
            entry.reason = reason;
            let stopped = if reason == Some(FailReason::LostContact) {
                tokio::select! { _ = server.cancel(outgoing) => None, signal = signals.next() => Some(signal) }
            } else { None };
            if let Some(signal) = stopped { (128 + signal, None) } else {
                say(format_args!("{text}; rodando aqui"));
                repeat(&request.argv, &mut entry).await
            }
        }
    };
    note(&entry, auto);
    if let Some(status) = status { die_alike(status); }
    exit(code)
}

/// O verde de lá só vale se o comando não gravou no projeto. `wrote` é `None` quando a máquina não sabe: à mão, quem chamou confere.
fn green(machine: &str, wrote: Option<Vec<String>>, auto: bool) -> End {
    match wrote {
        Some(paths) if !paths.is_empty() => {
            let more = if paths.len() > 3 { " e outros" } else { "" };
            End::Home(Some(FailReason::WroteFiles), format!("o comando gravou {}{more} em {machine}, e isso não volta", paths[..paths.len().min(3)].join(", ")))
        }
        None if auto => End::Home(None, format!("{machine} não soube dizer o que o comando gravou")),
        _ => End::Code(0),
    }
}

fn note(entry: &Entry, auto: bool) {
    if let Err(error) = history::append(&std::env::home_dir().unwrap_or_default(), entry) && !auto {
        say(format_args!("o histórico dos comandos não foi gravado: {error}"));
    }
}

async fn remote(outgoing: &Outgoing, trip: &Trip<'_>, entry: &mut Entry, held: &mut Option<Held>) -> End {
    let (machine, request, server) = (outgoing.machine.as_str(), &outgoing.request, trip.server);
    let began = Instant::now();
    let body = match serde_json::to_string(outgoing) { Ok(body) => body, Err(error) => return End::Home(None, error.to_string()) };
    let accepted = match server.call(reqwest::Method::POST, &[], None, Some(body), trip.limit).await {
        Ok(accepted) => accepted,
        Err(refusal) => {
            let late = refusal.unsure && began.elapsed() >= trip.limit;
            if refusal.unsure {
                if !trip.auto { say(format_args!("{}; confirmando que o comando parou em {machine}", refusal.text)); }
                server.settle(outgoing).await;
            } else if refusal.lost { let _ = server.cancel(outgoing).await; }
            return End::Home(None, if late { format!("o código não chegou a tempo em {machine}") } else { refusal.text });
        }
    };
    let left: Vec<&str> = accepted["left"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !left.is_empty() && !trip.auto { say(format_args!("não foram para {machine}, por parecerem ter senha: {}", left.join(", "))); }
    entry.sent_secs = began.elapsed().as_secs_f64();
    let sent = Instant::now();
    let (mut from, mut heard, mut turn) = (0, uptime(), uptime());
    let mut measured = None;
    let end = loop {
        let answer = server.call(reqwest::Method::GET, &[machine, &request.id, "output"], Some(from), None, Duration::from_secs(30)).await
            .and_then(|answer| serde_json::from_value::<Chunk>(answer).map_err(|error| Refusal { lost: false, unsure: false, text: error.to_string() }));
        let now = uptime();
        // Volta mais longa que o prazo da pergunta: esta máquina dormiu. O resultado pode estar pronto lá, e a rede demora a voltar.
        if now - turn > 45.0 { heard = heard.max(now - ORIGIN_PATIENCE + WAKE_GRACE); }
        turn = now;
        let chunk = match answer {
            Ok(chunk) => chunk,
            Err(refusal) if !refusal.lost => break End::Home(Some(FailReason::LostContact), refusal.text),
            Err(_) if now - heard > ORIGIN_PATIENCE => break End::Home(Some(FailReason::LostContact), format!("sem contato com {machine}")),
            Err(_) => { tokio::time::sleep(RETRY).await; continue; }
        };
        heard = uptime();
        let Some(raw) = chunk.raw() else { break End::Home(Some(FailReason::LostContact), format!("a saída de {machine} veio ilegível")) };
        if let Some(held) = held.as_mut() {
            if let Err(error) = held.keep(&raw, &chunk.status.copy) { break End::Home(Some(FailReason::LostContact), format!("a saída de {machine} não coube aqui ({error})")); }
        } else if print(&raw, &chunk.status.copy, &request.checkout).is_err() { break End::Stopped(SIGPIPE); }
        from = chunk.next;
        if !raw.is_empty() {
            if raw.len() < CHUNK_BYTES / 2 { tokio::time::sleep(GATHER).await; }
            continue;
        }
        entry.installed = chunk.status.installed;
        measured = chunk.status.measured;
        match chunk.status.state {
            RunState::Exited { code: 0 } => break green(machine, chunk.status.wrote, trip.auto),
            RunState::Exited { code } => break End::Code(code),
            RunState::Failed { reason, detail } => break End::Home(Some(reason), explain(machine, reason, &detail)),
            _ => {}
        }
    };
    entry.ran_secs = sent.elapsed().as_secs_f64();
    if let Some(measured) = measured {
        (entry.cold, entry.empty) = (measured.cold, measured.empty);
        entry.waited_secs = Some(measured.copy_wait + measured.turn_wait);
        entry.sent_secs = (entry.sent_secs - measured.copy_wait).max(0.0);
        entry.ran_secs = (entry.ran_secs - measured.turn_wait).max(0.0);
    }
    end
}

fn explain(machine: &str, reason: FailReason, detail: &str) -> String {
    let what = match reason {
        FailReason::Transfer => "não abriu o código enviado",
        FailReason::Prepare => "não preparou a cópia do projeto",
        FailReason::NoTool => "não tem o que o projeto pede",
        FailReason::NoDisk => "ficou sem espaço em disco",
        FailReason::Memory => "ficou sem memória",
        FailReason::LostContact => "perdeu o comando no meio",
        FailReason::Cancelled => "recebeu um cancelamento",
        FailReason::Busy => "está ocupada",
        FailReason::NoScope => "não conseguiu abrir o comando",
        FailReason::WroteFiles => "ficou com arquivos que o comando gravou",
    };
    if detail.is_empty() { format!("{machine} {what}") } else { format!("{machine} {what} ({detail})") }
}

/// A saída nos canais certos, com os caminhos daqui.
fn print(raw: &[u8], copy: &str, checkout: &str) -> std::io::Result<()> {
    let (mut out, mut err) = (std::io::stdout().lock(), std::io::stderr().lock());
    for (channel, bytes) in output::decode(raw).0 {
        let text = replace_root(bytes, copy, checkout);
        match channel { Channel::Out => out.write_all(&text)?, Channel::Err => err.write_all(&text)? }
    }
    out.flush()
}

/// O commit e os arquivos mudados, com tamanho e data, também nos submódulos: diferente, o código mudou.
fn fingerprint(root: &Path) -> Option<String> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hash = DefaultHasher::new();
    for repo in git::tree(root).ok()?.repos {
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git").arg("--no-optional-locks").arg("-C").arg(&repo).args(args).output().ok()?;
            out.status.success().then_some(out.stdout)
        };
        let status = git(&["status", "--porcelain=v1", "-z", "--untracked-files=all"])?;
        // Um repositório de dentro pode ainda não ter commit.
        (git(&["rev-parse", "--verify", "--quiet", "HEAD"]), &status).hash(&mut hash);
        for entry in String::from_utf8_lossy(&status).split('\0') {
            let Some(meta) = entry.get(3..).and_then(|path| std::fs::metadata(repo.join(path)).ok()) else { continue };
            (meta.len(), meta.modified().ok()).hash(&mut hash);
        }
    }
    Some(format!("{:016x}", hash.finish()))
}

fn exit(code: i32) -> ExitCode { u8::try_from(code).unwrap_or(1).into() }

/// O comando como foi pedido, sem o que é só do `remote-run`.
fn command(argv: &[impl AsRef<OsStr>]) -> std::process::Command {
    let mut command = std::process::Command::new(&argv[0]);
    command.args(&argv[1..]).env_remove(carried::AUTO);
    command
}

/// O comando aqui, no lugar deste processo: sinal, saída e código são os dele.
#[cfg(unix)]
fn here(argv: &[impl AsRef<OsStr>]) -> ExitCode {
    let error = std::os::unix::process::CommandExt::exec(&mut command(argv));
    eprintln!("hangar: {}: {error}", argv[0].as_ref().display());
    127.into()
}
#[cfg(not(unix))]
fn here(argv: &[impl AsRef<OsStr>]) -> ExitCode {
    match command(argv).status() {
        Ok(status) => exit(hangar_remote_run::exit_code(status)),
        Err(error) => { eprintln!("hangar: {}: {error}", argv[0].as_ref().display()); 127.into() }
    }
}

/// Como acabou o comando que rodou aqui.
struct Ended {
    status: std::process::ExitStatus,
    /// O comando inteiro, com a espera dentro.
    secs: f64,
    /// `None`: não deu para separar.
    waited: Option<f64>,
}

/// O comando aqui como filho, com a entrada, a saída e o terminal deste processo. `None`: ele não abriu.
async fn child(argv: &[String]) -> Option<Ended> {
    let began = Instant::now();
    let mut signals = Signals::every();
    let mut command = tokio::process::Command::from(command(argv));
    dies_with_us(&mut command);
    let failed = |error: std::io::Error| eprintln!("hangar: {}: {error}", argv[0]);
    let mut child = command.spawn().map_err(failed).ok()?;
    let mut look = tokio::time::interval(LOOK_EVERY);
    look.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let (mut waited, mut looked) = (Some(0.0), Instant::now());
    let mut late: Option<(i32, tokio::time::Instant)> = None;
    let status = loop {
        tokio::select! {
            status = child.wait() => break status.map_err(failed).ok()?,
            signal = signals.next() => if !from_terminal(signal) {
                // Dois seguidos são de propósito: o primeiro não espera mais.
                if let Some((first, _)) = late.replace((signal, tokio::time::Instant::now() + SIGNAL_GRACE)) { forward(&child, first); }
            },
            () = tokio::time::sleep_until(late.map_or_else(tokio::time::Instant::now, |(_, at)| at)), if late.is_some() => {
                if let Some((signal, _)) = late.take() { forward(&child, signal); }
            }
            _ = look.tick() => {
                let since = std::mem::replace(&mut looked, Instant::now()).elapsed();
                waited = add_wait(waited, since, queued(&child));
            }
        }
    };
    Some(Ended { status, secs: began.elapsed().as_secs_f64(), waited: add_wait(waited, looked.elapsed(), Some(false)) })
}

/// Volta muito atrasada é o comando suspenso com Ctrl+Z: o tempo parado não é de compilação nem de fila.
fn add_wait(waited: Option<f64>, since: Duration, queued: Option<bool>) -> Option<f64> {
    if since > LOOK_EVERY * 10 { return None; }
    waited.zip(queued).map(|(secs, queued)| if queued { secs + since.as_secs_f64() } else { secs })
}

/// O comando que fica em casa, anotado como os que saem; este processo acaba como ele.
async fn stay(request: &RunRequest, auto: bool) -> ExitCode {
    let at = hangar_machine_move::now();
    let Some(Ended { status, secs, waited }) = child(&request.argv).await else { return 127.into() };
    let code = hangar_remote_run::exit_code(status);
    let tool = tool_of(request);
    if tool != Tool::Pinned || code != PINNED_REFUSED {
        note(&Entry {
            at,
            command: command_of(request),
            filtered: history::filtered(&request.argv),
            waited_secs: waited,
            ran_secs: (secs - waited.unwrap_or(0.0)).max(0.0),
            here: Some(code),
            reason: not_its_fault(tool, code),
            ..Entry::default()
        }, auto);
    }
    die_alike(status);
    exit(code)
}

/// Encerrado de fora (HUP, INT, QUIT, KILL ou TERM) ou sem a vez: o código não diz nada do comando.
fn not_its_fault(tool: Tool, code: i32) -> Option<FailReason> {
    match code {
        129 | 130 | 131 | 137 | 143 => Some(FailReason::Cancelled),
        PINNED_BUSY if tool == Tool::Pinned => Some(FailReason::Busy),
        _ => None,
    }
}

/// Está parado na fila. `None`: não deu para ver, e o tempo dele não serve de medida.
#[cfg(target_os = "linux")]
fn queued(child: &tokio::process::Child) -> Option<bool> {
    hangar_remote_run::locks::waits(child.id()?, &hangar_remote_run::turn::machine_lock()).ok()
}
#[cfg(not(target_os = "linux"))]
fn queued(_: &tokio::process::Child) -> Option<bool> { None }

/// Morto este processo sem poder avisar, o comando não fica para trás.
#[cfg(target_os = "linux")]
fn dies_with_us(command: &mut tokio::process::Command) {
    // SAFETY: entre o fork e o exec só há uma chamada de sistema, que não aloca.
    unsafe { command.pre_exec(|| { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong); Ok(()) }) };
}
#[cfg(not(target_os = "linux"))]
fn dies_with_us(_: &mut tokio::process::Command) {}

/// Morre do mesmo sinal que o comando: é assim que o laço de um script sabe parar no Ctrl+C.
#[cfg(unix)]
fn die_alike(status: std::process::ExitStatus) {
    let Some(signal @ (libc::SIGHUP | libc::SIGINT | libc::SIGTERM)) = std::os::unix::process::ExitStatusExt::signal(&status) else { return };
    // SAFETY: só devolve o tratador padrão e envia o sinal a este processo.
    unsafe { libc::signal(signal, libc::SIG_DFL); libc::raise(signal); }
}
#[cfg(not(unix))]
fn die_alike(_: std::process::ExitStatus) {}

/// O comando aqui depois de ter ido a outra máquina.
async fn repeat(argv: &[String], entry: &mut Entry) -> (i32, Option<std::process::ExitStatus>) {
    let Some(ended) = child(argv).await else { return (127, None) };
    let code = hangar_remote_run::exit_code(ended.status);
    entry.here = Some(code);
    (code, Some(ended.status))
}

/// O Ctrl+C e o Ctrl+\ do terminal já chegam ao filho, que está no mesmo grupo.
#[cfg(unix)]
fn from_terminal(signal: i32) -> bool {
    // SAFETY: as duas só consultam o grupo de processos.
    let in_front = |tty: std::fs::File| unsafe { libc::tcgetpgrp(std::os::fd::AsRawFd::as_raw_fd(&tty)) == libc::getpgrp() };
    matches!(signal, libc::SIGINT | libc::SIGQUIT) && std::fs::File::open("/dev/tty").is_ok_and(in_front)
}
#[cfg(not(unix))]
fn from_terminal(_: i32) -> bool { true }

#[cfg(unix)]
fn forward(child: &tokio::process::Child, signal: i32) {
    let Some(pid) = child.id().and_then(|pid| i32::try_from(pid).ok()) else { return };
    // SAFETY: só envia um sinal; o filho ainda não foi recolhido, e o pid é dele.
    unsafe { libc::kill(pid, signal) };
}
#[cfg(not(unix))]
fn forward(_: &tokio::process::Child, _: i32) {}

#[cfg(unix)]
struct Signals(Vec<(i32, tokio::signal::unix::Signal)>);
#[cfg(unix)]
impl Signals {
    /// Menos os que o shell mandou ignorar (`nohup`, `&`): com um tratador aqui, o comando daqui deixaria de ignorá-los.
    fn of(kinds: &[i32]) -> impl Iterator<Item = std::io::Result<(i32, tokio::signal::unix::Signal)>> {
        use tokio::signal::unix::{SignalKind, signal};
        kinds.iter().filter(|kind| !ignored(**kind)).map(|kind| signal(SignalKind::from_raw(*kind)).map(|signal| (*kind, signal)))
    }
    fn new() -> std::io::Result<Self> { Self::of(&[libc::SIGHUP, libc::SIGINT, libc::SIGTERM]).collect::<std::io::Result<_>>().map(Self) }
    /// Também os que encerrariam este processo com o comando ainda rodando.
    fn every() -> Self { Self(Self::of(&[libc::SIGHUP, libc::SIGINT, libc::SIGQUIT, libc::SIGTERM]).filter_map(Result::ok).collect()) }
    async fn next(&mut self) -> i32 {
        std::future::poll_fn(|cx| {
            self.0.iter_mut().find_map(|(kind, signal)| signal.poll_recv(cx).is_ready().then_some(*kind)).map_or(std::task::Poll::Pending, std::task::Poll::Ready)
        }).await
    }
}
#[cfg(unix)]
fn ignored(signal: i32) -> bool {
    // SAFETY: sem tratador novo, só lê o atual; a estrutura zerada é válida.
    unsafe {
        let mut current: libc::sigaction = std::mem::zeroed();
        libc::sigaction(signal, std::ptr::null(), &mut current) == 0 && current.sa_sigaction == libc::SIG_IGN
    }
}
#[cfg(not(unix))]
struct Signals;
#[cfg(not(unix))]
impl Signals {
    fn new() -> std::io::Result<Self> { Ok(Self) }
    fn every() -> Self { Self }
    async fn next(&mut self) -> i32 { let _ = tokio::signal::ctrl_c().await; 2 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_green_that_left_files_behind_is_not_one() {
        let end = |wrote: Option<&[&str]>, auto: bool| green("nb", wrote.map(|paths| paths.iter().map(|path| (*path).to_owned()).collect()), auto);
        for auto in [false, true] {
            assert!(matches!(end(Some(&[]), auto), End::Code(0)));
            let End::Home(Some(FailReason::WroteFiles), why) = end(Some(&["a", "b", "c", "d"]), auto) else { panic!("repete aqui") };
            assert_eq!(why, "o comando gravou a, b, c e outros em nb, e isso não volta");
        }
        // À mão, a máquina de uma versão anterior continua valendo.
        assert!(matches!(end(None, false), End::Code(0)) && matches!(end(None, true), End::Home(None, _)));
    }

    #[test]
    fn a_machine_that_does_not_tell_what_was_written_is_out() {
        let answer = |reports_writes: bool| Answer { machine: "nb".into(), offer: Some(Offer { reports_writes, ..Offer::default() }) };
        let mut answers = [answer(true), answer(false), Answer { machine: "pc".into(), offer: None }];
        only_who_reports(&mut answers);
        assert_eq!(answers.map(|answer| answer.offer.map(|offer| offer.refused)), [Some(None), Some(Some(Refused::Outdated)), None]);
    }

    #[test]
    fn the_sending_has_the_time_of_the_command_at_home_besides_the_wait_already_accepted() {
        let away = |expected: Option<(f64, f64)>| Away { machine: "nb".into(), max_wait_secs: 15, expected };
        assert_eq!(send_limit(&away(Some((100.0, 400.0)))), Duration::from_secs(415));
        for unknown in [None, Some((1.0, f64::INFINITY)), Some((1.0, -1.0))] { assert_eq!(send_limit(&away(unknown)), Duration::from_secs(75), "{unknown:?}"); }
    }

    #[tokio::test]
    async fn code_that_does_not_arrive_in_time_is_cancelled_there_and_the_command_comes_back() {
        use axum::routing::post;
        let cancels = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let seen = cancels.clone();
        let router = axum::Router::new()
            .route("/api/remote-runs/outgoing", post(std::future::pending::<String>))
            .route("/api/remote-runs/outgoing/{machine}/{id}/cancel", post(move || { seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst); async { "{}" } }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let serving = tokio::spawn(async move { axum::serve(listener, router).await.unwrap(); });
        let server = Server { http: hangar_core::net::http_client().no_proxy().build().unwrap(), base: reqwest::Url::parse(&base).unwrap(), token: "t".into() };
        let request = RunRequest {
            id: "a".repeat(32), from: String::new(), origin: String::new(), project: None, checkout: "/p".into(), argv: vec!["cargo".into(), "test".into()],
            cwd_rel: String::new(), env: Vec::new(), toolchain: String::new(), channel: None, max_wait_secs: None,
        };
        let outgoing = Outgoing { machine: "other".into(), request };
        let mut entry = Entry { machine: "other".into(), ..Entry::default() };
        // A outra ponta nunca responde: o prazo curto só vence.
        let trip = Trip { server: &server, auto: true, limit: Duration::from_millis(50), programs: &[] };
        let End::Home(None, why) = remote(&outgoing, &trip, &mut entry, &mut None).await else { panic!("roda aqui") };
        serving.abort();
        assert_eq!(why, "o código não chegou a tempo em other");
        assert_eq!((cancels.load(std::sync::atomic::Ordering::SeqCst), entry.machine.as_str(), entry.there), (1, "other", None));
    }

    #[test]
    fn a_process_that_cannot_gain_privileges_is_in_a_sandbox() {
        assert!(no_new_privileges("Name:\tcargo\nNoNewPrivs:\t1\nSeccomp:\t2\n"));
        assert!(!no_new_privileges("Name:\tcargo\nNoNewPrivs:\t0\nSeccomp:\t1\n") && !no_new_privileges(""));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_output_kept_comes_back_in_order_with_its_channels() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("output");
        let log = output::Log::create(&path).unwrap();
        let long = "x".repeat(60_000);
        let mut wanted = Vec::new();
        for at in 0..20 {
            let (channel, text) = (if at % 2 == 0 { Channel::Out } else { Channel::Err }, format!("{at} {long}\n"));
            log.write(channel, text.as_bytes()).unwrap();
            wanted.push((channel, text.into_bytes()));
        }
        let mut held = Held::inside(dir.path()).unwrap();
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "sem nome no disco");
        let raw = std::fs::read(&path).unwrap();
        for part in raw.chunks(100_000) { held.keep(part, "/c/app").unwrap(); }
        let mut seen = Vec::new();
        held.show(|raw, copy| {
            assert_eq!(copy, "/c/app");
            seen.extend(output::decode(raw).0.into_iter().map(|(channel, bytes)| (channel, bytes.to_vec())));
            Ok(())
        }).unwrap();
        assert!(seen == wanted);
        assert!(held.show(|_, _| Err(std::io::ErrorKind::BrokenPipe.into())).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_cheap_key_is_the_one_of_the_whole_request() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git").arg("-C").arg(&root).args(args).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        };
        git(&["init", "-q"]);
        let inside = root.join("crates");
        std::fs::create_dir(&inside).unwrap();
        let argv = ["cargo", "test", "-p", "a"].map(str::to_owned);
        let whole = |origin: &str, project: Option<String>| {
            let keyed = keyed(&argv, &inside).unwrap();
            command_of(&RunRequest { id: "a".repeat(32), origin: origin.into(), project, env: vec![("CI".into(), "1".into())], toolchain: "cargo 1".into(), max_wait_secs: Some(1), ..keyed })
        };
        let cheap = || command_of(&keyed(&argv, &inside).unwrap());
        assert_eq!(cheap(), whole("", Some(root.to_str().unwrap().to_owned())));
        git(&["remote", "add", "origin", "https://example.com/a/b.git"]);
        let origin = "https://example.com/a/b.git";
        // Com submódulo o pedido vai sem `origin`, e o endereço fica no nome do projeto.
        for (sent, project) in [(origin, None), (origin, Some(origin.to_owned())), ("", Some(origin.to_owned()))] { assert_eq!(cheap(), whole(sent, project)); }
        assert!(keyed(&argv, Path::new("/")).is_none());
    }

    #[test]
    fn every_failure_says_which_machine_and_why() {
        assert_eq!(explain("nb", FailReason::Memory, ""), "nb ficou sem memória");
        assert_eq!(explain("nb", FailReason::NoTool, "esta máquina tem cargo 1"), "nb não tem o que o projeto pede (esta máquina tem cargo 1)");
    }

    #[test]
    fn a_suspended_command_is_no_measure() {
        assert_eq!(add_wait(Some(1.0), LOOK_EVERY, Some(true)), Some(1.5));
        assert_eq!(add_wait(Some(1.0), LOOK_EVERY, Some(false)), Some(1.0));
        assert_eq!(add_wait(Some(1.0), LOOK_EVERY, None), None);
        assert_eq!(add_wait(Some(1.0), Duration::from_secs(600), Some(false)), None);
        assert_eq!(add_wait(None, LOOK_EVERY, Some(true)), None, "não volta a servir");
    }

    #[test]
    fn a_run_ended_from_outside_is_not_a_failure_of_the_command() {
        for code in [129, 130, 131, 137, 143] { assert_eq!(not_its_fault(Tool::Cargo, code), Some(FailReason::Cancelled), "{code}"); }
        assert_eq!((not_its_fault(Tool::Cargo, 101), not_its_fault(Tool::Cargo, PINNED_BUSY)), (None, None));
        assert_eq!(not_its_fault(Tool::Pinned, PINNED_BUSY), Some(FailReason::Busy));
    }

    #[test]
    fn an_edit_changes_the_fingerprint_and_reading_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git").arg("-C").arg(dir.path())
                .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"])
                .args(args).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        };
        git(&["init", "-q"]);
        std::fs::write(dir.path().join("a.rs"), "um").unwrap();
        git(&["add", "a.rs"]);
        git(&["commit", "-qm", "um"]);
        let first = fingerprint(dir.path());
        assert!(first.is_some());
        assert_eq!(fingerprint(dir.path()), first);
        std::fs::write(dir.path().join("a.rs"), "dois!").unwrap();
        let edited = fingerprint(dir.path());
        assert_ne!(edited, first);
        // Já estava mudado e mudou de novo: a lista do git é a mesma.
        std::fs::write(dir.path().join("a.rs"), "dois e meio").unwrap();
        assert_ne!(fingerprint(dir.path()), edited);
        // O repositório de cima só diz que a pasta está lá.
        let inner = dir.path().join("inner");
        std::fs::create_dir(&inner).unwrap();
        git(&["init", "-q", "inner"]);
        std::fs::write(inner.join("b.rs"), "um").unwrap();
        let nested = fingerprint(dir.path());
        assert!(nested.is_some());
        std::fs::write(inner.join("b.rs"), "dois!").unwrap();
        assert_ne!(fingerprint(dir.path()), nested);
    }
}
