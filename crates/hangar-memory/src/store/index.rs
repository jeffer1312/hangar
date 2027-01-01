//! Índice descartável. Todas as operações rodam com a trava do projeto.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};

use hangar_core::fs::atomic_write;

use super::query::{
    CandidateScore, ParsedQuery, QueryTerm, damerau_levenshtein, fts_clause, is_confident,
    parse_query, prefix_upper_bound, score_candidate,
};
use super::{
    ABSENT, Fault, Note, Reading, Store, Unreadable, Validity, open_database, valid_id,
};
use crate::Error;

pub(super) const FILE: &str = "index.sqlite3";
const SCHEMA_VERSION: i32 = 6;
const SCHEMA: &str = "
    CREATE VIRTUAL TABLE notes USING fts5(
        id, title, body, evidence, pinned UNINDEXED, updated UNINDEXED, kind UNINDEXED,
        tokenize='unicode61 remove_diacritics 2'
    );
    CREATE VIRTUAL TABLE notes_vocab USING fts5vocab(notes, row);
    CREATE TABLE links(source TEXT, target TEXT, kind TEXT, PRIMARY KEY(source, target, kind));
    CREATE INDEX incoming ON links(target, source, kind);
    CREATE TABLE names(name TEXT, id TEXT, by_title INTEGER, PRIMARY KEY(name, id));
    CREATE INDEX named ON names(id);
    CREATE TABLE pending(id TEXT PRIMARY KEY);
    CREATE TABLE unreadable(id TEXT PRIMARY KEY, reason TEXT NOT NULL, stamp TEXT);
    PRAGMA user_version=6;
";

pub(super) struct SearchOutcome {
    pub(super) rows: Vec<(String, String)>,
    pub(super) confident: bool,
    pub(super) identifier: bool,
}

struct RawCandidate {
    id: String,
    title: String,
    body: String,
    evidence: Option<String>,
    pinned: bool,
    updated: Option<String>,
    kind: Option<String>,
    backlinks: usize,
    bm25_pos: f64,
    snippet: String,
}

pub(super) fn with_connection<T>(
    store: &Store,
    operation: impl Fn(&mut Connection) -> Result<T, Error>,
) -> Result<T, Error> {
    let path = store.runtime_path(FILE)?;
    // Uma tabela FTS avariada pode falhar só na consulta. Tenta uma vez com índice novo.
    if path.try_exists()?
        && let Ok(result) = recover(store, &path).and_then(|mut db| operation(&mut db))
    {
        return Ok(result);
    }
    operation(&mut rebuild(store)?)
}

pub(super) fn rebuild(store: &Store) -> Result<Connection, Error> {
    let path = store.runtime_path(FILE)?;
    let runtime = store.runtime_dir();
    // Impede que o diário do índice anterior restaure páginas sobre o novo.
    for suffix in ["-journal", "-wal", "-shm"] {
        let sidecar = runtime.join(format!("{FILE}{suffix}"));
        if sidecar.try_exists()? {
            fs::remove_file(sidecar)?;
        }
    }
    atomic_write(&path, &[])?;
    let mut db = open_database(&path, false)?;
    let tx = db.transaction()?;
    tx.execute_batch(SCHEMA)?;
    for id in store.active_ids()? {
        index_current(&tx, store, &id)?;
    }
    tx.commit()?;
    Ok(db)
}

// Antes da troca do Markdown, retirar o resultado antigo e marcar a releitura.
// Mesmo que o processo caia, a versão publicada no disco decide a próxima consulta.
pub(super) fn invalidate(store: &Store, id: &str) -> Result<Vec<String>, Error> {
    with_connection(store, |db| {
        let incoming = backlinks(db, id)?;
        let tx = db.transaction()?;
        tx.execute("INSERT INTO pending VALUES (?)", [id])?;
        tx.execute("DELETE FROM unreadable WHERE id=?", [id])?;
        drop_rows(&tx, id)?;
        tx.commit()?;
        Ok(incoming)
    })
}

/// Remove várias notas do índice em uma única transação antes de alterá-las no disco.
pub(super) fn invalidate_batch(store: &Store, ids: &[String]) -> Result<(), Error> {
    if ids.is_empty() {
        return Ok(());
    }
    with_connection(store, |db| {
        let tx = db.transaction()?;
        for id in ids {
            tx.execute("INSERT OR IGNORE INTO pending VALUES (?)", [id])?;
            tx.execute("DELETE FROM unreadable WHERE id=?", [id])?;
            drop_rows(&tx, id)?;
        }
        tx.commit()?;
        Ok(())
    })
}

/// Indexa um lote recém-publicado em uma única transação SQLite.
pub(super) fn index_batch(store: &Store, notes: &[Note]) -> Result<(), Error> {
    if notes.is_empty() {
        return Ok(());
    }
    with_connection(store, |db| {
        let tx = db.transaction()?;
        for note in notes {
            tx.execute("DELETE FROM pending WHERE id=?", [&note.id])?;
            tx.execute("DELETE FROM unreadable WHERE id=?", [&note.id])?;
            drop_rows(&tx, &note.id)?;
            if note.validity == Validity::Current {
                insert_note(&tx, note)?;
            }
        }
        tx.commit()?;
        Ok(())
    })
}

fn drop_rows(db: &Connection, id: &str) -> Result<(), Error> {
    db.execute("DELETE FROM notes WHERE id=?", [id])?;
    db.execute("DELETE FROM links WHERE source=?", [id])?;
    db.execute("DELETE FROM names WHERE id=?", [id])?;
    Ok(())
}

pub(super) fn unreadable(db: &Connection) -> Result<Vec<Unreadable>, Error> {
    let mut rows = db.prepare("SELECT id, reason FROM unreadable WHERE reason<>? ORDER BY id")?;
    Ok(rows
        .query_map([ABSENT], |row| {
            Ok(Unreadable {
                id: row.get(0)?,
                reason: row.get(1)?,
            })
        })?
        .collect::<Result<_, _>>()?)
}

/// Lê a nota do disco. A ilegível sai da busca e fica anotada com o motivo, sem derrubar as outras.
pub(super) fn read_or_mark(
    db: &Connection,
    store: &Store,
    id: &str,
) -> Result<Option<Note>, Error> {
    let found = match store.inspect(id)? {
        Reading::Unreadable(fault) => {
            drop_rows(db, id)?;
            mark(db, store, id, &fault)?;
            return Ok(None);
        }
        Reading::Missing => {
            drop_rows(db, id)?;
            let fault = Fault {
                reason: ABSENT,
                stamp: Some(ABSENT.to_owned()),
            };
            mark(db, store, id, &fault)?;
            return Ok(None);
        }
        Reading::Note(note) => Some(note),
        Reading::Gone => {
            drop_rows(db, id)?;
            None
        }
    };
    db.execute("DELETE FROM unreadable WHERE id=?", [id])?;
    Ok(found)
}

// Repetir o mesmo defeito não grava nem registra: o aviso sai uma vez por mudança.
fn mark(db: &Connection, store: &Store, id: &str, fault: &Fault) -> Result<(), Error> {
    let known: Option<(String, Option<String>)> = db
        .query_row(
            "SELECT reason, stamp FROM unreadable WHERE id=?",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let same_reason = known.as_ref().is_some_and(|(reason, _)| reason == fault.reason);
    if same_reason && known.is_some_and(|(_, stamp)| stamp == fault.stamp) {
        return Ok(());
    }
    db.execute(
        "INSERT OR REPLACE INTO unreadable VALUES (?, ?, ?)",
        params![id, fault.reason, fault.stamp],
    )?;
    if !same_reason && fault.reason != ABSENT {
        tracing::warn!(
            code = "memory_note_unreadable",
            project = store.project_id().unwrap_or_default(),
            id,
            reason = fault.reason,
            "nota ilegível ficou fora da lista e da busca"
        );
    }
    Ok(())
}

// Só volta a ler a que mudou (no disco ou na revisão publicada) ou cuja falha pode ter passado sozinha.
fn retryable(db: &Connection, store: &Store) -> Result<Vec<String>, Error> {
    let marked = db
        .prepare("SELECT id, reason, stamp FROM unreadable")?
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(marked
        .into_iter()
        .filter(|(id, reason, stamp)| stamp.is_none() || *stamp != store.fault_stamp(id, reason))
        .map(|(id, ..)| id)
        .collect())
}

/// As mais novas, com as fixadas antes; o relatório do Sonho não é assunto do projeto.
pub(super) fn newest(db: &Connection, limit: usize) -> Result<Vec<String>, Error> {
    let mut rows = db.prepare_cached(
        "SELECT id FROM notes WHERE NOT (id LIKE 'sessions/dream-%' AND coalesce(evidence, '') LIKE 'Sonho %')
         ORDER BY pinned DESC, updated DESC, id LIMIT ?",
    )?;
    Ok(rows.query_map([limit as i64], |row| row.get(0))?.collect::<Result<_, _>>()?)
}

/// A nota que atende por um nome: a do arquivo vence a do título; no empate, a de menor ID.
const NAMED: &str = "SELECT id FROM names WHERE name=links.target ORDER BY by_title, id LIMIT 1";

pub(super) fn backlinks(db: &Connection, id: &str) -> Result<Vec<String>, Error> {
    let mut rows = db.prepare_cached(&format!(
        "SELECT source FROM links WHERE target=?1 AND kind='link'
         UNION SELECT source FROM links WHERE kind='name' AND source<>?1
            AND target IN (SELECT name FROM names WHERE id=?1) AND ({NAMED})=?1
         ORDER BY source"
    ))?;
    Ok(rows
        .query_map([id], |row| row.get::<_, String>(0))?
        .collect::<Result<_, _>>()?)
}

pub(super) fn ids(db: &Connection) -> Result<std::collections::HashSet<String>, Error> {
    Ok(db.prepare_cached("SELECT id FROM notes")?.query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?)
}

/// As notas citadas por `[[nome]]`. O nome sem nota fica de fora e passa a valer quando ela existir.
pub(super) fn named_links(db: &Connection, id: &str) -> Result<Vec<String>, Error> {
    let mut rows = db.prepare_cached(&format!("SELECT DISTINCT ({NAMED}) FROM links WHERE source=? AND kind='name'"))?;
    Ok(rows
        .query_map([id], |row| row.get::<_, Option<String>>(0))?
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .flatten()
        .filter(|target| target != id)
        .collect())
}

/// As notas vigentes, sem os resumos de sessão.
pub(super) fn note_heads(db: &Connection) -> Result<Vec<super::NoteHead>, Error> {
    let mut rows = db.prepare_cached("SELECT id, title, kind FROM notes WHERE kind <> 'summary' ORDER BY id")?;
    Ok(rows
        .query_map([], |row| Ok(super::NoteHead { id: row.get(0)?, title: row.get(1)?, kind: row.get(2)? }))?
        .collect::<Result<_, _>>()?)
}

/// Todas as ligações do lugar, `(de, para)`, inclusive as de `[[nome]]`; só entre notas que existem.
pub(super) fn all_links(db: &Connection) -> Result<Vec<(String, String)>, Error> {
    let mut rows = db.prepare_cached(&format!(
        "SELECT source, target FROM links WHERE kind='link' AND target IN (SELECT id FROM notes)
         UNION SELECT source, ({NAMED}) AS named FROM links WHERE kind='name' AND named IS NOT NULL
         ORDER BY 1, 2"
    ))?;
    Ok(rows
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?)
}

pub(super) fn search(
    db: &Connection,
    query_str: &str,
    limit: usize,
) -> Result<SearchOutcome, Error> {
    if query_str.is_empty() {
        let mut rows =
            db.prepare("SELECT id FROM notes ORDER BY pinned DESC, updated DESC, id LIMIT ?")?;
        let items = rows
            .query_map([limit as i64], |row| Ok((row.get(0)?, String::new())))?
            .collect::<Result<Vec<_>, _>>()?;
        return Ok(SearchOutcome {
            rows: items,
            confident: true,
            identifier: false,
        });
    }

    let mut parsed = parse_query(query_str);
    if parsed.terms.is_empty() {
        return Ok(SearchOutcome {
            rows: Vec::new(),
            confident: false,
            identifier: false,
        });
    }

    let total_docs: usize = db.query_row("SELECT count(*) FROM notes", [], |row| {
        row.get::<_, i64>(0)
    })? as usize;
    if total_docs == 0 {
        return Ok(SearchOutcome {
            rows: Vec::new(),
            confident: false,
            identifier: parsed.whole_identifier,
        });
    }

    populate_idf_and_fuzzy(db, total_docs, &mut parsed)?;

    let searchable: Vec<&QueryTerm> = parsed.terms.iter().filter(|t| t.df > 0).collect();
    if searchable.is_empty() {
        return Ok(SearchOutcome {
            rows: Vec::new(),
            confident: false,
            identifier: parsed.whole_identifier,
        });
    }

    let mut candidates = HashMap::<String, RawCandidate>::new();

    // Camada 1: todos os termos encontrados no índice (AND)
    let and_match = searchable
        .iter()
        .map(|t| fts_clause(t))
        .collect::<Vec<_>>()
        .join(" AND ");
    // O teto fixo não pode cortar abaixo do que o chamador pediu.
    collect_candidates(db, &and_match, limit.max(40), None, &mut candidates)?;

    // Camada 2: quorum relaxado (OR) quando o AND não cobre bem a consulta ou há termos ausentes
    let want_relaxed = candidates.len() < limit.saturating_mul(3).max(20)
        || searchable.len() < parsed.terms.len();
    if want_relaxed && searchable.len() > 1 {
        let or_match = searchable
            .iter()
            .map(|t| fts_clause(t))
            .collect::<Vec<_>>()
            .join(" OR ");
        collect_candidates(db, &or_match, limit.max(60), None, &mut candidates)?;
    }

    // O bônus de ID exato só alcança quem passou pelo LIMIT do BM25.
    let exact = parsed.raw_trimmed.as_str();
    if valid_id(exact) && !candidates.contains_key(exact) {
        collect_candidates(db, &and_match, 1, Some(exact), &mut candidates)?;
    }

    if candidates.is_empty() {
        return Ok(SearchOutcome {
            rows: Vec::new(),
            confident: false,
            identifier: parsed.whole_identifier,
        });
    }

    let now_ts = chrono::Utc::now().timestamp();
    let mut ranked: Vec<CandidateScore> = candidates
        .into_values()
        .map(|cand| {
            score_candidate(
                &parsed,
                cand.id,
                &cand.title,
                &cand.body,
                cand.evidence.as_deref(),
                cand.pinned,
                cand.kind.as_deref(),
                cand.updated.as_deref(),
                cand.backlinks,
                now_ts,
                cand.bm25_pos,
                cand.snippet,
            )
        })
        .collect();
    ranked.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.id.cmp(&b.id)));

    let confident = is_confident(&parsed, &ranked);
    let identifier = parsed.whole_identifier
        || ranked.first().is_some_and(|top| top.exact_id);
    let rows = ranked
        .into_iter()
        .take(limit)
        .map(|c| (c.id, c.snippet))
        .collect();

    Ok(SearchOutcome {
        rows,
        confident,
        identifier,
    })
}

/// Em quantas notas cada palavra do texto aparece; as que não aparecem ou não dizem nada ficam de fora.
pub(super) fn word_counts(db: &Connection, text: &str) -> Result<Vec<(String, usize)>, Error> {
    let mut exact = db.prepare("SELECT doc FROM notes_vocab WHERE term = ?")?;
    let mut counts = Vec::new();
    for word in super::query::content_words(text) {
        match exact.query_row([&word], |row| row.get::<_, i64>(0)) {
            Ok(count) if count > 0 => counts.push((word, usize::try_from(count).unwrap_or(usize::MAX))),
            Ok(_) | Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(counts)
}

fn populate_idf_and_fuzzy(
    db: &Connection,
    total_docs: usize,
    parsed: &mut ParsedQuery,
) -> Result<(), Error> {
    let mut exact_stmt = db.prepare("SELECT doc FROM notes_vocab WHERE term = ?")?;
    let mut prefix_stmt = db.prepare(
        "SELECT COALESCE(MAX(doc), 0) FROM notes_vocab WHERE term >= ? AND term < ?",
    )?;
    let mut range_stmt =
        db.prepare("SELECT term, doc FROM notes_vocab WHERE term >= ? AND term < ?")?;

    let n = total_docs as f64;
    for item in &mut parsed.terms {
        let mut df: usize = match exact_stmt.query_row([&item.term], |row| row.get::<_, i64>(0)) {
            Ok(v) => v.max(0) as usize,
            Err(rusqlite::Error::QueryReturnedNoRows) => 0,
            Err(err) => return Err(err.into()),
        };

        if let Some(stem) = &item.stem
            && let Some(hi) = prefix_upper_bound(stem)
        {
            let stem_df: i64 =
                prefix_stmt.query_row(params![stem, hi], |row| row.get::<_, i64>(0))?;
            df = df.max(stem_df.max(0) as usize);
        }

        // O vocabulário guarda a dobra do FTS5, que tira acentos que a do Rust mantém (`ě`).
        if df == 0 {
            let matched: i64 = db.query_row(
                "SELECT count(*) FROM notes WHERE notes MATCH ?",
                [fts_clause(item)],
                |row| row.get(0),
            )?;
            df = matched.max(0) as usize;
        }

        if df == 0 && item.term.chars().count() >= 5 && !item.term.chars().any(|c| c.is_ascii_digit())
        {
            let max_dist = if item.term.chars().count() < 8 { 1 } else { 2 };
            let prefix: String = item.term.chars().take(2).collect();
            if let Some(hi) = prefix_upper_bound(&prefix) {
                let mut matches: Vec<(usize, usize, String)> = Vec::new();
                let mut rows = range_stmt.query(params![prefix, hi])?;
                while let Some(row) = rows.next()? {
                    let cand: String = row.get(0)?;
                    let cand_df = row.get::<_, i64>(1)?.max(0) as usize;
                    if cand.chars().count().abs_diff(item.term.chars().count()) > max_dist {
                        continue;
                    }
                    let d = damerau_levenshtein(&item.term, &cand, max_dist);
                    if (1..=max_dist).contains(&d) {
                        matches.push((d, cand_df, cand));
                    }
                }
                matches.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
                for (_, cand_df, cand) in matches.into_iter().take(3) {
                    df = df.max(cand_df);
                    item.fuzzy.push(cand);
                }
            }
        }

        item.df = df;
        item.idf = ((n + 1.0) / (df as f64 + 0.5)).ln() + 1.0;
    }
    Ok(())
}

fn collect_candidates(
    db: &Connection,
    fts_expr: &str,
    cap: usize,
    exact_id: Option<&str>,
    out: &mut HashMap<String, RawCandidate>,
) -> Result<(), Error> {
    let mut stmt = db.prepare(
        "SELECT id, title, body, evidence, pinned, updated, kind,
                (SELECT COUNT(*) FROM links WHERE target = notes.id),
                -bm25(notes, 10, 6, 1.5, 1),
                snippet(notes, -1, '', '', ' … ', 26)
         FROM notes WHERE notes MATCH ?1 AND (?3 IS NULL OR id = ?3)
         ORDER BY bm25(notes, 10, 6, 1.5, 1), updated DESC, id
         LIMIT ?2",
    )?;
    let mut rows = stmt.query(params![fts_expr, cap as i64, exact_id])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let bm25_pos = row.get::<_, f64>(8)?.max(0.0);
        let replace = out
            .get(&id)
            .is_none_or(|existing| bm25_pos > existing.bm25_pos);
        if replace {
            out.insert(
                id.clone(),
                RawCandidate {
                    id,
                    title: row.get(1)?,
                    body: row.get(2)?,
                    evidence: row.get(3)?,
                    pinned: row.get::<_, bool>(4)?,
                    updated: row.get(5)?,
                    kind: row.get(6)?,
                    backlinks: row.get::<_, i64>(7)?.max(0) as usize,
                    bm25_pos,
                    snippet: row.get(9)?,
                },
            );
        }
    }
    Ok(())
}

fn recover(store: &Store, path: &Path) -> Result<Connection, Error> {
    let mut db = open_database(path, false)?;
    if db.query_row("PRAGMA user_version", [], |row| row.get::<_, i32>(0))? != SCHEMA_VERSION {
        return Err(Error::Unavailable);
    }
    let pending = db
        .prepare("SELECT id FROM pending")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let retry = retryable(&db, store)?;
    if !pending.is_empty() || !retry.is_empty() {
        let tx = db.transaction()?;
        for id in pending.iter().chain(retry.iter().filter(|id| !pending.contains(*id))) {
            index_current(&tx, store, id)?;
        }
        // Sem pendente, o DELETE gravaria o arquivo à toa e mudaria o carimbo do índice.
        if !pending.is_empty() {
            tx.execute("DELETE FROM pending", [])?;
        }
        tx.commit()?;
    }
    Ok(db)
}

fn index_current(db: &Connection, store: &Store, id: &str) -> Result<(), Error> {
    match read_or_mark(db, store, id)? {
        Some(note) if note.validity == Validity::Current => insert_note(db, &note),
        _ => Ok(()),
    }
}

fn insert_note(db: &Connection, note: &Note) -> Result<(), Error> {
    let kind = match note.kind {
        super::Kind::Decision => "decision",
        super::Kind::Solution => "solution",
        super::Kind::Note => "note",
        super::Kind::Summary => "summary",
        super::Kind::Inbox => "inbox",
    };
    db.execute(
        "INSERT INTO notes VALUES (?, ?, ?, ?, ?, ?, ?)",
        params![
            note.id,
            note.title,
            note.body,
            note.evidence,
            note.pinned,
            note.updated_at.to_rfc3339(),
            kind
        ],
    )?;
    for target in note.relations() {
        db.execute(
            "INSERT INTO links VALUES (?, ?, 'link')",
            params![note.id, target],
        )?;
    }
    for name in note.named_targets() {
        db.execute("INSERT INTO links VALUES (?, ?, 'name')", params![note.id, name])?;
    }
    let file = note.id.rsplit('/').next().unwrap_or(&note.id);
    for (name, by_title) in [(super::slug_of(file), false), (super::slug_of(&note.title), true)] {
        if let Some(name) = name {
            db.execute("INSERT OR IGNORE INTO names VALUES (?, ?, ?)", params![name, note.id, by_title])?;
        }
    }
    Ok(())
}
