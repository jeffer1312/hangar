//! Endereços e avisos de webhook no mesmo SQLite das tarefas: a fila de cada tarefa mora aqui, e o `next_run_at` dela
//! é sempre a menor hora pendente desta tabela. As horas são milissegundos UTC, que ordenam como número.
use std::collections::BTreeMap;

use chrono::{DateTime, TimeZone, Utc};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use hangar_task_cards::TAG_PREFIX;

use crate::card::{self, Shown};
use crate::webhook::{Fields, Filter, FilterValue, HIDDEN, Kept, Notice, Op, render, render_label, render_name, render_shown, secret_field};
use crate::{Error, Status, Target, Task};

const KEPT_ROWS: i64 = 100;
/// Quem tem só o endereço não tira da lista o que importa.
const KEPT_UNSIGNED: i64 = 20;
const QUEUE_LIMIT: i64 = 100;
const RUNS_PER_HOUR: i64 = 10;
/// Prazo da caixa do serviço com folga: a entrega não confirmada volta dentro dele.
const SEALED_MEMORY: i64 = 48 * 3_600_000;
const REPLAY_MEMORY: i64 = 7 * 24 * 3_600_000;
/// Conversas lembradas por tarefa; além disso sai a usada há mais tempo.
const KEPT_THREADS: i64 = 500;

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS webhook_endpoints (
    task_id TEXT PRIMARY KEY, token_hash TEXT NOT NULL, secret BLOB NOT NULL,
    previous_secret BLOB, rotated_at INTEGER, dropped TEXT NOT NULL DEFAULT '{}',
    github TEXT, problem TEXT);
CREATE TABLE IF NOT EXISTS webhook_deliveries (
    seq INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT NOT NULL, received_at INTEGER NOT NULL,
    outcome TEXT NOT NULL, reason TEXT, detail TEXT, count INTEGER NOT NULL DEFAULT 1, event TEXT,
    coalesce_key TEXT, due_at INTEGER, retries INTEGER NOT NULL DEFAULT 0, run_at INTEGER, session TEXT, request TEXT);
CREATE INDEX IF NOT EXISTS webhook_deliveries_task ON webhook_deliveries(task_id, outcome, due_at);
CREATE TABLE IF NOT EXISTS webhook_seen (
    task_id TEXT NOT NULL, key TEXT NOT NULL, seq INTEGER, expires_at INTEGER NOT NULL, PRIMARY KEY (task_id, key));
CREATE INDEX IF NOT EXISTS webhook_seen_expires ON webhook_seen(expires_at);
CREATE INDEX IF NOT EXISTS webhook_seen_seq ON webhook_seen(seq);
CREATE TABLE IF NOT EXISTS webhook_threads (
    task_id TEXT NOT NULL, key TEXT NOT NULL, target TEXT NOT NULL, used_at INTEGER NOT NULL, PRIMARY KEY (task_id, key));
DELETE FROM webhook_endpoints WHERE task_id NOT IN (SELECT id FROM scheduled_tasks);
DELETE FROM webhook_deliveries WHERE task_id NOT IN (SELECT id FROM scheduled_tasks);
DELETE FROM webhook_seen WHERE task_id NOT IN (SELECT id FROM scheduled_tasks);
DELETE FROM webhook_threads WHERE task_id NOT IN (SELECT id FROM scheduled_tasks);
";

/// O endereço de uma tarefa; o token só existe aqui como hash, e o segredo, cifrado.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub token_hash: String,
    pub secret: Vec<u8>,
}

/// O webhook que o Hangar cadastrou no GitHub: a segunda vez atualiza o mesmo.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GithubHook {
    pub repo: String,
    pub hook: u64,
}

#[derive(Clone, Debug)]
pub struct EndpointRow {
    pub task_id: String,
    pub endpoint: Endpoint,
    pub github: Option<GithubHook>,
    /// Por que este endereço não recebe agora.
    pub problem: Option<String>,
    /// A chegada do último aviso aceito.
    pub last_at: Option<String>,
}

/// Avisos que o serviço descartou desde que o endereço foi criado, por motivo.
pub type Dropped = BTreeMap<String, u64>;

/// Uma entrega da caixa do serviço. `notice` nulo: a cifra não abriu, e nunca vai abrir.
#[derive(Clone, Debug)]
pub struct Arrival {
    pub task_id: String,
    pub received_at: DateTime<Utc>,
    /// Do conteúdo cifrado: a mesma entrega repetida pelo serviço tem o mesmo, e o id dele pode voltar após um restauro.
    pub fingerprint: String,
    pub notice: Option<Notice>,
}

/// Uma linha de "Avisos recebidos".
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DeliveryRow {
    pub id: i64,
    pub received_at: String,
    /// `waiting`, `dispatching`, `sent`, `failed`, `uncertain`, `ignored` ou `lost`.
    pub outcome: String,
    pub reason: Option<String>,
    pub detail: Option<String>,
    /// Mais de um só nos perdidos, que o serviço conta sem guardar.
    pub count: u64,
    pub event: Option<String>,
    pub session: Option<String>,
}

fn db<T>(result: rusqlite::Result<T>) -> Result<T, Error> {
    result.map_err(|_| Error::unavailable())
}

fn instant(millis: i64) -> Option<DateTime<Utc>> {
    Utc.timestamp_millis_opt(millis).single()
}

pub(crate) fn no_endpoint() -> Error {
    Error {
        status: 409,
        code: "scheduled_webhook_no_endpoint",
        message: "Esta tarefa ainda não tem endereço de webhook. Troque o endereço e o segredo para criar um.".into(),
    }
}

pub(crate) fn set_endpoint(tx: &Transaction<'_>, task_id: &str, endpoint: &Endpoint) -> Result<(), Error> {
    db(tx.execute(
        "INSERT INTO webhook_endpoints(task_id, token_hash, secret) VALUES(?1, ?2, ?3)
         ON CONFLICT(task_id) DO UPDATE SET token_hash=excluded.token_hash, secret=excluded.secret, problem=NULL",
        params![task_id, endpoint.token_hash, endpoint.secret],
    ))?;
    Ok(())
}

/// O segredo anterior continua valendo para o que chegou à caixa antes da troca.
pub(crate) fn rotate(tx: &Transaction<'_>, task_id: &str, endpoint: &Endpoint, now: DateTime<Utc>) -> Result<(), Error> {
    db(tx.execute(
        "UPDATE webhook_endpoints SET previous_secret=secret, rotated_at=?2 WHERE task_id=?1",
        params![task_id, now.timestamp_millis()],
    ))?;
    set_endpoint(tx, task_id, endpoint)
}

pub(crate) fn has_endpoint(connection: &Connection, task_id: &str) -> Result<bool, Error> {
    db(connection.query_row("SELECT EXISTS(SELECT 1 FROM webhook_endpoints WHERE task_id=?1)", [task_id], |row| row.get(0)))
}

pub(crate) fn endpoints(connection: &Connection) -> Result<Vec<EndpointRow>, Error> {
    let mut statement = db(connection.prepare(
        "SELECT task_id, token_hash, secret, github, problem,
         (SELECT MAX(received_at) FROM webhook_deliveries d WHERE d.task_id=e.task_id AND outcome NOT IN ('ignored','lost'))
         FROM webhook_endpoints e ORDER BY task_id",
    ))?;
    let rows = db(statement.query_map([], |row| {
        Ok(EndpointRow {
            task_id: row.get(0)?,
            endpoint: Endpoint { token_hash: row.get(1)?, secret: row.get(2)? },
            github: row.get::<_, Option<String>>(3)?.and_then(|text| serde_json::from_str(&text).ok()),
            problem: row.get(4)?,
            last_at: row.get::<_, Option<i64>>(5)?.and_then(instant).map(|at| at.to_rfc3339()),
        })
    }))?;
    db(rows.collect())
}

pub(crate) fn set_problem(tx: &Transaction<'_>, task_id: &str, problem: Option<&str>) -> Result<(), Error> {
    db(tx.execute("UPDATE webhook_endpoints SET problem=?2 WHERE task_id=?1", params![task_id, problem]))?;
    Ok(())
}

pub(crate) fn set_github(tx: &Transaction<'_>, task_id: &str, github: &GithubHook) -> Result<(), Error> {
    let github = serde_json::to_string(github).map_err(|_| Error::unavailable())?;
    db(tx.execute("UPDATE webhook_endpoints SET github=?2 WHERE task_id=?1", [task_id, &github]))?;
    Ok(())
}

/// Tudo o que é do webhook sai com a tarefa ou com a troca para outro gatilho.
pub(crate) fn forget(tx: &Transaction<'_>, task_id: &str) -> Result<(), Error> {
    for table in ["webhook_endpoints", "webhook_deliveries", "webhook_seen", "webhook_threads"] {
        db(tx.execute(&format!("DELETE FROM {table} WHERE task_id=?1"), [task_id]))?;
    }
    Ok(())
}

pub(crate) fn forget_threads(tx: &Transaction<'_>, task_id: &str) -> Result<(), Error> {
    db(tx.execute("DELETE FROM webhook_threads WHERE task_id=?1", [task_id]))?;
    Ok(())
}

/// A menor hora pendente. Passado o teto por hora, a fila espera em vez de perder.
pub(crate) fn next_due(connection: &Connection, task: &Task) -> Result<Option<String>, Error> {
    if !task.input.enabled {
        return Ok(None);
    }
    let due: Option<i64> = db(connection.query_row(
        "SELECT MIN(due_at) FROM webhook_deliveries WHERE task_id=?1 AND outcome='waiting'",
        [&task.id],
        |row| row.get(0),
    ))?;
    let Some(due) = due else { return Ok(None) };
    let oldest_of_quota: Option<i64> = db(connection
        .query_row(
            "SELECT run_at FROM webhook_deliveries WHERE task_id=?1 AND run_at IS NOT NULL ORDER BY run_at DESC LIMIT 1 OFFSET ?2",
            params![task.id, RUNS_PER_HOUR - 1],
            |row| row.get(0),
        )
        .optional())?;
    let at = oldest_of_quota.map_or(due, |run| due.max(run + 3_600_000));
    Ok(instant(at).map(|at| at.to_rfc3339()))
}

struct Entry<'a> {
    outcome: &'a str,
    reason: Option<&'a str>,
    detail: Option<String>,
    count: u64,
    event: Option<String>,
    coalesce_key: Option<String>,
    due_at: Option<i64>,
    request: Option<String>,
}

impl Entry<'_> {
    fn ignored(reason: &str) -> Entry<'_> {
        Entry { outcome: "ignored", reason: Some(reason), detail: None, count: 1, event: None, coalesce_key: None, due_at: None, request: None }
    }
}

fn insert(tx: &Transaction<'_>, task_id: &str, received_at: i64, entry: Entry<'_>) -> Result<i64, Error> {
    db(tx.execute(
        "INSERT INTO webhook_deliveries(task_id, received_at, outcome, reason, detail, count, event, coalesce_key, due_at, request)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![task_id, received_at, entry.outcome, entry.reason, entry.detail, entry.count as i64, entry.event, entry.coalesce_key, entry.due_at, entry.request],
    ))?;
    Ok(tx.last_insert_rowid())
}

/// Os pendentes, os que contam no teto por hora, o último aceito e o do "Executar agora" nunca saem: o que os filtros
/// ignoram não os empurra.
pub(crate) fn prune(tx: &Transaction<'_>, task_id: &str, now: i64) -> Result<(), Error> {
    db(tx.execute(
        "DELETE FROM webhook_deliveries WHERE task_id=?1 AND reason='signature' AND seq NOT IN
         (SELECT seq FROM webhook_deliveries WHERE task_id=?1 AND reason='signature' ORDER BY seq DESC LIMIT ?2)",
        params![task_id, KEPT_UNSIGNED],
    ))?;
    db(tx.execute(
        "DELETE FROM webhook_deliveries WHERE task_id=?1 AND outcome NOT IN ('waiting','dispatching') AND COALESCE(run_at, 0) < ?3
         AND seq NOT IN (SELECT seq FROM webhook_deliveries WHERE task_id=?1 ORDER BY seq DESC LIMIT ?2)
         AND seq IS NOT (SELECT MAX(seq) FROM webhook_deliveries WHERE task_id=?1 AND outcome NOT IN ('ignored','lost'))
         AND seq IS NOT (SELECT MAX(seq) FROM webhook_deliveries WHERE task_id=?1 AND request IS NOT NULL)",
        params![task_id, KEPT_ROWS, now - 3_600_000],
    ))?;
    expire(tx, now)
}

/// O conteúdo de aviso já tratado fica 7 dias, em qualquer tarefa.
pub(crate) fn expire(tx: &Transaction<'_>, now: i64) -> Result<(), Error> {
    db(tx.execute(
        "UPDATE webhook_deliveries SET request=NULL WHERE request IS NOT NULL AND outcome NOT IN ('waiting','dispatching') AND received_at < ?1",
        [now - REPLAY_MEMORY],
    ))?;
    Ok(())
}

fn seen(tx: &Transaction<'_>, task_id: &str, key: &str) -> Result<bool, Error> {
    db(tx.query_row("SELECT EXISTS(SELECT 1 FROM webhook_seen WHERE task_id=?1 AND key=?2)", [task_id, key], |row| row.get(0)))
}

fn remember(tx: &Transaction<'_>, task_id: &str, key: &str, seq: Option<i64>, expires_at: i64) -> Result<(), Error> {
    db(tx.execute(
        "INSERT OR REPLACE INTO webhook_seen(task_id, key, seq, expires_at) VALUES(?1, ?2, ?3, ?4)",
        params![task_id, key, seq, expires_at],
    ))?;
    Ok(())
}

fn described(filter: &Filter) -> String {
    let value = match &filter.value {
        None => String::new(),
        Some(_) if secret_field(&filter.path) => HIDDEN.into(),
        Some(FilterValue::One(value)) => value.clone(),
        Some(FilterValue::Many(values)) => values.join(", "),
    };
    let op = match filter.op {
        Op::Eq => "eq",
        Op::Ne => "ne",
        Op::In => "in",
        Op::StartsWith => "starts_with",
        Op::Exists => "exists",
    };
    format!("{} {op} {value}", filter.path).trim_end().to_owned()
}

/// O nome do evento para a lista: é texto do remetente, curto e sem controle.
fn event_of(fields: &Fields<'_>) -> Option<String> {
    let event = fields.text("headers.x-github-event").or_else(|| fields.text("body.event"))?;
    let action = fields.text("body.action").map(|action| format!(" · {action}")).unwrap_or_default();
    Some(format!("{event}{action}").chars().filter(|c| !c.is_control()).take(80).collect())
}

/// Grava a chegada. `task` nulo: a linha da tarefa não se lê nesta versão. Devolve se a fila mudou.
pub(crate) fn accept(
    tx: &Transaction<'_>,
    task: Option<&Task>,
    arrival: &Arrival,
    unseal: &dyn Fn(&[u8]) -> Option<Vec<u8>>,
    now: DateTime<Utc>,
) -> Result<bool, Error> {
    let (id, now, received_at) = (arrival.task_id.as_str(), now.timestamp_millis(), arrival.received_at.timestamp_millis());
    db(tx.execute("DELETE FROM webhook_seen WHERE expires_at<=?1", [now]))?;
    let sealed_key = format!("sealed:{}", arrival.fingerprint);
    if seen(tx, id, &sealed_key)? {
        return Ok(false);
    }
    remember(tx, id, &sealed_key, None, now + SEALED_MEMORY)?;
    let (entry, replay) = judge(tx, task, arrival, unseal, now)?;
    let queued = entry.outcome == "waiting";
    let seq = insert(tx, id, received_at, entry)?;
    if let Some(replay) = replay {
        remember(tx, id, &replay, Some(seq), now + REPLAY_MEMORY)?;
    }
    prune(tx, id, now)?;
    Ok(queued)
}

fn replay_id(value: &str) -> String {
    format!("replay:{}", hangar_core::ids::sha256_hex(value.as_bytes()))
}

/// A linha a gravar e, no aviso que entra na fila, a chave que ignora o reenvio dele.
fn judge(
    tx: &Transaction<'_>,
    task: Option<&Task>,
    arrival: &Arrival,
    unseal: &dyn Fn(&[u8]) -> Option<Vec<u8>>,
    now: i64,
) -> Result<(Entry<'static>, Option<String>), Error> {
    let id = arrival.task_id.as_str();
    let unreadable = |detail: &str| (Entry { outcome: "lost", detail: Some(detail.into()), ..Entry::ignored("unreadable") }, None);
    let Some(task) = task else { return Ok(unreadable("task")) };
    let (Some(trigger), Some(notice)) = (task.input.schedule.webhook(), arrival.notice.as_ref()) else { return Ok(unreadable("cipher")) };
    if let Some(signature) = &trigger.signature {
        let (secret, previous, rotated_at): (Vec<u8>, Option<Vec<u8>>, Option<i64>) = db(tx
            .query_row("SELECT secret, previous_secret, rotated_at FROM webhook_endpoints WHERE task_id=?1", [id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .optional())?
        .ok_or_else(no_endpoint)?;
        let Some(secret) = unseal(&secret) else { return Ok(unreadable("secret")) };
        let before_rotation = rotated_at.is_some_and(|at| arrival.received_at.timestamp_millis() < at);
        let signed = notice.signed_by(signature, &secret)
            || (before_rotation && previous.and_then(|sealed| unseal(&sealed)).is_some_and(|secret| notice.signed_by(signature, &secret)));
        if !signed {
            return Ok((Entry::ignored("signature"), None));
        }
    }
    let mut kept = notice.read();
    let fields = Fields::new(&kept);
    let event = event_of(&fields);
    let ignored = |reason: &'static str, detail: Option<String>| (Entry { event: event.clone(), detail, ..Entry::ignored(reason) }, None);
    if !task.input.enabled {
        return Ok(ignored("disabled", None));
    }
    if let Some(filter) = fields.unmatched(&trigger.filters) {
        return Ok(ignored("filter", Some(described(filter))));
    }
    let replay = trigger.replay_key.as_deref().and_then(|path| fields.text(path)).map(|value| replay_id(&value));
    if let Some(replay) = &replay
        && seen(tx, id, replay)?
    {
        return Ok(ignored("duplicate", None));
    }
    // Só o hash: o campo pode ser um cabeçalho com credencial.
    let window = trigger.coalesce.as_ref()
        .and_then(|join| Some((hangar_core::ids::sha256_hex(fields.text(&join.key)?.as_bytes()), i64::from(join.minutes) * 60_000)));
    kept.drop_secrets();
    let request = serde_json::to_string(&kept).map_err(|_| Error::unavailable())?;
    if let Some((key, _)) = &window {
        // Janela vencida ou aviso já tentado não muda de conteúdo.
        let open: Option<i64> = db(tx
            .query_row(
                "SELECT seq FROM webhook_deliveries WHERE task_id=?1 AND outcome='waiting' AND coalesce_key=?2 AND retries=0 AND due_at>?3",
                params![id, key, now],
                |row| row.get(0),
            )
            .optional())?;
        if let Some(seq) = open {
            db(tx.execute("UPDATE webhook_deliveries SET request=?2, event=?3 WHERE seq=?1", params![seq, request, event]))?;
            if let Some(replay) = &replay {
                remember(tx, id, replay, Some(seq), now + REPLAY_MEMORY)?;
            }
            return Ok(ignored("coalesced", None));
        }
    }
    let waiting: i64 = db(tx.query_row("SELECT COUNT(*) FROM webhook_deliveries WHERE task_id=?1 AND outcome='waiting'", [id], |row| row.get(0)))?;
    if waiting >= QUEUE_LIMIT {
        return Ok(ignored("queue_full", None));
    }
    let (coalesce_key, wait) = window.map_or((None, 0), |(key, wait)| (Some(key), wait));
    let entry = Entry { outcome: "waiting", reason: None, detail: None, count: 1, event, coalesce_key, due_at: Some(now + wait), request: Some(request) };
    Ok((entry, replay))
}

/// Compara com o total já visto; total menor é endereço recriado no serviço.
pub(crate) fn note_dropped(tx: &Transaction<'_>, task_id: &str, totals: &Dropped, now: DateTime<Utc>) -> Result<bool, Error> {
    let stored: Option<String> = db(tx.query_row("SELECT dropped FROM webhook_endpoints WHERE task_id=?1", [task_id], |row| row.get(0)).optional())?;
    let Some(stored) = stored else { return Ok(false) };
    let known: Dropped = serde_json::from_str(&stored).unwrap_or_default();
    if known == *totals {
        return Ok(false);
    }
    for (reason, total) in totals {
        let before = known.get(reason).copied().unwrap_or(0);
        let new = if *total < before { *total } else { total - before };
        if new > 0 {
            // Uma linha por motivo, com a soma: quem só tem o endereço não enche a lista passando do limite.
            let listed: i64 = db(tx.query_row(
                "SELECT COALESCE(SUM(count), 0) FROM webhook_deliveries WHERE task_id=?1 AND outcome='lost' AND reason=?2",
                [task_id, reason],
                |row| row.get(0),
            ))?;
            db(tx.execute("DELETE FROM webhook_deliveries WHERE task_id=?1 AND outcome='lost' AND reason=?2", [task_id, reason]))?;
            let count = listed.unsigned_abs() + new;
            insert(tx, task_id, now.timestamp_millis(), Entry { outcome: "lost", count, ..Entry::ignored(reason) })?;
        }
    }
    let body = serde_json::to_string(totals).map_err(|_| Error::unavailable())?;
    db(tx.execute("UPDATE webhook_endpoints SET dropped=?2 WHERE task_id=?1", [task_id, &body]))?;
    prune(tx, task_id, now.timestamp_millis())?;
    Ok(true)
}

/// O que o aviso decide numa execução.
pub(crate) struct Filled {
    pub prompt: String,
    /// O `session_name` com os valores do aviso, ainda sem sanear.
    pub session_name: Option<String>,
    /// A chave da conversa que os avisos com o mesmo `continue_by` dividem.
    pub thread: Option<String>,
    pub card: Shown,
}

fn filled(task: &Task, request: &str) -> Result<Filled, Error> {
    let kept: Kept = serde_json::from_str(request).map_err(|_| Error::unavailable())?;
    let (fields, tag) = (Fields::new(&kept), format!("{TAG_PREFIX}{}", hangar_core::ids::random_hex(6)));
    let (session_name, thread) = match &task.input.target {
        Target::New { session_name, .. } => {
            let path = task.input.schedule.webhook().and_then(|trigger| trigger.continue_by.as_deref());
            let value = path.and_then(|path| Some((path, fields.text(path).filter(|value| !value.is_empty())?)));
            (
                session_name.as_deref().map(|name| render_name(name, &fields)),
                // Só o hash, como nas outras chaves; o caminho entra porque o mesmo valor noutro campo é outro assunto.
                value.map(|(path, value)| hangar_core::ids::sha256_hex(format!("{path}\0{value}").as_bytes())),
            )
        }
        Target::Session { .. } => (None, None),
    };
    let prompt = render(&task.input.prompt, &fields, &tag);
    let secrets = fields.hidden_values();
    let label = |template: &Option<String>, limit| template.as_deref().and_then(|template| card::label(&render_label(template, &fields, &secrets), limit));
    let card = Shown {
        text: render_shown(&task.input.prompt, &fields, &secrets),
        step: label(&task.input.card.step, card::STEP_LIMIT),
        title: label(&task.input.card.title, card::TITLE_LIMIT),
        tag: prompt.contains(tag.as_str()).then_some(tag),
    };
    Ok(Filled { prompt, session_name, thread, card })
}

/// A conversa que atende os avisos desta chave; vínculo que esta versão não lê vale como nenhum.
pub(crate) fn thread(tx: &Transaction<'_>, task_id: &str, key: &str) -> Result<Option<Target>, Error> {
    let target: Option<String> = db(tx
        .query_row("SELECT target FROM webhook_threads WHERE task_id=?1 AND key=?2", [task_id, key], |row| row.get(0))
        .optional())?;
    Ok(target.and_then(|target| serde_json::from_str(&target).ok()).filter(|target| matches!(target, Target::Session { .. })))
}

pub(crate) fn keep_thread(tx: &Transaction<'_>, task_id: &str, key: &str, target: &Target, now: DateTime<Utc>) -> Result<(), Error> {
    let target = serde_json::to_string(target).map_err(|_| Error::unavailable())?;
    db(tx.execute(
        "INSERT OR REPLACE INTO webhook_threads(task_id, key, target, used_at) VALUES(?1, ?2, ?3, ?4)",
        params![task_id, key, target, now.timestamp_millis()],
    ))?;
    db(tx.execute(
        "DELETE FROM webhook_threads WHERE task_id=?1 AND key NOT IN
         (SELECT key FROM webhook_threads WHERE task_id=?1 ORDER BY used_at DESC, rowid DESC LIMIT ?2)",
        params![task_id, KEPT_THREADS],
    ))?;
    Ok(())
}

/// Tira o próximo da fila e devolve o número dele e o que ele preenche; `None` = nada vencido.
pub(crate) fn take(tx: &Transaction<'_>, task: &Task, now: DateTime<Utc>) -> Result<Option<(i64, Filled)>, Error> {
    let now = now.timestamp_millis();
    let row: Option<(i64, String)> = db(tx
        .query_row(
            "SELECT seq, request FROM webhook_deliveries WHERE task_id=?1 AND outcome='waiting' AND due_at<=?2 ORDER BY due_at, seq LIMIT 1",
            params![task.id, now],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional())?;
    let Some((seq, request)) = row else { return Ok(None) };
    db(tx.execute("UPDATE webhook_deliveries SET outcome='dispatching', run_at=?2 WHERE seq=?1", [seq, now]))?;
    Ok(Some((seq, filled(task, &request)?)))
}

/// O do "Executar agora": o último aviso aceito, sem mexer na fila.
pub(crate) fn latest(tx: &Transaction<'_>, task: &Task, now: DateTime<Utc>) -> Result<Filled, Error> {
    let request: Option<String> = db(tx
        .query_row(
            "SELECT request FROM webhook_deliveries WHERE task_id=?1 AND request IS NOT NULL AND received_at>=?2 ORDER BY seq DESC LIMIT 1",
            params![task.id, now.timestamp_millis() - REPLAY_MEMORY],
            |row| row.get(0),
        )
        .optional())?;
    filled(task, &request.ok_or_else(|| Error {
        status: 409,
        code: "scheduled_webhook_no_delivery",
        message: "Esta tarefa não aceitou nenhum aviso nos últimos 7 dias para executar.".into(),
    })?)
}

pub(crate) fn retries(connection: &Connection, seq: i64) -> Result<u32, Error> {
    Ok(db(connection.query_row("SELECT retries FROM webhook_deliveries WHERE seq=?1", [seq], |row| row.get(0)).optional())?.unwrap_or(0))
}

/// O aviso volta à fila para a nova tentativa.
pub(crate) fn retry(tx: &Transaction<'_>, seq: i64, at: DateTime<Utc>) -> Result<(), Error> {
    db(tx.execute("UPDATE webhook_deliveries SET outcome='waiting', retries=retries+1, due_at=?2 WHERE seq=?1", [seq, at.timestamp_millis()]))?;
    Ok(())
}

/// O aviso volta à fila sem ter sido tentado: não gasta tentativa nem o teto por hora. A janela de juntar já fechou: sem a
/// chave, o aviso seguinte não troca o conteúdo deste.
pub(crate) fn defer(tx: &Transaction<'_>, seq: i64, at: DateTime<Utc>) -> Result<(), Error> {
    db(tx.execute("UPDATE webhook_deliveries SET outcome='waiting', run_at=NULL, coalesce_key=NULL, due_at=?2 WHERE seq=?1", [seq, at.timestamp_millis()]))?;
    Ok(())
}

/// Do que já terminou, só o conteúdo do último aceito continua gravado.
fn drop_requests(tx: &Transaction<'_>, task_id: &str) -> Result<(), Error> {
    db(tx.execute(
        "UPDATE webhook_deliveries SET request=NULL WHERE task_id=?1 AND outcome NOT IN ('waiting','dispatching')
         AND seq<>(SELECT MAX(seq) FROM webhook_deliveries WHERE task_id=?1 AND request IS NOT NULL)",
        [task_id],
    ))?;
    Ok(())
}

/// O fim do aviso: a falha definitiva deixa o remetente reenviar.
pub(crate) fn settle(tx: &Transaction<'_>, task_id: &str, seq: i64, status: Status, error: Option<&str>, session: Option<&str>) -> Result<(), Error> {
    let outcome = match status {
        Status::Sent => "sent",
        Status::Failed => "failed",
        // O adiado volta à fila antes daqui.
        Status::Uncertain | Status::Skipped | Status::Never | Status::Dispatching => "uncertain",
    };
    db(tx.execute("UPDATE webhook_deliveries SET outcome=?2, detail=?3, session=?4 WHERE seq=?1", params![seq, outcome, error, session]))?;
    drop_requests(tx, task_id)?;
    if outcome == "failed" {
        db(tx.execute("DELETE FROM webhook_seen WHERE seq=?1", [seq]))?;
    }
    Ok(())
}

/// Tarefa desligada: o que esperava não roda ao religar, e fica dito.
pub(crate) fn discard_queue(tx: &Transaction<'_>, task_id: &str) -> Result<(), Error> {
    db(tx.execute("DELETE FROM webhook_seen WHERE seq IN (SELECT seq FROM webhook_deliveries WHERE task_id=?1 AND outcome='waiting')", [task_id]))?;
    db(tx.execute("UPDATE webhook_deliveries SET outcome='ignored', reason='disabled' WHERE task_id=?1 AND outcome='waiting'", [task_id]))?;
    drop_requests(tx, task_id)
}

/// O servidor parou no meio do envio.
pub(crate) fn interrupt(tx: &Transaction<'_>, task_id: &str) -> Result<(), Error> {
    db(tx.execute("UPDATE webhook_deliveries SET outcome='uncertain' WHERE task_id=?1 AND outcome='dispatching'", [task_id]))?;
    drop_requests(tx, task_id)
}

pub(crate) fn list(connection: &Connection, task_id: &str) -> Result<Vec<DeliveryRow>, Error> {
    let mut statement = db(connection.prepare(
        "SELECT seq, received_at, outcome, reason, detail, count, event, session FROM webhook_deliveries WHERE task_id=?1 ORDER BY seq DESC LIMIT ?2",
    ))?;
    let rows = db(statement.query_map(params![task_id, KEPT_ROWS], |row| {
        Ok(DeliveryRow {
            id: row.get(0)?,
            received_at: instant(row.get(1)?).map(|at| at.to_rfc3339()).unwrap_or_default(),
            outcome: row.get(2)?,
            reason: row.get(3)?,
            detail: row.get(4)?,
            count: row.get::<_, i64>(5)?.unsigned_abs(),
            event: row.get(6)?,
            session: row.get(7)?,
        })
    }))?;
    db(rows.collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_recent_conversations_stay_linked() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch("CREATE TABLE scheduled_tasks (id TEXT PRIMARY KEY);").unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        let tx = connection.transaction().unwrap();
        let target = Target::Session { name: "video".into(), session_key: Some("k".into()), conversation: None };
        for n in 0..=KEPT_THREADS {
            keep_thread(&tx, "t1", &n.to_string(), &target, instant(n).unwrap()).unwrap();
        }
        assert_eq!(thread(&tx, "t1", "0").unwrap(), None, "sai a usada há mais tempo");
        assert_eq!(thread(&tx, "t1", "1").unwrap(), Some(target.clone()));
        keep_thread(&tx, "t1", "1", &target, instant(KEPT_THREADS + 1).unwrap()).unwrap();
        keep_thread(&tx, "t1", "nova", &target, instant(KEPT_THREADS + 2).unwrap()).unwrap();
        assert_eq!(thread(&tx, "t1", "1").unwrap(), Some(target), "seguir a conversa renova a vez dela");
        assert_eq!(thread(&tx, "t1", "2").unwrap(), None);
    }
}
