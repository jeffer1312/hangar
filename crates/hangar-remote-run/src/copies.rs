//! As cópias de projeto na executora: uma por repositório, de um comando por vez, com o que já foi compilado.
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use hangar_core::project::ProjectId;
use hangar_machine_move::git_copy::Leftovers;

/// Livre no disco para aceitar um comando, e abaixo do qual o que está rodando para.
pub const DISK_TO_START: u64 = 15 * 1024 * 1024 * 1024;
pub const DISK_TO_GO_ON: u64 = 5 * 1024 * 1024 * 1024;
const BUILD: Leftovers = Leftovers::Only(&["target"]);
/// Cópia parada há mais que isto sai.
const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);

/// A cópia reservada; a trava sai com ela, mesmo que o processo morra.
pub struct Copy {
    pub folder: PathBuf,
    /// Quem a usou por último.
    owner: PathBuf,
    /// O escopo do último comando: ele pode durar uns segundos a mais que o supervisor que caiu.
    unit: PathBuf,
    _lock: File,
}

fn base(home: &Path) -> PathBuf { crate::base_dir(home).join("copies") }

/// O nome da pasta: o do repositório e um resumo do endereço, para dois `app` não dividirem a mesma.
fn name_of(origin: &str) -> String {
    let id = ProjectId::from_origin(origin).map_or_else(|| origin.to_owned(), |project| project.0);
    let last: String = id.rsplit('/').next().unwrap_or_default().chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).take(60).collect();
    format!("{last}-{}", &hangar_core::ids::sha256_hex(id.as_bytes())[..8])
}

/// A cópia do projeto, se ninguém a usa.
pub fn take(home: &Path, origin: &str) -> io::Result<Option<Copy>> { take_named(&base(home), &name_of(origin)) }

fn take_named(base: &Path, name: &str) -> io::Result<Option<Copy>> {
    let notes = base.join(".notes");
    fs::create_dir_all(&notes)?;
    let lock = crate::try_lock(&notes.join(format!("{name}.lock")))?;
    Ok(lock.map(|lock| Copy { folder: base.join(name), owner: notes.join(format!("{name}.owner")), unit: notes.join(format!("{name}.unit")), _lock: lock }))
}

impl Copy {
    /// O que fica na cópia quando `owner` (máquina e checkout) a recebe. De outro, sai tudo menos o compilado: um arquivo
    /// gerado lá faria passar o que aqui falharia.
    pub fn leftovers(&self, owner: &str) -> Leftovers {
        match fs::read_to_string(&self.owner) {
            Ok(last) if last == owner => Leftovers::Ignored,
            _ => BUILD,
        }
    }

    /// Anota o escopo do comando de agora e devolve o do anterior.
    pub fn swap_unit(&self, unit: &str) -> io::Result<Option<String>> {
        let last = fs::read_to_string(&self.unit).ok();
        fs::write(&self.unit, unit)?;
        Ok(last)
    }

    /// Antes de mexer nos arquivos: se cair no meio, a próxima troca limpa os ignorados.
    pub fn hand_over(&self) -> io::Result<()> {
        match fs::remove_file(&self.owner) { Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()), other => other }
    }

    pub fn belongs_to(&self, owner: &str) -> io::Result<()> { fs::write(&self.owner, owner) }
}

/// Apaga as cópias livres paradas há mais de uma semana, ou todas as livres (`all`) quando falta disco.
pub fn sweep(home: &Path, now: SystemTime, all: bool) { sweep_in(&base(home), now, all) }

fn sweep_in(base: &Path, now: SystemTime, all: bool) {
    for entry in fs::read_dir(base).into_iter().flatten().flatten() {
        let Ok(name) = entry.file_name().into_string() else { continue };
        if name.starts_with('.') || !entry.file_type().is_ok_and(|kind| kind.is_dir()) { continue; }
        let Ok(Some(copy)) = take_named(base, &name) else { continue };
        let used = fs::metadata(&copy.owner).or_else(|_| fs::metadata(&copy.folder)).and_then(|meta| meta.modified());
        let idle = used.is_ok_and(|at| now.duration_since(at).is_ok_and(|age| age > KEEP));
        if (all || idle) && hangar_core::fs::remove_tree(&copy.folder).is_ok() { let _ = copy.hand_over(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_command_at_a_time_and_the_next_checkout_does_not_inherit_ignored_files() {
        let home = tempfile::tempdir().unwrap();
        let first = take(home.path(), "https://example.com/a/app.git").unwrap().unwrap();
        // O mesmo repositório por ssh é a mesma cópia; outro com o mesmo nome, não.
        assert!(take(home.path(), "git@example.com:a/app.git").unwrap().is_none());
        assert!(take(home.path(), "https://example.com/b/app.git").unwrap().is_some());
        assert_eq!(first.leftovers("/h/app"), BUILD);
        first.belongs_to("/h/app").unwrap();
        assert_eq!(first.leftovers("/h/app"), Leftovers::Ignored);
        assert_eq!(first.leftovers("/h/app-2"), BUILD);
        assert_eq!(first.swap_unit("um").unwrap(), None);
        assert_eq!(first.swap_unit("dois").unwrap().as_deref(), Some("um"));
        first.hand_over().unwrap();
        assert_eq!(first.leftovers("/h/app"), BUILD);
        drop(first);
        assert!(take(home.path(), "git@example.com:a/app.git").unwrap().is_some());
    }

    #[test]
    fn cleaning_spares_the_copy_in_use() {
        let dir = tempfile::tempdir().unwrap();
        let used = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        for name in ["old", "busy", "recent"] {
            let copy = take_named(dir.path(), name).unwrap().unwrap();
            fs::create_dir_all(&copy.folder).unwrap();
            copy.belongs_to("/h").unwrap();
            let at = if name == "recent" { used + KEEP } else { used };
            File::options().write(true).open(&copy.owner).unwrap().set_modified(at).unwrap();
        }
        let busy = take_named(dir.path(), "busy").unwrap().unwrap();
        let now = used + KEEP + Duration::from_secs(1);
        sweep_in(dir.path(), now, false);
        assert!(!dir.path().join("old").exists() && dir.path().join("recent").exists() && busy.folder.exists());
        sweep_in(dir.path(), now, true);
        assert!(!dir.path().join("recent").exists() && busy.folder.exists());
    }
}
