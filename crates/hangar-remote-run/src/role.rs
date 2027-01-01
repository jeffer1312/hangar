//! O que esta máquina faz pelas outras. Quem escolhe é a pessoa; nada é deduzido.
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    #[default]
    Off,
    /// Roda comandos das outras e só mexe na pasta da pessoa.
    Help,
    /// Só executa: também instala programa do sistema e limpa sem pedir.
    Sandbox,
}

impl Role {
    /// Só a máquina que a pessoa separou para isso muda de programa sem perguntar.
    pub fn installs(self) -> bool { self == Self::Sandbox }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config { pub role: Role }

fn path(home: &Path) -> PathBuf { home.join(".hangar").join("remote-runs.json") }

/// Arquivo ilegível é erro: aceitar comando por engano é pior que recusar.
pub fn load(home: &Path) -> io::Result<Config> {
    match hangar_core::fs::read_replaced(&path(home)) {
        Ok(raw) => serde_json::from_slice(&raw).map_err(io::Error::other),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Config::default()),
        Err(error) => Err(error),
    }
}

pub fn save(home: &Path, config: Config) -> io::Result<()> {
    std::fs::create_dir_all(home.join(".hangar"))?;
    hangar_core::fs::atomic_write(&path(home), &serde_json::to_vec_pretty(&config).map_err(io::Error::other)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_helps_until_the_person_says_so() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(load(home.path()).unwrap().role, Role::Off);
        save(home.path(), Config { role: Role::Sandbox }).unwrap();
        assert_eq!(load(home.path()).unwrap().role, Role::Sandbox);
        assert!(!Role::Off.installs() && !Role::Help.installs() && Role::Sandbox.installs());
        std::fs::write(path(home.path()), "{\"role\":\"tudo\"}").unwrap();
        assert!(load(home.path()).is_err());
    }
}
