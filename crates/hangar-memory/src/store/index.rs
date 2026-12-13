//! Índice descartável. Todas as operações rodam com a trava do projeto.

use std::fs;
use std::path::Path;

use rusqlite::{Connection, OpenFlags, params};

use hangar_core::fs::atomic_write;

use super::{Relation, Store, Validity, reject_symlink};
use crate::Error;

const FILE: &str = "index.sqlite3";
const SCHEMA: &str = "
    CREATE VIRTUAL TABLE notes USING fts5(
        id, title, body, evidence, pinned UNINDEXED, updated UNINDEXED,
        tokenize='unicode61 remove_diacritics 2'
    );
    CREATE TABLE links(source TEXT, target TEXT, kind TEXT, PRIMARY KEY(source, target, kind));
    CREATE INDEX incoming ON links(target, source, kind);
    CREATE TABLE pending(id TEXT PRIMARY KEY);
    PRAGMA user_version=2;
";

pub(super) fn with_connection<T>(
    store: &Store,
    operation: impl Fn(&mut Connection) -> Result<T, Error>,
) -> Result<T, Error> {
    let path = store.root.join(FILE);
    reject_symlink(&path)?;
    // Uma tabela FTS avariada pode falhar só na consulta. Tenta uma vez com índice novo.
    if path.try_exists()?
        && let Ok(result) = recover(store, &path).and_then(|mut db| operation(&mut db))
    {
        return Ok(result);
    }
    operation(&mut rebuild(store)?)
}

pub(super) fn rebuild(store: &Store) -> Result<Connection, Error> {
    let path = store.root.join(FILE);
    reject_symlink(&path)?;
    // Impede que o diário do índice anterior restaure páginas sobre o novo.
    for suffix in ["-journal", "-wal", "-shm"] {
        let sidecar = store.root.join(format!("{FILE}{suffix}"));
        if sidecar.try_exists()? {
            fs::remove_file(sidecar)?;
        }
    }
    atomic_write(&path, &[])?;
    let mut db = connect(&path)?;
    let tx = db.transaction()?;
    tx.execute_batch(SCHEMA)?;
    for entry in store.root.read_dir()? {
        let name = entry?.file_name();
        if let Some(id) = name.to_str().and_then(|s| s.strip_prefix("note-")) {
            index_current(&tx, store, id)?;
        }
    }
    tx.commit()?;
    Ok(db)
}

// Antes da troca do Markdown, retirar o resultado antigo e marcar a releitura.
// Mesmo que o processo caia, a versão publicada no disco decide a próxima consulta.
pub(super) fn invalidate(store: &Store, id: &str) -> Result<Vec<Relation>, Error> {
    with_connection(store, |db| {
        let incoming = backlinks(db, id)?;
        let tx = db.transaction()?;
        tx.execute("INSERT INTO pending VALUES (?)", [id])?;
        tx.execute("DELETE FROM notes WHERE id=?", [id])?;
        tx.execute("DELETE FROM links WHERE source=?", [id])?;
        tx.commit()?;
        Ok(incoming)
    })
}

pub(super) fn backlinks(db: &Connection, id: &str) -> Result<Vec<Relation>, Error> {
    let mut rows =
        db.prepare("SELECT source, kind FROM links WHERE target=? ORDER BY source, kind")?;
    Ok(rows
        .query_map([id], |row| {
            Ok(Relation {
                id: row.get(0)?,
                kind: row.get(1)?,
            })
        })?
        .collect::<Result<_, _>>()?)
}

pub(super) fn search(
    db: &Connection,
    query: &str,
    limit: usize,
) -> Result<Vec<(String, String)>, Error> {
    if query.is_empty() {
        let mut rows =
            db.prepare("SELECT id FROM notes ORDER BY pinned DESC, updated DESC, id LIMIT ?")?;
        return Ok(rows
            .query_map([limit as i64], |row| Ok((row.get(0)?, String::new())))?
            .collect::<Result<_, _>>()?);
    }
    // Trata operadores e pontuação como separadores, sem interpretar sintaxe FTS do agente.
    let terms = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(|term| format!("\"{term}\""))
        .collect::<Vec<_>>()
        .join(" ");
    if terms.is_empty() {
        return Ok(Vec::new());
    }
    let mut rows = db.prepare(
        "SELECT id, snippet(notes, -1, '', '', ' … ', 26) FROM notes WHERE notes MATCH ?
        ORDER BY id=? DESC, pinned DESC, bm25(notes, 8, 4, 1, 1), updated DESC, id LIMIT ?",
    )?;
    Ok(rows
        .query_map(params![terms, query, limit as i64], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect::<Result<_, _>>()?)
}

fn connect(path: &Path) -> Result<Connection, Error> {
    Ok(Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?)
}

fn recover(store: &Store, path: &Path) -> Result<Connection, Error> {
    let mut db = connect(path)?;
    if db.query_row("PRAGMA user_version", [], |row| row.get::<_, i32>(0))? != 2 {
        return Err(Error::Unavailable);
    }
    let ids = db
        .prepare("SELECT id FROM pending")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    if !ids.is_empty() {
        let tx = db.transaction()?;
        for id in ids {
            index_current(&tx, store, &id)?;
        }
        tx.execute("DELETE FROM pending", [])?;
        tx.commit()?;
    }
    Ok(db)
}

fn index_current(db: &Connection, store: &Store, id: &str) -> Result<(), Error> {
    let note = match store.latest(id) {
        Ok(note) if note.validity == Validity::Current => note,
        Ok(_) | Err(Error::NotFound) => return Ok(()),
        Err(error) => return Err(error),
    };
    db.execute(
        "INSERT INTO notes VALUES (?, ?, ?, ?, ?, ?)",
        params![
            note.id,
            note.title,
            note.body,
            note.evidence,
            note.pinned,
            note.updated_at.to_rfc3339()
        ],
    )?;
    for relation in note.relations() {
        db.execute(
            "INSERT INTO links VALUES (?, ?, ?)",
            params![note.id, relation.id, relation.kind],
        )?;
    }
    Ok(())
}
