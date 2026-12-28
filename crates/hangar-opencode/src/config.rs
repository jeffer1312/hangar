//! Suporte do OpenCode instalado ao formato `mcp.servers` do `opencode.json(c)`. O 1.x antigo lê `mcp`
//! como mapa de servidores e recusa `mcp.servers`; a partir da versão mínima o formato atual é aceito.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use crate::service::{dotted, parse_version};

/// Primeira versão conferida que aceita `mcp.servers`; o 1.x anterior recusa o campo.
pub const MCP_SERVERS_VERSION: [u64; 3] = [1, 18, 24];
const VERSION_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigSupport {
    Supported,
    TooOld([u64; 3]),
    Unknown,
}

/// Olha o `opencode` do ambiente dado ou da pasta do instalador oficial; sem executável instalado o
/// arquivo pode ser gravado para uma instalação futura. Se o executável existe e a versão não é
/// legível, não arrisca quebrar o 1.x.
pub fn config_support(env: &BTreeMap<String, String>, home: Option<&Path>) -> ConfigSupport {
    let Some(program) = hangar_core::process::resolve_program("opencode", env.iter())
        .or_else(|| installed_in_home(home))
    else {
        return ConfigSupport::Supported;
    };
    let mut command = Command::new(program);
    command.arg("--version").env_clear().envs(env).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let Ok(mut child) = command.spawn() else { return ConfigSupport::Unknown };
    let Some(mut stdout) = child.stdout.take() else { return ConfigSupport::Unknown };
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stdout.read_to_string(&mut text);
        let _ = tx.send(text);
    });
    let Ok(text) = rx.recv_timeout(VERSION_TIMEOUT) else {
        let _ = child.kill();
        let _ = child.wait();
        return ConfigSupport::Unknown;
    };
    let _ = child.wait();
    match parse_version(&text) {
        Some(version) if version >= MCP_SERVERS_VERSION => ConfigSupport::Supported,
        Some(version) => ConfigSupport::TooOld(version),
        None => ConfigSupport::Unknown,
    }
}

pub fn version_text(version: [u64; 3]) -> String { dotted(version) }

fn installed_in_home(home: Option<&Path>) -> Option<PathBuf> {
    let dir = home?.join(".opencode").join("bin");
    let names: &[&str] = if cfg!(windows) { &["opencode.exe", "opencode.cmd", "opencode.bat", "opencode"] } else { &["opencode"] };
    names.iter().map(|name| dir.join(name)).find(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    #[cfg(unix)]
    fn fake_opencode(dir: &std::path::Path, output: &str) -> BTreeMap<String, String> {
        let script = dir.join("opencode");
        std::fs::write(&script, format!("#!/bin/sh\necho '{output}'\n")).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        BTreeMap::from([("PATH".to_owned(), dir.to_string_lossy().into_owned())])
    }

    #[test]
    #[cfg(unix)]
    fn old_opencode_does_not_accept_the_current_config_format() {
        let dir = tempfile::tempdir().unwrap();
        let env = fake_opencode(dir.path(), "opencode v1.18.10");
        assert_eq!(config_support(&env, None), ConfigSupport::TooOld([1, 18, 10]));
        let env = fake_opencode(dir.path(), "opencode v2.6.7");
        assert_eq!(config_support(&env, None), ConfigSupport::Supported);
    }

    #[test]
    #[cfg(unix)]
    fn unreadable_version_is_not_assumed_supported() {
        let dir = tempfile::tempdir().unwrap();
        let env = fake_opencode(dir.path(), "sem versão");
        assert_eq!(config_support(&env, None), ConfigSupport::Unknown);
    }

    #[test]
    fn missing_opencode_leaves_the_config_ready_for_a_future_install() {
        let env = BTreeMap::from([("PATH".to_owned(), "/nao/existe".to_owned())]);
        assert_eq!(config_support(&env, None), ConfigSupport::Supported);
    }

    #[test]
    #[cfg(unix)]
    fn official_installer_folder_is_checked_without_path() {
        let home = tempfile::tempdir().unwrap();
        let bin = home.path().join(".opencode/bin");
        std::fs::create_dir_all(&bin).unwrap();
        let script = bin.join("opencode");
        std::fs::write(&script, "#!/bin/sh\necho 'opencode v1.18.10'\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let env = BTreeMap::from([("PATH".to_owned(), "/nao/existe".to_owned())]);
        assert_eq!(config_support(&env, Some(home.path())), ConfigSupport::TooOld([1, 18, 10]));
    }
}
