//! Os contatos vigiados do WhatsApp pessoal: até onde cada conversa já foi vista e quais esperam rodada. O texto das mensagens
//! não entra aqui.
use chrono::{DateTime, Utc};
use hangar_api::assistant::{Card, CardBody, CardState, Message, WatchedChat, WhatsappNumber};
use hangar_core::phone::same_jid;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use serde_json::Value;

use super::{Store, mark_superseded, notify_card_changed, read_bodies, read_settings, write_message};
use crate::personal::{ChatRead, Look, Mark, WHATSAPP_REPLY, owner_replied};
use crate::{Error, parse_stamp, stamp};

/// A última rodada que leu o WhatsApp pessoal inteiro (`marks`): a que não o leu não encolhe a janela da seguinte.
const READ_MARK: &str = "whatsapp_read_at";

pub(super) fn init(connection: &Connection) -> Result<(), Error> {
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS personal_chats (
            jid TEXT PRIMARY KEY,
            chat TEXT NOT NULL,
            entered_at TEXT NOT NULL,
            seen_at TEXT NOT NULL,
            seen_ids TEXT NOT NULL,
            since TEXT
        );",
    )?;
    Ok(())
}

const MARK_COLUMNS: &str = "entered_at, seen_at, seen_ids";

/// As [`MARK_COLUMNS`] a partir da coluna `first`; `None` com a linha ilegível.
fn read_mark(row: &Row<'_>, first: usize) -> rusqlite::Result<Option<Mark>> {
    let (entered, at, ids): (String, String, String) = (row.get(first)?, row.get(first + 1)?, row.get(first + 2)?);
    Ok(parse_stamp(&entered).zip(parse_stamp(&at)).zip(serde_json::from_str(&ids).ok()).map(|((entered, at), ids)| Mark { entered, at, ids }))
}

/// O que o cartão de resposta aberto guarda para saber que o dono já respondeu por fora.
struct OpenReply<'a> {
    chat: &'a str,
    /// Até onde a rodada tinha lido ao escrever a resposta.
    read_at: DateTime<Utc>,
    message_id: Option<&'a str>,
}

fn open_reply(message: &Message) -> Option<OpenReply<'_>> {
    let card = message.card.as_ref().filter(|card| card.state == CardState::Open)?;
    let CardBody::Action { tool, arguments, .. } = &card.body else { return None };
    (tool == WHATSAPP_REPLY).then_some(())?;
    let field = |key: &str| arguments.get(key).and_then(Value::as_str);
    Some(OpenReply { chat: field("chat")?, read_at: parse_stamp(field("read_at")?)?, message_id: field("message_id") })
}

fn mark_of(connection: &Connection, jid: &str) -> Result<Option<Mark>, Error> {
    let mark = connection.query_row(&format!("SELECT {MARK_COLUMNS} FROM personal_chats WHERE jid = ?1"), [jid], |row| read_mark(row, 0)).optional()?;
    Ok(mark.flatten())
}

fn open_cards(connection: &Connection) -> Result<Vec<Message>, Error> {
    read_bodies(connection, "SELECT body FROM messages WHERE card_id IS NOT NULL AND json_extract(body, '$.card.state') = 'open'", [])
}

impl Store {
    /// A marca de cada conversa de `jids`; a que saiu da lista é esquecida. A que entra agora começa daqui: mensagem antiga
    /// não acorda rodada.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn personal_marks(&self, jids: &[String], now: DateTime<Utc>) -> Result<Vec<(String, Mark)>, Error> {
        self.transaction(|tx| {
            let known: Vec<String> = tx.prepare("SELECT jid FROM personal_chats")?.query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?;
            for jid in known.iter().filter(|jid| !jids.contains(jid)) {
                tx.execute("DELETE FROM personal_chats WHERE jid = ?1", [jid])?;
            }
            let mut marks = Vec::with_capacity(jids.len());
            for jid in jids {
                let mark = match mark_of(tx, jid)? {
                    Some(mark) => mark,
                    None => {
                        tx.execute(
                            "INSERT OR REPLACE INTO personal_chats(jid, chat, entered_at, seen_at, seen_ids, since) VALUES(?1, ?1, ?2, ?2, '[]', NULL)",
                            params![jid, stamp(now)],
                        )?;
                        // Como o banco a devolve, até o segundo: `personal_looked` compara as duas.
                        let now = parse_stamp(&stamp(now)).unwrap_or(now);
                        Mark { entered: now, at: now, ids: Vec::new() }
                    }
                };
                marks.push((jid.clone(), mark));
            }
            Ok(marks)
        })
    }

    /// Grava o que a leitura de `jid` a partir de `mark` mostrou. A marca anda junto com o pedido de rodada: um reinício não
    /// repete a mensagem. Uma rodada que andou a marca no meio já leu isso, e a leitura é descartada. Devolve se a conversa
    /// espera rodada.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn personal_looked(&self, jid: &str, mark: &Mark, look: &Look) -> Result<bool, Error> {
        self.transaction(|tx| {
            if mark_of(tx, jid)?.as_ref() != Some(mark) {
                return Ok(false);
            }
            if let Some((own, after)) = look.answered {
                tx.execute("UPDATE personal_chats SET since = ?1 WHERE jid = ?2 AND since <= ?3", params![after.map(stamp), jid, stamp(own)])?;
            }
            if let Some((mark, since)) = &look.news {
                write_mark(tx, jid, mark)?;
                tx.execute(
                    "UPDATE personal_chats SET chat = COALESCE(NULLIF(?1, ''), chat), since = MIN(COALESCE(since, ?2), COALESCE(?2, since)) WHERE jid = ?3",
                    params![look.chat, since.map(stamp), jid],
                )?;
            }
            let since: Option<Option<String>> =
                tx.query_row("SELECT since FROM personal_chats WHERE jid = ?1", [jid], |row| row.get(0)).optional()?;
            Ok(since.flatten().is_some())
        })
    }

    /// Uma rodada que terminou bem leu `reads` e as levou ao dono: o vigia não acorda outra pelas mesmas mensagens.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn personal_read(&self, reads: &[ChatRead]) -> Result<(), Error> {
        self.transaction(|tx| {
            type Watched = (String, String, Option<String>, Option<Mark>);
            let rows: Vec<Watched> = tx
                .prepare(&format!("SELECT jid, chat, since, {MARK_COLUMNS} FROM personal_chats"))?
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, read_mark(row, 3)?)))?
                .collect::<Result<_, _>>()?;
            for (jid, chat, since, mark) in rows {
                let (Some(read), Some(mark)) = (reads.iter().find(|read| same_jid(&read.chat, &chat)), mark) else { continue };
                if let Some(next) = read.advance(&mark) {
                    write_mark(tx, &jid, &next)?;
                }
                if let Some(since) = since.as_deref().and_then(parse_stamp) {
                    tx.execute("UPDATE personal_chats SET since = ?1 WHERE jid = ?2", params![read.left(since, mark.at).map(stamp), jid])?;
                }
            }
            Ok(())
        })
    }

    /// As conversas que esperam rodada, com o nome e o modo de agora em `Settings::watched_contacts`.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn queued_personal(&self) -> Result<Vec<WatchedChat>, Error> {
        let connection = self.lock()?;
        let queued: Vec<(String, String, String)> = connection
            .prepare("SELECT jid, chat, since FROM personal_chats WHERE since IS NOT NULL ORDER BY since, jid")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<Result<_, _>>()?;
        if queued.is_empty() {
            return Ok(Vec::new());
        }
        let contacts = read_settings(&connection)?.watched_contacts;
        Ok(queued
            .into_iter()
            .filter_map(|(jid, chat, since)| {
                let contact = contacts.iter().find(|contact| contact.number == WhatsappNumber::Personal && contact.jid == jid)?;
                Some(WatchedChat { name: contact.name.clone(), mode: contact.mode, jid: chat, since })
            })
            .collect())
    }

    /// Tira `chats` da fila antes da rodada que os atende: o que chegar durante ela pede outra.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn take_personal(&self, chats: &[WatchedChat]) -> Result<(), Error> {
        self.transaction(|tx| {
            for chat in chats {
                tx.execute("UPDATE personal_chats SET since = NULL WHERE chat = ?1", [&chat.jid])?;
            }
            Ok(())
        })
    }

    /// A rodada não atendeu `chats`: voltam à fila, desde a mensagem mais antiga.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn requeue_personal(&self, chats: &[WatchedChat]) -> Result<(), Error> {
        self.transaction(|tx| {
            for chat in chats {
                tx.execute("UPDATE personal_chats SET since = ?1 WHERE chat = ?2", params![chat.since, chat.jid])?;
            }
            Ok(())
        })
    }

    /// Fora daqui ou desligado, nada fica à espera nem volta quando religar.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn drop_personal(&self) -> Result<(), Error> {
        let connection = self.lock()?;
        // Conferido antes: desligado, o despachante passa aqui a cada volta.
        if connection.query_row("SELECT EXISTS(SELECT 1 FROM personal_chats)", [], |row| row.get::<_, bool>(0))? {
            connection.execute("DELETE FROM personal_chats", [])?;
        }
        Ok(())
    }

    /// As conversas com cartão de resposta aberto e desde quando reler cada uma.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn open_replies(&self) -> Result<Vec<(String, DateTime<Utc>)>, Error> {
        let mut chats: Vec<(String, DateTime<Utc>)> = Vec::new();
        for message in open_cards(&*self.lock()?)? {
            let Some(OpenReply { chat, read_at, .. }) = open_reply(&message) else { continue };
            match chats.iter_mut().find(|(known, _)| known == chat) {
                Some((_, first)) => *first = read_at.min(*first),
                None => chats.push((chat.to_owned(), read_at)),
            }
        }
        Ok(chats)
    }

    /// Fecha as respostas de `chat` que o dono já deu por fora, pelas mensagens de `page` ([`owner_replied`]). Devolve quantas.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn close_answered_replies(&self, chat: &str, page: &Value, now: DateTime<Utc>) -> Result<usize, Error> {
        self.transaction(|tx| {
            let mut closed = 0;
            for mut message in open_cards(tx)? {
                if !open_reply(&message).is_some_and(|reply| reply.chat == chat && owner_replied(page, chat, reply.read_at, reply.message_id)) {
                    continue;
                }
                let Some(card) = message.card.as_mut() else { continue };
                mark_superseded(card, "direct");
                let saved: Card = card.clone();
                write_message(tx, &message)?;
                notify_card_changed(tx, &saved, now)?;
                closed += 1;
            }
            Ok(closed)
        })
    }

    /// O começo da última rodada que leu o WhatsApp pessoal.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn whatsapp_read_at(&self) -> Result<Option<DateTime<Utc>>, Error> {
        let at: Option<String> = self.lock()?.query_row("SELECT value FROM marks WHERE name = ?1", [READ_MARK], |row| row.get(0)).optional()?;
        Ok(at.as_deref().and_then(parse_stamp))
    }

    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn set_whatsapp_read_at(&self, at: DateTime<Utc>) -> Result<(), Error> {
        self.lock()?.execute(
            "INSERT INTO marks(name, value) VALUES(?1, ?2) ON CONFLICT(name) DO UPDATE SET value = excluded.value",
            params![READ_MARK, stamp(at)],
        )?;
        Ok(())
    }
}

fn write_mark(tx: &Transaction<'_>, jid: &str, mark: &Mark) -> Result<(), Error> {
    tx.execute(
        "UPDATE personal_chats SET seen_at = ?1, seen_ids = ?2 WHERE jid = ?3",
        params![stamp(mark.at), serde_json::json!(mark.ids).to_string(), jid],
    )?;
    Ok(())
}
