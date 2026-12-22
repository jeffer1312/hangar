//! As sessões que o Assistente abriu ou acionou a pedido do dono, acompanhadas até o desfecho.
use chrono::{DateTime, Utc};
use hangar_api::assistant::{CardBody, FollowUpEvent, Message, MessageKind};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};

use super::{JournalStatus, Store, insert_row, new_message, read_settings, supersede_open_tx};
use crate::Error;

/// Prazo do acompanhamento, contado da ordem do dono.
pub const FOLLOWUP_MAX_AGE_SECS: i64 = 12 * 3600;
/// Recados que saem direto, sem cartão, por ordem do dono.
pub const FOLLOWUP_RESUMES_MAX: u32 = 3;
/// Espera antes da segunda e da terceira tentativas da rodada; depois da terceira, desiste.
const RETRY_WAIT_SECS: [i64; 2] = [10 * 60, 30 * 60];

const REPLACED: &str = "Seguiu num pedido mais novo à mesma sessão";
const CLOSED: &str = "A sessão foi fechada; parei de acompanhar";

const COLUMNS: &str = "id, server, session, life, journal_id, opened, base_reply, expires_at, resumes, attempts, event, event_key";

#[derive(Clone, Debug, PartialEq)]
pub struct FollowUp {
    pub id: String,
    /// O id do peer; `None` = esta máquina.
    pub server: Option<String>,
    pub session: String,
    /// A chave da vida da sessão (`hangar_api::session::runtime_key`), quando a lista a mostrou.
    pub life: Option<String>,
    pub journal_id: Option<String>,
    /// O Assistente abriu a sessão: o primeiro turno dela também é pedido dele, sem o prefixo do recado.
    pub opened: bool,
    /// A última resposta que já existia quando o pedido saiu.
    pub base_reply: Option<f64>,
    pub expires_at: i64,
    pub resumes: u32,
    pub attempts: u32,
    /// O que a rodada precisa ver; `None` = a sessão ainda é observada.
    pub event: Option<FollowUpEvent>,
    /// O último desfecho já visto, para o mesmo não pedir outra rodada.
    pub event_key: Option<String>,
}

impl FollowUp {
    /// O alvo como as tools do Hangar o recebem.
    #[must_use]
    pub fn target(&self) -> String {
        match &self.server {
            Some(server) => format!("{server}::{}", self.session),
            None => self.session.clone(),
        }
    }

    #[must_use]
    pub const fn resumes_left(&self) -> u32 {
        FOLLOWUP_RESUMES_MAX.saturating_sub(self.resumes)
    }

    /// A próxima falha da rodada encerra as tentativas.
    #[must_use]
    pub const fn last_try(&self) -> bool {
        self.attempts as usize >= RETRY_WAIT_SECS.len()
    }
}

/// O pedido que saiu para uma sessão. O item do diário vem direto ou pelo cartão que o dono aprovou.
#[derive(Clone, Debug, Default)]
pub struct NewFollowUp {
    pub server: Option<String>,
    pub session: String,
    pub life: Option<String>,
    pub journal_id: Option<String>,
    pub card_id: Option<String>,
    pub opened: bool,
    pub base_reply: Option<f64>,
    /// O desfecho em que a sessão já estava quando o pedido saiu.
    pub event_key: Option<String>,
}

/// O assunto dos cartões que o acompanhamento de `target` propõe: o mais novo substitui o anterior.
#[must_use]
pub fn followup_topic_key(target: &str) -> String {
    format!("hangar:followup:{}", target.trim().to_lowercase())
}

pub(super) fn init(connection: &Connection) -> Result<(), Error> {
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS session_followups (
            seq INTEGER PRIMARY KEY AUTOINCREMENT,
            id TEXT NOT NULL UNIQUE,
            server TEXT NOT NULL DEFAULT '',
            session TEXT NOT NULL,
            life TEXT,
            journal_id TEXT,
            opened INTEGER NOT NULL DEFAULT 0,
            base_reply REAL,
            expires_at INTEGER NOT NULL,
            resumes INTEGER NOT NULL DEFAULT 0,
            attempts INTEGER NOT NULL DEFAULT 0,
            event TEXT,
            event_key TEXT,
            queued_at INTEGER,
            retry_at INTEGER,
            UNIQUE (server, session)
        );",
    )?;
    Ok(())
}

fn row_followup(row: &Row<'_>) -> rusqlite::Result<FollowUp> {
    let server: String = row.get(1)?;
    let event: Option<String> = row.get(10)?;
    Ok(FollowUp {
        id: row.get(0)?,
        server: (!server.is_empty()).then_some(server),
        session: row.get(2)?,
        life: row.get(3)?,
        journal_id: row.get(4)?,
        opened: row.get(5)?,
        base_reply: row.get(6)?,
        expires_at: row.get(7)?,
        resumes: row.get(8)?,
        attempts: row.get(9)?,
        event: event.as_deref().map(FollowUpEvent::parse),
        event_key: row.get(11)?,
    })
}

fn read(connection: &Connection, id: &str) -> Result<Option<FollowUp>, Error> {
    Ok(connection
        .query_row(&format!("SELECT {COLUMNS} FROM session_followups WHERE id = ?1"), [id], row_followup)
        .optional()?)
}

fn all(connection: &Connection) -> Result<Vec<FollowUp>, Error> {
    let mut stmt = connection.prepare(&format!("SELECT {COLUMNS} FROM session_followups ORDER BY seq"))?;
    Ok(stmt.query_map([], row_followup)?.collect::<Result<Vec<_>, _>>()?)
}

/// Encerra o item do diário. O estado que o modelo já fechou fica como ele deixou; o desfecho é sempre o da sessão.
fn close_journal(tx: &Transaction<'_>, id: Option<&str>, status: JournalStatus, outcome: &str, now: DateTime<Utc>) -> Result<(), Error> {
    let Some(id) = id else { return Ok(()) };
    tx.execute(
        "UPDATE journal SET status = CASE WHEN status IN ('open', 'waiting_session') THEN ?1 ELSE status END, outcome = ?2, updated_at = ?3
         WHERE id = ?4",
        params![status.as_str(), outcome, now.timestamp(), id],
    )?;
    Ok(())
}

fn end(tx: &Transaction<'_>, follow: &FollowUp, status: JournalStatus, outcome: &str, now: DateTime<Utc>) -> Result<(), Error> {
    tx.execute("DELETE FROM session_followups WHERE id = ?1", [&follow.id])?;
    close_journal(tx, follow.journal_id.as_deref(), status, outcome, now)?;
    // Outros recados à mesma sessão não esperam mais nada dela.
    tx.execute(
        "UPDATE journal SET status = 'done', updated_at = ?1 WHERE status = 'waiting_session' AND target = ?2",
        params![now.timestamp(), follow.target()],
    )?;
    Ok(())
}

impl Store {
    /// Passa a acompanhar a sessão. Uma ordem nova para a mesma sessão recomeça a conta dos recados e o prazo, e fecha os
    /// cartões que o acompanhamento anterior deixou abertos. `None` com o Assistente desligado.
    pub fn track_session(&self, new: NewFollowUp, now: DateTime<Utc>) -> Result<Option<FollowUp>, Error> {
        self.transaction(|tx| {
            if !read_settings(tx)?.active() {
                return Ok(None);
            }
            let server = new.server.as_deref().unwrap_or_default();
            let journal_id = match (&new.journal_id, &new.card_id) {
                (Some(id), _) => Some(id.clone()),
                (None, Some(card)) => tx
                    .query_row("SELECT id FROM journal WHERE card_id = ?1", [card], |row| row.get::<_, String>(0))
                    .optional()?,
                (None, None) => None,
            };
            let previous = tx
                .query_row(
                    &format!("SELECT {COLUMNS} FROM session_followups WHERE server = ?1 AND session = ?2"),
                    params![server, new.session],
                    row_followup,
                )
                .optional()?;
            if let Some(previous) = previous {
                tx.execute("DELETE FROM session_followups WHERE id = ?1", [&previous.id])?;
                if previous.journal_id != journal_id {
                    close_journal(tx, previous.journal_id.as_deref(), JournalStatus::Done, REPLACED, now)?;
                }
            }
            let follow = FollowUp {
                id: hangar_core::ids::random_hex(12),
                server: new.server,
                session: new.session,
                life: new.life,
                journal_id,
                opened: new.opened,
                base_reply: new.base_reply,
                expires_at: now.timestamp() + FOLLOWUP_MAX_AGE_SECS,
                resumes: 0,
                attempts: 0,
                event: None,
                event_key: new.event_key,
            };
            tx.execute(
                "INSERT INTO session_followups (id, server, session, life, journal_id, opened, base_reply, expires_at, event_key)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    follow.id, follow.server.as_deref().unwrap_or_default(), follow.session, follow.life, follow.journal_id,
                    follow.opened, follow.base_reply, follow.expires_at, follow.event_key,
                ],
            )?;
            if let Some(journal) = &follow.journal_id {
                // O cartão aprovado só conhecia o nome pedido; a sessão que abriu é esta.
                tx.execute(
                    "UPDATE journal SET target = ?1, machine = COALESCE(?2, machine) WHERE id = ?3",
                    params![follow.target(), follow.server, journal],
                )?;
            }
            supersede_open_tx(tx, &[followup_topic_key(&follow.target())], None, None, now)?;
            Ok(Some(follow))
        })
    }

    pub fn followup(&self, id: &str) -> Result<Option<FollowUp>, Error> {
        read(&*self.lock()?, id)
    }

    /// Os acompanhamentos em curso.
    pub fn followups(&self) -> Result<Vec<FollowUp>, Error> {
        all(&*self.lock()?)
    }

    /// Encerra os que passaram do prazo sem desfecho e conta ao dono, na conversa; o que já está na fila vai até o fim das
    /// tentativas. Devolve quantos encerrou.
    pub fn expire_followups(&self, now: DateTime<Utc>) -> Result<usize, Error> {
        self.transaction(|tx| {
            let late: Vec<_> = all(tx)?.into_iter().filter(|follow| follow.event.is_none() && follow.expires_at <= now.timestamp()).collect();
            for follow in &late {
                end(tx, follow, JournalStatus::Failed, "Sem desfecho em 12 horas; parei de acompanhar", now)?;
                let text = format!("Parei de acompanhar a sessão {}: 12 horas sem ela terminar nem pedir nada.", follow.target());
                insert_row(tx, &new_message(MessageKind::System, &text, None, None, false, now))?;
            }
            Ok(late.len())
        })
    }

    /// A vida e o nome que a lista mostra agora: a sessão renomeada segue acompanhada. Com outra linha já no nome novo, fica a
    /// ordem mais nova; a de outra vida é de uma sessão que fechou.
    pub fn followup_seen(&self, id: &str, session: &str, life: Option<&str>, now: DateTime<Utc>) -> Result<(), Error> {
        self.transaction(|tx| {
            let Some(follow) = read(tx, id)? else { return Ok(()) };
            let other = all(tx)?.into_iter().find(|other| other.id != follow.id && other.server == follow.server && other.session == session);
            if let Some(other) = other {
                let seq = |id: &str| tx.query_row("SELECT seq FROM session_followups WHERE id = ?1", [id], |row| row.get::<_, i64>(0));
                let closed = matches!((life.or(follow.life.as_deref()), other.life.as_deref()), (Some(mine), Some(its)) if mine != its);
                let newer = !closed && seq(&other.id)? > seq(&follow.id)?;
                let older = if newer { &follow } else { &other };
                tx.execute("DELETE FROM session_followups WHERE id = ?1", [&older.id])?;
                close_journal(tx, older.journal_id.as_deref(), JournalStatus::Done, if closed { CLOSED } else { REPLACED }, now)?;
                if newer {
                    return Ok(());
                }
            }
            tx.execute("UPDATE session_followups SET session = ?1, life = COALESCE(?2, life) WHERE id = ?3", params![session, life, id])?;
            Ok(())
        })
    }

    /// O desfecho na fila já não vale: a sessão volta a ser observada.
    pub fn release_followup(&self, id: &str) -> Result<(), Error> {
        self.lock()?.execute("UPDATE session_followups SET event = NULL, event_key = NULL WHERE id = ?1", [id])?;
        Ok(())
    }

    /// A sessão parou: pede uma rodada. `direct` falso tira os recados sem cartão (não deu para provar quem pediu o turno).
    pub fn queue_followup(&self, id: &str, event: FollowUpEvent, key: &str, direct: bool, now: DateTime<Utc>) -> Result<bool, Error> {
        self.transaction(|tx| {
            let changed = tx.execute(
                "UPDATE session_followups SET event = ?1, event_key = ?2, queued_at = ?3, retry_at = NULL, attempts = 0,
                        resumes = CASE WHEN ?4 THEN resumes ELSE ?5 END
                 WHERE id = ?6 AND event IS NULL",
                params![event.as_str(), key, now.timestamp(), direct, FOLLOWUP_RESUMES_MAX, id],
            )?;
            Ok(changed > 0)
        })
    }

    /// O acompanhamento que espera rodada há mais tempo, fora da pausa entre tentativas.
    pub fn next_followup(&self, now: DateTime<Utc>) -> Result<Option<FollowUp>, Error> {
        Ok(self
            .lock()?
            .query_row(
                &format!(
                    "SELECT {COLUMNS} FROM session_followups
                     WHERE event IS NOT NULL AND (retry_at IS NULL OR retry_at <= ?1)
                     ORDER BY queued_at, seq LIMIT 1"
                ),
                [now.timestamp()],
                row_followup,
            )
            .optional()?)
    }

    /// Gasta um dos recados diretos desta ordem; `false` quando acabaram ou o acompanhamento não existe mais.
    pub fn use_followup_resume(&self, id: &str) -> Result<bool, Error> {
        self.transaction(|tx| {
            let changed = tx.execute(
                "UPDATE session_followups SET resumes = resumes + 1 WHERE id = ?1 AND resumes < ?2",
                params![id, FOLLOWUP_RESUMES_MAX],
            )?;
            Ok(changed > 0)
        })
    }

    /// O recado direto saiu: a sessão volta a ser observada, no mesmo prazo e na mesma conta.
    pub fn followup_resumed(&self, id: &str, base_reply: f64, now: DateTime<Utc>) -> Result<(), Error> {
        self.transaction(|tx| {
            tx.execute(
                "UPDATE session_followups SET event = NULL, event_key = NULL, base_reply = ?1 WHERE id = ?2",
                params![base_reply, id],
            )?;
            let Some(follow) = read(tx, id)? else { return Ok(()) };
            tx.execute(
                "UPDATE journal SET status = 'waiting_session', outcome = ?1, updated_at = ?2 WHERE id = ?3",
                params![
                    format!("Continuação {} de {FOLLOWUP_RESUMES_MAX} pedida à sessão", follow.resumes),
                    now.timestamp(),
                    follow.journal_id,
                ],
            )?;
            Ok(())
        })
    }

    /// A rodada deixou texto ou cartão dela na conversa: a linha de ação e a nota do servidor não contam.
    pub fn round_told_owner(&self, round: &str) -> Result<bool, Error> {
        Ok(self.lock()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE json_extract(body, '$.round') = ?1 AND json_extract(body, '$.kind') = 'assistant')",
            [round],
            |row| row.get(0),
        )?)
    }

    /// Fecha a conta da rodada que atendeu `served`. O acompanhamento que já mudou (recado direto, ordem nova) fica como
    /// está. A rodada que falhou (`done` falso) tenta de novo depois, até o teto.
    pub fn settle_followup(&self, served: &FollowUp, done: bool, now: DateTime<Utc>) -> Result<(), Error> {
        self.transaction(|tx| {
            let Some(follow) = read(tx, &served.id)? else { return Ok(()) };
            let Some(event) = follow.event.filter(|_| follow.event_key == served.event_key) else { return Ok(()) };
            if !done && let Some(wait) = RETRY_WAIT_SECS.get(follow.attempts as usize) {
                tx.execute(
                    "UPDATE session_followups SET attempts = attempts + 1, retry_at = ?1 WHERE id = ?2",
                    params![now.timestamp() + wait, follow.id],
                )?;
                return Ok(());
            }
            let (status, outcome) = match event {
                FollowUpEvent::Finished | FollowUpEvent::Died if !done => (JournalStatus::Failed, "A sessão parou, e não consegui ler o resultado"),
                FollowUpEvent::Finished => (JournalStatus::Done, "A sessão terminou"),
                FollowUpEvent::Died => (JournalStatus::Failed, "A sessão caiu"),
                // A sessão ainda pode voltar ao trabalho: só outro desfecho pede rodada nova.
                _ => {
                    tx.execute("UPDATE session_followups SET event = NULL WHERE id = ?1", [&follow.id])?;
                    return Ok(());
                }
            };
            end(tx, &follow, status, outcome, now)
        })
    }

    /// Para de acompanhar sem rodada (o dono assumiu a conversa, a sessão saiu da lista).
    pub fn end_followup(&self, id: &str, status: JournalStatus, outcome: &str, now: DateTime<Utc>) -> Result<(), Error> {
        self.transaction(|tx| {
            let Some(follow) = read(tx, id)? else { return Ok(()) };
            end(tx, &follow, status, outcome, now)?;
            supersede_open_tx(tx, &[followup_topic_key(&follow.target())], None, None, now)?;
            Ok(())
        })
    }

    /// O Assistente foi desligado: nada do que ele acompanhava volta quando religar.
    pub fn drop_followups(&self, now: DateTime<Utc>) -> Result<(), Error> {
        // Conferido antes: desligado, o despachante passa aqui a cada volta.
        if all(&*self.lock()?)?.is_empty() {
            return Ok(());
        }
        self.transaction(|tx| {
            for follow in all(tx)? {
                end(tx, &follow, JournalStatus::Done, "O Assistente foi desligado; parei de acompanhar", now)?;
            }
            Ok(())
        })
    }

    /// Cartão da rodada que acompanha `target`: um aberto por sessão.
    ///
    /// # Errors
    ///
    /// Os de `add_message`.
    pub fn add_followup_card(&self, round: &str, card: CardBody, target: &str, now: DateTime<Utc>) -> Result<Message, Error> {
        let mut message = new_message(MessageKind::Assistant, "", Some(round), Some(card), false, now);
        if let Some(card) = message.card.as_mut() {
            card.topic_key = Some(followup_topic_key(target));
        }
        self.insert(message, now)
    }

    /// O texto da última mensagem que a rodada deixou na conversa, com o id dela.
    pub fn round_last_message(&self, round: &str) -> Result<Option<(String, String)>, Error> {
        Ok(self
            .lock()?
            .query_row(
                "SELECT id, json_extract(body, '$.text') FROM messages WHERE json_extract(body, '$.round') = ?1
                 ORDER BY (json_extract(body, '$.text') <> '') DESC, seq DESC LIMIT 1",
                [round],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?)
    }
}
