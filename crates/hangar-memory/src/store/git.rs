//! Repositório Git local do bundle OKF. Mantém histórico de revisões, exclusões e desfazimentos
//! sem duplicar arquivos Markdown fora do bundle.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use chrono::Utc;
use hangar_core::fs::atomic_write;
use hangar_core::warn_limit;
use hangar_dream::secrets::scrub;
use serde::{Deserialize, Serialize};

use super::{Note, RUNTIME_DIR, Store, okf, private_directory, reject_symlink, valid_id};
use crate::Error;

const MAX_BLOB_BYTES: usize = 128 * 1024;
const PENDING: &str = "git.pending";
const RETRY_FIRST: Duration = Duration::from_secs(5);
const RETRY_MAX: Duration = Duration::from_secs(300);
const GITIGNORE: &str = "\
.hangar/
*.tmp*
";

#[derive(Deserialize, Serialize)]
enum PendingOp {
    Write { note: Note, is_create: bool },
    WriteBatch { batch: String, notes: Vec<Note> },
    Delete { id: String, expected_revision: u64 },
    DeleteBatch { items: Vec<(String, u64)> },
    Undo { id: String, revision: u64 },
    UndoBatch { batch: String, items: Vec<(String, u64)> },
}

/// Uma recuperação que falhou: a mesma operação pendente só é tentada de novo depois de `wait`.
#[derive(Clone)]
pub(super) struct Retry {
    /// Nenhum quando nem os dados do arquivo puderam ser lidos.
    pending: Option<FileStamp>,
    pub(super) at: Instant,
    pub(super) wait: Duration,
    /// O motivo como foi ao diário.
    pub(super) cause: String,
}

/// Pelo caminho da operação pendente. Toda leitura da memória passa pela recuperação, com a trava.
pub(super) fn retries() -> MutexGuard<'static, HashMap<PathBuf, Retry>> {
    static RETRIES: LazyLock<Mutex<HashMap<PathBuf, Retry>>> = LazyLock::new(Mutex::default);
    RETRIES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Conclui uma operação interrompida entre a gravação do working tree e a atualização da ref Git.
pub(crate) fn recover(store: &Store) -> Result<(), Error> {
    let path = store.root.join(RUNTIME_DIR).join(PENDING);
    let pending = match fs::symlink_metadata(&path) {
        Ok(meta) => Some(FileStamp::of(&meta)),
        Err(err) if err.kind() == ErrorKind::NotFound => {
            retries().remove(&path);
            return Ok(());
        }
        Err(_) => None,
    };
    // Trocada a operação pendente, a falha anterior não diz nada sobre esta.
    let last = retries().get(&path).filter(|retry| retry.pending == pending).cloned();
    if last.as_ref().is_some_and(|retry| retry.at.elapsed() < retry.wait) {
        return Err(Error::Unavailable);
    }
    let Err(error) = resume(store) else {
        retries().remove(&path);
        return Ok(());
    };
    let cause = cause(&error);
    let wait = last.as_ref().map_or(RETRY_FIRST, |retry| (retry.wait * 2).min(RETRY_MAX));
    if last.is_none_or(|retry| retry.cause != cause) {
        tracing::warn!(
            code = "memory_git_recover_failed",
            project = store.project_id().unwrap_or_default(),
            %cause,
            retry_secs = wait.as_secs(),
            "a gravação interrompida não pôde ser concluída; a memória do projeto fica indisponível até uma tentativa dar certo"
        );
    }
    retries().insert(path, Retry { pending, at: Instant::now(), wait, cause });
    Err(Error::Unavailable)
}

/// O motivo para o diário, sem credencial.
fn cause(error: &io::Error) -> String {
    scrub(error.to_string().trim()).chars().take(400).collect()
}

fn resume(store: &Store) -> io::Result<()> {
    let path = pending_path(&store.root)?;
    // A mensagem do serde citaria o texto da nota.
    let pending: PendingOp = serde_json::from_slice(&fs::read(&path)?).map_err(|err| {
        io::Error::other(format!("{PENDING} ilegível: {:?} na posição {}", err.classify(), err.column()))
    })?;
    check_head(&store.root)?;
    match &pending {
        PendingOp::Write { note, .. } => {
            clear_stale_git_locks(
                &store.root,
                &format!("refs/hangar/notes/{}/rev/{}", note.id, note.revision),
            )?;
        }
        PendingOp::WriteBatch { notes, .. } => {
            clear_stale_git_locks(&store.root, "refs/heads/main")?;
            for note in notes {
                clear_stale_git_locks(
                    &store.root,
                    &format!("refs/hangar/notes/{}/rev/{}", note.id, note.revision),
                )?;
            }
        }
        PendingOp::Delete { id, .. } => {
            clear_stale_git_locks(&store.root, &format!("refs/hangar/notes/{id}/deleted"))?;
        }
        PendingOp::DeleteBatch { items } => {
            clear_stale_git_locks(&store.root, "refs/heads/main")?;
            for (id, _) in items {
                clear_stale_git_locks(&store.root, &format!("refs/hangar/notes/{id}/deleted"))?;
            }
        }
        PendingOp::Undo { id, revision } => {
            clear_stale_git_locks(
                &store.root,
                &format!("refs/hangar/notes/{id}/undone/{revision}"),
            )?;
        }
        PendingOp::UndoBatch { items, .. } => {
            clear_stale_git_locks(&store.root, "refs/heads/main")?;
            for (id, revision) in items {
                clear_stale_git_locks(
                    &store.root,
                    &format!("refs/hangar/notes/{id}/undone/{revision}"),
                )?;
            }
        }
    }
    match pending {
        PendingOp::Write { note, is_create } => {
            let indexes = store.build_indexes(Some(&note), None)?;
            apply_write(&store.root, &note, is_create, &indexes)?;
        }
        PendingOp::WriteBatch { batch, notes } => {
            let indexes = store.build_indexes_batch(&notes, &[])?;
            apply_write_batch(&store.root, &batch, &notes, &indexes)?;
        }
        PendingOp::Delete {
            id,
            expected_revision,
        } => {
            let indexes = store.build_indexes(None, Some(&id))?;
            apply_delete(&store.root, &id, expected_revision, &indexes)?;
        }
        PendingOp::DeleteBatch { items } => {
            let ids: Vec<String> = items.iter().map(|(id, _)| id.clone()).collect();
            let indexes = store.build_indexes_batch(&[], &ids)?;
            apply_delete_batch(&store.root, &items, &indexes)?;
        }
        PendingOp::Undo { id, revision } => {
            let indexes = store.build_indexes(None, Some(&id))?;
            apply_undo(&store.root, &id, revision, &indexes)?;
        }
        PendingOp::UndoBatch { batch, items } => {
            let remove_ids: Vec<String> = items.iter().map(|(id, _)| id.clone()).collect();
            let indexes = store.build_indexes_batch(&[], &remove_ids)?;
            apply_undo_batch(&store.root, &batch, &items, &indexes)?;
        }
    }
    fs::remove_file(&path)
}

/// Sem o último commit, a operação só falharia no fim, depois de reler as notas e regravar os catálogos.
/// O histórico quebrado é reparado à mão: refeito sozinho, poderia perder ou reviver uma versão.
fn check_head(root: &Path) -> io::Result<()> {
    // Sem a ref, o repositório ainda não tem commit.
    if matches!(read_ref(root, "refs/heads/main"), Ok(None)) {
        return Ok(());
    }
    run(root, &["cat-file", "-e", "HEAD^{tree}"]).map(drop)
}

/// Registra a operação, aplica e tira o registro. Se ela falha no meio, o registro fica para a recuperação.
fn publish(root: &Path, op: &PendingOp, apply: impl FnOnce() -> io::Result<()>) -> Result<(), Error> {
    write_pending(root, op)
        .and_then(|()| apply())
        .and_then(|()| clear_pending(root))
        .map_err(|error| write_failed(root, &error))
}

fn write_failed(root: &Path, error: &io::Error) -> Error {
    let project = root.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    if warn_limit::allow(Some(project), "memory_git_write_failed") {
        tracing::warn!(code = "memory_git_write_failed", project, cause = %cause(error), "a gravação na memória falhou");
    }
    Error::Unavailable
}

/// Publica uma revisão de nota no bundle OKF e grava o commit + ref de revisão no Git local.
pub(crate) fn commit_write(
    root: &Path,
    note: &Note,
    is_create: bool,
    indexes: &okf::RenderedIndexes,
) -> Result<(), Error> {
    publish(
        root,
        &PendingOp::Write {
            note: note.clone(),
            is_create,
        },
        || apply_write(root, note, is_create, indexes),
    )
}

/// O lote das notas que o Sonho arquiva.
pub(crate) const ARCHIVE_BATCH: &str = "archive";
const ARCHIVE_SUBJECT: &str = "memory(archive)";

/// As revisões publicadas por um lote [ARCHIVE_BATCH].
pub(crate) fn archived(root: &Path) -> Result<BTreeSet<(String, u64)>, Error> {
    let refs = run_str(root, &["for-each-ref", "--format=%(refname) %(contents:subject)", "refs/hangar/notes/"])?;
    Ok(refs
        .lines()
        .filter_map(|line| line.split_once(' '))
        .filter(|(_, subject)| subject.starts_with(ARCHIVE_SUBJECT))
        .filter_map(|(name, _)| match parse_note_ref(name) {
            Some(ParsedNoteRef::Rev(id, revision)) => Some((id.to_owned(), revision)),
            _ => None,
        })
        .collect())
}

/// Publica um lote inteiro de notas, importadas ou arquivadas, em um único commit Git e atualização em bloco das refs.
pub(crate) fn commit_batch(
    root: &Path,
    batch: &str,
    notes: &[Note],
    indexes: &okf::RenderedIndexes,
) -> Result<(), Error> {
    if notes.is_empty() {
        return Ok(());
    }
    publish(
        root,
        &PendingOp::WriteBatch {
            batch: batch.to_owned(),
            notes: notes.to_vec(),
        },
        || apply_write_batch(root, batch, notes, indexes),
    )
}

/// Oculta um lote importado do working tree em um único commit Git sem perder o histórico.
pub(crate) fn commit_undo_batch(
    root: &Path,
    batch: &str,
    items: &[(String, u64)],
    indexes: &okf::RenderedIndexes,
) -> Result<(), Error> {
    if items.is_empty() {
        return Ok(());
    }
    publish(
        root,
        &PendingOp::UndoBatch {
            batch: batch.to_owned(),
            items: items.to_vec(),
        },
        || apply_undo_batch(root, batch, items, indexes),
    )
}

/// Remove a nota do working tree e registra a exclusão permanente no Git local.
pub(crate) fn commit_delete(
    root: &Path,
    id: &str,
    expected_revision: u64,
    indexes: &okf::RenderedIndexes,
) -> Result<(), Error> {
    publish(
        root,
        &PendingOp::Delete {
            id: id.to_owned(),
            expected_revision,
        },
        || apply_delete(root, id, expected_revision, indexes),
    )
}

/// Exclui várias notas num commit só. Uma a uma, cada exclusão releria o projeto inteiro.
pub(crate) fn commit_delete_batch(
    root: &Path,
    items: &[(String, u64)],
    indexes: &okf::RenderedIndexes,
) -> Result<(), Error> {
    publish(root, &PendingOp::DeleteBatch { items: items.to_vec() }, || apply_delete_batch(root, items, indexes))
}

/// Oculta uma revisão importada do working tree sem apagar o histórico no Git local.
pub(crate) fn commit_undo(
    root: &Path,
    id: &str,
    revision: u64,
    indexes: &okf::RenderedIndexes,
) -> Result<(), Error> {
    publish(
        root,
        &PendingOp::Undo {
            id: id.to_owned(),
            revision,
        },
        || apply_undo(root, id, revision, indexes),
    )
}

pub(crate) fn deleted(root: &Path, id: &str) -> Result<bool, Error> {
    Ok(read_ref(root, &format!("refs/hangar/notes/{id}/deleted"))?.is_some())
}

pub(crate) fn deleted_revision(root: &Path, id: &str) -> Result<Option<u64>, Error> {
    let Some(sha) = read_ref(root, &format!("refs/hangar/notes/{id}/deleted"))? else {
        return Ok(None);
    };
    // O commit de um lote traz uma linha por nota.
    let message = run_str(root, &["show", "-s", "--format=%B", &sha])?;
    let prefix = format!("memory(delete): {id} r");
    let rev = message
        .lines()
        .find_map(|line| line.trim().strip_prefix(&prefix)?.parse::<u64>().ok())
        .ok_or(Error::Unavailable)?;
    Ok(Some(rev))
}

/// Se o commit da exclusão é o de uma nota só.
pub(crate) fn deleted_alone(root: &Path, id: &str) -> Result<bool, Error> {
    let Some(sha) = read_ref(root, &format!("refs/hangar/notes/{id}/deleted"))? else {
        return Ok(false);
    };
    Ok(!run_str(root, &["show", "-s", "--format=%s", &sha])?.starts_with(DELETE_BATCH))
}

/// Quando a nota foi excluída nesta máquina.
pub(crate) fn deleted_at(root: &Path, id: &str) -> Result<Option<chrono::DateTime<chrono::Utc>>, Error> {
    let Some(sha) = read_ref(root, &format!("refs/hangar/notes/{id}/deleted"))? else {
        return Ok(None);
    };
    let seconds = run_str(root, &["show", "-s", "--format=%ct", &sha])?;
    Ok(seconds.trim().parse().ok().and_then(|at| chrono::DateTime::from_timestamp(at, 0)))
}

pub(crate) fn import_undone(root: &Path, id: &str, revision: u64) -> Result<bool, Error> {
    Ok(read_ref(root, &format!("refs/hangar/notes/{id}/undone/{revision}"))?.is_some())
}

pub(crate) fn has_revision(root: &Path, id: &str, revision: u64) -> Result<bool, Error> {
    Ok(read_ref(root, &format!("refs/hangar/notes/{id}/rev/{revision}"))?.is_some())
}

/// Revisões gravadas no Git para um ID, da mais recente para a mais antiga.
pub(crate) fn revisions(root: &Path, id: &str) -> io::Result<Vec<u64>> {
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
                    return Err(io::Error::other("ref de revisão com nome inválido"));
                };
                // Ignora travas temporárias deixadas por uma transação Git interrompida.
                if text.ends_with(".lock") {
                    continue;
                }
                let rev = text
                    .parse::<u64>()
                    .ok()
                    .filter(|&r| r > 0)
                    .ok_or_else(|| io::Error::other("ref de revisão com nome inválido"))?;
                versions.insert(rev);
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    let prefix = format!("refs/hangar/notes/{id}/rev/");
    let packed = read_packed_refs(root)?;
    for (refname, _) in packed.range(prefix.clone()..).take_while(|(name, _)| name.starts_with(&prefix)) {
        if let Some(rev) = refname
            .strip_prefix(&prefix)
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|&r| r > 0)
        {
            versions.insert(rev);
        }
    }
    Ok(versions.into_iter().rev().collect())
}

enum ParsedNoteRef<'a> {
    Deleted(&'a str),
    Rev(&'a str, u64),
    Undone(&'a str, u64),
}

fn parse_note_ref(refname: &str) -> Option<ParsedNoteRef<'_>> {
    let rest = refname.strip_prefix("refs/hangar/notes/")?;
    if let Some(id) = rest.strip_suffix("/deleted") {
        return valid_id(id).then_some(ParsedNoteRef::Deleted(id));
    }
    if let Some((id, rev_str)) = rest.rsplit_once("/rev/") {
        let rev = rev_str.parse::<u64>().ok().filter(|&r| r > 0)?;
        return valid_id(id).then_some(ParsedNoteRef::Rev(id, rev));
    }
    if let Some((id, rev_str)) = rest.rsplit_once("/undone/") {
        let rev = rev_str.parse::<u64>().ok().filter(|&r| r > 0)?;
        return valid_id(id).then_some(ParsedNoteRef::Undone(id, rev));
    }
    None
}

fn collect_loose_note_refs(root: &Path) -> io::Result<Vec<String>> {
    fn walk(dir: &Path, prefix: &str, depth: usize, out: &mut Vec<String>) -> io::Result<()> {
        if depth > 6 {
            return Ok(());
        }
        reject_symlink(dir)?;
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(err),
        };
        for entry in entries {
            let entry = entry?;
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if name.ends_with(".lock") {
                continue;
            }
            let ft = entry.file_type()?;
            if ft.is_symlink() {
                continue;
            }
            let next = format!("{prefix}/{name}");
            if ft.is_dir() {
                walk(&entry.path(), &next, depth + 1, out)?;
            } else if ft.is_file() {
                out.push(next);
            }
        }
        Ok(())
    }
    let mut refs = Vec::new();
    let loose_root = root.join(".git/refs/hangar/notes");
    walk(&loose_root, "refs/hangar/notes", 0, &mut refs)?;
    Ok(refs)
}

/// Mapa em memória das revisões vigentes (não deletadas e não desfeitas) sem abrir subprocessos Git.
pub(crate) fn current_revisions_snapshot(root: &Path) -> io::Result<BTreeMap<String, u64>> {
    if !git_dir_exists(root)? {
        return Ok(BTreeMap::new());
    }
    let mut deleted_ids = BTreeSet::new();
    let mut undone = BTreeSet::<(String, u64)>::new();
    let mut latest_rev = BTreeMap::<String, u64>::new();

    let mut observe = |refname: &str| match parse_note_ref(refname) {
        Some(ParsedNoteRef::Deleted(id)) => {
            deleted_ids.insert(id.to_owned());
        }
        Some(ParsedNoteRef::Rev(id, rev)) => {
            latest_rev
                .entry(id.to_owned())
                .and_modify(|cur| *cur = (*cur).max(rev))
                .or_insert(rev);
        }
        Some(ParsedNoteRef::Undone(id, rev)) => {
            undone.insert((id.to_owned(), rev));
        }
        None => {}
    };

    for refname in read_packed_refs(root)?.keys() {
        observe(refname);
    }
    for refname in collect_loose_note_refs(root)? {
        observe(&refname);
    }

    latest_rev.retain(|id, rev| !deleted_ids.contains(id) && !undone.contains(&(id.clone(), *rev)));
    Ok(latest_rev)
}

/// Todos os IDs conhecidos pelo histórico Git (incluindo notas deletadas ou desfeitas).
pub(crate) fn tracked_ids(root: &Path) -> Result<Vec<String>, Error> {
    if !git_dir_exists(root)? {
        return Ok(Vec::new());
    }
    let mut ids = BTreeSet::new();
    let mut observe = |refname: &str| {
        if let Some(parsed) = parse_note_ref(refname) {
            let id = match parsed {
                ParsedNoteRef::Deleted(id)
                | ParsedNoteRef::Rev(id, _)
                | ParsedNoteRef::Undone(id, _) => id,
            };
            ids.insert(id.to_owned());
        }
    };
    for refname in collect_loose_note_refs(root)? {
        observe(&refname);
    }
    for refname in read_packed_refs(root)?.keys() {
        observe(refname);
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

fn apply_write(
    root: &Path,
    note: &Note,
    is_create: bool,
    indexes: &okf::RenderedIndexes,
) -> io::Result<()> {
    ensure_repo(root)?;
    let file_name = format!("{}.md", note.id);
    let path = root.join(&file_name);
    if let Some(parent) = path.parent()
        && parent != root
    {
        private_directory(parent)?;
    }
    reject_symlink(&path)?;
    let markdown = okf::render_note(note).map_err(io::Error::other)?;
    atomic_write(&path, markdown.as_bytes())?;
    let index_paths = write_indexes(root, indexes)?;
    let verb = if is_create { "Creation" } else { "Update" };
    let detail = if is_create {
        format!("Created {}.", okf::log_link(note))
    } else {
        format!("Updated {} (rev {}).", okf::log_link(note), note.revision)
    };
    write_log(root, verb, &detail)?;
    let mut pathspec = format!(".gitignore\nindex.md\nlog.md\n{file_name}\n");
    for p in index_paths {
        pathspec.push_str(&p);
        pathspec.push('\n');
    }
    run_with_stdin(
        root,
        &["add", "-A", "--pathspec-from-file=-"],
        pathspec.as_bytes(),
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

fn apply_write_batch(
    root: &Path,
    batch: &str,
    notes: &[Note],
    indexes: &okf::RenderedIndexes,
) -> io::Result<()> {
    ensure_repo(root)?;
    let mut pathspec = String::from(".gitignore\nindex.md\nlog.md\n");
    for note in notes {
        let file_name = format!("{}.md", note.id);
        let path = root.join(&file_name);
        if let Some(parent) = path.parent()
            && parent != root
        {
            private_directory(parent)?;
        }
        reject_symlink(&path)?;
        let markdown = okf::render_note(note).map_err(io::Error::other)?;
        atomic_write(&path, markdown.as_bytes())?;
        pathspec.push_str(&file_name);
        pathspec.push('\n');
    }
    for p in write_indexes(root, indexes)? {
        pathspec.push_str(&p);
        pathspec.push('\n');
    }
    let count = notes.len();
    let (log, entry, message) = if batch == ARCHIVE_BATCH {
        ("Archive", format!("Archived {count} note(s)."), format!("{ARCHIVE_SUBJECT}: {count} notes"))
    } else {
        ("Import", format!("Imported {count} note(s) (batch `{batch}`)."), format!("memory(import): batch {batch} ({count} notes)"))
    };
    write_log(root, log, &entry)?;
    run_with_stdin(
        root,
        &["add", "-A", "--pathspec-from-file=-"],
        pathspec.as_bytes(),
    )?;
    run(
        root,
        &["commit", "--no-verify", "--allow-empty", "-m", &message],
    )?;
    let mut refs_input = String::new();
    for note in notes {
        refs_input.push_str(&format!(
            "update refs/hangar/notes/{}/rev/{} HEAD\n",
            note.id, note.revision
        ));
    }
    run_with_stdin(root, &["update-ref", "--stdin"], refs_input.as_bytes())?;
    Ok(())
}

fn apply_undo_batch(
    root: &Path,
    batch: &str,
    items: &[(String, u64)],
    indexes: &okf::RenderedIndexes,
) -> io::Result<()> {
    let mut refs = String::new();
    for (id, revision) in items {
        refs.push_str(&format!("update refs/hangar/notes/{id}/undone/{revision} HEAD\n"));
    }
    remove_files(root, items, indexes, ("Undo", &format!("Reverted import batch `{batch}` ({} note(s)).", items.len())),
        &format!("memory(undo-batch): {batch} ({} notes)", items.len()))?;
    run_with_stdin(root, &["update-ref", "--stdin"], refs.as_bytes()).map(drop)
}

const DELETE_BATCH: &str = "memory(delete-batch)";

fn apply_delete_batch(root: &Path, items: &[(String, u64)], indexes: &okf::RenderedIndexes) -> io::Result<()> {
    // Uma linha por nota: é da mensagem que sai a revisão que cada uma tinha.
    let mut message = format!("{DELETE_BATCH}: {} notes\n", items.len());
    let mut refs = String::new();
    for (id, revision) in items {
        message.push_str(&format!("\nmemory(delete): {id} r{revision}"));
        refs.push_str(&format!("update refs/hangar/notes/{id}/deleted HEAD\n"));
    }
    remove_files(root, items, indexes, ("Deletion", &format!("Removed {} notes.", items.len())), &message)?;
    run_with_stdin(root, &["update-ref", "--stdin"], refs.as_bytes()).map(drop)
}

/// Tira os arquivos do working tree, regrava os catálogos e fecha tudo num commit.
fn remove_files(
    root: &Path,
    items: &[(String, u64)],
    indexes: &okf::RenderedIndexes,
    log: (&str, &str),
    message: &str,
) -> io::Result<()> {
    ensure_repo(root)?;
    let mut rm_paths = String::new();
    for (id, _) in items {
        let file_name = format!("{id}.md");
        let path = root.join(&file_name);
        reject_symlink(&path)?;
        if path.try_exists()? {
            fs::remove_file(&path)?;
        }
        rm_paths.push_str(&file_name);
        rm_paths.push('\n');
    }
    // Na recuperação o arquivo pode já ter saído do índice Git, e `add` recusaria o pathspec.
    if !rm_paths.is_empty() {
        run_with_stdin(
            root,
            &["rm", "-f", "-q", "--ignore-unmatch", "--pathspec-from-file=-"],
            rm_paths.as_bytes(),
        )?;
    }
    let index_paths = write_indexes(root, indexes)?;
    write_log(root, log.0, log.1)?;
    let mut add_paths = String::from(".gitignore\nindex.md\nlog.md\n");
    for p in index_paths {
        add_paths.push_str(&p);
        add_paths.push('\n');
    }
    run_with_stdin(
        root,
        &["add", "-A", "--pathspec-from-file=-"],
        add_paths.as_bytes(),
    )?;
    // Pela entrada: a mensagem de um lote grande não cabe na linha de comando.
    run_with_stdin(root, &["commit", "--no-verify", "--allow-empty", "-q", "-F", "-"], message.as_bytes())?;
    Ok(())
}

fn apply_delete(
    root: &Path,
    id: &str,
    expected_revision: u64,
    indexes: &okf::RenderedIndexes,
) -> io::Result<()> {
    ensure_repo(root)?;
    let file_name = format!("{id}.md");
    let path = root.join(&file_name);
    reject_symlink(&path)?;
    run(root, &["rm", "-f", "--ignore-unmatch", "--", &file_name])?;
    if path.try_exists()? {
        fs::remove_file(&path)?;
    }
    let index_paths = write_indexes(root, indexes)?;
    write_log(root, "Deletion", &format!("Removed `{id}`."))?;
    let mut add_paths = String::from(".gitignore\nindex.md\nlog.md\n");
    for p in index_paths {
        add_paths.push_str(&p);
        add_paths.push('\n');
    }
    run_with_stdin(
        root,
        &["add", "-A", "--pathspec-from-file=-"],
        add_paths.as_bytes(),
    )?;
    record_delete(root, id, expected_revision)
}

/// Registra a exclusão sem mexer em nenhum arquivo.
pub(crate) fn commit_absent_delete(root: &Path, id: &str) -> Result<(), Error> {
    ensure_repo(root)
        .and_then(|()| record_delete(root, id, 0))
        .map_err(|error| write_failed(root, &error))
}

fn record_delete(root: &Path, id: &str, revision: u64) -> io::Result<()> {
    let message = format!("memory(delete): {id} r{revision}");
    run(
        root,
        &["commit", "--no-verify", "--allow-empty", "-m", &message],
    )?;
    let refname = format!("refs/hangar/notes/{id}/deleted");
    run(root, &["update-ref", &refname, "HEAD"])?;
    Ok(())
}

fn apply_undo(
    root: &Path,
    id: &str,
    revision: u64,
    indexes: &okf::RenderedIndexes,
) -> io::Result<()> {
    ensure_repo(root)?;
    let file_name = format!("{id}.md");
    let path = root.join(&file_name);
    reject_symlink(&path)?;
    run(root, &["rm", "-f", "--ignore-unmatch", "--", &file_name])?;
    if path.try_exists()? {
        fs::remove_file(&path)?;
    }
    let index_paths = write_indexes(root, indexes)?;
    write_log(
        root,
        "Undo",
        &format!("Reverted import of `{id}` (rev {revision})."),
    )?;
    let mut add_paths = String::from(".gitignore\nindex.md\nlog.md\n");
    for p in index_paths {
        add_paths.push_str(&p);
        add_paths.push('\n');
    }
    run_with_stdin(
        root,
        &["add", "-A", "--pathspec-from-file=-"],
        add_paths.as_bytes(),
    )?;
    let message = format!("memory(undo): {id} r{revision}");
    run(
        root,
        &["commit", "--no-verify", "--allow-empty", "-m", &message],
    )?;
    let refname = format!("refs/hangar/notes/{id}/undone/{revision}");
    run(root, &["update-ref", &refname, "HEAD"])?;
    Ok(())
}

fn pending_path(root: &Path) -> io::Result<std::path::PathBuf> {
    let dir = root.join(RUNTIME_DIR);
    reject_symlink(&dir)?;
    let path = dir.join(PENDING);
    reject_symlink(&path)?;
    Ok(path)
}

fn write_pending(root: &Path, op: &PendingOp) -> io::Result<()> {
    private_directory(&root.join(RUNTIME_DIR))?;
    let path = pending_path(root)?;
    let data = serde_json::to_vec(op)?;
    atomic_write(&path, &data)
}

fn clear_pending(root: &Path) -> io::Result<()> {
    let path = pending_path(root)?;
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

fn clear_stale_git_locks(root: &Path, target_ref: &str) -> io::Result<()> {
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
            Err(err) => return Err(err),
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
            // Sem isto, uma queda deixa com 0 byte o objeto, a ref e o índice recém-gravados.
            "-c",
            "core.fsync=added,reference",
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

/// O que o Git disse ao recusar o comando.
fn refused(args: &[&str], stderr: &[u8]) -> io::Error {
    io::Error::other(format!("git {}: {}", args[0], String::from_utf8_lossy(stderr).trim()))
}

fn run(root: &Path, args: &[&str]) -> io::Result<Vec<u8>> {
    let output = command(root).args(args).output()?;
    if !output.status.success() {
        return Err(refused(args, &output.stderr));
    }
    Ok(output.stdout)
}

fn run_with_stdin(root: &Path, args: &[&str], stdin_bytes: &[u8]) -> io::Result<Vec<u8>> {
    let mut child = command(root)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let written = child.stdin.take().map_or(Ok(()), |mut stdin| stdin.write_all(stdin_bytes));
    let output = child.wait_with_output()?;
    if !output.status.success() {
        return Err(refused(args, &output.stderr));
    }
    written?;
    Ok(output.stdout)
}

fn run_str(root: &Path, args: &[&str]) -> Result<String, Error> {
    let bytes = run(root, args)?;
    String::from_utf8(bytes).map_err(|_| Error::Unavailable)
}

fn git_dir_exists(root: &Path) -> io::Result<bool> {
    let git_dir = root.join(".git");
    match fs::symlink_metadata(&git_dir) {
        Ok(meta) if meta.is_symlink() || !meta.is_dir() => Err(io::Error::other(".git da memória não é uma pasta")),
        Ok(_) => Ok(true),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}

fn ensure_repo(root: &Path) -> io::Result<()> {
    if !git_dir_exists(root)? {
        run(root, &["init", "--template=", "-b", "main"])?;
    }
    let ignore = root.join(".gitignore");
    reject_symlink(&ignore)?;
    let needs_write = match fs::read_to_string(&ignore) {
        Ok(existing) => existing != GITIGNORE,
        Err(err) if err.kind() == ErrorKind::NotFound => true,
        Err(err) => return Err(err),
    };
    if needs_write {
        atomic_write(&ignore, GITIGNORE.as_bytes())?;
    }
    Ok(())
}

/// Referências empacotadas: nome completo e o commit dela, em ordem, para achar as de uma nota pelo prefixo.
type PackedRefs = Arc<BTreeMap<String, String>>;

/// O que muda quando o arquivo é trocado: quem grava escreve ao lado e renomeia por cima.
#[derive(Clone, PartialEq)]
struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
    file: (u64, u64),
}

impl FileStamp {
    fn of(meta: &fs::Metadata) -> Self {
        #[cfg(unix)]
        let file = {
            use std::os::unix::fs::MetadataExt;
            (meta.dev(), meta.ino())
        };
        #[cfg(not(unix))]
        let file = (0, 0);
        Self { len: meta.len(), modified: meta.modified().ok(), file }
    }
}

// Cada nota lida consulta as referências dela mais de uma vez, com as travas da memória tomadas: reler o
// arquivo inteiro a cada consulta pararia quem espera por elas.
static PACKED: LazyLock<Mutex<HashMap<PathBuf, (FileStamp, PackedRefs)>>> = LazyLock::new(Mutex::default);

fn read_packed_refs(root: &Path) -> io::Result<PackedRefs> {
    let path = root.join(".git/packed-refs");
    reject_symlink(&path)?;
    let cache = || PACKED.lock().unwrap_or_else(PoisonError::into_inner);
    // O carimbo vem antes da leitura: uma troca no meio deixa o guardado velho, nunca adiantado.
    let stamp = match fs::metadata(&path) {
        Ok(meta) => FileStamp::of(&meta),
        Err(err) if err.kind() == ErrorKind::NotFound => {
            cache().remove(&path);
            return Ok(PackedRefs::default());
        }
        Err(err) => return Err(err),
    };
    if let Some((known, refs)) = cache().get(&path)
        && *known == stamp
    {
        return Ok(refs.clone());
    }
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(PackedRefs::default()),
        Err(err) => return Err(err),
    };
    let refs: PackedRefs = Arc::new(
        text.lines()
            .filter(|line| !line.starts_with(['#', '^']))
            .filter_map(|line| line.split_once(' '))
            .filter(|(sha, refname)| is_valid_sha(sha) && !refname.is_empty())
            .map(|(sha, refname)| (refname.to_owned(), sha.to_owned()))
            .collect(),
    );
    cache().insert(path, (stamp, refs.clone()));
    Ok(refs)
}

fn is_valid_sha(sha: &str) -> bool {
    matches!(sha.len(), 40 | 64) && sha.bytes().all(|b| b.is_ascii_hexdigit())
}

fn read_ref(root: &Path, refname: &str) -> io::Result<Option<String>> {
    if !git_dir_exists(root)? {
        return Ok(None);
    }
    let loose = root.join(".git").join(refname);
    reject_symlink(&loose)?;
    match fs::read_to_string(&loose) {
        Ok(text) => {
            let sha = text.trim();
            if !is_valid_sha(sha) {
                return Err(io::Error::other("ref da memória sem um commit válido"));
            }
            return Ok(Some(sha.to_owned()));
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    Ok(read_packed_refs(root)?.get(refname).cloned())
}

fn write_log(root: &Path, verb: &str, message: &str) -> io::Result<()> {
    let log_path = root.join("log.md");
    reject_symlink(&log_path)?;
    let existing = match fs::read_to_string(&log_path) {
        Ok(text) => Some(text),
        Err(err) if err.kind() == ErrorKind::NotFound => None,
        Err(err) => return Err(err),
    };
    let date = Utc::now().format("%Y-%m-%d").to_string();
    let updated = okf::update_log(existing.as_deref(), &date, verb, message);
    atomic_write(&log_path, updated.as_bytes())
}

fn write_indexes(root: &Path, indexes: &okf::RenderedIndexes) -> io::Result<Vec<String>> {
    let index_path = root.join("index.md");
    reject_symlink(&index_path)?;
    atomic_write(&index_path, indexes.root.as_bytes())?;
    let mut touched = Vec::new();
    for (dir, content) in &indexes.categories {
        let dir_path = root.join(dir);
        private_directory(&dir_path)?;
        let cat_index = dir_path.join("index.md");
        reject_symlink(&cat_index)?;
        atomic_write(&cat_index, content.as_bytes())?;
        touched.push(format!("{dir}/index.md"));
    }
    // Remove `index.md` de subpastas que ficaram sem notas vigentes.
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let ft = entry.file_type()?;
        if !ft.is_dir() || ft.is_symlink() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if name.starts_with('.') || indexes.categories.contains_key(&name) {
            continue;
        }
        let stale = entry.path().join("index.md");
        if stale.try_exists()? {
            reject_symlink(&stale)?;
            fs::remove_file(&stale)?;
            touched.push(format!("{name}/index.md"));
            let _ = fs::remove_dir(entry.path());
        }
    }
    Ok(touched)
}
