//! O WhatsApp pessoal do dono: o que conta como mensagem nova de um contato vigiado, quando uma resposta pode virar cartão e
//! as frases dela. Nada sai por ele sem o dono aprovar.
use chrono::{DateTime, Duration, Utc};
use hangar_api::assistant::{WatchMode, WatchedChat, WatchedContact, WhatsappNumber};
use serde_json::Value;

use crate::zap::watched_mode;

/// A resposta pelo número pessoal; também a ferramenta do cartão que o dono aprova.
pub const WHATSAPP_REPLY: &str = "whatsapp_reply";
/// A origem das pendências do número pessoal (`Pending::source`).
pub const SOURCE: &str = "whatsapp";

/// Silêncio na conversa antes de acordar a rodada: mensagens seguidas viram uma só.
const SETTLE: Duration = Duration::seconds(60);
/// Conversa que não para: a rodada sai mesmo assim.
const LONGEST_WAIT: Duration = Duration::minutes(10);
const GROUP: &str = "@g.us";
const NAME_MAX: usize = 80;

/// Até onde a conversa já foi vista: a hora da última mensagem e os ids das que chegaram nesse segundo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    pub at: DateTime<Utc>,
    pub ids: Vec<String>,
}

/// O que uma leitura da conversa mostrou.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Look {
    /// O dono escreveu depois da marca: o que esperava rodada antes disso ele já viu.
    pub answered: bool,
    /// A marca nova e a mensagem mais antiga à espera de rodada; `None` = nada novo, ou a conversa ainda corre.
    pub news: Option<(Mark, Option<DateTime<Utc>>)>,
}

/// Lê a resposta de `GET /v1/messages` contra a marca da conversa. Só conta o que veio depois da última mensagem do dono.
#[must_use]
pub fn look(page: &Value, mark: &Mark, now: DateTime<Utc>) -> Look {
    let mut fresh: Vec<(DateTime<Utc>, &str, bool)> = page["messages"]
        .as_array()
        .into_iter()
        .flatten()
        // A reação não pede resposta.
        .filter(|message| message["kind"] != "reaction")
        .filter_map(|message| Some((crate::parse_stamp(message["at"].as_str()?)?, message["id"].as_str()?, message["from_me"] == true)))
        .filter(|(at, id, _)| *at > mark.at || (*at == mark.at && !mark.ids.iter().any(|seen| seen == id)))
        .collect();
    fresh.sort_by_key(|(at, ..)| *at);
    let own = fresh.iter().rposition(|(_, _, from_me)| *from_me);
    let waiting = &fresh[own.map_or(0, |own| own + 1)..];
    let settled = waiting
        .first()
        .zip(waiting.last())
        .is_none_or(|((first, ..), (last, ..))| now - *last >= SETTLE || now - *first >= LONGEST_WAIT);
    let news = fresh.last().filter(|_| settled).map(|(at, ..)| {
        let mut ids: Vec<String> = fresh.iter().filter(|(other, ..)| other == at).map(|(_, id, _)| (*id).to_owned()).collect();
        if *at == mark.at {
            ids.extend(mark.ids.iter().cloned());
        }
        (Mark { at: *at, ids }, waiting.first().map(|(first, ..)| *first))
    });
    Look { answered: own.is_some(), news }
}

/// Por que a rodada não prepara resposta para a conversa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplyBlock {
    /// Contato vigiado em "Só avisar".
    NotifyOnly,
    /// Grupo só entra quando o dono o marcou.
    GroupNotWatched,
}

/// A conversa que o dono não pediu naquela rodada segue a escolha dele nos contatos vigiados do número pessoal.
#[must_use]
pub fn reply_block(contacts: &[WatchedContact], chat: &str) -> Option<ReplyBlock> {
    match watched_mode(contacts, WhatsappNumber::Personal, chat) {
        Some(WatchMode::Notify) => Some(ReplyBlock::NotifyOnly),
        Some(_) => None,
        None => chat.ends_with(GROUP).then_some(ReplyBlock::GroupNotWatched),
    }
}

/// O nome da conversa para o cartão, sem os caracteres que não aparecem: quem escreve escolhe o próprio nome.
#[must_use]
pub fn shown_name(name: &str) -> String {
    let hidden = |c: char| c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}');
    name.chars().filter(|c| !hidden(*c)).take(NAME_MAX).collect::<String>().trim().to_owned()
}

/// A frase do cartão de resposta: para quem vai, com o número, e o texto inteiro.
#[must_use]
pub fn reply_preview(arguments: &Value) -> Option<String> {
    let field = |key: &str| arguments.get(key).and_then(Value::as_str).map(str::trim).filter(|value| !value.is_empty());
    let (chat, text) = (field("chat")?, field("text")?);
    let number = chat.split('@').next().unwrap_or(chat);
    let who = field("name").filter(|name| *name != number).map_or_else(|| number.to_owned(), |name| format!("{name} ({number})"));
    Some(if chat.ends_with(GROUP) {
        format!("Responder no grupo {who} pelo seu WhatsApp: {text}")
    } else {
        format!("Responder a {who} pelo seu WhatsApp: {text}")
    })
}

/// A frase do servidor para a rodada que não escreveu nada, e o corpo do push dela.
#[must_use]
pub fn headline(chats: &[WatchedChat]) -> String {
    let names: Vec<String> = chats
        .iter()
        .map(|chat| {
            let name = shown_name(&chat.name);
            let name = if name.is_empty() { chat.jid.split('@').next().unwrap_or(&chat.jid).to_owned() } else { name };
            if chat.jid.ends_with(GROUP) { format!("grupo {name}") } else { name }
        })
        .collect();
    format!("Chegou mensagem no seu WhatsApp: {}.", names.join(", "))
}
