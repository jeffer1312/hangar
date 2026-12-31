//! O WhatsApp pessoal do dono: o que conta como mensagem nova de um contato vigiado, quando uma resposta pode virar cartão e
//! as frases dela. Nada sai por ele sem o dono aprovar.
use chrono::{DateTime, Duration, Utc};
use hangar_api::assistant::{WatchMode, WatchedChat, WatchedContact, WhatsappNumber};
use hangar_core::phone::same_jid;
use serde_json::Value;

/// A resposta pelo número pessoal; também a ferramenta do cartão que o dono aprova.
pub const WHATSAPP_REPLY: &str = "whatsapp_reply";
/// A origem das pendências do número pessoal (`Pending::source`).
pub const SOURCE: &str = "whatsapp";

/// Silêncio na conversa antes de acordar a rodada: mensagens seguidas viram uma só.
const SETTLE: Duration = Duration::seconds(60);
/// Conversa que não para: a rodada sai mesmo assim.
const LONGEST_WAIT: Duration = Duration::minutes(10);
/// A mensagem que chega atrasada, com a hora anterior à última vista, ainda conta.
const LATE: Duration = Duration::minutes(5);
const GROUP: &str = "@g.us";
const NAME_MAX: usize = 80;

/// Até onde a conversa já foi vista.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    /// Quando entrou na lista: nada antes disso conta.
    pub entered: DateTime<Utc>,
    /// A hora da última mensagem vista.
    pub at: DateTime<Utc>,
    /// Os ids das vistas de [`Mark::from`] em diante.
    pub ids: Vec<String>,
}

impl Mark {
    /// De onde a conversa é relida.
    #[must_use]
    pub fn from(&self) -> DateTime<Utc> {
        self.entered.max(self.at - LATE)
    }

    /// A marca depois de ver `messages`.
    fn seen<'a>(&self, messages: impl Iterator<Item = &'a Said> + Clone) -> Self {
        let mut next = Self { at: messages.clone().map(|message| message.at).fold(self.at, Ord::max), ..self.clone() };
        let from = next.from();
        for message in messages.filter(|message| message.at >= from) {
            if !next.ids.contains(&message.id) {
                next.ids.push(message.id.clone());
            }
        }
        next
    }
}

/// Uma mensagem da conversa, sem o texto.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Said {
    at: DateTime<Utc>,
    id: String,
    own: bool,
    /// A mensagem que ela cita.
    reply_to: Option<String>,
}

/// As mensagens de `GET /v1/messages`, pela hora. A reação não pede resposta e fica de fora.
fn said(page: &Value) -> Vec<Said> {
    let mut messages: Vec<Said> = page["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|message| message["kind"] != "reaction")
        .filter_map(|message| {
            Some(Said {
                at: crate::parse_stamp(message["at"].as_str()?)?,
                id: message["id"].as_str()?.to_owned(),
                own: message["from_me"] == true,
                reply_to: message["reply_to"].as_str().map(str::to_owned),
            })
        })
        .collect();
    messages.sort_by_key(|message| message.at);
    messages
}

/// O dono já respondeu em `chat` depois de `read_at`, até onde a rodada tinha lido. No grupo ele fala de tudo: só conta a
/// mensagem que cita `message_id`, a respondida.
#[must_use]
pub fn owner_replied(page: &Value, chat: &str, read_at: DateTime<Utc>, message_id: Option<&str>) -> bool {
    let cites = |message: &Said| message_id.is_some() && message.reply_to.as_deref() == message_id;
    said(page).iter().any(|message| message.own && message.at > read_at && (!is_group(chat) || cites(message)))
}

/// A chave da pendência (`whatsapp:<chat>:<id>`), ou o próprio JID, é da conversa `chat`.
#[must_use]
pub fn is_about(key: &str, chat: &str) -> bool {
    key.split(':').any(|part| same_jid(part, chat))
}

/// O que uma leitura da conversa mostrou.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Look {
    /// O JID com que a conversa existe no serviço: o contato digitado pode ter o nono dígito a mais ou a menos.
    pub chat: String,
    /// A última mensagem do dono e a primeira dos outros depois dela: o que esperava rodada antes ele já viu.
    pub answered: Option<(DateTime<Utc>, Option<DateTime<Utc>>)>,
    /// A marca nova e a mensagem mais antiga à espera de rodada; `None` = nada novo, ou a conversa ainda corre.
    pub news: Option<(Mark, Option<DateTime<Utc>>)>,
}

/// Lê a resposta de `GET /v1/messages` contra a marca da conversa. Só conta o que veio depois da última mensagem do dono.
#[must_use]
pub fn look(page: &Value, mark: &Mark, now: DateTime<Utc>) -> Look {
    let messages = said(page);
    let own = messages.iter().rposition(|message| message.own);
    let later = &messages[own.map_or(0, |own| own + 1)..];
    let fresh = |message: &&Said| message.at >= mark.from() && !mark.ids.contains(&message.id);
    let waiting: Vec<DateTime<Utc>> = later.iter().filter(fresh).map(|message| message.at).collect();
    let settled = waiting.first().zip(waiting.last()).is_none_or(|(first, last)| now - *last >= SETTLE || now - *first >= LONGEST_WAIT);
    // A página cobre a folga inteira: os ids de antes dela não voltam.
    let base = Mark { ids: Vec::new(), ..mark.clone() };
    let news = (settled && messages.iter().any(|message| fresh(&message))).then(|| (base.seen(messages.iter()), waiting.first().copied()));
    Look {
        chat: page["chat"].as_str().unwrap_or_default().to_owned(),
        answered: own.map(|own| (messages[own].at, later.first().map(|message| message.at))),
        news,
    }
}

/// O que a rodada leu de uma conversa, somadas as páginas.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatRead {
    pub chat: String,
    /// Daqui até o fim do trecho nada ficou de fora.
    from: DateTime<Utc>,
    /// O trecho acaba logo antes desta mensagem (`before_id`).
    before: Option<String>,
    /// O trecho acaba nesta hora (`until`).
    until: Option<String>,
    messages: Vec<Said>,
}

impl ChatRead {
    /// O retorno de `whatsapp_read` aos argumentos `asked`; `None` sem mensagem nenhuma.
    #[must_use]
    pub fn of(page: &Value, asked: &Value) -> Option<Self> {
        let field = |key: &str| asked[key].as_str().filter(|value| !value.is_empty());
        let messages = said(page);
        let first = messages.first()?.at;
        let cut = page["more"] == true || page["truncated"] == true;
        let from = match field("since") {
            _ if cut => first,
            Some(since) => crate::parse_stamp(since).unwrap_or(first),
            None => DateTime::<Utc>::MIN_UTC,
        };
        let [before, until] = ["before_id", "until"].map(|key| field(key).map(str::to_owned));
        Some(Self { chat: page["chat"].as_str()?.to_owned(), from, before, until, messages })
    }

    /// Outra página da mesma conversa. Com um buraco entre as duas fica a mais nova: ninguém leu o que está no meio.
    pub fn join(&mut self, other: Self) {
        let older = if other.last() > self.last() { std::mem::replace(self, other) } else { other };
        if older.reaches(self) {
            self.from = self.from.min(older.from);
            self.messages.extend(older.messages);
        }
    }

    /// O trecho vai até o começo de `newer`.
    fn reaches(&self, newer: &Self) -> bool {
        self.before.as_ref().is_none_or(|before| newer.messages.iter().any(|message| message.id == *before))
            && self.until.as_deref().is_none_or(|until| crate::parse_stamp(until).is_some_and(|until| until >= newer.from))
    }

    /// A hora da última mensagem lida.
    #[must_use]
    pub fn last(&self) -> DateTime<Utc> {
        self.messages.iter().map(|message| message.at).max().unwrap_or(self.from)
    }

    /// A marca depois da leitura; `None` quando ela pulou mensagens que o vigia ainda não viu.
    #[must_use]
    pub fn advance(&self, mark: &Mark) -> Option<Mark> {
        (self.from <= mark.at).then(|| mark.seen(self.messages.iter()))
    }

    /// O que sobra na fila de quem esperava desde `since`, com a última mensagem vista em `seen`.
    #[must_use]
    pub fn left(&self, since: DateTime<Utc>, seen: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let last = self.last();
        if self.from > since || last < since { Some(since) } else { (seen > last).then_some(last) }
    }
}

/// A conversa é um grupo.
#[must_use]
pub fn is_group(chat: &str) -> bool {
    chat.ends_with(GROUP)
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
    // O contato digitado pode ter o nono dígito que a conversa não tem.
    let contact = contacts.iter().find(|contact| contact.number == WhatsappNumber::Personal && same_jid(&contact.jid, chat));
    match contact.map(|contact| contact.mode) {
        Some(WatchMode::Notify) => Some(ReplyBlock::NotifyOnly),
        Some(_) => None,
        None => is_group(chat).then_some(ReplyBlock::GroupNotWatched),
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
    Some(if is_group(chat) {
        format!("Responder no grupo {who} pelo seu WhatsApp: {text}")
    } else {
        format!("Responder a {who} pelo seu WhatsApp: {text}")
    })
}

/// A frase do servidor para a rodada que não escreveu nada, e o aviso dela no celular.
#[must_use]
pub fn headline(chats: &[WatchedChat]) -> String {
    let names: Vec<String> = chats
        .iter()
        .map(|chat| {
            let name = shown_name(&chat.name);
            let name = if name.is_empty() { chat.jid.split('@').next().unwrap_or(&chat.jid).to_owned() } else { name };
            if is_group(&chat.jid) { format!("grupo {name}") } else { name }
        })
        .collect();
    format!("Chegou mensagem no seu WhatsApp: {}.", names.join(", "))
}
