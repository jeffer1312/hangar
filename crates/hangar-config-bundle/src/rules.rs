//! As regras pessoais (`~/.claude/*.md` e `rules/`): link continua link, e o bloco que o Hangar escreve no
//! `CLAUDE.md` é o de cada máquina, porque muda com a versão.
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};

use hangar_registration::claude_md_block::{END, START, replace_blocks};
use serde::{Deserialize, Serialize};

use crate::{
    bundle::{Blob, Error, Fingerprint, sha256},
    files,
};

pub const ITEM: &str = "claude_instructions";
/// Só desta máquina.
pub const LOCAL: &str = "CLAUDE.local.md";

/// Só os arquivos da raiz levam o bloco do Hangar.
pub fn is_root(name: &str) -> bool {
    !name.contains('/')
}

/// O caminho pertence ao conjunto que viaja (`claude` já resolvido).
fn in_set(claude: &Path, path: &Path) -> bool {
    path.strip_prefix(claude).is_ok_and(|rest| {
        rest.starts_with("rules")
            || rest.components().count() == 1
                && rest.extension().is_some_and(|e| e == "md")
                && rest != Path::new(LOCAL)
    })
}

/// O impresso de um arquivo da raiz sem o bloco do Hangar; `None` quando não sobra nada dele.
pub fn fingerprint(blob: &Blob) -> Option<Fingerprint> {
    let data = match std::str::from_utf8(&blob.data) {
        Ok(text) => without_block(text).trim().as_bytes().to_vec(),
        Err(_) => blob.data.clone(),
    };
    (!data.is_empty()).then(|| {
        Fingerprint::of(&[(String::new(), Blob { data, mode: 0o644 })].into())
    })
}

fn without_block(text: &str) -> String {
    match replace_blocks(text, "") {
        Some(rest) if rest.trim().is_empty() => String::new(),
        Some(rest) => format!("{}\n", rest.trim_end()),
        None => text.to_owned(),
    }
}

pub fn block(text: &str) -> Option<&str> {
    let start = text.find(START)?;
    let end = text[start..].find(END)?;
    Some(&text[start..start + end + END.len()])
}

/// O texto que chegou, com o bloco desta máquina no lugar do de lá.
pub fn with_block(text: &str, own: Option<&str>) -> String {
    let Some(own) = own else {
        return without_block(text);
    };
    if let Some(text) = replace_blocks(text, own) {
        return text;
    }
    match text.trim_end() {
        "" => format!("{own}\n"),
        text => format!("{text}\n\n{own}\n"),
    }
}

/// O outro arquivo do conjunto a que este leva, por link ou como a cópia que ficou no lugar de um.
pub fn target_of(
    home: &Path,
    name: &str,
    path: &Path,
    members: &BTreeMap<String, PathBuf>,
) -> Option<String> {
    if !name.ends_with(".md") {
        return None;
    }
    if !path.is_symlink() {
        return copies(home)
            .remove(name)
            .filter(|copy| copy.matches(path) && members.contains_key(&copy.target))
            .map(|copy| copy.target);
    }
    let real = path.canonicalize().ok()?;
    let direct = path.parent()?.join(std::fs::read_link(path).ok()?);
    members
        .iter()
        .filter(|(other, _)| other.as_str() != name && other.ends_with(".md"))
        .find(|(_, at)| {
            **at == direct || !at.is_symlink() && at.canonicalize().is_ok_and(|at| at == real)
        })
        .map(|(other, _)| other.clone())
}

/// Onde gravar uma regra: link para arquivo comum fora do conjunto grava no alvo, e o link fica.
pub fn destination(claude: &Path, dest: PathBuf) -> PathBuf {
    if !dest.is_symlink() {
        return dest;
    }
    match (dest.canonicalize(), claude.canonicalize()) {
        (Ok(real), Ok(claude)) if real.is_file() && !in_set(&claude, &real) => real,
        _ => dest,
    }
}

/// Cria o link relativo; pasta `rules` que é ela mesma um link só chega ao alvo pelo caminho inteiro.
pub fn link(name: &str, dest: &Path, target_name: &str, target: &Path) -> io::Result<()> {
    let mut relative = PathBuf::from(if is_root(name) { "" } else { ".." });
    relative.extend(target_name.split('/'));
    symlink(&relative, dest)?;
    if !hangar_core::fs::same_file(dest, target) {
        std::fs::remove_file(dest)?;
        symlink(target, dest)?;
    }
    Ok(())
}

fn symlink(target: &Path, dest: &Path) -> io::Result<()> {
    #[cfg(unix)]
    return std::os::unix::fs::symlink(target, dest);
    #[cfg(windows)]
    return std::os::windows::fs::symlink_file(target, dest);
}

/// Cópia feita no lugar de um link que o Windows não deixou criar. Enquanto ninguém a edita, conta como o link.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct LinkCopy {
    target: String,
    sha256: String,
}
impl LinkCopy {
    fn matches(&self, path: &Path) -> bool {
        std::fs::read(path).is_ok_and(|raw| sha256(&raw) == self.sha256)
    }
}

fn copies_file(home: &Path) -> PathBuf {
    home.join(".hangar/config-sync/link-copies.json")
}
fn copies(home: &Path) -> BTreeMap<String, LinkCopy> {
    std::fs::read(copies_file(home))
        .ok()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_default()
}
fn save_copies(home: &Path, copies: &BTreeMap<String, LinkCopy>) -> Result<(), Error> {
    let data = serde_json::to_vec(copies).map_err(io::Error::other)?;
    files::write_file(&copies_file(home), &Blob { data, mode: 0o600 })
}

/// Grava em `dest` a cópia de `target` que faz as vezes do link.
pub fn copy_link(home: &Path, name: &str, dest: &Path, target_name: &str, target: &Path) -> Result<(), Error> {
    let data = std::fs::read(target)?;
    let copy = LinkCopy { target: target_name.to_owned(), sha256: sha256(&data) };
    files::write_file(dest, &Blob { data, mode: 0o644 })?;
    let mut all = copies(home);
    all.insert(name.to_owned(), copy);
    save_copies(home, &all)
}

/// O alvo mudou: as cópias intactas que fazem as vezes de link para ele acompanham.
pub fn refresh_copies(home: &Path, claude: &Path, target_name: &str) -> Result<(), Error> {
    for (name, copy) in copies(home) {
        let (dest, target) = (claude.join(&name), claude.join(target_name));
        if copy.target == target_name && copy.matches(&dest) && target.is_file() {
            copy_link(home, &name, &dest, target_name, &target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn own(text: &str) -> String {
        format!("{START}\n{text}\n{END}")
    }

    #[test]
    fn the_hangar_block_never_counts_and_stays_the_one_of_this_machine() {
        let text = |body: String| Blob { data: body.into_bytes(), mode: 0o644 };
        let plain = fingerprint(&text("regras\n".into()));
        for body in [format!("regras\n\n{}\n", own("v1")), format!("regras\n\n{}\n", own("v2")), "regras".into()] {
            assert_eq!(fingerprint(&text(body)), plain);
        }
        assert_eq!(fingerprint(&text(format!("\n{}\n", own("v1")))), None, "só o bloco conta como não existir");
        let incoming = format!("antes\n{}\ndepois\n", own("v2"));
        assert_eq!(with_block(&incoming, Some(&own("v1"))), format!("antes\n{}\ndepois\n", own("v1")));
        assert_eq!(with_block("regras\n", Some(&own("v1"))), format!("regras\n\n{}\n", own("v1")));
        assert!(!with_block(&incoming, None).contains(START));
        assert_eq!(block(&incoming), Some(own("v2").as_str()));
        let open = format!("a\n{START}\nsem fim");
        assert_eq!(with_block(&open, None), open, "bloco sem fim fica como está");
    }

    #[test]
    fn a_copy_that_stands_for_a_link_follows_its_target_until_someone_edits_it() {
        let home = tempfile::tempdir().unwrap();
        let claude = home.path().join(".claude");
        std::fs::create_dir_all(&claude).unwrap();
        let (target, copy) = (claude.join("AGENTS.md"), claude.join("CLAUDE.md"));
        let members = [("AGENTS.md".to_owned(), target.clone()), ("CLAUDE.md".to_owned(), copy.clone())].into();
        std::fs::write(&target, "1").unwrap();
        copy_link(home.path(), "CLAUDE.md", &copy, "AGENTS.md", &target).unwrap();
        let points = || target_of(home.path(), "CLAUDE.md", &copy, &members);
        assert_eq!(points().as_deref(), Some("AGENTS.md"));
        std::fs::write(&target, "2").unwrap();
        refresh_copies(home.path(), &claude, "AGENTS.md").unwrap();
        assert_eq!(std::fs::read(&copy).unwrap(), b"2");
        assert_eq!(points().as_deref(), Some("AGENTS.md"));
        std::fs::write(&copy, "minha").unwrap();
        assert_eq!(points(), None);
        refresh_copies(home.path(), &claude, "AGENTS.md").unwrap();
        assert_eq!(std::fs::read(&copy).unwrap(), b"minha");
    }
}
