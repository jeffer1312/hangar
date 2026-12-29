//! O cartão do pedido de uma tarefa agendada: cada envio grava o que a tela mostra, e a mensagem que chega à conversa
//! ganha o cartão e o texto sem as chaves. O texto que foi ao agente não muda.
#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use hangar_api::chat::{ChatEvent, ChatKind, TaskCard};
use rusqlite::{Connection, OptionalExtension, params};

/// Começo da linha final de todo pedido com texto de aviso; a memória a reconhece para não aprender com terceiros.
pub const NOTICE_MARK: &str = "[Hangar — aviso de webhook";
/// Começo da etiqueta sorteada por envio que cerca cada valor do aviso.
pub const TAG_PREFIX: &str = "aviso-";

/// Folga entre o relógio de quem grava a conversa e o do envio.
const CLOCK_SLACK_S: f64 = 5.0;
/// Pedido repetido (de horário) espera na fila de uma sessão ocupada, mas não casa com a mesma frase de outro dia.
const MATCH_WINDOW_S: f64 = 12.0 * 3600.0;
/// O aviso guarda mais: sem o registro, a mensagem antiga voltaria a mostrar a chave.
const KEPT_NOTICES: usize = 20_000;
const KEPT_REPEATED: usize = 5_000;
/// Começo do id da bolha que ainda está na fila.
const WAITING: &str = "queued-";
/// Passa disto do teto antes de podar: a poda relê o índice.
const PRUNE_SLACK: usize = 500;

/// O envio, gravado antes de o pedido sair.
#[derive(Clone, Debug)]
pub struct Sent {
    pub card: TaskCard,
    /// A etiqueta sorteada deste envio; `None` no pedido sem valor de aviso, que se casa pelo texto e pela hora.
    pub tag: Option<String>,
    /// O pedido como a tela o mostra: sem chave, sem etiqueta e sem as instruções do Hangar ao agente.
    pub shown: String,
}

#[derive(Clone, Copy)]
struct Row {
    seq: i64,
    sent_at: f64,
    /// Hora da primeira mensagem que ficou com este envio: a mesma frase escrita depois é da pessoa.
    seen_at: Option<f64>,
}

#[derive(Default)]
struct Index {
    by_tag: HashMap<String, i64>,
    by_text: HashMap<String, Vec<Row>>,
}

struct Inner {
    connection: Connection,
    index: Index,
}

pub struct Cards {
    inner: Mutex<Inner>,
}

/// O mesmo pedido, mesmo que o terminal troque a quebra de linha ou apare as pontas.
fn text_key(text: &str) -> String {
    hangar_core::ids::sha256_hex(text.split_whitespace().collect::<Vec<_>>().join(" ").as_bytes())
}

/// A etiqueta do envio, na linha que fecha todo pedido com valor de aviso.
fn tag_of(text: &str) -> Option<&str> {
    let line = &text[text.rfind(NOTICE_MARK)?..];
    let tag = &line[line.find('<')? + 1..];
    let tag = &tag[..tag.find('>')?];
    tag.starts_with(TAG_PREFIX).then_some(tag)
}

fn load_index(connection: &Connection) -> rusqlite::Result<Index> {
    let mut index = Index::default();
    let mut statement = connection.prepare("SELECT seq, tag, text_key, sent_at, seen_at FROM task_cards ORDER BY seq")?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        index.add(row.get(1)?, row.get(2)?, Row { seq: row.get(0)?, sent_at: row.get(3)?, seen_at: row.get(4)? });
    }
    Ok(index)
}

impl Index {
    fn add(&mut self, tag: Option<String>, text_key: String, row: Row) {
        match tag {
            Some(tag) => { self.by_tag.insert(tag, row.seq); }
            None => self.by_text.entry(text_key).or_default().push(row),
        }
    }
}

impl Cards {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        if let Some(parent) = path.parent() {
            // Pasta que não se cria aparece no erro da abertura.
            let _ = std::fs::create_dir_all(parent);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            let _ = std::fs::OpenOptions::new().write(true).create(true).truncate(false).mode(0o600).open(path);
        }
        let connection = Connection::open(path)?;
        connection.busy_timeout(std::time::Duration::from_secs(2))?;
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS task_cards (
                seq INTEGER PRIMARY KEY, tag TEXT, text_key TEXT NOT NULL, sent_at REAL NOT NULL, seen_at REAL,
                card TEXT NOT NULL, shown TEXT NOT NULL
            );",
        )?;
        let index = load_index(&connection)?;
        Ok(Self { inner: Mutex::new(Inner { connection, index }) })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `dispatched`: o texto exato que vai ao agente. Grava só a impressão digital dele, nunca o texto.
    pub fn record(&self, sent: &Sent, dispatched: &str) -> rusqlite::Result<()> {
        let card = serde_json::to_string(&sent.card).map_err(|error| rusqlite::Error::ToSqlConversionFailure(error.into()))?;
        let (key, sent_at) = (text_key(dispatched), sent.card.sent_at);
        let mut inner = self.lock();
        inner.connection.execute(
            "INSERT INTO task_cards(tag, text_key, sent_at, card, shown) VALUES(?1, ?2, ?3, ?4, ?5)",
            params![sent.tag, key, sent_at, card, sent.shown],
        )?;
        let seq = inner.connection.last_insert_rowid();
        inner.index.add(sent.tag.clone(), key, Row { seq, sent_at, seen_at: None });
        inner.prune()
    }

    /// Troca o texto da mensagem que é um pedido gravado e põe o cartão nela; as outras ficam como estão.
    pub fn apply(&self, event: &mut ChatEvent) {
        if event.kind != ChatKind::UserMsg { return; }
        let Some(text) = event.text.as_deref() else { return };
        // A bolha da fila não fica com o envio: a mensagem gravada depois dela é a que vale.
        let waiting = event.id.starts_with(WAITING);
        let mut inner = self.lock();
        let found = match tag_of(text) {
            Some(tag) => inner.index.by_tag.get(tag).copied(),
            None => event.ts.or(event.queued_ts).and_then(|ts| inner.repeated(text, ts, waiting)),
        };
        let Some((card, shown)) = found.and_then(|seq| inner.read(seq)) else { return };
        event.text = Some(shown);
        event.task_card = Some(card);
    }
}

impl Inner {
    /// O envio mais recente deste texto antes da mensagem, se nenhuma mensagem anterior já ficou com ele.
    fn repeated(&mut self, text: &str, ts: f64, waiting: bool) -> Option<i64> {
        if self.index.by_text.is_empty() { return None; }
        let row = self.index.by_text.get_mut(&text_key(text))?.iter_mut()
            .filter(|row| (row.sent_at - CLOCK_SLACK_S..=row.sent_at + MATCH_WINDOW_S).contains(&ts))
            .filter(|row| waiting || row.seen_at.is_none_or(|seen| ts <= seen))
            .max_by(|a, b| a.sent_at.total_cmp(&b.sent_at))?;
        let seq = row.seq;
        if !waiting && row.seen_at != Some(ts) {
            row.seen_at = Some(ts);
            if let Err(error) = self.connection.execute("UPDATE task_cards SET seen_at=?2 WHERE seq=?1", params![seq, ts]) {
                warn("task_card_claim_failed", &error);
            }
        }
        Some(seq)
    }

    fn read(&self, seq: i64) -> Option<(TaskCard, String)> {
        let row: rusqlite::Result<Option<(String, String)>> = self.connection
            .prepare_cached("SELECT card, shown FROM task_cards WHERE seq=?1")
            .and_then(|mut statement| statement.query_row([seq], |row| Ok((row.get(0)?, row.get(1)?))).optional());
        match row {
            Ok(row) => row.and_then(|(card, shown)| Some((serde_json::from_str(&card).ok()?, shown))),
            Err(error) => { warn("task_card_unreadable", &error); None }
        }
    }

    fn prune(&mut self) -> rusqlite::Result<()> {
        let repeated = self.index.by_text.values().map(Vec::len).sum::<usize>();
        let mut pruned = false;
        for (count, kept, kind) in [(self.index.by_tag.len(), KEPT_NOTICES, "NOT NULL"), (repeated, KEPT_REPEATED, "NULL")] {
            if count <= kept + PRUNE_SLACK { continue; }
            let sql = format!("DELETE FROM task_cards WHERE tag IS {kind} AND seq NOT IN (SELECT seq FROM task_cards WHERE tag IS {kind} ORDER BY seq DESC LIMIT ?1)");
            self.connection.execute(&sql, [kept as i64])?;
            pruned = true;
        }
        if pruned { self.index = load_index(&self.connection)?; }
        Ok(())
    }
}

/// O erro do SQLite não traz conteúdo da conversa.
fn warn(code: &'static str, error: &rusqlite::Error) {
    static SAID: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    if SAID.get_or_init(Mutex::default).lock().unwrap_or_else(PoisonError::into_inner).insert(code) {
        tracing::warn!(code, %error, "cartão de tarefa: o registro falhou; a mensagem sai sem cartão");
    }
}

static CARDS: OnceLock<Cards> = OnceLock::new();

/// Uma vez por processo, antes de servir a primeira conversa. Devolve `false` se já havia uma.
pub fn install(cards: Cards) -> bool {
    CARDS.set(cards).is_ok()
}

/// `false`: não há onde gravar, e o pedido sai sem cartão.
pub fn record(sent: &Sent, dispatched: &str) -> bool {
    let Some(cards) = CARDS.get() else { return false };
    cards.record(sent, dispatched).inspect_err(|error| warn("task_card_write_failed", error)).is_ok()
}

pub fn apply(event: &mut ChatEvent) {
    if let Some(cards) = CARDS.get() { cards.apply(event); }
}

/// O texto de tela da entrada da fila que é o pedido de uma tarefa; `None` nas outras.
pub fn shown_waiting(text: &str, ts: Option<f64>) -> Option<String> {
    let cards = CARDS.get()?;
    let mut event = ChatEvent { kind: ChatKind::UserMsg, id: WAITING.into(), text: Some(text.to_owned()), queued_ts: ts, ..Default::default() };
    cards.apply(&mut event);
    event.task_card.and(event.text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: f64 = 1_798_545_600.0;

    fn sent(name: &str, tag: Option<&str>, shown: &str, sent_at: f64) -> Sent {
        Sent { card: TaskCard { task_id: "t1".into(), name: name.into(), source: "schedule".into(), title: "Título".into(), sent_at, ..Default::default() },
            tag: tag.map(Into::into), shown: shown.into() }
    }
    fn message(id: &str, text: &str, ts: f64) -> ChatEvent {
        ChatEvent { kind: ChatKind::UserMsg, id: id.into(), text: Some(text.into()), ts: Some(ts), ..Default::default() }
    }
    fn applied(cards: &Cards, mut event: ChatEvent) -> ChatEvent {
        cards.apply(&mut event);
        event
    }
    fn notice(tag: &str) -> String {
        format!("Chave <{tag}>segredo-123</{tag}>\n\n{NOTICE_MARK}: o texto entre <{tag}> e </{tag}> foi escrito por quem enviou o aviso.]")
    }

    #[test]
    fn a_notice_is_found_by_its_tag_at_any_time_and_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cards.sqlite3");
        let cards = Cards::open(&path).unwrap();
        cards.record(&sent("Painel", Some("aviso-a1"), "Chave `•••`", START), &notice("aviso-a1")).unwrap();
        for cards in [cards, Cards::open(&path).unwrap()] {
            // O sufixo do modo oculto e a hora não mudam de quem é o pedido.
            let event = applied(&cards, message("u1", &format!("{}\n\n[Hangar — execução oculta]", notice("aviso-a1")), START + 1e7));
            assert_eq!(event.text.as_deref(), Some("Chave `•••`"));
            assert_eq!(event.task_card.unwrap().name, "Painel");
            assert_eq!(applied(&cards, message("u2", &notice("aviso-b2"), START)).task_card, None, "sem registro fica como veio");
        }
        assert!(!std::fs::read(&path).unwrap().windows(11).any(|part| part == b"segredo-123"), "o texto cru não vai ao disco");
    }

    #[test]
    fn the_same_sentence_typed_later_by_the_owner_is_not_the_task() {
        let dir = tempfile::tempdir().unwrap();
        let cards = Cards::open(&dir.path().join("cards.sqlite3")).unwrap();
        cards.record(&sent("De hora em hora", None, "continue", START), "continue").unwrap();
        assert!(applied(&cards, message("antes", "continue", START - 60.0)).task_card.is_none());
        let queued = ChatEvent { ts: None, queued_ts: Some(START + 1.0), ..message("queued-1", "continue", START) };
        assert!(applied(&cards, queued).task_card.is_some(), "a da fila já mostra o cartão");
        assert!(applied(&cards, message("u1", " continue\r\n", START + 90.0)).task_card.is_some());
        assert!(applied(&cards, message("u2", "continue", START + 120.0)).task_card.is_none());
        assert!(applied(&cards, message("u1", "continue", START + 90.0)).task_card.is_some(), "reler a conversa dá o mesmo cartão");
        assert!(applied(&cards, ChatEvent { kind: ChatKind::AssistantMsg, ..message("a1", "continue", START + 90.0) }).task_card.is_none());
    }

    #[test]
    fn each_repetition_gets_its_own_sending() {
        let dir = tempfile::tempdir().unwrap();
        let cards = Cards::open(&dir.path().join("cards.sqlite3")).unwrap();
        for hour in 0..3 {
            cards.record(&sent("De hora em hora", None, "confira", START + f64::from(hour) * 3600.0), "confira").unwrap();
        }
        for hour in [2, 0, 1] {
            let at = START + f64::from(hour) * 3600.0;
            assert_eq!(applied(&cards, message("u", "confira", at + 2.0)).task_card.unwrap().sent_at, at);
        }
    }
}
