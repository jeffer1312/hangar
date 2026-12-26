//! Repositório Git local do bundle OKF. Mantém histórico de revisões, exclusões e desfazimentos
//! sem duplicar arquivos Markdown fora do bundle.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::{ErrorKind, Write};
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
const MAIN: &str = "refs/heads/main";
/// Posições do reflog conferidas: uma queda só alcança os últimos segundos de gravação.
const REFLOG_DEPTH: usize = 64;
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
    Undo { id: String, revision: u64 },
    UndoBatch { batch: String, items: Vec<(String, u64)> },
}

/// Uma recuperação que falhou: a mesma operação pendente só é tentada de novo depois de `wait`.
pub(super) struct Retry {
    pending: FileStamp,
    at: Instant,
    pub(super) wait: Duration,
}

/// Pelo caminho da operação pendente. Toda leitura da memória passa pela recuperação, com a trava.
pub(super) fn retries() -> MutexGuard<'static, HashMap<PathBuf, Retry>> {
    static RETRIES: LazyLock<Mutex<HashMap<PathBuf, Retry>>> = LazyLock::new(Mutex::default);
    RETRIES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Conclui uma operação interrompida entre a gravação do working tree e a atualização da ref Git.
pub(crate) fn recover(store: &Store) -> Result<(), Error> {
    let path = pending_path(&store.root)?;
    if !path.try_exists()? {
        return Ok(());
    }
    let pending = FileStamp::of(&fs::metadata(&path)?);
    let last = retries()
        .get(&path)
        .filter(|retry| retry.pending == pending)
        .map(|retry| (retry.at, retry.wait));
    if last.is_some_and(|(at, wait)| at.elapsed() < wait) {
        return Err(Error::Unavailable);
    }
    if let Err(error) = resume(store, &path) {
        let wait = last.map_or(RETRY_FIRST, |(_, wait)| (wait * 2).min(RETRY_MAX));
        retries().insert(path, Retry { pending, at: Instant::now(), wait });
        if last.is_none() {
            tracing::warn!(
                code = "memory_git_recover_failed",
                project = store.project_id().unwrap_or_default(),
                retry_secs = wait.as_secs(),
                "a gravação interrompida não pôde ser concluída; a memória do projeto fica indisponível até uma tentativa dar certo"
            );
        }
        return Err(error);
    }
    retries().remove(&path);
    Ok(())
}

fn resume(store: &Store, path: &Path) -> Result<(), Error> {
    let pending: PendingOp =
        serde_json::from_slice(&fs::read(path)?).map_err(|_| Error::Unavailable)?;
    match &pending {
        PendingOp::Write { note, .. } => {
            clear_stale_git_locks(
                &store.root,
                &format!("refs/hangar/notes/{}/rev/{}", note.id, note.revision),
            )?;
        }
        PendingOp::WriteBatch { notes, .. } => {
            clear_stale_git_locks(&store.root, MAIN)?;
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
        PendingOp::Undo { id, revision } => {
            clear_stale_git_locks(
                &store.root,
                &format!("refs/hangar/notes/{id}/undone/{revision}"),
            )?;
        }
        PendingOp::UndoBatch { items, .. } => {
            clear_stale_git_locks(&store.root, MAIN)?;
            for (id, revision) in items {
                clear_stale_git_locks(
                    &store.root,
                    &format!("refs/hangar/notes/{id}/undone/{revision}"),
                )?;
            }
        }
    }
    repair(store)?;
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
    fs::remove_file(path)?;
    Ok(())
}

/// Com o último commit ilegível depois de uma queda, volta ao último íntegro do reflog e grava sobre ele
/// o que está no disco: as notas são a verdade, e o Git só as acompanha.
fn repair(store: &Store) -> Result<(), Error> {
    let root = &store.root;
    match read_ref(root, MAIN) {
        // Repositório ainda sem commit.
        Ok(None) => return Ok(()),
        Ok(Some(sha)) if probe(root, &["ls-tree", "-r", &sha])? => return Ok(()),
        Ok(Some(_)) | Err(_) => {}
    }
    let git_dir = root.join(".git");
    let objects = remove_empty_objects(&git_dir)?;
    let base = last_intact(root)?;
    // O índice antigo aponta para objetos perdidos, e o `add` não regrava arquivo que ele dá por igual.
    run(root, &["read-tree", &base])?;
    run(root, &["add", "-u"])?;
    let notes: String = store
        .active_ids()?
        .iter()
        .map(|id| format!("{id}.md"))
        .filter(|name| fs::symlink_metadata(root.join(name)).is_ok_and(|meta| meta.is_file()))
        .map(|name| name + "\n")
        .collect();
    if !notes.is_empty() {
        run_with_stdin(root, &["add", "--pathspec-from-file=-"], notes.as_bytes())?;
    }
    let tree = run_str(root, &["write-tree"])?;
    let mut head = commit_tree(root, &tree, &base, "memory(recover): working tree after a crash")?;

    let log = run_str(root, &["log", "--format=%H %s", &base])?;
    let known: BTreeSet<&str> = log.lines().filter_map(|line| line.split(' ').next()).collect();
    let by_subject: HashMap<&str, &str> = log
        .lines()
        .filter_map(|line| line.split_once(' '))
        .map(|(sha, subject)| (subject, sha))
        .collect();
    let packed = read_packed_refs(root)?;
    let (mut refs, mut lost) = (0, 0);
    let mut names = collect_loose_note_refs(root)?;
    // Em ordem, a exclusão vem antes das revisões da mesma nota, de onde ela tira o número.
    names.sort_unstable();
    for name in names {
        let path = git_dir.join(&name);
        let text = String::from_utf8_lossy(&fs::read(&path)?).trim().to_owned();
        if known.contains(text.as_str()) || (is_valid_sha(&text) && is_intact(root, &text)?) {
            continue;
        }
        let target = match parse_note_ref(&name) {
            None => continue,
            Some(_) if packed.contains_key(&name) => {
                fs::remove_file(&path)?;
                refs += 1;
                continue;
            }
            Some(ParsedNoteRef::Rev(id, revision)) => {
                let file = super::read_note_file(&root.join(format!("{id}.md")), id, Some(revision));
                let subject = format!("memory(write): {id} r{revision}");
                match file {
                    Ok(_) => Some(head.clone()),
                    Err(_) => by_subject.get(subject.as_str()).map(|sha| (*sha).to_owned()),
                }
            }
            Some(ParsedNoteRef::Undone(..)) => Some(head.clone()),
            // A revisão excluída é lida do assunto do commit.
            Some(ParsedNoteRef::Deleted(id)) => {
                let revision = revisions(root, id)?.first().copied().unwrap_or_default();
                head = commit_tree(root, &tree, &head, &format!("memory(delete): {id} r{revision}"))?;
                Some(head.clone())
            }
        };
        match target {
            Some(sha) => {
                put_ref(&git_dir, &name, &sha)?;
                refs += 1;
            }
            // Versão anterior cujo texto só existia no commit perdido.
            None => {
                fs::remove_file(&path)?;
                lost += 1;
            }
        }
    }
    // Por último: até aqui o commit segue ilegível, e uma nova queda recomeça o conserto.
    put_ref(&git_dir, MAIN, &head)?;
    tracing::warn!(
        code = "memory_git_repaired",
        project = store.project_id().unwrap_or_default(),
        objects,
        refs,
        lost_versions = lost,
        "o último commit da memória não podia ser lido; o Git voltou ao último íntegro e recebeu as notas do disco"
    );
    Ok(())
}

/// Tira os objetos soltos de 0 byte: não guardam nada, e o Git os toma por já gravados.
fn remove_empty_objects(git_dir: &Path) -> Result<usize, Error> {
    let mut removed = 0;
    for dir in fs::read_dir(git_dir.join("objects"))? {
        let dir = dir?;
        if dir.file_name().len() != 2 || !dir.file_type()?.is_dir() {
            continue;
        }
        for object in fs::read_dir(dir.path())? {
            let object = object?;
            let meta = object.metadata()?;
            if meta.is_file() && meta.len() == 0 {
                fs::remove_file(object.path())?;
                removed += 1;
            }
        }
    }
    Ok(removed)
}

fn last_intact(root: &Path) -> Result<String, Error> {
    let reflog = fs::read(root.join(".git/logs").join(MAIN)).unwrap_or_default();
    for line in String::from_utf8_lossy(&reflog).lines().rev().take(REFLOG_DEPTH) {
        if let Some(sha) = line.split(' ').nth(1).filter(|sha| is_valid_sha(sha))
            && is_intact(root, sha)?
        {
            return Ok(sha.to_owned());
        }
    }
    Err(failed(root, "reflog", "nenhum commit íntegro no fim do reflog"))
}

/// Se o commit e tudo o que ele guarda existem e conferem com o próprio hash.
fn is_intact(root: &Path, sha: &str) -> Result<bool, Error> {
    probe(root, &["rev-list", "--verify-objects", "--quiet", "--max-count=1", sha])
}

fn commit_tree(root: &Path, tree: &str, parent: &str, message: &str) -> Result<String, Error> {
    let sha = run_str(root, &["commit-tree", tree.trim(), "-p", parent, "-m", message])?;
    Ok(sha.trim().to_owned())
}

/// Troca a ref de uma vez, sem o Git, que recusa a que está vazia. O provisório fica fora de `refs/`,
/// onde um resto dele passaria por revisão.
fn put_ref(git_dir: &Path, name: &str, sha: &str) -> Result<(), Error> {
    let staged = git_dir.join("hangar-ref");
    atomic_write(&staged, format!("{sha}\n").as_bytes())?;
    Ok(fs::rename(&staged, git_dir.join(name))?)
}

/// Publica uma revisão de nota no bundle OKF e grava o commit + ref de revisão no Git local.
pub(crate) fn commit_write(
    root: &Path,
    note: &Note,
    is_create: bool,
    indexes: &okf::RenderedIndexes,
) -> Result<(), Error> {
    write_pending(
        root,
        &PendingOp::Write {
            note: note.clone(),
            is_create,
        },
    )?;
    apply_write(root, note, is_create, indexes)?;
    clear_pending(root)
}

/// Publica um lote inteiro de notas importadas em um único commit Git e atualização em bloco das refs.
pub(crate) fn commit_batch(
    root: &Path,
    batch: &str,
    notes: &[Note],
    indexes: &okf::RenderedIndexes,
) -> Result<(), Error> {
    if notes.is_empty() {
        return Ok(());
    }
    write_pending(
        root,
        &PendingOp::WriteBatch {
            batch: batch.to_owned(),
            notes: notes.to_vec(),
        },
    )?;
    apply_write_batch(root, batch, notes, indexes)?;
    clear_pending(root)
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
    write_pending(
        root,
        &PendingOp::UndoBatch {
            batch: batch.to_owned(),
            items: items.to_vec(),
        },
    )?;
    apply_undo_batch(root, batch, items, indexes)?;
    clear_pending(root)
}

/// Remove a nota do working tree e registra a exclusão permanente no Git local.
pub(crate) fn commit_delete(
    root: &Path,
    id: &str,
    expected_revision: u64,
    indexes: &okf::RenderedIndexes,
) -> Result<(), Error> {
    write_pending(
        root,
        &PendingOp::Delete {
            id: id.to_owned(),
            expected_revision,
        },
    )?;
    apply_delete(root, id, expected_revision, indexes)?;
    clear_pending(root)
}

/// Oculta uma revisão importada do working tree sem apagar o histórico no Git local.
pub(crate) fn commit_undo(
    root: &Path,
    id: &str,
    revision: u64,
    indexes: &okf::RenderedIndexes,
) -> Result<(), Error> {
    write_pending(
        root,
        &PendingOp::Undo {
            id: id.to_owned(),
            revision,
        },
    )?;
    apply_undo(root, id, revision, indexes)?;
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

fn collect_loose_note_refs(root: &Path) -> Result<Vec<String>, Error> {
    fn walk(dir: &Path, prefix: &str, depth: usize, out: &mut Vec<String>) -> Result<(), Error> {
        if depth > 6 {
            return Ok(());
        }
        reject_symlink(dir)?;
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(err.into()),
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
pub(crate) fn current_revisions_snapshot(root: &Path) -> Result<BTreeMap<String, u64>, Error> {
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
) -> Result<(), Error> {
    ensure_repo(root)?;
    let file_name = format!("{}.md", note.id);
    let path = root.join(&file_name);
    if let Some(parent) = path.parent()
        && parent != root
    {
        private_directory(parent)?;
    }
    reject_symlink(&path)?;
    let markdown = okf::render_note(note)?;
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
) -> Result<(), Error> {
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
        let markdown = okf::render_note(note)?;
        atomic_write(&path, markdown.as_bytes())?;
        pathspec.push_str(&file_name);
        pathspec.push('\n');
    }
    for p in write_indexes(root, indexes)? {
        pathspec.push_str(&p);
        pathspec.push('\n');
    }
    write_log(
        root,
        "Import",
        &format!("Imported {} note(s) (batch `{batch}`).", notes.len()),
    )?;
    run_with_stdin(
        root,
        &["add", "-A", "--pathspec-from-file=-"],
        pathspec.as_bytes(),
    )?;
    let message = format!("memory(import): batch {batch} ({} notes)", notes.len());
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
) -> Result<(), Error> {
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
    write_log(
        root,
        "Undo",
        &format!("Reverted import batch `{batch}` ({} note(s)).", items.len()),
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
    let message = format!("memory(undo-batch): {batch} ({} notes)", items.len());
    run(
        root,
        &["commit", "--no-verify", "--allow-empty", "-m", &message],
    )?;
    let mut refs_input = String::new();
    for (id, revision) in items {
        refs_input.push_str(&format!(
            "update refs/hangar/notes/{id}/undone/{revision} HEAD\n"
        ));
    }
    run_with_stdin(root, &["update-ref", "--stdin"], refs_input.as_bytes())?;
    Ok(())
}

fn apply_delete(
    root: &Path,
    id: &str,
    expected_revision: u64,
    indexes: &okf::RenderedIndexes,
) -> Result<(), Error> {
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
    ensure_repo(root)?;
    record_delete(root, id, 0)
}

fn record_delete(root: &Path, id: &str, revision: u64) -> Result<(), Error> {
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
) -> Result<(), Error> {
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

fn pending_path(root: &Path) -> Result<std::path::PathBuf, Error> {
    let dir = root.join(RUNTIME_DIR);
    reject_symlink(&dir)?;
    let path = dir.join(PENDING);
    reject_symlink(&path)?;
    Ok(path)
}

fn write_pending(root: &Path, op: &PendingOp) -> Result<(), Error> {
    private_directory(&root.join(RUNTIME_DIR))?;
    let path = pending_path(root)?;
    let data = serde_json::to_vec(op).map_err(|_| Error::Unavailable)?;
    Ok(atomic_write(&path, &data)?)
}

fn clear_pending(root: &Path) -> Result<(), Error> {
    let path = pending_path(root)?;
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
        format!("{MAIN}.lock"),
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
    // O `update-ref` recusa a ref que a queda deixou vazia, e a operação refeita a publica de novo. A do
    // ramo fica para o conserto: sem ela, o histórico recomeçaria do zero.
    let target = git_dir.join(target_ref);
    if target_ref != MAIN && fs::metadata(&target).is_ok_and(|meta| meta.is_file() && meta.len() == 0) {
        fs::remove_file(&target)?;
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
            // Sem isto, uma queda deixa com 0 byte o objeto e a ref recém-gravados.
            "-c",
            "core.fsync=committed,reference",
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

/// O motivo que o Git deu vai ao diário. A recuperação que se repete não o repete.
fn failed(root: &Path, step: &str, detail: &str) -> Error {
    let repeated = pending_path(root).is_ok_and(|path| retries().contains_key(&path));
    let project = root.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    if !repeated && warn_limit::allow(Some(project), &format!("memory_git_failed:{step}")) {
        let detail: String = scrub(detail.trim()).chars().take(400).collect();
        tracing::warn!(code = "memory_git_failed", project, step, %detail, "o Git da memória recusou a operação");
    }
    Error::Unavailable
}

/// Só a resposta: aqui a recusa do Git não é falha.
fn probe(root: &Path, args: &[&str]) -> Result<bool, Error> {
    Ok(command(root).args(args).output()?.status.success())
}

fn run(root: &Path, args: &[&str]) -> Result<Vec<u8>, Error> {
    let output = command(root).args(args).output()?;
    if !output.status.success() {
        return Err(failed(root, args[0], &String::from_utf8_lossy(&output.stderr)));
    }
    Ok(output.stdout)
}

fn run_with_stdin(root: &Path, args: &[&str], stdin_bytes: &[u8]) -> Result<Vec<u8>, Error> {
    let mut child = command(root)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(stdin_bytes)?;
    }
    let output = child.wait_with_output()?;
    if !output.status.success() {
        return Err(failed(root, args[0], &String::from_utf8_lossy(&output.stderr)));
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
    let needs_write = match fs::read_to_string(&ignore) {
        Ok(existing) => existing != GITIGNORE,
        Err(err) if err.kind() == ErrorKind::NotFound => true,
        Err(err) => return Err(err.into()),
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

fn read_packed_refs(root: &Path) -> Result<PackedRefs, Error> {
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
        Err(err) => return Err(err.into()),
    };
    if let Some((known, refs)) = cache().get(&path)
        && *known == stamp
    {
        return Ok(refs.clone());
    }
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(PackedRefs::default()),
        Err(err) => return Err(err.into()),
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
    Ok(read_packed_refs(root)?.get(refname).cloned())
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

fn write_indexes(root: &Path, indexes: &okf::RenderedIndexes) -> Result<Vec<String>, Error> {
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
