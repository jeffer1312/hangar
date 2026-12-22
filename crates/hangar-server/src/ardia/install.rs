//! Instalação automática do Ardia (navegador + CLI + skill) em segundo plano, uma tarefa por vez,
//! seguindo o mesmo padrão de `Jobs` do CLIProxyAPI (`hangar-managed-binary`).
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}},
    time::Duration,
};

use futures_util::StreamExt;
use hangar_managed_binary::jobs::{self, Jobs, Progress};
use reqwest::Client;
use ring::digest::{Context as DigestContext, SHA256};
use tokio::io::AsyncWriteExt;

use super::detect::{self, InstallState};

pub use hangar_managed_binary::jobs::Busy;

const DOWNLOAD_BASE: &str = "https://github.com/ardia-browser/ardia/releases/download";
/// Versão testada que o Hangar instala. Versão nova entra trocando esta e os SHA-256 de `PINNED_SHA256` depois de
/// conferida: a release mais nova pode mudar o pacote e quebrar a instalação de quem ainda não tem o Ardia.
pub(crate) const PINNED_VERSION: &str = "0.2.52";
/// O `digest` que o GitHub publica em cada pacote da versão fixada.
const PINNED_SHA256: &[(&str, &str)] = &[
    ("Ardia-0.2.52-linux-x64.tar.xz", "e0cd7236df2c0fb97c758a1a8fb88cbef0be6418cd801cb9b13492346a9b4414"),
    ("Ardia-0.2.52-linux-arm64.tar.xz", "e83c88092b63328663644018cdcba3995158f919de41d9908394c5fceb95ff13"),
    ("Ardia-0.2.52.zip", "674719bbb13bb27657a9d3b8028e44bbfc5e063359e13dd4a4ad62a6aec847f0"),
    ("Ardia-0.2.52-x86_64.zip", "2783a466991705186cb3c9f2867b3130747693c42b0e73f1a737ec76043ee2ec"),
    ("Ardia-0.2.52-windows-x64-setup.exe", "10e39aff5b8e2c958050e5c8e152e315780adaae6b9bf2975e6ce5d7f1e47111"),
    ("Ardia-0.2.52-windows-arm64-setup.exe", "f5b87eb71f197609495f2829d1f531310c060f8d69021bc2a383445fd7a97cc0"),
    ("ardia-cli-0.2.52-linux-x64.tar.gz", "8bd06957192dea3e6ad49b54d886460855a4f9aa0943b0f76e4f4c07071d45b6"),
    ("ardia-cli-0.2.52-linux-arm64.tar.gz", "e7bf0085447fdb6992dae95c190fa5cf84feda9a07eee41bed2407802e1c8e6a"),
];
const USER_AGENT: &str = concat!("Hangar/", env!("CARGO_PKG_VERSION"));
/// Limite generoso para o tarball oficial do Ardia (~200–300 MB).
const MAX_ARCHIVE_BYTES: u64 = 700 * 1024 * 1024;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);
const SUBPROCESS_TIMEOUT: Duration = Duration::from_secs(300);
const CLI_STEP_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Download,
    Extract,
    Cli,
    Skills,
    Update,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Installed,
    CliInstalled,
    Updated,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub code: &'static str,
    pub detail: String,
}

impl Failure {
    pub(super) fn new(code: &'static str, detail: impl Into<String>) -> Self {
        Self { code, detail: detail.into() }
    }
}

impl jobs::Step for Step {
    fn name(self) -> &'static str {
        match self {
            Self::Download => "download",
            Self::Extract => "extract",
            Self::Cli => "cli",
            Self::Skills => "skills",
            Self::Update => "update",
        }
    }
}

impl jobs::Outcome for Outcome {
    fn name(&self) -> &'static str {
        match self {
            Self::Installed => "installed",
            Self::CliInstalled => "cli_installed",
            Self::Updated => "updated",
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
        tracing::error!(kind, %error, "ardia: tarefa de instalação parou no meio");
        Self::new("ardia_task_crashed", format!("a tarefa parou no meio: {error}"))
    }
}

/// Última conferência antes de trocar a versão instalada.
pub(super) type Ready = Box<dyn FnOnce() -> Result<(), Failure> + Send>;

#[derive(Default)]
pub struct Installer {
    jobs: Jobs<Step, Outcome, Failure>,
    enabled_guard: Arc<Mutex<u64>>,
    /// CLI e skills que ficaram para depois da atualização, que usa a mesma vez.
    cli_deferred: AtomicBool,
}

impl Installer {
    pub fn job(&self) -> serde_json::Value {
        self.jobs.job()
    }

    /// A última instalação parou nas skills: uma skill já em disco pode ser só parte do que `ardia skills install` cria.
    pub fn skills_failed(&self) -> bool {
        skills_failed(&self.jobs.job())
    }

    /// Grava sob a trava de geração para que uma instalação em andamento não sobrescreva um `PUT` posterior. Devolve
    /// a escolha da atualização automática quando o pedido a mudou.
    pub fn save_choice(&self, hangar_dir: &Path, enabled: Option<bool>, auto_update: Option<bool>) -> std::io::Result<Option<bool>> {
        let mut epoch = self.enabled_guard.lock().unwrap_or_else(|e| e.into_inner());
        if enabled.is_some() {
            *epoch = epoch.wrapping_add(1);
        }
        let before = super::read_config(hangar_dir).auto_update;
        let saved = super::save_choice(hangar_dir, enabled, auto_update)?;
        Ok(auto_update.or((saved.auto_update && !before).then_some(true)))
    }

    /// Leva o Ardia instalado pelo Hangar até a versão fixada. `ready` diz, já com tudo baixado e extraído, se ainda
    /// pode trocar.
    pub(super) async fn update_managed(&self, home: PathBuf, hangar_dir: PathBuf, ready: Ready) -> Result<Result<(), Failure>, Busy> {
        self.update_with(async move {
            let progress: Progress<Step> = Arc::new(|_| {});
            fetch_browser(&home, &hangar_dir, &progress, Some(ready)).await?;
            refresh_cli(&home, &hangar_dir).await;
            let root = detect::managed_root(&hangar_dir);
            let _ = tokio::task::spawn_blocking(move || prune_versions(&root)).await;
            Ok(())
        })
        .await
    }

    /// Roda a atualização na mesma vez das instalações. O resultado volta a quem chamou e sai da tarefa: a linha
    /// da instalação não mostra a falha da atualização.
    pub(super) async fn update_with<W>(&self, work: W) -> Result<Result<(), Failure>, Busy>
    where
        W: Future<Output = Result<(), Failure>> + Send + 'static,
    {
        let skills_failed = self.skills_failed();
        let result = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&result);
        self.jobs
            .start("update", Step::Update, move |_| async move {
                let outcome = work.await;
                *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(outcome.clone());
                outcome.map(|()| Outcome::Updated)
            })?
            .await;
        self.jobs.forget();
        // A falha das skills morava na vaga que a atualização usou: elas são tentadas de novo.
        if skills_failed {
            self.cli_deferred.store(true, Ordering::SeqCst);
        }
        let finished = result.lock().unwrap_or_else(|e| e.into_inner()).take();
        Ok(finished.unwrap_or_else(|| Err(Failure::new("ardia_task_crashed", "a atualização parou no meio"))))
    }

    /// Completa a CLI e as skills; com uma atualização em curso, fica para o fim dela. A atualização pode soltar a vez
    /// entre a recusa e a leitura: só uma instalação, que já faz esse trabalho, dispensa o adiamento.
    pub fn complete_cli(&self, home: &Path, hangar_dir: &Path) {
        if self.start_cli_only(home.to_path_buf(), hangar_dir.to_path_buf()).is_err()
            && !matches!(self.jobs.job()["kind"].as_str(), Some("install" | "cli"))
        {
            self.cli_deferred.store(true, Ordering::SeqCst);
        }
    }

    pub(super) fn start_deferred_cli(&self, home: &Path, hangar_dir: &Path) {
        if self.cli_deferred.swap(false, Ordering::SeqCst) && super::is_enabled(hangar_dir) {
            self.complete_cli(home, hangar_dir);
        }
    }

    /// Leva a CLI do pacote à versão do navegador, quando ficou para trás.
    pub(super) async fn sync_cli(&self, home: &Path, hangar_dir: &Path) {
        if stale_cli(home, hangar_dir).is_none() { return; }
        let (home, dir) = (home.to_path_buf(), hangar_dir.to_path_buf());
        let synced = self.update_with(async move {
            refresh_cli(&home, &dir).await;
            Ok(())
        });
        if synced.await.is_err() {
            tracing::info!("ardia: outra instalação em curso; a CLI espera a próxima conferência");
        }
    }

    /// Instala o navegador Ardia (se ausente), a CLI `ardia` e as skills dos agentes.
    pub fn start_install(&self, home: PathBuf, hangar_dir: PathBuf, auto_enable: bool) -> Result<(), Busy> {
        let first = if detect::detect_browser(&home, &hangar_dir).installed() {
            Step::Cli
        } else {
            Step::Download
        };
        let enabled_guard = Arc::clone(&self.enabled_guard);
        let epoch_at_start = *enabled_guard.lock().unwrap_or_else(|e| e.into_inner());
        let _ = self.jobs.start("install", first, move |progress| async move {
            run_install(&home, &hangar_dir, auto_enable, enabled_guard, epoch_at_start, progress).await
        })?;
        Ok(())
    }

    /// Instala apenas a CLI `ardia` e as skills quando o navegador já está presente.
    pub fn start_cli_only(&self, home: PathBuf, hangar_dir: PathBuf) -> Result<(), Busy> {
        let _ = self.jobs.start("cli", Step::Cli, move |progress| async move {
            run_cli_and_skills(&home, &hangar_dir, &progress).await?;
            Ok(Outcome::CliInstalled)
        })?;
        Ok(())
    }
}

async fn run_install(
    home: &Path,
    hangar_dir: &Path,
    auto_enable: bool,
    enabled_guard: Arc<Mutex<u64>>,
    epoch_at_start: u64,
    progress: Progress<Step>,
) -> Result<Outcome, Failure> {
    if !detect::platform_supported() {
        return Err(Failure::new(
            "ardia_unsupported_platform",
            format!("plataforma não suportada ({}/{})", std::env::consts::OS, std::env::consts::ARCH),
        ));
    }
    let current = detect::detect_browser(home, hangar_dir);
    let outcome = if current.installed() {
        Outcome::CliInstalled
    } else {
        fetch_browser(home, hangar_dir, &progress, None).await?;
        Outcome::Installed
    };

    run_cli_and_skills(home, hangar_dir, &progress).await?;

    if auto_enable {
        let dir = hangar_dir.to_path_buf();
        tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            let epoch = enabled_guard.lock().unwrap_or_else(|e| e.into_inner());
            if *epoch == epoch_at_start && save_enabled(&dir, true)? {
                super::update::choice_changed(true);
            }
            Ok(())
        })
        .await
        .map_err(|e| Failure::new("ardia_save_failed", format!("falha interna ao ativar Ardia: {e}")))?
        .map_err(|e| Failure::new("ardia_save_failed", format!("instalei o Ardia, mas não consegui ativá-lo: {e}")))?;
    }
    Ok(outcome)
}

/// `true` quando ligar o Ardia ligou junto a atualização automática: quem chama a acorda depois de começar o resto.
fn save_enabled(hangar_dir: &Path, enabled: bool) -> std::io::Result<bool> {
    let before = super::read_config(hangar_dir).auto_update;
    Ok(super::save_enabled(hangar_dir, enabled)?.auto_update && !before)
}

/// Baixa, confere e extrai a versão fixada, e aponta `current` para ela.
async fn fetch_browser(home: &Path, hangar_dir: &Path, progress: &Progress<Step>, ready: Option<Ready>) -> Result<(), Failure> {
    progress(Step::Download);
    let client = http_client()?;
    let asset_name = browser_asset_name(std::env::consts::OS, std::env::consts::ARCH, PINNED_VERSION)?;
    let (url, expected_sha) = pinned_asset(&asset_name)?;
    let tmp_dir = detect::managed_root(hangar_dir).join("tmp");
    tokio::fs::create_dir_all(&tmp_dir)
        .await
        .map_err(|e| Failure::new("ardia_write_failed", format!("não criei pasta temporária: {e}")))?;
    let archive_path = tmp_dir.join(&asset_name);
    download_verified(&client, &url, &archive_path, expected_sha).await?;

    progress(Step::Extract);
    let extract_result = install_browser_archive(home, hangar_dir, PINNED_VERSION, &archive_path, ready).await;
    let _ = tokio::fs::remove_file(&archive_path).await;
    extract_result?;
    Ok(())
}

/// A pasta `cli/` do navegador quando a CLI instalada a partir dela está noutra versão. A que a pessoa instalou por
/// fora fica como está.
fn stale_cli(home: &Path, hangar_dir: &Path) -> Option<PathBuf> {
    let own = home.join(".local/share/ardia/cli");
    let from_package = detect::find_cli(home, None).and_then(|cli| cli.canonicalize().ok())
        .zip(own.canonicalize().ok()).is_some_and(|(cli, own)| cli.starts_with(own));
    if !from_package { return None; }
    let installed = own.join("current").canonicalize().ok()?.file_name()?.to_string_lossy().into_owned();
    let cli_dir = detect::detect_browser(home, hangar_dir).path().and_then(detect::find_bundled_cli_dir)?;
    let same = fs::read_dir(&cli_dir).ok()?.filter_map(Result::ok)
        .any(|entry| entry.file_name().to_string_lossy().starts_with(&format!("ardia-cli-{installed}-")));
    (!same).then_some(cli_dir)
}

pub(super) async fn refresh_cli(home: &Path, hangar_dir: &Path) {
    let Some(cli_dir) = stale_cli(home, hangar_dir) else { return };
    if let Err(failure) = install_bundled_cli(home, &cli_dir).await {
        tracing::warn!(code = failure.code, "ardia: navegador atualizado, mas a CLI ficou na versão anterior");
    }
}

/// Apaga as versões antigas, menos a atual e as que ainda têm processo (o painel embutido aberto).
fn prune_versions(root: &Path) {
    let Ok(current) = root.join("current").canonicalize() else { return };
    let running: Vec<PathBuf> = fs::read_dir("/proc").into_iter().flatten().filter_map(Result::ok)
        .filter_map(|entry| fs::read_link(entry.path().join("exe")).ok()).collect();
    for dir in fs::read_dir(root.join("versions")).into_iter().flatten().filter_map(Result::ok).map(|entry| entry.path()) {
        let Ok(real) = dir.canonicalize() else { continue };
        if real == current || running.iter().any(|exe| exe.starts_with(&real)) { continue; }
        if let Err(error) = fs::remove_dir_all(&dir) {
            tracing::warn!(%error, path = %dir.display(), "ardia: não consegui apagar a versão antiga");
        }
    }
}

async fn run_cli_and_skills(
    home: &Path,
    hangar_dir: &Path,
    progress: &Progress<Step>,
) -> Result<(), Failure> {
    progress(Step::Cli);
    if detect::find_cli(home, std::env::var_os("PATH").as_deref()).is_none() {
        let browser = detect::detect_browser(home, hangar_dir);
        let bundled = browser.path().and_then(detect::find_bundled_cli_dir);
        if let Some(cli_dir) = bundled {
            install_bundled_cli(home, &cli_dir).await?;
        } else {
            #[cfg(target_os = "linux")]
            install_cli_from_release(home, hangar_dir).await?;
        }
    }
    let cli = detect::find_cli(home, std::env::var_os("PATH").as_deref())
        .ok_or_else(|| Failure::new("ardia_cli_missing", "o navegador Ardia está presente, mas a CLI `ardia` não foi instalada nesta plataforma"))?;

    progress(Step::Skills);
    let mut skills_cmd = tokio::process::Command::new(&cli);
    skills_cmd
        .args(["skills", "install", "--auto"])
        .env("HOME", home)
        .kill_on_drop(true);
    match tokio::time::timeout(CLI_STEP_TIMEOUT, skills_cmd.output()).await {
        Ok(Ok(out)) if out.status.success() => {}
        Ok(Ok(out)) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let detail = stderr.trim();
            tracing::warn!(status = ?out.status.code(), "ardia: `ardia skills install --auto` falhou");
            return Err(Failure::new(
                "ardia_skills_failed",
                if detail.is_empty() {
                    format!("`ardia skills install --auto` falhou (código {:?})", out.status.code())
                } else {
                    format!("`ardia skills install --auto` falhou: {detail}")
                },
            ));
        }
        Ok(Err(error)) => {
            tracing::warn!(%error, "ardia: não consegui executar `ardia skills install --auto`");
            return Err(Failure::new("ardia_skills_failed", format!("não consegui executar `ardia skills install --auto`: {error}")));
        }
        Err(_) => {
            tracing::warn!("ardia: `ardia skills install --auto` excedeu o prazo");
            return Err(Failure::new("ardia_skills_failed", "`ardia skills install --auto` excedeu o prazo"));
        }
    }
    let home_copy = home.to_path_buf();
    tokio::task::spawn_blocking(move || detect::sync_agent_skills(&home_copy))
        .await
        .map_err(|error| Failure::new("ardia_skills_failed", format!("falha interna ao sincronizar skill do Antigravity: {error}")))?;
    Ok(())
}

/// Instala a CLI usando o `ardia-cli-install.sh` e o `.tar.gz` já empacotados dentro do Ardia (offline, sem sudo).
async fn install_bundled_cli(home: &Path, cli_dir: &Path) -> Result<(), Failure> {
    #[cfg(not(unix))]
    {
        let _ = (home, cli_dir);
        return Err(Failure::new("ardia_cli_missing", "instalador empacotado .sh da CLI não roda neste sistema"));
    }
    #[cfg(unix)]
    {
        let script = cli_dir.join("ardia-cli-install.sh");
        let tarball = fs::read_dir(cli_dir)
            .map_err(|e| Failure::new("ardia_cli_missing", format!("não li pasta cli/: {e}")))?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .find(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("ardia-cli-") && n.ends_with(".tar.gz"))
            })
            .ok_or_else(|| Failure::new("ardia_cli_missing", "pacote ardia-cli-*.tar.gz ausente em cli/"))?;
        let canonical_tar = tarball.canonicalize()
            .map_err(|e| Failure::new("ardia_write_failed", format!("não resolvi caminho do pacote da CLI: {e}")))?;
        let stage = tempfile::tempdir()
            .map_err(|e| Failure::new("ardia_write_failed", format!("não criei pasta da CLI: {e}")))?;
        let staged_tar = stage.path().join(tarball.file_name().unwrap_or_default());
        std::os::unix::fs::symlink(&canonical_tar, &staged_tar)
            .map_err(|e| Failure::new("ardia_write_failed", format!("não preparei link do pacote da CLI: {e}")))?;

        let sha_target = PathBuf::from(format!("{}.sha256", staged_tar.display()));
        let bundled_sha = cli_dir.join("ardia-cli.sha256");
        if bundled_sha.is_file() {
            fs::copy(&bundled_sha, &sha_target)
                .map_err(|e| Failure::new("ardia_write_failed", format!("não copiei checksum da CLI: {e}")))?;
        } else {
            let tar_copy = canonical_tar.clone();
            let hash = tokio::task::spawn_blocking(move || sha256_file(&tar_copy))
                .await
                .map_err(|e| Failure::new("ardia_write_failed", format!("falha ao calcular SHA-256 da CLI: {e}")))??;
            fs::write(&sha_target, format!("{hash}  {}\n", tarball.file_name().unwrap_or_default().to_string_lossy()))
                .map_err(|e| Failure::new("ardia_write_failed", format!("não gravei sha256 da CLI: {e}")))?;
        }

        let url = reqwest::Url::from_file_path(&staged_tar)
            .map_err(|()| Failure::new("ardia_write_failed", "não montei URL file:// da CLI"))?
            .to_string();
        let mut cmd = tokio::process::Command::new("sh");
        cmd.arg(&script)
            .env("HOME", home)
            .env("ARDIA_CLI_URL", url)
            .env("ARDIA_CLI_BIN_DIR", home.join(".local/bin"))
            .kill_on_drop(true);
        let out = tokio::time::timeout(CLI_STEP_TIMEOUT, cmd.output())
            .await
            .map_err(|_| Failure::new("ardia_cli_failed", "instalador da CLI excedeu o tempo limite"))?
            .map_err(|e| Failure::new("ardia_cli_failed", format!("não consegui rodar instalador da CLI: {e}")))?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let stdout = String::from_utf8_lossy(&out.stdout);
            let detail = [stderr.trim(), stdout.trim()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" | ");
            tracing::warn!(status = ?out.status.code(), "ardia: o instalador da CLI terminou com erro");
            return Err(Failure::new("ardia_cli_failed", if detail.is_empty() { "instalador da CLI falhou".into() } else { detail }));
        }
        Ok(())
    }
}

/// Fallback: baixa `ardia-cli-<ver>-linux-<arch>.tar.gz` da release do GitHub quando não há pasta `cli/` local.
#[cfg(target_os = "linux")]
async fn install_cli_from_release(home: &Path, hangar_dir: &Path) -> Result<(), Failure> {
    let client = http_client()?;
    let asset_name = cli_asset_name(std::env::consts::ARCH, PINNED_VERSION)?;
    let (url, expected_sha) = pinned_asset(&asset_name)?;

    let tmp_dir = detect::managed_root(hangar_dir).join("tmp");
    tokio::fs::create_dir_all(&tmp_dir)
        .await
        .map_err(|e| Failure::new("ardia_write_failed", format!("não criei pasta temporária: {e}")))?;
    let tar_path = tmp_dir.join(&asset_name);
    download_verified(&client, &url, &tar_path, expected_sha).await?;

    let cli_home = home.join(".local/share/ardia/cli");
    let dest = cli_home.join(PINNED_VERSION);
    let staging = cli_home.join(format!("{PINNED_VERSION}.partial"));
    remove_dir_blocking(&staging).await;
    tokio::fs::create_dir_all(&staging)
        .await
        .map_err(|e| Failure::new("ardia_write_failed", format!("não criei pasta da CLI: {e}")))?;
    let mut tar_cmd = tokio::process::Command::new("tar");
    tar_cmd.args(["-xzf"]).arg(&tar_path).arg("-C").arg(&staging).kill_on_drop(true);
    let status = tokio::time::timeout(SUBPROCESS_TIMEOUT, tar_cmd.status())
        .await
        .map_err(|_| Failure::new("ardia_extract_failed", "tar excedeu o prazo ao extrair a CLI"))?
        .map_err(|e| Failure::new("ardia_extract_failed", format!("tar falhou ao extrair a CLI: {e}")))?;
    let _ = tokio::fs::remove_file(&tar_path).await;
    if !status.success() {
        remove_dir_blocking(&staging).await;
        return Err(Failure::new("ardia_extract_failed", "tar retornou erro ao extrair a CLI"));
    }
    let home_copy = home.to_path_buf();
    let staging_copy = staging.clone();
    let dest_copy = dest.clone();
    tokio::task::spawn_blocking(move || -> Result<(), Failure> {
        let _ = fs::remove_dir_all(&dest_copy);
        fs::rename(&staging_copy, &dest_copy)
            .map_err(|e| Failure::new("ardia_write_failed", format!("não movi a CLI extraída: {e}")))?;
        let cli_bin = find_executable_named(&dest_copy, "ardia")
            .ok_or_else(|| Failure::new("ardia_cli_missing", "binário ardia ausente dentro do pacote da CLI"))?;
        let current = cli_home.join("current");
        let current_tmp = cli_home.join("current.new");
        let _ = fs::remove_file(&current_tmp);
        if fs::symlink_metadata(&current).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink()) {
            fs::remove_dir_all(&current)
                .map_err(|e| Failure::new("ardia_write_failed", format!("não removi pasta current antiga da CLI: {e}")))?;
        }
        std::os::unix::fs::symlink(&dest_copy, &current_tmp)
            .map_err(|e| Failure::new("ardia_write_failed", format!("não criei symlink current da CLI: {e}")))?;
        fs::rename(&current_tmp, &current)
            .map_err(|e| Failure::new("ardia_write_failed", format!("não atualizei symlink current da CLI: {e}")))?;

        let bin_dir = home_copy.join(".local/bin");
        fs::create_dir_all(&bin_dir)
            .map_err(|e| Failure::new("ardia_write_failed", format!("não criei ~/.local/bin: {e}")))?;
        let link = bin_dir.join("ardia");
        match fs::symlink_metadata(&link) {
            Ok(meta) if !meta.file_type().is_symlink() => {
                return Err(Failure::new("ardia_write_failed", "~/.local/bin/ardia já existe como arquivo próprio; não sobrescrevi"));
            }
            Ok(_) | Err(_) => {
                let link_tmp = bin_dir.join(".ardia.new");
                let _ = fs::remove_file(&link_tmp);
                std::os::unix::fs::symlink(&cli_bin, &link_tmp)
                    .map_err(|e| Failure::new("ardia_write_failed", format!("não criei link ~/.local/bin/ardia: {e}")))?;
                fs::rename(&link_tmp, &link)
                    .map_err(|e| Failure::new("ardia_write_failed", format!("não atualizei ~/.local/bin/ardia: {e}")))?;
            }
        }
        Ok(())
    })
    .await
    .map_err(|e| Failure::new("ardia_write_failed", format!("falha interna ao finalizar CLI: {e}")))??;
    Ok(())
}

async fn install_browser_archive(
    home: &Path,
    hangar_dir: &Path,
    version: &str,
    archive: &Path,
    ready: Option<Ready>,
) -> Result<(), Failure> {
    #[cfg(not(target_os = "linux"))]
    let _ = ready;
    #[cfg(target_os = "linux")]
    {
        let versions = detect::managed_root(hangar_dir).join("versions");
        let staging = versions.join(format!("{version}.partial"));
        let final_dir = versions.join(version);
        remove_dir_blocking(&staging).await;
        tokio::fs::create_dir_all(&staging)
            .await
            .map_err(|e| Failure::new("ardia_write_failed", format!("não criei pasta de extração: {e}")))?;
        let mut tar_cmd = tokio::process::Command::new("tar");
        tar_cmd.args(["-xJf"]).arg(archive).arg("-C").arg(&staging).kill_on_drop(true);
        let out = tokio::time::timeout(SUBPROCESS_TIMEOUT, tar_cmd.output())
            .await
            .map_err(|_| Failure::new("ardia_extract_failed", "tar excedeu o prazo ao extrair o Ardia"))?
            .map_err(|e| Failure::new("ardia_extract_failed", format!("não consegui rodar tar: {e}")))?;
        if !out.status.success() {
            remove_dir_blocking(&staging).await;
            let stderr = String::from_utf8_lossy(&out.stderr);
            return Err(Failure::new("ardia_extract_failed", format!("tar falhou ao extrair o Ardia: {}", stderr.trim())));
        }
        let home_copy = home.to_path_buf();
        let managed_root = detect::managed_root(hangar_dir);
        let version_owned = version.to_owned();
        tokio::task::spawn_blocking(move || -> Result<(), Failure> {
            // O tarball pode extrair diretamente ou dentro de uma subpasta (ex.: `ardia/`).
            let payload = find_ardia_payload_dir(&staging)
                .ok_or_else(|| {
                    let _ = fs::remove_dir_all(&staging);
                    Failure::new("ardia_binary_missing", "executável ardia não encontrado dentro do pacote")
                })?;
            if let Some(ready) = ready
                && let Err(failure) = ready()
            {
                let _ = fs::remove_dir_all(&staging);
                return Err(failure);
            }
            let _ = fs::remove_dir_all(&final_dir);
            if payload == staging {
                fs::rename(&staging, &final_dir)
                    .map_err(|e| Failure::new("ardia_write_failed", format!("não movi a versão extraída: {e}")))?;
            } else {
                fs::rename(&payload, &final_dir)
                    .map_err(|e| Failure::new("ardia_write_failed", format!("não movi a subpasta extraída: {e}")))?;
                let _ = fs::remove_dir_all(&staging);
            }
            if !final_dir.join("VERSION").is_file() {
                fs::write(final_dir.join("VERSION"), format!("{version_owned}\n"))
                    .map_err(|e| Failure::new("ardia_write_failed", format!("não gravei VERSION do Ardia: {e}")))?;
            }
            let current = managed_root.join("current");
            let current_tmp = managed_root.join("current.new");
            let _ = fs::remove_file(&current_tmp);
            std::os::unix::fs::symlink(&final_dir, &current_tmp)
                .map_err(|e| Failure::new("ardia_write_failed", format!("não criei symlink current: {e}")))?;
            fs::rename(&current_tmp, &current)
                .map_err(|e| Failure::new("ardia_write_failed", format!("não atualizei symlink current: {e}")))?;
            install_linux_user_shortcut(&home_copy, &current);
            Ok(())
        })
        .await
        .map_err(|e| Failure::new("ardia_write_failed", format!("falha interna ao finalizar extração: {e}")))??;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        let apps = home.join("Applications");
        tokio::fs::create_dir_all(&apps)
            .await
            .map_err(|e| Failure::new("ardia_write_failed", format!("não criei ~/Applications: {e}")))?;
        let staging = detect::managed_root(hangar_dir).join(format!("stage-{version}"));
        remove_dir_blocking(&staging).await;
        tokio::fs::create_dir_all(&staging)
            .await
            .map_err(|e| Failure::new("ardia_write_failed", format!("não criei pasta de extração: {e}")))?;
        let mut ditto = tokio::process::Command::new("ditto");
        ditto.args(["-xk"]).arg(archive).arg(&staging).kill_on_drop(true);
        let out = tokio::time::timeout(SUBPROCESS_TIMEOUT, ditto.output())
            .await
            .map_err(|_| Failure::new("ardia_extract_failed", "ditto excedeu o prazo ao extrair Ardia.app"))?
            .map_err(|e| Failure::new("ardia_extract_failed", format!("ditto falhou: {e}")))?;
        if !out.status.success() {
            remove_dir_blocking(&staging).await;
            return Err(Failure::new("ardia_extract_failed", "não consegui extrair Ardia.app"));
        }
        let extracted_app = staging.join("Ardia.app");
        if !extracted_app.is_dir() {
            remove_dir_blocking(&staging).await;
            return Err(Failure::new("ardia_binary_missing", "Ardia.app não encontrado no pacote"));
        }
        // Confere a assinatura do bundle antes de mover para ~/Applications (e grava a marca fora do .app).
        let mut verify = tokio::process::Command::new("codesign");
        verify.args(["--verify", "--deep", "--strict"]).arg(&extracted_app).kill_on_drop(true);
        let sig = tokio::time::timeout(CLI_STEP_TIMEOUT, verify.output())
            .await
            .map_err(|_| Failure::new("ardia_signature_invalid", "verificação codesign excedeu o prazo"))?
            .map_err(|e| Failure::new("ardia_signature_invalid", format!("não consegui verificar assinatura do Ardia.app: {e}")))?;
        if !sig.status.success() {
            remove_dir_blocking(&staging).await;
            let stderr = String::from_utf8_lossy(&sig.stderr);
            return Err(Failure::new("ardia_signature_invalid", format!("assinatura do Ardia.app inválida: {}", stderr.trim())));
        }
        let managed_root = detect::managed_root(hangar_dir);
        let version_owned = version.to_owned();
        tokio::task::spawn_blocking(move || -> Result<(), Failure> {
            let dest = apps.join("Ardia.app");
            let _ = fs::remove_dir_all(&dest);
            fs::rename(&extracted_app, &dest)
                .map_err(|e| Failure::new("ardia_write_failed", format!("não movi Ardia.app: {e}")))?;
            fs::create_dir_all(&managed_root)
                .map_err(|e| Failure::new("ardia_write_failed", format!("não criei pasta gerenciada do Ardia: {e}")))?;
            fs::write(managed_root.join("macos-managed"), format!("{version_owned}\n"))
                .map_err(|e| Failure::new("ardia_write_failed", format!("não gravei marca gerenciada do Ardia: {e}")))?;
            let _ = fs::remove_dir_all(&staging);
            Ok(())
        })
        .await
        .map_err(|e| Failure::new("ardia_write_failed", format!("falha interna ao mover Ardia.app: {e}")))??;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        let _ = (home, hangar_dir, version);
        let mut setup = tokio::process::Command::new(archive);
        setup.args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]).kill_on_drop(true);
        let out = tokio::time::timeout(SUBPROCESS_TIMEOUT, setup.output())
            .await
            .map_err(|_| Failure::new("ardia_extract_failed", "instalador do Ardia excedeu o prazo"))?
            .map_err(|e| Failure::new("ardia_extract_failed", format!("não consegui rodar o instalador: {e}")))?;
        if !out.status.success() {
            return Err(Failure::new("ardia_extract_failed", format!("instalador retornou código {:?}", out.status.code())));
        }
        Ok(())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = (home, hangar_dir, version, archive);
        Err(Failure::new("ardia_unsupported_platform", "plataforma não suportada"))
    }
}

async fn remove_dir_blocking(path: &Path) {
    let target = path.to_path_buf();
    let _ = tokio::task::spawn_blocking(move || { let _ = fs::remove_dir_all(&target); }).await;
}

/// Garante que a tag de release vinda do GitHub seja segura para compor caminhos (sem `..`, `/` nem `\`).
#[cfg(target_os = "linux")]
fn install_linux_user_shortcut(home: &Path, current: &Path) {
    let launcher = if current.join("ardia-launch").is_file() {
        current.join("ardia-launch")
    } else {
        current.join("ardia")
    };
    let bin_dir = home.join(".local/bin");
    if fs::create_dir_all(&bin_dir).is_ok() {
        let link = bin_dir.join("ardia-browser");
        let _ = fs::remove_file(&link);
        let _ = std::os::unix::fs::symlink(&launcher, &link);
    }
    // Só cria .desktop do usuário se não houver um instalado pelo sistema.
    if !Path::new("/usr/share/applications/ardia.desktop").is_file() {
        let apps = home.join(".local/share/applications");
        if fs::create_dir_all(&apps).is_ok() {
            let desktop = apps.join("ardia.desktop");
            if !desktop.exists() {
                let body = format!(
                    "[Desktop Entry]\nType=Application\nName=Ardia\nComment=Ardia Browser\nExec={} %U\nTerminal=false\nCategories=Network;WebBrowser;\n",
                    launcher.display()
                );
                let _ = fs::write(&desktop, body);
            }
        }
    }
}

#[cfg(any(target_os = "linux", test))]
fn find_ardia_payload_dir(root: &Path) -> Option<PathBuf> {
    // O pacote pode trazer o navegador em `ardia/lib/ardia/`; o `ardia/bin/ardia` é só um lançador.
    let payload = |dir: &Path| [dir.to_path_buf(), dir.join("lib/ardia")].into_iter().find(|d| d.join("ardia").is_file());
    if let Some(found) = payload(root) {
        return Some(found);
    }
    fs::read_dir(root).ok()?.filter_map(Result::ok).map(|entry| entry.path()).filter(|p| p.is_dir()).find_map(|p| payload(&p))
}

#[cfg(target_os = "linux")]
fn find_executable_named(root: &Path, name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let is_exec = |p: &Path| fs::metadata(p).is_ok_and(|m| m.is_file() && (m.permissions().mode() & 0o111 != 0));
    let direct_bin = root.join("bin").join(name);
    if is_exec(&direct_bin) {
        return Some(direct_bin);
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries.filter_map(Result::ok) {
            let Ok(ft) = entry.file_type() else { continue };
            let p = entry.path();
            if ft.is_file() && p.file_name().and_then(|n| n.to_str()) == Some(name) && is_exec(&p) {
                return Some(p);
            }
            // Não segue symlinks de diretório (evita loop infinito em tarball malformado).
            if ft.is_dir() {
                stack.push(p);
            }
        }
    }
    None
}

pub(crate) fn browser_asset_name(os: &str, arch: &str, version: &str) -> Result<String, Failure> {
    match (os, arch) {
        ("linux", "x86_64") => Ok(format!("Ardia-{version}-linux-x64.tar.xz")),
        ("linux", "aarch64") => Ok(format!("Ardia-{version}-linux-arm64.tar.xz")),
        ("macos", "aarch64") => Ok(format!("Ardia-{version}.zip")),
        ("macos", "x86_64") => Ok(format!("Ardia-{version}-x86_64.zip")),
        ("windows", "x86_64") => Ok(format!("Ardia-{version}-windows-x64-setup.exe")),
        ("windows", "aarch64") => Ok(format!("Ardia-{version}-windows-arm64-setup.exe")),
        _ => Err(Failure::new("ardia_unsupported_platform", format!("plataforma não suportada ({os}/{arch})"))),
    }
}

#[cfg(any(target_os = "linux", test))]
fn cli_asset_name(arch: &str, version: &str) -> Result<String, Failure> {
    let arch = match arch {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => return Err(Failure::new("ardia_unsupported_platform", format!("arquitetura não suportada: {other}"))),
    };
    Ok(format!("ardia-cli-{version}-linux-{arch}.tar.gz"))
}

/// Endereço e SHA-256 de um pacote da versão fixada.
fn pinned_asset(name: &str) -> Result<(String, &'static str), Failure> {
    let sha = PINNED_SHA256
        .iter()
        .find_map(|(asset, sha)| (*asset == name).then_some(*sha))
        .ok_or_else(|| Failure::new("ardia_asset_missing", format!("sem SHA-256 fixado para {name}")))?;
    Ok((format!("{DOWNLOAD_BASE}/v{PINNED_VERSION}/{name}"), sha))
}

pub(super) fn http_client() -> Result<Client, Failure> {
    hangar_core::net::http_client()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 {
                attempt.error("muitos redirecionamentos")
            } else if attempt.url().scheme() != "https" {
                attempt.error("redirecionamento fora de HTTPS recusado")
            } else {
                attempt.follow()
            }
        }))
        .build()
        .map_err(|e| Failure::new("ardia_download_failed", format!("cliente HTTP indisponível: {e}")))
}

async fn download_verified(client: &Client, url: &str, dest: &Path, expected_sha: &str) -> Result<(), Failure> {
    let partial = dest.with_extension("partial");
    let _ = tokio::fs::remove_file(&partial).await;
    let response = client
        .get(url)
        .timeout(DOWNLOAD_TIMEOUT)
        .send()
        .await
        .map_err(|e| Failure::new("ardia_download_failed", format!("falha ao baixar o Ardia: {e}")))?;
    if !response.status().is_success() {
        return Err(Failure::new("ardia_download_failed", format!("download retornou HTTP {}", response.status().as_u16())));
    }
    let mut file = tokio::fs::File::create(&partial)
        .await
        .map_err(|e| Failure::new("ardia_write_failed", format!("não criei arquivo temporário: {e}")))?;
    let mut hasher = DigestContext::new(&SHA256);
    let mut written: u64 = 0;
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = match chunk {
            Ok(chunk) => chunk,
            Err(e) => {
                drop(file);
                let _ = tokio::fs::remove_file(&partial).await;
                return Err(Failure::new("ardia_download_failed", format!("download interrompido: {e}")));
            }
        };
        written = written.saturating_add(chunk.len() as u64);
        if written > MAX_ARCHIVE_BYTES {
            drop(file);
            let _ = tokio::fs::remove_file(&partial).await;
            return Err(Failure::new("ardia_download_too_large", "arquivo maior que o limite esperado"));
        }
        hasher.update(&chunk);
        if let Err(e) = file.write_all(&chunk).await {
            drop(file);
            let _ = tokio::fs::remove_file(&partial).await;
            return Err(Failure::new("ardia_write_failed", format!("falha ao gravar download: {e}")));
        }
    }
    if let Err(e) = file.flush().await {
        drop(file);
        let _ = tokio::fs::remove_file(&partial).await;
        return Err(Failure::new("ardia_write_failed", format!("falha ao gravar download: {e}")));
    }
    drop(file);
    let actual = hangar_managed_binary::hex::encode(hasher.finish().as_ref());
    if actual != expected_sha {
        let _ = tokio::fs::remove_file(&partial).await;
        return Err(Failure::new("ardia_hash_mismatch", format!("SHA-256 divergente (esperado {expected_sha}, obtido {actual})")));
    }
    let from = partial.clone();
    let to = dest.to_path_buf();
    tokio::task::spawn_blocking(move || hangar_core::fs::replace(&from, &to))
        .await
        .map_err(|e| Failure::new("ardia_write_failed", format!("falha interna ao mover download: {e}")))?
        .map_err(|e| {
            let _ = fs::remove_file(&partial);
            Failure::new("ardia_write_failed", format!("não movi arquivo baixado: {e}"))
        })?;
    Ok(())
}

#[cfg(unix)]
fn sha256_file(path: &Path) -> Result<String, Failure> {
    let mut file = fs::File::open(path)
        .map_err(|e| Failure::new("ardia_write_failed", format!("não abri arquivo para SHA-256: {e}")))?;
    let mut hasher = DigestContext::new(&SHA256);
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = std::io::Read::read(&mut file, &mut buf)
            .map_err(|e| Failure::new("ardia_write_failed", format!("erro lendo arquivo: {e}")))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hangar_managed_binary::hex::encode(hasher.finish().as_ref()))
}

/// Estado atual sem iniciar nenhuma tarefa, para checar em testes.
#[allow(dead_code)]
fn skills_failed(job: &serde_json::Value) -> bool {
    job["error"]["code"] == "ardia_skills_failed"
}

pub fn state_label(state: &InstallState) -> &'static str {
    state.kind()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_job_that_stopped_at_skills_asks_for_another_try() {
        let failed = |code: &str| serde_json::json!({"kind": "cli", "step": "skills", "done": true, "error": {"code": code, "detail": "x"}, "outcome": null});
        assert!(skills_failed(&failed("ardia_skills_failed")));
        assert!(!skills_failed(&failed("ardia_cli_missing")));
        assert!(!skills_failed(&serde_json::json!({"kind": "cli", "step": "skills", "done": true, "error": null, "outcome": "cli_installed"})));
        assert!(!skills_failed(&serde_json::Value::Null));
    }

    #[test]
    fn browser_asset_names_match_github_release_convention() {
        assert_eq!(browser_asset_name("linux", "x86_64", "0.2.52").unwrap(), "Ardia-0.2.52-linux-x64.tar.xz");
        assert_eq!(browser_asset_name("linux", "aarch64", "0.2.52").unwrap(), "Ardia-0.2.52-linux-arm64.tar.xz");
        assert_eq!(browser_asset_name("macos", "aarch64", "0.2.52").unwrap(), "Ardia-0.2.52.zip");
        assert_eq!(browser_asset_name("macos", "x86_64", "0.2.52").unwrap(), "Ardia-0.2.52-x86_64.zip");
        assert_eq!(browser_asset_name("windows", "x86_64", "0.2.52").unwrap(), "Ardia-0.2.52-windows-x64-setup.exe");
        assert!(browser_asset_name("freebsd", "x86_64", "0.2.52").is_err());
    }

    #[test]
    fn every_package_of_the_pinned_version_has_a_sha256() {
        let platforms = [("linux", "x86_64"), ("linux", "aarch64"), ("macos", "aarch64"), ("macos", "x86_64"), ("windows", "x86_64"), ("windows", "aarch64")];
        let browsers = platforms.map(|(os, arch)| browser_asset_name(os, arch, PINNED_VERSION).unwrap());
        let clis = ["x86_64", "aarch64"].map(|arch| cli_asset_name(arch, PINNED_VERSION).unwrap());
        for name in browsers.iter().chain(&clis) {
            let (url, sha) = pinned_asset(name).unwrap_or_else(|f| panic!("{}", f.detail));
            assert_eq!(url, format!("https://github.com/ardia-browser/ardia/releases/download/v{PINNED_VERSION}/{name}"));
            assert!(sha.len() == 64 && sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')), "{name}: {sha}");
        }
        assert_eq!(PINNED_SHA256.len(), browsers.len() + clis.len(), "SHA-256 fixado de pacote que ninguém baixa");
    }

    #[test]
    fn finds_ardia_payload_at_root_or_nested_one_level() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("ardia-0.2.52");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("ardia"), b"bin").unwrap();
        assert_eq!(find_ardia_payload_dir(dir.path()), Some(nested));

        let flat = tempfile::tempdir().unwrap();
        fs::write(flat.path().join("ardia"), b"bin").unwrap();
        assert_eq!(find_ardia_payload_dir(flat.path()), Some(flat.path().to_path_buf()));
    }

    #[test]
    fn finds_the_browser_under_lib_ardia_not_the_bin_launcher() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("ardia/bin");
        let lib = dir.path().join("ardia/lib/ardia");
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(&lib).unwrap();
        fs::write(bin.join("ardia"), b"#!/bin/sh").unwrap();
        fs::write(lib.join("ardia"), b"elf").unwrap();
        assert_eq!(find_ardia_payload_dir(dir.path()), Some(lib));
    }
}
