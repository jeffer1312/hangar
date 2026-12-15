//! Caddy de versão fixa: o pacote só entra em `bin/<versão>/` depois do hash conferido.
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::http::StatusCode;
use ring::digest;

use super::ConnectError;

const CADDY_VERSION: &str = "2.11.6";
const MAX_DOWNLOAD: usize = 200 << 20;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);
/// Avanço do download que vale um aviso novo: cada pedaço viraria um passo novo na tela.
const PROGRESS_STEP: u64 = 1 << 20;

#[derive(Clone)]
pub enum Digest {
    Sha256(String),
    Sha512(String),
}

impl Digest {
    fn matches(&self, data: &[u8]) -> bool {
        let (algorithm, expected) = match self {
            Self::Sha256(hex) => (&digest::SHA256, hex),
            Self::Sha512(hex) => (&digest::SHA512, hex),
        };
        let hash = digest::digest(algorithm, data);
        let bytes: &[u8] = hash.as_ref();
        bytes.iter().map(|byte| format!("{byte:02x}")).collect::<String>() == *expected
    }
}

#[derive(Clone)]
pub struct Package {
    pub version: &'static str,
    pub url: String,
    /// Caminho do programa dentro do pacote.
    pub member: String,
    /// Nome do programa em `bin/<versão>/`.
    pub file: String,
    pub digest: Digest,
}

fn caddy_sha512(system: &str, arch: &str) -> Option<&'static str> {
    Some(match (system, arch) {
        ("linux", "amd64") => "422771007d505ea97efd1177a4905b2c1a471cd426668f2ace3bcda3d8e30b11f9b1610bfb02c6ad60f2a795f56124f2f5eec6409c17d5a0dd4c21a11375fb94",
        ("linux", "arm64") => "bd228ea44b6b95720a0c2d7b62886e99cb4a0b05356fe6e058c4a155618c913377b18e686839ae7fcc6c2c05aea2d549fa91f25aa3ef8d43cdead117259577ed",
        ("darwin", "amd64") => "7e53d356e09cbc7ac8d7959d4515a2e0adebd66548c31fefda7d6771665263c70a30e1b8d3f37633c75b05454b8f3a97be38b60ef6c4d84fb1b0e117c7972c5f",
        ("darwin", "arm64") => "8b08d5a25ab612946b18b82c78fc32b194e69e576dd120cdca44f467ded2d6cb6fcfe899f05a71774f04b454e5cc9adcf08f8545c8d560bd92079ce015c8bf2e",
        ("windows", "amd64") => "e2626405400f15131886a6dc03883962bdc960fdcb1cdd0882f28af8821c9b370c83fdc60cb8a4deaf27008166f0e080cc7208e699dc0ce15a534ae75cf53d93",
        _ => return None,
    })
}

/// `system` e `arch` nos nomes do Go (`darwin`, `amd64`). O Caddy chama o Mac de `mac`.
pub fn package(system: &str, arch: &str) -> Result<Package, ConnectError> {
    let Some(hash) = caddy_sha512(system, arch) else {
        return Err(ConnectError::new(StatusCode::BAD_REQUEST, "connect_platform_unsupported", format!("plataforma sem suporte: {system} {arch}")));
    };
    let (exe, ext) = if system == "windows" { (".exe", "zip") } else { ("", "tar.gz") };
    let caddy_system = if system == "darwin" { "mac" } else { system };
    let caddy = format!("caddy_{CADDY_VERSION}_{caddy_system}_{arch}.{ext}");
    Ok(Package {
        version: CADDY_VERSION,
        url: format!("https://github.com/caddyserver/caddy/releases/download/v{CADDY_VERSION}/{caddy}"),
        member: format!("caddy{exe}"),
        file: format!("caddy{exe}"),
        digest: Digest::Sha512(hash.to_owned()),
    })
}

/// Sistema e arquitetura desta máquina nos nomes do Go (`runtime.GOOS`, `runtime.GOARCH`).
pub(crate) fn go_platform() -> (&'static str, &'static str) {
    let system = match std::env::consts::OS { "macos" => "darwin", other => other };
    let arch = match std::env::consts::ARCH { "x86_64" => "amd64", "aarch64" => "arm64", "x86" => "386", other => other };
    (system, arch)
}

/// O pacote do Caddy desta máquina.
pub fn local() -> Result<Package, ConnectError> {
    let (system, arch) = go_platform();
    package(system, arch)
}

async fn download(url: &str, progress: &mut (impl FnMut(u64, Option<u64>) + Send)) -> Result<Vec<u8>, ConnectError> {
    let failed = |cause: String| ConnectError::new(StatusCode::BAD_GATEWAY, "connect_download_failed", format!("não consegui baixar {url}: {cause}"));
    let client = hangar_core::net::http_client().timeout(DOWNLOAD_TIMEOUT).build().map_err(|error| failed(error.to_string()))?;
    let mut response = client.get(url).send().await.and_then(reqwest::Response::error_for_status)
        .map_err(|error| failed(error.to_string()))?;
    let total = response.content_length();
    let mut data = Vec::with_capacity(total.and_then(|total| usize::try_from(total).ok()).unwrap_or(0).min(MAX_DOWNLOAD));
    progress(0, total);
    let mut reported = 0;
    while let Some(chunk) = response.chunk().await.map_err(|error| failed(error.to_string()))? {
        if data.len() + chunk.len() > MAX_DOWNLOAD {
            return Err(failed("maior que o esperado".to_owned()));
        }
        data.extend_from_slice(&chunk);
        let done = data.len() as u64;
        // O primeiro pedaço sempre: a tela sai do zero.
        let step = done - reported;
        if reported == 0 || step >= PROGRESS_STEP || total.is_some_and(|total| step.saturating_mul(100) >= total) {
            progress(done, total);
            reported = done;
        }
    }
    if reported != data.len() as u64 {
        progress(data.len() as u64, total);
    }
    Ok(data)
}

fn extract(data: &[u8], member: &str) -> Result<Vec<u8>, ConnectError> {
    let missing = || ConnectError::new(StatusCode::BAD_GATEWAY, "connect_binary_missing", format!("pacote sem {member}"));
    let mut content = Vec::new();
    if data.starts_with(b"PK") {
        let mut archive = zip::ZipArchive::new(Cursor::new(data)).map_err(|_| missing())?;
        let mut file = archive.by_name(member).map_err(|_| missing())?;
        file.read_to_end(&mut content).map_err(|_| missing())?;
        return Ok(content);
    }
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(data));
    for entry in archive.entries().map_err(|_| missing())? {
        let mut entry = entry.map_err(|_| missing())?;
        if entry.path().map_err(|_| missing())?.to_str() == Some(member) {
            entry.read_to_end(&mut content).map_err(|_| missing())?;
            return Ok(content);
        }
    }
    Err(missing())
}

fn write_failed(dest: &Path, cause: &std::io::Error) -> ConnectError {
    ConnectError::new(StatusCode::INTERNAL_SERVER_ERROR, "connect_binary_write_failed", format!("não consegui gravar {}: {cause}", dest.display()))
}

fn make_executable(dest: &Path) -> Result<(), ConnectError> {
    #[cfg(unix)]
    std::fs::set_permissions(dest, std::os::unix::fs::PermissionsExt::from_mode(0o755)).map_err(|cause| write_failed(dest, &cause))?;
    #[cfg(not(unix))]
    let _ = dest;
    Ok(())
}

fn install(data: &[u8], package: &Package, dest: &Path) -> Result<(), ConnectError> {
    // No pacote inteiro, antes de extrair: o que não bate nem chega ao disco.
    if !package.digest.matches(data) {
        return Err(ConnectError::new(StatusCode::BAD_GATEWAY, "connect_binary_hash", format!("{} não bate com o hash esperado", package.url)));
    }
    let content = extract(data, &package.member)?;
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|cause| write_failed(dest, &cause))?;
    }
    hangar_core::fs::atomic_write(dest, &content).map_err(|cause| write_failed(dest, &cause))?;
    make_executable(dest)
}

/// Baixa uma vez por versão. Devolve o caminho do programa.
pub async fn fetch(package: &Package, dir: &Path) -> Result<PathBuf, ConnectError> {
    fetch_with(package, dir, |_, _| {}).await
}

/// `progress(baixados, total)` no começo, no primeiro pedaço, a cada 1 MiB ou 1% e no fim; o total vem do
/// `Content-Length`, quando o servidor manda.
pub async fn fetch_with(package: &Package, dir: &Path, mut progress: impl FnMut(u64, Option<u64>) + Send) -> Result<PathBuf, ConnectError> {
    let dest = dir.join("bin").join(package.version).join(&package.file);
    if dest.exists() {
        // Instalação interrompida entre gravar e dar permissão não pode travar a subida para sempre.
        make_executable(&dest)?;
        return Ok(dest);
    }
    let data = download(&package.url, &mut progress).await?;
    let (package, target) = (package.clone(), dest.clone());
    tokio::task::spawn_blocking(move || install(&data, &package, &target)).await
        .unwrap_or_else(|cause| Err(ConnectError::new(StatusCode::INTERNAL_SERVER_ERROR, "connect_binary_write_failed", cause.to_string())))?;
    Ok(dest)
}
