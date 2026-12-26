//! O executor destacado: `hangar-server update --run|--restart|--dev`. Roda num processo só dele, com
//! runtime próprio, fora do serviço que ele reinicia: Linux num escopo transiente do systemd e em
//! sessão própria (o `systemctl --user restart` mata o cgroup inteiro da unit); Windows fora do Job
//! do lançador (`CREATE_BREAKAWAY_FROM_JOB`), em grupo próprio e sem janela. O binário é o do
//! servidor que o lançou, pelo caminho real da versão: a troca do `current` não o tira de baixo.
//!
//!   hangar-server update --run [--origin manual|auto] [--channel <canal>] [--listen <ip:porta>]
//!   hangar-server update --restart --request-id <id> [--listen <ip:porta>]
//!   hangar-server update --dev [--listen <ip:porta>]
//!   hangar-server update --dev-mode-on <checkout> | --dev-mode-off [--listen <ip:porta>]
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use serde_json::json;

use super::dev_mode::Request as DevRequest;
use super::restart::{SystemRestarter, Topology};
use super::stop_intent::RestartIntent;
use hangar_api::status::ExitKind;
use super::{HealthProbe, Layout, Outcome, Reading, Release, Restarter, Settings, StateFile, UpdateLock};
use crate::accounts::environment::AccountEnvironment;

/// Quem pediu a atualização: a pessoa (rota da tela, linha de comando) ou a verificação periódica.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin { Manual, Auto }

impl Origin {
    /// O nome que o `estado.json` grava em `origem` e o `--origin` leva.
    pub fn as_str(self) -> &'static str {
        match self { Origin::Manual => "manual", Origin::Auto => "auto" }
    }

    fn parse(value: &str) -> Result<Origin, String> {
        match value {
            "manual" => Ok(Origin::Manual),
            "auto" => Ok(Origin::Auto),
            other => Err(format!("--origin inválido: {other}")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Task {
    /// Pacote: índice, download, passos, troca, reinício e prova.
    Update { channel: Option<String>, origin: Origin },
    /// Só reinicia; `request_id` liga o desfecho ao pedido da tela.
    Restart { request_id: String },
    /// Modo desenvolvedor: `git pull --ff-only` no checkout e reinício.
    Dev,
    /// Liga ou desliga o modo desenvolvedor, como o `hangar-server dev-mode`.
    DevMode(DevRequest),
    /// A migração para o pacote depois do aviso aceito na tela, como o `hangar-server migrate-package`.
    Migrate { checkout: Option<PathBuf> },
}

/// O que o `estado.json` grava em `tarefa`; o relatório automático traduz pelos mesmos nomes.
pub(crate) const TASK_UPDATE: &str = "atualizacao";
pub(crate) const TASK_RESTART: &str = "reinicio";
pub(crate) const TASK_DEV_MODE_ON: &str = "modo_desenvolvedor";
pub(crate) const TASK_DEV_MODE_OFF: &str = "modo_pacote";
pub(crate) const TASK_MIGRATE: &str = "migracao";

impl Task {
    /// O que o `estado.json` grava em `tarefa`: o relatório da falha diz qual foi a rodada.
    pub fn state_name(&self) -> &'static str {
        match self {
            Task::Update { .. } | Task::Dev => TASK_UPDATE,
            Task::Restart { .. } => TASK_RESTART,
            Task::DevMode(DevRequest::On(_)) => TASK_DEV_MODE_ON,
            Task::DevMode(DevRequest::Off) => TASK_DEV_MODE_OFF,
            Task::Migrate { .. } => TASK_MIGRATE,
        }
    }
}

/// O estado é mesclado: sem zerar estes, a rodada nova herdaria a versão e o commit da anterior, o
/// relatório os citaria e a subida leria um reinício como a atualização de antes (`versao_para`).
const ROUND_KEYS: [&str; 4] = ["versao_de", "versao_para", "commit_de", "commit_para"];

/// O começo de uma rodada no estado: `ROUND_KEYS` zerados e a `tarefa`, com `fields` por cima.
pub(crate) fn round_start(tarefa: &str, fields: serde_json::Value) -> serde_json::Value {
    let mut round: serde_json::Map<String, serde_json::Value> =
        ROUND_KEYS.iter().map(|key| ((*key).to_owned(), serde_json::Value::Null)).collect();
    round.insert("tarefa".into(), tarefa.into());
    if let serde_json::Value::Object(fields) = fields { round.extend(fields); }
    round.into()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    pub task: Task,
    /// O endereço público do servidor (`0.0.0.0` vira loopback na prova de vida).
    pub listen: SocketAddr,
}

const DEFAULT_LISTEN: &str = "127.0.0.1:8765";

impl Args {
    /// `args` sem o nome do programa nem o `update`.
    pub fn parse(args: &[String]) -> Result<Args, String> {
        let (mut task, mut channel, mut request_id, mut listen) = (None, None, None, DEFAULT_LISTEN.parse().expect("endereço padrão"));
        let (mut checkout, mut origin) = (None, Origin::Manual);
        let mut it = args.iter();
        while let Some(arg) = it.next() {
            let mut value = |name: &str| it.next().cloned().ok_or_else(|| format!("{name} sem valor"));
            match arg.as_str() {
                "--run" | "--restart" | "--dev" | "--dev-mode-off" | "--migrate" if task.is_none() => task = Some(arg.clone()),
                "--checkout" => checkout = Some(value("--checkout")?),
                "--dev-mode-on" if task.is_none() => { task = Some(arg.clone()); checkout = Some(value("--dev-mode-on")?); }
                "--channel" => channel = Some(value("--channel")?),
                "--origin" => origin = Origin::parse(&value("--origin")?)?,
                "--request-id" => request_id = Some(value("--request-id")?),
                "--listen" => listen = value("--listen")?.parse().map_err(|e| format!("--listen inválido: {e}"))?,
                other => return Err(format!("argumento inesperado: {other}")),
            }
        }
        let task = match task.as_deref() {
            Some("--run") => Task::Update { channel, origin },
            Some("--restart") => Task::Restart { request_id: request_id.ok_or("--restart pede --request-id")? },
            Some("--dev") => Task::Dev,
            Some("--dev-mode-on") => Task::DevMode(DevRequest::On(checkout.unwrap_or_default().into())),
            Some("--dev-mode-off") => Task::DevMode(DevRequest::Off),
            Some("--migrate") => Task::Migrate { checkout: checkout.map(PathBuf::from) },
            _ => return Err("falta --run, --restart, --dev, --dev-mode-on, --dev-mode-off ou --migrate".into()),
        };
        Ok(Args { task, listen })
    }

    /// Os argumentos do executor, a partir do `update`.
    pub fn argv(&self) -> Vec<String> {
        let mut argv = vec!["update".to_owned()];
        match &self.task {
            Task::Update { channel, origin } => {
                argv.extend(["--run".into(), "--origin".into(), origin.as_str().into()]);
                if let Some(channel) = channel { argv.extend(["--channel".into(), channel.clone()]); }
            }
            Task::Restart { request_id } => argv.extend(["--restart".into(), "--request-id".into(), request_id.clone()]),
            Task::Dev => argv.push("--dev".into()),
            Task::DevMode(DevRequest::On(dir)) => argv.extend(["--dev-mode-on".into(), dir.display().to_string()]),
            Task::DevMode(DevRequest::Off) => argv.push("--dev-mode-off".into()),
            Task::Migrate { checkout } => {
                argv.push("--migrate".into());
                if let Some(dir) = checkout { argv.extend(["--checkout".into(), dir.display().to_string()]); }
            }
        }
        argv.extend(["--listen".into(), self.listen.to_string()]);
        argv
    }
}

/// O que a rodada precisa saber, tirado do ambiente do processo.
#[derive(Debug, Clone)]
pub struct Parts {
    pub home: PathBuf,
    pub layout: Layout,
    pub release: Release,
    /// `<config do Claude>/.hangar-update`, o mesmo do Python (`CLAUDE_CONFIG_DIR` ou `~/.claude`).
    pub state_dir: PathBuf,
    pub diary_dir: Option<PathBuf>,
    pub health_url: String,
    pub port: u16,
    /// Avisos do lançamento ([`WARNING_ENV`]), gravados depois que a rodada zera os avisos.
    pub notes: Vec<String>,
}

/// A trava da rodada. Ocupada: o estado é de quem a segura, nada se grava. Outra falha vai ao estado.
fn lock(parts: &Parts, state: &StateFile) -> Option<UpdateLock> {
    match UpdateLock::try_acquire(&parts.layout) {
        Ok(lock) => Some(lock),
        Err(super::UpdateError::Locked) => None,
        Err(e) => {
            let erro = format!("não consegui abrir a trava da atualização: {e}");
            tracing::warn!("update: {erro}");
            state.write(json!({"fase": "pronto", "ok": false, "erro": erro, "reinicio_erro": erro, "voltou": false, "no_ar": true}));
            None
        }
    }
}

impl Parts {
    /// Canal: o pedido; senão o escolhido no Canal de testes ou o do pacote instalado (`super::channel`).
    pub fn new(env: &AccountEnvironment, args: &Args, release_base: &str) -> Parts {
        let layout = Layout::new(&env.home);
        let channel = match &args.task {
            Task::Update { channel: Some(channel), .. } => channel.clone(),
            _ => super::channel(&layout),
        };
        let host = if args.listen.ip().is_unspecified() { std::net::Ipv4Addr::LOCALHOST.into() } else { args.listen.ip() };
        Parts {
            home: env.home.clone(),
            release: Release { base_url: release_base.to_owned(), channel },
            state_dir: super::state_dir(&env.claude_base),
            diary_dir: crate::diag::diary_dir_in(env),
            health_url: format!("http://{}", SocketAddr::new(host, args.listen.port())),
            port: args.listen.port(),
            notes: env.base.get(WARNING_ENV).filter(|w| !w.is_empty()).cloned().into_iter().collect(),
            layout,
        }
    }
}

/// Aviso do lançamento que o executor leva ao estado depois de zerá-lo (o Windows sem breakaway).
pub const WARNING_ENV: &str = "HANGAR_UPDATE_WARNING";

/// O log do executor; também recebe o stdout/stderr dele (erro antes do log abrir).
pub fn log_path() -> Option<PathBuf> {
    crate::runtime::local_policy::log_base().map(|base| base.join("privado").join("atualizacao-rust.log"))
}

/// O caminho real do binário. No Linux, binário trocado com o servidor de pé (`cargo build` no modo
/// desenvolvedor) aparece como `<caminho> (deleted)`: vale o arquivo novo no mesmo caminho.
pub fn executor_path(exe: &Path) -> std::io::Result<PathBuf> {
    let real = |p: &Path| std::fs::canonicalize(p).map(crate::list::links::without_verbatim);
    if exe.exists() { return real(exe); }
    let replaced = exe.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(" (deleted)")).map(|n| exe.with_file_name(n));
    match replaced {
        Some(path) if path.exists() => real(&path),
        _ => Err(std::io::Error::other(format!("o binário do servidor ({}) não existe mais; reinicie o servidor e tente de novo", exe.display()))),
    }
}

/// Com a unit do systemd, sem escopo próprio o `systemctl restart` mataria o executor no meio.
fn scope_refusal(prefix_empty: bool, require: bool, runtime_dir_full: Option<&str>) -> Option<String> {
    // O prefixo vazio também vem de outras recusas: a pasta cheia se soma ao motivo, não o troca.
    (prefix_empty && require).then(|| runtime_dir_full.map(|full| format!("{full}. Além disso, ")).unwrap_or_default()
        + "o systemd-run --user --scope não está disponível: o reinício do serviço mataria a atualização \
        no meio, sem volta; atualize reiniciando o serviço à mão")
}

fn early_exit_error(text: &str, code: Option<i32>, runtime_dir_full: Option<&str>) -> String {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let tail = lines[lines.len().saturating_sub(3)..].join(" | ");
    if hangar_terminal_launch::scope_unit_missing(text.as_bytes()).is_none() {
        return format!("o processo da atualização saiu com {} antes de começar: {tail}", code.map_or("sinal".to_owned(), |c| c.to_string()));
    }
    let cause = runtime_dir_full.unwrap_or("o systemd do usuário recusou criar o processo (systemd-run --scope)");
    format!("{cause}; nada foi trocado nem reiniciado: {tail}")
}

/// O executor saiu com erro antes de gravar o pid dele: o estado de "começando" vira a falha, com o
/// código de saída, o fim do log e o `pid` que o `start` devolveu (a tela casa o fim por ele). Quem
/// já gravou o pid é dono do estado e escreve o próprio desfecho. `log`: o arquivo e o tamanho dele
/// antes do lançamento; só o que veio depois é desta rodada (o log só cresce).
pub fn conclude_early_exit(state_dir: &Path, pid: u32, code: Option<i32>, log: Option<(&Path, u64)>) {
    let state = StateFile::new(state_dir);
    let current = state.read();
    if current.get("fase").and_then(serde_json::Value::as_str) != Some("rodando") || current.get("pid").is_some_and(|p| !p.is_null()) { return; }
    let text = log.map(|(path, len)| super::startup_output::tail_from(path, len)).unwrap_or_default();
    let erro = early_exit_error(&text, code, hangar_terminal_launch::runtime_dir_full());
    // O systemd recusa o escopo quando o tmpfs do usuário enche: o espaço que sobrou diz se foi isso.
    tracing::warn!(runtime_dir_livre_mb = %hangar_terminal_launch::runtime_dir_free(), "update: {erro}");
    state.write(json!({"fase": "pronto", "ok": false, "erro": erro, "voltou": false, "no_ar": true, "pid": pid}));
}

/// Quem lança o executor; o real é [`Detached`], o teste anota.
pub trait Spawner: Sync {
    /// `args` a partir do `update`; devolve o pid.
    fn spawn(&self, args: &[String]) -> std::io::Result<u32>;
}

/// O executor destacado, pelo binário real deste servidor.
pub struct Detached {
    pub exe: PathBuf,
    /// A máquina roda pela unit do systemd: sem escopo próprio, recusa.
    pub require_scope: bool,
    /// Onde o estado mora, para concluir um executor que morreu antes de gravar o pid.
    pub state_dir: PathBuf,
}

impl Detached {
    pub fn current(require_scope: bool, state_dir: PathBuf) -> std::io::Result<Detached> {
        Ok(Detached { exe: executor_path(&std::env::current_exe()?)?, require_scope, state_dir })
    }
}

impl Spawner for Detached {
    /// Bloqueante (a sondagem do escopo do systemd roda processo).
    fn spawn(&self, args: &[String]) -> std::io::Result<u32> {
        use std::process::{Command, Stdio};
        #[cfg(unix)]
        let mut command = {
            use std::os::unix::process::CommandExt;
            let prefix = crate::runtime::process::scope_prefix();
            if let Some(why) = scope_refusal(prefix.is_empty(), self.require_scope, hangar_terminal_launch::runtime_dir_full()) { return Err(std::io::Error::other(why)); }
            let mut command = match prefix.split_first() {
                Some((first, rest)) => { let mut c = Command::new(first); c.args(rest).arg(&self.exe); c }
                None => Command::new(&self.exe),
            };
            // SAFETY: entre o fork e o exec só roda `setsid`, que é async-signal-safe e não aloca.
            // Sessão própria: fora do grupo de processos do servidor.
            unsafe { command.pre_exec(|| { libc::setsid(); Ok(()) }); }
            command
        };
        #[cfg(not(unix))]
        let mut command = Command::new(&self.exe);
        let log = log_path();
        let out = log.as_ref().and_then(|l| {
            let _ = std::fs::create_dir_all(l.parent()?);
            std::fs::OpenOptions::new().create(true).append(true).open(l).ok()
        });
        let log_start = out.as_ref().and_then(|f| f.metadata().ok()).map_or(0, |m| m.len());
        let (stdout, stderr) = match out.as_ref().map(|f| (f.try_clone(), f.try_clone())) {
            Some((Ok(a), Ok(b))) => (Stdio::from(a), Stdio::from(b)),
            _ => (Stdio::null(), Stdio::null()),
        };
        command.args(args).stdin(Stdio::null()).stdout(stdout).stderr(stderr);
        let child = spawn_detached(&mut command)?;
        let pid = child.id();
        // Recolhe o processo quando ele sai (zumbi contaria como vivo para a tela) e conclui o
        // estado se ele morreu antes de assumi-lo.
        let state_dir = self.state_dir.clone();
        let checkout = args.first().is_some_and(|command| command == "checkout-update");
        std::thread::spawn(move || {
            let mut child = child;
            if let Ok(status) = child.wait() && !status.success() {
                let log = log.as_deref().map(|path| (path, log_start));
                if checkout {
                    conclude_checkout_early_exit(&state_dir, pid, status.code(), log);
                } else {
                    conclude_early_exit(&state_dir, pid, status.code(), log);
                }
            }
        });
        Ok(pid)
    }
}

#[cfg(unix)]
fn spawn_detached(command: &mut std::process::Command) -> std::io::Result<std::process::Child> { command.spawn() }

/// Fora do Job do lançador (senão o reinício que o executor pede o mata), grupo próprio e sem
/// janela. Sem `DETACHED_PROCESS`: com ele o PowerShell do reinício abriria um console visível.
/// Job sem `BREAKAWAY_OK` recusa (acesso negado): aí sobe dentro dele, e o aviso vai ao estado pelo
/// próprio executor ([`WARNING_ENV`]).
#[cfg(windows)]
fn spawn_detached(command: &mut std::process::Command) -> std::io::Result<std::process::Child> {
    use std::os::windows::process::CommandExt;
    const BREAKAWAY: u32 = 0x0100_0000;
    const NEW_GROUP_NO_WINDOW: u32 = 0x0000_0200 | 0x0800_0000;
    match command.creation_flags(BREAKAWAY | NEW_GROUP_NO_WINDOW).spawn() {
        Err(e) if e.raw_os_error() == Some(5) => {
            let warning = "o Job do servidor recusou a saída do processo da atualização: se o reinício derrubar o servidor, ela pode parar no meio";
            tracing::warn!("update: {warning}");
            command.env(WARNING_ENV, warning).creation_flags(NEW_GROUP_NO_WINDOW).spawn()
        }
        other => other,
    }
}

/// Lançado, com o pid do executor e o pedido do reinício.
#[derive(Debug, PartialEq, Eq)]
pub struct Started {
    pub pid: u32,
    pub request_id: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum StartError {
    /// Já há atualização ou reinício rodando.
    Busy,
    /// O executor não subiu; o motivo também vai ao estado.
    Launch(String),
    /// Recusado antes de gravar o estado: nada foi trocado nem reiniciado.
    Refused(String),
}

/// O servidor no ar não saiu de um pacote: o lançador prefere o `CP_RUST_SERVER_BIN` ao `bin/` da versão.
pub(crate) const TEST_SERVER: &str = "servidor no ar fora de pacote (binário de teste, CP_RUST_SERVER_BIN)";

/// Só o CP_RUST_SERVER_BIN prende a atualização; o binário de reserva é trocado pelo do pacote novo.
pub(crate) fn test_server_bin() -> bool { std::env::var_os("CP_RUST_SERVER_BIN").is_some_and(|bin| !bin.is_empty()) }

/// O motivo da recusa, na rota e no botão da tela.
pub(crate) fn test_server_refusal() -> String {
    format!("{TEST_SERVER}: a atualização trocaria a versão e reiniciaria o mesmo binário; tire o CP_RUST_SERVER_BIN e reinicie para atualizar")
}

/// Uma decisão de lançar por vez neste processo (rota e verificação periódica).
static STARTING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Lança o executor. O estado de "começando" é gravado antes, sem pid: quem grava o pid é o próprio
/// executor, e um pid escrito por aqui poderia correr com a primeira escrita dele. `running`: a versão
/// do pacote de onde este servidor subiu (`super::running_package`); `test_server`: `test_server_bin`.
/// Bloqueante.
pub fn start(home: &Path, claude_base: &Path, args: &Args, spawner: &dyn Spawner, running: Option<&str>, test_server: bool)
    -> Result<Started, StartError> {
    let _one = STARTING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // Antes do estado: a recusa não vira atualização falha (nem relatório automático).
    if matches!(args.task, Task::Update { .. }) && test_server { return Err(StartError::Refused(test_server_refusal())); }
    let layout = Layout::new(home);
    let state_dir = super::state_dir(claude_base);
    // Com a versão no ar: executor que morreu no reinício que deu certo conta como concluído.
    if super::for_screen(&state_dir, &layout, running).get("fase").and_then(serde_json::Value::as_str) == Some("rodando") {
        return Err(StartError::Busy);
    }
    // A trava do executor de pé.
    if matches!(UpdateLock::try_acquire(&layout), Err(super::UpdateError::Locked)) { return Err(StartError::Busy); }
    let state = StateFile::new(&state_dir);
    let mut fresh = round_start(args.task.state_name(), json!({"fase": "rodando", "ok": null, "erro": null, "pid": null, "passo": 0,
        "total": super::state::STEPS.len(), "texto": "Começando", "voltou": null, "no_ar": null, "reiniciar_manual": false, "avisos": [], "log": []}));
    // Rodada que não é de pacote zera a `origem` da anterior: o servidor conta só a atualização de pacote.
    fresh["origem"] = match &args.task { Task::Update { origin, .. } => origin.as_str().into(), _ => serde_json::Value::Null };
    // As falhas passageiras seguidas (WMI, download) se contam pelo desfecho da rodada anterior, que o `codigo` nulo apagaria.
    // Rodada que terminou bem encerra a sequência; a que não chegou ao `run` (lançamento que falhou) deixa o `codigo`
    // nulo e não apaga o que já estava guardado.
    let last = state.read();
    fresh["codigo_anterior"] = if last.get("ok") == Some(&serde_json::Value::Bool(true)) { serde_json::Value::Null } else {
        last.get("codigo").filter(|c| !c.is_null()).or(last.get("codigo_anterior")).cloned().unwrap_or(serde_json::Value::Null)
    };
    fresh["codigo"] = serde_json::Value::Null;
    fresh["duracoes"] = serde_json::Value::Null;
    fresh["canal"] = serde_json::Value::Null;
    let request_id = match &args.task {
        Task::Restart { request_id } => {
            fresh["texto"] = "Começando o reinício".into();
            fresh["request_id"] = request_id.clone().into();
            fresh["reinicio_erro"] = serde_json::Value::Null;
            Some(request_id.clone())
        }
        _ => None,
    };
    state.try_write(fresh).map_err(StartError::Launch)?;
    match spawner.spawn(&args.argv()) {
        Ok(pid) => Ok(Started { pid, request_id }),
        Err(e) => {
            let erro = format!("não consegui lançar o processo da atualização: {e}");
            tracing::warn!("update: {erro}");
            state.write(json!({"fase": "pronto", "ok": false, "erro": erro, "voltou": false, "no_ar": true}));
            Err(StartError::Launch(erro))
        }
    }
}

/// O binário não achado também passa pelo `start`: a recusa chega ao estado como qualquer outra.
struct Missing(String);

impl Spawner for Missing {
    fn spawn(&self, _args: &[String]) -> std::io::Result<u32> { Err(std::io::Error::other(self.0.clone())) }
}

/// Lança o executor destacado deste servidor. `require_scope`: a máquina roda pela unit do systemd.
/// Bloqueante.
pub fn launch(home: &Path, claude_base: &Path, args: &Args, require_scope: bool) -> Result<Started, StartError> {
    let (running, test_server) = (super::running_package().map(|p| p.version.as_str()), test_server_bin());
    match Detached::current(require_scope, super::state_dir(claude_base)) {
        Ok(spawner) => start(home, claude_base, args, &spawner, running, test_server),
        Err(e) => start(home, claude_base, args, &Missing(e.to_string()), running, test_server),
    }
}

/// Reinicia sem atualizar: o mesmo estado e a mesma prova (o Rust de pé com outro pid).
pub async fn restart_only<R: Restarter, H: HealthProbe>(parts: &Parts, request_id: &str, restarter: &R, health: &H, settings: &Settings) -> bool {
    let state = StateFile::new(&parts.state_dir);
    let Some(_lock) = lock(parts, &state) else { return false };
    if !state.publish(round_start(TASK_RESTART, json!({"fase": "rodando", "ok": null, "erro": null, "voltou": null, "no_ar": null, "resgate": null,
        "pid": std::process::id(), "reinicio_erro": null, "avisos": [], "log": [], "commit_de": "",
        // Chamado direto pela CLI, sem o `start`: sem isto a subida contaria de novo a atualização de antes.
        "origem": null, "codigo": null, "duracoes": null, "canal": null,
        "reiniciar_manual": false, "shell_mudou": false, "waiting_for_server_build": false, "request_id": request_id}))) { return false; }
    for note in &parts.notes { state.warn(note); }
    state.step("reiniciar");
    let before = match health.read().await { Reading::Rust { pid, .. } => pid, _ => None };
    let mark = (!restarter.manual()).then(|| super::startup_output::Mark::take(false));
    let trail = super::startup_output::Trail::new(health);
    let restarting = std::time::Instant::now();
    let restarted = restarter.restart(RestartIntent::new(ExitKind::Requested, "restart_only")).await;
    let result = match restarted {
        Err(e) => Err(format!("o servidor não reiniciou: {e}")),
        Ok(()) => super::wait_new(&trail, before, settings).await,
    };
    match result {
        Ok(()) => { if !state.publish(json!({"fase": "pronto", "ok": true, "texto": "Reiniciado"})) { return false; } true }
        Err(erro) => {
            let mut lines = vec![format!("reinício avulso: {:.1} s até desistir; pid antes {}", restarting.elapsed().as_secs_f64(),
                before.map_or("?".into(), |p| p.to_string()))];
            lines.extend(trail.lines("prova"));
            super::log_failure_detail(lines, mark, &parts.home, parts.port, None, None).await;
            tracing::warn!("update: reinício falhou: {erro}");
            // O relatório pendura as `update: saída` na `update: fim` seguinte: sem ela, iriam para outra rodada.
            tracing::info!("update: fim outcome=RestartFailed {{ erro: {erro:?} }}");
            if !state.publish(json!({"fase": "pronto", "ok": false, "erro": erro, "reinicio_erro": erro, "voltou": false})) { return false; }
            false
        }
    }
}

/// Modo desenvolvedor: confere, `git pull --ff-only`, reinicia e prova com qualquer versão do Rust.
/// Sem volta: o pull só avança a branch, e o checkout é de quem desenvolve.
pub async fn dev_update<R: Restarter, H: HealthProbe>(parts: &Parts, root: &Path, restarter: &R, health: &H, settings: &Settings,
    runner: Arc<dyn super::StepRunner + Send + Sync>) -> bool {
    let state = StateFile::new(&parts.state_dir);
    let Some(_lock) = lock(parts, &state) else { return false };
    let fail = |erro: String, no_ar: bool| {
        tracing::warn!("update: modo desenvolvedor: {erro}");
        if !state.publish(json!({"fase": "pronto", "ok": false, "erro": erro, "voltou": false, "no_ar": no_ar})) { return false; }
        false
    };
    if !state.publish(round_start(TASK_UPDATE, json!({"fase": "rodando", "ok": null, "erro": null, "resgate": null, "voltou": null, "no_ar": null,
        "pid": std::process::id(), "commit_de": "", "reiniciar_manual": false, "shell_mudou": false, "waiting_for_server_build": false,
        "request_id": null, "log": [], "avisos": [], "passos_invalidos": [], "origem": null, "codigo": null, "duracoes": null, "canal": null}))) { return false; }
    for note in &parts.notes { state.warn(note); }
    state.step("baixar");
    let root_owned = root.to_path_buf();
    let pulled = tokio::task::spawn_blocking(move || {
        let checkout = super::dev::read(&root_owned, false)?;
        if let Some(why) = super::dev::refusal(&checkout) { return Err(why); }
        let output = super::dev::pull(&root_owned)?;
        let after = super::dev::read(&root_owned, false)?;
        Ok((checkout.head, after.head, output))
    }).await.unwrap_or_else(|e| Err(e.to_string()));
    let (from, to, output) = match pulled {
        Ok(done) => done,
        Err(why) => return fail(why, true),
    };
    state.log(&output);
    if !state.publish(json!({"commit_de": from, "commit_para": to})) { return false; }
    if let Some(warning) = super::dev_mode::fetch_rust(runner, root).await { state.warn(&warning); }
    if restarter.manual() {
        if !state.publish(json!({"fase": "pronto", "ok": true, "texto": "Atualizado", "reiniciar_manual": true})) { return false; }
        return true;
    }
    state.step("reiniciar");
    let before = match health.read().await { Reading::Rust { pid, .. } => pid, _ => None };
    let intent = RestartIntent::new(ExitKind::Requested, "dev_mode").between(Some(from.as_str()), Some(to.as_str()));
    let restarted = restarter.restart(intent).await;
    let result = match restarted {
        Err(e) => Err(format!("o servidor não reiniciou: {e}")),
        Ok(()) => super::wait_new(health, before, settings).await,
    };
    match result {
        Ok(()) => { if !state.publish(json!({"fase": "pronto", "ok": true, "texto": "Atualizado"})) { return false; } true }
        Err(why) => { let no_ar = !matches!(health.read().await, Reading::Down(_)); fail(why, no_ar) }
    }
}

/// O `dev-mode` pedido pela tela: a mesma troca, com o desfecho no estado que ela acompanha.
pub async fn dev_mode<R: Restarter, H: HealthProbe>(parts: &Parts, request: &DevRequest, in_service_group: bool, restarter: &R, health: &H,
    settings: &Settings, runner: Arc<dyn super::StepRunner + Send + Sync>) -> bool {
    use super::dev_mode::{Outcome as DevOutcome, BUSY, ROLLED_BACK};
    let state = StateFile::new(&parts.state_dir);
    let tarefa = Task::DevMode(request.clone()).state_name();
    // O pid só entra depois das recusas: antes, o `other_engine` da troca o tomaria pelo motor git.
    let on_step = |key: &str| {
        if key == "trocar" {
            state.write(round_start(tarefa, json!({"fase": "rodando", "ok": null, "erro": null, "codigo": null, "voltou": null, "no_ar": null,
                "resgate": null, "pid": std::process::id(), "reinicio_erro": null, "request_id": null, "reiniciar_manual": false, "log": [], "avisos": []})));
            for note in &parts.notes { state.warn(note); }
        }
        state.step(key);
    };
    // Desligar numa máquina que nunca teve pacote (migrou direto para o modo desenvolvedor): baixa o do canal antes.
    // O pid já no download: sem ele a tela daria a rodada por abandonada depois da janela de nascimento.
    let mut ui_warning = None;
    // Dentro do serviço a troca recusa de qualquer jeito: não vale baixar antes.
    if *request == DevRequest::Off && !in_service_group
        && matches!(super::dev_mode::check(&parts.home, request), Ok(super::dev_mode::Checked::Download)) {
        // A trava da atualização só no download: a troca a pega de novo logo depois. Ocupada, a troca recusa com o motivo.
        let Ok(lock) = UpdateLock::try_acquire(&parts.layout) else {
            state.write(json!({"fase": "pronto", "ok": false, "erro": "uma atualização está rodando nesta máquina; tente de novo depois",
                "codigo": super::dev_mode::BUSY, "voltou": false, "no_ar": true, "pid": std::process::id()}));
            return false;
        };
        if !state.publish(round_start(tarefa, json!({"fase": "rodando", "ok": null, "erro": null, "codigo": null, "voltou": null, "no_ar": null,
            "resgate": null, "pid": std::process::id(), "reinicio_erro": null, "request_id": null, "reiniciar_manual": false, "log": [], "avisos": []}))) { return false; }
        state.step("baixar");
        let downloaded = super::download_published(&parts.release, &parts.layout, &parts.home, settings).await;
        drop(lock);
        match downloaded {
            Ok(warning) => ui_warning = warning,
            Err(e) => {
                state.write(json!({"fase": "pronto", "ok": false, "erro": format!("o pacote do canal {} não baixou: {e}", parts.release.channel),
                    "codigo": "erro_dev_mode_sem_pacote", "voltou": false, "no_ar": true, "pid": std::process::id()}));
                return false;
            }
        }
    }
    let front_runner = runner.clone();
    // O checkout de onde o vite roda: o do modo desenvolvedor, antes da troca.
    let dev_root = match super::http::mode(&parts.home) { super::http::Mode::Developer(root) => Some(root), _ => None };
    let result = super::dev_mode::switch(&parts.home, &parts.state_dir, request, in_service_group, restarter, health, settings, runner,
        &on_step, &|warning| state.warn(warning)).await;
    if let Some(warning) = ui_warning { state.warn(&warning); }
    // No pacote a porta do front é do servidor: o `vite` do checkout para de segurá-la (a tela velha).
    if *request == DevRequest::Off && matches!(result, Ok(DevOutcome::Switched(_) | DevOutcome::SwitchedManual(_))) && let Some(root) = dev_root {
        let (command, home) = (super::migrate::front_command(cfg!(windows), false, &root), parts.home.clone());
        let run = tokio::task::spawn_blocking(move || front_runner.run(&command, &home)).await;
        match run {
            Ok(run) if run.code == Some(0) => {}
            Ok(run) => state.warn(&format!("o serviço do front (vite) não desligou e segue na porta dele: {}", run.output.trim())),
            Err(e) => state.warn(&format!("o serviço do front (vite) não desligou: {e}")),
        }
    }
    let label = if *request == DevRequest::Off { "Modo desenvolvedor desligado" } else { "Modo desenvolvedor ligado" };
    // O pid vai em todo desfecho: a tela casa o fim pelo pid que o pedido devolveu, e recusa não passa pelo `trocar`.
    let pid = std::process::id();
    match result {
        Ok(DevOutcome::Switched(_)) => { state.publish(json!({"fase": "pronto", "ok": true, "texto": label, "pid": pid})) }
        Ok(DevOutcome::SwitchedManual(_)) => {
            state.publish(json!({"fase": "pronto", "ok": true, "texto": label, "reiniciar_manual": true, "pid": pid}))
        }
        Ok(DevOutcome::Already(text)) => { state.publish(json!({"fase": "pronto", "ok": true, "texto": text, "pid": pid})) }
        Err(failure) if failure.code == BUSY => {
            tracing::warn!("update: dev-mode: {failure}");
            // Estado com o pid de outra rodada é dela; sem pid é o "começando" deste pedido.
            if state.read().get("pid").is_none_or(|p| p.is_null() || *p == json!(pid)) {
                state.write(json!({"fase": "pronto", "ok": false, "erro": failure.message, "codigo": failure.code,
                    "voltou": false, "no_ar": true, "pid": pid}));
            }
            false
        }
        Err(failure) => {
            tracing::warn!(code = failure.code, "update: dev-mode: {failure}");
            let no_ar = !matches!(health.read().await, Reading::Down(_));
            state.write(json!({"fase": "pronto", "ok": false, "erro": failure.message, "codigo": failure.code,
                "voltou": failure.code == ROLLED_BACK, "no_ar": no_ar, "pid": pid}));
            false
        }
    }
}

/// A migração aceita na tela. Ela mesma para, sobe, prova e desfaz; aqui só o estado que a tela lê.
/// Numa thread comum: o `migrate::run` cria o próprio runtime.
async fn migrate(parts: &Parts, checkout: Option<PathBuf>) -> bool {
    let state = StateFile::new(&parts.state_dir);
    if !state.publish(round_start(TASK_MIGRATE, json!({"fase": "rodando", "ok": null, "erro": null, "codigo": null, "voltou": null, "no_ar": null,
        "resgate": null, "pid": std::process::id(), "reinicio_erro": null, "request_id": null, "reiniciar_manual": false, "log": [], "avisos": []}))) { return false; }
    // Um dos passos que a tela conhece (`state::STEPS`): chave fora da lista cairia no "Baixando".
    state.step("trocar");
    let args: Vec<String> = checkout.map(|dir| vec!["--checkout".to_owned(), dir.display().to_string()]).unwrap_or_default();
    let (sender, receiver) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || { let _ = sender.send(super::migrate::run(&args)); });
    let result = receiver.await.unwrap_or_else(|_| Err((1, "a migração morreu sem resposta".to_owned())));
    let pid = std::process::id();
    // Só vale migrada de fato: "não migrada" (sem pacote para o sistema) sai 0 na linha de comando,
    // mas aqui a pessoa pediu a migração e ela não aconteceu.
    let migrated = super::migrate::read_record(&parts.layout.hangar.join(super::migrate::MARKER))
        .is_some_and(|r| r.mode != super::migrate::Mode::NotMigrated);
    let result = result.and_then(|lines| if migrated { Ok(lines) } else { Err((1, lines.join("; "))) });
    match result {
        Ok(lines) => {
            for line in lines.iter().filter_map(|l| l.strip_prefix("aviso: ")) { state.warn(line); }
            state.publish(json!({"fase": "pronto", "ok": true, "texto": lines.first().cloned().unwrap_or_default(), "pid": pid}))
        }
        Err((_, why)) => {
            let why = why.trim_start_matches("##HANGAR-FALHA##").trim().to_owned();
            tracing::warn!("update: migração: {why}");
            // Pelos fatos, não pelo texto: a volta completa apaga o registro parcial, e o servidor no ar responde.
            let back = !parts.layout.hangar.join(super::migrate::PARTIAL).exists();
            let up = !matches!(super::HttpHealth::new(&parts.health_url).read().await, Reading::Down(_));
            state.write(json!({"fase": "pronto", "ok": false, "erro": why, "codigo": "erro_migracao", "voltou": back, "no_ar": up, "pid": pid}));
            false
        }
    }
}

/// `hangar-server update …`: `args` sem o nome do programa nem o `update`.
pub fn cli(args: &[String]) -> ExitCode {
    let args = match Args::parse(args) {
        Ok(args) => args,
        Err(e) => {
            eprintln!("hangar-server update: {e}\nuso: hangar-server update --run [--origin manual|auto] [--channel C] | --restart --request-id ID | --dev \
                | --dev-mode-on PASTA | --dev-mode-off | --migrate [--checkout PASTA]  [--listen IP:PORTA]");
            return ExitCode::from(2);
        }
    };
    let log = log_path();
    if let Some(dir) = log.as_ref().and_then(|l| l.parent()) { let _ = std::fs::create_dir_all(dir); }
    crate::init_log(log.as_deref());
    let runtime = match tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build() {
        Ok(runtime) => runtime,
        Err(e) => { eprintln!("hangar-server update: runtime: {e}"); return ExitCode::from(1); }
    };
    let ok = runtime.block_on(execute(&AccountEnvironment::capture(), &args));
    if ok { ExitCode::SUCCESS } else { ExitCode::from(1) }
}

async fn execute(env: &AccountEnvironment, args: &Args) -> bool {
    let parts = Parts::new(env, args, super::RELEASE_BASE);
    let runner: Arc<dyn super::StepRunner + Send + Sync> = Arc::new(super::ShellRunner { timeout: super::steps::STEP_TIMEOUT });
    let topology = {
        let (runner, home) = (runner.clone(), parts.home.clone());
        tokio::task::spawn_blocking(move || Topology::detect(&*runner, &home, cfg!(windows))).await.unwrap_or(Topology::Manual)
    };
    let restarter = SystemRestarter { topology, runner: runner.clone(), home: parts.home.clone(), port: parts.port, diary_dir: parts.diary_dir.clone() };
    let health = super::HttpHealth::new(&parts.health_url);
    let settings = Settings::default();
    tracing::info!(task = ?args.task, topology = topology.name(), "update: executor de pé");
    let fetch_runner = Arc::new(super::ShellRunner { timeout: super::dev_mode::FETCH_TIMEOUT });
    match &args.task {
        Task::Restart { request_id } => restart_only(&parts, request_id, &restarter, &health, &settings).await,
        Task::Dev => match super::http::mode(&parts.home) {
            super::http::Mode::Developer(root) => dev_update(&parts, &root, &restarter, &health, &settings, fetch_runner).await,
            _ => { tracing::warn!("update: --dev sem modo desenvolvedor"); false }
        },
        Task::DevMode(request) => dev_mode(&parts, request, super::migrate::in_service_group(), &restarter, &health, &settings, fetch_runner).await,
        Task::Migrate { checkout } => migrate(&parts, checkout.clone()).await,
        Task::Update { origin, .. } => {
            let client = match crate::http_client().build() {
                Ok(client) => client,
                Err(e) => { tracing::warn!("update: cliente http: {e}"); return false; }
            };
            let platform = super::platform();
            let job = super::Job { client: &client, release: &parts.release, platform: &platform, layout: &parts.layout, home: &parts.home,
                state_dir: &parts.state_dir, diary_dir: parts.diary_dir.clone(), ui: Some(&super::ReleaseUi), notes: parts.notes.clone(), settings, startup_output: Some(parts.port),
                origin: Some(*origin) };
            let outcome = super::run(&job, runner, &restarter, &health, Arc::new(super::ProcInUse)).await;
            tracing::info!(?outcome, "update: fim");
            matches!(outcome, Outcome::Updated { .. } | Outcome::UpdatedManual { .. } | Outcome::UpToDate)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use super::*;

    fn strings(args: &[&str]) -> Vec<String> { args.iter().map(|a| a.to_string()).collect() }

    #[test]
    fn update_executor_args_parse_and_round_trip() {
        let run = Args::parse(&strings(&["--run", "--channel", "beta", "--listen", "0.0.0.0:9000"])).unwrap();
        assert_eq!(run, Args { task: Task::Update { channel: Some("beta".into()), origin: Origin::Manual }, listen: "0.0.0.0:9000".parse().unwrap() },
            "sem --origin, quem chamou foi uma pessoa");
        assert_eq!(Args::parse(&run.argv()[1..]).unwrap(), run, "o que o servidor lança é o que o executor lê");
        let auto = Args::parse(&strings(&["--run", "--origin", "auto"])).unwrap();
        assert_eq!(auto.task, Task::Update { channel: None, origin: Origin::Auto });
        assert_eq!(Args::parse(&auto.argv()[1..]).unwrap(), auto);
        assert_eq!(run.argv()[0], "update");
        let restart = Args::parse(&strings(&["--restart", "--request-id", "abc"])).unwrap();
        assert_eq!(restart, Args { task: Task::Restart { request_id: "abc".into() }, listen: DEFAULT_LISTEN.parse().unwrap() });
        assert_eq!(Args::parse(&strings(&["--dev"])).unwrap().task, Task::Dev);
        for task in [Task::DevMode(DevRequest::On("/x/hangar".into())), Task::DevMode(DevRequest::Off),
                     Task::Migrate { checkout: None }, Task::Migrate { checkout: Some("/x/hangar".into()) }] {
            let args = Args { task, listen: DEFAULT_LISTEN.parse().unwrap() };
            assert_eq!(Args::parse(&args.argv()[1..]).unwrap(), args);
        }
        for bad in [&[][..], &["--restart"], &["--run", "--listen"], &["--run", "--origin"], &["--run", "--origin", "cron"], &["--run", "--dev"], &["--run", "--x"], &["--run", "--listen", "nada"],
                    &["--dev-mode-on"], &["--dev-mode-off", "--dev"]] {
            assert!(Args::parse(&strings(bad)).is_err(), "{bad:?}");
        }
    }

    fn env(home: &Path, claude: Option<&Path>) -> AccountEnvironment {
        let mut map = std::collections::BTreeMap::from([("HOME".to_owned(), home.display().to_string()),
            ("USERPROFILE".to_owned(), home.display().to_string())]);
        if let Some(claude) = claude { map.insert("CLAUDE_CONFIG_DIR".into(), claude.display().to_string()); }
        AccountEnvironment::from_map(map)
    }

    #[test]
    fn update_executor_job_parts_follow_the_python_paths_and_the_installed_channel() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let args = Args::parse(&strings(&["--run", "--listen", "0.0.0.0:9000"])).unwrap();
        let parts = Parts::new(&env(home, None), &args, "http://base");
        assert_eq!(parts.state_dir, home.join(".claude").join(".hangar-update"));
        assert_eq!((parts.release.channel.as_str(), parts.release.base_url.as_str()), ("latest", "http://base"), "sem pacote, a main");
        assert_eq!((parts.health_url.as_str(), parts.port), ("http://127.0.0.1:9000", 9000));
        assert_eq!(parts.layout.hangar, home.join(".hangar"));

        let claude = home.join("outra-conta");
        assert_eq!(Parts::new(&env(home, Some(&claude)), &args, "x").state_dir, claude.join(".hangar-update"), "CLAUDE_CONFIG_DIR");

        let version = home.join(".hangar/versions/0.1.0.5");
        std::fs::create_dir_all(&version).unwrap();
        std::fs::write(version.join("manifest.json"), json!({"version": "0.1.0.5", "commit": "c", "channel": "beta", "protocol": 1,
            "api": 1, "os": "linux-x86_64", "files": {}}).to_string()).unwrap();
        super::super::swap(&Layout::new(home), &version).unwrap();
        assert_eq!(Parts::new(&env(home, None), &args, "x").release.channel, "beta", "o canal do pacote instalado");
        let asked = Args::parse(&strings(&["--run", "--channel", "outro"])).unwrap();
        assert_eq!(Parts::new(&env(home, None), &asked, "x").release.channel, "outro", "o pedido vence");
        assert_eq!(Parts::new(&env(home, None), &asked, "x").health_url, "http://127.0.0.1:8765");
    }

    /// O servidor do teste como se tivesse subido do pacote.
    const PACKAGED: Option<&str> = Some("0.1.0.5");

    #[derive(Default)]
    struct FakeSpawner {
        spawned: Mutex<Vec<Vec<String>>>,
        fail: bool,
    }

    impl Spawner for FakeSpawner {
        fn spawn(&self, args: &[String]) -> std::io::Result<u32> {
            if self.fail { return Err(std::io::Error::other("sem permissão")); }
            self.spawned.lock().unwrap().push(args.to_vec());
            Ok(4242)
        }
    }

    #[test]
    fn update_start_writes_starting_spawns_once_and_refuses_while_running() {
        let dir = tempfile::tempdir().unwrap();
        let (home, claude) = (dir.path(), dir.path().join(".claude"));
        let spawner = FakeSpawner::default();
        let args = Args { task: Task::Update { channel: None, origin: Origin::Auto }, listen: DEFAULT_LISTEN.parse().unwrap() };
        assert_eq!(start(home, &claude, &args, &spawner, PACKAGED, false), Ok(Started { pid: 4242, request_id: None }));
        let state = StateFile::new(&super::super::state_dir(&claude)).read();
        assert_eq!((state["fase"].clone(), state["pid"].clone(), state["texto"].clone()), (json!("rodando"), json!(null), json!("Começando")));
        assert_eq!(state["origem"], "auto");
        assert_eq!(spawner.spawned.lock().unwrap().as_slice(), [args.argv()]);
        assert_eq!(start(home, &claude, &args, &spawner, PACKAGED, false), Err(StartError::Busy), "o executor ainda sobe");
        assert_eq!(spawner.spawned.lock().unwrap().len(), 1);

        StateFile::new(&super::super::state_dir(&claude)).write(json!({"fase": "pronto", "ok": true}));
        let restart = Args { task: Task::Restart { request_id: "pedido-1".into() }, listen: DEFAULT_LISTEN.parse().unwrap() };
        assert_eq!(start(home, &claude, &restart, &spawner, PACKAGED, false), Ok(Started { pid: 4242, request_id: Some("pedido-1".into()) }));
        let state = StateFile::new(&super::super::state_dir(&claude)).read();
        assert_eq!(state["request_id"], "pedido-1");
        assert_eq!(state["origem"], json!(null), "o reinício não é lido como a atualização de antes");

        // A trava de um executor de pé recusa também.
        StateFile::new(&super::super::state_dir(&claude)).write(json!({"fase": "pronto", "ok": true}));
        let _held = UpdateLock::try_acquire(&Layout::new(home)).unwrap();
        assert_eq!(start(home, &claude, &args, &spawner, PACKAGED, false), Err(StartError::Busy));
    }

    /// O `codigo` nulo da rodada nova não apaga o desfecho da anterior: o executor conta por ele as falhas passageiras seguidas.
    /// Lançamento que falhou no meio também não; rodada que terminou bem, sim.
    #[test]
    fn update_start_keeps_the_previous_code_for_the_round() {
        let dir = tempfile::tempdir().unwrap();
        let (home, claude) = (dir.path(), dir.path().join(".claude"));
        let state = StateFile::new(&super::super::state_dir(&claude));
        state.write(json!({"fase": "pronto", "ok": false, "codigo": "update_download_unreachable", "quedas_download": 2}));
        let args = Args { task: Task::Update { channel: None, origin: Origin::Auto }, listen: DEFAULT_LISTEN.parse().unwrap() };
        assert!(start(home, &claude, &args, &FakeSpawner { fail: true, ..FakeSpawner::default() }, PACKAGED, false).is_err());
        start(home, &claude, &args, &FakeSpawner::default(), PACKAGED, false).unwrap();
        let read = state.read();
        assert_eq!((read["codigo"].clone(), read["codigo_anterior"].clone(), read["quedas_download"].clone()),
            (json!(null), json!("update_download_unreachable"), json!(2)));

        // Rodada que terminou bem (modo desenvolvedor, migração) encerra a sequência.
        state.write(json!({"fase": "pronto", "ok": true, "codigo": null}));
        start(home, &claude, &args, &FakeSpawner::default(), PACKAGED, false).unwrap();
        assert_eq!(state.read()["codigo_anterior"], json!(null));
    }

    #[test]
    fn update_start_that_cannot_launch_says_why_in_the_state() {
        let dir = tempfile::tempdir().unwrap();
        let claude = dir.path().join(".claude");
        let args = Args { task: Task::Update { channel: None, origin: Origin::Manual }, listen: DEFAULT_LISTEN.parse().unwrap() };
        let Err(StartError::Launch(why)) = start(dir.path(), &claude, &args, &FakeSpawner { fail: true, ..FakeSpawner::default() }, PACKAGED, false) else { panic!() };
        assert!(why.contains("sem permissão"));
        let state = StateFile::new(&super::super::state_dir(&claude)).read();
        assert_eq!((state["fase"].clone(), state["ok"].clone()), (json!("pronto"), json!(false)));
    }

    #[test]
    fn update_start_refuses_an_update_while_a_test_server_is_up() {
        let dir = tempfile::tempdir().unwrap();
        let (home, claude) = (dir.path(), dir.path().join(".claude"));
        let spawner = FakeSpawner::default();
        let args = Args { task: Task::Update { channel: None, origin: Origin::Manual }, listen: DEFAULT_LISTEN.parse().unwrap() };
        let refused = start(home, &claude, &args, &spawner, PACKAGED, true);
        assert!(matches!(&refused, Err(StartError::Refused(why)) if why.contains("CP_RUST_SERVER_BIN")), "{refused:?}");
        assert!(spawner.spawned.lock().unwrap().is_empty(), "nada lançado");
        assert!(!StateFile::new(&super::super::state_dir(&claude)).path().exists(), "o estado não vira falha (nem relatório)");
        // O reinício avulso não troca versão: segue com o servidor de teste.
        let restart = Args { task: Task::Restart { request_id: "pedido-1".into() }, listen: DEFAULT_LISTEN.parse().unwrap() };
        assert!(start(home, &claude, &restart, &spawner, PACKAGED, true).is_ok());
    }

    #[test]
    fn update_start_goes_on_out_of_a_package_without_a_test_server() {
        // Binário de reserva (versão sem `bin/`) sem CP_RUST_SERVER_BIN: a atualização traz o pacote com `bin/`.
        let dir = tempfile::tempdir().unwrap();
        let (home, claude) = (dir.path(), dir.path().join(".claude"));
        let spawner = FakeSpawner::default();
        let args = Args { task: Task::Update { channel: None, origin: Origin::Manual }, listen: DEFAULT_LISTEN.parse().unwrap() };
        assert_eq!(start(home, &claude, &args, &spawner, None, false), Ok(Started { pid: 4242, request_id: None }));
        assert_eq!(spawner.spawned.lock().unwrap().len(), 1);
    }

    /// Conta os reinícios e guarda a intenção de cada um.
    #[derive(Default)]
    struct Restart(AtomicUsize, Mutex<Vec<RestartIntent>>);
    impl Restarter for Restart {
        async fn restart(&self, why: RestartIntent) -> Result<(), String> {
            self.1.lock().unwrap().push(why);
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    /// Antes do reinício o pid 10; depois, o 11 (ou o mesmo, com `same`).
    struct Health<'a>(&'a AtomicUsize, bool);
    impl HealthProbe for Health<'_> {
        async fn read(&self) -> Reading {
            let restarted = self.0.load(Ordering::SeqCst) > 0 && !self.1;
            Reading::Rust { protocol: 1, pid: Some(if restarted { 11 } else { 10 }), commit: None }
        }
    }

    fn fast() -> Settings { Settings { health_deadline: Duration::from_millis(100), health_interval: Duration::from_millis(5), ..Settings::default() } }

    #[tokio::test]
    async fn update_restart_only_proves_a_new_process_and_keeps_the_request_id() {
        let dir = tempfile::tempdir().unwrap();
        let args = Args::parse(&strings(&["--restart", "--request-id", "r1"])).unwrap();
        let parts = Parts::new(&env(dir.path(), None), &args, "x");
        let restart = Restart::default();
        StateFile::new(&parts.state_dir).write(json!({"fase": "pronto", "ok": true, "origem": "manual", "canal": "beta", "duracoes": {"baixar": 10}}));
        assert!(restart_only(&parts, "r1", &restart, &Health(&restart.0, false), &fast()).await);
        let state = StateFile::new(&parts.state_dir).read();
        assert_eq!((state["origem"].clone(), state["canal"].clone(), state["duracoes"].clone()), (json!(null), json!(null), json!(null)),
            "o reinício pela CLI não é lido como a atualização de antes");
        assert_eq!((state["fase"].clone(), state["ok"].clone(), state["request_id"].clone(), state["pid"].clone()),
            (json!("pronto"), json!(true), json!("r1"), json!(std::process::id())));
        assert_eq!(*restart.1.lock().unwrap(), [RestartIntent::new(ExitKind::Requested, "restart_only")], "a marca diz que foi o reinício avulso");

        // Outra pasta, outra trava: um filho que outro teste lança herda a descrição do arquivo da
        // trava até o exec, e a segunda chamada na mesma pasta podia achá-la ocupada.
        let dir = tempfile::tempdir().unwrap();
        let parts = Parts::new(&env(dir.path(), None), &args, "x");
        let same = Restart::default();
        assert!(!restart_only(&parts, "r2", &same, &Health(&same.0, true), &fast()).await);
        let state = StateFile::new(&parts.state_dir).read();
        assert_eq!(state["ok"], false);
        assert!(state["reinicio_erro"].as_str().unwrap().contains("mesmo de antes"));
    }

    /// Uma máquina em pacote e um checkout ao lado.
    fn packaged(dir: &Path) -> (Parts, PathBuf) {
        let home = dir.join("home");
        let version = home.join(".hangar/versions/0.1.0.5");
        std::fs::create_dir_all(&version).unwrap();
        std::fs::write(version.join("manifest.json"), json!({"version": "0.1.0.5", "commit": "c5", "channel": "latest", "protocol": 1,
            "api": 1, "os": super::super::platform(), "files": {}}).to_string()).unwrap();
        super::super::swap(&Layout::new(&home), &version).unwrap();
        let checkout = dir.join("hangar");
        std::fs::create_dir_all(checkout.join(".git")).unwrap();
        std::fs::create_dir_all(checkout.join("backend/app")).unwrap();
        let args = Args { task: Task::DevMode(DevRequest::Off), listen: DEFAULT_LISTEN.parse().unwrap() };
        (Parts::new(&env(&home, None), &args, "x"), checkout)
    }

    #[tokio::test]
    async fn update_dev_mode_writes_the_outcome_to_the_state_the_screen_reads() {
        let dir = tempfile::tempdir().unwrap();
        let (parts, checkout) = packaged(dir.path());
        let state = StateFile::new(&parts.state_dir);
        let restart = Restart::default();
        let health = Health(&restart.0, false);

        assert!(!dev_mode(&parts, &DevRequest::On(checkout.join("nada")), false, &restart, &health, &fast(), silent()).await);
        let read = state.read();
        assert_eq!((read["fase"].clone(), read["ok"].clone(), read["codigo"].clone(), read["pid"].clone()),
            (json!("pronto"), json!(false), json!("erro_dev_mode_pasta_inexistente"), json!(std::process::id())), "a tela casa o fim pelo pid");
        assert!(read["erro"].as_str().unwrap().contains("não existe"));
        assert_eq!(restart.0.load(Ordering::SeqCst), 0);

        assert!(dev_mode(&parts, &DevRequest::On(checkout.clone()), false, &restart, &health, &fast(), silent()).await);
        let read = state.read();
        assert_eq!((read["fase"].clone(), read["ok"].clone(), read["etapa"].clone(), read["pid"].clone(), read["codigo"].clone()),
            (json!("pronto"), json!(true), json!("reiniciar"), json!(std::process::id()), json!(null)));
        // A falha do download nativo aparece na tela, sem depender de um venv.
        assert!(read["avisos"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("hangar-server rust-release saiu com Some(1): sem rede")), "{read:?}");
        assert_eq!(restart.0.load(Ordering::SeqCst), 1);

        // Trava ocupada por quem não gravou o estado (o `start` acabou de gravar o "começando"): a
        // recusa vai ao estado com o pid deste processo.
        state.write(json!({"fase": "rodando", "pid": null}));
        let _held = UpdateLock::try_acquire(&parts.layout).unwrap();
        assert!(!dev_mode(&parts, &DevRequest::Off, false, &restart, &health, &fast(), silent()).await);
        let read = state.read();
        assert_eq!((read["fase"].clone(), read["ok"].clone(), read["codigo"].clone(), read["pid"].clone()),
            (json!("pronto"), json!(false), json!(super::super::dev_mode::BUSY), json!(std::process::id())));
        assert!(read["erro"].as_str().unwrap().contains("rodando"));

        // Estado com o pid de outra rodada: é dela.
        state.write(json!({"fase": "rodando", "pid": 77}));
        assert!(!dev_mode(&parts, &DevRequest::Off, false, &restart, &health, &fast(), silent()).await);
        assert_eq!((state.read()["fase"].clone(), state.read()["pid"].clone()), (json!("rodando"), json!(77)));
    }

    /// A troca que falha não herda versão nem commit da atualização anterior: o relatório citaria os dela.
    #[tokio::test]
    async fn update_dev_mode_failure_does_not_inherit_the_previous_round_target() {
        struct Refused;
        impl Restarter for Refused {
            async fn restart(&self, _why: RestartIntent) -> Result<(), String> { Err("recusado".into()) }
        }
        let dir = tempfile::tempdir().unwrap();
        let (parts, checkout) = packaged(dir.path());
        let state = StateFile::new(&parts.state_dir);
        state.write(json!({"fase": "pronto", "ok": true, "versao_de": "0.1.0.13100", "versao_para": "0.1.0.13130",
            "commit_de": "0123456789ab", "commit_para": "46aac092ffff"}));
        let counter = AtomicUsize::new(0);
        assert!(!dev_mode(&parts, &DevRequest::On(checkout), false, &Refused, &Health(&counter, false), &fast(), silent()).await);
        let read = state.read();
        assert_eq!((read["ok"].clone(), read["etapa"].clone()), (json!(false), json!("reiniciar")), "falhou depois da troca");
        assert_eq!([&read["versao_de"], &read["versao_para"], &read["commit_de"], &read["commit_para"]], [&json!(null); 4], "{read:?}");
        assert_eq!(read["tarefa"], "modo_desenvolvedor");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn update_dev_refuses_a_dirty_checkout_without_touching_it_and_pulls_a_clean_one() {
        let dir = tempfile::tempdir().unwrap();
        let clone = super::super::dev::tests::behind_clone(dir.path());
        let parts = Parts::new(&env(dir.path(), None), &Args::parse(&strings(&["--dev"])).unwrap(), "x");
        std::fs::write(clone.join("a"), "editado").unwrap();
        let restart = Restart::default();
        StateFile::new(&parts.state_dir).write(json!({"fase": "pronto", "ok": true, "origem": "manual", "codigo": "update_io", "canal": "beta", "duracoes": {"baixar": 10}}));
        assert!(!dev_update(&parts, &clone, &restart, &Health(&restart.0, false), &fast(), silent()).await);
        assert_eq!(restart.0.load(Ordering::SeqCst), 0);
        assert!(!clone.join("b").exists(), "nada foi puxado");
        let state = StateFile::new(&parts.state_dir).read();
        assert!(state["erro"].as_str().unwrap().contains("com edição"));
        assert_eq!((state["origem"].clone(), state["codigo"].clone(), state["canal"].clone(), state["duracoes"].clone()),
            (json!(null), json!(null), json!(null), json!(null)), "a rodada do desenvolvedor não é lida como a atualização de antes");

        super::super::dev::tests::sh(&clone, "git checkout -q -- a");
        assert!(dev_update(&parts, &clone, &restart, &Health(&restart.0, false), &fast(), silent()).await);
        assert!(clone.join("b").exists());
        assert_eq!(restart.0.load(Ordering::SeqCst), 1);
        assert_eq!(StateFile::new(&parts.state_dir).read()["ok"], true);
    }

    /// Runner que não roda nada.
    fn silent() -> Arc<dyn super::super::StepRunner + Send + Sync> { Arc::new(Seen::default()) }

    /// Grava o comando, a pasta, quantos reinícios já houve e se o pull já tinha trazido o `b`.
    #[derive(Default)]
    struct Seen { restarts: Option<Arc<Restart>>, calls: Mutex<Vec<(String, PathBuf, usize, bool)>> }
    impl super::super::StepRunner for Seen {
        fn run(&self, command: &str, cwd: &Path) -> super::super::StepRun {
            let restarts = self.restarts.as_ref().map_or(0, |r| r.0.load(Ordering::SeqCst));
            let pulled = cwd.join("b").exists();
            self.calls.lock().unwrap().push((command.to_owned(), cwd.to_owned(), restarts, pulled));
            super::super::StepRun { code: Some(1), output: "sem rede".into() }
        }
    }

    /// Cada atualização do modo desenvolvedor baixa o Rust da branch do checkout depois do pull e
    /// antes do reinício; a falha é aviso, e a atualização segue.
    #[cfg(unix)]
    #[tokio::test]
    async fn update_dev_fetches_the_checkout_rust_after_the_pull_and_before_the_restart() {
        let dir = tempfile::tempdir().unwrap();
        let clone = super::super::dev::tests::behind_clone(dir.path());
        let python = crate::install_root::python_exe(&clone, false);
        std::fs::create_dir_all(python.parent().unwrap()).unwrap();
        std::fs::write(&python, "").unwrap();
        let parts = Parts::new(&env(dir.path(), None), &Args::parse(&strings(&["--dev"])).unwrap(), "x");
        let restart = Arc::new(Restart::default());
        let runner = Arc::new(Seen { restarts: Some(restart.clone()), ..Seen::default() });
        assert!(dev_update(&parts, &clone, &*restart, &Health(&restart.0, false), &fast(), runner.clone()).await);
        let calls = runner.calls.lock().unwrap().clone();
        assert_eq!(calls.len(), 1);
        let (command, cwd, restarts, pulled) = &calls[0];
        assert!(command.contains("rust-release") && command.contains(&clone.display().to_string()) && !command.contains("app.rust_release"), "{command}");
        assert_eq!((cwd, *restarts, *pulled), (&clone, 0, true));
        assert_eq!(restart.0.load(Ordering::SeqCst), 1);
        let state = StateFile::new(&parts.state_dir).read();
        assert_eq!(state["ok"], true);
        assert!(state["avisos"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("sem rede")), "{state:?}");
    }
}

#[cfg(test)]
mod review_tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use super::*;

    #[test]
    fn update_executor_path_drops_the_deleted_suffix_and_says_when_nothing_exists() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("hangar-server");
        std::fs::write(&exe, "").unwrap();
        let real = crate::list::links::without_verbatim(std::fs::canonicalize(&exe).unwrap());
        assert_eq!(executor_path(&exe).unwrap(), real);
        assert_eq!(executor_path(&dir.path().join("hangar-server (deleted)")).unwrap(), real, "binário trocado com o servidor de pé");
        let error = executor_path(&dir.path().join("sumiu (deleted)")).unwrap_err().to_string();
        assert!(error.contains("não existe mais"), "{error}");
    }

    #[test]
    fn update_systemd_without_a_scope_refuses_to_launch() {
        assert!(scope_refusal(true, true, None).unwrap().contains("systemd-run"));
        let full = scope_refusal(true, true, Some("pasta cheia")).unwrap();
        assert!(full.contains("pasta cheia") && full.contains("systemd-run"), "{full}");
        assert_eq!(scope_refusal(true, false, None), None, "sem a unit, o reinício não mata o executor");
        assert_eq!(scope_refusal(false, true, Some("pasta cheia")), None);
    }

    #[test]
    fn update_child_that_dies_before_writing_its_pid_is_concluded_with_the_code_and_the_log() {
        let dir = tempfile::tempdir().unwrap();
        let state = StateFile::new(dir.path());
        let log = dir.path().join("executor.log");
        std::fs::write(&log, "linha velha\nhangar-server update: argumento inesperado: --x\n").unwrap();
        state.write(json!({"fase": "rodando", "pid": null}));
        conclude_early_exit(dir.path(), 4242, Some(2), Some((&log, 0)));
        let read = state.read();
        assert_eq!((read["fase"].clone(), read["ok"].clone(), read["pid"].clone()), (json!("pronto"), json!(false), json!(4242)),
            "a tela casa o fim pelo pid que o pedido devolveu");
        let erro = read["erro"].as_str().unwrap();
        assert!(erro.contains('2') && erro.contains("argumento inesperado"), "{erro}");

        // Quem já gravou o pid é dono do estado.
        state.write(json!({"fase": "rodando", "pid": 77, "ok": null, "erro": null}));
        conclude_early_exit(dir.path(), 4242, Some(1), Some((&log, 0)));
        assert_eq!(state.read()["fase"], "rodando");
    }

    #[test]
    fn update_child_that_dies_early_reports_only_the_log_written_after_its_launch() {
        let dir = tempfile::tempdir().unwrap();
        let state = StateFile::new(dir.path());
        let log = dir.path().join("executor.log");
        std::fs::write(&log, "update: executor de pé\nupdate: fase reiniciar\nupdate: fim outcome=Updated\n").unwrap();
        let before = std::fs::metadata(&log).unwrap().len();
        let mut appended = std::fs::OpenOptions::new().append(true).open(&log).unwrap();
        std::io::Write::write_all(&mut appended, b"hangar-server update: runtime: sem threads\n").unwrap();
        state.write(json!({"fase": "rodando", "pid": null}));
        conclude_early_exit(dir.path(), 4242, Some(1), Some((&log, before)));
        let erro = state.read()["erro"].as_str().unwrap().to_owned();
        assert!(erro.contains("sem threads"), "{erro}");
        assert!(!erro.contains("outcome=Updated") && !erro.contains("fase reiniciar"), "linhas da rodada anterior: {erro}");
    }

    /// A recusa do `systemd-run --scope` (a mesma linha do dublê de `tests/scope_retry.rs`) diz que nada mudou.
    #[test]
    fn update_child_refused_by_the_systemd_scope_says_nothing_was_touched() {
        let dir = tempfile::tempdir().unwrap();
        let state = StateFile::new(dir.path());
        let log = dir.path().join("executor.log");
        std::fs::write(&log, "Failed to start transient scope unit: Unit run-p1-i1.scope not found.\n").unwrap();
        state.write(json!({"fase": "rodando", "pid": null}));
        conclude_early_exit(dir.path(), 4242, Some(1), Some((&log, 0)));
        let read = state.read();
        assert_eq!((read["ok"].clone(), read["pid"].clone()), (json!(false), json!(4242)));
        let erro = read["erro"].as_str().unwrap();
        assert!(erro.contains("systemd") && erro.contains("nada foi trocado nem reiniciado"), "{erro}");
        assert!(!erro.contains("antes de começar"), "{erro}");
    }

    #[test]
    fn update_child_refused_with_the_runtime_dir_full_names_the_missing_space() {
        let refused = "Failed to start transient scope unit: Unit run-p1-i1.scope not found.\n";
        let full = early_exit_error(refused, Some(1), Some("pasta cheia"));
        assert!(full.contains("pasta cheia") && full.contains("nada foi trocado nem reiniciado"), "{full}");
        assert!(!early_exit_error("argumento inesperado\n", Some(2), Some("pasta cheia")).contains("pasta cheia"), "outra falha não culpa a pasta");
    }

    struct Ok1(AtomicUsize);
    impl Restarter for Ok1 {
        async fn restart(&self, _why: RestartIntent) -> Result<(), String> { self.0.fetch_add(1, Ordering::SeqCst); Ok(()) }
    }
    struct NewPid<'a>(&'a AtomicUsize);
    impl HealthProbe for NewPid<'_> {
        async fn read(&self) -> Reading { Reading::Rust { protocol: 1, pid: Some(10 + self.0.load(Ordering::SeqCst) as u32), commit: None } }
    }

    fn parts(home: &Path, warning: Option<&str>) -> Parts {
        let mut map = std::collections::BTreeMap::from([("HOME".to_owned(), home.display().to_string()),
            ("USERPROFILE".to_owned(), home.display().to_string())]);
        if let Some(w) = warning { map.insert(WARNING_ENV.into(), w.into()); }
        Parts::new(&AccountEnvironment::from_map(map), &Args::parse(&["--restart".into(), "--request-id".into(), "r".into()]).unwrap(), "x")
    }

    fn fast() -> Settings { Settings { health_deadline: Duration::from_millis(100), health_interval: Duration::from_millis(5), ..Settings::default() } }

    #[tokio::test]
    async fn update_launch_warning_reaches_the_state_after_the_executor_resets_it() {
        let dir = tempfile::tempdir().unwrap();
        let parts = parts(dir.path(), Some("o Job do servidor recusou a saída"));
        let restart = Ok1(AtomicUsize::new(0));
        assert!(restart_only(&parts, "r", &restart, &NewPid(&restart.0), &fast()).await);
        assert_eq!(StateFile::new(&parts.state_dir).read()["avisos"], json!(["o Job do servidor recusou a saída"]));
    }

    #[tokio::test]
    async fn update_lock_that_cannot_be_opened_is_written_to_the_state() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(".hangar"), "não é pasta").unwrap();
        let parts = parts(dir.path(), None);
        let restart = Ok1(AtomicUsize::new(0));
        assert!(!restart_only(&parts, "r", &restart, &NewPid(&restart.0), &fast()).await);
        let state = StateFile::new(&parts.state_dir).read();
        assert_eq!(state["ok"], false);
        assert!(state["erro"].as_str().unwrap().contains("trava"), "{state:?}");
        assert_eq!(restart.0.load(Ordering::SeqCst), 0);
    }
}

/// Conclusão do filho do checkout, separada da política do motor de pacote.
pub fn conclude_checkout_early_exit(state_dir: &Path, pid: u32, code: Option<i32>, log: Option<(&Path, u64)>) {
    let _guard = match super::git_engine::Service::transition_guard_at(state_dir) {
        Ok(Some(guard)) => guard,
        Ok(None) => return,
        Err(error) => {tracing::warn!(code="update_lock_unavailable",error = &error as &dyn std::error::Error,"conclusão do filho sem acesso à guarda");return;}
    };
    match std::fs::read_to_string(state_dir.join("rodando.lock")) {
        Ok(owner) if owner.trim() == pid.to_string() => conclude_early_exit(state_dir,pid,code,log),
        Ok(_) => {},
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
        Err(error) => tracing::warn!(code="update_lock_unavailable",error = &error as &dyn std::error::Error,"conclusão do filho sem acesso à posse"),
    }
}
