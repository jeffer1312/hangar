//! As regras pessoais (`~/.claude/*.md`, `rules/` e `docs/*.md`): link continua link, e o bloco que o Hangar escreve no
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
/// As pastas que viajam com as regras: `docs` guarda o que elas mandam ler.
pub const FOLDERS: &[&str] = &["rules", "docs"];

/// Fora de `rules` só vai o `.md` solto: anexo e subpasta de `docs` podem ser grandes ou mudar sozinhos.
pub fn accepts(folder: &str, base: &str) -> bool {
    folder == "rules" || base.ends_with(".md")
}

/// Só os arquivos da raiz levam o bloco do Hangar.
pub fn is_root(name: &str) -> bool {
    !name.contains('/')
}

/// O caminho pertence ao conjunto que viaja (`claude` já resolvido).
fn in_set(claude: &Path, path: &Path) -> bool {
    path.strip_prefix(claude).is_ok_and(|rest| {
        let depth = rest.components().count();
        rest.starts_with("rules")
            || (depth == 1 || depth == 2 && rest.starts_with("docs"))
                && rest.extension().is_some_and(|e| e == "md")
                && rest != Path::new(LOCAL)
    })
}

/// O que é da pessoa num arquivo: sem o bloco do Hangar nem as linhas em branco das pontas.
fn own_content(raw: &[u8]) -> Vec<u8> {
    match std::str::from_utf8(raw) {
        Ok(text) => without_block(text).trim().as_bytes().to_vec(),
        Err(_) => raw.to_vec(),
    }
}

/// O impresso de um arquivo da raiz sem o bloco do Hangar; `None` quando não sobra nada dele.
pub fn fingerprint(blob: &Blob) -> Option<Fingerprint> {
    let data = own_content(&blob.data);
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
    let next = std::fs::read_link(&dest).ok().and_then(|next| spot(&dest.parent()?.join(next)));
    match (dest.canonicalize(), claude.canonicalize()) {
        // O que leva a outra regra não é seguido, nem quando ela é um link para fora: gravaria nela.
        (Ok(real), Ok(claude))
            if real.is_file() && !in_set(&claude, &real) && !next.is_some_and(|next| in_set(&claude, &next)) =>
        {
            hangar_core::fs::without_verbatim(real)
        }
        _ => dest,
    }
}

/// O caminho com a pasta resolvida, sem seguir o próprio arquivo.
fn spot(path: &Path) -> Option<PathBuf> {
    Some(path.parent()?.canonicalize().ok()?.join(path.file_name()?))
}

/// Por links, ou pelas cópias no lugar deles, `from` chega a `to`: um link de `to` para `from` fecharia um ciclo.
pub fn leads_to(home: &Path, claude: &Path, from: &Path, to: &Path) -> bool {
    let Some(to) = spot(to) else {
        return false;
    };
    let copies = copies(home);
    let mut at = from.to_owned();
    // Mais passos do que o sistema segue já é um ciclo.
    for _ in 0..40 {
        if spot(&at).is_some_and(|at| at == to) {
            return true;
        }
        at = match std::fs::read_link(&at) {
            Ok(next) => at.parent().unwrap_or(claude).join(next),
            Err(_) => {
                let copy = at
                    .strip_prefix(claude)
                    .ok()
                    .and_then(|name| copies.get(&name.to_string_lossy().replace('\\', "/")))
                    .filter(|copy| copy.matches(&at));
                match copy {
                    Some(copy) => claude.join(&copy.target),
                    None => return false,
                }
            }
        };
    }
    true
}

/// Cria o link relativo; pasta que é ela mesma um link só chega ao alvo pelo caminho inteiro.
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
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct LinkCopy {
    target: String,
    /// Sem o bloco do Hangar, que a subida do servidor troca na própria cópia.
    sha256: String,
}
impl LinkCopy {
    fn matches(&self, path: &Path) -> bool {
        !path.is_symlink() && std::fs::read(path).is_ok_and(|raw| sha256(&own_content(&raw)) == self.sha256)
    }
}

pub fn copies_file(home: &Path) -> PathBuf {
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

/// Conferir a cópia e regravá-la é um passo só: uma leitura no meio de uma aplicação desfaria a regra que chegou.
fn lock_copies(home: &Path) -> Result<std::fs::File, Error> {
    Ok(hangar_core::fs::lock_file_with_parent(&copies_file(home).with_extension("lock"))?)
}

/// Grava em `dest` a cópia de `target` que faz as vezes do link. O que já está certo não é regravado.
pub fn copy_link(home: &Path, name: &str, dest: &Path, target_name: &str, target: &Path) -> Result<(), Error> {
    let _lock = lock_copies(home)?;
    copy_locked(home, name, dest, target_name, target)
}

fn copy_locked(home: &Path, name: &str, dest: &Path, target_name: &str, target: &Path) -> Result<(), Error> {
    let mut data = std::fs::read(target)?;
    let before = std::fs::read(dest).ok();
    // O bloco que a cópia já tem pode ser mais novo que o do alvo.
    let own = before.as_deref().and_then(|raw| std::str::from_utf8(raw).ok()).and_then(block);
    let kept = match std::str::from_utf8(&data) {
        Ok(text) if own.is_some() => Some(with_block(text, own)),
        _ => None,
    };
    if let Some(text) = kept {
        data = text.into_bytes();
    }
    let copy = LinkCopy { target: target_name.to_owned(), sha256: sha256(&own_content(&data)) };
    if before.as_deref() != Some(data.as_slice()) {
        files::write_file(dest, &Blob { data, mode: 0o644 })?;
    }
    let mut all = copies(home);
    if all.get(name) != Some(&copy) {
        all.insert(name.to_owned(), copy);
        save_copies(home, &all)?;
    }
    Ok(())
}

/// As cópias intactas acompanham o alvo, inclusive o que a pessoa editou à mão.
pub fn refresh_copies(home: &Path, claude: &Path) -> Result<(), Error> {
    if copies(home).is_empty() {
        return Ok(());
    }
    let _lock = lock_copies(home)?;
    for (name, copy) in copies(home) {
        let (dest, target) = (claude.join(&name), claude.join(&copy.target));
        if copy.matches(&dest) && target.is_file() {
            copy_locked(home, &name, &dest, &copy.target, &target)?;
        }
    }
    Ok(())
}

/// `name` virou arquivo próprio: igual ao alvo ou não, deixa de contar como link.
pub fn forget_copy(home: &Path, name: &str) -> Result<(), Error> {
    if copies(home).is_empty() {
        return Ok(());
    }
    let _lock = lock_copies(home)?;
    let mut all = copies(home);
    if all.remove(name).is_some() {
        save_copies(home, &all)?;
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
        refresh_copies(home.path(), &claude).unwrap();
        assert_eq!(std::fs::read(&copy).unwrap(), b"2");
        assert_eq!(points().as_deref(), Some("AGENTS.md"));
        std::fs::write(&copy, "minha").unwrap();
        assert_eq!(points(), None);
        refresh_copies(home.path(), &claude).unwrap();
        assert_eq!(std::fs::read(&copy).unwrap(), b"minha");
    }

    #[test]
    fn a_new_block_in_the_copy_does_not_make_it_a_file_of_its_own() {
        let home = tempfile::tempdir().unwrap();
        let claude = home.path().join(".claude");
        std::fs::create_dir_all(&claude).unwrap();
        let (target, copy) = (claude.join("AGENTS.md"), claude.join("CLAUDE.md"));
        let members = [("AGENTS.md".to_owned(), target.clone()), ("CLAUDE.md".to_owned(), copy.clone())].into();
        let points = || target_of(home.path(), "CLAUDE.md", &copy, &members);
        std::fs::write(&target, format!("regras\n\n{}\n", own("v1"))).unwrap();
        copy_link(home.path(), "CLAUDE.md", &copy, "AGENTS.md", &target).unwrap();
        // A subida do servidor só troca o bloco do `CLAUDE.md`.
        std::fs::write(&copy, format!("regras\n\n{}\n", own("v2"))).unwrap();
        assert_eq!(points().as_deref(), Some("AGENTS.md"));
        std::fs::write(&target, format!("outras\n\n{}\n", own("v1"))).unwrap();
        refresh_copies(home.path(), &claude).unwrap();
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), format!("outras\n\n{}\n", own("v2")));
        assert_eq!(points().as_deref(), Some("AGENTS.md"));
        assert!(leads_to(home.path(), &claude, &copy, &target), "a cópia vale como o link");
        forget_copy(home.path(), "CLAUDE.md").unwrap();
        assert_eq!(points(), None);
        assert!(!leads_to(home.path(), &claude, &copy, &target));
    }
}
