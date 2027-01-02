//! As cópias de projeto na executora: uma por repositório, de um comando por vez, com o que já foi compilado.
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use hangar_core::project::ProjectId;

/// Livre no disco para aceitar um comando, e abaixo do qual o que está rodando para.
pub const DISK_TO_START: u64 = 15 * 1024 * 1024 * 1024;
pub const DISK_TO_GO_ON: u64 = 5 * 1024 * 1024 * 1024;
/// Cópia parada há mais que isto sai.
const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);

/// A cópia reservada; a trava sai com ela, mesmo que o processo morra.
pub struct Copy {
    pub folder: PathBuf,
    /// O escopo do último comando: ele pode durar uns segundos a mais que o supervisor que caiu. A data é a do último uso.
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
    Ok(lock.map(|lock| Copy { folder: base.join(name), unit: notes.join(format!("{name}.unit")), _lock: lock }))
}

impl Copy {
    /// Anota o escopo do comando de agora e devolve o do anterior.
    pub fn swap_unit(&self, unit: &str) -> io::Result<Option<String>> {
        let last = fs::read_to_string(&self.unit).ok();
        fs::write(&self.unit, unit)?;
        Ok(last)
    }
}

/// Apaga as cópias livres paradas há mais de uma semana, ou todas as livres (`all`) quando falta disco.
pub fn sweep(home: &Path, now: SystemTime, all: bool) { sweep_in(&base(home), now, all) }

fn sweep_in(base: &Path, now: SystemTime, all: bool) {
    for entry in fs::read_dir(base).into_iter().flatten().flatten() {
        let Ok(name) = entry.file_name().into_string() else { continue };
        if name.starts_with('.') || !entry.file_type().is_ok_and(|kind| kind.is_dir()) { continue; }
        let Ok(Some(copy)) = take_named(base, &name) else { continue };
        let used = fs::metadata(&copy.unit).or_else(|_| fs::metadata(&copy.folder)).and_then(|meta| meta.modified());
        let idle = used.is_ok_and(|at| now.duration_since(at).is_ok_and(|age| age > KEEP));
        if all || idle { let _ = hangar_core::fs::remove_tree(&copy.folder); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_command_at_a_time_and_the_last_one_is_known() {
        let home = tempfile::tempdir().unwrap();
        let first = take(home.path(), "https://example.com/a/app.git").unwrap().unwrap();
        // O mesmo repositório por ssh é a mesma cópia; outro com o mesmo nome, não.
        assert!(take(home.path(), "git@example.com:a/app.git").unwrap().is_none());
        assert!(take(home.path(), "https://example.com/b/app.git").unwrap().is_some());
        assert_eq!(first.swap_unit("um").unwrap(), None);
        assert_eq!(first.swap_unit("dois").unwrap().as_deref(), Some("um"));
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
            copy.swap_unit("um").unwrap();
            let at = if name == "recent" { used + KEEP } else { used };
            File::options().write(true).open(&copy.unit).unwrap().set_modified(at).unwrap();
        }
        let busy = take_named(dir.path(), "busy").unwrap().unwrap();
        let now = used + KEEP + Duration::from_secs(1);
        sweep_in(dir.path(), now, false);
        assert!(!dir.path().join("old").exists() && dir.path().join("recent").exists() && busy.folder.exists());
        sweep_in(dir.path(), now, true);
        assert!(!dir.path().join("recent").exists() && busy.folder.exists());
    }
}
