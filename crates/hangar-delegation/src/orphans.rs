//! `~/.hangar/link-orphans.json`: filha ligada cujo pai fechou ou morreu, com o nome dele e quando
//! (`{"<filha>": {"parent": str, "at": f64}}`). A filha segue aberta, e a lista mostra de quem ela era.
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Orphan {
    pub parent: String,
    pub at: f64,
}

pub type Orphans = BTreeMap<String, Orphan>;

pub fn path(hangar_dir: &Path) -> PathBuf { hangar_dir.join("link-orphans.json") }

pub fn read(hangar_dir: &Path) -> io::Result<Orphans> { crate::marks::read(&path(hangar_dir)) }

fn modify(hangar_dir: &Path, change: impl FnOnce(&mut Orphans) -> bool) -> io::Result<()> { crate::marks::modify(&path(hangar_dir), change) }

/// As filhas de `parent` perderam o pai em `at`; a marca de antes de cada uma dá lugar a esta.
pub fn record(hangar_dir: &Path, parent: &str, children: &[String], at: f64) -> io::Result<()> {
    modify(hangar_dir, |all| {
        for child in children { all.insert(child.clone(), Orphan { parent: parent.to_owned(), at }); }
        !children.is_empty()
    })
}

/// Tira a marca das que fecharam, foram religadas ou sumiram; sem marca nenhuma, nada é gravado.
pub fn clear(hangar_dir: &Path, children: &[String]) -> io::Result<()> {
    modify(hangar_dir, |all| {
        let before = all.len();
        all.retain(|name, _| !children.contains(name));
        all.len() != before
    })
}

/// Filha renomeada leva a marca junto: sem isso a lista deixaria de dizer de quem ela era. A marca
/// velha que o nome novo ainda tinha era de outra vida e sai, também quando o nome antigo não tem marca.
pub fn rename(hangar_dir: &Path, old: &str, new: &str) -> io::Result<()> {
    modify(hangar_dir, |all| match all.remove(old) {
        Some(entry) => { all.insert(new.to_owned(), entry); true }
        None => all.remove(new).is_some(),
    })
}
