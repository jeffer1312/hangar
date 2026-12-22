//! Atualização automática do Ardia já instalado no Linux (Beta; liga junto com o Ardia e pode ser desligada à parte).
//!
//! Instalado pelo pacman: só o pacote do Ardia, da versão estável do repositório dele. Instalado pelo Hangar:
//! até a versão fixada. No Windows e no macOS o Ardia tem atualizador próprio, e o Hangar não mexe.
use std::{
    io::{Read, Seek},
    path::{Path, PathBuf},
    process::Output,
    sync::{LazyLock, Mutex, PoisonError},
    time::{Duration, SystemTime},
};

use serde::Serialize;
use tokio::sync::Notify;

use super::{
    detect::{self, InstallState},
    install::{self, Failure, Installer},
};

const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
const RETRY_AFTER_ERROR: Duration = Duration::from_secs(60 * 60);
/// Com versão esperando o Ardia fechar: só olha os processos, sem rede.
const POLL_PENDING: Duration = Duration::from_secs(60);
const POLL_IDLE: Duration = Duration::from_secs(10 * 60);
const QUERY_TIMEOUT: Duration = Duration::from_secs(30);
const PACMAN_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const MAX_DB_BYTES: usize = 8 * 1024 * 1024;
const PACMAN_REPO: &str = "ardia";
pub(super) const NO_PERMISSION: &str = "ardia_update_no_permission";
const WINDOW_OPEN: &str = "ardia_update_window_open";
const TURNED_OFF: &str = "ardia_update_turned_off";
const HELD: &str = "ardia_update_held";
const SUPERSEDED: &str = "ardia_update_superseded";
const CHECK_FAILED: &str = "ardia_update_check_failed";
const DOWNLOAD_FAILED: &str = "ardia_download_failed";
const PACMAN_BUSY: &str = "ardia_update_pacman_busy";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Status {
    #[default]
    Idle,
    Checking,
    Current,
    Updating { latest: String },
    WaitingClose { latest: String },
    NoPermission { latest: String, command: String },
    /// Versão segurada pela pessoa no `pacman.conf` (`IgnorePkg`).
    Held,
    Failed { detail: String },
}

static STATUS: Mutex<Status> = Mutex::new(Status::Idle);
static WAKE: LazyLock<Notify> = LazyLock::new(Notify::new);

pub fn status() -> Status {
    STATUS.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

fn set_status(next: Status) {
    *STATUS.lock().unwrap_or_else(PoisonError::into_inner) = next;
}

/// A escolha mudou: confere já, sem esperar o próximo dia.
pub fn choice_changed(enabled: bool) {
    set_status(if enabled { Status::Checking } else { Status::Idle });
    WAKE.notify_one();
}

/// De onde vem a versão nova desta instalação.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Managed,
    Pacman { package: String, server: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Candidate {
    Managed,
    Pacman { package: String, version: String, url: String },
}

impl Candidate {
    fn latest(&self) -> String {
        match self {
            Self::Managed => install::PINNED_VERSION.to_owned(),
            // Sem o número do empacotamento (`-1`), que não é versão do Ardia.
            Self::Pacman { version, .. } => version.rsplit_once('-').map_or(version.as_str(), |(v, _)| v).to_owned(),
        }
    }
}

/// `None` quando o Hangar não sabe atualizar esta instalação; a tela então não mostra a opção.
pub async fn source(state: &InstallState) -> Result<Option<Source>, Failure> {
    if !cfg!(target_os = "linux") {
        return Ok(None);
    }
    let path = match state {
        InstallState::Absent => return Ok(None),
        InstallState::Managed { .. } => return Ok(Some(Source::Managed)),
        InstallState::External { path, .. } => path.to_string_lossy(),
    };
    let Some(package) = ask("pacman", &["-Qqo", "--", &path]).await? else { return Ok(None) };
    let Some(servers) = ask("pacman-conf", &["--repo", PACMAN_REPO, "Server"]).await? else { return Ok(None) };
    let server = servers.lines().map(str::trim).find(|s| s.starts_with("https://"));
    Ok(package.lines().next().zip(server).map(|(package, server)| Source::Pacman {
        package: package.trim().to_owned(),
        server: server.trim_end_matches('/').to_owned(),
    }))
}

/// Confere uma vez por dia e atualiza com o Ardia fechado, enquanto a opção estiver ligada.
pub async fn run(installer: &'static Installer, home: PathBuf, hangar_dir: PathBuf, diary: Option<PathBuf>) {
    let diary = diary.as_deref();
    let mut next_check = SystemTime::UNIX_EPOCH;
    let mut pending: Option<Candidate> = None;
    let mut denied: Option<Candidate> = None;
    loop {
        let mut checked = false;
        if super::read_config(&hangar_dir).auto_update {
            // Relógio do sistema: o monotônico para enquanto o notebook dorme. A versão que espera também é
            // conferida de novo: o repositório pode já ter trocado o pacote.
            if SystemTime::now() >= next_check {
                checked = true;
                let before = status();
                set_status(Status::Checking);
                pending = None;
                let denied_before = denied.take();
                next_check = SystemTime::now() + CHECK_EVERY;
                match find(&home, &hangar_dir).await {
                    Ok(Found::Unsupported) => set_status(Status::Idle),
                    Ok(Found::Held) => set_status(Status::Held),
                    Ok(Found::Current) => set_status(Status::Current),
                    Ok(Found::Newer(candidate)) => pending = Some(candidate),
                    Err(failure) => {
                        check_failure(diary, "não consegui conferir a versão nova", failure);
                        // O aviso de antes continua valendo: a consulta não o desmentiu.
                        if matches!(before, Status::Failed { .. } | Status::NoPermission { .. }) {
                            set_status(before);
                            denied = denied_before;
                        }
                        next_check = SystemTime::now() + RETRY_AFTER_ERROR;
                    }
                }
            }
            // A pessoa rodou o comando que a tela mostrou: o aviso sai sem esperar o próximo dia.
            if let Some(candidate) = &denied
                && matches!(is_newer(&home, &hangar_dir, candidate).await, Ok(false))
            {
                denied = None;
                checked = true;
                set_status(Status::Current);
            }
            if let Some(candidate) = pending.take() {
                match apply(installer, &home, &hangar_dir, diary, candidate).await {
                    Applied::Done => {}
                    Applied::Waiting(candidate) => pending = Some(candidate),
                    Applied::Denied(candidate) => denied = Some(candidate),
                    Applied::Failed => next_check = SystemTime::now() + RETRY_AFTER_ERROR,
                }
            }
            // Também quando o navegador foi atualizado por fora, ou quando a CLI falhou da outra vez.
            if checked && status() == Status::Current {
                installer.sync_cli(&home, &hangar_dir).await;
            }
        } else {
            (pending, denied) = (None, None);
            next_check = SystemTime::UNIX_EPOCH;
            set_status(Status::Idle);
        }
        installer.start_deferred_cli(&home, &hangar_dir);
        let wait = if pending.is_some() || denied.is_some() { POLL_PENDING } else { POLL_IDLE };
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            () = WAKE.notified() => next_check = SystemTime::UNIX_EPOCH,
        }
    }
}

/// A atualização falhou: o detalhe vai só à tela, porque pode trazer a saída do pacman ou do instalador.
fn fail(diary: Option<&Path>, what: &'static str, failure: Failure) {
    tracing::warn!(code = failure.code, "ardia: {what}");
    note(diary, failure.code);
    set_status(if passes_alone(failure.code) { Status::Idle } else { Status::Failed { detail: failure.detail } });
}

/// Só a consulta falhou: o Hangar tenta de novo sozinho, e a tela não mostra erro.
fn check_failure(diary: Option<&Path>, what: &'static str, failure: Failure) {
    tracing::warn!(code = failure.code, detail = %failure.detail, "ardia: {what}");
    note(diary, failure.code);
    set_status(Status::Idle);
}

fn note(diary: Option<&Path>, code: &str) {
    let line = serde_json::json!({"evento": "ardia.atualizar", "nivel": "erro", "codigo": code});
    crate::diag::record_blocking(diary, &[line], "ardia");
}

/// Rede fora ou outro pacman em uso: a próxima tentativa resolve, sem a pessoa.
fn passes_alone(code: &str) -> bool {
    matches!(code, CHECK_FAILED | DOWNLOAD_FAILED | PACMAN_BUSY)
}

enum Applied {
    Done,
    /// Janela aberta ou outra instalação em curso.
    Waiting(Candidate),
    Denied(Candidate),
    Failed,
}

enum Found {
    Unsupported,
    Held,
    Current,
    Newer(Candidate),
}

async fn find(home: &Path, hangar_dir: &Path) -> Result<Found, Failure> {
    let Some(source) = source(&detect::detect_browser(home, hangar_dir)).await? else { return Ok(Found::Unsupported) };
    let candidate = match source {
        Source::Managed => Candidate::Managed,
        Source::Pacman { package, server } => {
            if held_by_person(&package).await? {
                return Ok(Found::Held);
            }
            let db = download_db(&format!("{server}/{PACMAN_REPO}.db")).await?;
            let (version, filename) = newest_in_db(&db, &package)
                .ok_or_else(|| check_failed(format!("o repositório do Ardia não traz o pacote {package}")))?;
            Candidate::Pacman { package, version, url: format!("{server}/{filename}") }
        }
    };
    Ok(if is_newer(home, hangar_dir, &candidate).await? { Found::Newer(candidate) } else { Found::Current })
}

/// O `pacman -U` passa por cima do `IgnorePkg`, que só vale para a atualização do sistema: aqui ele é respeitado.
async fn held_by_person(package: &str) -> Result<bool, Failure> {
    for pattern in query("pacman-conf", &["IgnorePkg"]).await?.lines().map(str::trim).filter(|p| !p.is_empty()) {
        // O `case` do shell casa os mesmos curingas do pacman (`fnmatch`).
        if ask("sh", &["-c", "case $1 in $2) ;; *) exit 1 ;; esac", "sh", package, pattern]).await?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Compara com o que está instalado agora: a pessoa pode ter atualizado por fora enquanto a versão esperava.
async fn is_newer(home: &Path, hangar_dir: &Path, candidate: &Candidate) -> Result<bool, Failure> {
    match candidate {
        Candidate::Managed => {
            let state = detect::detect_browser(home, hangar_dir);
            Ok(matches!(state, InstallState::Managed { .. })
                && state.version().is_some_and(|installed| version_newer(install::PINNED_VERSION, installed)))
        }
        Candidate::Pacman { package, version, .. } => {
            let installed = query("pacman", &["-Q", "--", package]).await?;
            let installed = installed.split_whitespace().nth(1).unwrap_or_default().to_owned();
            Ok(query("vercmp", &[version, &installed]).await?.trim() == "1")
        }
    }
}

async fn apply(installer: &'static Installer, home: &Path, hangar_dir: &Path, diary: Option<&Path>, candidate: Candidate) -> Applied {
    match is_newer(home, hangar_dir, &candidate).await {
        Ok(true) => {}
        Ok(false) => {
            set_status(Status::Current);
            return Applied::Done;
        }
        Err(failure) => {
            check_failure(diary, "não consegui comparar com a versão instalada", failure);
            return Applied::Failed;
        }
    }
    let latest = candidate.latest();
    let Some(browser) = detect::detect_browser(home, hangar_dir).path().map(Path::to_path_buf) else {
        set_status(Status::Idle);
        return Applied::Done;
    };
    if window_open(browser.clone()).await {
        set_status(Status::WaitingClose { latest });
        return Applied::Waiting(candidate);
    }
    // Desligada enquanto conferia: não instala.
    if !super::read_config(hangar_dir).auto_update {
        return Applied::Done;
    }
    set_status(Status::Updating { latest: latest.clone() });
    let (home_dir, dir) = (home.to_path_buf(), hangar_dir.to_path_buf());
    let result = match &candidate {
        Candidate::Managed => {
            let config_dir = dir.clone();
            installer.update_managed(home_dir, dir, Box::new(move || still_allowed(&browser, &config_dir))).await
        }
        Candidate::Pacman { package, url, .. } => {
            let (package, url, candidate) = (package.clone(), url.clone(), candidate.clone());
            installer
                .update_with(async move {
                    pacman_install(&package, &url, &candidate, browser, &home_dir, &dir).await?;
                    install::refresh_cli(&home_dir, &dir).await;
                    Ok(())
                })
                .await
        }
    };
    // Outra instalação em curso: tenta de novo na próxima volta.
    let Ok(result) = result else {
        set_status(Status::Checking);
        return Applied::Waiting(candidate);
    };
    if let Err(failure) = result {
        // A pessoa mudou algo durante o download: vale o que ela fez.
        let settled = match failure.code {
            WINDOW_OPEN => {
                set_status(Status::WaitingClose { latest });
                return Applied::Waiting(candidate);
            }
            TURNED_OFF => Some(Status::Idle),
            HELD => Some(Status::Held),
            SUPERSEDED => Some(Status::Current),
            _ => None,
        };
        if let Some(settled) = settled {
            set_status(settled);
            return Applied::Done;
        }
        if failure.code != NO_PERMISSION {
            fail(diary, "a atualização falhou", failure);
            return Applied::Failed;
        }
        let command = match &candidate {
            Candidate::Pacman { url, .. } => format!("sudo pacman -U {url}"),
            Candidate::Managed => String::new(),
        };
        tracing::warn!(version = %latest, code = failure.code, "ardia: sem permissão para atualizar");
        set_status(Status::NoPermission { latest, command });
        return Applied::Denied(candidate);
    }
    // O instalador disse que terminou; vale o que ficou instalado.
    match is_newer(home, hangar_dir, &candidate).await {
        Ok(false) => {
            tracing::info!(version = %latest, "ardia: atualizado");
            set_status(Status::Current);
            Applied::Done
        }
        Ok(true) => {
            fail(diary, "a atualização falhou", Failure::new("ardia_update_failed", "a versão instalada não mudou"));
            Applied::Failed
        }
        Err(failure) => {
            check_failure(diary, "não consegui conferir a versão depois de atualizar", failure);
            Applied::Failed
        }
    }
}

/// `pacman -U` com o endereço: confere a assinatura do pacote e não sincroniza os outros repositórios, o que
/// deixaria o sistema atualizado pela metade.
async fn pacman_install(package: &str, url: &str, candidate: &Candidate, browser: PathBuf, home: &Path, hangar_dir: &Path) -> Result<(), Failure> {
    require_signatures().await?;
    // Baixa antes, para o cache do pacman: durante o download a pessoa pode abrir o Ardia, segurar o pacote,
    // atualizar por fora ou desligar a opção.
    run_pacman(url, "--downloadonly").await?;
    if held_by_person(package).await? {
        return Err(Failure::new(HELD, "o pacote foi segurado durante o download"));
    }
    if !is_newer(home, hangar_dir, candidate).await? {
        return Err(Failure::new(SUPERSEDED, "o pacote foi atualizado por fora durante o download"));
    }
    let dir = hangar_dir.to_path_buf();
    tokio::task::spawn_blocking(move || still_allowed(&browser, &dir)).await
        .map_err(|e| check_failed(format!("a conferência antes de instalar parou: {e}")))??;
    run_pacman(url, "--needed").await
}

fn still_allowed(browser: &Path, hangar_dir: &Path) -> Result<(), Failure> {
    if !super::read_config(hangar_dir).auto_update {
        return Err(Failure::new(TURNED_OFF, "a opção foi desligada durante o download"));
    }
    if browser_open(browser) {
        return Err(Failure::new(WINDOW_OPEN, "o Ardia foi aberto durante o download"));
    }
    Ok(())
}

/// Parar o pacman no meio deixa o pacote quebrado e o banco travado. Por isso ele roda fora do cgroup do servidor,
/// que sai inteiro no reinício do serviço, e escreve em arquivo, que não fecha junto com o servidor. Passado o
/// prazo, ninguém o mata.
async fn run_pacman(url: &str, mode: &str) -> Result<(), Failure> {
    const SCOPE: [&str; 5] = ["--user", "--scope", "--quiet", "--collect", "--"];
    let failed = |detail: String| Failure::new("ardia_update_failed", detail);
    let scoped = ask("systemd-run", &[&SCOPE[..], &["true"]].concat()).await?.is_some();
    if !scoped && crate::update::migrate::in_service_group() {
        return Err(Failure::new("ardia_update_no_scope", format!(
            "o systemd-run --user --scope não está disponível, e reiniciar o Hangar pararia o pacman no meio; rode na máquina do servidor: sudo pacman -U {url}")));
    }
    let mut command = if scoped {
        let mut command = tokio::process::Command::new("systemd-run");
        command.args(SCOPE).arg("sudo");
        command
    } else {
        tokio::process::Command::new("sudo")
    };
    let mut log = tempfile::tempfile().map_err(|e| failed(format!("não criei arquivo temporário: {e}")))?;
    let writer = || log.try_clone().map_err(|e| failed(format!("não preparei a saída do pacman: {e}")));
    command.args(["-n", "pacman", "-U", "--noconfirm", mode, "--", url]).env("LC_ALL", "C")
        .stdin(std::process::Stdio::null()).stdout(writer()?).stderr(writer()?);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Err(Failure::new(NO_PERMISSION, "sudo não encontrado")),
        Err(error) => return Err(failed(format!("não consegui rodar o pacman: {error}"))),
    };
    let status = tokio::time::timeout(PACMAN_TIMEOUT, child.wait()).await
        .map_err(|_| failed("o pacman passou do prazo".into()))?
        .map_err(|e| failed(format!("perdi o resultado do pacman: {e}")))?;
    if status.success() {
        return Ok(());
    }
    tracing::warn!(status = ?status.code(), "ardia: o pacman terminou com erro");
    let mut text = Vec::new();
    if let Err(error) = log.rewind().and_then(|()| log.read_to_end(&mut text)) {
        tracing::warn!(%error, "ardia: não consegui ler a saída do pacman");
    }
    Err(pacman_failure(&String::from_utf8_lossy(&text), status.code()))
}

/// A atualização sem a pessoa olhando só vale com pacote assinado por chave de confiança.
async fn require_signatures() -> Result<(), Failure> {
    let mut level = query("pacman-conf", &["RemoteFileSigLevel"]).await?;
    if level.trim().is_empty() {
        level = query("pacman-conf", &["SigLevel"]).await?;
    }
    if signatures_required(&level) {
        Ok(())
    } else {
        Err(Failure::new("ardia_update_unsigned", "o pacman desta máquina não exige pacote assinado; atualize o Ardia pelo pacman"))
    }
}

fn signatures_required(level: &str) -> bool {
    let has = |name: &str| level.split_whitespace().any(|word| word == name);
    has("PackageRequired") && !has("PackageTrustAll")
}

fn pacman_failure(text: &str, code: Option<i32>) -> Failure {
    let line = |prefix: &str| text.lines().map(str::trim).find(|l| l.starts_with(prefix)).map(str::to_owned);
    let refused = line("error:");
    // Com erro do próprio pacman o sudo deixou passar: a linha dele é só aviso.
    if let (None, Some(denied)) = (&refused, line("sudo:")) {
        return Failure::new(NO_PERMISSION, denied);
    }
    if let Some(line) = &refused {
        if line.contains("failed retrieving file") {
            return Failure::new(DOWNLOAD_FAILED, "o pacman não conseguiu baixar o pacote");
        }
        if line.contains("unable to lock database") {
            return Failure::new(PACMAN_BUSY, "outro pacman está em uso");
        }
    }
    let detail = refused.unwrap_or_else(|| format!("o pacman terminou com código {code:?}"));
    Failure::new("ardia_update_failed", detail)
}

async fn download_db(url: &str) -> Result<String, Failure> {
    let response = install::http_client()?.get(url).timeout(QUERY_TIMEOUT).send().await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| check_failed(format!("não consegui consultar o repositório do Ardia: {}", e.without_url())))?;
    let bytes = response.bytes().await.map_err(|e| check_failed(format!("a consulta ao repositório do Ardia caiu: {}", e.without_url())))?;
    if bytes.len() > MAX_DB_BYTES {
        return Err(check_failed("o índice do repositório do Ardia veio maior que o esperado".into()));
    }
    let dir = tempfile::tempdir().map_err(|e| check_failed(format!("não criei pasta temporária: {e}")))?;
    let db = dir.path().join("ardia.db");
    tokio::fs::write(&db, &bytes).await.map_err(|e| check_failed(format!("não gravei o índice do repositório: {e}")))?;
    // O `bsdtar` vem com o próprio pacman (libarchive) e reconhece a compressão sozinho.
    query("bsdtar", &["-xOf", &db.to_string_lossy(), "*/desc"]).await
}

/// Versão e arquivo do pacote no índice do repositório (os `desc` em sequência).
fn newest_in_db(descs: &str, package: &str) -> Option<(String, String)> {
    let mut lines = descs.lines().map(str::trim);
    let (mut filename, mut name, mut version) = (None, None, None);
    while let Some(line) = lines.next() {
        match line {
            "%FILENAME%" => (filename, name, version) = (lines.next(), None, None),
            "%NAME%" => name = lines.next(),
            "%VERSION%" => version = lines.next(),
            _ => {}
        }
        if let (Some(file), Some(found), Some(version)) = (filename, name, version)
            && found == package
        {
            return safe_filename(file, package).then(|| (version.to_owned(), file.to_owned()));
        }
    }
    None
}

/// O nome vai num endereço entregue ao pacman como root: nada de barra, espaço ou outro pacote.
fn safe_filename(file: &str, package: &str) -> bool {
    file.strip_prefix(package).is_some_and(|rest| rest.starts_with('-'))
        && file.contains(".pkg.tar")
        && file.bytes().all(|b| b.is_ascii_alphanumeric() || b"._+:-".contains(&b))
}

fn version_newer(candidate: &str, installed: &str) -> bool {
    let parts = |v: &str| v.split('.').map(|p| p.parse::<u64>().ok()).collect::<Option<Vec<_>>>();
    // Versão que não é só número (nightly) foi escolha da pessoa: não troca.
    parts(candidate).zip(parts(installed)).is_some_and(|(new, old)| new > old)
}

async fn window_open(browser: PathBuf) -> bool {
    tokio::task::spawn_blocking(move || browser_open(&browser)).await.unwrap_or(true)
}

/// Há janela do Ardia aberta. O headless do painel embutido não conta: ele passa à versão nova na próxima abertura.
fn browser_open(browser: &Path) -> bool {
    let Some(dir) = browser.canonicalize().ok().and_then(|p| p.parent().map(Path::to_path_buf)) else { return false };
    let Ok(processes) = std::fs::read_dir("/proc") else { return false };
    processes.filter_map(Result::ok).any(|entry| {
        std::fs::read_link(entry.path().join("exe")).is_ok_and(|exe| same_program(&exe, &dir.join("ardia")))
            && std::fs::read(entry.path().join("cmdline")).is_ok_and(|cmdline| is_window_process(&cmdline))
    })
}

/// O Linux acrescenta ` (deleted)` quando o arquivo foi trocado com o programa aberto.
fn same_program(exe: &Path, program: &Path) -> bool {
    let exe = exe.to_string_lossy();
    Path::new(exe.strip_suffix(" (deleted)").unwrap_or(&exe)) == program
}

/// O processo principal do navegador com janela: sem `--type=` (filho) e sem `--headless`.
fn is_window_process(cmdline: &[u8]) -> bool {
    let text = String::from_utf8_lossy(cmdline);
    !text.is_empty()
        && !text.split(['\0', ' ']).any(|a| a.starts_with("--type=") || a == "--headless" || a.starts_with("--headless="))
}

async fn query(program: &str, args: &[&str]) -> Result<String, Failure> {
    let output = run_query(program, args).await?.ok_or_else(|| check_failed(format!("`{program}` não encontrado")))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(check_failed(format!("`{program}` terminou com código {:?}", output.status.code())))
    }
}

/// `None` quando o programa não existe ou responde que não; prazo estourado continua erro, não vira "não".
async fn ask(program: &str, args: &[&str]) -> Result<Option<String>, Failure> {
    let Some(output) = run_query(program, args).await? else { return Ok(None) };
    Ok(output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned()))
}

/// `None` quando o programa não está instalado.
async fn run_query(program: &str, args: &[&str]) -> Result<Option<Output>, Failure> {
    let mut command = tokio::process::Command::new(program);
    command.args(args).env("LC_ALL", "C").stdin(std::process::Stdio::null()).kill_on_drop(true);
    match tokio::time::timeout(QUERY_TIMEOUT, command.output()).await {
        Ok(Ok(output)) => Ok(Some(output)),
        Ok(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Ok(Err(error)) => Err(check_failed(format!("não consegui rodar `{program}`: {error}"))),
        Err(_) => Err(check_failed(format!("`{program}` passou do prazo"))),
    }
}

fn check_failed(detail: String) -> Failure {
    Failure::new(CHECK_FAILED, detail)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESC: &str = "%FILENAME%\noutro-9-1-x86_64.pkg.tar.zst\n\n%NAME%\noutro\n\n%VERSION%\n9-1\n\n%FILENAME%\nardia-bin-0.2.53-1-x86_64.pkg.tar.zst\n\n%NAME%\nardia-bin\n\n%BASE%\nardia-bin\n\n%VERSION%\n0.2.53-1\n";

    #[test]
    fn reads_the_package_from_the_repository_index() {
        assert_eq!(newest_in_db(DESC, "ardia-bin"), Some(("0.2.53-1".into(), "ardia-bin-0.2.53-1-x86_64.pkg.tar.zst".into())));
        assert_eq!(newest_in_db(DESC, "ardia"), None);
    }

    #[test]
    fn refuses_a_file_name_that_leaves_the_repository() {
        assert!(safe_filename("ardia-bin-0.2.53-1-x86_64.pkg.tar.zst", "ardia-bin"));
        for name in ["ardia-bin-/../x.pkg.tar.zst", "outro-1.pkg.tar.zst", "ardia-bin-1 --config x.pkg.tar.zst"] {
            assert!(!safe_filename(name, "ardia-bin"), "{name}");
        }
    }

    #[test]
    fn only_a_window_of_the_person_holds_the_update() {
        assert!(is_window_process(b"/usr/lib/ardia/ardia\0--ozone-platform=wayland\0"));
        assert!(!is_window_process(b"/usr/lib/ardia/ardia\0--headless\0--remote-debugging-pipe\0"));
        assert!(!is_window_process(b"/usr/lib/ardia/ardia --type=renderer --lang=pt-BR"));
        assert!(!is_window_process(b""));
    }

    #[test]
    fn compares_versions_by_number_and_leaves_nightly_alone() {
        assert!(version_newer("0.2.100", "0.2.52"));
        assert!(!version_newer("0.2.52", "0.2.52"));
        assert!(!version_newer("0.2.52", "0.3.0"));
        assert!(!version_newer("0.2.53", "0.2.53-nightly.3"));
    }

    #[test]
    fn unsigned_packages_are_refused() {
        assert!(signatures_required("PackageRequired\nPackageTrustedOnly\nDatabaseOptional"));
        assert!(!signatures_required("PackageOptional\nPackageTrustedOnly"));
        assert!(!signatures_required("PackageRequired\nPackageTrustAll"));
    }

    #[test]
    fn a_window_opened_before_the_package_was_replaced_still_counts() {
        let program = Path::new("/usr/lib/ardia/ardia");
        assert!(same_program(program, program));
        assert!(same_program(Path::new("/usr/lib/ardia/ardia (deleted)"), program));
        assert!(!same_program(Path::new("/usr/lib/ardia/crashpad_handler"), program));
    }

    #[test]
    fn a_sudo_refusal_is_missing_permission_not_a_failed_update() {
        assert_eq!(pacman_failure("sudo: a password is required\n", Some(1)).code, NO_PERMISSION);
        let failed = pacman_failure("sudo: unable to resolve host x\nerror: could not open file\n", Some(1));
        assert_eq!((failed.code, failed.detail.as_str()), ("ardia_update_failed", "error: could not open file"));
    }

    #[test]
    fn a_failure_that_the_next_try_solves_stays_off_the_screen() {
        for text in ["error: failed retrieving file 'ardia.pkg.tar.zst' from x : timeout\n",
            "error: failed to init transaction (unable to lock database)\n"] {
            assert!(passes_alone(pacman_failure(text, Some(1)).code), "{text}");
        }
        assert!(!passes_alone(pacman_failure("error: 'x': invalid or corrupted package (PGP signature)\n", Some(1)).code));
        assert!(!passes_alone(NO_PERMISSION));
    }

    #[test]
    fn turning_the_option_off_during_the_download_stops_the_swap() {
        let dir = tempfile::tempdir().unwrap();
        let browser = dir.path().join("ardia");
        super::super::save_choice(dir.path(), None, Some(true)).unwrap();
        assert_eq!(still_allowed(&browser, dir.path()), Ok(()));
        super::super::save_choice(dir.path(), None, Some(false)).unwrap();
        assert_eq!(still_allowed(&browser, dir.path()).unwrap_err().code, TURNED_OFF);
    }
}
