//! Repositório Git local do bundle OKF. Mantém histórico de revisões, exclusões e desfazimentos
//! sem duplicar arquivos Markdown fora do bundle.

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::process::Command;

use chrono::Utc;
use hangar_core::fs::atomic_write;
use serde::{Deserialize, Serialize};

use super::{Note, Store, okf, reject_symlink, valid_id};
use crate::Error;

const MAX_BLOB_BYTES: usize = 128 * 1024;
const PENDING: &str = "git.pending";
const GITIGNORE: &str = "\
store.lock
git.pending
index.sqlite3
index.sqlite3-journal
index.sqlite3-wal
index.sqlite3-shm
vectors.sqlite3
vectors.sqlite3-journal
vectors.sqlite3-wal
vectors.sqlite3-shm
replica.json
replica.pending
replica.dirty
import-*.json
*.tmp*
";

#[derive(Deserialize, Serialize)]
enum PendingOp {
    Write { note: Note, is_create: bool },
    Delete { id: String, expected_revision: u64 },
    Undo { id: String, revision: u64 },
}

/// Conclui uma operação interrompida entre a gravação do working tree e a atualização da ref Git.
pub(crate) fn recover(store: &Store) -> Result<(), Error> {
    let path = store.root.join(PENDING);
    reject_symlink(&path)?;
    if !path.try_exists()? {
        return Ok(());
    }
    let pending: PendingOp =
        serde_json::from_slice(&fs::read(&path)?).map_err(|_| Error::Unavailable)?;
    match &pending {
        PendingOp::Write { note, .. } => {
            clear_stale_git_locks(
                &store.root,
                &format!("refs/hangar/notes/{}/rev/{}", note.id, note.revision),
            )?;
        }
        PendingOp::Delete { id, .. } => {
            clear_stale_git_locks(&store.root, &format!("refs/hangar/notes/{id}/deleted"))?;
        }
        PendingOp::Undo { id, revision } => {
            clear_stale_git_locks(
                &store.root,
                &format!("refs/hangar/notes/{id}/undone/{revision}"),
            )?;
        }
    }
    match pending {
        PendingOp::Write { note, is_create } => {
            let index_md = store.build_index(Some(&note), None)?;
            apply_write(&store.root, &note, is_create, &index_md)?;
        }
        PendingOp::Delete {
            id,
            expected_revision,
        } => {
            let index_md = store.build_index(None, Some(&id))?;
            apply_delete(&store.root, &id, expected_revision, &index_md)?;
        }
        PendingOp::Undo { id, revision } => {
            let index_md = store.build_index(None, Some(&id))?;
            apply_undo(&store.root, &id, revision, &index_md)?;
        }
    }
    fs::remove_file(&path)?;
    Ok(())
}

/// Publica uma revisão de nota no bundle OKF e grava o commit + ref de revisão no Git local.
pub(crate) fn commit_write(
    root: &Path,
    note: &Note,
    is_create: bool,
    index_md: &str,
) -> Result<(), Error> {
    write_pending(
        root,
        &PendingOp::Write {
            note: note.clone(),
            is_create,
        },
    )?;
    apply_write(root, note, is_create, index_md)?;
    clear_pending(root)
}

/// Remove a nota do working tree e registra a exclusão permanente no Git local.
pub(crate) fn commit_delete(
    root: &Path,
    id: &str,
    expected_revision: u64,
    index_md: &str,
) -> Result<(), Error> {
    write_pending(
        root,
        &PendingOp::Delete {
            id: id.to_owned(),
            expected_revision,
        },
    )?;
    apply_delete(root, id, expected_revision, index_md)?;
    clear_pending(root)
}

/// Oculta uma revisão importada do working tree sem apagar o histórico no Git local.
pub(crate) fn commit_undo(
    root: &Path,
    id: &str,
    revision: u64,
    index_md: &str,
) -> Result<(), Error> {
    write_pending(
        root,
        &PendingOp::Undo {
            id: id.to_owned(),
            revision,
        },
    )?;
    apply_undo(root, id, revision, index_md)?;
    clear_pending(root)
}

pub(crate) fn deleted(root: &Path, id: &str) -> Result<bool, Error> {
    Ok(read_ref(root, &format!("refs/hangar/notes/{id}/deleted"))?.is_some())
}

pub(crate) fn deleted_revision(root: &Path, id: &str) -> Result<Option<u64>, Error> {
    let Some(sha) = read_ref(root, &format!("refs/hangar/notes/{id}/deleted"))? else {
        return Ok(None);
    };
    let subject = run_str(root, &["show", "-s", "--format=%s", &sha])?;
    let prefix = format!("memory(delete): {id} r");
    let rev = subject
        .trim()
        .strip_prefix(&prefix)
        .and_then(|s| s.parse::<u64>().ok())
        .ok_or(Error::Unavailable)?;
    Ok(Some(rev))
}

pub(crate) fn import_undone(root: &Path, id: &str, revision: u64) -> Result<bool, Error> {
    Ok(read_ref(root, &format!("refs/hangar/notes/{id}/undone/{revision}"))?.is_some())
}

pub(crate) fn has_revision(root: &Path, id: &str, revision: u64) -> Result<bool, Error> {
    Ok(read_ref(root, &format!("refs/hangar/notes/{id}/rev/{revision}"))?.is_some())
}

/// Revisões gravadas no Git para um ID, da mais recente para a mais antiga.
pub(crate) fn revisions(root: &Path, id: &str) -> Result<Vec<u64>, Error> {
    if !git_dir_exists(root)? {
        return Ok(Vec::new());
    }
    let mut versions = BTreeSet::new();
    let loose_dir = root.join(format!(".git/refs/hangar/notes/{id}/rev"));
    reject_symlink(&loose_dir)?;
    match fs::read_dir(&loose_dir) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry?;
                let name = entry.file_name();
                let Some(text) = name.to_str() else {
                    return Err(Error::Unavailable);
                };
                // Ignora travas temporárias deixadas por uma transação Git interrompida.
                if text.ends_with(".lock") {
                    continue;
                }
                let rev = text
                    .parse::<u64>()
                    .ok()
                    .filter(|&r| r > 0)
                    .ok_or(Error::Unavailable)?;
                versions.insert(rev);
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(err.into()),
    }
    if packed_refs_exists(root)? {
        let prefix = format!("refs/hangar/notes/{id}/rev/");
        let out = run_str(root, &["for-each-ref", "--format=%(refname)", &prefix])?;
        for line in out.lines() {
            if let Some(rev) = line
                .strip_prefix(&prefix)
                .and_then(|s| s.parse::<u64>().ok())
                .filter(|&r| r > 0)
            {
                versions.insert(rev);
            }
        }
    }
    Ok(versions.into_iter().rev().collect())
}

/// Todos os IDs conhecidos pelo histórico Git (incluindo notas deletadas ou desfeitas).
pub(crate) fn tracked_ids(root: &Path) -> Result<Vec<String>, Error> {
    if !git_dir_exists(root)? {
        return Ok(Vec::new());
    }
    let mut ids = BTreeSet::new();
    let loose_dir = root.join(".git/refs/hangar/notes");
    reject_symlink(&loose_dir)?;
    match fs::read_dir(&loose_dir) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry?;
                if let Some(id) = entry.file_name().to_str()
                    && valid_id(id)
                {
                    ids.insert(id.to_owned());
                }
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(err.into()),
    }
    if packed_refs_exists(root)? {
        let prefix = "refs/hangar/notes/";
        let out = run_str(root, &["for-each-ref", "--format=%(refname)", prefix])?;
        for line in out.lines() {
            if let Some(rest) = line.strip_prefix(prefix)
                && let Some((id, _)) = rest.split_once('/')
                && valid_id(id)
            {
                ids.insert(id.to_owned());
            }
        }
    }
    Ok(ids.into_iter().collect())
}

/// Lê o conteúdo exato do arquivo `<id>.md` gravado na revisão informada no Git local.
pub(crate) fn read_blob(root: &Path, id: &str, revision: u64) -> Result<String, Error> {
    let sha = read_ref(root, &format!("refs/hangar/notes/{id}/rev/{revision}"))?
        .ok_or(Error::NotFound)?;
    let spec = format!("{sha}:{id}.md");
    let bytes = run(root, &["show", &spec])?;
    if bytes.len() > MAX_BLOB_BYTES {
        return Err(Error::Unavailable);
    }
    String::from_utf8(bytes).map_err(|_| Error::Unavailable)
}

fn apply_write(root: &Path, note: &Note, is_create: bool, index_md: &str) -> Result<(), Error> {
    ensure_repo(root)?;
    let file_name = format!("{}.md", note.id);
    let path = root.join(&file_name);
    reject_symlink(&path)?;
    let markdown = okf::render_note(note)?;
    atomic_write(&path, markdown.as_bytes())?;
    write_index(root, index_md)?;
    let verb = if is_create { "Creation" } else { "Update" };
    let detail = if is_create {
        format!("Created {}.", okf::log_link(note))
    } else {
        format!("Updated {} (rev {}).", okf::log_link(note), note.revision)
    };
    write_log(root, verb, &detail)?;
    run(
        root,
        &["add", "--", ".gitignore", "index.md", "log.md", &file_name],
    )?;
    let message = format!("memory(write): {} r{}", note.id, note.revision);
    run(
        root,
        &["commit", "--no-verify", "--allow-empty", "-m", &message],
    )?;
    let refname = format!("refs/hangar/notes/{}/rev/{}", note.id, note.revision);
    run(root, &["update-ref", &refname, "HEAD"])?;
    Ok(())
}

fn apply_delete(
    root: &Path,
    id: &str,
    expected_revision: u64,
    index_md: &str,
) -> Result<(), Error> {
    ensure_repo(root)?;
    let file_name = format!("{id}.md");
    let path = root.join(&file_name);
    reject_symlink(&path)?;
    run(root, &["rm", "-f", "--ignore-unmatch", "--", &file_name])?;
    if path.try_exists()? {
        fs::remove_file(&path)?;
    }
    write_index(root, index_md)?;
    write_log(root, "Deletion", &format!("Removed `{id}`."))?;
    run(root, &["add", "--", ".gitignore", "index.md", "log.md"])?;
    let message = format!("memory(delete): {id} r{expected_revision}");
    run(
        root,
        &["commit", "--no-verify", "--allow-empty", "-m", &message],
    )?;
    let refname = format!("refs/hangar/notes/{id}/deleted");
    run(root, &["update-ref", &refname, "HEAD"])?;
    Ok(())
}

fn apply_undo(root: &Path, id: &str, revision: u64, index_md: &str) -> Result<(), Error> {
    ensure_repo(root)?;
    let file_name = format!("{id}.md");
    let path = root.join(&file_name);
    reject_symlink(&path)?;
    run(root, &["rm", "-f", "--ignore-unmatch", "--", &file_name])?;
    if path.try_exists()? {
        fs::remove_file(&path)?;
    }
    write_index(root, index_md)?;
    write_log(
        root,
        "Undo",
        &format!("Reverted import of `{id}` (rev {revision})."),
    )?;
    run(root, &["add", "--", ".gitignore", "index.md", "log.md"])?;
    let message = format!("memory(undo): {id} r{revision}");
    run(
        root,
        &["commit", "--no-verify", "--allow-empty", "-m", &message],
    )?;
    let refname = format!("refs/hangar/notes/{id}/undone/{revision}");
    run(root, &["update-ref", &refname, "HEAD"])?;
    Ok(())
}

fn write_pending(root: &Path, op: &PendingOp) -> Result<(), Error> {
    let path = root.join(PENDING);
    reject_symlink(&path)?;
    let data = serde_json::to_vec(op).map_err(|_| Error::Unavailable)?;
    Ok(atomic_write(&path, &data)?)
}

fn clear_pending(root: &Path) -> Result<(), Error> {
    let path = root.join(PENDING);
    reject_symlink(&path)?;
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.into()),
    }
}

fn clear_stale_git_locks(root: &Path, target_ref: &str) -> Result<(), Error> {
    if !git_dir_exists(root)? {
        return Ok(());
    }
    let git_dir = root.join(".git");
    for rel in [
        "index.lock".to_owned(),
        "HEAD.lock".to_owned(),
        "refs/heads/main.lock".to_owned(),
        format!("{target_ref}.lock"),
    ] {
        let lock = git_dir.join(rel);
        reject_symlink(&lock)?;
        match fs::remove_file(&lock) {
            Ok(()) => {}
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
}

fn command(root: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .args([
            "-c",
            "user.name=Hangar",
            "-c",
            "user.email=hangar@local.invalid",
            "-c",
            "core.hooksPath=",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "tag.gpgsign=false",
            "-c",
            "core.autocrlf=false",
            "-c",
            "core.quotepath=false",
        ]);
    for key in [
        "GIT_CONFIG",
        "GIT_CONFIG_COUNT",
        "GIT_CONFIG_PARAMETERS",
        "GIT_DIR",
        "GIT_COMMON_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    ] {
        cmd.env_remove(key);
    }
    cmd
}

fn run(root: &Path, args: &[&str]) -> Result<Vec<u8>, Error> {
    let output = command(root).args(args).output()?;
    if !output.status.success() {
        return Err(Error::Unavailable);
    }
    Ok(output.stdout)
}

fn run_str(root: &Path, args: &[&str]) -> Result<String, Error> {
    let bytes = run(root, args)?;
    String::from_utf8(bytes).map_err(|_| Error::Unavailable)
}

fn git_dir_exists(root: &Path) -> Result<bool, Error> {
    let git_dir = root.join(".git");
    match fs::symlink_metadata(&git_dir) {
        Ok(meta) if meta.is_symlink() || !meta.is_dir() => Err(Error::Unavailable),
        Ok(_) => Ok(true),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err.into()),
    }
}

fn ensure_repo(root: &Path) -> Result<(), Error> {
    if !git_dir_exists(root)? {
        run(root, &["init", "--template=", "-b", "main"])?;
    }
    let ignore = root.join(".gitignore");
    reject_symlink(&ignore)?;
    if !ignore.try_exists()? {
        atomic_write(&ignore, GITIGNORE.as_bytes())?;
    }
    Ok(())
}

fn packed_refs_exists(root: &Path) -> Result<bool, Error> {
    let path = root.join(".git/packed-refs");
    reject_symlink(&path)?;
    Ok(path.try_exists()?)
}

fn is_valid_sha(sha: &str) -> bool {
    matches!(sha.len(), 40 | 64) && sha.bytes().all(|b| b.is_ascii_hexdigit())
}

fn read_ref(root: &Path, refname: &str) -> Result<Option<String>, Error> {
    if !git_dir_exists(root)? {
        return Ok(None);
    }
    let loose = root.join(".git").join(refname);
    reject_symlink(&loose)?;
    match fs::read_to_string(&loose) {
        Ok(text) => {
            let sha = text.trim();
            if !is_valid_sha(sha) {
                return Err(Error::Unavailable);
            }
            return Ok(Some(sha.to_owned()));
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(err.into()),
    }
    if !packed_refs_exists(root)? {
        return Ok(None);
    }
    let output = command(root)
        .args(["rev-parse", "--verify", "--quiet", refname])
        .output()?;
    if !output.status.success() {
        return Ok(None);
    }
    let sha = String::from_utf8(output.stdout)
        .map_err(|_| Error::Unavailable)?
        .trim()
        .to_owned();
    if !is_valid_sha(&sha) {
        return Err(Error::Unavailable);
    }
    Ok(Some(sha))
}

fn write_log(root: &Path, verb: &str, message: &str) -> Result<(), Error> {
    let log_path = root.join("log.md");
    reject_symlink(&log_path)?;
    let existing = match fs::read_to_string(&log_path) {
        Ok(text) => Some(text),
        Err(err) if err.kind() == ErrorKind::NotFound => None,
        Err(err) => return Err(err.into()),
    };
    let date = Utc::now().format("%Y-%m-%d").to_string();
    let updated = okf::update_log(existing.as_deref(), &date, verb, message);
    Ok(atomic_write(&log_path, updated.as_bytes())?)
}

fn write_index(root: &Path, index_md: &str) -> Result<(), Error> {
    let index_path = root.join("index.md");
    reject_symlink(&index_path)?;
    Ok(atomic_write(&index_path, index_md.as_bytes())?)
}
