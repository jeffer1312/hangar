use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use unicode_normalization::UnicodeNormalization;

use hangar_core::ids::random_hex;

use super::{
    Context, Decision, Draft, Member, Preview, Request, Response, Role, digest, policy,
    preview_digest,
};
use crate::store::open_database;
use crate::{Error, fingerprint};

const PAGE: usize = 20;
const MAX_AUDIENCE: usize = 512;
const SCHEMA: &str = "
    CREATE TABLE project(
        id TEXT PRIMARY KEY, org TEXT NOT NULL, name TEXT NOT NULL,
        creator TEXT NOT NULL, creator_membership TEXT NOT NULL, epoch INTEGER NOT NULL
    );
    CREATE TABLE grants(
        account TEXT PRIMARY KEY, membership TEXT NOT NULL, role TEXT NOT NULL CHECK(role IN ('publisher','reader'))
    );
    CREATE TABLE previews(
        ticket TEXT PRIMARY KEY, actor TEXT NOT NULL, proof TEXT NOT NULL, issued INTEGER NOT NULL
    );
    CREATE TABLE revisions(
        sequence INTEGER PRIMARY KEY, id TEXT NOT NULL, revision INTEGER NOT NULL,
        author TEXT NOT NULL, author_membership TEXT NOT NULL,
        editor TEXT NOT NULL, editor_membership TEXT NOT NULL, updated_at TEXT NOT NULL,
        withdrawn INTEGER NOT NULL, ticket TEXT UNIQUE, digest TEXT,
        UNIQUE(id,revision)
    );
    CREATE TABLE conflicts(
        id TEXT NOT NULL, actor TEXT NOT NULL, membership TEXT NOT NULL,
        operation TEXT NOT NULL, expected INTEGER NOT NULL, observed INTEGER NOT NULL,
        occurred_at TEXT NOT NULL, UNIQUE(id,actor,membership,operation,expected)
    );
    CREATE VIRTUAL TABLE current USING fts5(
        title, body, rationale, applies_to, tokenize='unicode61 remove_diacritics 2'
    );
    INSERT INTO current(current,rank) VALUES ('secure-delete',1);
    PRAGMA user_version=1;
";

struct Access {
    name: String,
    creator: String,
    role: Role,
    audience: Vec<Member>,
    epoch: i64,
}

struct Last {
    sequence: i64,
    revision: u64,
    author: String,
    author_membership: String,
    editor: String,
    editor_membership: String,
    withdrawn: bool,
}

impl Access {
    fn proof(&self, ctx: &Context<'_>, draft_digest: &str) -> Result<String, Error> {
        digest(&(
            ctx.project,
            ctx.org,
            &self.name,
            ctx.account,
            membership(ctx, ctx.account)?,
            &self.audience,
            self.epoch,
            draft_digest,
        ))
    }

    fn check_owner(&self, ctx: &Context<'_>, last: &Last) -> Result<(), Error> {
        if self.role == Role::Admin
            || (last.author == ctx.account
                && last.author_membership == membership(ctx, ctx.account)?)
        {
            Ok(())
        } else {
            Err(Error::UnknownProject)
        }
    }
}

pub(super) fn create(ctx: &Context<'_>, name: &str) -> Result<Response, Error> {
    if !ctx.local {
        return Err(Error::UnknownProject);
    }
    policy::field(name, 120, false)?;
    let owner = membership(ctx, ctx.account)?;
    let path = database_path(ctx, true)?;
    install(&path, |db| {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(SCHEMA)?;
        tx.execute(
            "INSERT INTO project VALUES(?,?,?,?,?,0)",
            params![ctx.project, ctx.org, name, ctx.account, owner],
        )?;
        let response = read(&tx, ctx, access(&tx, ctx)?, "", None, None)?;
        tx.commit()?;
        Ok(response)
    })
}

pub(super) fn authorize(ctx: &Context<'_>) -> Result<Role, Error> {
    let mut db = open(ctx)?;
    let tx = db.transaction()?;
    Ok(access(&tx, ctx)?.role)
}

pub(super) fn execute(
    ctx: &Context<'_>,
    request: Request,
    now: DateTime<Utc>,
) -> Result<Response, Error> {
    let mut db = open(ctx)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut user = access(&tx, ctx)?;
    let mut preview = None;
    let mut query = String::new();
    let mut before = None;
    match request {
        Request::Status => (),
        Request::Search {
            query: text,
            before: cursor,
        } => {
            policy::validate_query(&text)?;
            query = text;
            before = cursor;
        }
        Request::Grant { account, role } => {
            if user.role != Role::Admin || !ctx.local || account == user.creator {
                return Err(Error::UnknownProject);
            }
            if !policy::slug(&account) {
                return Err(Error::Invalid);
            }
            if let Some(role) = role {
                let version = membership(ctx, &account)?;
                let tag = match role {
                    Role::Admin => return Err(Error::Invalid),
                    Role::Publisher => "publisher",
                    Role::Reader => "reader",
                };
                tx.execute(
                    "INSERT INTO grants VALUES(?,?,?) ON CONFLICT(account) DO UPDATE SET role=excluded.role, membership=excluded.membership",
                    params![account,version,tag],
                )?;
            } else {
                tx.execute("DELETE FROM grants WHERE account=?", [account])?;
            }
            tx.execute("UPDATE project SET epoch=epoch+1", [])?;
            tx.execute("DELETE FROM previews", [])?;
            user = access(&tx, ctx)?;
        }
        Request::Preview { digest } => {
            if user.role == Role::Reader {
                return Err(Error::UnknownProject);
            }
            if !policy::hex_id(&digest) {
                return Err(Error::Invalid);
            }
            let token = random_hex(32);
            let proof = user.proof(ctx, &digest)?;
            tx.execute(
                "DELETE FROM previews WHERE issued<=? OR issued>?",
                params![now.timestamp() - 600, now.timestamp()],
            )?;
            // Uma prévia abandonada não pode esgotar o disco da autoridade.
            tx.execute(
                "DELETE FROM previews WHERE actor=?1 AND rowid NOT IN
                 (SELECT rowid FROM previews WHERE actor=?1 ORDER BY rowid DESC LIMIT 15)",
                [ctx.account],
            )?;
            tx.execute(
                "INSERT INTO previews VALUES(?,?,?,?)",
                params![
                    fingerprint(token.as_bytes()),
                    ctx.account,
                    proof,
                    now.timestamp()
                ],
            )?;
            preview = Some(Preview { draft: None, token });
        }
        Request::Publish { draft, token } => {
            if user.role == Role::Reader {
                return Err(Error::UnknownProject);
            }
            if let Some(observed) = publish(&tx, ctx, &user, &draft, &token, now)? {
                tx.rollback()?;
                let id = draft.id.as_deref().ok_or(Error::Invalid)?;
                record_conflict(
                    &mut db,
                    ctx,
                    id,
                    "publish",
                    draft.expected_revision,
                    observed,
                    now,
                )?;
                return Err(Error::Conflict);
            }
        }
        Request::Withdraw {
            id,
            expected_revision,
        } => {
            if user.role == Role::Reader {
                return Err(Error::UnknownProject);
            }
            if !policy::hex_id(&id) || expected_revision == 0 {
                return Err(Error::Invalid);
            }
            let last = latest(&tx, &id)?;
            user.check_owner(ctx, &last)?;
            if !(last.withdrawn
                && last.revision == expected_revision.saturating_add(1)
                && last.editor == ctx.account
                && last.editor_membership == membership(ctx, ctx.account)?)
            {
                if last.withdrawn || last.revision != expected_revision {
                    tx.rollback()?;
                    record_conflict(
                        &mut db,
                        ctx,
                        &id,
                        "withdraw",
                        expected_revision,
                        last.revision,
                        now,
                    )?;
                    return Err(Error::Conflict);
                }
                tx.execute("DELETE FROM current WHERE rowid=?", [last.sequence])?;
                tx.execute(
                    "INSERT INTO revisions(id,revision,author,author_membership,editor,editor_membership,updated_at,withdrawn)
                     VALUES(?,?,?,?,?,?,?,1)",
                    params![id,next_revision(last.revision)?,last.author,last.author_membership,ctx.account,membership(ctx,ctx.account)?,now.to_rfc3339()]
                )?;
            }
        }
    }
    let result = read(&tx, ctx, user, &query, before, preview)?;
    tx.commit()?;
    Ok(result)
}

fn membership<'a>(ctx: &'a Context<'_>, account: &str) -> Result<&'a str, Error> {
    if !ctx.members.iter().any(|active| active == account) {
        return Err(Error::UnknownProject);
    }
    ctx.memberships
        .get(account)
        .map(String::as_str)
        .filter(|value| policy::hex_id(value))
        .ok_or(Error::UnknownProject)
}

fn directory(path: &Path, create: bool) -> Result<(), Error> {
    if path.is_symlink() {
        return Err(Error::Unavailable);
    }
    if create {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        match builder.create(path) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e.into()),
        }
    }
    if !path.is_dir() {
        return Err(Error::UnknownProject);
    }
    Ok(())
}

fn database_path(ctx: &Context<'_>, create: bool) -> Result<PathBuf, Error> {
    if !policy::hex_id(ctx.project) || !policy::slug(ctx.org) || !policy::slug(ctx.account) {
        return Err(Error::UnknownProject);
    }
    directory(ctx.root, false)?;
    let parent = ctx.root.join("projects");
    directory(&parent, create)?;
    let path = parent.join(ctx.project);
    directory(&path, create)?;
    let file = path.join("decisions.sqlite3");
    for name in [
        "decisions.sqlite3",
        "decisions.sqlite3-journal",
        "decisions.sqlite3-wal",
        "decisions.sqlite3-shm",
    ] {
        if path.join(name).is_symlink() {
            return Err(Error::Unavailable);
        }
    }
    Ok(file)
}

fn connect(file: &Path) -> Result<Connection, Error> {
    let db = open_database(file, false)?;
    db.execute_batch("PRAGMA synchronous=FULL; PRAGMA secure_delete=ON;")?;
    Ok(db)
}

// Só um banco completo pode reservar o nome da autoridade, mesmo se houver outra criação em curso.
fn install<T>(
    file: &Path,
    initialize: impl FnOnce(&mut Connection) -> Result<T, Error>,
) -> Result<T, Error> {
    let parent = file.parent().ok_or(Error::Unavailable)?;
    let temporary = tempfile::Builder::new()
        .prefix(".decisions-")
        .tempfile_in(parent)?
        .into_temp_path();
    let mut db = connect(&temporary)?;
    let result = initialize(&mut db)?;
    db.close().map_err(|(_, e)| Error::from(e))?;
    match temporary.persist_noclobber(file) {
        Ok(()) => (),
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(Error::Conflict);
        }
        Err(e) => return Err(e.error.into()),
    }
    #[cfg(unix)]
    fs::File::open(parent)?.sync_all()?;
    Ok(result)
}

fn open(ctx: &Context<'_>) -> Result<Connection, Error> {
    let file = database_path(ctx, false)?;
    if !file.try_exists()? {
        return Err(Error::UnknownProject);
    }
    let mut db = connect(&file)?;
    if db.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))? != 1 {
        return Err(Error::Unavailable);
    }
    reconcile(&mut db, ctx)?;
    Ok(db)
}

// A saída observada precisa sobreviver inclusive à recusa do pedido que a revelou.
fn reconcile(db: &mut Connection, ctx: &Context<'_>) -> Result<(), Error> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (creator, owner): (String, String) = tx
        .query_row(
            "SELECT creator,creator_membership FROM project WHERE id=? AND org=?",
            params![ctx.project, ctx.org],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or(Error::UnknownProject)?;
    if membership(ctx, &creator)? != owner {
        return Err(Error::UnknownProject);
    }
    let granted = tx
        .prepare("SELECT account,membership FROM grants")?
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut changed = false;
    for (account, version) in granted {
        if membership(ctx, &account).ok() != Some(version.as_str()) {
            tx.execute("DELETE FROM grants WHERE account=?", [account])?;
            changed = true;
        }
    }
    if changed {
        tx.execute("UPDATE project SET epoch=epoch+1", [])?;
        tx.execute("DELETE FROM previews", [])?;
    }
    tx.commit()?;
    Ok(())
}

fn access(db: &Connection, ctx: &Context<'_>) -> Result<Access, Error> {
    let (name, creator, owner, epoch): (String, String, String, i64) = db
        .query_row(
            "SELECT name,creator,creator_membership,epoch FROM project WHERE id=? AND org=?",
            params![ctx.project, ctx.org],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?
        .ok_or(Error::UnknownProject)?;
    if membership(ctx, &creator)? != owner || !ctx.local && creator == ctx.account {
        return Err(Error::UnknownProject);
    }
    let mut audience = vec![Member {
        account: creator.clone(),
        role: Role::Admin,
    }];
    let mut statement =
        db.prepare("SELECT account,role,membership FROM grants ORDER BY account")?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let account: String = row.get(0)?;
        if membership(ctx, &account).ok() != Some(row.get::<_, String>(2)?.as_str()) {
            continue;
        }
        let role = match row.get::<_, String>(1)?.as_str() {
            "publisher" => Role::Publisher,
            "reader" => Role::Reader,
            _ => return Err(Error::Unavailable),
        };
        if audience.len() >= MAX_AUDIENCE {
            return Err(Error::Invalid);
        }
        audience.push(Member { account, role });
    }
    let role = audience
        .iter()
        .find(|m| m.account == ctx.account)
        .ok_or(Error::UnknownProject)?
        .role;
    Ok(Access {
        name,
        creator,
        epoch,
        role,
        audience,
    })
}

fn count(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<u64> {
    let value: i64 = row.get(index)?;
    u64::try_from(value).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(index, value))
}

fn next_revision(previous: u64) -> Result<i64, Error> {
    i64::try_from(previous)
        .ok()
        .and_then(|n| n.checked_add(1))
        .ok_or(Error::Invalid)
}

fn latest(db: &Connection, id: &str) -> Result<Last, Error> {
    db.query_row(
        "SELECT sequence, revision, author, editor, withdrawn, author_membership,editor_membership FROM revisions WHERE id=? ORDER BY revision DESC LIMIT 1",
        [id],
        |r|Ok(Last{sequence:r.get(0)?,revision:count(r,1)?,author:r.get(2)?,editor:r.get(3)?,withdrawn:r.get(4)?,author_membership:r.get(5)?,editor_membership:r.get(6)?})
    ).optional()?.ok_or(Error::NotFound)
}

// A correção recusada não grava texto, credencial nem uma entrada a cada repetição.
fn record_conflict(
    db: &mut Connection,
    ctx: &Context<'_>,
    id: &str,
    operation: &str,
    expected: u64,
    observed: u64,
    now: DateTime<Utc>,
) -> Result<(), Error> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let inserted = tx.execute(
        "INSERT INTO conflicts VALUES(?,?,?,?,?,?,?)
         ON CONFLICT(id,actor,membership,operation,expected) DO NOTHING",
        params![
            id,
            ctx.account,
            membership(ctx, ctx.account)?,
            operation,
            i64::try_from(expected).map_err(|_| Error::Invalid)?,
            i64::try_from(observed).map_err(|_| Error::Unavailable)?,
            now.to_rfc3339()
        ],
    )?;
    if inserted > 0 {
        tx.execute("DELETE FROM conflicts WHERE rowid NOT IN (SELECT rowid FROM conflicts ORDER BY rowid DESC LIMIT 1024)",[])?;
    }
    tx.commit()?;
    Ok(())
}

fn publish(
    db: &Connection,
    ctx: &Context<'_>,
    user: &Access,
    draft: &Draft,
    token: &str,
    now: DateTime<Utc>,
) -> Result<Option<u64>, Error> {
    if !policy::hex_id(token) {
        return Err(Error::Invalid);
    }
    let ticket = fingerprint(token.as_bytes());
    let content = preview_digest(draft)?;
    // Um recibo perdido pode ser pedido de novo, sem restaurar uma revisão já substituída.
    let done: Option<(String, String, String)> = db
        .query_row(
            "SELECT editor,digest,editor_membership FROM revisions WHERE ticket=?",
            [&ticket],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    if let Some((account, prior, version)) = done {
        return if account == ctx.account
            && version == membership(ctx, ctx.account)?
            && prior == content
        {
            Ok(None)
        } else {
            Err(Error::Conflict)
        };
    }
    let consumed = db.execute(
        "DELETE FROM previews WHERE ticket=? AND actor=? AND proof=? AND issued>? AND issued<=?",
        params![
            ticket,
            ctx.account,
            user.proof(ctx, &content)?,
            now.timestamp() - 600,
            now.timestamp()
        ],
    )?;
    if consumed != 1 {
        return Err(Error::Conflict);
    }
    let (id, author, author_version) = match &draft.id {
        None => (
            random_hex(32),
            ctx.account.to_owned(),
            membership(ctx, ctx.account)?.to_owned(),
        ),
        Some(id) => {
            let last = latest(db, id)?;
            user.check_owner(ctx, &last)?;
            if last.withdrawn || last.revision != draft.expected_revision {
                return Ok(Some(last.revision));
            }
            db.execute("DELETE FROM current WHERE rowid=?", [last.sequence])?;
            (id.clone(), last.author, last.author_membership)
        }
    };
    db.execute(
        "INSERT INTO revisions(id,revision,author,author_membership,editor,editor_membership,updated_at,withdrawn,ticket,digest)
         VALUES(?,?,?,?,?,?,?,0,?,?)",
        params![id,next_revision(draft.expected_revision)?,author,author_version,ctx.account,membership(ctx,ctx.account)?,now.to_rfc3339(),ticket,content],
    )?;
    db.execute(
        "INSERT INTO current(rowid,title,body,rationale,applies_to) VALUES(?,?,?,?,?)",
        params![
            db.last_insert_rowid(),
            draft.title,
            draft.body,
            draft.rationale,
            draft.applies_to
        ],
    )?;
    Ok(None)
}

fn read(
    db: &Connection,
    ctx: &Context<'_>,
    user: Access,
    query: &str,
    before: Option<u64>,
    preview: Option<Preview>,
) -> Result<Response, Error> {
    let sequence = db.query_row(
        "SELECT coalesce(max(sequence),0) FROM revisions",
        [],
        |row| count(row, 0),
    )?;
    let words = query
        .nfc()
        .collect::<String>()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(|word| format!("\"{word}\""))
        .collect::<Vec<_>>()
        .join(" ");
    let mut decisions = Vec::new();
    let mut next_before = None;
    if !words.is_empty() || query.trim().is_empty() {
        let filter = if words.is_empty() {
            ""
        } else {
            " AND current MATCH ?2"
        };
        let sql = format!(
            "SELECT r.id, r.revision, r.sequence, r.author, r.editor, r.updated_at,
                    current.title, current.body, current.rationale, current.applies_to, r.author_membership
             FROM current JOIN revisions r ON current.rowid=r.sequence
             WHERE r.withdrawn=0 AND r.sequence<?1{filter} ORDER BY r.sequence DESC LIMIT {}",
            PAGE + 1,
        );
        let mut statement = db.prepare(&sql)?;
        let bound = i64::try_from(before.unwrap_or(i64::MAX as u64)).map_err(|_| Error::Invalid)?;
        if bound == 0 {
            return Err(Error::Invalid);
        }
        let mut rows = if words.is_empty() {
            statement.query([bound])?
        } else {
            statement.query(params![bound, words])?
        };
        while let Some(row) = rows.next()? {
            if decisions.len() == PAGE {
                next_before = decisions.last().map(|note: &Decision| note.sequence);
                break;
            }
            let updated_at = row
                .get::<_, String>(5)?
                .parse::<DateTime<Utc>>()
                .map_err(|_| Error::Unavailable)?;
            let author: String = row.get(3)?;
            let previous: String = row.get(10)?;
            let can_revise = user.role == Role::Admin
                || (user.role == Role::Publisher
                    && author == ctx.account
                    && ctx.memberships.get(&author) == Some(&previous));
            decisions.push(Decision {
                can_revise,
                id: row.get(0)?,
                revision: count(row, 1)?,
                sequence: count(row, 2)?,
                author,
                editor: row.get(4)?,
                updated_at,
                title: row.get(6)?,
                body: row.get(7)?,
                rationale: row.get(8)?,
                applies_to: row.get(9)?,
            });
        }
    }
    Ok(Response {
        name: user.name,
        project: ctx.project.to_owned(),
        org: ctx.org.to_owned(),
        account: ctx.account.to_owned(),
        role: user.role,
        sequence,
        audience: user.audience,
        decisions,
        preview,
        next_before,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_schema_installation_allows_retry_and_never_replaces_a_registry() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("projects/project");
        fs::create_dir_all(&project).unwrap();
        let file = project.join("decisions.sqlite3");
        let failed = install(&file, |db| {
            let tx = db.transaction()?;
            tx.execute_batch(
                "CREATE TABLE incomplete(id INTEGER); CREATE TABLE incomplete(id INTEGER);",
            )?;
            tx.commit()?;
            Ok(())
        });
        assert!(matches!(failed, Err(Error::Unavailable)));
        assert!(!file.exists());
        let init = |value: i64| {
            install(&file, |db| {
                db.execute_batch("CREATE TABLE owner(id INTEGER);")?;
                db.execute("INSERT INTO owner VALUES(?)", [value])?;
                Ok(())
            })
        };
        init(42).unwrap();
        assert!(matches!(init(7), Err(Error::Conflict)));
        let db = connect(&file).unwrap();
        assert_eq!(
            db.query_row("SELECT id FROM owner", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            42
        );
    }
}
