//! Quem espera e quem segura as travas do cargo e da vez de compilar.
use std::fs;
use std::io;
use std::path::Path;

use hangar_core::file_locks::{self, FileId};

/// As do cargo ficam na pasta de cada perfil; o nome mudou entre versões.
const CARGO_LOCKS: [&str; 3] = [".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"];

/// Um cargo usa esta pasta `target`, e outro esperaria por ele.
pub fn compiling(target: &Path) -> io::Result<bool> {
    let entries = match fs::read_dir(target) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        entries => entries?,
    };
    for entry in entries {
        let profile = entry?.path();
        if !profile.is_dir() { continue; }
        for name in CARGO_LOCKS { if file_locks::held(&profile.join(name))? { return Ok(true); } }
    }
    Ok(false)
}

/// O comando `child` está parado à espera da vez da máquina ou da pasta de compilação do cargo. Trava que um teste dele
/// espera não conta.
pub fn waits(child: u32, machine: &Path) -> io::Result<bool> {
    let turn = FileId::of(machine)?;
    Ok(file_locks::all()?.iter().any(|lock| lock.waiting && (Some(lock.file) == turn || process(lock.pid).is_some_and(|(name, _)| name == "cargo")) && descends(lock.pid, child)))
}

/// O nome e o pai. `pid (nome) estado pai …`, e o nome pode ter espaço e parêntese.
pub fn process(pid: u32) -> Option<(String, u32)> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (name, rest) = stat.split_once('(')?.1.rsplit_once(')')?;
    Some((name.to_owned(), rest.split_whitespace().nth(1)?.parse().ok()?))
}

fn descends(pid: u32, from: u32) -> bool {
    std::iter::successors(Some(pid), |pid| process(*pid).map(|(_, parent)| parent).filter(|parent| *parent > 1)).any(|pid| pid == from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_folder_is_busy_only_while_some_cargo_holds_it() {
        let target = tempfile::tempdir().unwrap();
        let target = target.path();
        assert!(!compiling(&target.join("missing")).unwrap());
        fs::create_dir(target.join("debug")).unwrap();
        fs::write(target.join("CACHEDIR.TAG"), "").unwrap();
        let lock = crate::try_lock(&target.join("debug/.cargo-lock")).unwrap().unwrap();
        assert!(compiling(target).unwrap());
        assert!(!waits(std::process::id(), &target.join("debug/.cargo-lock")).unwrap(), "segura, e não espera");
        drop(lock);
        assert!(!compiling(target).unwrap());
    }

    #[test]
    fn a_process_descends_from_itself_and_its_parents_only() {
        let me = std::process::id();
        let parent = process(me).unwrap().1;
        assert!(descends(me, me) && !descends(parent, me));
        assert!(parent <= 1 || descends(me, parent));
    }
}
