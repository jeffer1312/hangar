//! Instalar, atualizar e remover o `zap serve` da conta de agente como serviço do usuário, uma tarefa por
//! vez, com o andamento consultável pela tela.
//!
//! O programa, o registro da instalação e o aceite moram em `~/.hangar/zap-service/`; os dados do zap
//! (`--data`: chave, `config.toml` e `contas/<nome>/`), em `~/.hangar/zap/`. Remover nunca apaga os dados.
//! O serviço só existe com a conta de agente criada: é ele que roda `zap serve --conta <nome>`.
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hangar_managed_binary::jobs::{self, Jobs};
use hangar_managed_binary::record;
use hangar_managed_binary::release::Binary;
use hangar_managed_binary::service::{self, Arg, Service, ServiceId};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::client::ZapClient;
use crate::release::{self, Github, Platform, Release};
use crate::transport::Endpoint;

pub use hangar_managed_binary::jobs::Busy;
pub use hangar_managed_binary::record::Installed;

/// Teto da espera pelo socket da conta depois de (re)ligar o serviço.
const START_TIMEOUT: Duration = Duration::from_secs(30);
const START_POLL: Duration = Duration::from_millis(500);
/// Prazo de cada `/status` da espera: o zap que acabou de subir responde logo.
const STATUS_TIMEOUT: Duration = Duration::from_secs(3);
/// O mesmo prazo que o vigia do zap no Windows dá ao encerramento ordenado.
const ORDERLY_STOP: Duration = Duration::from_secs(20);
const STOP_POLL: Duration = Duration::from_millis(200);
/// Teto do `zap contas adicionar`: com `--sem-servico` ele só grava a pasta e a marca.
const ACCOUNT_TIMEOUT: Duration = Duration::from_secs(30);
/// O nome da conta de agente que o Hangar cria.
pub const ACCOUNT: &str = "hangar";
/// O arquivo que pede ao `zap serve` da conta o encerramento ordenado no Windows, onde não há SIGTERM.
const STOP_FILE: &str = "zap.parar";
const PID_FILE: &str = "zap.pid";

/// Uma conta de agente por servidor Hangar: a unit é fixa e a conta vai nos argumentos.
pub const SERVICE: ServiceId = ServiceId {
    unit: "hangar-zap.service",
    launchd_label: "dev.hangar.zap",
    task: "hangar-zap",
    description: "WhatsApp do agente do Hangar (zap)",
    no_restart_exit: &[],
};

/// Versão do texto de risco que a pessoa aceitou.
pub const ACCEPT_TEXT_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paths {
    pub home: PathBuf,
    /// `--data` do zap.
    pub data: PathBuf,
    /// Programa (`bin/<versão>/`), registro da instalação, aceite e a última procura de atualização.
    pub service: PathBuf,
}

/// De onde vem a release: o repositório do zap, salvo no teste.
#[derive(Clone, Debug)]
pub struct Context {
    pub paths: Paths,
    pub platform: Platform,
    pub github: Github,
    pub binary: Binary,
    /// Aceita pré-release: só no teste, que prova a atualização com uma rc do fork.
    pub prerelease: bool,
    /// A glibc da máquina (`release::local_glibc`); `None` fora do Linux com glibc.
    pub glibc: Option<String>,
}

/// Por que o zap não roda nesta máquina.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsupported {
    /// O zap não publica pacote para o sistema ou o processador.
    Platform,
    /// Linux com a glibc abaixo de `release::MIN_GLIBC`, ou sem como lê-la.
    Glibc,
}

impl Unsupported {
    pub fn code(self) -> &'static str {
        match self {
            Self::Platform => "platform",
            Self::Glibc => "glibc_too_old",
        }
    }
}

/// A conta de agente que o zap tem na pasta de dados: o nome e onde o `zap serve` dela atende.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalAgent {
    pub name: String,
    pub endpoint: Endpoint,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Download,
    Account,
    Service,
    Start,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub code: &'static str,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Installed,
    AccountCreated,
    Updated,
    AlreadyLatest,
    /// O relógio já viu esta tag falhar: nem baixou.
    Skipped,
}

/// Quem pediu a atualização.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// O relógio do servidor: pula a tag que já falhou.
    Auto,
    /// O botão da tela: tenta de novo.
    Manual,
}

/// A última procura de atualização, em `update-check.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateCheck {
    pub latest: String,
    pub checked_at: String,
    /// A tag cuja troca falhou depois de o serviço passar para ela: o relógio não a tenta de novo. A falha antes disso
    /// (procura, download, conferência) não prende a tag, e a próxima passada tenta outra vez.
    #[serde(default)]
    pub failed: Option<String>,
}

/// Uma passada da atualização automática.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoUpdate {
    pub from: String,
    pub to: String,
    pub result: Result<Outcome, Failure>,
}

pub type Installer = Jobs<Step, Outcome, Failure>;
pub type Reservation = jobs::Reservation<Step, Outcome, Failure>;

impl Paths {
    pub fn new(home: &Path) -> Self {
        let hangar = home.join(".hangar");
        Self { home: home.to_path_buf(), data: hangar.join("zap"), service: hangar.join("zap-service") }
    }

    pub fn record(&self) -> PathBuf {
        self.service.join("install.json")
    }

    pub fn accepted(&self) -> PathBuf {
        self.service.join("accepted.json")
    }

    pub fn update_check(&self) -> PathBuf {
        self.service.join("update-check.json")
    }

    /// A marca do zap pausado pelo dono.
    pub fn paused(&self) -> PathBuf {
        self.service.join("paused.json")
    }
}

impl Context {
    /// O zap de verdade (`WSjunior/zap`, sem pré-release). Num build de depuração, `HANGAR_ZAP_RELEASE_REPO`
    /// (`dono/projeto`) e `HANGAR_ZAP_PRERELEASE=1` trocam a origem para a prova manual com o fork.
    pub fn new(home: &Path) -> Self {
        let mut ctx = Self {
            paths: Paths::new(home),
            platform: Platform::local(),
            github: Github::default(),
            binary: release::BINARY,
            prerelease: false,
            glibc: release::local_glibc(),
        };
        if cfg!(debug_assertions) {
            if let Some(repo) = std::env::var("HANGAR_ZAP_RELEASE_REPO").ok().filter(|r| valid_repo(r)) {
                // Uma vez por processo: o `Binary` guarda o repositório como texto estático.
                ctx.binary.repo = Box::leak(repo.into_boxed_str());
            }
            ctx.prerelease = std::env::var("HANGAR_ZAP_PRERELEASE").is_ok_and(|v| v == "1");
        }
        ctx
    }

    pub fn unsupported(&self) -> Option<Unsupported> {
        if !release::supported(self.platform) {
            return Some(Unsupported::Platform);
        }
        (self.platform.os == "linux" && !self.glibc.as_deref().is_some_and(release::glibc_ok)).then_some(Unsupported::Glibc)
    }

    pub fn supported(&self) -> bool {
        self.unsupported().is_none()
    }

    fn service(&self, binary: &Path, account: &str) -> Service {
        Service { id: SERVICE, executable: binary.to_path_buf(), args: serve_args(account, &self.paths.data) }
    }

    fn windows(&self) -> bool {
        self.platform.os == "windows"
    }
}

fn valid_repo(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let ok = |p: Option<&str>| p.is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)));
    ok(parts.next()) && ok(parts.next()) && parts.next().is_none()
}

impl Failure {
    pub fn new(code: &'static str, detail: impl Into<String>) -> Self {
        Self { code, detail: detail.into() }
    }
}

impl jobs::Step for Step {
    fn name(self) -> &'static str {
        match self {
            Self::Download => "download",
            Self::Account => "account",
            Self::Service => "service",
            Self::Start => "start",
        }
    }
}

impl jobs::Outcome for Outcome {
    fn name(&self) -> &'static str {
        match self {
            Self::Installed => "installed",
            Self::AccountCreated => "account_created",
            Self::Updated => "updated",
            Self::AlreadyLatest => "already_latest",
            Self::Skipped => "skipped",
        }
    }
}

impl jobs::Failure for Failure {
    fn code(&self) -> &str {
        self.code
    }

    fn detail(&self) -> &str {
        &self.detail
    }

    fn crashed(kind: &'static str, error: &tokio::task::JoinError) -> Self {
        tracing::error!(kind, %error, "zap: a tarefa de instalação parou no meio");
        Self::new("zap_job_crashed", format!("a tarefa parou no meio: {error}"))
    }
}

impl From<hangar_managed_binary::release::Error> for Failure {
    fn from(e: hangar_managed_binary::release::Error) -> Self {
        let detail = format!("{e:?}");
        Self::new(e.code(&release::CODES), detail)
    }
}

impl From<service::Error> for Failure {
    fn from(e: service::Error) -> Self {
        Self::new(e.code(&release::CODES), format!("{}: {}", e.step, e.detail))
    }
}

/// O que o serviço roda: `zap serve --conta <nome> --data <dados>`.
pub(crate) fn serve_args(account: &str, data: &Path) -> Vec<Arg> {
    vec![
        Arg::Plain("serve".into()),
        Arg::Plain("--conta".into()),
        Arg::Plain(account.into()),
        Arg::Plain("--data".into()),
        Arg::Path(data.to_path_buf()),
    ]
}

/// O que cria a conta de agente: com `--sem-servico` o zap não mexe no systemd (o serviço é do Hangar), e com
/// `--data` a conta, a chave e a configuração ficam na pasta do Hangar.
pub(crate) fn account_args(account: &str, owner: &str, data: &Path) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> =
        ["contas", "adicionar", account, "--agente", "--dono", owner, "--sem-servico", "--data"].iter().map(Into::into).collect();
    args.push(data.as_os_str().to_owned());
    args
}

/// O nome serve de conta do zap (e de argumento da unit): letras minúsculas, números e hífens.
fn account_name_ok(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-')
}

/// A conta de agente da pasta de dados do zap: a primeira, em ordem alfabética, com `tipo = "agente"` no
/// `conta.toml` dela. Lê o disco.
pub fn local_agent(data: &Path) -> Option<LocalAgent> {
    #[derive(Deserialize)]
    struct AccountFile {
        #[serde(default)]
        tipo: String,
    }
    let accounts = data.join("contas");
    let mut names: Vec<String> = std::fs::read_dir(&accounts)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| account_name_ok(name))
        .collect();
    names.sort();
    let name = names.into_iter().find(|name| {
        let read = std::fs::read_to_string(accounts.join(name).join("conta.toml")).map_err(|e| e.to_string())
            .and_then(|text| toml::from_str::<AccountFile>(&text).map_err(|e| e.to_string()));
        match read {
            Ok(file) => file.tipo == "agente",
            // A conta que não se lê some da tela sem o log dizer qual e por quê.
            Err(error) => {
                tracing::warn!(account = %name, %error, "zap: conta.toml ilegível ou inválido; a conta fica de fora");
                false
            }
        }
    })?;
    Some(LocalAgent { endpoint: Endpoint::for_account(data, &name), name })
}

pub fn current(paths: &Paths) -> Option<Installed> {
    record::read(&paths.record())
}

/// Quando a pessoa aceitou o aviso de risco, ou `None`.
pub fn accepted_at(paths: &Paths) -> Option<String> {
    let raw = std::fs::read(paths.accepted()).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&raw).ok()?;
    value["at"].as_str().map(str::to_owned)
}

/// Grava `accepted.json` `{"at","text_version"}` com a hora de agora.
///
/// # Errors
///
/// `zap_accept_write_failed` quando o arquivo não grava.
pub fn accept(paths: &Paths) -> Result<(), Failure> {
    let body = json!({"at": now(), "text_version": ACCEPT_TEXT_VERSION}).to_string();
    write_file(&paths.accepted(), body.as_bytes()).map_err(|e| Failure::new("zap_accept_write_failed", e))
}

pub fn read_update_check(paths: &Paths) -> Option<UpdateCheck> {
    serde_json::from_slice(&std::fs::read(paths.update_check()).ok()?).ok()
}

/// Baixa e confere o programa (se preciso) e, com a conta de agente criada e sem pausa, liga o serviço dela e espera
/// o socket. Já instalado e de pé, não mexe em nada.
///
/// # Errors
///
/// `zap_unsupported` fora de Linux e Windows x86_64 ou com a glibc velha; falha do download, da conferência, do
/// serviço ou da subida.
pub async fn install(ctx: &Context, progress: &(dyn Fn(Step) + Send + Sync)) -> Result<Outcome, Failure> {
    if !ctx.supported() {
        return Err(unsupported(ctx));
    }
    let account = local_agent(&ctx.paths.data);
    if current(&ctx.paths).is_some() && let Some(account) = &account && up(account).await {
        return Ok(Outcome::Installed);
    }
    let installed = match current(&ctx.paths) {
        Some(found) => found,
        None => {
            progress(Step::Download);
            let latest = release::latest(&ctx.github, &ctx.binary, ctx.prerelease).await?;
            let binary = ctx.binary.fetch(&ctx.github, &latest, ctx.platform, &ctx.paths.service).await?;
            release::check(&binary).await?;
            let installed = Installed { tag: latest.tag, binary };
            write_record(&ctx.paths, &installed)?;
            installed
        }
    };
    // Pausado, só o dono religa.
    if let Some(account) = account.filter(|_| !paused(&ctx.paths)) {
        start_service(ctx, &installed, &account, progress).await?;
    }
    Ok(Outcome::Installed)
}

/// O dono pausou o zap: o serviço está parado e nada além do religar o sobe.
pub fn paused(paths: &Paths) -> bool {
    paths.paused().is_file()
}

/// Para o `zap serve` da conta e o marca como pausado, sem tirar o serviço nem a sessão do WhatsApp: o logon, a
/// instalação e a atualização automática não o religam.
///
/// # Errors
///
/// `zap_not_installed`; `zap_no_account`; `zap_pause_failed` sem a marca gravada; a recusa do gerenciador, que
/// deixa o zap sem a marca.
pub async fn pause(ctx: &Context) -> Result<(), Failure> {
    current(&ctx.paths).ok_or_else(not_installed)?;
    let account = local_agent(&ctx.paths.data).ok_or_else(no_account)?;
    // A marca vem antes da parada: o ouvinte do Assistente sai antes de o socket sumir.
    write_file(&ctx.paths.paused(), json!({"at": now()}).to_string().as_bytes()).map_err(|e| Failure::new("zap_pause_failed", e))?;
    let stopped = match service::set_autostart(&ctx.paths.home, &SERVICE, false).await {
        Err(error) => Err(Failure::from(error)),
        Ok(()) => {
            let rest = async {
                orderly_stop(ctx, &account.name).await?;
                // No Windows a parada ordenada já parou a tarefa.
                if !ctx.windows() {
                    service::stop(&ctx.paths.home, &ctx.paths.service, &SERVICE).await?;
                }
                Ok::<(), Failure>(())
            }.await;
            // O zap segue de pé: sem religar a subida, o próximo logon não o sobe.
            if rest.is_err() && let Err(error) = service::set_autostart(&ctx.paths.home, &SERVICE, true).await {
                tracing::warn!(step = %error.step, detail = %error.detail, "zap: a subida no logon ficou desligada sem a pausa");
            }
            rest
        }
    };
    if let Err(failure) = &stopped {
        tracing::warn!(code = failure.code, detail = %failure.detail, "zap: a pausa não parou o serviço; o zap segue como estava");
        if let Err(error) = std::fs::remove_file(ctx.paths.paused()) {
            tracing::warn!(%error, "zap: a marca de pausa ficou sem a pausa");
        }
    }
    stopped
}

/// Religa o zap pausado e espera o socket responder; a sessão do WhatsApp que ficou nos dados volta conectada. O
/// registro do serviço liga de novo a subida no logon.
///
/// # Errors
///
/// `zap_not_installed`; `zap_no_account`; `zap_resume_failed` sem tirar a marca; falha do serviço ou da subida.
pub async fn resume(ctx: &Context, progress: &(dyn Fn(Step) + Send + Sync)) -> Result<(), Failure> {
    let installed = current(&ctx.paths).ok_or_else(not_installed)?;
    let account = local_agent(&ctx.paths.data).ok_or_else(no_account)?;
    remove_if_present(&ctx.paths.paused()).map_err(|e| Failure::new("zap_resume_failed", e))?;
    start_service(ctx, &installed, &account, progress).await
}

fn remove_if_present(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", path.display())),
        _ => Ok(()),
    }
}

/// Cria a conta de agente com `owner` de dono e liga o serviço dela.
///
/// # Errors
///
/// `zap_not_installed`; `zap_account_exists` com uma conta de agente na pasta; `zap_account_refused` com a
/// recusa do zap (dono inválido, por exemplo) no detalhe; falha do serviço ou da subida.
pub async fn create_account(ctx: &Context, owner: &str, progress: &(dyn Fn(Step) + Send + Sync)) -> Result<Outcome, Failure> {
    let installed = current(&ctx.paths).ok_or_else(not_installed)?;
    if let Some(existing) = local_agent(&ctx.paths.data) {
        return Err(Failure::new("zap_account_exists", format!("a conta de agente {} já existe", existing.name)));
    }
    progress(Step::Account);
    run_account_command(&installed.binary, &account_args(ACCOUNT, owner, &ctx.paths.data)).await?;
    let account = local_agent(&ctx.paths.data)
        .ok_or_else(|| Failure::new("zap_account_missing", "o zap criou a conta sem a marca de agente"))?;
    start_service(ctx, &installed, &account, progress).await?;
    Ok(Outcome::AccountCreated)
}

async fn run_account_command(binary: &Path, args: &[std::ffi::OsString]) -> Result<(), Failure> {
    let refused = |detail: String| Failure::new("zap_account_refused", detail);
    let output = tokio::time::timeout(ACCOUNT_TIMEOUT, release::command(binary).args(args).output()).await
        .map_err(|_| refused("o zap não respondeu".into()))?
        .map_err(|e| refused(e.to_string()))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(refused(stderr.trim().chars().take(400).collect()))
}

/// Registra o serviço da conta apontando para `installed`, (re)liga e espera o socket responder.
async fn start_service(ctx: &Context, installed: &Installed, account: &LocalAgent, progress: &(dyn Fn(Step) + Send + Sync)) -> Result<(), Failure> {
    progress(Step::Service);
    orderly_stop(ctx, &account.name).await?;
    service::register(&ctx.paths.home, &ctx.paths.service, &ctx.service(&installed.binary, &account.name)).await?;
    progress(Step::Start);
    wait_up(account).await
}

/// O socket da conta responde ao `/status`.
async fn up(account: &LocalAgent) -> bool {
    ZapClient::new(account.endpoint.clone()).with_timeout(STATUS_TIMEOUT).status().await.is_ok()
}

async fn wait_up(account: &LocalAgent) -> Result<(), Failure> {
    let deadline = Instant::now() + START_TIMEOUT;
    loop {
        if up(account).await {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(Failure::new("zap_start_timeout", format!("o zap da conta {} não respondeu em {} s", account.name, START_TIMEOUT.as_secs())));
        }
        tokio::time::sleep(START_POLL).await;
    }
}

/// No Windows, antes de o gerenciador matar o processo, o `zap.parar` pede o encerramento ordenado: a ligação em
/// andamento fica no histórico e a sessão se desconecta. No Linux, o `systemctl` manda SIGTERM, que o zap já trata.
async fn orderly_stop(ctx: &Context, account: &str) -> Result<(), Failure> {
    if !ctx.windows() {
        return Ok(());
    }
    let dir = ctx.paths.data.join("contas").join(account);
    let pid_file = dir.join(PID_FILE);
    let alive = move || {
        // Sem saber se o processo vive, conta como vivo: matar antes do prazo perde a ligação em andamento.
        std::fs::read_to_string(&pid_file).ok().and_then(|t| t.trim().parse::<u32>().ok())
            .is_some_and(|pid| hangar_core::terminal_process::pid_alive(pid).unwrap_or_else(|error| {
                tracing::warn!(pid, %error, "zap: não deu para saber se o processo saiu; espera o prazo da parada");
                true
            }))
    };
    let (home, managed) = (ctx.paths.home.clone(), ctx.paths.service.clone());
    stop_then(&dir, alive, ORDERLY_STOP, || async move {
        service::stop(&home, &managed, &SERVICE).await.map_err(Failure::from)
    }).await
}

/// Grava o pedido de parada na pasta da conta, espera `alive` dizer que o processo saiu (até `wait`) e só então
/// roda `force`, que mata o que sobrou. Sem a pasta da conta não há processo a avisar.
pub(crate) async fn stop_then<F, Fut>(account_dir: &Path, alive: impl Fn() -> bool, wait: Duration, force: F) -> Result<(), Failure>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<(), Failure>>,
{
    if account_dir.is_dir() && alive() {
        let request = account_dir.join(STOP_FILE);
        std::fs::write(&request, b"").map_err(|e| Failure::new("zap_stop_failed", format!("{}: {e}", request.display())))?;
        let deadline = Instant::now() + wait;
        while alive() && Instant::now() < deadline {
            tokio::time::sleep(STOP_POLL).await;
        }
    }
    force().await
}

/// A troca pela release mais nova da versão maior; se a nova não responder, volta para a anterior.
///
/// # Errors
///
/// `zap_not_installed`; `zap_paused`; falha da procura, do download, da conferência; `zap_update_rolled_back`
/// quando a nova não subiu e a anterior voltou; `zap_update_no_rollback` quando nem a anterior voltou.
pub async fn update(ctx: &Context, mode: Mode, progress: &(dyn Fn(Step) + Send + Sync)) -> Result<Outcome, Failure> {
    current(&ctx.paths).ok_or_else(not_installed)?;
    progress(Step::Download);
    let latest = release::latest(&ctx.github, &ctx.binary, ctx.prerelease).await?;
    update_to(ctx, mode, &latest, &|| false, progress).await
}

/// [`update`] para a release já achada. No relógio (`Mode::Auto`), o zap pausado, a tag que já falhou, `in_use`
/// e o pareamento em curso adiam a troca (`Skipped`): religar derrubaria o que está em andamento.
///
/// # Errors
///
/// As de [`update`].
pub async fn update_to(
    ctx: &Context,
    mode: Mode,
    latest: &Release,
    in_use: &(dyn Fn() -> bool + Send + Sync),
    progress: &(dyn Fn(Step) + Send + Sync),
) -> Result<Outcome, Failure> {
    let old = current(&ctx.paths).ok_or_else(not_installed)?;
    if paused(&ctx.paths) {
        return match mode {
            Mode::Auto => Ok(Outcome::Skipped),
            Mode::Manual => Err(Failure::new("zap_paused", "o zap está pausado; religue antes de atualizar")),
        };
    }
    if !release::newer(&latest.tag, &old.tag) {
        save_check(&ctx.paths, &latest.tag, None);
        return Ok(Outcome::AlreadyLatest);
    }
    if mode == Mode::Auto && read_update_check(&ctx.paths).is_some_and(|c| c.failed.as_deref() == Some(latest.tag.as_str())) {
        return Ok(Outcome::Skipped);
    }
    let mut switching = false;
    let result = switch(ctx, mode, &old, latest, in_use, &mut switching, progress).await;
    record_check(&ctx.paths, &latest.tag, switching, &result);
    result
}

/// Só a falha depois de o serviço passar para a nova (`switching`) prende a tag em `failed`; a de antes e o
/// adiamento guardam o `failed` que a mesma tag já tinha.
fn record_check(paths: &Paths, latest: &str, switching: bool, result: &Result<Outcome, Failure>) {
    let kept = || read_update_check(paths).filter(|c| c.latest == latest).and_then(|c| c.failed);
    let failed = match result {
        Ok(Outcome::Skipped) => kept(),
        Ok(_) => None,
        Err(_) if switching => Some(latest.to_owned()),
        Err(_) => kept(),
    };
    save_check(paths, latest, failed);
}

/// O zap da conta está pareando: o QR ou o código esperam o celular, que ainda não confirmou.
async fn pairing_now(account: Option<&LocalAgent>) -> bool {
    let Some(account) = account else { return false };
    let client = ZapClient::new(account.endpoint.clone()).with_timeout(STATUS_TIMEOUT);
    client.connection().await.is_ok_and(|connection| connection.pairing.is_some_and(|pairing| !pairing.confirmed))
}

async fn switch(
    ctx: &Context,
    mode: Mode,
    old: &Installed,
    latest: &Release,
    in_use: &(dyn Fn() -> bool + Send + Sync),
    switching: &mut bool,
    progress: &(dyn Fn(Step) + Send + Sync),
) -> Result<Outcome, Failure> {
    let (binary, fetched) = ctx.binary.fetch_new(&ctx.github, latest, ctx.platform, &ctx.paths.service).await?;
    if let Err(failure) = release::check(&binary).await {
        discard(old, &binary, fetched);
        return Err(failure);
    }
    let new = Installed { tag: latest.tag.clone(), binary };
    let account = local_agent(&ctx.paths.data);
    // Religar derruba o pedido em andamento, a ligação e o pareamento: o relógio deixa para a próxima passada.
    if mode == Mode::Auto && (in_use() || pairing_now(account.as_ref()).await) {
        tracing::info!(from = %old.tag, to = %new.tag, "zap: em uso ou pareando; a troca fica para a próxima passada");
        discard(old, &new.binary, fetched);
        return Ok(Outcome::Skipped);
    }
    *switching = true;
    if let Some(account) = account
        && let Err(failure) = start_service(ctx, &new, &account, progress).await
    {
        tracing::warn!(code = failure.code, from = %old.tag, to = %new.tag, "zap: a versão nova não subiu; voltando para a anterior");
        return Err(match start_service(ctx, old, &account, progress).await {
            Ok(()) => {
                discard(old, &new.binary, fetched);
                Failure::new("zap_update_rolled_back", format!("{} não subiu ({}: {}); a {} voltou", new.tag, failure.code, failure.detail, old.tag))
            }
            Err(back) => Failure::new("zap_update_no_rollback",
                format!("{} não subiu ({}); a {} também não ({}: {})", new.tag, failure.code, old.tag, back.code, back.detail)),
        });
    }
    write_record(&ctx.paths, &new)?;
    if let Some(dir) = old.binary.parent().filter(|d| Some(*d) != new.binary.parent()) {
        remove_version_dir(dir, "zap: atualizado, mas a pasta da versão anterior ficou");
    }
    Ok(Outcome::Updated)
}

/// O programa baixado e não usado sai; o que já estava na pasta pode ser o que o serviço roda.
fn discard(old: &Installed, binary: &Path, fetched: bool) {
    if fetched && let Some(dir) = binary.parent().filter(|d| Some(*d) != old.binary.parent()) {
        remove_version_dir(dir, "zap: a versão baixada e não usada ficou na pasta");
    }
}

fn remove_version_dir(dir: &Path, why: &'static str) {
    if let Err(error) = std::fs::remove_dir_all(dir) {
        tracing::warn!(dir = %dir.display(), %error, "{why}");
    }
}

fn save_check(paths: &Paths, latest: &str, failed: Option<String>) {
    let check = UpdateCheck { latest: latest.to_owned(), checked_at: now(), failed };
    let written = serde_json::to_vec(&check).map_err(|e| e.to_string()).and_then(|body| write_file(&paths.update_check(), &body));
    if let Err(error) = written {
        tracing::warn!(%error, "zap: a procura de atualização não ficou gravada");
    }
}

/// O que a passada do relógio tem a fazer, sem a vez: `None` sem zap instalado; senão a release mais nova, ou a
/// falha da procura.
pub async fn auto_latest(ctx: &Context) -> Option<(Installed, Result<Release, Failure>)> {
    let old = current(&ctx.paths)?;
    Some((old, release::latest(&ctx.github, &ctx.binary, ctx.prerelease).await))
}

/// Para e tira o serviço e apaga o programa e o registro. Os dados do zap (`--data`) e o aceite ficam.
///
/// # Errors
///
/// Falha do gerenciador de serviços ou ao apagar a pasta do programa.
pub async fn uninstall(ctx: &Context) -> Result<(), Failure> {
    if let Some(account) = local_agent(&ctx.paths.data) {
        orderly_stop(ctx, &account.name).await?;
    }
    service::unregister(&ctx.paths.home, &ctx.paths.service, &SERVICE).await?;
    // Instalar de novo é religar: a pausa não sobrevive à remoção.
    remove_if_present(&ctx.paths.paused()).map_err(|e| Failure::new("zap_remove_failed", e))?;
    let gone = |path: &Path, e: std::io::Error| Failure::new("zap_remove_failed", format!("{}: {e}", path.display()));
    let bin = ctx.paths.service.join("bin");
    match std::fs::remove_dir_all(&bin) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(gone(&bin, e)),
        _ => {}
    }
    match std::fs::remove_file(ctx.paths.record()) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(gone(&ctx.paths.record(), e)),
        _ => Ok(()),
    }
}

fn unsupported(ctx: &Context) -> Failure {
    let Context { platform, .. } = ctx;
    match ctx.unsupported() {
        Some(Unsupported::Glibc) => Failure::new("zap_unsupported", format!("o zap precisa da glibc {}.{} ou mais nova; esta máquina tem {}",
            release::MIN_GLIBC.0, release::MIN_GLIBC.1, ctx.glibc.as_deref().unwrap_or("uma que não se lê"))),
        _ => Failure::new("zap_unsupported", format!("o zap não publica pacote para {} {}", platform.os, platform.arch)),
    }
}

fn not_installed() -> Failure {
    Failure::new("zap_not_installed", "o zap não está instalado")
}

fn no_account() -> Failure {
    Failure::new("zap_no_account", "a conta de agente do zap ainda não foi criada")
}

fn write_record(paths: &Paths, installed: &Installed) -> Result<(), Failure> {
    record::write(&paths.record(), &installed.tag, &installed.binary).map_err(|e| Failure::new(release::CODES.write_failed, e.to_string()))
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("{}: {e}", path.display());
    std::fs::create_dir_all(path.parent().expect("arquivo tem pasta")).map_err(failed)?;
    hangar_core::fs::atomic_write(path, bytes).map_err(failed)
}

#[cfg(test)]
mod tests;
