// crates/hangar-server/src/search/db.rs
//! Abrir o banco do índice: PRAGMAs, esquema por `user_version`, arquivo corrompido apagado e refeito.

use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, ErrorCode};

use super::IndexError;

pub(super) const SCHEMA_VERSION: i64 = 5;

/// Extrai o nome do arquivo (`basename`) salvo em `files.file_name` para lookup indexado sem full scan.
pub(super) fn file_name_of(path: &str) -> String {
    Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

// O `_SCHEMA` do Python mais conta, agente, conta Codex e o que o Arquivo lê do arquivo.
const SCHEMA: &str = "
CREATE TABLE files(
    id INTEGER PRIMARY KEY,
    path TEXT UNIQUE NOT NULL,
    project TEXT NOT NULL,
    session_id TEXT NOT NULL,
    size INTEGER NOT NULL DEFAULT 0,
    mtime_ns INTEGER NOT NULL DEFAULT 0,
    ino INTEGER NOT NULL DEFAULT 0,
    offset INTEGER NOT NULL DEFAULT 0,
    lines INTEGER NOT NULL DEFAULT 0,
    cwd TEXT,
    preview TEXT NOT NULL DEFAULT '',
    head_done INTEGER NOT NULL DEFAULT 0,
    internal INTEGER,
    provider TEXT NOT NULL DEFAULT 'claude',
    config_dir TEXT,
    account TEXT,
    has_user INTEGER NOT NULL DEFAULT 0,
    last_text TEXT NOT NULL DEFAULT '',
    rewrite TEXT,
    head_len INTEGER NOT NULL DEFAULT 0,
    head_hash TEXT,
    codex_account TEXT,
    file_name TEXT NOT NULL DEFAULT ''
);
CREATE INDEX files_file_name ON files(file_name);
CREATE TABLE msg(
    id INTEGER PRIMARY KEY,
    file_id INTEGER NOT NULL,
    event_id TEXT NOT NULL,
    role TEXT NOT NULL,
    ts REAL,
    text TEXT NOT NULL
);
CREATE INDEX msg_file ON msg(file_id);
CREATE VIRTUAL TABLE msg_fts USING fts5(
    text, content='msg', content_rowid='id', tokenize='trigram remove_diacritics 1');
-- Palavra inteira (D28): letras e dígitos formam o token; os símbolos ASCII também separam.
CREATE VIRTUAL TABLE msg_words USING fts5(
    text, content='msg', content_rowid='id', tokenize=\"unicode61 remove_diacritics 2 separators '$+<=>^`|~'\");
CREATE TRIGGER msg_ai AFTER INSERT ON msg BEGIN
    INSERT INTO msg_fts(rowid, text) VALUES (new.id, new.text);
    INSERT INTO msg_words(rowid, text) VALUES (new.id, new.text);
END;
CREATE TRIGGER msg_ad AFTER DELETE ON msg BEGIN
    INSERT INTO msg_fts(msg_fts, rowid, text) VALUES ('delete', old.id, old.text);
    INSERT INTO msg_words(msg_words, rowid, text) VALUES ('delete', old.id, old.text);
END;
CREATE TABLE meta(k TEXT PRIMARY KEY, v TEXT);
";

fn connect(path: &Path) -> rusqlite::Result<Connection> {
    let mut conn = Connection::open(path)?;
    conn.busy_timeout(Duration::from_secs(10))?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    // Sem teto, o WAL fica do tamanho do maior lote de escrita mesmo após o checkpoint.
    conn.pragma_update(None, "journal_size_limit", 8_388_608)?;
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version == 4 {
        migrate_v4_to_v5(&mut conn)?;
    } else if version != SCHEMA_VERSION {
        let old: Vec<(String, String)> = conn.prepare(
            "SELECT type, name FROM sqlite_master WHERE type IN ('table','trigger') \
             AND name NOT LIKE 'sqlite_%' AND name NOT LIKE 'msg_fts_%' AND name NOT LIKE 'msg_words_%'")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        for (kind, name) in old {
            conn.execute_batch(&format!("DROP {} IF EXISTS \"{}\"", kind.to_uppercase(), name.replace('"', "\"\"")))?;
        }
        conn.execute_batch(SCHEMA)?;
        conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    }
    Ok(conn)
}

/// Migração incremental v4 -> v5: adiciona `files.file_name` e seu índice sem descartar nem reindexar o banco.
fn migrate_v4_to_v5(conn: &mut Connection) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    let has_column: bool = tx.prepare("PRAGMA table_info(files)")?
        .query_map([], |r| r.get::<_, String>(1))?
        .any(|col| matches!(col.as_deref(), Ok("file_name")));
    if !has_column {
        tx.execute("ALTER TABLE files ADD COLUMN file_name TEXT NOT NULL DEFAULT ''", [])?;
    }
    let rows: Vec<(i64, String)> = tx.prepare("SELECT id, path FROM files WHERE file_name = ''")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    {
        let mut update = tx.prepare("UPDATE files SET file_name = ?1 WHERE id = ?2")?;
        for (id, path) in rows {
            update.execute(rusqlite::params![file_name_of(&path), id])?;
        }
    }
    tx.execute("CREATE INDEX IF NOT EXISTS files_file_name ON files(file_name)", [])?;
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    tx.commit()?;
    Ok(())
}

/// Conexão de leitura reutilizável pelo pool: abre sem `CREATE` mas em modo `READ_WRITE` para o
/// SQLite conseguir criar `-shm` e concluir recovery de `-wal` pendente (que `SQLITE_OPEN_READ_ONLY`
/// recusa após shutdown limpo ou crash), mantendo `query_only = true` contra escrita acidental.
pub(super) fn open_readonly(path: &Path) -> rusqlite::Result<Connection> {
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(path, flags)?;
    conn.busy_timeout(Duration::from_secs(10))?;
    conn.pragma_update(None, "query_only", true)?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    conn.pragma_update(None, "cache_size", -8192)?;
    Ok(conn)
}

pub(super) fn corrupt(e: &rusqlite::Error) -> bool {
    matches!(e.sqlite_error_code(), Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase))
}

/// Apaga o banco, o `-wal` e o `-shm`. A conexão tem que estar solta: no Windows o arquivo aberto não sai.
pub(super) fn discard(path: &Path) -> std::io::Result<()> {
    for suffix in ["", "-wal", "-shm"] {
        let mut p = path.as_os_str().to_os_string();
        p.push(suffix);
        match remove(Path::new(&p)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

/// No Windows o SQLite abre sem `FILE_SHARE_DELETE`: um leitor da busca no meio da consulta segura o
/// arquivo (erro 32) por alguns milissegundos, e a remoção espera ele soltar.
fn remove(path: &Path) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match std::fs::remove_file(path) {
            Err(e) if e.raw_os_error() == Some(32) && cfg!(windows) && tries < 40 => tries += 1,
            other => return other,
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Índice é cache: arquivo ilegível se apaga e se refaz uma vez.
pub(super) fn open(path: &Path) -> Result<Connection, IndexError> {
    std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
    match connect(path) {
        Err(e) if corrupt(&e) => {
            tracing::warn!(error = %e, "índice da busca ilegível, reconstruindo");
            discard(path)?;
            Ok(connect(path)?)
        }
        other => Ok(other?),
    }
}
