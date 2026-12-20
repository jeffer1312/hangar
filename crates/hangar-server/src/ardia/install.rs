//! Instalação automática do Ardia (navegador + CLI + skill) em segundo plano, uma tarefa por vez,
//! seguindo o mesmo padrão de `Jobs` do CLIProxyAPI (`hangar-managed-binary`).
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

use futures_util::StreamExt;
use hangar_managed_binary::jobs::{self, Jobs, Progress};
use reqwest::Client;
use ring::digest::{Context as DigestContext, SHA256};
use serde::Deserialize;

use super::detect::{self, InstallState};

pub use hangar_managed_binary::jobs::Busy;

const GITHUB_API: &str = "https://api.github.com/repos/ardia-browser/ardia/releases/latest";
const USER_AGENT: &str = concat!("Hangar/", env!("CARGO_PKG_VERSION"));
/// Limite generoso para o tarball oficial do Ardia (~200–300 MB).
const MAX_ARCHIVE_BYTES: u64 = 700 * 1024 * 1024;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);
const METADATA_TIMEOUT: Duration = Duration::from_secs(30);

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
}

impl Installer {
    pub fn job(&self) -> serde_json::Value {
        self.jobs.job()
    }

    pub fn busy(&self) -> bool {
        self.jobs.busy()
    }

    /// Instala o navegador Ardia (se ausente), a CLI `ardia` e as skills dos agentes.
    pub fn start_install(&self, home: PathBuf, hangar_dir: PathBuf, auto_enable: bool) -> Result<(), Busy> {
        let first = if detect::detect_browser(&home, &hangar_dir).installed() {
            Step::Cli
        } else {
            Step::Download
        };
        let _ = self.jobs.start("install", first, move |progress| async move {
            run_install(&home, &hangar_dir, auto_enable, GITHUB_API, progress).await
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
        let version = tag.trim_start_matches('v').to_owned();
        let (asset_name, needs_sha) = browser_asset_name(std::env::consts::OS, std::env::consts::ARCH, &version)?;
        let asset = find_asset(&release, &asset_name)?;
        let expected_sha = if needs_sha {
            let sha_asset = find_asset(&release, &format!("{asset_name}.sha256"))?;
            Some(fetch_sha256(&client, &sha_asset.browser_download_url).await?)
        } else {
            None
        };
        let tmp_dir = detect::managed_root(hangar_dir).join("tmp");
        fs::create_dir_all(&tmp_dir)
            .map_err(|e| Failure::new("ardia_write_failed", format!("não criei pasta temporária: {e}")))?;
        let archive_path = tmp_dir.join(&asset_name);
        download_verified(&client, &asset.browser_download_url, &archive_path, expected_sha.as_deref()).await?;

        progress(Step::Extract);
        let extract_result = install_browser_archive(home, hangar_dir, &version, &archive_path).await;
        let _ = fs::remove_file(&archive_path);
        extract_result?;
        release_cache = Some(release);
        Outcome::Installed { tag }
    };

    run_cli_and_skills(home, hangar_dir, release_cache.as_ref(), release_api, &progress).await?;

    if auto_enable {
        if let Err(error) = super::save_enabled(hangar_dir, true) {
            tracing::warn!(%error, "ardia: não consegui gravar preferência após instalar");
        }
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
        } else if cfg!(target_os = "linux") {
            install_cli_from_release(home, hangar_dir, release, release_api).await?;
        }
    }
    progress(Step::Skills);
    if let Some(cli) = detect::find_cli(home, std::env::var_os("PATH").as_deref()) {
        let _ = tokio::process::Command::new(&cli)
            .args(["skills", "install", "--auto"])
            .env("HOME", home)
            .output()
            .await;
    }
    let home_copy = home.to_path_buf();
    let _ = tokio::task::spawn_blocking(move || detect::sync_agent_skills(&home_copy)).await;
    Ok(())
}

/// Instala a CLI usando o `ardia-cli-install.sh` e o `.tar.gz` já empacotados dentro do Ardia (offline, sem sudo).
async fn install_bundled_cli(home: &Path, cli_dir: &Path) -> Result<(), Failure> {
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
    // O script lê o .sha256 ao lado quando `ARDIA_CLI_URL=file://...`; se o nome for `ardia-cli.sha256`,
    // copiamos para `<tarball>.sha256` num diretório temporário para o script validar sem rede.
    let stage = tempfile::tempdir()
        .map_err(|e| Failure::new("ardia_write_failed", format!("não criei pasta da CLI: {e}")))?;
    let staged_tar = stage.path().join(tarball.file_name().unwrap_or_default());
    #[cfg(unix)]
    let _ = std::os::unix::fs::symlink(&tarball, &staged_tar);
    #[cfg(not(unix))]
    fs::copy(&tarball, &staged_tar)
        .map_err(|e| Failure::new("ardia_write_failed", format!("não preparei pacote da CLI: {e}")))?;

    let sha_target = PathBuf::from(format!("{}.sha256", staged_tar.display()));
    let bundled_sha = cli_dir.join("ardia-cli.sha256");
    if bundled_sha.is_file() {
        let _ = fs::copy(&bundled_sha, &sha_target);
    } else {
        let hash = sha256_file(&tarball)?;
        fs::write(&sha_target, format!("{hash}  {}\n", tarball.file_name().unwrap_or_default().to_string_lossy()))
            .map_err(|e| Failure::new("ardia_write_failed", format!("não gravei sha256 da CLI: {e}")))?;
    }

    let url = format!("file://{}", staged_tar.display());
    let out = tokio::process::Command::new("sh")
        .arg(&script)
        .env("HOME", home)
        .env("ARDIA_CLI_URL", url)
        .env("ARDIA_CLI_BIN_DIR", home.join(".local/bin"))
        .output()
        .await
        .map_err(|e| Failure::new("ardia_cli_failed", format!("não consegui rodar instalador da CLI: {e}")))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        let detail = [stderr.trim(), stdout.trim()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" | ");
        return Err(Failure::new("ardia_cli_failed", if detail.is_empty() { "instalador da CLI falhou".into() } else { detail }));
    }
    Ok(())
}

/// Fallback: baixa `ardia-cli-<ver>-linux-<arch>.tar.gz` da release do GitHub quando não há pasta `cli/` local.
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
    let version = release.tag_name.trim_start_matches('v');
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
    fs::create_dir_all(&tmp_dir)
        .map_err(|e| Failure::new("ardia_write_failed", format!("não criei pasta temporária: {e}")))?;
    let tar_path = tmp_dir.join(&asset_name);
    download_verified(&client, &asset.browser_download_url, &tar_path, Some(&expected_sha)).await?;

    let cli_home = home.join(".local/share/ardia/cli");
    let dest = cli_home.join(version);
    let staging = cli_home.join(format!("{version}.partial"));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging)
        .map_err(|e| Failure::new("ardia_write_failed", format!("não criei pasta da CLI: {e}")))?;
    let status = tokio::process::Command::new("tar")
        .args(["-xzf"])
        .arg(&tar_path)
        .arg("-C")
        .arg(&staging)
        .status()
        .await
        .map_err(|e| Failure::new("ardia_extract_failed", format!("tar falhou ao extrair a CLI: {e}")))?;
    let _ = fs::remove_file(&tar_path);
    if !status.success() {
        let _ = fs::remove_dir_all(&staging);
        return Err(Failure::new("ardia_extract_failed", "tar retornou erro ao extrair a CLI"));
    }
    let _ = fs::remove_dir_all(&dest);
    fs::rename(&staging, &dest)
        .map_err(|e| Failure::new("ardia_write_failed", format!("não movi a CLI extraída: {e}")))?;

    let cli_bin = find_file_named(&dest, "ardia")
        .ok_or_else(|| Failure::new("ardia_cli_missing", "binário ardia ausente dentro do pacote da CLI"))?;
    let current = cli_home.join("current");
    let _ = fs::remove_file(&current);
    #[cfg(unix)]
    {
        let _ = std::os::unix::fs::symlink(&dest, &current);
        let bin_dir = home.join(".local/bin");
        fs::create_dir_all(&bin_dir)
            .map_err(|e| Failure::new("ardia_write_failed", format!("não criei ~/.local/bin: {e}")))?;
        let link = bin_dir.join("ardia");
        let _ = fs::remove_file(&link);
        std::os::unix::fs::symlink(&cli_bin, &link)
            .map_err(|e| Failure::new("ardia_write_failed", format!("não criei link ~/.local/bin/ardia: {e}")))?;
    }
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
        let _ = fs::remove_dir_all(&staging);
        fs::create_dir_all(&staging)
            .map_err(|e| Failure::new("ardia_write_failed", format!("não criei pasta de extração: {e}")))?;
        let out = tokio::process::Command::new("tar")
            .args(["-xJf"])
            .arg(archive)
            .arg("-C")
            .arg(&staging)
            .output()
            .await
            .map_err(|e| Failure::new("ardia_extract_failed", format!("não consegui rodar tar: {e}")))?;
        if !out.status.success() {
            let _ = fs::remove_dir_all(&staging);
            let stderr = String::from_utf8_lossy(&out.stderr);
            return Err(Failure::new("ardia_extract_failed", format!("tar falhou ao extrair o Ardia: {}", stderr.trim())));
        }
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
            let _ = fs::write(final_dir.join("VERSION"), format!("{version}\n"));
        }
        let current = detect::managed_root(hangar_dir).join("current");
        let current_tmp = detect::managed_root(hangar_dir).join("current.new");
        let _ = fs::remove_file(&current_tmp);
        std::os::unix::fs::symlink(&final_dir, &current_tmp)
            .map_err(|e| Failure::new("ardia_write_failed", format!("não criei symlink current: {e}")))?;
        fs::rename(&current_tmp, &current)
            .map_err(|e| Failure::new("ardia_write_failed", format!("não atualizei symlink current: {e}")))?;
        install_linux_user_shortcut(home, &current);
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        let apps = home.join("Applications");
        fs::create_dir_all(&apps)
            .map_err(|e| Failure::new("ardia_write_failed", format!("não criei ~/Applications: {e}")))?;
        let staging = detect::managed_root(hangar_dir).join(format!("stage-{version}"));
        let _ = fs::remove_dir_all(&staging);
        fs::create_dir_all(&staging)
            .map_err(|e| Failure::new("ardia_write_failed", format!("não criei pasta de extração: {e}")))?;
        let out = tokio::process::Command::new("ditto")
            .args(["-xk"])
            .arg(archive)
            .arg(&staging)
            .output()
            .await
            .map_err(|e| Failure::new("ardia_extract_failed", format!("ditto falhou: {e}")))?;
        if !out.status.success() {
            let _ = fs::remove_dir_all(&staging);
            return Err(Failure::new("ardia_extract_failed", "não consegui extrair Ardia.app"));
        }
        let extracted_app = staging.join("Ardia.app");
        if !extracted_app.is_dir() {
            let _ = fs::remove_dir_all(&staging);
            return Err(Failure::new("ardia_binary_missing", "Ardia.app não encontrado no pacote"));
        }
        let _ = fs::write(extracted_app.join(".hangar-managed"), format!("{version}\n"));
        let dest = apps.join("Ardia.app");
        let _ = fs::remove_dir_all(&dest);
        fs::rename(&extracted_app, &dest)
            .map_err(|e| Failure::new("ardia_write_failed", format!("não movi Ardia.app: {e}")))?;
        let _ = fs::remove_dir_all(&staging);
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        let _ = (home, hangar_dir, version);
        let out = tokio::process::Command::new(archive)
            .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
            .output()
            .await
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

fn find_file_named(root: &Path, name: &str) -> Option<PathBuf> {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries.filter_map(Result::ok) {
            let p = entry.path();
            if p.is_file() && p.file_name().and_then(|n| n.to_str()) == Some(name) {
                return Some(p);
            }
            if p.is_dir() {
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
    Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(20))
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
    let _ = fs::remove_file(&partial);
    let response = client
        .get(url)
        .timeout(DOWNLOAD_TIMEOUT)
        .send()
        .await
        .map_err(|e| Failure::new("ardia_download_failed", format!("falha ao baixar o Ardia: {e}")))?;
    if !response.status().is_success() {
        return Err(Failure::new("ardia_download_failed", format!("download retornou HTTP {}", response.status().as_u16())));
    }
    let mut file = fs::File::create(&partial)
        .map_err(|e| Failure::new("ardia_write_failed", format!("não criei arquivo temporário: {e}")))?;
    let mut hasher = DigestContext::new(&SHA256);
    let mut written: u64 = 0;
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| {
            let _ = fs::remove_file(&partial);
            Failure::new("ardia_download_failed", format!("download interrompido: {e}"))
        })?;
        written = written.saturating_add(chunk.len() as u64);
        if written > MAX_ARCHIVE_BYTES {
            let _ = fs::remove_file(&partial);
            return Err(Failure::new("ardia_download_too_large", "arquivo maior que o limite esperado"));
        }
        hasher.update(&chunk);
        file.write_all(&chunk).map_err(|e| {
            let _ = fs::remove_file(&partial);
            Failure::new("ardia_write_failed", format!("falha ao gravar download: {e}"))
        })?;
    }
    drop(file);
    let actual = hex_lower(hasher.finish().as_ref());
    if let Some(expected) = expected_sha {
        if actual != expected.to_ascii_lowercase() {
            let _ = fs::remove_file(&partial);
            return Err(Failure::new("ardia_hash_mismatch", format!("SHA-256 divergente (esperado {expected}, obtido {actual})")));
        }
    }
    fs::rename(&partial, dest).map_err(|e| {
        let _ = fs::remove_file(&partial);
        Failure::new("ardia_write_failed", format!("não movi arquivo baixado: {e}"))
    })?;
    Ok(())
}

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
pub fn state_label(state: &InstallState) -> &'static str {
    state.kind()
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
