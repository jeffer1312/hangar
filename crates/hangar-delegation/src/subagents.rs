//! `~/.hangar/link-subagents.json`: as filhas ligadas abertas como subagente e o nome com que abriram (`{"<filha>": str}`),
//! que é o da chamada na conversa do pai. Só vale enquanto a filha tem pai: a que ficou sem ele volta à lista de sessões.
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

pub type Subagents = BTreeMap<String, String>;

pub fn path(hangar_dir: &Path) -> PathBuf { hangar_dir.join("link-subagents.json") }

pub fn read(hangar_dir: &Path) -> io::Result<Subagents> { crate::marks::read(&path(hangar_dir)) }

fn modify(hangar_dir: &Path, change: impl FnOnce(&mut Subagents) -> bool) -> io::Result<()> { crate::marks::modify(&path(hangar_dir), change) }

pub fn record(hangar_dir: &Path, name: &str) -> io::Result<()> { modify(hangar_dir, |all| all.insert(name.to_owned(), name.to_owned()).as_deref() != Some(name)) }

pub fn clear(hangar_dir: &Path, name: &str) -> io::Result<()> { modify(hangar_dir, |all| all.remove(name).is_some()) }

/// A marca segue o nome novo e guarda o da abertura; a que o novo ainda tinha era de outra vida e sai.
pub fn rename(hangar_dir: &Path, old: &str, new: &str) -> io::Result<()> {
    modify(hangar_dir, |all| match all.remove(old) {
        Some(opened_as) => { all.insert(new.to_owned(), opened_as); true }
        None => all.remove(new).is_some(),
    })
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
        let pair = |name: &str, opened_as: &str| (name.to_owned(), opened_as.to_owned());
        assert_eq!(read(dir.path()).unwrap(), Subagents::from([pair("b", "a"), pair("outra", "outra")]));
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
