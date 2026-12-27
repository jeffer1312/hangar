//! Descoberta local do canal IPC externo em `~/.hangar/run/ext-channel.json`.
use std::io;
use std::path::{Path, PathBuf};

use crate::protocol::DiscoveryInfo;

pub fn run_dir(home: &Path) -> PathBuf {
    home.join(".hangar").join("run")
}

/// `~/.hangar/run/ext-channel.json`.
pub fn discovery_path(home: &Path) -> PathBuf {
    run_dir(home).join("ext-channel.json")
}

/// `~/.hangar/run/ext-channel.sock`.
pub fn unix_socket_path(home: &Path) -> PathBuf {
    run_dir(home).join("ext-channel.sock")
}

/// Grava atomicamente `~/.hangar/run/ext-channel.json` com permissão restrita ao dono (`0600` em Unix).
///
/// # Errors
///
/// Devolve [`io::Error`] se não conseguir criar a pasta, serializar ou gravar atomicamente o arquivo.
pub fn write_discovery(home: &Path, info: &DiscoveryInfo) -> io::Result<()> {
    let dir = run_dir(home);
    std::fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    let path = discovery_path(home);
    let tmp = dir.join(format!("ext-channel.{}.tmp", std::process::id()));
    let bytes = serde_json::to_vec_pretty(info).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    write_private_file(&tmp, &bytes)?;
    if let Err(error) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    Ok(())
}

/// Remove `~/.hangar/run/ext-channel.json` (melhor esforço no desligamento do servidor).
pub fn remove_discovery(home: &Path) {
    let _ = std::fs::remove_file(discovery_path(home));
}

#[cfg(unix)]
fn write_private_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(not(unix))]
fn write_private_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;

    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_roundtrip_and_removal() {
        let home = tempfile::tempdir().expect("tempdir");

        let info = DiscoveryInfo {
            version: 1,
            transport: "unix".into(),
            address: unix_socket_path(home.path()).to_string_lossy().into_owned(),
            pid: 1234,
            started_at: 1_700_000_000.0,
        };
        write_discovery(home.path(), &info).expect("write");
        let saved = std::fs::read(discovery_path(home.path())).expect("read");
        assert_eq!(serde_json::from_slice::<DiscoveryInfo>(&saved).expect("json"), info);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(discovery_path(home.path())).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        remove_discovery(home.path());
        assert!(!discovery_path(home.path()).exists());
    }
}
