//! Flag de Beta "Nova coordenação", guardada em `~/.hangar/coordination-beta.json`.
//! Arquivo próprio (fora do `session-options.json`, que usa `deny_unknown_fields`) para permitir
//! rollback sem quebrar versões anteriores do servidor.
use serde::{Deserialize, Serialize};
use std::{
    io,
    path::{Path, PathBuf},
};

pub const FILE_NAME: &str = "coordination-beta.json";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoordinationBeta {
    #[serde(default)]
    pub enabled: bool,
}

/// Caminho do arquivo de flag no home da máquina (`~/.hangar/coordination-beta.json`).
pub fn path(home: &Path) -> PathBuf {
    home.join(".hangar").join(FILE_NAME)
}

/// Leitura bruta: `Ok(None)` quando o arquivo ainda não existe.
pub fn read(home: &Path) -> io::Result<Option<CoordinationBeta>> {
    let file = path(home);
    match hangar_core::fs::read_replaced(&file) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(io::Error::other),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Estado efetivo do Beta "Nova coordenação": `false` por padrão, inclusive em arquivo ausente ou corrompido.
pub fn is_enabled(home: &Path) -> bool {
    read(home).ok().flatten().is_some_and(|cfg| cfg.enabled)
}

/// Grava a flag de forma atômica sob trava exclusiva.
pub fn write(home: &Path, enabled: bool) -> io::Result<CoordinationBeta> {
    let file = path(home);
    let dir = file.parent().ok_or_else(|| io::Error::other("pasta ausente"))?;
    std::fs::create_dir_all(dir)?;
    let _lock = hangar_core::fs::lock_file(&file.with_extension("lock"))?;
    let next = CoordinationBeta { enabled };
    hangar_core::fs::atomic_write(&file, &serde_json::to_vec(&next)?)?;
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_disabled_and_persists_atomically() {
        let home = tempfile::tempdir().unwrap();
        assert!(!is_enabled(home.path()));
        assert_eq!(read(home.path()).unwrap(), None);

        let saved = write(home.path(), true).unwrap();
        assert!(saved.enabled);
        assert!(is_enabled(home.path()));
        assert_eq!(read(home.path()).unwrap(), Some(CoordinationBeta { enabled: true }));

        let saved = write(home.path(), false).unwrap();
        assert!(!saved.enabled);
        assert!(!is_enabled(home.path()));
    }

    #[test]
    fn corrupt_file_fails_closed_to_disabled() {
        let home = tempfile::tempdir().unwrap();
        let file = path(home.path());
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"{corrupt").unwrap();
        assert!(!is_enabled(home.path()));
    }
}
