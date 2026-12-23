//! `~/.hangar/link-subagents.json`: as filhas ligadas abertas como subagente (`["<filha>"]`). Só vale enquanto a filha tem
//! pai: a que ficou sem ele volta à lista de sessões.
use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub type Subagents = BTreeSet<String>;

/// Ler e regravar sem perder a escrita de outra tarefa do processo.
static LOCK: Mutex<()> = Mutex::new(());

pub fn path(hangar_dir: &Path) -> PathBuf { hangar_dir.join("link-subagents.json") }

/// Ausente é vazio; ilegível é erro: regravar por cima apagaria as marcas das outras.
pub fn read(hangar_dir: &Path) -> io::Result<Subagents> {
    match std::fs::read(path(hangar_dir)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Subagents::new()),
        Err(error) => Err(error),
    }
}

fn modify(hangar_dir: &Path, change: impl FnOnce(&mut Subagents) -> bool) -> io::Result<()> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = read(hangar_dir)?;
    if !change(&mut all) { return Ok(()); }
    std::fs::create_dir_all(hangar_dir)?;
    hangar_core::fs::atomic_write(&path(hangar_dir), &serde_json::to_vec_pretty(&all).map_err(io::Error::other)?)
}

pub fn record(hangar_dir: &Path, name: &str) -> io::Result<()> { modify(hangar_dir, |all| all.insert(name.to_owned())) }

pub fn clear(hangar_dir: &Path, name: &str) -> io::Result<()> { modify(hangar_dir, |all| all.remove(name)) }

/// A marca segue o nome novo; a que ele ainda tinha era de outra vida e sai.
pub fn rename(hangar_dir: &Path, old: &str, new: &str) -> io::Result<()> {
    modify(hangar_dir, |all| if all.remove(old) { all.insert(new.to_owned()); true } else { all.remove(new) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mark_follows_a_rename_and_leaves_on_close() {
        let dir = tempfile::tempdir().unwrap();
        record(dir.path(), "a").unwrap();
        record(dir.path(), "outra").unwrap();
        rename(dir.path(), "a", "b").unwrap();
        assert_eq!(read(dir.path()).unwrap(), Subagents::from(["b".to_owned(), "outra".to_owned()]));
        // Sessão comum que assume o nome de um subagente antigo não herda a marca.
        rename(dir.path(), "comum", "b").unwrap();
        clear(dir.path(), "outra").unwrap();
        assert!(read(dir.path()).unwrap().is_empty());
    }

    #[test]
    fn an_unreadable_file_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(path(dir.path()), "{").unwrap();
        assert!(record(dir.path(), "a").is_err());
        assert_eq!(std::fs::read_to_string(path(dir.path())).unwrap(), "{");
    }
}
