//! `hangar-server remote-run -- cargo test …`: roda na máquina que termina antes, ou na de `--machine <id>`, como se fosse
//! aqui. Qualquer dúvida ou falha volta para cá, e todo resultado vermelho de lá é repetido aqui antes de valer.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use hangar_machine_move::git;
use hangar_remote_run::choose::{self, Away};
use hangar_remote_run::eligible::{self, Tool};
use hangar_remote_run::history::{self, Entry};
use hangar_remote_run::output::{self, Channel};
use hangar_remote_run::paths::replace_root;
use hangar_remote_run::protocol::{Answer, CHUNK_BYTES, Chunk, FailReason, Outgoing, RunRequest, RunState};
use hangar_remote_run::{ORIGIN_PATIENCE, carried, packages, uptime};
use serde_json::Value;

const USAGE: &str = "uso: hangar-server remote-run [--machine <máquina>] -- <comando>";
/// Saída falante vem em blocos, e não num pedido por linha.
const GATHER: Duration = Duration::from_millis(100);
const RETRY: Duration = Duration::from_secs(2);
/// Acima do que o servidor daqui dá às outras máquinas para responderem.
const ASK_LIMIT: Duration = Duration::from_secs(6);
/// De quanto em quanto se confere se o comando daqui está na fila.
const LOOK_EVERY: Duration = Duration::from_millis(500);
/// Segundos para a rede voltar depois que esta máquina dorme.
const WAKE_GRACE: f64 = 30.0;

pub fn cli(args: &[String]) -> ExitCode {
    let (machine, argv) = match args {
        [flag, machine, sep, argv @ ..] if flag == "--machine" && sep == "--" && !argv.is_empty() => (Some(machine), argv),
        [sep, argv @ ..] if sep == "--" && !argv.is_empty() => (None, argv),
        _ => { eprintln!("{USAGE}"); return 2.into(); }
    };
    // Eles já chegaram trocados: nem lá nem aqui rodaria o comando pedido.
    if std::env::args_os().any(|arg| arg.to_str().is_none()) { eprintln!("hangar: remote-run só aceita argumentos em UTF-8"); return 2.into(); }
    let request = match prepare(argv) {
        Ok(request) => request,
        Err(why) => { eprintln!("hangar: {why}; rodando aqui"); return here(argv); }
    };
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => { eprintln!("hangar: {error}; rodando aqui"); return here(argv); }
    };
    runtime.block_on(async {
        match (machine, Server::local()) {
            (Some(machine), Ok(server)) => run(&Outgoing { machine: machine.clone(), request }, &server).await,
            (Some(_), Err(why)) => { eprintln!("hangar: {why}; rodando aqui"); here(argv) }
            (None, server) => fastest(request, server).await,
        }
    })
}

/// Sem máquina pedida, vai para quem termina antes. Erro na escolha nunca impede o comando: ele fica aqui.
async fn fastest(request: RunRequest, server: Result<Server, String>) -> ExitCode {
    match decide(&request, server).await {
        Ok((away, server)) => {
            eprintln!("hangar: {away}; rodando em {}", away.machine);
            run(&Outgoing { request: RunRequest { max_wait_secs: Some(away.max_wait_secs), ..request }, machine: away.machine }, &server).await
        }
        Err(why) => { eprintln!("hangar: {why}; rodando aqui"); stay(&request).await }
    }
}

async fn decide(request: &RunRequest, server: Result<Server, String>) -> Result<(Away, Server), String> {
    let home = std::env::home_dir().unwrap_or_default();
    let command = command_of(request);
    let history = history::read(&home).map_err(|error| format!("o histórico dos comandos não se lê ({error})"))?;
    let this = this_machine(&home, tool_of(request)).map_err(|error| format!("a fila desta máquina não se lê ({error})"))?;
    let now = hangar_machine_move::now();
    if let Some(stay) = choose::stays(&history, &command, now, &this) { return Err(stay.to_string()); }
    let server = server?;
    let body = serde_json::to_string(request).map_err(|error| error.to_string())?;
    let answers = server.call(reqwest::Method::POST, &["offers"], None, Some(body), ASK_LIMIT).await.map_err(|refusal| refusal.text)?;
    let answers: Vec<Answer> = serde_json::from_value(answers).map_err(|error| error.to_string())?;
    choose::choose(&history, &command, now, &this, &answers).map(|away| (away, server)).map_err(|stay| stay.to_string())
}

#[cfg(target_os = "linux")]
fn this_machine(home: &Path, tool: Tool) -> std::io::Result<choose::Home> {
    use hangar_remote_run::turn;
    Ok(choose::Home { slot: turn::vacancy(home, &turn::machine_lock(), None, uptime())?, queues: tool == Tool::Pinned })
}
#[cfg(not(target_os = "linux"))]
fn this_machine(_: &Path, _: Tool) -> std::io::Result<choose::Home> { Err(std::io::ErrorKind::Unsupported.into()) }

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

/// O pedido, ou por que o comando fica aqui.
fn prepare(argv: &[String]) -> Result<RunRequest, String> {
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
    if let Some(name) = carried::left_behind(&vars, &shells_above(), |name| git::mentions(&root, name, &["*.rs", "*.toml"]).unwrap_or(true)) { return Err(format!("a variável {name} não vai para outra máquina")); }
    let folder = tool.folder(&root, &cwd);
    let cargo_home = eligible::cargo_home(&std::env::home_dir().unwrap_or_default());
    if let Some(stay) = eligible::outside_config(&cargo_home, &root, &folder, |path| git::ignored(&root, path).unwrap_or(true)) { return Err(stay.to_string()); }
    git::check(&root).map_err(|error| error.detail)?;
    let metadata = metadata(argv, &folder)?;
    if let Some(stay) = eligible::outside_package(&metadata, &root) { return Err(stay.to_string()); }
    // Sem o `Cargo.lock` daqui, lá o cargo escolheria outras versões das dependências.
    let lock = Path::new(metadata["workspace_root"].as_str().unwrap_or_default()).join("Cargo.lock");
    if lock.exists() && git::ignored(&root, &lock).unwrap_or(true) { return Err("o Cargo.lock é ignorado pelo git e não vai para outra máquina".into()); }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let text = |path: &Path| path.to_str().map(str::to_owned).ok_or("o caminho do projeto não é texto");
    Ok(RunRequest {
        id: hangar_core::ids::random_hex(16),
        from: String::new(),
        origin: git::origin_url(&root).map_err(|error| error.detail)?,
        checkout: text(&root)?,
        cwd_rel: text(cwd.strip_prefix(&root).map_err(|error| error.to_string())?)?,
        argv: argv.to_vec(),
        env: carried::select(vars.into_iter()),
        toolchain: eligible::cargo_version(argv, &folder, &path, true).map_err(|error| error.to_string())?,
        max_wait_secs: None,
    })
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
        let (Ok(raw), Ok(stat)) = (std::fs::read(format!("/proc/{pid}/environ")), std::fs::read_to_string(format!("/proc/{pid}/stat"))) else { break };
        // `pid (nome) estado pai …`, e o nome pode ter espaço e parêntese.
        let Some((name, rest)) = stat.split_once('(').and_then(|(_, rest)| rest.rsplit_once(')')) else { break };
        // Um script leva o nome do arquivo dele, e o executável trocado com a sessão aberta ganha um sufixo: vale qualquer um dos dois.
        let program = std::fs::read_link(format!("/proc/{pid}/exe")).ok().and_then(|exe| Some(exe.file_name()?.to_string_lossy().into_owned())).unwrap_or_default();
        let is_one_of = |list: &[&str]| list.contains(&name) || list.contains(&program.trim_end_matches(" (deleted)"));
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
        pid = rest.split_whitespace().nth(1).and_then(|pid| pid.parse().ok()).unwrap_or(0);
    }
    if found.is_empty() { found.push(Vec::new()); }
    found
}
#[cfg(not(target_os = "linux"))]
fn shells_above() -> Vec<Vec<(String, String)>> { Vec::new() }

/// O `cargo metadata` do mesmo projeto que o comando compila.
fn metadata(argv: &[String], folder: &Path) -> Result<Value, String> {
    let own = || argv.iter().take_while(|arg| *arg != "--");
    let manifest = own().skip_while(|arg| *arg != "--manifest-path").nth(1).map(String::as_str)
        .or_else(|| own().find_map(|arg| arg.strip_prefix("--manifest-path=")));
    let mut command = std::process::Command::new("cargo");
    command.args(eligible::toolchain_arg(argv)).args(["metadata", "--format-version", "1"])
        // Sem elas, o metadata atualizaria o Cargo.lock que o comando exige intacto.
        .args(own().filter(|arg| matches!(arg.as_str(), "--locked" | "--frozen" | "--offline"))).current_dir(folder);
    if let Some(manifest) = manifest { command.args(["--manifest-path", manifest]); }
    let out = command.stdin(std::process::Stdio::null()).output().map_err(|error| format!("cargo metadata: {error}"))?;
    if !out.status.success() { return Err("o cargo metadata falhou".into()); }
    serde_json::from_slice(&out.stdout).map_err(|error| format!("cargo metadata: {error}"))
}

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

async fn run(outgoing: &Outgoing, server: &Server) -> ExitCode {
    let request = &outgoing.request;
    let mut signals = match Signals::new() { Ok(signals) => signals, Err(error) => { eprintln!("hangar: {error}; rodando aqui"); return here(&request.argv); } };
    let mut entry = Entry {
        at: hangar_machine_move::now(),
        machine: outgoing.machine.clone(),
        command: command_of(request),
        ..Entry::default()
    };
    let root = PathBuf::from(&request.checkout);
    let before = fingerprint(&root);
    let ended = tokio::select! {
        end = remote(outgoing, server, &mut entry) => end,
        signal = signals.next() => End::Stopped(signal),
    };
    let code = match ended {
        End::Stopped(signal) => {
            let _ = server.cancel(outgoing).await;
            entry.reason = Some(FailReason::Cancelled);
            128 + signal
        }
        End::Code(0) => {
            entry.there = Some(0);
            entry.changed = before != fingerprint(&root);
            if entry.changed { eprintln!("hangar: o código mudou enquanto o comando rodava; o resultado vale para a versão enviada"); }
            0
        }
        End::Code(code) => {
            entry.there = Some(code);
            eprintln!("hangar: falhou em {} (código {code}); repetindo aqui para confirmar", outgoing.machine);
            repeat(&request.argv, &mut signals, &mut entry).await
        }
        End::Home(reason, text) => {
            // A resposta pode ter se perdido com o pedido chegando: lá o contato se renova e o comando seguiria junto com o daqui.
            entry.reason = reason;
            let stopped = if reason == Some(FailReason::LostContact) {
                tokio::select! { _ = server.cancel(outgoing) => None, signal = signals.next() => Some(signal) }
            } else { None };
            if let Some(signal) = stopped { 128 + signal } else {
                eprintln!("hangar: {text}; rodando aqui");
                repeat(&request.argv, &mut signals, &mut entry).await
            }
        }
    };
    note(&entry);
    exit(code)
}

fn note(entry: &Entry) {
    if let Err(error) = history::append(&std::env::home_dir().unwrap_or_default(), entry) {
        eprintln!("hangar: o histórico dos comandos não foi gravado: {error}");
    }
}

async fn remote(outgoing: &Outgoing, server: &Server, entry: &mut Entry) -> End {
    let (machine, request) = (outgoing.machine.as_str(), &outgoing.request);
    let began = Instant::now();
    let body = match serde_json::to_string(outgoing) { Ok(body) => body, Err(error) => return End::Home(None, error.to_string()) };
    // A outra máquina pode esperar outro comando sair da cópia; quem desiste é a pessoa, com Ctrl+C.
    let accepted = match server.call(reqwest::Method::POST, &[], None, Some(body), Duration::from_secs(24 * 3600)).await {
        Ok(accepted) => accepted,
        Err(refusal) => {
            if refusal.unsure {
                eprintln!("hangar: {}; confirmando que o comando parou em {machine}", refusal.text);
                server.settle(outgoing).await;
            } else if refusal.lost { let _ = server.cancel(outgoing).await; }
            return End::Home(None, refusal.text);
        }
    };
    let left: Vec<&str> = accepted["left"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !left.is_empty() { eprintln!("hangar: não foram para {machine}, por parecerem ter senha: {}", left.join(", ")); }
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
        if print(&raw, &chunk.status.copy, &request.checkout).is_err() { break End::Stopped(SIGPIPE); }
        from = chunk.next;
        if !raw.is_empty() {
            if raw.len() < CHUNK_BYTES / 2 { tokio::time::sleep(GATHER).await; }
            continue;
        }
        entry.installed = chunk.status.installed;
        measured = chunk.status.measured;
        match chunk.status.state {
            RunState::Exited { code } => break End::Code(code),
            RunState::Failed { reason, detail } => break End::Home(Some(reason), explain(machine, reason, &detail)),
            _ => {}
        }
    };
    entry.ran_secs = sent.elapsed().as_secs_f64();
    if let Some(measured) = measured {
        entry.cold = measured.cold;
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

/// O commit e os arquivos mudados, com tamanho e data: diferente, o código mudou.
fn fingerprint(root: &Path) -> Option<String> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git").arg("--no-optional-locks").arg("-C").arg(root).args(args).output().ok()?;
        out.status.success().then_some(out.stdout)
    };
    let status = git(&["status", "--porcelain=v1", "-z", "--untracked-files=all"])?;
    let mut hash = DefaultHasher::new();
    (git(&["rev-parse", "HEAD"])?, &status).hash(&mut hash);
    for entry in String::from_utf8_lossy(&status).split('\0') {
        let Some(meta) = entry.get(3..).and_then(|path| std::fs::metadata(root.join(path)).ok()) else { continue };
        (meta.len(), meta.modified().ok()).hash(&mut hash);
    }
    Some(format!("{:016x}", hash.finish()))
}

fn exit(code: i32) -> ExitCode { u8::try_from(code).unwrap_or(1).into() }

/// O comando aqui, no lugar deste processo: sinal, saída e código são os dele.
#[cfg(unix)]
fn here(argv: &[String]) -> ExitCode {
    let error = std::os::unix::process::CommandExt::exec(std::process::Command::new(&argv[0]).args(&argv[1..]));
    eprintln!("hangar: {}: {error}", argv[0]);
    127.into()
}
#[cfg(not(unix))]
fn here(argv: &[String]) -> ExitCode {
    match std::process::Command::new(&argv[0]).args(&argv[1..]).status() {
        Ok(status) => exit(hangar_remote_run::exit_code(status)),
        Err(error) => { eprintln!("hangar: {}: {error}", argv[0]); 127.into() }
    }
}

/// O comando aqui como filho, para anotar quanto ele leva. Entrada, saída e terminal são os deste processo, que acaba como ele.
async fn stay(request: &RunRequest) -> ExitCode {
    let argv = &request.argv;
    let (at, began) = (hangar_machine_move::now(), Instant::now());
    let mut command = tokio::process::Command::new(&argv[0]);
    command.args(&argv[1..]);
    dies_with_us(&mut command);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => { eprintln!("hangar: {}: {error}", argv[0]); return 127.into(); }
    };
    // Só agora: instalado antes, o tratador tiraria do filho o sinal que o shell mandou ignorar (`nohup`, `&`).
    let mut signals = Signals::every();
    let (mut waited, mut looked, mut look) = (Some(0.0), Instant::now(), tokio::time::interval(LOOK_EVERY));
    let status = loop {
        tokio::select! {
            status = child.wait() => break status,
            signal = signals.next() => forward(&child, signal),
            _ = look.tick() => {
                let since = std::mem::replace(&mut looked, Instant::now()).elapsed().as_secs_f64();
                waited = waited.zip(queued(&child)).map(|(secs, queued)| if queued { secs + since } else { secs });
            }
        }
    };
    let code = match &status { Ok(status) => hangar_remote_run::exit_code(*status), Err(error) => { eprintln!("hangar: {error}"); 1 } };
    note(&Entry {
        at,
        command: command_of(request),
        waited_secs: waited,
        ran_secs: (began.elapsed().as_secs_f64() - waited.unwrap_or(0.0)).max(0.0),
        here: Some(code),
        // Encerrado de fora (HUP, INT ou TERM): não é falha do comando.
        reason: matches!(code, 129 | 130 | 143).then_some(FailReason::Cancelled),
        ..Entry::default()
    });
    if let Ok(status) = status { die_alike(status); }
    exit(code)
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

/// O comando aqui depois de ter ido a outra máquina: este processo fica para anotar o resultado.
async fn repeat(argv: &[String], signals: &mut Signals, entry: &mut Entry) -> i32 {
    let mut child = match tokio::process::Command::new(&argv[0]).args(&argv[1..]).spawn() {
        Ok(child) => child,
        Err(error) => { eprintln!("hangar: {}: {error}", argv[0]); return 127; }
    };
    let status = loop {
        tokio::select! {
            status = child.wait() => break status,
            signal = signals.next() => forward(&child, signal),
        }
    };
    let code = match status { Ok(status) => hangar_remote_run::exit_code(status), Err(error) => { eprintln!("hangar: {error}"); 1 } };
    entry.here = Some(code);
    code
}

#[cfg(unix)]
fn forward(child: &tokio::process::Child, signal: i32) {
    // O Ctrl+C e o Ctrl+\ do terminal já chegam ao filho, que está no mesmo grupo: dois encerram os testes à força.
    let terminal = std::fs::File::open("/dev/tty").ok();
    // SAFETY: as duas só consultam o grupo de processos.
    let in_front = terminal.is_some_and(|tty| unsafe { libc::tcgetpgrp(std::os::fd::AsRawFd::as_raw_fd(&tty)) == libc::getpgrp() });
    if matches!(signal, libc::SIGINT | libc::SIGQUIT) && in_front { return; }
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
    fn listen(kind: i32) -> std::io::Result<(i32, tokio::signal::unix::Signal)> {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::from_raw(kind)).map(|signal| (kind, signal))
    }
    fn new() -> std::io::Result<Self> { [libc::SIGINT, libc::SIGTERM].into_iter().map(Self::listen).collect::<std::io::Result<_>>().map(Self) }
    /// Também os que encerrariam este processo com o comando ainda rodando.
    fn every() -> Self { Self([libc::SIGHUP, libc::SIGINT, libc::SIGQUIT, libc::SIGTERM].into_iter().filter_map(|kind| Self::listen(kind).ok()).collect()) }
    async fn next(&mut self) -> i32 {
        std::future::poll_fn(|cx| {
            self.0.iter_mut().find_map(|(kind, signal)| signal.poll_recv(cx).is_ready().then_some(*kind)).map_or(std::task::Poll::Pending, std::task::Poll::Ready)
        }).await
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
    fn every_failure_says_which_machine_and_why() {
        assert_eq!(explain("nb", FailReason::Memory, ""), "nb ficou sem memória");
        assert_eq!(explain("nb", FailReason::NoTool, "esta máquina tem cargo 1"), "nb não tem o que o projeto pede (esta máquina tem cargo 1)");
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
    }
}
