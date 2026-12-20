//! Instalação automática do Ardia (navegador + CLI + skill) em segundo plano, uma tarefa por vez,
//! seguindo o mesmo padrão de `Jobs` do CLIProxyAPI (`hangar-managed-binary`).
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use futures_util::StreamExt;
use hangar_managed_binary::jobs::{self, Jobs, Progress};
use reqwest::Client;
use ring::digest::{Context as DigestContext, SHA256};
use serde::Deserialize;
use tokio::io::AsyncWriteExt;

use super::detect::{self, InstallState};

pub use hangar_managed_binary::jobs::Busy;

const GITHUB_API: &str = "https://api.github.com/repos/ardia-browser/ardia/releases/latest";
const USER_AGENT: &str = concat!("Hangar/", env!("CARGO_PKG_VERSION"));
/// Limite generoso para o tarball oficial do Ardia (~200–300 MB).
const MAX_ARCHIVE_BYTES: u64 = 700 * 1024 * 1024;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);
const METADATA_TIMEOUT: Duration = Duration::from_secs(30);
const SUBPROCESS_TIMEOUT: Duration = Duration::from_secs(300);
const CLI_STEP_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Download,
    Extract,
    Cli,
    Skills,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Installed { tag: String },
    CliInstalled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub code: &'static str,
    pub detail: String,
}

impl Failure {
    fn new(code: &'static str, detail: impl Into<String>) -> Self {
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
        }
    }
}

impl jobs::Outcome for Outcome {
    fn name(&self) -> &'static str {
        match self {
            Self::Installed { .. } => "installed",
            Self::CliInstalled => "cli_installed",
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

#[derive(Default)]
pub struct Installer {
    jobs: Jobs<Step, Outcome, Failure>,
    enabled_guard: Arc<Mutex<u64>>,
}

impl Installer {
    pub fn job(&self) -> serde_json::Value {
        self.jobs.job()
    }

    pub fn busy(&self) -> bool {
        self.jobs.busy()
    }

    /// A última instalação parou nas skills: uma skill já em disco pode ser só parte do que `ardia skills install` cria.
    pub fn skills_failed(&self) -> bool {
        skills_failed(&self.jobs.job())
    }

    /// Grava `enabled` sob a trava de geração para que uma instalação em andamento não sobrescreva um `PUT` posterior.
    pub fn save_enabled_explicit(&self, hangar_dir: &Path, enabled: bool) -> std::io::Result<()> {
        let mut epoch = self.enabled_guard.lock().unwrap_or_else(|e| e.into_inner());
        *epoch = epoch.wrapping_add(1);
        super::save_enabled(hangar_dir, enabled)?;
        Ok(())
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
            run_install(&home, &hangar_dir, auto_enable, enabled_guard, epoch_at_start, GITHUB_API, progress).await
        })?;
        Ok(())
    }

    /// Instala apenas a CLI `ardia` e as skills quando o navegador já está presente.
    pub fn start_cli_only(&self, home: PathBuf, hangar_dir: PathBuf) -> Result<(), Busy> {
        let _ = self.jobs.start("cli", Step::Cli, move |progress| async move {
            run_cli_and_skills(&home, &hangar_dir, None, GITHUB_API, &progress).await?;
            Ok(Outcome::CliInstalled)
        })?;
        Ok(())
    }
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    assets: Vec<GithubAsset>,
}

#[derive(Clone, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

async fn run_install(
    home: &Path,
    hangar_dir: &Path,
    auto_enable: bool,
    enabled_guard: Arc<Mutex<u64>>,
    epoch_at_start: u64,
    release_api: &str,
    progress: Progress<Step>,
) -> Result<Outcome, Failure> {
    if !detect::platform_supported() {
        return Err(Failure::new(
            "ardia_unsupported_platform",
            format!("plataforma não suportada ({}/{})", std::env::consts::OS, std::env::consts::ARCH),
        ));
    }
    let current = detect::detect_browser(home, hangar_dir);
    let mut release_cache: Option<GithubRelease> = None;
    let outcome = if current.installed() {
        Outcome::CliInstalled
    } else {
        progress(Step::Download);
        let client = http_client()?;
        let release = fetch_release(&client, release_api).await?;
        let tag = release.tag_name.clone();
        let version = validate_version(tag.trim_start_matches('v'))?;
        let (asset_name, needs_sha) = browser_asset_name(std::env::consts::OS, std::env::consts::ARCH, &version)?;
        let asset = find_asset(&release, &asset_name)?;
        let sha_name = format!("{asset_name}.sha256");
        let expected_sha = if needs_sha {
            let sha_asset = find_asset(&release, &sha_name)?;
            Some(fetch_sha256(&client, &sha_asset.browser_download_url).await?)
        } else if let Ok(sha_asset) = find_asset(&release, &sha_name) {
            Some(fetch_sha256(&client, &sha_asset.browser_download_url).await?)
        } else {
            None
        };
        let tmp_dir = detect::managed_root(hangar_dir).join("tmp");
        tokio::fs::create_dir_all(&tmp_dir)
            .await
            .map_err(|e| Failure::new("ardia_write_failed", format!("não criei pasta temporária: {e}")))?;
        let archive_path = tmp_dir.join(&asset_name);
        download_verified(&client, &asset.browser_download_url, &archive_path, expected_sha.as_deref()).await?;

        progress(Step::Extract);
        let extract_result = install_browser_archive(home, hangar_dir, &version, &archive_path).await;
        let _ = tokio::fs::remove_file(&archive_path).await;
        extract_result?;
        release_cache = Some(release);
        Outcome::Installed { tag }
    };

    run_cli_and_skills(home, hangar_dir, release_cache.as_ref(), release_api, &progress).await?;

    if auto_enable {
        let dir = hangar_dir.to_path_buf();
        tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            let epoch = enabled_guard.lock().unwrap_or_else(|e| e.into_inner());
            if *epoch == epoch_at_start {
                super::save_enabled(&dir, true)?;
            }
            Ok(())
        })
        .await
        .map_err(|e| Failure::new("ardia_save_failed", format!("falha interna ao ativar Ardia: {e}")))?
        .map_err(|e| Failure::new("ardia_save_failed", format!("instalei o Ardia, mas não consegui ativá-lo: {e}")))?;
    }
    Ok(outcome)
}

async fn run_cli_and_skills(
    home: &Path,
    hangar_dir: &Path,
    release: Option<&GithubRelease>,
    release_api: &str,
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
            {
                install_cli_from_release(home, hangar_dir, release, release_api).await?;
            }
            #[cfg(not(target_os = "linux"))]
            {
                let _ = (release, release_api);
            }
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
            tracing::warn!(status = ?out.status.code(), stderr = detail, "ardia: `ardia skills install --auto` falhou");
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
            return Err(Failure::new("ardia_cli_failed", if detail.is_empty() { "instalador da CLI falhou".into() } else { detail }));
        }
        Ok(())
    }
}

/// Fallback: baixa `ardia-cli-<ver>-linux-<arch>.tar.gz` da release do GitHub quando não há pasta `cli/` local.
#[cfg(target_os = "linux")]
async fn install_cli_from_release(
    home: &Path,
    hangar_dir: &Path,
    release: Option<&GithubRelease>,
    release_api: &str,
) -> Result<(), Failure> {
    let client = http_client()?;
    let fetched;
    let release = match release {
        Some(r) => r,
        None => {
            fetched = fetch_release(&client, release_api).await?;
            &fetched
        }
    };
    let version = validate_version(release.tag_name.trim_start_matches('v'))?;
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => return Err(Failure::new("ardia_unsupported_platform", format!("arquitetura não suportada: {other}"))),
    };
    let asset_name = format!("ardia-cli-{version}-linux-{arch}.tar.gz");
    let asset = find_asset(release, &asset_name)?;
    let sha_asset = find_asset(release, &format!("{asset_name}.sha256"))?;
    let expected_sha = fetch_sha256(&client, &sha_asset.browser_download_url).await?;

    let tmp_dir = detect::managed_root(hangar_dir).join("tmp");
    tokio::fs::create_dir_all(&tmp_dir)
        .await
        .map_err(|e| Failure::new("ardia_write_failed", format!("não criei pasta temporária: {e}")))?;
    let tar_path = tmp_dir.join(&asset_name);
    download_verified(&client, &asset.browser_download_url, &tar_path, Some(&expected_sha)).await?;

    let cli_home = home.join(".local/share/ardia/cli");
    let dest = cli_home.join(&version);
    let staging = cli_home.join(format!("{version}.partial"));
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
) -> Result<(), Failure> {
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
pub(crate) fn validate_version(raw: &str) -> Result<String, Failure> {
    let trimmed = raw.trim();
    let valid = !trimmed.is_empty()
        && trimmed.len() <= 64
        && !trimmed.starts_with('.')
        && !trimmed.contains("..")
        && trimmed.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
    if !valid {
        return Err(Failure::new("ardia_version_invalid", format!("versão inválida na release: {raw}")));
    }
    Ok(trimmed.to_owned())
}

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
    if root.join("ardia").is_file() {
        return Some(root.to_path_buf());
    }
    for entry in fs::read_dir(root).ok()?.filter_map(Result::ok) {
        let p = entry.path();
        if p.is_dir() && p.join("ardia").is_file() {
            return Some(p);
        }
    }
    None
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

pub(crate) fn browser_asset_name(os: &str, arch: &str, version: &str) -> Result<(String, bool), Failure> {
    match (os, arch) {
        ("linux", "x86_64") => Ok((format!("Ardia-{version}-linux-x64.tar.xz"), true)),
        ("linux", "aarch64") => Ok((format!("Ardia-{version}-linux-arm64.tar.xz"), true)),
        ("macos", "aarch64") => Ok((format!("Ardia-{version}.zip"), false)),
        ("macos", "x86_64") => Ok((format!("Ardia-{version}-x86_64.zip"), false)),
        ("windows", "x86_64") => Ok((format!("Ardia-{version}-windows-x64-setup.exe"), true)),
        ("windows", "aarch64") => Ok((format!("Ardia-{version}-windows-arm64-setup.exe"), true)),
        _ => Err(Failure::new("ardia_unsupported_platform", format!("plataforma não suportada ({os}/{arch})"))),
    }
}

fn find_asset<'a>(release: &'a GithubRelease, name: &str) -> Result<&'a GithubAsset, Failure> {
    release
        .assets
        .iter()
        .find(|asset| asset.name == name)
        .ok_or_else(|| Failure::new("ardia_asset_missing", format!("arquivo {name} não encontrado na release {}", release.tag_name)))
}

fn http_client() -> Result<Client, Failure> {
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

async fn fetch_release(client: &Client, url: &str) -> Result<GithubRelease, Failure> {
    let response = client
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .timeout(METADATA_TIMEOUT)
        .send()
        .await
        .map_err(|e| Failure::new("ardia_download_failed", format!("não consegui consultar a release do Ardia: {e}")))?;
    if !response.status().is_success() {
        return Err(Failure::new("ardia_download_failed", format!("GitHub respondeu HTTP {}", response.status().as_u16())));
    }
    response
        .json::<GithubRelease>()
        .await
        .map_err(|e| Failure::new("ardia_download_failed", format!("resposta inválida da release: {e}")))
}

async fn fetch_sha256(client: &Client, url: &str) -> Result<String, Failure> {
    let response = client
        .get(url)
        .timeout(METADATA_TIMEOUT)
        .send()
        .await
        .map_err(|e| Failure::new("ardia_download_failed", format!("não consegui baixar o checksum SHA-256: {e}")))?;
    if !response.status().is_success() {
        return Err(Failure::new("ardia_download_failed", format!("checksum retornou HTTP {}", response.status().as_u16())));
    }
    let text = response
        .text()
        .await
        .map_err(|e| Failure::new("ardia_download_failed", format!("não li o checksum SHA-256: {e}")))?;
    parse_sha256(&text).ok_or_else(|| Failure::new("ardia_checksum_invalid", "formato de SHA-256 inválido na release"))
}

pub(crate) fn parse_sha256(text: &str) -> Option<String> {
    let token = text.split_whitespace().next()?;
    if token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(token.to_ascii_lowercase())
    } else {
        None
    }
}

async fn download_verified(client: &Client, url: &str, dest: &Path, expected_sha: Option<&str>) -> Result<(), Failure> {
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
    let actual = hex_lower(hasher.finish().as_ref());
    if let Some(expected) = expected_sha {
        if actual != expected.to_ascii_lowercase() {
            let _ = tokio::fs::remove_file(&partial).await;
            return Err(Failure::new("ardia_hash_mismatch", format!("SHA-256 divergente (esperado {expected}, obtido {actual})")));
        }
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
    Ok(hex_lower(hasher.finish().as_ref()))
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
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
        assert_eq!(browser_asset_name("linux", "x86_64", "0.2.52").unwrap(), ("Ardia-0.2.52-linux-x64.tar.xz".into(), true));
        assert_eq!(browser_asset_name("linux", "aarch64", "0.2.52").unwrap(), ("Ardia-0.2.52-linux-arm64.tar.xz".into(), true));
        assert_eq!(browser_asset_name("macos", "aarch64", "0.2.52").unwrap(), ("Ardia-0.2.52.zip".into(), false));
        assert_eq!(browser_asset_name("macos", "x86_64", "0.2.52").unwrap(), ("Ardia-0.2.52-x86_64.zip".into(), false));
        assert_eq!(browser_asset_name("windows", "x86_64", "0.2.52").unwrap(), ("Ardia-0.2.52-windows-x64-setup.exe".into(), true));
        assert!(browser_asset_name("freebsd", "x86_64", "0.2.52").is_err());
    }

    #[test]
    fn parses_standard_sha256_file_format() {
        let digest = "a".repeat(64);
        assert_eq!(parse_sha256(&format!("{digest}  Ardia-0.2.52-linux-x64.tar.xz\n")), Some(digest.clone()));
        assert_eq!(parse_sha256(&digest.to_uppercase()), Some(digest));
        assert_eq!(parse_sha256("curto"), None);
        assert_eq!(parse_sha256(&"z".repeat(64)), None);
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
    fn validate_version_rejects_path_traversal_and_accepts_semver() {
        assert_eq!(validate_version("0.2.52").unwrap(), "0.2.52");
        assert_eq!(validate_version("0.2.52-rc.1").unwrap(), "0.2.52-rc.1");
        assert!(validate_version("").is_err());
        assert!(validate_version("../evil").is_err());
        assert!(validate_version("0.2/../../x").is_err());
        assert!(validate_version("0.2\\evil").is_err());
        assert!(validate_version(".hidden").is_err());
    }
}
