//! Se os comandos desta máquina vão sozinhos para outra. Arquivo à parte do `role`: uma versão anterior recusa o que não conhece nele.
use std::io;
use std::path::{Path, PathBuf};

use serde::Deserialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Config { pub send: bool }

impl Default for Config {
    fn default() -> Self { Self { send: true } }
}

fn path(home: &Path) -> PathBuf { home.join(".hangar").join("remote-runs-origin.json") }

/// Arquivo ilegível é erro: pode ser o de quem desligou.
pub fn load(home: &Path) -> io::Result<Config> {
    match hangar_core::fs::read_replaced(&path(home)) {
        Ok(raw) => serde_json::from_slice(&raw).map_err(io::Error::other),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Config::default()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_sends_until_the_person_turns_it_off() {
        let home = tempfile::tempdir().unwrap();
        assert!(load(home.path()).unwrap().send);
        std::fs::create_dir(home.path().join(".hangar")).unwrap();
        std::fs::write(path(home.path()), r#"{"send":false}"#).unwrap();
        assert!(!load(home.path()).unwrap().send);
        std::fs::write(path(home.path()), "{\"send\":").unwrap();
        assert!(load(home.path()).is_err());
    }
}
