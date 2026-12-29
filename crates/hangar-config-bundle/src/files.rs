//! Substituição com backup e desfazer; falha de rename nunca vira cópia parcial no mesmo disco.
use super::{
    bundle::{Blob, Error, sha256},
    paths::{HEAVY_DIRS, Roots},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    path::{Component, Path, PathBuf},
};

pub use hangar_core::fs::chmod;

pub fn mode(path: &Path) -> std::io::Result<u32> {
    if cfg!(unix) { hangar_core::fs::file_mode(path) } else { Ok(0o644) }
}
pub fn write_file(path: &Path, blob: &Blob) -> Result<(), Error> {
    let parent = path
        .parent()
        .ok_or_else(|| Error::invalid("arquivo sem pasta"))?;
    std::fs::create_dir_all(parent)?;
    let mut file = tempfile::Builder::new()
        .prefix(".hangar-config-")
        .tempfile_in(parent)?;
    file.write_all(&blob.data)?;
    file.as_file().sync_all()?;
    chmod(file.path(), blob.mode & 0o777)?;
    hangar_core::fs::replace(file.path(), path)?;
    Ok(())
}
/// Onde a cópia de `path` fica dentro de `backups`.
pub fn backup_path(path: &Path, roots: &Roots, backups: &Path) -> std::io::Result<PathBuf> {
    let absolute = hangar_core::fs::without_verbatim(std::path::absolute(path)?);
    // Sem prefixo de disco nem raiz: com eles, o `join` sairia da pasta de backup.
    let rel = absolute
        .strip_prefix(&roots.home)
        .map(Path::to_path_buf)
        .unwrap_or_else(|_| absolute.components().filter(|part| matches!(part, Component::Normal(_))).collect());
    Ok(backups.join("files").join(rel))
}
pub fn backup_target(path: &Path, roots: &Roots, backups: &Path) -> Result<PathBuf, Error> {
    #[cfg(test)]
    publication_race(path);
    let target = backup_path(path, roots, backups)?;
    std::fs::create_dir_all(target.parent().unwrap())?;
    chmod(backups, 0o700)?;
    Ok(target)
}
fn copy_tree(src: &Path, dst: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(src)?;
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(src)?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, dst)?;
        #[cfg(windows)]
        if src.is_dir() {
            std::os::windows::fs::symlink_dir(target, dst)?;
        } else {
            std::os::windows::fs::symlink_file(target, dst)?;
        }
    } else if meta.is_dir() {
        std::fs::create_dir(dst)?;
        for entry in std::fs::read_dir(src)? {
            let e = entry?;
            copy_tree(&e.path(), &dst.join(e.file_name()))?;
        }
        std::fs::set_permissions(dst, meta.permissions())?;
    } else {
        std::fs::copy(src, dst)?;
    }
    Ok(())
}
pub fn move_path(src: &Path, dst: &Path) -> Result<(), Error> {
    match rename(src, dst) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {
            let fresh = dst.symlink_metadata().is_err();
            if let Err(error) = copy_tree(src, dst) {
                // A cópia pela metade ocuparia o lugar de quem ainda vai voltar para lá.
                if fresh {
                    let _ = hangar_core::fs::remove_tree(dst);
                }
                return Err(error.into());
            }
            hangar_core::fs::remove_tree(src)?;
            Ok(())
        }
        Err(e) => Err(e.into()),
    }
}
fn rename(src: &Path, dst: &Path) -> std::io::Result<()> {
    #[cfg(all(test, unix))]
    if OTHER_DISK.with(|disk| disk.borrow().as_ref().is_some_and(|disk| src.starts_with(disk) != dst.starts_with(disk))) {
        return Err(std::io::ErrorKind::CrossesDevices.into());
    }
    std::fs::rename(src, dst)
}
/// Um arquivo vazio vai de uma pasta à outra: só a troca de nome diz, em todo sistema, se elas estão no mesmo disco.
fn same_disk(from: &Path, to: &Path) -> std::io::Result<bool> {
    let probe = tempfile::Builder::new().prefix(".hangar-config-").tempfile_in(from)?.into_temp_path();
    match rename(&probe, &to.join("disco")) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => Ok(false),
        Err(e) => Err(e),
    }
}
fn current(path: &Path) -> Result<Option<BTreeMap<String, (Vec<u8>, u32)>>, Error> {
    if !path.exists() {
        return Ok(None);
    }
    let mut found = BTreeMap::new();
    if path.is_file() {
        found.insert(String::new(), (std::fs::read(path)?, mode(path)?));
        return Ok(Some(found));
    }
    let mut pending = vec![path.to_owned()];
    let mut seen = BTreeSet::new();
    while let Some(dir) = pending.pop() {
        if !seen.insert(dir.canonicalize()?) {
            continue;
        }
        for entry in std::fs::read_dir(&dir)? {
            let p = entry?.path();
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            if p.is_dir() {
                if !HEAVY_DIRS.contains(&name.as_ref()) {
                    pending.push(p);
                }
            } else if p.is_file() && !name.starts_with(".hangar") {
                found.insert(
                    p.strip_prefix(path)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/"),
                    (std::fs::read(&p)?, mode(&p)?),
                );
            }
        }
    }
    Ok(Some(found))
}
/// `own_file`: a origem tem um arquivo próprio, e o link daqui sai mesmo levando ao mesmo conteúdo.
pub fn write_entry(
    dest: &Path,
    kind: &str,
    files: &BTreeMap<String, Blob>,
    own_file: bool,
    roots: &Roots,
    backups: &Path,
) -> Result<(bool, Option<PathBuf>), Error> {
    if !(own_file && dest.is_symlink())
        && let Some(current) = current(dest)?
    {
        if current.len() == files.len()
            && files.iter().all(|(rel, b)| {
                current.get(rel).is_some_and(|(bytes, permissions)| {
                    bytes == &b.data && (cfg!(windows) || *permissions == (b.mode & 0o777))
                })
            })
        {
            return Ok((false, None));
        }
    }
    let parent = dest
        .parent()
        .ok_or_else(|| Error::invalid("entrada sem pasta"))?;
    std::fs::create_dir_all(parent)?;
    let staging = if kind != "file" {
        let dir = tempfile::Builder::new()
            .prefix(".hangar-config-")
            .tempdir_in(parent)?;
        for (rel, blob) in files {
            write_file(&dir.path().join(rel), blob)?;
        }
        Some(dir)
    } else {
        None
    };
    let link = if dest.is_symlink() {
        Some(std::fs::read_link(dest)?)
    } else {
        None
    };
    let mut done = Vec::<(PathBuf, PathBuf)>::new();
    let mut move_one = |from: &Path, to: PathBuf| -> Result<(), Error> {
        move_path(from, &to)?;
        done.push((to, from.to_owned()));
        Ok(())
    };
    let outcome = (|| -> Result<(), Error> {
        if kind == "file" {
            if link.is_some() || dest.is_dir() {
                move_one(dest, backup_target(dest, roots, backups)?)?;
            } else if dest.exists() {
                std::fs::copy(dest, backup_target(dest, roots, backups)?)?;
            }
            write_file(
                dest,
                files
                    .get("")
                    .ok_or_else(|| Error::invalid("entrada sem conteúdo"))?,
            )?;
        } else {
            let staging = staging.as_ref().unwrap().path();
            if link.is_none() && dest.is_dir() {
                let mut heavy = HEAVY_DIRS;
                heavy.sort();
                for name in heavy {
                    let old = dest.join(name);
                    if old.is_dir() && !old.is_symlink() {
                        move_one(&old, staging.join(name))?;
                    }
                }
            }
            if link.is_some() || dest.exists() {
                move_one(dest, backup_target(dest, roots, backups)?)?;
            }
            move_path(staging, dest)?;
        }
        Ok(())
    })();
    match outcome {
        Ok(()) => Ok((true, link)),
        Err(error) => Err(rolled_back(done, error)),
    }
}
const ROLLBACK_FAILED: &str = "config_sync_rollback_failed";

/// A gravação parou no meio: o que já saiu do lugar volta, do último movimento ao primeiro.
fn rolled_back(done: Vec<(PathBuf, PathBuf)>, error: Error) -> Error {
    for (now, back) in done.into_iter().rev() {
        if let Err(rollback) = move_path(&now, &back) {
            return Error::new(
                ROLLBACK_FAILED,
                format!("{error}; restauração falhou: {rollback}"),
                json!({}),
            );
        }
    }
    error
}

/// Tira a entrada do lugar e a guarda no backup.
pub fn remove_entry(dest: &Path, roots: &Roots, backups: &Path) -> Result<(), Error> {
    move_path(dest, &backup_target(dest, roots, backups)?)
}

/// Devolve ao lugar o que a gravação tinha posto no backup, inteiro. O que está lá agora vai para `backups`, menos as pastas
/// que a cópia de antes deixou para trás ao sair (`.git`, dependências).
pub fn put_back(at: &Path, from: &Path, roots: &Roots, backups: &Path) -> Result<(), Error> {
    let folder = |path: &Path| path.is_dir() && !path.is_symlink();
    let (Some(parent), Some(stored)) = (at.parent(), from.parent()) else { return Err(Error::invalid("entrada sem pasta")) };
    std::fs::create_dir_all(parent)?;
    let staging = tempfile::Builder::new().prefix(".hangar-config-").tempdir_in(parent)?;
    let ready = staging.path().join("volta");
    let same = same_disk(stored, staging.path())?;
    let mut done = Vec::new();
    let mut move_one = |now: PathBuf, to: PathBuf| -> Result<(), Error> {
        move_path(&now, &to)?;
        done.push((to, now));
        Ok(())
    };
    let outcome = (|| -> Result<(), Error> {
        if folder(at) && folder(from) {
            for name in HEAVY_DIRS {
                let (now, back) = (at.join(name), from.join(name));
                if now.symlink_metadata().is_ok() && back.symlink_metadata().is_err() {
                    move_one(now, back)?;
                }
            }
        }
        // Noutro disco, a cópia fica pronta ao lado de `at` antes de o que está lá sair. As pastas de cima já estão no
        // backup: numa queda, a retomada as acha ali.
        if !same { copy_tree(from, &ready)?; }
        if at.symlink_metadata().is_ok() {
            move_one(at.to_owned(), backup_target(at, roots, backups)?)?;
        }
        move_path(if same { from } else { &ready }, at)
    })();
    let Err(error) = outcome else { return Ok(()) };
    let error = rolled_back(done, error);
    // O que não voltou ao lugar pode estar só ali.
    if error.code == ROLLBACK_FAILED {
        let _ = staging.keep();
    }
    Err(error)
}

fn optional_read(path: &Path) -> Result<Option<Vec<u8>>, Error> {
    match hangar_core::fs::read_replaced(path) {
        Ok(raw) => Ok(Some(raw)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !path.is_symlink() => Ok(None),
        Err(e) => Err(e.into()),
    }
}
pub fn json_backup(path: &Path, raw: &[u8], backups: &Path) -> Result<(), Error> {
    std::fs::create_dir_all(backups)?;
    chmod(backups, 0o700)?;
    let name = format!(
        "{}.json",
        sha256(std::path::absolute(path)?.to_string_lossy().as_bytes())
    );
    let dst = backups.join(name);
    let mut options = std::fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = match options.open(dst) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    let link = if path.is_symlink() {
        Some(std::fs::read_link(path)?.to_string_lossy().into_owned())
    } else {
        None
    };
    let data = json!({"path":path.to_string_lossy(),"conteudo_hex":raw.iter().map(|b|format!("{b:02x}")).collect::<String>(),"symlink":link});
    file.write_all(format!("{}\n", serde_json::to_string_pretty(&data).unwrap()).as_bytes())?;
    Ok(())
}
pub fn edit_json(
    path: &Path,
    backups: &Path,
    mut change: impl FnMut(&mut Value) -> Result<(), Error>,
) -> Result<bool, Error> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // A trava coordena os escritores participantes; rename não é CAS contra editores externos.
    let _guard = hangar_core::config_lock::lock_config(path)
        .map_err(|message| Error::new("config_sync_changed", message, json!({})))?;
    for _ in 0..3 {
        let link = std::fs::read_link(path).ok();
        let raw = optional_read(path)?;
        let mut current = match &raw {
            Some(raw) if !raw.is_empty() => serde_json::from_slice(raw)
                .map_err(|e| Error::new("config_sync_invalid_json", e.to_string(), json!({})))?,
            _ => json!({}),
        };
        if !current.is_object() {
            return Err(Error::new(
                "config_sync_invalid_json",
                format!(
                    "{} não é um objeto JSON",
                    path.file_name().unwrap_or_default().to_string_lossy()
                ),
                json!({"file":path.file_name().unwrap_or_default().to_string_lossy()}),
            ));
        }
        let previous = current.clone();
        change(&mut current)?;
        if raw.is_some() && current == previous {
            chmod(path, 0o600)?;
            return Ok(false);
        }
        let data = format!("{}\n", serde_json::to_string_pretty(&current).unwrap()).into_bytes();
        let parent = path
            .parent()
            .ok_or_else(|| Error::invalid("arquivo sem pasta"))?;
        std::fs::create_dir_all(parent)?;
        let mut file = tempfile::Builder::new()
            .prefix(".hangar-config-")
            .tempfile_in(parent)?;
        file.write_all(&data)?;
        file.as_file().sync_all()?;
        chmod(file.path(), 0o600)?;
        if optional_read(path)? != raw {
            continue;
        }
        if let Some(raw) = &raw {
            json_backup(path, raw, &backups.join("json"))?;
        }
        if optional_read(path)? != raw {
            continue;
        }
        let file = file.into_temp_path();
        replace_checked(&file, path, raw.as_deref(), link.as_deref())?;
        return Ok(true);
    }
    Err(Error::new(
        "config_sync_changed",
        format!(
            "Arquivo continua mudando: {}; tentar novamente",
            path.file_name().unwrap_or_default().to_string_lossy()
        ),
        json!({}),
    ))
}

// O arquivo deslocado é retido se um escritor externo mudar o destino na janela final.
fn replace_checked(
    source: &Path,
    target: &Path,
    expected: Option<&[u8]>,
    link: Option<&Path>,
) -> Result<(), Error> {
    #[cfg(test)]
    publication_race(target);
    hangar_core::fs_replace::replace(source, target, expected, link).map_err(|error| {
        match error {
            hangar_core::fs_replace::Error::Io(error) => error.into(),
            error => Error::new("config_sync_changed", error.to_string(), json!({})),
        }
    })
}
/// O que uma prova faz entre a conferência do arquivo e a troca dele.
#[cfg(test)]
fn publication_race(target: &Path) {
    PUBLICATION_RACE.with(|race| {
        let callback = {
            let mut race = race.borrow_mut();
            if race.as_ref().is_some_and(|(path, _)| path == target) {
                race.take().map(|(_, callback)| callback)
            } else {
                None
            }
        };
        if let Some(callback) = callback {
            callback();
        }
    });
}
#[cfg(test)]
thread_local! {
    static PUBLICATION_RACE: std::cell::RefCell<Option<(PathBuf, Box<dyn FnOnce()>)>> = const {std::cell::RefCell::new(None)};
}
#[cfg(all(test, unix))]
thread_local! {
    static OTHER_DISK: std::cell::RefCell<Option<PathBuf>> = const {std::cell::RefCell::new(None)};
}
/// Durante `action`, a pasta `disk` está noutro disco.
#[cfg(all(test, unix))]
pub(super) fn with_other_disk<R>(disk: &Path, action: impl FnOnce() -> R) -> R {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            OTHER_DISK.with(|disk| disk.borrow_mut().take());
        }
    }
    OTHER_DISK.with(|other| *other.borrow_mut() = Some(disk.to_owned()));
    let _reset = Reset;
    action()
}
#[cfg(test)]
pub(super) fn with_publication_race<R>(
    path: &Path,
    callback: impl FnOnce() + 'static,
    action: impl FnOnce() -> R,
) -> R {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            PUBLICATION_RACE.with(|race| {
                race.borrow_mut().take();
            });
        }
    }
    PUBLICATION_RACE.with(|race| {
        assert!(race.borrow().is_none());
        *race.borrow_mut() = Some((path.to_owned(), Box::new(callback)));
    });
    let _reset = Reset;
    action()
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    #[test]
    fn the_backup_of_a_verbatim_path_or_of_another_drive_stays_in_the_backup_folder() {
        let home = tempfile::tempdir().unwrap();
        let text = home.path().display().to_string();
        let roots = Roots { home: text.clone(), claude: text.clone(), codex: text.clone(), hangar: text.clone() };
        let backups = home.path().join("backups");
        let target = |path: &str| backup_target(Path::new(path), &roots, &backups).unwrap();
        assert_eq!(target(&format!(r"\\?\{text}\notas\a.md")), backups.join(r"files\notas\a.md"));
        assert_eq!(target(r"Z:\notas\a.md"), backups.join(r"files\notas\a.md"));
    }
}
