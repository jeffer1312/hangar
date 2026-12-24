//! Os arquivos de marcas das filhas ligadas (`~/.hangar/link-*.json`): ler e regravar sem perder a escrita de outra
//! tarefa do processo.
use std::io;
use std::path::Path;
use std::sync::Mutex;

use serde::{Serialize, de::DeserializeOwned};

static LOCK: Mutex<()> = Mutex::new(());

/// Ausente é vazio; ilegível é erro: regravar por cima apagaria as marcas das outras.
pub(crate) fn read<T: DeserializeOwned + Default>(path: &Path) -> io::Result<T> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(error),
    }
}

/// Lê, muda e grava (tmp+rename) sob a trava do processo, só quando `change` diz que mudou.
pub(crate) fn modify<T: DeserializeOwned + Default + Serialize>(path: &Path, change: impl FnOnce(&mut T) -> bool) -> io::Result<()> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = read(path)?;
    if !change(&mut all) { return Ok(()); }
    if let Some(dir) = path.parent() { std::fs::create_dir_all(dir)?; }
    hangar_core::fs::atomic_write(path, &serde_json::to_vec_pretty(&all).map_err(io::Error::other)?)
}
