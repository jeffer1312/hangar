//! O cartão do pedido de uma tarefa agendada: cada envio grava o que a tela mostra, e a mensagem que chega à conversa
//! ganha o cartão e o texto sem as chaves. O texto que foi ao agente não muda.
#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use hangar_api::chat::{ChatEvent, ChatKind, TaskCard};
use rusqlite::{Connection, OptionalExtension, params};

/// Começo da linha final de todo pedido com texto de aviso; a memória a reconhece para não aprender com terceiros.
pub const NOTICE_MARK: &str = "[Hangar — aviso de webhook";
/// Começo da etiqueta sorteada por envio que cerca cada valor do aviso.
pub const TAG_PREFIX: &str = "aviso-";

/// No lugar do valor de um aviso cujo registro não se lê.
const HIDDEN: &str = "•••";
/// Folga entre o relógio de quem grava a conversa e o do envio.
const CLOCK_SLACK_S: f64 = 5.0;
/// Pedido repetido (de horário) espera na fila de uma sessão ocupada, mas não casa com a mesma frase de outro dia.
const MATCH_WINDOW_S: f64 = 12.0 * 3600.0;
/// Sem saber a conversa do envio, só a mensagem logo depois dele: a mesma frase noutra conversa é da pessoa.
const UNBOUND_WINDOW_S: f64 = 600.0;
/// Há transcript que grava a hora sem a fração; a da fila tem.
const TRUNCATED_TS_SLACK_S: f64 = 1.0;
/// O aviso guarda mais: sem o registro, a mensagem antiga perde o cartão e mostra os valores escondidos.
const KEPT_NOTICES: usize = 20_000;
const KEPT_REPEATED: usize = 5_000;
/// Começo do id da bolha que ainda está na fila.
const WAITING: &str = "queued-";
/// Passa disto do teto antes de podar.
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

/// Pedido com etiqueta. As palavras antes e depois da linha final dizem onde ele começa e acaba numa mensagem maior.
#[derive(Clone)]
struct Notice {
    seq: i64,
    key: String,
    before: usize,
    after: usize,
}

/// A mensagem que ficou com o envio: a mesma frase escrita depois é da pessoa.
#[derive(Clone)]
struct Claim {
    ts: f64,
    id: String,
}

/// Pedido sem etiqueta.
struct Repeated {
    seq: i64,
    key: String,
    sent_at: f64,
    /// `None`: a abertura ainda não disse em que conversa o pedido caiu.
    conversation: Option<String>,
    claim: Option<Claim>,
    /// A bolha da fila que mostra este envio enquanto a mensagem não chega; só na memória.
    waiting: Option<Claim>,
}

#[derive(Default)]
struct Index {
    notices: HashMap<String, Notice>,
    /// Pela hora do envio.
    repeated: Vec<Repeated>,
}

/// Quem pega os dois trincos pega a conexão antes; a mensagem que não é pedido de tarefa nunca espera o disco.
pub struct Cards {
    connection: Mutex<Connection>,
    index: Mutex<Index>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// O mesmo pedido, mesmo que o terminal troque a quebra de linha ou apare as pontas.
fn text_key(text: &str) -> String {
    hangar_core::ids::sha256_hex(text.split_whitespace().collect::<Vec<_>>().join(" ").as_bytes())
}

/// Onde começa a linha final de cada pedido com etiqueta, e a etiqueta dela.
fn notice_lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.match_indices(NOTICE_MARK).filter_map(|(at, _)| {
        let line = text[at..].lines().next()?;
        let tag = &line[line.find('<')? + 1..];
        let tag = &tag[..tag.find('>')?];
        tag.starts_with(TAG_PREFIX).then_some((at, tag))
    })
}

/// O pedido em volta da linha final que começa em `at`.
fn request_around(text: &str, at: usize, notice: &Notice) -> Option<Range<usize>> {
    let offset = |word: &str| word.as_ptr() as usize - text.as_ptr() as usize;
    let start = match notice.before {
        0 => at,
        words => offset(text[..at].split_whitespace().rev().nth(words - 1)?),
    };
    let last = text[at..].split_whitespace().nth(notice.after.checked_sub(1)?)?;
    let range = start..offset(last) + last.len();
    (text_key(&text[range.clone()]) == notice.key).then_some(range)
}

/// `text` sem o que está entre a etiqueta e o fechamento dela.
fn hide_tagged(mut text: &str, tag: &str) -> String {
    let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
    let mut out = String::with_capacity(text.len());
    while let Some((before, value)) = text.split_once(open.as_str()) {
        out.push_str(before);
        out.push_str(HIDDEN);
        text = value.split_once(close.as_str()).map_or("", |(_, rest)| rest);
    }
    out.push_str(text);
    out
}

/// Troca cada pedido de `text` pelo texto de tela e conserva o resto. O cartão só vale quando a mensagem é o pedido inteiro.
/// Pedido que `find` não reconhece sai com os valores escondidos: sem o registro, não há como saber qual deles é a chave.
fn rewrite<'t>(text: &'t str, lines: Vec<(usize, &'t str)>, find: impl Fn(usize, &str) -> Option<(Range<usize>, TaskCard, String)>) -> (String, Option<TaskCard>) {
    let (mut out, mut copied, mut card) = (String::with_capacity(text.len()), 0, None);
    for (at, tag) in lines {
        if at < copied { continue; }
        match find(at, tag).filter(|(range, ..)| range.start >= copied) {
            Some((range, its_card, shown)) => {
                if text[..range.start].trim().is_empty() && text[range.end..].trim().is_empty() { card = Some(its_card); }
                out.push_str(&text[copied..range.start]);
                out.push_str(&shown);
                copied = range.end;
            }
            None => {
                out.push_str(&hide_tagged(&text[copied..at], tag));
                copied = at;
            }
        }
    }
    out.push_str(&text[copied..]);
    (out, card)
}

impl Repeated {
    fn is_of(&self, id: &str, ts: f64, conversation: Option<&str>) -> bool {
        // A conversa levada a outro agente mostra a mesma mensagem com outra identidade.
        if self.claim.as_ref().is_some_and(|claim| claim.id == id && claim.ts == ts) { return true; }
        let here = match (&self.conversation, conversation) {
            (Some(own), Some(read)) => own == read,
            (None, _) => ts <= self.sent_at + UNBOUND_WINDOW_S,
            (Some(_), None) => true,
        };
        if !here { return false; }
        if !id.starts_with(WAITING) { return self.claim.as_ref().is_none_or(|claim| claim.id == id || ts <= claim.ts); }
        self.claim.as_ref().is_none_or(|claim| ts <= claim.ts + TRUNCATED_TS_SLACK_S)
            && self.waiting.as_ref().is_none_or(|claim| claim.id == id || ts < claim.ts)
    }
}

impl Index {
    fn load(connection: &Connection) -> rusqlite::Result<Self> {
        let mut index = Self::default();
        let mut statement = connection.prepare(
            "SELECT seq, tag, text_key, words_before, words_after, sent_at, conversation, seen_at, seen_id FROM task_cards ORDER BY sent_at, seq",
        )?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let (seq, key) = (row.get(0)?, row.get(2)?);
            if let Some(tag) = row.get(1)? {
                let words = |at: usize| row.get::<_, i64>(at).map(|count| usize::try_from(count).unwrap_or(0));
                index.notices.insert(tag, Notice { seq, key, before: words(3)?, after: words(4)? });
                continue;
            }
            let claim = row.get::<_, Option<f64>>(7)?.zip(row.get(8)?).map(|(ts, id)| Claim { ts, id });
            index.repeated.push(Repeated { seq, key, sent_at: row.get(5)?, conversation: row.get(6)?, claim, waiting: None });
        }
        Ok(index)
    }

    /// Os envios que uma mensagem desta hora pode ser.
    fn around(&self, ts: f64) -> Range<usize> {
        let start = self.repeated.partition_point(|row| row.sent_at < ts - MATCH_WINDOW_S);
        start..self.repeated.partition_point(|row| row.sent_at <= ts + CLOCK_SLACK_S).max(start)
    }

    fn row(&mut self, seq: i64) -> Option<&mut Repeated> {
        self.repeated.iter_mut().find(|row| row.seq == seq)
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
                seq INTEGER PRIMARY KEY AUTOINCREMENT, tag TEXT, text_key TEXT NOT NULL, words_before INTEGER NOT NULL,
                words_after INTEGER NOT NULL, sent_at REAL NOT NULL, conversation TEXT, seen_at REAL, seen_id TEXT,
                card TEXT NOT NULL, shown TEXT NOT NULL
            );",
        )?;
        let index = Index::load(&connection)?;
        Ok(Self { connection: Mutex::new(connection), index: Mutex::new(index) })
    }

    /// `dispatched`: o texto exato que vai ao agente. Grava só a impressão digital dele, nunca o texto. Devolve o número do
    /// envio, para [`Self::bind`] e [`Self::forget`].
    pub fn record(&self, sent: &Sent, dispatched: &str) -> rusqlite::Result<i64> {
        let card = serde_json::to_string(&sent.card).map_err(|error| rusqlite::Error::ToSqlConversionFailure(error.into()))?;
        let (key, sent_at) = (text_key(dispatched), sent.card.sent_at);
        let words = |text: &str| text.split_whitespace().count();
        let (before, after) = sent.tag.as_deref()
            .and_then(|tag| notice_lines(dispatched).find(|(_, found)| *found == tag))
            .map_or((0, 0), |(at, _)| (words(&dispatched[..at]), words(&dispatched[at..])));
        let connection = lock(&self.connection);
        connection.execute(
            "INSERT INTO task_cards(tag, text_key, words_before, words_after, sent_at, card, shown) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![sent.tag, key, before as i64, after as i64, sent_at, card, sent.shown],
        )?;
        let seq = connection.last_insert_rowid();
        let mut index = lock(&self.index);
        match &sent.tag {
            Some(tag) => { index.notices.insert(tag.clone(), Notice { seq, key, before, after }); }
            None => {
                let at = index.repeated.partition_point(|row| row.sent_at <= sent_at);
                index.repeated.insert(at, Repeated { seq, key, sent_at, conversation: None, claim: None, waiting: None });
            }
        }
        prune(&connection, &mut index)?;
        Ok(seq)
    }

    /// A conversa em que o pedido caiu, conhecida só depois do envio.
    pub fn bind(&self, seq: i64, conversation: &str) -> rusqlite::Result<()> {
        {
            let mut index = lock(&self.index);
            let Some(row) = index.row(seq).filter(|row| row.conversation.as_deref() != Some(conversation)) else { return Ok(()) };
            // Quem ficou com ele antes, noutra conversa, era a mesma frase da pessoa.
            if row.conversation.is_some() { row.claim = None; }
            row.conversation = Some(conversation.to_owned());
        }
        self.save(seq)
    }

    /// O envio foi recusado: a mesma frase que aparecer depois não é dele.
    pub fn forget(&self, seq: i64) -> rusqlite::Result<()> {
        let connection = lock(&self.connection);
        let mut index = lock(&self.index);
        index.repeated.retain(|row| row.seq != seq);
        index.notices.retain(|_, notice| notice.seq != seq);
        drop(index);
        connection.execute("DELETE FROM task_cards WHERE seq=?1", [seq]).map(|_| ())
    }

    /// Troca o texto da mensagem que é um pedido gravado e põe o cartão nela; as outras ficam como estão. `conversation`: a de
    /// onde ela foi lida; sem saber, só se reconhecem o pedido com etiqueta e a entrada da fila.
    pub fn apply(&self, event: &mut ChatEvent, conversation: Option<&str>) {
        if event.kind != ChatKind::UserMsg { return; }
        let Some(text) = event.text.as_deref() else { return };
        let lines: Vec<_> = notice_lines(text).collect();
        let (shown, card) = if !lines.is_empty() {
            rewrite(text, lines, |at, tag| {
                let notice = lock(&self.index).notices.get(tag).cloned()?;
                let range = request_around(text, at, &notice)?;
                let (card, shown) = self.read(notice.seq)?;
                Some((range, card, shown))
            })
        } else {
            let conversation = conversation.filter(|id| !id.is_empty());
            let Some(ts) = event.ts.or(event.queued_ts).or(event.line_ts) else { return };
            let Some((card, shown)) = self.repeated(text, &event.id, ts, conversation).and_then(|seq| self.read(seq)) else { return };
            (shown, Some(card))
        };
        event.text = Some(shown);
        event.task_card = card;
    }

    /// O envio mais recente deste texto que a mensagem pode ser; ela fica com ele.
    fn repeated(&self, text: &str, id: &str, ts: f64, conversation: Option<&str>) -> Option<i64> {
        let waiting = id.starts_with(WAITING);
        if conversation.is_none() && !waiting { return None; }
        if lock(&self.index).around(ts).is_empty() { return None; }
        // Fora do trinco: a mensagem pode ser enorme.
        let key = text_key(text);
        let mut index = lock(&self.index);
        let around = index.around(ts);
        let row = index.repeated[around].iter_mut().rev().find(|row| row.key == key && row.is_of(id, ts, conversation))?;
        let seq = row.seq;
        let Some(conversation) = conversation else { return Some(seq) };
        let claim = if waiting { &mut row.waiting } else { &mut row.claim };
        if claim.as_ref().is_some_and(|claim| claim.id == id) { return Some(seq); }
        *claim = Some(Claim { ts, id: id.to_owned() });
        if waiting { return Some(seq); }
        row.conversation.get_or_insert_with(|| conversation.to_owned());
        drop(index);
        if let Err(error) = self.save(seq) { warn("task_card_claim_failed", &error); }
        Some(seq)
    }

    /// Grava de quem é o envio agora: a última gravação sempre leva o que está na memória.
    fn save(&self, seq: i64) -> rusqlite::Result<()> {
        let connection = lock(&self.connection);
        let Some((conversation, claim)) = lock(&self.index).row(seq).map(|row| (row.conversation.clone(), row.claim.clone())) else { return Ok(()) };
        let (ts, id) = claim.map_or((None, None), |claim| (Some(claim.ts), Some(claim.id)));
        connection.execute("UPDATE task_cards SET conversation=?2, seen_at=?3, seen_id=?4 WHERE seq=?1", params![seq, conversation, ts, id]).map(|_| ())
    }

    fn read(&self, seq: i64) -> Option<(TaskCard, String)> {
        let row: rusqlite::Result<Option<(String, String)>> = lock(&self.connection)
            .prepare_cached("SELECT card, shown FROM task_cards WHERE seq=?1")
            .and_then(|mut statement| statement.query_row([seq], |row| Ok((row.get(0)?, row.get(1)?))).optional());
        let (card, shown) = row.inspect_err(|error| warn("task_card_unreadable", error)).ok()??;
        // Só a classe do erro: a mensagem do JSON pode citar o valor.
        let card = serde_json::from_str(&card).inspect_err(|error| warn("task_card_unreadable", &format!("{:?}", error.classify()))).ok()?;
        Some((card, shown))
    }

    /// Muda quando muda o que o registro põe nesta conversa sem o arquivo dela mudar; `None` sem envio nela.
    pub fn mark(&self, conversation: &str) -> Option<u64> {
        let index = lock(&self.index);
        let mut hasher = DefaultHasher::new();
        let mut any = false;
        for row in index.repeated.iter().filter(|row| row.conversation.as_deref() == Some(conversation)) {
            any = true;
            (row.seq, row.claim.as_ref().map(|claim| (claim.ts.to_bits(), &claim.id))).hash(&mut hasher);
        }
        any.then(|| hasher.finish())
    }
}

fn prune(connection: &Connection, index: &mut Index) -> rusqlite::Result<()> {
    for (count, kept, kind) in [(index.notices.len(), KEPT_NOTICES, "NOT NULL"), (index.repeated.len(), KEPT_REPEATED, "NULL")] {
        if count <= kept + PRUNE_SLACK { continue; }
        let last: i64 = connection.query_row(
            &format!("SELECT seq FROM task_cards WHERE tag IS {kind} ORDER BY seq DESC LIMIT 1 OFFSET ?1"), [kept as i64], |row| row.get(0))?;
        connection.execute(&format!("DELETE FROM task_cards WHERE tag IS {kind} AND seq <= ?1"), [last])?;
        if kind == "NULL" { index.repeated.retain(|row| row.seq > last); } else { index.notices.retain(|_, notice| notice.seq > last); }
    }
    Ok(())
}

/// O erro do SQLite não traz conteúdo da conversa.
fn warn(code: &'static str, error: &dyn std::fmt::Display) {
    if hangar_core::warn_limit::allow(None, code) {
        tracing::warn!(code, %error, "cartão de tarefa: o registro falhou; a mensagem sai sem cartão");
    }
}

static CARDS: OnceLock<Cards> = OnceLock::new();

/// Uma vez por processo, antes de servir a primeira conversa.
pub fn install(cards: Cards) {
    let _ = CARDS.set(cards);
}

/// `None`: não gravou, e o pedido sai sem cartão.
pub fn record(sent: &Sent, dispatched: &str) -> Option<i64> {
    CARDS.get()?.record(sent, dispatched).inspect_err(|error| warn("task_card_write_failed", error)).ok()
}

pub fn bind(seq: i64, conversation: &str) {
    settled(CARDS.get().map(|cards| cards.bind(seq, conversation)));
}

pub fn forget(seq: i64) {
    settled(CARDS.get().map(|cards| cards.forget(seq)));
}

fn settled(done: Option<rusqlite::Result<()>>) {
    if let Some(Err(error)) = done { warn("task_card_settle_failed", &error); }
}

pub fn apply(event: &mut ChatEvent, conversation: Option<&str>) {
    if let Some(cards) = CARDS.get() { return cards.apply(event, conversation); }
    let Some(text) = event.text.as_deref().filter(|_| event.kind == ChatKind::UserMsg) else { return };
    let lines: Vec<_> = notice_lines(text).collect();
    if !lines.is_empty() { event.text = Some(rewrite(text, lines, |_, _| None).0); }
}

/// O texto de tela da entrada `id` da fila, quando difere do gravado: editar por ele mandaria ao agente o texto mascarado.
pub fn masked_waiting(id: &str, text: &str, ts: Option<f64>) -> Option<String> {
    let mut event = ChatEvent { kind: ChatKind::UserMsg, id: format!("{WAITING}{id}"), text: Some(text.to_owned()), queued_ts: ts, ..Default::default() };
    apply(&mut event, None);
    event.text.filter(|shown| shown != text)
}

pub fn mark(conversation: &str) -> Option<u64> {
    CARDS.get()?.mark(conversation)
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: f64 = 1_798_545_600.0;
    const HERE: Option<&str> = Some("conversa");

    fn sent(name: &str, tag: Option<&str>, shown: &str, sent_at: f64) -> Sent {
        Sent { card: TaskCard { task_id: "t1".into(), name: name.into(), source: "schedule".into(), title: "Título".into(), sent_at, ..Default::default() },
            tag: tag.map(Into::into), shown: shown.into() }
    }
    fn message(id: &str, text: &str, ts: f64) -> ChatEvent {
        ChatEvent { kind: ChatKind::UserMsg, id: id.into(), text: Some(text.into()), ts: Some(ts), ..Default::default() }
    }
    fn queued(id: &str, text: &str, ts: f64) -> ChatEvent {
        ChatEvent { ts: None, queued_ts: Some(ts), ..message(id, text, ts) }
    }
    fn applied(cards: &Cards, mut event: ChatEvent) -> ChatEvent {
        cards.apply(&mut event, HERE);
        event
    }
    fn is_card(cards: &Cards, event: ChatEvent) -> bool {
        applied(cards, event).task_card.is_some()
    }
    fn notice(tag: &str) -> String {
        format!("Chave <{tag}>segredo-123</{tag}>\n\n{NOTICE_MARK}: o texto entre <{tag}> e </{tag}> foi escrito por quem enviou o aviso.]")
    }
    fn open(dir: &tempfile::TempDir) -> Cards {
        Cards::open(&dir.path().join("cards.sqlite3")).unwrap()
    }

    #[test]
    fn a_notice_is_found_by_its_tag_at_any_time_and_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let cards = open(&dir);
        // O sufixo do modo oculto vai junto no despacho.
        let request = format!("{}\n\n[Hangar — execução oculta: responda pouco.]", notice("aviso-a1"));
        cards.record(&sent("Painel", Some("aviso-a1"), "Chave `•••`", START), &request).unwrap();
        for cards in [cards, open(&dir)] {
            let event = applied(&cards, message("u1", &request.replace("\n\n", "\r\n"), START + 1e7));
            assert_eq!(event.text.as_deref(), Some("Chave `•••`"));
            assert_eq!(event.task_card.unwrap().name, "Painel");
        }
        let stored = std::fs::read(dir.path().join("cards.sqlite3")).unwrap();
        assert!(!stored.windows(11).any(|part| part == b"segredo-123"), "o texto cru não vai ao disco");
    }

    #[test]
    fn what_the_owner_wrote_around_a_request_stays() {
        let dir = tempfile::tempdir().unwrap();
        let cards = open(&dir);
        let (one, two) = (notice("aviso-a1"), notice("aviso-b2"));
        cards.record(&sent("Um", Some("aviso-a1"), "PEDIDO UM", START), &one).unwrap();
        cards.record(&sent("Dois", Some("aviso-b2"), "PEDIDO DOIS", START), &two).unwrap();
        for (text, shown) in [
            (format!("antes disso\n{one}"), "antes disso\nPEDIDO UM"),
            (format!("{one}\ne depois isto"), "PEDIDO UM\ne depois isto"),
            (format!("{one}\n{two}"), "PEDIDO UM\nPEDIDO DOIS"),
        ] {
            let event = applied(&cards, message("u1", &text, START + 1.0));
            assert_eq!((event.text.as_deref(), event.task_card), (Some(shown), None));
        }
    }

    #[test]
    fn a_request_without_a_readable_record_hides_its_values() {
        let dir = tempfile::tempdir().unwrap();
        let cards = open(&dir);
        let seq = cards.record(&sent("Um", Some("aviso-a1"), "PEDIDO UM", START), &notice("aviso-a1")).unwrap();
        lock(&cards.connection).execute("UPDATE task_cards SET card='{' WHERE seq=?1", [seq]).unwrap();
        for text in [notice("aviso-a1"), notice("aviso-zz")] {
            let event = applied(&cards, message("u1", &format!("oi\n{text}"), START));
            let shown = event.text.unwrap();
            assert!(shown.starts_with("oi\nChave •••\n") && !shown.contains("segredo-123"), "{shown}");
            assert_eq!(event.task_card, None);
        }
    }

    #[test]
    fn the_same_sentence_typed_later_by_the_owner_is_not_the_task() {
        let dir = tempfile::tempdir().unwrap();
        let cards = open(&dir);
        cards.record(&sent("De hora em hora", None, "continue", START), "continue").unwrap();
        assert!(!is_card(&cards, message("antes", "continue", START - 60.0)));
        assert!(is_card(&cards, queued("queued-1", "continue", START + 1.0)), "a da fila já mostra o cartão");
        assert!(!is_card(&cards, queued("queued-2", "continue", START + 30.0)), "a que a pessoa pôs na fila depois não é a da tarefa");
        assert!(is_card(&cards, message("u1", " continue\r\n", START + 90.0)));
        assert!(!is_card(&cards, message("u2", "continue", START + 120.0)));
        assert!(!is_card(&cards, queued("queued-3", "continue", START + 130.0)), "o envio já ficou com outra mensagem");
        for cards in [cards, open(&dir)] {
            assert!(is_card(&cards, message("u1", "continue", START + 90.0)), "reler a conversa dá o mesmo cartão");
            assert!(!is_card(&cards, message("u2", "continue", START + 120.0)));
        }
    }

    #[test]
    fn the_same_message_recorded_twice_keeps_its_card() {
        let dir = tempfile::tempdir().unwrap();
        let cards = open(&dir);
        cards.record(&sent("Tarefa", None, "continue", START), "continue").unwrap();
        assert!(is_card(&cards, message("delivery:d-1", "continue", START + 3.0)));
        assert!(is_card(&cards, message("delivery:d-1", "continue", START + 10.0)), "o mesmo id com a hora do outro registro");
    }

    #[test]
    fn the_same_sentence_in_another_conversation_is_not_the_task() {
        let dir = tempfile::tempdir().unwrap();
        let cards = open(&dir);
        let elsewhere = |ts: f64| {
            let mut event = message("x1", "continue", ts);
            cards.apply(&mut event, Some("outra"));
            event.task_card.is_some()
        };
        let seq = cards.record(&sent("Tarefa", None, "continue", START), "continue").unwrap();
        assert!(!elsewhere(START + UNBOUND_WINDOW_S + 1.0), "sem a conversa do envio, só logo depois dele");
        assert!(elsewhere(START + 1.0));
        cards.bind(seq, "conversa").unwrap();
        assert!(!elsewhere(START + 2.0));
        assert!(is_card(&cards, message("u1", "continue", START + 5000.0)));
        assert!(cards.mark("conversa").is_some() && cards.mark("outra").is_none());
    }

    #[test]
    fn a_refused_sending_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let cards = open(&dir);
        let seq = cards.record(&sent("Tarefa", None, "continue", START), "continue").unwrap();
        cards.forget(seq).unwrap();
        for cards in [cards, open(&dir)] { assert!(!is_card(&cards, message("u1", "continue", START + 1.0))); }
    }

    #[test]
    fn each_repetition_gets_its_own_sending() {
        let dir = tempfile::tempdir().unwrap();
        let cards = open(&dir);
        for hour in 0..3 {
            let seq = cards.record(&sent("De hora em hora", None, "confira", START + f64::from(hour) * 3600.0), "confira").unwrap();
            cards.bind(seq, "conversa").unwrap();
        }
        for hour in [2, 0, 1] {
            let at = START + f64::from(hour) * 3600.0;
            assert_eq!(applied(&cards, message(&format!("u{hour}"), "confira", at + 2.0)).task_card.unwrap().sent_at, at);
        }
    }
}
