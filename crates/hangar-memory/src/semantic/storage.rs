//! A publicação troca as referências em uma transação. Os dois conjuntos
//! compartilham vetores somente quando o perfil e o texto coincidem.

use std::collections::HashSet;

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

use crate::Error;
use crate::store::Store;

use super::source::{Manifest, Part, Skipped};
use super::{PROFILE, Plan};

pub(super) const FILE: &str = "vectors.sqlite3";
const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS generations(
        active INTEGER PRIMARY KEY, profile TEXT NOT NULL, stamp TEXT NOT NULL,
        fingerprint TEXT NOT NULL, distinct_count INTEGER NOT NULL, part_count INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS parts(
        active INTEGER NOT NULL, id TEXT NOT NULL, position INTEGER NOT NULL,
        hash TEXT NOT NULL, bytes INTEGER NOT NULL, PRIMARY KEY(active,id,position)
    ) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS vectors(
        profile TEXT NOT NULL, hash TEXT NOT NULL, value BLOB NOT NULL, PRIMARY KEY(profile,hash)
    );
    CREATE TABLE IF NOT EXISTS skipped(
        profile TEXT NOT NULL, id TEXT NOT NULL, revision INTEGER NOT NULL, hash TEXT NOT NULL,
        status INTEGER NOT NULL, PRIMARY KEY(profile,id,revision,hash)
    ) WITHOUT ROWID;
";

pub(super) fn open(store: &Store, create: bool) -> Result<Connection, Error> {
    let path = store.runtime_path(FILE)?;
    let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    if create {
        flags |= OpenFlags::SQLITE_OPEN_CREATE;
    }
    let db = Connection::open_with_flags(path, flags)?;
    if create {
        db.execute_batch(SCHEMA)?;
    }
    Ok(db)
}

pub(super) fn active(db: &Connection, stamp: &str) -> Result<Option<Plan>, Error> {
    // A contagem usa a chave composta dos vetores, sem ler os BLOBs.
    Ok(db
        .query_row(
            "SELECT fingerprint,distinct_count FROM generations
         WHERE active=1 AND profile=?1 AND stamp=?2
         AND part_count=(SELECT count(*) FROM parts p JOIN vectors v
            ON v.profile=?1 AND v.hash=p.hash WHERE p.active=1)",
            params![PROFILE, stamp],
            |row| {
                let total = row.get::<_, u32>(1)? as usize;
                Ok(Plan {
                    project: None,
                    fingerprint: row.get(0)?,
                    total,
                    indexed: total,
                    pending_bytes: 0,
                    batch: Vec::new(),
                    ready: true,
                })
            },
        )
        .optional()?)
}

pub(super) fn prepared(db: &Connection, stamp: &str) -> Result<bool, Error> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM generations WHERE active=0 AND profile=? AND stamp=?
         AND part_count=(SELECT count(*) FROM parts WHERE active=0))",
        params![PROFILE, stamp],
        |row| row.get(0),
    )?)
}

pub(super) fn prepare(db: &Connection, stamp: &str, manifest: &Manifest) -> Result<(), Error> {
    db.execute_batch("DELETE FROM parts WHERE active=0; DELETE FROM generations WHERE active=0;")?;
    db.execute(
        "INSERT INTO generations VALUES(0, ?, ?, ?, ?, ?)",
        params![
            PROFILE,
            stamp,
            manifest.fingerprint,
            manifest.distinct as i64,
            manifest.parts.len() as i64
        ],
    )?;
    let mut insert = db.prepare("INSERT INTO parts VALUES(0, ?, ?, ?, ?)")?;
    for part in &manifest.parts {
        insert.execute(params![
            part.id,
            part.position as i64,
            part.hash,
            part.bytes as i64
        ])?;
    }
    // Nota editada ou apagada: a recusa era do texto antigo.
    for (id, revision, hash) in skipped(db)?.difference(&manifest.skipped) {
        db.execute(
            "DELETE FROM skipped WHERE profile=? AND id=? AND revision=? AND hash=?",
            params![PROFILE, id, *revision as i64, hash],
        )?;
    }
    prune(db)
}

/// Os trechos que o provedor recusou sozinhos, na revisão em que foram recusados.
pub(super) fn skipped(db: &Connection) -> Result<HashSet<Skipped>, Error> {
    let mut statement = db.prepare("SELECT id,revision,hash FROM skipped WHERE profile=?")?;
    let rows = statement.query_map([PROFILE], |row| {
        let key: Skipped = (row.get(0)?, row.get::<_, i64>(1)? as u64, row.get(2)?);
        Ok(key)
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(super) fn skip(db: &Connection, part: &Skipped, status: u16) -> Result<(), Error> {
    db.execute(
        "INSERT OR REPLACE INTO skipped VALUES(?, ?, ?, ?, ?)",
        params![PROFILE, part.0, part.1 as i64, part.2, status],
    )?;
    Ok(())
}

pub(super) fn pending(db: &Connection, store: &Store) -> Result<Plan, Error> {
    let (fingerprint, total): (String, usize) = db.query_row(
        "SELECT fingerprint,distinct_count FROM generations WHERE active=0",
        [],
        |row| Ok((row.get(0)?, row.get::<_, u32>(1)? as usize)),
    )?;
    let mut statement = db.prepare(
        "SELECT p.id,p.position,p.hash,p.bytes FROM parts p
         WHERE p.active=0 AND NOT EXISTS(
            SELECT 1 FROM vectors v WHERE v.profile=? AND v.hash=p.hash
         ) ORDER BY p.id,p.position",
    )?;
    let mut rows = statement.query([PROFILE])?;
    let mut missing = HashSet::new();
    let mut pending_bytes = 0;
    let mut batch = Vec::new();
    while let Some(row) = rows.next()? {
        let part = Part {
            id: row.get(0)?,
            position: row.get::<_, u32>(1)? as usize,
            hash: row.get(2)?,
            bytes: row.get::<_, u32>(3)? as usize,
        };
        if !missing.insert(part.hash.clone()) {
            continue;
        }
        pending_bytes += part.bytes;
        if batch.len() < 32 && pending_bytes <= 96_000 {
            batch.push(part.load(store)?);
        }
    }
    let indexed = total.checked_sub(missing.len()).ok_or(Error::Unavailable)?;
    Ok(Plan {
        project: Some(store.project_id()?.to_owned()),
        fingerprint,
        total,
        indexed,
        pending_bytes,
        batch,
        ready: false,
    })
}

pub(super) fn publish(db: &Connection) -> Result<(), Error> {
    db.execute_batch(
        "
        DELETE FROM parts WHERE active=1;
        DELETE FROM generations WHERE active=1;
        UPDATE parts SET active=1;
        UPDATE generations SET active=1;
    ",
    )?;
    prune(db)
}

pub(super) fn discard_pending(db: &Connection) -> Result<(), Error> {
    db.execute_batch("DELETE FROM parts WHERE active=0; DELETE FROM generations WHERE active=0;")?;
    prune(db)
}

fn prune(db: &Connection) -> Result<(), Error> {
    db.execute(
        "DELETE FROM vectors WHERE (profile,hash) NOT IN (
            SELECT g.profile,p.hash FROM generations g JOIN parts p USING(active)
        )",
        [],
    )?;
    Ok(())
}
