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
use serde_json::Value;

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

/// Uma entrada da fila do Hangar.
#[derive(Clone, Debug)]
pub struct Queued {
    pub id: String,
    pub text: String,
    pub ts: f64,
    /// Quando saiu para o agente: `None` ainda espera, e `INFINITY` saiu junto com outra, sem mensagem só dela.
    pub left_at: Option<f64>,
}

/// As linhas da fila como o registro as confere; o lote entregue dá uma entrada por mensagem que juntou.
pub fn queued_entries(rows: &[Value], waits: impl Fn(&Value) -> bool) -> Vec<Queued> {
    let mut entries = Vec::new();
    for row in rows.iter().filter(|row| row["papel"] != "assistant") {
        let members = row["batch_entries"].as_array().map_or(std::slice::from_ref(row), Vec::as_slice);
        let left_at = if waits(row) { None } else if members.len() > 1 { Some(f64::INFINITY) } else {
            Some(["claimed_ts", "dispatched_ts"].iter().find_map(|key| row[*key].as_f64()).unwrap_or(0.0))
        };
        entries.extend(members.iter().filter_map(|member| Some(Queued {
            id: member["id"].as_str()?.to_owned(),
            text: hangar_core::handoff::strip_inline_dossier(member["text"].as_str()?),
            ts: member["ts"].as_f64().unwrap_or(0.0),
            left_at,
        })));
    }
    entries
}

/// As entradas da fila durável de uma sessão, pela chave dela.
type QueueReader = Box<dyn Fn(&str) -> std::io::Result<Vec<Queued>> + Send + Sync>;

/// Pedido sem etiqueta.
struct Repeated {
    seq: i64,
    key: String,
    words: usize,
    /// A `rolling_sum` do texto que foi ao agente.
    sum: u64,
    sent_at: f64,
    /// A chave da sessão que o recebeu.
    session: Option<String>,
    /// `None`: o agente ainda não criou a conversa em que o pedido caiu.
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
    queue: Option<QueueReader>,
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

/// `text` com os pedidos de aviso trocados pelo texto de tela, e o cartão; `None` quando não há nenhum.
fn notices(cards: Option<&Cards>, text: &str) -> Option<(String, Option<TaskCard>)> {
    let lines: Vec<_> = notice_lines(text).collect();
    if lines.is_empty() { return None; }
    Some(rewrite(text, lines, |at, tag| {
        let cards = cards?;
        let notice = lock(&cards.index).notices.get(tag).cloned()?;
        let range = request_around(text, at, &notice)?;
        let (card, shown) = cards.read(notice.seq)?;
        Some((range, card, shown))
    }))
}

fn read_at(event: &ChatEvent) -> Option<f64> {
    event.ts.or(event.queued_ts).or(event.line_ts)
}

/// Módulo e base da soma que se atualiza de palavra em palavra.
const SUM_PRIME: u64 = (1 << 61) - 1;
const SUM_BASE: u64 = 0x0b4e_0ef3_7a6d_51c9;

fn sum_times(a: u64, b: u64) -> u64 {
    (u128::from(a) * u128::from(b) % u128::from(SUM_PRIME)) as u64
}

/// Vai ao banco: a conta não pode mudar entre versões.
fn sum_with(sum: u64, word: &str) -> u64 {
    let word = word.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3));
    (sum_times(sum, SUM_BASE) + word % SUM_PRIME) % SUM_PRIME
}

fn rolling_sum(text: &str) -> u64 {
    text.split_whitespace().fold(0, sum_with)
}

/// Uma palavra da mensagem.
struct Word {
    at: Range<usize>,
    starts_line: bool,
    /// A soma do começo do texto até ela.
    sum: u64,
}

fn words_of(text: &str) -> Vec<Word> {
    let (mut sum, mut read) = (0, None::<usize>);
    text.split_whitespace().map(|word| {
        let start = word.as_ptr() as usize - text.as_ptr() as usize;
        let starts_line = read.is_none_or(|end| text[end..start].contains('\n'));
        let end = start + word.len();
        read = Some(end);
        sum = sum_with(sum, word);
        Word { at: start..end, starts_line, sum }
    }).collect()
}

/// Um pedido procurado dentro de uma mensagem maior.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Wanted {
    words: usize,
    sum: u64,
    key: String,
    /// `None`: o envio ainda não tem conversa.
    seq: Option<i64>,
}

impl Wanted {
    /// Onde `text` traz o pedido em linhas só dele: a fila junta as mensagens com quebra de linha. A soma descarta cada linha
    /// sem reler o pedido, que pode ser enorme; a impressão digital confirma. `taken`: as palavras que já são de outro.
    fn find(&self, text: &str, words: &[Word], taken: &mut [bool]) -> Vec<Range<usize>> {
        let mut found = Vec::new();
        if self.words == 0 { return found; }
        let shift = (0..self.words).fold(1, |power, _| sum_times(power, SUM_BASE));
        let mut first = 0;
        while first + self.words <= words.len() {
            let end = first + self.words;
            let range = words[first].at.start..words[end - 1].at.end;
            let before = first.checked_sub(1).map_or(0, |at| words[at].sum);
            let here = words[first].starts_line && words.get(end).is_none_or(|next| next.starts_line)
                && !taken[first] && !taken[end - 1]
                && (words[end - 1].sum + SUM_PRIME - sum_times(before, shift)) % SUM_PRIME == self.sum
                && text_key(&text[range.clone()]) == self.key;
            if !here { first += 1; continue; }
            taken[first..end].fill(true);
            found.push(range);
            first = end;
        }
        found
    }
}

/// O limpador comum do Hangar no texto do cartão. Ele mascara a palavra depois de `Bearer`, e "Bearer token" de quem explica
/// a autenticação não é credencial.
pub fn scrub(text: &str) -> String {
    const HELD: char = '\u{e002}';
    /// Só estas: qualquer outra palavra pode ser a credencial.
    const EXPLAINS: [&str; 16] = ["token", "tokens", "auth", "authentication", "authorization", "autenticação", "autenticacao", "autorização", "autorizacao",
        "header", "headers", "cabeçalho", "cabeçalhos", "scheme", "schemes", "esquema"];
    let lower = text.to_ascii_lowercase();
    let (mut held, mut copied) = (String::with_capacity(text.len()), 0);
    for (at, scheme) in lower.match_indices("bearer") {
        let end = at + scheme.len();
        let next = text[end..].trim_start_matches([' ', '\t']);
        if next.len() == text.len() - end || lower[..at].trim_end().ends_with("authorization:") { continue; }
        let word = next.split(char::is_whitespace).next().unwrap_or_default().trim_matches(|c: char| !c.is_alphanumeric());
        if !EXPLAINS.contains(&word.to_lowercase().as_str()) { continue; }
        held.push_str(&text[copied..end]);
        held.push(HELD);
        copied = end;
    }
    held.push_str(&text[copied..]);
    hangar_core::secrets::scrub(&held).replace(HELD, "")
}

impl Repeated {
    fn is_of(&self, id: &str, ts: f64, conversation: Option<&str>) -> bool {
        // A conversa levada a outro agente mostra a mesma mensagem com outra identidade.
        if self.claim.as_ref().is_some_and(|claim| claim.id == id && claim.ts == ts) { return true; }
        let here = match (&self.conversation, conversation) {
            (Some(own), Some(read)) => own == read,
            // A mesma frase pode ser da pessoa: sem saber onde o pedido caiu, nenhuma mensagem fica com ele.
            (None, Some(_)) => false,
            (_, None) => true,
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
            "SELECT seq, tag, text_key, words_before, words_after, sent_at, conversation, seen_at, seen_id, session, words_sum FROM task_cards ORDER BY sent_at, seq",
        )?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let (seq, key) = (row.get(0)?, row.get(2)?);
            let words = |at: usize| row.get::<_, i64>(at).map(|count| usize::try_from(count).unwrap_or(0));
            if let Some(tag) = row.get(1)? {
                index.notices.insert(tag, Notice { seq, key, before: words(3)?, after: words(4)? });
                continue;
            }
            let claim = row.get::<_, Option<f64>>(7)?.zip(row.get(8)?).map(|(ts, id)| Claim { ts, id });
            let sum = row.get::<_, i64>(10).map(|sum| u64::try_from(sum).unwrap_or(0))?;
            index.repeated.push(Repeated { seq, key, words: words(4)?, sum, sent_at: row.get(5)?, session: row.get(9)?, conversation: row.get(6)?, claim, waiting: None });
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

    /// A entrada da fila de cada envio deste texto na sessão. A frase igual que a pessoa pôs na fila vem depois da dele.
    fn entries<'q>(&self, session: &str, key: &str, same: &[&'q Queued]) -> HashMap<i64, &'q Queued> {
        let mut first = HashMap::<i64, &'q Queued>::new();
        for &entry in same {
            let owner = self.repeated[self.around(entry.ts)].iter().rev().find(|row| row.key == key && row.session.as_deref() == Some(session));
            let Some(row) = owner else { continue };
            let kept = first.entry(row.seq).or_insert(entry);
            if entry.ts < kept.ts { *kept = entry; }
        }
        first
    }
}

fn same_text<'q>(entries: &'q [Queued], key: &str) -> Vec<&'q Queued> {
    entries.iter().filter(|entry| text_key(&entry.text) == key).collect()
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
                words_after INTEGER NOT NULL, words_sum INTEGER NOT NULL, sent_at REAL NOT NULL, session TEXT, conversation TEXT, seen_at REAL, seen_id TEXT,
                card TEXT NOT NULL, shown TEXT NOT NULL
            );",
        )?;
        let index = Index::load(&connection)?;
        Ok(Self { connection: Mutex::new(connection), index: Mutex::new(index), queue: None })
    }

    /// Quem lê a fila: o pedido que ainda espera nela não é a mensagem que apareceu na conversa.
    #[must_use]
    pub fn with_queue(self, read: impl Fn(&str) -> std::io::Result<Vec<Queued>> + Send + Sync + 'static) -> Self {
        Self { queue: Some(Box::new(read)), ..self }
    }

    /// `dispatched`: o texto exato que vai ao agente. Grava só a impressão digital dele, nunca o texto. Devolve o número do
    /// envio, para [`Self::bind`] e [`Self::forget`].
    pub fn record(&self, sent: &Sent, dispatched: &str) -> rusqlite::Result<i64> {
        let card = serde_json::to_string(&sent.card).map_err(|error| rusqlite::Error::ToSqlConversionFailure(error.into()))?;
        let (key, sum, sent_at) = (text_key(dispatched), rolling_sum(dispatched), sent.card.sent_at);
        let words = |text: &str| text.split_whitespace().count();
        let (before, after) = sent.tag.as_deref()
            .and_then(|tag| notice_lines(dispatched).find(|(_, found)| *found == tag))
            .map_or_else(|| (0, words(dispatched)), |(at, _)| (words(&dispatched[..at]), words(&dispatched[at..])));
        let connection = lock(&self.connection);
        connection.execute(
            "INSERT INTO task_cards(tag, text_key, words_before, words_after, words_sum, sent_at, card, shown) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![sent.tag, key, before as i64, after as i64, sum as i64, sent_at, card, sent.shown],
        )?;
        let seq = connection.last_insert_rowid();
        let mut index = lock(&self.index);
        match &sent.tag {
            Some(tag) => { index.notices.insert(tag.clone(), Notice { seq, key, before, after }); }
            None => {
                let at = index.repeated.partition_point(|row| row.sent_at <= sent_at);
                index.repeated.insert(at, Repeated { seq, key, words: after, sum, sent_at, session: None, conversation: None, claim: None, waiting: None });
            }
        }
        prune(&connection, &mut index)?;
        Ok(seq)
    }

    /// A sessão que recebe o pedido e a conversa dela; `None` enquanto o agente não a cria, e então vale [`Self::appeared`].
    pub fn bind(&self, seq: i64, session: &str, conversation: Option<&str>) -> rusqlite::Result<()> {
        {
            let mut index = lock(&self.index);
            let Some(row) = index.row(seq) else { return Ok(()) };
            let conversation = conversation.filter(|id| row.conversation.as_deref() != Some(*id));
            if conversation.is_none() && row.session.as_deref() == Some(session) { return Ok(()); }
            if let Some(conversation) = conversation {
                // Quem ficou com ele antes, noutra conversa, era a mesma frase da pessoa.
                row.claim = None;
                row.conversation = Some(conversation.to_owned());
            }
            row.session = Some(session.to_owned());
        }
        self.save(seq)
    }

    /// As sessões que receberam um pedido e ainda não mostraram a conversa.
    pub fn unbound(&self, now: f64) -> Vec<String> {
        let index = lock(&self.index);
        index.repeated[index.around(now)].iter().filter(|row| row.conversation.is_none()).filter_map(|row| row.session.clone()).collect()
    }

    pub fn appeared(&self, session: &str, conversation: &str) -> rusqlite::Result<()> {
        let seqs: Vec<_> = lock(&self.index).repeated.iter()
            .filter(|row| row.conversation.is_none() && row.session.as_deref() == Some(session)).map(|row| row.seq).collect();
        seqs.into_iter().try_for_each(|seq| self.bind(seq, session, Some(conversation)))
    }

    /// O envio que a entrada `id` da fila guarda, se nenhuma mensagem ficou com ele: tirada ou editada, ele sai por
    /// [`Self::forget`].
    pub fn queued(&self, session: &str, id: &str, entries: &[Queued]) -> Option<i64> {
        let key = text_key(&entries.iter().find(|entry| entry.id == id)?.text);
        let same = same_text(entries, &key);
        let mut index = lock(&self.index);
        let seq = index.entries(session, &key, &same).into_iter().find_map(|(seq, entry)| (entry.id == id).then_some(seq))?;
        index.row(seq).filter(|row| row.claim.is_none()).map(|row| row.seq)
    }

    /// O texto de tela de cada entrada que ainda espera e difere do gravado, pelo id dela: editar por ele mandaria ao agente o
    /// texto mascarado. O texto igual ao de um envio de sessão ainda desconhecida só passa pelo limpador; `session` `None`: não
    /// se sabe de quem é a fila.
    pub fn waiting(&self, session: Option<&str>, entries: &[Queued]) -> HashMap<String, String> {
        let of_request = |entry: &Queued| {
            let near = {
                let index = lock(&self.index);
                index.repeated[index.around(entry.ts)].iter()
                    .filter(|row| session.is_none() || row.session.is_none() || row.session.as_deref() == session)
                    .map(|row| (row.key.clone(), session.is_none() || row.session.is_none())).collect::<Vec<_>>()
            };
            if near.is_empty() { return None; }
            let own = session.and_then(|session| self.queued(session, &entry.id, entries)).and_then(|seq| self.read(seq));
            if let Some((_, shown)) = own { return Some(shown); }
            let key = text_key(&entry.text);
            near.into_iter().any(|(near, unknown)| unknown && near == key).then(|| scrub(&entry.text))
        };
        entries.iter().filter(|entry| entry.left_at.is_none())
            .filter_map(|entry| Some((entry, notices(Some(self), &entry.text).map(|(shown, _)| shown).or_else(|| of_request(entry))?)))
            .filter(|(entry, shown)| *shown != entry.text)
            .map(|(entry, shown)| (entry.id.clone(), shown)).collect()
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
        let (shown, card) = if let Some(found) = notices(Some(self), text) { found } else {
            let conversation = conversation.filter(|id| !id.is_empty());
            let Some(ts) = read_at(event) else { return };
            match self.repeated(text, &event.id, ts, conversation).and_then(|seq| self.read(seq)) {
                Some((card, shown)) => (shown, Some(card)),
                None => match self.joined(text, ts, conversation) { Some(shown) => (shown, None), None => return },
            }
        };
        event.text = Some(shown);
        event.task_card = card;
    }

    /// Só o texto de tela, sem cartão. A prévia e a busca leem fora de ordem: por elas, o envio ficaria com a frase da pessoa.
    pub fn mask(&self, event: &mut ChatEvent, conversation: Option<&str>) {
        if event.kind != ChatKind::UserMsg { return; }
        let Some(text) = event.text.as_deref() else { return };
        let shown = notices(Some(self), text).map(|(shown, _)| shown)
            .or_else(|| self.joined(text, read_at(event)?, conversation.filter(|id| !id.is_empty())));
        if let Some(shown) = shown { event.text = Some(shown); }
    }

    /// O envio mais recente deste texto que a mensagem pode ser; ela fica com ele.
    fn repeated(&self, text: &str, id: &str, ts: f64, conversation: Option<&str>) -> Option<i64> {
        let waiting = id.starts_with(WAITING);
        if conversation.is_none() && !waiting { return None; }
        if lock(&self.index).around(ts).is_empty() { return None; }
        // Fora do trinco: a mensagem pode ser enorme.
        let key = text_key(text);
        let pick = |refused: &[i64]| {
            let index = lock(&self.index);
            index.repeated[index.around(ts)].iter().rev()
                .find(|row| row.key == key && !refused.contains(&row.seq) && row.is_of(id, ts, conversation))
                .map(|row| (row.seq, row.claim.as_ref().is_some_and(|claim| claim.id == id), row.session.clone()))
        };
        let (mut seq, claimed, session) = pick(&[])?;
        if conversation.is_none() || claimed { return Some(seq); }
        if !waiting && let Some(session) = session {
            let refused = self.not_delivered(&session, &key, ts)?;
            if refused.contains(&seq) { seq = pick(&refused)?.0; }
        }
        let mut index = lock(&self.index);
        // Outra leitura pode ter ficado com ele enquanto a fila era lida.
        let row = index.row(seq).filter(|row| row.is_of(id, ts, conversation))?;
        let claim = if waiting { &mut row.waiting } else { &mut row.claim };
        if claim.as_ref().is_some_and(|claim| claim.id == id) { return Some(seq); }
        *claim = Some(Claim { ts, id: id.to_owned() });
        if waiting { return Some(seq); }
        drop(index);
        if let Err(error) = self.save(seq) { warn("task_card_claim_failed", &error); }
        Some(seq)
    }

    /// Os envios deste texto que a fila só entrega depois de `ts`. `None`: ela não se leu, e a mensagem espera a próxima leitura.
    fn not_delivered(&self, session: &str, key: &str, ts: f64) -> Option<Vec<i64>> {
        let Some(read) = &self.queue else { return Some(Vec::new()) };
        let entries = read(session).inspect_err(|error| warn("task_card_queue_unreadable", error)).ok()?;
        let same = same_text(&entries, key);
        let first = lock(&self.index).entries(session, key, &same);
        Some(first.into_iter().filter(|(_, entry)| entry.left_at.is_none_or(|left| ts < left - CLOCK_SLACK_S)).map(|(seq, _)| seq).collect())
    }

    /// `text` com cada pedido desta conversa trocado pelo texto de tela dele; `None` quando não traz nenhum. O pedido que ainda
    /// não tem conversa pode ser desta: o trecho igual passa pelo limpador.
    fn joined(&self, text: &str, ts: f64, conversation: Option<&str>) -> Option<String> {
        let conversation = conversation?;
        let mut wanted: Vec<_> = {
            let index = lock(&self.index);
            let mut wanted = HashMap::new();
            for row in &index.repeated[index.around(ts)] {
                let here = row.conversation.as_deref().map(|own| own == conversation);
                if here == Some(false) { continue; }
                let found = wanted.entry(row.key.as_str()).or_insert_with(|| Wanted { words: row.words, sum: row.sum, key: row.key.clone(), seq: None });
                if here == Some(true) { found.seq = Some(row.seq); }
            }
            wanted.into_values().collect()
        };
        if wanted.is_empty() { return None; }
        // O maior primeiro: um pedido pode ser uma linha de outro.
        wanted.sort_unstable_by(|a, b| b.cmp(a));
        let words = words_of(text);
        let mut taken = vec![false; words.len()];
        let mut found = Vec::new();
        for request in &wanted {
            let ranges = request.find(text, &words, &mut taken);
            if ranges.is_empty() { continue; }
            let shown = request.seq.and_then(|seq| self.read(seq)).map(|(_, shown)| shown);
            found.extend(ranges.into_iter().map(|range| {
                let shown = shown.clone().unwrap_or_else(|| scrub(&text[range.clone()]));
                (range, shown)
            }));
        }
        if found.is_empty() { return None; }
        found.sort_unstable_by_key(|(range, _)| range.start);
        let (mut out, mut copied) = (String::with_capacity(text.len()), 0);
        for (range, shown) in found {
            out.push_str(&text[copied..range.start]);
            out.push_str(&shown);
            copied = range.end;
        }
        out.push_str(&text[copied..]);
        Some(out)
    }

    /// Grava de quem é o envio agora: a última gravação sempre leva o que está na memória.
    fn save(&self, seq: i64) -> rusqlite::Result<()> {
        let connection = lock(&self.connection);
        let Some((session, conversation, claim)) = lock(&self.index).row(seq).map(|row| (row.session.clone(), row.conversation.clone(), row.claim.clone())) else { return Ok(()) };
        let (ts, id) = claim.map_or((None, None), |claim| (Some(claim.ts), Some(claim.id)));
        connection.execute("UPDATE task_cards SET session=?2, conversation=?3, seen_at=?4, seen_id=?5 WHERE seq=?1", params![seq, session, conversation, ts, id]).map(|_| ())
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

pub fn bind(seq: i64, session: &str, conversation: Option<&str>) {
    settled(CARDS.get().map(|cards| cards.bind(seq, session, conversation)));
}

pub fn unbound(now: f64) -> Vec<String> {
    CARDS.get().map(|cards| cards.unbound(now)).unwrap_or_default()
}

pub fn appeared(session: &str, conversation: &str) {
    settled(CARDS.get().map(|cards| cards.appeared(session, conversation)));
}

pub fn queued(session: &str, id: &str, entries: &[Queued]) -> Option<i64> {
    CARDS.get()?.queued(session, id, entries)
}

pub fn forget(seq: i64) {
    settled(CARDS.get().map(|cards| cards.forget(seq)));
}

fn settled(done: Option<rusqlite::Result<()>>) {
    if let Some(Err(error)) = done { warn("task_card_settle_failed", &error); }
}

pub fn apply(event: &mut ChatEvent, conversation: Option<&str>) {
    match CARDS.get() { Some(cards) => cards.apply(event, conversation), None => hide_notices(event) }
}

pub fn mask(event: &mut ChatEvent, conversation: Option<&str>) {
    match CARDS.get() { Some(cards) => cards.mask(event, conversation), None => hide_notices(event) }
}

/// Sem registro aberto.
fn hide_notices(event: &mut ChatEvent) {
    let Some(text) = event.text.as_deref().filter(|_| event.kind == ChatKind::UserMsg) else { return };
    if let Some((shown, _)) = notices(None, text) { event.text = Some(shown); }
}

pub fn waiting(session: Option<&str>, entries: &[Queued]) -> HashMap<String, String> {
    if let Some(cards) = CARDS.get() { return cards.waiting(session, entries); }
    entries.iter().filter(|entry| entry.left_at.is_none())
        .filter_map(|entry| Some((entry.id.clone(), notices(None, &entry.text)?.0))).collect()
}

pub fn mark(conversation: &str) -> Option<u64> {
    CARDS.get()?.mark(conversation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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

    /// O envio de "continue" à sessão `k1`, que já mostra a conversa.
    fn bound(cards: &Cards, sent_at: f64) -> i64 {
        let seq = cards.record(&sent("Tarefa", None, "continue", sent_at), "continue").unwrap();
        cards.bind(seq, "k1", HERE).unwrap();
        seq
    }
    fn elsewhere(cards: &Cards, ts: f64) -> bool {
        let mut event = message("x1", "continue", ts);
        cards.apply(&mut event, Some("outra"));
        event.task_card.is_some()
    }
    fn entry(id: &str, text: &str, ts: f64, left_at: Option<f64>) -> Queued {
        Queued { id: id.into(), text: text.into(), ts, left_at }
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
        bound(&cards, START);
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
        bound(&cards, START);
        assert!(is_card(&cards, message("delivery:d-1", "continue", START + 3.0)));
        assert!(is_card(&cards, message("delivery:d-1", "continue", START + 10.0)), "o mesmo id com a hora do outro registro");
    }

    #[test]
    fn the_same_sentence_in_another_conversation_is_not_the_task() {
        let dir = tempfile::tempdir().unwrap();
        let cards = open(&dir);
        bound(&cards, START);
        assert!(!elsewhere(&cards, START + 2.0));
        assert!(is_card(&cards, message("u1", "continue", START + 5000.0)));
        assert!(cards.mark("conversa").is_some() && cards.mark("outra").is_none());
    }

    /// Codex, Pi, omp e Kimi abrem sem conversa.
    #[test]
    fn a_new_session_gets_its_card_once_its_conversation_appears() {
        let dir = tempfile::tempdir().unwrap();
        let cards = open(&dir);
        let seq = cards.record(&sent("Tarefa", None, "continue", START), "continue").unwrap();
        cards.bind(seq, "k1", None).unwrap();
        assert!(!elsewhere(&cards, START + 1.0) && !is_card(&cards, message("u1", "continue", START + 2.0)), "sem a ligação ninguém fica com o envio");
        let cards = open(&dir);
        assert_eq!(cards.unbound(START + 60.0), ["k1"]);
        cards.appeared("k2", "outra").unwrap();
        cards.appeared("k1", "conversa").unwrap();
        assert!(cards.unbound(START + 60.0).is_empty());
        for cards in [cards, open(&dir)] {
            assert!(!elsewhere(&cards, START + 1.0));
            assert!(is_card(&cards, message("u1", "continue", START + 1500.0)), "depois de dez minutos também");
        }
    }

    #[test]
    fn a_request_still_in_the_queue_is_not_the_message_that_was_typed() {
        let dir = tempfile::tempdir().unwrap();
        let queue = std::sync::Arc::new(Mutex::new(vec![entry("q1", "continue", START + 1.0, None)]));
        let read = queue.clone();
        let cards = open(&dir).with_queue(move |session| {
            assert_eq!(session, "k1");
            Ok(lock(&read).clone())
        });
        bound(&cards, START);
        let typed = || is_card(&cards, message("typed", "continue", START + 60.0));
        assert!(!typed());
        *lock(&queue) = vec![entry("q1", "continue", START + 1.0, Some(START + 4000.0)), entry("q2", "continue", START + 90.0, None)];
        assert!(!typed(), "a mensagem é de antes da entrega");
        assert!(is_card(&cards, message("u1", "continue", START + 4001.0)));
        assert!(!typed(), "reler não troca o dono do envio");
        assert!(is_card(&cards, message("u1", "continue", START + 4001.0)));
    }

    #[test]
    fn a_request_delivered_with_another_message_has_no_message_of_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let cards = open(&dir).with_queue(|_| Ok(vec![entry("q1", "continue", START + 1.0, Some(f64::INFINITY))]));
        bound(&cards, START);
        assert!(!is_card(&cards, message("u1", "continue", START + 60.0)));
    }

    #[test]
    fn a_request_taken_from_the_queue_leaves_the_record() {
        let dir = tempfile::tempdir().unwrap();
        let cards = open(&dir);
        let seq = bound(&cards, START);
        let entries = [entry("q1", "continue\n", START + 1.0, None), entry("q2", "continue", START + 30.0, None), entry("q3", "outra coisa", START + 31.0, None)];
        assert_eq!(cards.queued("k1", "q2", &entries), None, "a frase que a pessoa pôs na fila depois");
        assert_eq!(cards.queued("k1", "q3", &entries), None);
        assert_eq!(cards.queued("k2", "q1", &entries), None, "a fila é de outra sessão");
        assert_eq!(cards.queued("k1", "q1", &entries), Some(seq));
        cards.forget(seq).unwrap();
        for cards in [cards, open(&dir)] { assert!(!is_card(&cards, message("u1", "continue", START + 90.0))); }
    }

    #[test]
    fn a_request_joined_with_other_text_shows_no_credential() {
        let dir = tempfile::tempdir().unwrap();
        let cards = open(&dir);
        let request = "Rode com\npassword=hunter2 agora";
        let seq = cards.record(&sent("Tarefa", None, "PEDIDO", START), request).unwrap();
        cards.bind(seq, "k1", HERE).unwrap();
        // O que a pessoa escreveu em volta fica como ela escreveu.
        let event = applied(&cards, message("u1", &format!("use o Bearer abcdefghij\r\n{request}\r\n\n  token=abc\n{request}"), START + 1.0));
        assert_eq!((event.text.as_deref(), event.task_card), (Some("use o Bearer abcdefghij\r\nPEDIDO\r\n\n  token=abc\nPEDIDO"), None));
        let own = format!("{request} mesmo");
        assert_eq!(applied(&cards, message("u2", &own, START + 2.0)).text, Some(own), "só o pedido inteiro, em linhas só dele");
    }

    #[test]
    fn a_long_request_is_found_among_lines_that_repeat_its_beginning() {
        let dir = tempfile::tempdir().unwrap();
        let cards = open(&dir);
        let long = format!("{}fim", "linha\n".repeat(500));
        for (request, shown) in [(long.as_str(), "LONGO"), ("linha\nfim", "CURTO")] {
            let seq = cards.record(&sent("Tarefa", None, shown, START), request).unwrap();
            cards.bind(seq, "k1", HERE).unwrap();
        }
        let text = |cards: &Cards, text: String| applied(cards, message("u1", &text, START + 1.0)).text.unwrap();
        for cards in [cards, open(&dir)] {
            assert_eq!(text(&cards, format!("{}{long}\nlinha\nfim\ndepois", "linha\n".repeat(700))), format!("{}LONGO\nCURTO\ndepois", "linha\n".repeat(700)));
            let near = format!("{}fim da linha", "linha\n".repeat(700));
            assert_eq!(text(&cards, near.clone()), near);
        }
    }

    #[test]
    fn a_request_whose_conversation_is_unknown_only_loses_its_credentials() {
        let dir = tempfile::tempdir().unwrap();
        let cards = open(&dir);
        let request = "Rode com password=hunter2 agora";
        let seq = cards.record(&sent("Tarefa", None, "PEDIDO", START), request).unwrap();
        for session in [None, Some("k1")] {
            if let Some(session) = session { cards.bind(seq, session, None).unwrap(); }
            let event = applied(&cards, message("u1", request, START + 1.0));
            assert_eq!((event.text.as_deref(), event.task_card), (Some("Rode com password=*** agora"), None));
        }
        cards.appeared("k1", "conversa").unwrap();
        assert!(is_card(&cards, message("u2", request, START + 2.0)), "ninguém tinha ficado com o envio");
    }

    #[test]
    fn a_preview_or_the_search_never_takes_the_sending() {
        let dir = tempfile::tempdir().unwrap();
        let cards = open(&dir);
        let seq = cards.record(&sent("Tarefa", None, "PEDIDO", START), "continue").unwrap();
        cards.bind(seq, "k1", HERE).unwrap();
        let mark = cards.mark("conversa");
        let mut owner = message("pessoa", "continue", START + 60.0);
        cards.mask(&mut owner, HERE);
        assert_eq!((owner.text.as_deref(), owner.task_card), (Some("PEDIDO"), None));
        assert_eq!(cards.mark("conversa"), mark);
        for cards in [cards, open(&dir)] { assert!(is_card(&cards, message("u1", "continue", START + 90.0)), "a da tarefa chega depois e fica com ele"); }
    }

    #[test]
    fn a_waiting_entry_is_masked_only_when_it_holds_the_request() {
        let dir = tempfile::tempdir().unwrap();
        let cards = open(&dir);
        let request = "Rode com password=hunter2 agora";
        let seq = cards.record(&sent("Tarefa", None, "PEDIDO", START), request).unwrap();
        let entries = [entry("q1", request, START + 1.0, None), entry("q2", request, START + 30.0, None), entry("q3", "outra coisa", START + 31.0, None),
            entry("q4", &notice("aviso-zz"), 0.0, None), entry("q5", request, START + 32.0, Some(START + 40.0))];
        let waiting = |session: Option<&str>| {
            let mut found: Vec<_> = cards.waiting(session, &entries).into_iter().filter(|(id, _)| id != "q4").collect();
            assert!(!cards.waiting(session, &entries)["q4"].contains("segredo-123"));
            found.sort();
            found
        };
        let scrubbed = ["q1", "q2"].map(|id| (id.to_owned(), "Rode com password=*** agora".to_owned()));
        assert_eq!(waiting(Some("k1")), scrubbed, "o envio ainda não tem sessão");
        cards.bind(seq, "k1", None).unwrap();
        assert_eq!(waiting(Some("k1")), [("q1".to_owned(), "PEDIDO".to_owned())], "a segunda é a que a pessoa pôs na fila");
        assert!(waiting(Some("k2")).is_empty(), "a fila é de outra sessão");
        assert_eq!(waiting(None), scrubbed, "sem saber de quem é a fila");
    }

    #[test]
    fn the_queue_says_which_requests_still_wait_and_which_left_alone() {
        let rows = [
            json!({"id": "a", "text": "confira", "ts": 10.0, "delivered": false}),
            json!({"id": "b", "text": "confira", "ts": 11.0, "delivered": true, "claimed_ts": 40.0}),
            json!({"id": "batch-1", "text": "um\ndois", "ts": 12.0, "delivered": true, "claimed_ts": 41.0,
                "batch_entries": [{"id": "c", "text": "um", "ts": 12.0}, {"id": "d", "text": "dois", "ts": 13.0}]}),
            json!({"id": "nota", "text": "confira", "ts": 14.0, "papel": "assistant", "delivered": true}),
        ];
        let entries = queued_entries(&rows, hangar_core::queue_row::row_waits);
        let seen: Vec<_> = entries.iter().map(|entry| (entry.id.as_str(), entry.text.as_str(), entry.ts, entry.left_at)).collect();
        assert_eq!(seen, [("a", "confira", 10.0, None), ("b", "confira", 11.0, Some(40.0)),
            ("c", "um", 12.0, Some(f64::INFINITY)), ("d", "dois", 13.0, Some(f64::INFINITY))]);
    }

    #[test]
    fn a_sentence_about_bearer_tokens_is_not_a_credential() {
        let plain = "Confira a autenticação Bearer token da API, o Bearer Authentication e o Bearer.";
        assert_eq!(scrub(plain), plain);
        assert_eq!(scrub("Authorization: Bearer abc; use Bearer a1b2c3d4 ou Bearer abcdefghij"), "Authorization: Bearer ***; use Bearer *** ou Bearer ***");
    }

    #[test]
    fn a_refused_sending_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let cards = open(&dir);
        let seq = bound(&cards, START);
        cards.forget(seq).unwrap();
        for cards in [cards, open(&dir)] { assert!(!is_card(&cards, message("u1", "continue", START + 1.0))); }
    }

    #[test]
    fn each_repetition_gets_its_own_sending() {
        let dir = tempfile::tempdir().unwrap();
        let cards = open(&dir);
        for hour in 0..3 {
            let seq = cards.record(&sent("De hora em hora", None, "confira", START + f64::from(hour) * 3600.0), "confira").unwrap();
            cards.bind(seq, "k1", HERE).unwrap();
        }
        for hour in [2, 0, 1] {
            let at = START + f64::from(hour) * 3600.0;
            assert_eq!(applied(&cards, message(&format!("u{hour}"), "confira", at + 2.0)).task_card.unwrap().sent_at, at);
        }
    }
}
