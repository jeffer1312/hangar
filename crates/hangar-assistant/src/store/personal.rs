//! Os contatos vigiados do WhatsApp pessoal: até onde cada conversa já foi vista e quais esperam rodada. O texto das mensagens
//! não entra aqui.
use chrono::{DateTime, Utc};
use hangar_api::assistant::{WatchedChat, WhatsappNumber};
use rusqlite::{Connection, OptionalExtension, params};

use super::{Store, read_settings};
use crate::personal::{Look, Mark};
use crate::{Error, parse_stamp, stamp};

pub(super) fn init(connection: &Connection) -> Result<(), Error> {
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS personal_watch (
            jid TEXT PRIMARY KEY,
            seen_at TEXT NOT NULL,
            seen_ids TEXT NOT NULL,
            since TEXT
        );",
    )?;
    Ok(())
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
            let known: Vec<String> = tx.prepare("SELECT jid FROM personal_watch")?.query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?;
            for jid in known.iter().filter(|jid| !jids.contains(jid)) {
                tx.execute("DELETE FROM personal_watch WHERE jid = ?1", [jid])?;
            }
            let mut marks = Vec::with_capacity(jids.len());
            for jid in jids {
                let row: Option<(String, String)> = tx
                    .query_row("SELECT seen_at, seen_ids FROM personal_watch WHERE jid = ?1", [jid], |row| Ok((row.get(0)?, row.get(1)?)))
                    .optional()?;
                let mark = row.and_then(|(at, ids)| Some(Mark { at: parse_stamp(&at)?, ids: serde_json::from_str(&ids).ok()? }));
                let mark = match mark {
                    Some(mark) => mark,
                    None => {
                        tx.execute(
                            "INSERT OR REPLACE INTO personal_watch(jid, seen_at, seen_ids, since) VALUES(?1, ?2, '[]', NULL)",
                            params![jid, stamp(now)],
                        )?;
                        Mark { at: now, ids: Vec::new() }
                    }
                };
                marks.push((jid.clone(), mark));
            }
            Ok(marks)
        })
    }

    /// Grava o que a leitura de `jid` mostrou. A marca anda junto com o pedido de rodada: um reinício não repete a mensagem.
    /// Devolve se a conversa espera rodada.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn personal_looked(&self, jid: &str, look: &Look) -> Result<bool, Error> {
        self.transaction(|tx| {
            if look.answered {
                tx.execute("UPDATE personal_watch SET since = NULL WHERE jid = ?1", [jid])?;
            }
            if let Some((mark, since)) = &look.news {
                tx.execute(
                    "UPDATE personal_watch SET seen_at = ?1, seen_ids = ?2, since = COALESCE(since, ?3) WHERE jid = ?4",
                    params![stamp(mark.at), serde_json::json!(mark.ids).to_string(), since.map(stamp), jid],
                )?;
            }
            let since: Option<Option<String>> =
                tx.query_row("SELECT since FROM personal_watch WHERE jid = ?1", [jid], |row| row.get(0)).optional()?;
            Ok(since.flatten().is_some())
        })
    }

    /// As conversas que esperam rodada, com o nome e o modo de agora em `Settings::watched_contacts`.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn queued_personal(&self) -> Result<Vec<WatchedChat>, Error> {
        let connection = self.lock()?;
        let queued: Vec<(String, String)> = connection
            .prepare("SELECT jid, since FROM personal_watch WHERE since IS NOT NULL ORDER BY since, jid")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?;
        if queued.is_empty() {
            return Ok(Vec::new());
        }
        let contacts = read_settings(&connection)?.watched_contacts;
        Ok(queued
            .into_iter()
            .filter_map(|(jid, since)| {
                let contact = contacts.iter().find(|contact| contact.number == WhatsappNumber::Personal && contact.jid == jid)?;
                Some(WatchedChat { name: contact.name.clone(), mode: contact.mode, jid, since })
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
                tx.execute("UPDATE personal_watch SET since = NULL WHERE jid = ?1", [&chat.jid])?;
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
                tx.execute("UPDATE personal_watch SET since = ?1 WHERE jid = ?2", params![chat.since, chat.jid])?;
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
        if connection.query_row("SELECT EXISTS(SELECT 1 FROM personal_watch)", [], |row| row.get::<_, bool>(0))? {
            connection.execute("DELETE FROM personal_watch", [])?;
        }
        Ok(())
    }
}
