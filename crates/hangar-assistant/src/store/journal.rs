//! Diário próprio do Assistente: registra o que ele abriu, enviou, propôs e descobriu, fora da Memória do Hangar.
//! Usa colunas escalares indexadas e índice FTS5 para leitura em O(1) do índice curto do prompt e busca rápida.
use chrono::{DateTime, Duration, Utc};
use hangar_api::assistant::{Card, CardBody, CardState, DismissReason};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use super::Store;
use crate::{Error, stamp};

/// Quantas entradas recentes/abertas vão no índice curto do prompt de cada rodada.
pub const JOURNAL_INDEX_MAX: usize = 15;
/// Teto de linhas devolvidas por `assistant_journal_search`.
pub const JOURNAL_SEARCH_MAX: usize = 30;
/// Prazo de retenção de entradas encerradas (`done`/`failed`) antes da poda.
const JOURNAL_DONE_DAYS: i64 = 30;
/// Teto máximo de retenção para qualquer entrada, evitando crescimento infinito de disco.
const JOURNAL_HARD_CAP_DAYS: i64 = 60;

const TARGET_MAX: usize = 256;
const PLACE_MAX: usize = 256;
/// Cabe a ordem inteira: a rodada que acompanha a sessão só tem este texto para saber o que falta.
const OWNER_REQUEST_MAX: usize = 2000;
const OUTCOME_MAX: usize = 400;
const FINDINGS_MAX: usize = 2000;
const NEXT_STEP_MAX: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JournalKind {
    SessionOpen,
    SessionSend,
    Schedule,
    CardTask,
    CardAction,
    IntegrationSend,
    HelpPm,
    Other,
}

impl JournalKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SessionOpen => "session_open",
            Self::SessionSend => "session_send",
            Self::Schedule => "schedule",
            Self::CardTask => "card_task",
            Self::CardAction => "card_action",
            Self::IntegrationSend => "integration_send",
            Self::HelpPm => "help_pm",
            Self::Other => "other",
        }
    }

    fn parse(raw: &str) -> Self {
        match raw {
            "session_open" => Self::SessionOpen,
            "session_send" => Self::SessionSend,
            "schedule" => Self::Schedule,
            "card_task" => Self::CardTask,
            "card_action" => Self::CardAction,
            "integration_send" => Self::IntegrationSend,
            "help_pm" => Self::HelpPm,
            _ => Self::Other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JournalStatus {
    Open,
    WaitingSession,
    Done,
    Failed,
}

impl JournalStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::WaitingSession => "waiting_session",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }

    #[must_use]
    pub fn parse_strict(raw: &str) -> Option<Self> {
        match raw {
            "open" => Some(Self::Open),
            "waiting_session" => Some(Self::WaitingSession),
            "done" => Some(Self::Done),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }

    fn parse(raw: &str) -> Self {
        Self::parse_strict(raw).unwrap_or(Self::Open)
    }
}

/// Entrada completa devolvida por `assistant_journal_read`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalEntry {
    pub id: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub round_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub topic_key: Option<String>,
    pub kind: JournalKind,
    pub status: JournalStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_request: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub findings: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_step: Option<String>,
    pub contains_third_party: bool,
}

/// Projeção compacta para o índice do prompt e para `assistant_journal_search`.
/// Nunca carrega `findings`/`next_step`/`owner_request` e omite `target` e `outcome` quando `contains_third_party = true`,
/// impedindo que texto de terceiros contamine a rodada antes de `assistant_journal_read`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalIndexItem {
    pub id: String,
    pub updated_at: String,
    pub kind: JournalKind,
    pub status: JournalStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    pub contains_third_party: bool,
}

/// Dados enviados pelo servidor para criar ou atualizar uma entrada do diário.
#[derive(Clone, Debug, Default)]
pub struct JournalRecord {
    pub topic_key: Option<String>,
    pub card_id: Option<String>,
    pub round_id: Option<String>,
    pub kind: Option<JournalKind>,
    pub status: Option<JournalStatus>,
    pub target: Option<String>,
    pub machine: Option<String>,
    pub account: Option<String>,
    pub owner_request: Option<String>,
    pub outcome: Option<String>,
    pub findings: Option<String>,
    pub next_step: Option<String>,
    pub contains_third_party: bool,
}

/// Atualização explícita feita pelo modelo via `assistant_journal_update`.
#[derive(Clone, Debug, Default)]
pub struct JournalPatch {
    pub status: Option<JournalStatus>,
    pub findings: Option<String>,
    pub next_step: Option<String>,
    pub contains_third_party: bool,
}

/// Inicializa tabela, índices parciais e FTS5 com gatilhos de sincronização no banco do Assistente.
pub(super) fn init(connection: &Connection) -> Result<(), Error> {
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS journal (
            seq INTEGER PRIMARY KEY AUTOINCREMENT,
            id TEXT NOT NULL UNIQUE,
            topic_key TEXT,
            card_id TEXT UNIQUE,
            round_id TEXT,
            kind TEXT NOT NULL,
            status TEXT NOT NULL,
            target TEXT,
            machine TEXT,
            account TEXT,
            owner_request TEXT,
            outcome TEXT,
            findings TEXT,
            next_step TEXT,
            contains_third_party INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS journal_open_updated
            ON journal(updated_at DESC, seq DESC)
            WHERE status IN ('open', 'waiting_session');
        CREATE INDEX IF NOT EXISTS journal_updated
            ON journal(updated_at DESC, seq DESC);
        CREATE INDEX IF NOT EXISTS journal_status_updated
            ON journal(status, updated_at DESC, seq DESC);
        CREATE INDEX IF NOT EXISTS journal_topic_updated
            ON journal(topic_key, updated_at DESC, seq DESC)
            WHERE topic_key IS NOT NULL;
        CREATE VIRTUAL TABLE IF NOT EXISTS journal_fts USING fts5(
            target, machine, account, owner_request, outcome, findings, next_step,
            content='journal', content_rowid='seq',
            tokenize='unicode61 remove_diacritics 2'
        );
        CREATE TRIGGER IF NOT EXISTS journal_ai AFTER INSERT ON journal BEGIN
            INSERT INTO journal_fts(rowid, target, machine, account, owner_request, outcome, findings, next_step)
            VALUES (new.seq, new.target, new.machine, new.account, new.owner_request, new.outcome, new.findings, new.next_step);
        END;
        CREATE TRIGGER IF NOT EXISTS journal_ad AFTER DELETE ON journal BEGIN
            INSERT INTO journal_fts(journal_fts, rowid, target, machine, account, owner_request, outcome, findings, next_step)
            VALUES ('delete', old.seq, old.target, old.machine, old.account, old.owner_request, old.outcome, old.findings, old.next_step);
        END;
        CREATE TRIGGER IF NOT EXISTS journal_au AFTER UPDATE ON journal BEGIN
            INSERT INTO journal_fts(journal_fts, rowid, target, machine, account, owner_request, outcome, findings, next_step)
            VALUES ('delete', old.seq, old.target, old.machine, old.account, old.owner_request, old.outcome, old.findings, old.next_step);
            INSERT INTO journal_fts(rowid, target, machine, account, owner_request, outcome, findings, next_step)
            VALUES (new.seq, new.target, new.machine, new.account, new.owner_request, new.outcome, new.findings, new.next_step);
        END;",
    )?;
    Ok(())
}

/// Remove entradas encerradas além do prazo e aplica teto duro de retenção.
pub(super) fn purge(tx: &Transaction<'_>, now: DateTime<Utc>) -> Result<(), Error> {
    let done_cutoff = (now - Duration::days(JOURNAL_DONE_DAYS)).timestamp();
    let hard_cutoff = (now - Duration::days(JOURNAL_HARD_CAP_DAYS)).timestamp();
    tx.execute(
        "DELETE FROM journal WHERE (status IN ('done', 'failed') AND updated_at < ?1) OR updated_at < ?2",
        params![done_cutoff, hard_cutoff],
    )?;
    Ok(())
}

/// Atualiza a entrada do diário vinculada a um cartão dentro da mesma transação da mudança de estado.
pub(super) fn card_changed(tx: &Transaction<'_>, card: &Card, now: DateTime<Utc>) -> Result<(), Error> {
    let existing: Option<(i64, String, Option<String>, Option<String>, Option<String>)> = tx
        .query_row(
            "SELECT seq, status, target, machine, account FROM journal WHERE card_id = ?1",
            [&card.id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
        )
        .optional()?;
    let Some((seq, _prev_status, prev_target, prev_machine, prev_account)) = existing else {
        return Ok(());
    };

    let (next_status, next_outcome) = match card.state {
        CardState::Open => (JournalStatus::Open, Some("Cartão reaberto para decisão".to_owned())),
        CardState::Approved => (JournalStatus::Open, Some("Cartão aprovado; aguardando execução".to_owned())),
        CardState::Started => {
            let label = card
                .session
                .as_deref()
                .map_or_else(|| "Tarefa iniciada".to_owned(), |s| format!("Sessão iniciada: {s}"));
            (JournalStatus::WaitingSession, Some(label))
        }
        CardState::Sent => {
            let is_session_work = match &card.body {
                CardBody::Task { .. } => true,
                CardBody::Action { integration, tool, .. } => {
                    integration == "Hangar" && matches!(tool.as_str(), "new_session" | "send")
                }
            };
            let status = if is_session_work { JournalStatus::WaitingSession } else { JournalStatus::Done };
            let label = card
                .session
                .as_deref()
                .map_or_else(|| "Ação enviada com sucesso".to_owned(), |s| format!("Enviado para {s}"));
            (status, Some(label))
        }
        CardState::Failed => {
            let why = card.error.as_deref().filter(|s| !s.trim().is_empty()).unwrap_or("falha na execução");
            (JournalStatus::Failed, Some(format!("Falhou: {why}")))
        }
        CardState::Uncertain => (JournalStatus::Failed, Some("Resultado incerto (sem resposta confirmada)".to_owned())),
        CardState::Hidden if card.is_expired() => (JournalStatus::Done, Some("Cartão venceu sem aprovação".to_owned())),
        CardState::Hidden if card.is_superseded() => {
            let label = if card.superseded_by.as_deref() == Some("direct") {
                "Concluído por outro caminho"
            } else {
                "Substituído por proposta mais recente"
            };
            (JournalStatus::Done, Some(label.to_owned()))
        }
        CardState::Hidden => {
            let label = match card.dismissed {
                Some(DismissReason::Done) => "Dono marcou como já resolvido",
                Some(DismissReason::Never) => "Dono descartou (não sugerir de novo)",
                Some(DismissReason::Later) | None => "Dono ocultou o cartão",
            };
            (JournalStatus::Done, Some(label.to_owned()))
        }
    };

    let target = card
        .session
        .as_deref()
        .and_then(|s| clip_line(Some(s), TARGET_MAX))
        .or(prev_target);
    let machine = card
        .opened
        .as_ref()
        .and_then(|o| o.machine.as_deref())
        .and_then(|m| clip_line(Some(m), PLACE_MAX))
        .or(prev_machine);
    let account = card
        .opened
        .as_ref()
        .and_then(|o| o.account.as_deref())
        .and_then(|a| clip_line(Some(a), PLACE_MAX))
        .or(prev_account);
    let outcome = next_outcome.and_then(|o| clip_opt(Some(&o), OUTCOME_MAX));

    tx.execute(
        "UPDATE journal SET status = ?1, target = ?2, machine = ?3, account = ?4, outcome = COALESCE(?5, outcome), updated_at = ?6 WHERE seq = ?7",
        params![next_status.as_str(), target, machine, account, outcome, now.timestamp(), seq],
    )?;
    Ok(())
}

impl Store {
    /// Cria ou atualiza uma entrada no diário (por `card_id` ou `topic_key` em aberto), preservando
    /// campos já preenchidos e mantendo `contains_third_party` irreversível após virar `true`.
    pub fn record_journal(&self, record: JournalRecord, now: DateTime<Utc>) -> Result<JournalEntry, Error> {
        let topic_key = clip_line(record.topic_key.as_deref(), TARGET_MAX);
        let card_id = clip_line(record.card_id.as_deref(), 64);
        let round_id = clip_line(record.round_id.as_deref(), 64);
        let target = clip_line(record.target.as_deref(), TARGET_MAX);
        let machine = clip_line(record.machine.as_deref(), PLACE_MAX);
        let account = clip_line(record.account.as_deref(), PLACE_MAX);
        let owner_request = clip_opt(record.owner_request.as_deref(), OWNER_REQUEST_MAX);
        let outcome = clip_opt(record.outcome.as_deref(), OUTCOME_MAX);
        let findings = clip_opt(record.findings.as_deref(), FINDINGS_MAX);
        let next_step = clip_opt(record.next_step.as_deref(), NEXT_STEP_MAX);
        let ts = now.timestamp();

        self.transaction(|tx| {
            let matched_seq = find_upsert_seq(tx, card_id.as_deref(), topic_key.as_deref())?;
            if let Some(seq) = matched_seq {
                let kind_str = record.kind.map(JournalKind::as_str);
                let status_str = record.status.map(JournalStatus::as_str);
                let third_party = i64::from(record.contains_third_party);
                tx.execute(
                    "UPDATE journal SET
                        topic_key = COALESCE(?1, topic_key),
                        card_id = COALESCE(?2, card_id),
                        round_id = COALESCE(?3, round_id),
                        kind = COALESCE(?4, kind),
                        status = COALESCE(?5, status),
                        target = COALESCE(?6, target),
                        machine = COALESCE(?7, machine),
                        account = COALESCE(?8, account),
                        owner_request = COALESCE(?9, owner_request),
                        outcome = COALESCE(?10, outcome),
                        findings = COALESCE(?11, findings),
                        next_step = COALESCE(?12, next_step),
                        contains_third_party = MAX(contains_third_party, ?13),
                        updated_at = ?14
                    WHERE seq = ?15",
                    params![
                        topic_key, card_id, round_id, kind_str, status_str, target, machine, account,
                        owner_request, outcome, findings, next_step, third_party, ts, seq,
                    ],
                )?;
                return read_entry_by_seq(tx, seq);
            }

            let id = hangar_core::ids::random_hex(12);
            let kind = record.kind.unwrap_or(JournalKind::Other);
            let status = record.status.unwrap_or(JournalStatus::Open);
            tx.execute(
                "INSERT INTO journal (
                    id, topic_key, card_id, round_id, kind, status, target, machine, account,
                    owner_request, outcome, findings, next_step, contains_third_party, created_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
                params![
                    id, topic_key, card_id, round_id, kind.as_str(), status.as_str(), target, machine, account,
                    owner_request, outcome, findings, next_step, i64::from(record.contains_third_party), ts, ts,
                ],
            )?;
            read_entry_by_seq(tx, tx.last_insert_rowid())
        })
    }

    /// Atualiza descobertas, próximo passo e/ou estado de uma entrada existente (`assistant_journal_update`).
    pub fn update_journal(&self, id: &str, patch: JournalPatch, now: DateTime<Utc>) -> Result<JournalEntry, Error> {
        let id = id.trim();
        if id.is_empty() {
            return Err(Error::invalid("Informe o id do item do diário."));
        }
        let findings = clip_opt(patch.findings.as_deref(), FINDINGS_MAX);
        let next_step = clip_opt(patch.next_step.as_deref(), NEXT_STEP_MAX);
        let status = patch.status.map(JournalStatus::as_str);
        if status.is_none() && findings.is_none() && next_step.is_none() {
            return Err(Error::invalid("Informe ao menos um campo para atualizar (status, findings ou next_step)."));
        }
        self.transaction(|tx| {
            let seq: i64 = tx
                .query_row("SELECT seq FROM journal WHERE id = ?1", [id], |row| row.get(0))
                .optional()?
                .ok_or_else(|| Error::missing("O item do diário"))?;
            tx.execute(
                "UPDATE journal SET
                    status = COALESCE(?1, status),
                    findings = COALESCE(?2, findings),
                    next_step = COALESCE(?3, next_step),
                    contains_third_party = MAX(contains_third_party, ?4),
                    updated_at = ?5
                 WHERE seq = ?6",
                params![status, findings, next_step, i64::from(patch.contains_third_party), now.timestamp(), seq],
            )?;
            read_entry_by_seq(tx, seq)
        })
    }

    /// Abre a entrada completa por `id` (`assistant_journal_read`).
    pub fn journal_entry(&self, id: &str) -> Result<JournalEntry, Error> {
        let connection = self.lock()?;
        let seq: i64 = connection
            .query_row("SELECT seq FROM journal WHERE id = ?1", [id.trim()], |row| row.get(0))
            .optional()?
            .ok_or_else(|| Error::missing("O item do diário"))?;
        read_entry_by_seq(&connection, seq)
    }

    /// Índice curto para o prompt da rodada: prioriza itens abertos (`open`/`waiting_session`) e completa com os
    /// encerrados mais recentes, lendo apenas colunas leves pelos índices parciais.
    pub fn journal_index(&self, limit: usize) -> Result<Vec<JournalIndexItem>, Error> {
        let cap = limit.clamp(1, JOURNAL_INDEX_MAX);
        let connection = self.lock()?;
        let mut out = query_index_rows(
            &connection,
            "SELECT id, updated_at, kind, status,
                    CASE WHEN contains_third_party = 0 THEN target ELSE NULL END,
                    machine, account,
                    CASE WHEN contains_third_party = 0 THEN outcome ELSE NULL END,
                    contains_third_party
             FROM journal
             WHERE status IN ('open', 'waiting_session')
             ORDER BY updated_at DESC, seq DESC
             LIMIT ?1",
            params![i64::try_from(cap).unwrap_or(15)],
        )?;
        if out.len() < cap {
            let rem = cap - out.len();
            let closed = query_index_rows(
                &connection,
                "SELECT id, updated_at, kind, status,
                        CASE WHEN contains_third_party = 0 THEN target ELSE NULL END,
                        machine, account,
                        CASE WHEN contains_third_party = 0 THEN outcome ELSE NULL END,
                        contains_third_party
                 FROM journal
                 WHERE status NOT IN ('open', 'waiting_session')
                 ORDER BY updated_at DESC, seq DESC
                 LIMIT ?1",
                params![i64::try_from(rem).unwrap_or(15)],
            )?;
            out.extend(closed);
        }
        Ok(out)
    }

    /// Busca no diário via FTS5 (ou leitura indexada por data quando `query` vem vazia).
    pub fn journal_search(
        &self,
        query: Option<&str>,
        status: Option<JournalStatus>,
        limit: usize,
    ) -> Result<Vec<JournalIndexItem>, Error> {
        let cap = i64::try_from(limit.clamp(1, JOURNAL_SEARCH_MAX)).unwrap_or(10);
        let raw_query = query.map(str::trim).filter(|s| !s.is_empty());
        let fts = match raw_query {
            Some(raw) => match build_fts_query(raw) {
                Some(expr) => Some(expr),
                None => return Ok(Vec::new()),
            },
            None => None,
        };
        let connection = self.lock()?;
        match (fts, status) {
            (Some(match_expr), Some(st)) => query_index_rows(
                &connection,
                "SELECT j.id, j.updated_at, j.kind, j.status,
                        CASE WHEN j.contains_third_party = 0 THEN j.target ELSE NULL END,
                        j.machine, j.account,
                        CASE WHEN j.contains_third_party = 0 THEN j.outcome ELSE NULL END,
                        j.contains_third_party
                 FROM journal_fts
                 JOIN journal j ON j.seq = journal_fts.rowid
                 WHERE journal_fts MATCH ?1 AND j.status = ?2
                 ORDER BY j.updated_at DESC, j.seq DESC
                 LIMIT ?3",
                params![match_expr, st.as_str(), cap],
            ),
            (Some(match_expr), None) => query_index_rows(
                &connection,
                "SELECT j.id, j.updated_at, j.kind, j.status,
                        CASE WHEN j.contains_third_party = 0 THEN j.target ELSE NULL END,
                        j.machine, j.account,
                        CASE WHEN j.contains_third_party = 0 THEN j.outcome ELSE NULL END,
                        j.contains_third_party
                 FROM journal_fts
                 JOIN journal j ON j.seq = journal_fts.rowid
                 WHERE journal_fts MATCH ?1
                 ORDER BY j.updated_at DESC, j.seq DESC
                 LIMIT ?2",
                params![match_expr, cap],
            ),
            (None, Some(st)) => query_index_rows(
                &connection,
                "SELECT id, updated_at, kind, status,
                        CASE WHEN contains_third_party = 0 THEN target ELSE NULL END,
                        machine, account,
                        CASE WHEN contains_third_party = 0 THEN outcome ELSE NULL END,
                        contains_third_party
                 FROM journal
                 WHERE status = ?1
                 ORDER BY updated_at DESC, seq DESC
                 LIMIT ?2",
                params![st.as_str(), cap],
            ),
            (None, None) => query_index_rows(
                &connection,
                "SELECT id, updated_at, kind, status,
                        CASE WHEN contains_third_party = 0 THEN target ELSE NULL END,
                        machine, account,
                        CASE WHEN contains_third_party = 0 THEN outcome ELSE NULL END,
                        contains_third_party
                 FROM journal
                 ORDER BY updated_at DESC, seq DESC
                 LIMIT ?1",
                params![cap],
            ),
        }
    }
}

fn find_upsert_seq(tx: &Transaction<'_>, card_id: Option<&str>, topic_key: Option<&str>) -> Result<Option<i64>, Error> {
    if let Some(cid) = card_id
        && let Some(seq) = tx
            .query_row("SELECT seq FROM journal WHERE card_id = ?1", [cid], |row| row.get::<_, i64>(0))
            .optional()?
    {
        return Ok(Some(seq));
    }
    if let Some(key) = topic_key {
        let seq = if card_id.is_some() {
            // Não reaproveita linha já amarrada a outro `card_id` distinto.
            tx.query_row(
                "SELECT seq FROM journal WHERE topic_key = ?1 AND card_id IS NULL AND status IN ('open', 'waiting_session') ORDER BY updated_at DESC, seq DESC LIMIT 1",
                [key],
                |row| row.get::<_, i64>(0),
            )
            .optional()?
        } else {
            tx.query_row(
                "SELECT seq FROM journal WHERE topic_key = ?1 AND status IN ('open', 'waiting_session') ORDER BY updated_at DESC, seq DESC LIMIT 1",
                [key],
                |row| row.get::<_, i64>(0),
            )
            .optional()?
        };
        if seq.is_some() {
            return Ok(seq);
        }
    }
    Ok(None)
}

fn read_entry_by_seq(connection: &Connection, seq: i64) -> Result<JournalEntry, Error> {
    let entry = connection.query_row(
        "SELECT id, created_at, updated_at, round_id, card_id, topic_key, kind, status,
                target, machine, account, owner_request, outcome, findings, next_step, contains_third_party
         FROM journal WHERE seq = ?1",
        [seq],
        |row| {
            let created: i64 = row.get(1)?;
            let updated: i64 = row.get(2)?;
            let kind_raw: String = row.get(6)?;
            let status_raw: String = row.get(7)?;
            let third: i64 = row.get(15)?;
            Ok(JournalEntry {
                id: row.get(0)?,
                created_at: epoch_stamp(created),
                updated_at: epoch_stamp(updated),
                round_id: row.get(3)?,
                card_id: row.get(4)?,
                topic_key: row.get(5)?,
                kind: JournalKind::parse(&kind_raw),
                status: JournalStatus::parse(&status_raw),
                target: row.get(8)?,
                machine: row.get(9)?,
                account: row.get(10)?,
                owner_request: row.get(11)?,
                outcome: row.get(12)?,
                findings: row.get(13)?,
                next_step: row.get(14)?,
                contains_third_party: third != 0,
            })
        },
    )?;
    Ok(entry)
}

fn query_index_rows(connection: &Connection, sql: &str, params: impl rusqlite::Params) -> Result<Vec<JournalIndexItem>, Error> {
    let mut stmt = connection.prepare(sql)?;
    let rows = stmt.query_map(params, |row| {
        let updated: i64 = row.get(1)?;
        let kind_raw: String = row.get(2)?;
        let status_raw: String = row.get(3)?;
        let third: i64 = row.get(8)?;
        Ok(JournalIndexItem {
            id: row.get(0)?,
            updated_at: epoch_stamp(updated),
            kind: JournalKind::parse(&kind_raw),
            status: JournalStatus::parse(&status_raw),
            target: row.get(4)?,
            machine: row.get(5)?,
            account: row.get(6)?,
            outcome: row.get(7)?,
            contains_third_party: third != 0,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// Converte busca livre em expressão FTS5 segura (só termos alfanuméricos com prefixo `*`, sem sintaxe injetada).
fn build_fts_query(raw: &str) -> Option<String> {
    let mut terms = Vec::new();
    for piece in raw.split(|c: char| !c.is_alphanumeric() && c != '_') {
        let clean = piece.trim();
        if clean.is_empty() {
            continue;
        }
        terms.push(format!("\"{clean}\"*"));
        if terms.len() >= 12 {
            break;
        }
    }
    (!terms.is_empty()).then(|| terms.join(" AND "))
}

fn epoch_stamp(secs: i64) -> String {
    DateTime::<Utc>::from_timestamp(secs, 0).map_or_else(|| stamp(DateTime::<Utc>::UNIX_EPOCH), stamp)
}

fn clip_line(raw: Option<&str>, max: usize) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    let clean: String = trimmed
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(max)
        .collect();
    let clean = clean.trim().to_owned();
    (!clean.is_empty()).then_some(clean)
}

fn clip_opt(raw: Option<&str>, max: usize) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    let clean: String = trimmed
        .chars()
        .map(|c| if c.is_control() && c != '\n' { ' ' } else { c })
        .take(max)
        .collect();
    let clean = clean.trim().to_owned();
    (!clean.is_empty()).then_some(clean)
}
