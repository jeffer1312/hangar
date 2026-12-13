//! A autorização e a trava de acesso abrangem da resolução ao uso da chave.
//! O servidor chama estas funções dentro de [`crate::settings::with_enabled`].

mod origin;

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

use hangar_core::fs::{atomic_write, read_replaced};

use crate::{Error, fingerprint};

type Bindings = BTreeMap<String, String>;

/// Identifica a pasta ou o projeto Git com uma chave opaca e estável.
///
/// # Errors
///
/// Recusa diretório inválido, Git ilegível, vínculo corrompido ou incompatível.
pub fn resolve(memory_root: &Path, cwd: &Path) -> Result<String, Error> {
    let cwd = directory(cwd)?;
    let local = local_key(&cwd)?;
    let bindings = read_bindings(memory_root)?;
    match (git_root(&cwd)?, bindings.get(&local)) {
        (None, Some(target)) => Ok(target.clone()),
        (None, None) => Ok(local),
        (Some(_), Some(_)) => Err(Error::Conflict),
        (Some(root), None) => git_key(&root, &bindings),
    }
}

/// Vincula uma pasta sem Git à chave atual do alvo. Mudar a origem do alvo
/// depois não dá acesso ao novo projeto.
///
/// # Errors
///
/// Recusa pasta inválida, acervo próprio, troca de destino e vínculos em cadeia.
/// Falha de leitura ou gravação preserva a separação dos projetos.
pub fn bind(memory_root: &Path, cwd: &Path, target: &Path) -> Result<(), Error> {
    let cwd = directory(cwd)?;
    if git_root(&cwd)?.is_some() {
        return Err(Error::Invalid);
    }
    let source = local_key(&cwd)?;
    let target = directory(target)?;
    let mut bindings = read_bindings(memory_root)?;
    if bindings.contains_key(&local_key(&target)?) {
        return Err(Error::Conflict);
    }
    let destination = match git_root(&target)? {
        Some(root) => git_key(&root, &bindings)?,
        None => local_key(&target)?,
    };
    if source == destination
        || bindings.values().any(|key| key == &source)
        || bindings.get(&source).is_some_and(|old| old != &destination)
        || has_archive(memory_root, &source)?
    {
        return Err(Error::Conflict);
    }
    bindings.insert(source, destination);
    write_bindings(memory_root, &bindings)
}

/// Identifica o vínculo explícito mesmo depois que a pasta ganha um repositório Git.
///
/// # Errors
/// Recusa a ausência do vínculo ou uma configuração ilegível.
pub fn bound_target(memory_root: &Path, cwd: &Path) -> Result<String, Error> {
    let source = local_key(&directory(cwd)?)?;
    read_bindings(memory_root)?
        .remove(&source)
        .ok_or(Error::ScopeChanged)
}

/// Remove apenas o vínculo da pasta, sem mover ou excluir o acervo do alvo.
///
/// # Errors
///
/// Recusa pasta inválida, vínculo corrompido ou falha de leitura ou gravação.
pub fn unbind(memory_root: &Path, cwd: &Path) -> Result<(), Error> {
    let source = local_key(&directory(cwd)?)?;
    let mut bindings = read_bindings(memory_root)?;
    if bindings.remove(&source).is_some() {
        write_bindings(memory_root, &bindings)?;
    }
    Ok(())
}

fn directory(path: &Path) -> Result<PathBuf, Error> {
    if !path.is_absolute() || !path.is_dir() {
        return Err(Error::UnknownProject);
    }
    path.canonicalize().map_err(|_| Error::UnknownProject)
}

fn local_key(path: &Path) -> Result<String, Error> {
    let name = path.to_str().ok_or(Error::UnknownProject)?;
    Ok(fingerprint(format!("local:{name}").as_bytes()))
}

// A configuração de outra conta ou do Git que abriu o servidor não define o projeto.
fn git(cwd: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .current_dir(cwd)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        );
    for key in [
        "GIT_CONFIG",
        "GIT_CONFIG_COUNT",
        "GIT_CONFIG_PARAMETERS",
        "GIT_DIR",
        "GIT_COMMON_DIR",
        "GIT_WORK_TREE",
    ] {
        command.env_remove(key);
    }
    command
}

fn git_root(cwd: &Path) -> Result<Option<PathBuf>, Error> {
    for ancestor in cwd.ancestors() {
        let marker = ancestor.join(".git");
        match fs::symlink_metadata(marker) {
            Ok(metadata) if metadata.is_dir() || metadata.is_file() => {}
            Ok(_) => return Err(Error::UnknownProject),
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        let output = git(ancestor)
            .args([
                "rev-parse",
                "--path-format=absolute",
                "--show-toplevel",
                "--git-common-dir",
            ])
            .output()?;
        let text = std::str::from_utf8(&output.stdout).map_err(|_| Error::UnknownProject)?;
        let mut lines = text.lines();
        let top = Path::new(lines.next().ok_or(Error::UnknownProject)?);
        let common = Path::new(lines.next().ok_or(Error::UnknownProject)?);
        // Um marcador inválido não pode fazer o Git subir silenciosamente ao repositório externo.
        if !output.status.success() || lines.next().is_some() || directory(top)? != ancestor {
            return Err(Error::UnknownProject);
        }
        // O diretório comum une worktrees. Submódulos preservam a própria raiz.
        return if common.file_name().is_some_and(|name| name == ".git") {
            directory(common.parent().ok_or(Error::UnknownProject)?).map(Some)
        } else {
            Ok(Some(ancestor.to_owned()))
        };
    }
    Ok(None)
}

fn git_key(root: &Path, bindings: &Bindings) -> Result<String, Error> {
    let local = local_key(root)?;
    if bindings.contains_key(&local) {
        return Err(Error::Conflict);
    }
    match origin::key(root)? {
        Some(key) => Ok(key),
        None => Ok(local),
    }
}

fn read_bindings(memory_root: &Path) -> Result<Bindings, Error> {
    let path = memory_root.join("bindings.json");
    match fs::symlink_metadata(&path) {
        Ok(metadata) if !metadata.is_file() => return Err(Error::Invalid),
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Bindings::new()),
        Err(error) => return Err(error.into()),
        Ok(_) => {}
    }
    let bindings: Bindings =
        serde_json::from_slice(&read_replaced(&path)?).map_err(|_| Error::Invalid)?;
    let valid = |s: &str| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    };
    if bindings
        .iter()
        .any(|(source, target)| !valid(source) || !valid(target) || bindings.contains_key(target))
    {
        return Err(Error::Invalid);
    }
    Ok(bindings)
}

fn write_bindings(memory_root: &Path, bindings: &Bindings) -> Result<(), Error> {
    let data = serde_json::to_vec(bindings).map_err(|_| Error::Invalid)?;
    Ok(atomic_write(&memory_root.join("bindings.json"), &data)?)
}

fn has_archive(memory_root: &Path, key: &str) -> Result<bool, Error> {
    let path = memory_root.join("private").join(key);
    let entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    // Só consultar uma pasta vazia já pode criar a trava e o índice descartável.
    for entry in entries {
        let entry = entry?;
        if !entry.file_type()?.is_file()
            || !matches!(
                entry.file_name().to_str(),
                Some(
                    "store.lock"
                        | "index.sqlite3"
                        | "index.sqlite3-journal"
                        | "index.sqlite3-wal"
                        | "index.sqlite3-shm"
                )
            )
        {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests;
