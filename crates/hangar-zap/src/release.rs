//! A release do `zap` no GitHub (contrato C1), baixada e conferida pelo `hangar-managed-binary`.
use std::path::Path;
use std::time::Duration;

use hangar_managed_binary::ErrorCodes;
use hangar_managed_binary::release::{ArchNames, Binary, tag_version};
use serde_json::Value;

use crate::install::Failure;

pub use hangar_managed_binary::release::{Github, Platform, Release, newer};

pub const REPO: &str = "WSjunior/zap";

pub const BINARY: Binary = Binary {
    repo: REPO,
    archive_prefix: "zap",
    program: "zap",
    arch: ArchNames { x86_64: "amd64", aarch64: "arm64" },
};

pub const CODES: ErrorCodes = hangar_managed_binary::error_codes!("zap");

/// Só a mesma versão maior: outra pode ter mudado as rotas que o Hangar usa.
pub const MAJOR: u64 = 0;
/// `zap` com API menor que esta não tem as rotas `/agente/*` nem o `--data` que o Hangar usa, e responde 502 também à
/// recusa do WhatsApp no envio, que o Hangar leria como "pode ter saído".
pub const MIN_API: u32 = 2;

const VERSION_TIMEOUT: Duration = Duration::from_secs(10);

/// O pacote de Linux do zap é compilado contra esta glibc: abaixo dela o programa nem abre.
pub const MIN_GLIBC: (u32, u32) = (2, 39);

/// O zap só publica pacote para Linux e Windows em x86_64: nas outras plataformas o recurso não aparece.
pub fn supported(platform: Platform) -> bool {
    matches!(platform.os, "linux" | "windows") && platform.arch == "x86_64"
}

/// A versão da glibc (`2.39`, `2.40.1`) atende o pacote do zap. Ilegível não atende.
pub fn glibc_ok(version: &str) -> bool {
    let mut parts = version.trim().split('.').map(str::parse::<u32>);
    match (parts.next(), parts.next()) {
        (Some(Ok(major)), Some(Ok(minor))) => (major, minor) >= MIN_GLIBC,
        _ => false,
    }
}

/// A glibc desta máquina; `None` fora do Linux com glibc (Windows, musl).
pub fn local_glibc() -> Option<String> {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        // SAFETY: a glibc devolve um texto estático terminado em NUL, válido pela vida do processo.
        let version = unsafe { std::ffi::CStr::from_ptr(libc::gnu_get_libc_version()) };
        Some(version.to_string_lossy().into_owned())
    }
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    None
}

/// A release publicada mais nova da versão maior [`MAJOR`] no repositório do `binary`.
///
/// # Errors
///
/// `zap_download_failed` sem resposta do GitHub; `zap_no_release` sem release da versão maior.
pub async fn latest(github: &Github, binary: &Binary, prerelease: bool) -> Result<Release, Failure> {
    let url = format!("{}/repos/{}/releases?per_page=100", github.api, binary.repo);
    let body = hangar_managed_binary::release::github_json(&url).await
        .map_err(|e| Failure::new(CODES.download_failed, format!("{url}: {e}")))?;
    pick(&body, prerelease).ok_or_else(|| Failure::new("zap_no_release", format!("nenhuma release {MAJOR}.x publicada em {}", binary.repo)))
}

/// A maior tag semver da versão maior, sem rascunho; pré-release só com `prerelease`.
pub fn pick(releases: &Value, prerelease: bool) -> Option<Release> {
    releases.as_array()?
        .iter()
        .filter(|r| r["draft"] != true && (prerelease || r["prerelease"] != true))
        .filter_map(|r| r["tag_name"].as_str())
        .filter_map(|tag| tag_version(tag).map(|v| (v, tag)))
        .filter(|(v, _)| v.major == MAJOR && (prerelease || v.pre.is_empty()))
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, tag)| Release { tag: tag.to_owned() })
}

/// `zap <versão> (api <n>)`, a saída do `--version`.
pub fn parse_version(output: &str) -> Option<(String, u32)> {
    let rest = output.trim().strip_prefix("zap ")?;
    let (version, api) = rest.split_once(" (api ")?;
    let api = api.strip_suffix(')')?.parse().ok()?;
    (!version.is_empty()).then(|| (version.to_owned(), api))
}

/// Roda `--version` do programa: recusa API menor que [`MIN_API`]. Devolve a versão que ele diz.
///
/// # Errors
///
/// `zap_version_unreadable` quando o programa não roda ou não responde no formato; `zap_api_too_old`.
pub async fn check(binary: &Path) -> Result<String, Failure> {
    let unreadable = |detail: String| Failure::new("zap_version_unreadable", format!("{} --version: {detail}", binary.display()));
    let output = tokio::time::timeout(VERSION_TIMEOUT, command(binary).arg("--version").output()).await
        .map_err(|_| unreadable("não respondeu".into()))?
        .map_err(|e| unreadable(e.to_string()))?;
    let text = String::from_utf8_lossy(&output.stdout);
    let (version, api) = parse_version(&text)
        .filter(|_| output.status.success())
        .ok_or_else(|| unreadable(format!("saída inesperada {:?}", text.trim())))?;
    if api < MIN_API {
        return Err(Failure::new("zap_api_too_old", format!("zap {version} fala a API {api}; o Hangar precisa da {MIN_API}")));
    }
    Ok(version)
}

/// O programa sem janela, sem entrada e morto se quem espera desistir.
pub(crate) fn command(binary: &Path) -> tokio::process::Command {
    let mut command = tokio::process::Command::new(binary);
    command.stdin(std::process::Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    command
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::json;

    use super::*;

    /// Executável gravado por um `install` à parte: gravado aqui, um filho de outro teste nascido nesse
    /// instante herdaria o descritor de escrita, e rodar o arquivo daria "Text file busy" (ETXTBSY).
    #[cfg(unix)]
    pub(crate) fn exec_script(path: &Path, body: &str) {
        let source = path.with_extension("src");
        std::fs::write(&source, body).unwrap();
        let status = std::process::Command::new("install").arg("-m").arg("755").arg(&source).arg(path).status().unwrap();
        assert!(status.success(), "install {}", path.display());
    }

    #[test]
    fn the_newest_release_of_the_same_major_wins_and_a_prerelease_only_in_the_test() {
        let releases = json!([
            {"tag_name": "v1.0.0", "draft": false, "prerelease": false},
            {"tag_name": "v0.4.0-rc.1", "draft": false, "prerelease": true},
            {"tag_name": "v0.3.9", "draft": true, "prerelease": false},
            {"tag_name": "v0.3.1", "draft": false, "prerelease": false},
            {"tag_name": "v0.10.0", "draft": false, "prerelease": false},
            {"tag_name": "nightly", "draft": false, "prerelease": false},
        ]);
        assert_eq!(pick(&releases, false), Some(Release { tag: "v0.10.0".into() }), "semver, não ordem de texto");
        let only_rc = json!([{"tag_name": "v0.3.0"}, {"tag_name": "v0.3.1-rc.1", "prerelease": true}]);
        assert_eq!(pick(&only_rc, false), Some(Release { tag: "v0.3.0".into() }), "pré-release fica de fora");
        assert_eq!(pick(&only_rc, true), Some(Release { tag: "v0.3.1-rc.1".into() }), "com a aceitação do teste, entra");
        assert_eq!(pick(&json!([{"tag_name": "v1.2.0"}]), true), None, "outra versão maior");
        assert_eq!(pick(&json!({"message": "rate limit"}), false), None);
    }

    #[test]
    fn the_version_line_carries_the_api() {
        assert_eq!(parse_version("zap 0.3.1 (api 1)\n"), Some(("0.3.1".into(), 1)));
        assert_eq!(parse_version("zap 0.3.1-rc.1 (api 2)"), Some(("0.3.1-rc.1".into(), 2)));
        assert_eq!(parse_version("zap 0.3.1"), None, "sem api");
        assert_eq!(parse_version("hangar-whatsapp 0.1.0 (api 1)"), None, "outro programa");
    }

    /// Os nomes do C1: `zap_<versão sem v>_<os>_amd64`, zip só no Windows, e só Linux e Windows em x86_64.
    #[test]
    fn the_package_is_the_one_published_for_this_platform() {
        let p = |os, arch| Platform { os, arch };
        let release = Release { tag: "v0.3.1-rc.1".into() };
        assert_eq!(BINARY.asset(p("linux", "x86_64"), release.version()).unwrap(), "zap_0.3.1-rc.1_linux_amd64.tar.gz");
        assert_eq!(BINARY.asset(p("windows", "x86_64"), release.version()).unwrap(), "zap_0.3.1-rc.1_windows_amd64.zip");
        assert_eq!(BINARY.program_file(p("windows", "x86_64")), "zap.exe");
        assert_eq!(BINARY.program_file(p("linux", "x86_64")), "zap");
        assert!(supported(p("linux", "x86_64")));
        assert!(supported(p("windows", "x86_64")));
        for (os, arch) in [("macos", "aarch64"), ("macos", "x86_64"), ("linux", "aarch64"), ("windows", "aarch64"), ("freebsd", "x86_64")] {
            assert!(!supported(p(os, arch)), "{os} {arch}: o zap não publica pacote");
        }
        assert_eq!(BINARY.repo, "WSjunior/zap");
        assert_eq!(CODES.no_asset, "zap_sem_asset");
    }

    #[test]
    fn the_glibc_of_the_linux_package_is_2_39_or_newer() {
        for (version, ok) in [("2.39", true), ("2.40", true), ("2.41.9000", true), ("3.0", true), ("2.38", false), ("2.31", false),
            ("1.99", false), ("", false), ("2", false), ("dois.39", false)] {
            assert_eq!(glibc_ok(version), ok, "{version:?}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_api_below_the_minimum_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("zap");
        for (api, ok) in [(1, false), (2, true), (3, true)] {
            exec_script(&program, &format!("#!/bin/sh\n[ \"$1\" = --version ] && echo 'zap 0.3.1 (api {api})'\n"));
            let got = check(&program).await;
            if ok {
                assert_eq!(got.unwrap(), "0.3.1", "api {api}");
            } else {
                assert_eq!(got.unwrap_err().code, "zap_api_too_old", "api {api}");
            }
        }
        exec_script(&program, "#!/bin/sh\necho 'zap 0.3.1 (api 2)'; exit 2\n");
        assert_eq!(check(&program).await.unwrap_err().code, "zap_version_unreadable", "saída com erro não vale");
    }
}
