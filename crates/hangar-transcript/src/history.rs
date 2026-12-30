// crates/hangar-server/src/transcript/history.rs
//! Porte de `pqueue.merged_history` (backend/app/pqueue.py:977): transcript + fila de pendentes,
//! ordenados pelo relógio, com o corte por `limit` que a rota `/history` faz (api.py:2918).

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::UNIX_EPOCH;

use hangar_api::chat::{ChatEvent, ChatKind};
use regex::Regex;
use serde_json::{Map, Value};

use super::coord_turn::{CoordTurn, opened_by_owner};
use super::py::{self, py_re, strip};
use super::{claude, codex, event, finish, peer, pyjson, Provider, SKIPPED_LINES};

/// Janela inicial da leitura de trás para frente (pqueue.py:958).
pub const TAIL_WINDOW: u64 = 256 * 1024;
// pqueue.py:168
const HANDOFF_GRACE_S: f64 = 15.0 * 60.0;

// pqueue.py:285, 294, 298
static ATTACH: LazyLock<Regex> = LazyLock::new(|| py_re(r"(?s)(?:\s*—\s*)?📎\s*(?:imagem|arquivo|image|file):.*$"));
static IMG_PREFIX: LazyLock<Regex> = LazyLock::new(|| py_re(r"\A(?:\[Image #\d+\])+\s*"));
static IMG_SOURCE: LazyLock<Regex> = LazyLock::new(|| py_re(r"\[Image: source: ([^\]]+)\]"));
// pqueue.py `_COMMAND_NAME`/`_COMMAND_ARGS`
static COMMAND_NAME: LazyLock<Regex> = LazyLock::new(|| py_re(r"<command-name>([^<]*)</command-name>"));
static COMMAND_ARGS: LazyLock<Regex> = LazyLock::new(|| py_re(r"(?s)<command-args>(.*?)</command-args>"));
// pqueue.py `_PEER_BODY`/`_PEER_STARTS`
static PEER_BODY: LazyLock<Regex> = LazyLock::new(|| py_re(r"(?s)<cross-session-message\b[^>]*>\n?(.*?)\n?</cross-session-message>"));
const PEER_STARTS: [&str; 2] = ["<cross-session-message", "Another Claude session sent a message:"];

/// Corpo de cada recado de um registro que É recado; vazio para qualquer outro texto.
pub fn peer_bodies(text: &str) -> Vec<&str> {
    let t = strip(text);
    if !PEER_STARTS.iter().any(|p| t.starts_with(p)) { return Vec::new(); }
    PEER_BODY.captures_iter(t).filter_map(|c| c.get(1)).map(|m| strip(m.as_str())).filter(|b| !b.is_empty()).collect()
}

/// A sessão como a descoberta do Rust a vê (`locate::info_of`).
#[derive(serde::Deserialize, Clone, Debug)]
pub struct InternalInfo {
    pub provider: String,
    #[serde(default)]
    pub jsonl: Option<PathBuf>,
    #[serde(default)]
    pub session_key: String,
    /// `{"queue": "<sidecar da fila>"}`.
    #[serde(default)]
    pub history: Value,
    /// Codex sem terminal (sidecar `headless`): o estado ao vivo dele é do feed do hub.
    #[serde(default)]
    pub headless: bool,
    #[serde(default)]
    pub lifecycle_id: Option<String>,
    /// Pasta da sessão na lista; o cofre de anexos é chaveado por ela.
    #[serde(default)]
    pub cwd: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct HistoryRequest {
    pub provider: Provider,
    pub jsonl: PathBuf,
    /// Sidecar da fila (`PromptQueue(name).path`); ausente = sessão sem fila.
    pub queue: Option<PathBuf>,
    /// `None` = histórico inteiro, como `limit` ausente ou `<= 0` no Python.
    pub limit: Option<usize>,
    /// Janela inicial da leitura de trás para frente; a rota usa `TAIL_WINDOW`.
    pub tail_window: u64,
}

impl InternalInfo {
    /// None quando o provider não é lido pelo Rust ou a sessão ainda não tem transcript.
    pub fn history_request(&self, limit: Option<usize>) -> Option<HistoryRequest> {
        Some(HistoryRequest {
            provider: Provider::parse(&self.provider)?,
            jsonl: self.jsonl.clone()?,
            queue: (self.provider != "orq").then(|| self.history.get("queue").and_then(Value::as_str).map(PathBuf::from)).flatten(),
            limit: limit.filter(|&n| n > 0),
            tail_window: TAIL_WINDOW,
        })
    }
}

#[derive(Default)]
struct Parsed {
    /// `(ts, is_queue, order, event)` — `order` é o byte offset da linha no arquivo (crescente) ou 0 na fila.
    items: Vec<(f64, bool, u64, ChatEvent)>,
    committed: HashMap<String, f64>,
    prev_ts: f64,
    start_ts: f64,
    /// Byte onde a leitura começou.
    from: u64,
    /// Até esta hora faltam notas que a leitura do começo traria.
    unsure_until: f64,
    /// Última linha regravada pelo `--resume` que o filtro tirou.
    rewritten_at: Option<u64>,
}

/// `merged_history` + o corte `evs[-limit:]` da rota. Transcript ausente dá histórico vazio.
pub fn merged_history(req: &HistoryRequest) -> io::Result<Vec<ChatEvent>> {
    merged_history_capped(req, u64::MAX)
}

/// O histórico do chat, com as notas dos avisos da CLI do Claude com terminal. Só o chat as pede: quem lê a
/// última resposta (lista, retorno da filha, ditado, leitura em voz) tomaria uma nota `⚙️` pela resposta.
pub fn merged_history_with_notices(req: &HistoryRequest) -> io::Result<Vec<ChatEvent>> {
    Ok(merged_history_resumable(req)?.0)
}

/// `merged_history_with_notices` e a linha de onde o chat ao vivo continua: a do último evento devolvido. Tudo o que vem
/// antes dela já foi lido. `None` sem evento do transcript, ou quando depois dela há linha regravada pelo `--resume`: o
/// leitor que começa ali não tem com o que compará-la e a mostraria de novo.
pub fn merged_history_resumable(req: &HistoryRequest) -> io::Result<(Vec<ChatEvent>, Option<u64>)> {
    let (dated, rewritten_at) = merged_dated(req, u64::MAX, true, true)?;
    let events: Vec<ChatEvent> = dated.into_iter().map(|(_, ev)| ev).collect();
    let last = events.iter().filter_map(|ev| ev.offset).max();
    Ok((events, last.filter(|at| rewritten_at.is_none_or(|rewritten| rewritten < *at))))
}

/// Uma página do meio da conversa, lida do fim para trás até bastar. `page` recebe os últimos eventos e a posição a partir
/// da qual eles são, comprovadamente, os da conversa inteira na mesma ordem (0 = leu tudo). `None` pede uma janela maior ou,
/// com tudo lido, diz que a página não existe.
pub fn read_page<T>(req: &HistoryRequest, limit: Option<usize>, mut page: impl FnMut(Vec<ChatEvent>, usize) -> Option<T>) -> io::Result<Option<T>> {
    // A prova é pela hora das linhas, que só estes gravam sempre no mesmo formato.
    let dated = req.provider.claude_lines() || req.provider == Provider::Codex;
    let mut probe = match (File::open(&req.jsonl), limit) {
        (Ok(file), Some(_)) if dated => file,
        (Err(e), _) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {
            let whole = parse_from(req, 0, 0.0, true)?;
            return Ok(page(settled(req, whole, 0.0)?.0, 0));
        }
    };
    let size = probe.metadata()?.len();
    let mut window = req.tail_window.max(1);
    // Do mais novo para o mais antigo: o que já foi lido não é lido de novo quando a janela cresce.
    let mut chunks: Vec<Chunk> = Vec::new();
    let mut loaded_from = size;
    let (mut times, mut start_ts) = (None, None);
    loop {
        let off = tail_offset_in(&mut probe, size, window)?;
        window = window.saturating_mul(2);
        // A janela ainda não passou do começo de uma linha gigante.
        if off == loaded_from && off > 0 { continue; }
        chunks.push(parse_range(req, off, (!chunks.is_empty()).then_some(loaded_from), true)?);
        loaded_from = off;
        if chunks_need_reparse_rev(&chunks) {
            chunks = vec![parse_range(req, off, None, true)?];
            // Sumido entre as duas leituras, o arquivo viria vazio e sem erro.
            std::fs::metadata(&req.jsonl)?;
            window = window.saturating_mul(2);
        }
        if off > 0 && chunks.iter().all(|chunk| chunk.items.is_empty()) { continue; }
        let start_ts = if off == 0 || req.queue.is_none() { 0.0 } else { *start_ts.get_or_insert_with(|| transcript_start_ts(&req.jsonl)) };
        let parsed = Parsed { from: off, ..assemble_chunks(chunks.iter().rev().cloned().collect(), start_ts) };
        let unread = if off == 0 { 0.0 } else {
            let times = match &mut times { Some(times) => times, none => none.insert(UnreadTimes::read(&req.jsonl, off)?) };
            times.newest_before(off)?.max(parsed.unsure_until)
        };
        let (events, trusted) = settled(req, parsed, unread)?;
        let found = page(events, trusted);
        if found.is_some() || off == 0 { return Ok(found); }
    }
}

/// Os eventos na ordem da conversa, com a fila, e a posição confiável deles (0 = leitura desde o começo do arquivo).
fn settled(req: &HistoryRequest, mut parsed: Parsed, unread: f64) -> io::Result<(Vec<ChatEvent>, usize)> {
    if let Some(queue) = &req.queue {
        merge_queue(queue, &mut parsed)?;
    }
    sort_items(&mut parsed.items);
    let whole = parsed.from == 0;
    // Mais novo que todas as linhas não lidas: nenhuma delas cairia no meio, nem descartaria este como regravado.
    let newer = if whole { 0 } else { parsed.items.partition_point(|(ts, ..)| *ts <= unread).max(1) };
    let guessed = settle_coord(req, 0, newer, parsed.items.iter_mut().map(|(_, _, _, ev)| ev));
    let trusted = if whole { 0 } else { newer.max(guessed) };
    Ok((parsed.items.into_iter().map(|(_, _, _, ev)| ev).collect(), trusted))
}

/// A maior hora gravada do começo do arquivo até o fim de cada bloco: a janela que cresce pergunta de novo sem reler tudo.
struct UnreadTimes<'a> {
    path: &'a Path,
    marks: Vec<(u64, Option<f64>)>,
}

impl<'a> UnreadTimes<'a> {
    fn read(path: &'a Path, end: u64) -> io::Result<Self> {
        let mut marks = Vec::new();
        scan_times(path, 0, end, |at, newest| marks.push((at, newest)))?;
        Ok(Self { path, marks })
    }

    /// A maior hora nos bytes antes de `end`; infinito quando nenhuma é reconhecida.
    fn newest_before(&self, end: u64) -> io::Result<f64> {
        let known = self.marks.partition_point(|(at, _)| *at <= end).checked_sub(1).map(|i| self.marks[i]);
        let (from, mut newest) = known.unwrap_or((0, None));
        if from < end {
            // Volta um pouco: a hora que cai na emenda não está na marca.
            scan_times(self.path, from.saturating_sub(TIME_REACH as u64), end, |_, ts| newest = newest.into_iter().chain(ts).reduce(f64::max))?;
        }
        Ok(newest.unwrap_or(f64::INFINITY))
    }
}

/// O que cabe da chave ao fim da hora.
const TIME_REACH: usize = 64;

/// Passa `[from, end)` por blocos e dá, no fim de cada um, a maior hora vista até ali.
fn scan_times(path: &Path, from: u64, end: u64, mut mark: impl FnMut(u64, Option<f64>)) -> io::Result<()> {
    const KEY: &[u8] = b"\"timestamp\":\"";
    // Só neste formato a ordem do texto, até os segundos, é a da hora.
    let plain = |text: &str| text.len() >= 20 && text.ends_with('Z') && text.as_bytes()[4] == b'-' && text.as_bytes()[10] == b'T';
    let finder = memchr::memmem::Finder::new(KEY);
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(from))?;
    let mut file = file.take(end - from);
    let (mut buf, mut kept, mut at) = (vec![0; BACK_BLOCK as usize + TIME_REACH], 0, from);
    let (mut newest, mut newest_ts) = (String::new(), None);
    loop {
        let read = file.read(&mut buf[kept..])?;
        if read == 0 { return Ok(()); }
        let filled = kept + read;
        for hit in finder.find_iter(&buf[..filled]) {
            let value = &buf[hit + KEY.len()..filled];
            // Sem o fim da hora ainda: ela está no pedaço guardado para a volta seguinte.
            let Some(len) = memchr::memchr(b'"', value).filter(|len| *len < TIME_REACH - KEY.len()) else { continue };
            let Ok(text) = std::str::from_utf8(&value[..len]) else { continue };
            if plain(text) && plain(&newest) && text.get(..19) < newest.get(..19) { continue; }
            if let Some(ts) = py::iso_timestamp(&text.replace('Z', "+00:00")) && newest_ts.is_none_or(|newest| ts > newest) {
                newest_ts = Some(ts);
                newest = text.to_owned();
            }
        }
        at += read as u64;
        mark(at, newest_ts);
        kept = filled.min(TIME_REACH);
        buf.copy_within(filled - kept..filled, 0);
    }
}

/// Como `merged_history`, mas a janela com `limit` para em `max_window` bytes mesmo sem `limit`
/// eventos: quem só quer o fim (a última resposta da lista) não relê o transcript inteiro quando
/// a cauda é só anexo e tool_result.
pub fn merged_history_capped(req: &HistoryRequest, max_window: u64) -> io::Result<Vec<ChatEvent>> {
    merged_history_impl(req, max_window, true)
}

/// A sugestão de tarefa conserva a janela lida inteira, como o consumidor original do histórico.
pub fn merged_history_window(req: &HistoryRequest) -> io::Result<Vec<ChatEvent>> {
    merged_history_impl(req, u64::MAX, false)
}

/// As últimas `n` mensagens com texto (pedido e resposta), lidas pelo fim em blocos incrementais sem
/// reparsear os trechos finais já lidos, pelo mesmo filtro do histórico inteiro: a prévia não mostra
/// o que o `--resume` regravou nem repete um `held:`. A janela cresce porque a cauda de um transcript
/// longo é quase só ferramenta e anexo.
pub fn message_tail(req: &HistoryRequest, n: usize) -> io::Result<Vec<ChatEvent>> {
    let mut parsed = read_incremental_tail(
        req,
        u64::MAX,
        false,
        n,
        true,
        |ev| matches!(ev.kind, ChatKind::UserMsg | ChatKind::AssistantMsg) && ev.text.as_deref().is_some_and(|t| !t.trim().is_empty()),
    )?;
    if let Some(queue) = &req.queue {
        merge_queue(queue, &mut parsed)?;
    }
    sort_items(&mut parsed.items);
    // Antes do filtro: as ferramentas dizem se o recado chegou no meio do turno.
    settle_coord(req, 0, 0, parsed.items.iter_mut().map(|(_, _, _, ev)| ev));
    let mut msgs: Vec<ChatEvent> = parsed.items.into_iter().map(|(_, _, _, ev)| ev)
        .filter(|ev| matches!(ev.kind, ChatKind::UserMsg | ChatKind::AssistantMsg) && ev.text.as_deref().is_some_and(|t| !t.trim().is_empty()))
        .collect();
    msgs.drain(..msgs.len().saturating_sub(n));
    Ok(msgs)
}

/// Os eventos de uma janela fixa do fim do transcript, sem crescer, na ordem do arquivo: quem só quer o que está em
/// curso não relê o arquivo inteiro quando a cauda não tem o que procura.
pub fn tail_events(provider: Provider, jsonl: &Path, window: u64) -> io::Result<Vec<ChatEvent>> {
    let req = HistoryRequest { provider, jsonl: jsonl.to_owned(), queue: None, limit: None, tail_window: window };
    let parsed = parse_from(&req, tail_offset(jsonl, window.max(1)), 0.0, false)?;
    Ok(parsed.items.into_iter().map(|(_, _, _, ev)| ev).collect())
}

fn sort_items(items: &mut [(f64, bool, u64, ChatEvent)]) {
    // Estável como o sort do Python: empate em (ts, is_queue, order) mantém a ordem de chegada.
    items.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(Ordering::Equal)
            .then(a.1.cmp(&b.1))
            .then(a.2.cmp(&b.2))
    });
}

/// Até onde voltar atrás de quem abriu o turno.
const COORD_SCAN_MAX: u64 = 8 << 20;

/// Quem abriu o turno em curso no byte `before`; provedor sem varredura ou leitura que falha: `None`.
pub(crate) fn opened_by_owner_before(provider: Provider, jsonl: &Path, before: u64) -> Option<bool> {
    last_event_before(provider, jsonl, before.saturating_sub(COORD_SCAN_MAX), before, |ev| opened_by_owner(ev).is_some())
        .inspect_err(|error| tracing::warn!(code = "coord_turn_read_failed", %error, "sem ler quem abriu o turno; a resposta fica à vista"))
        .ok().flatten().as_ref().and_then(opened_by_owner)
}

/// Acerta os eventos a partir de `cut`; os de antes serão descartados e só dizem quem abriu o turno. Devolve a posição
/// depois do último acertado sem a certeza disso (0 = nenhum); nada antes de `trusted` dá essa certeza.
fn settle_coord<'a>(req: &HistoryRequest, cut: usize, trusted: usize, evs: impl Iterator<Item = &'a mut ChatEvent>) -> usize {
    let mut turn = CoordTurn::default();
    let mut guessed = 0;
    for (i, ev) in evs.enumerate() {
        if i < cut {
            turn.see(ev);
            continue;
        }
        let offset = ev.offset;
        if turn.apply(ev, || opened_by_owner_before(req.provider, &req.jsonl, offset?)) { guessed = i + 1; }
        if i < trusted { turn.doubt(); }
    }
    guessed
}

fn merged_history_impl(req: &HistoryRequest, max_window: u64, truncate: bool) -> io::Result<Vec<ChatEvent>> {
    Ok(merged_dated(req, max_window, truncate, false)?.0.into_iter().map(|(_, ev)| ev).collect())
}

/// Os eventos com a hora da linha ao lado: pedido digitado só tem essa hora.
pub fn dated_history_capped(req: &HistoryRequest, max_window: u64) -> io::Result<Vec<(f64, ChatEvent)>> {
    Ok(merged_dated(req, max_window, true, false)?.0)
}

/// Os eventos com a hora e o `rewritten_at` da leitura.
fn merged_dated(req: &HistoryRequest, max_window: u64, truncate: bool, notices: bool) -> io::Result<(Vec<(f64, ChatEvent)>, Option<u64>)> {
    let mut parsed = match req.limit {
        Some(limit) => read_incremental_tail(req, max_window, notices, limit, false, |_| true)?,
        None => parse_from(req, 0, 0.0, notices)?,
    };
    if let Some(queue) = &req.queue {
        merge_queue(queue, &mut parsed)?;
    }
    let mut items = parsed.items;
    sort_items(&mut items);
    let mut evs: Vec<(f64, ChatEvent)> = items.into_iter().map(|(ts, _, _, ev)| (ts, ev)).collect();
    let cut = req.limit.filter(|_| truncate).map_or(0, |limit| evs.len().saturating_sub(limit));
    settle_coord(req, cut, 0, evs.iter_mut().map(|(_, ev)| ev));
    evs.drain(..cut);
    Ok((evs, parsed.rewritten_at))
}

/// Cada evento do transcript em ordem, até `visit` devolver `false`: quem só quer o início da conversa
/// não relê o arquivo inteiro. Transcript ausente = nenhum evento.
pub fn each_event(provider: Provider, jsonl: &Path, mut visit: impl FnMut(ChatEvent) -> bool) -> io::Result<()> {
    let file = match File::open(jsonl) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let mut pi = super::PiStream::default();
    let mut agy = super::AgyStream::for_transcript(Some(jsonl));
    let mut repl = super::code_mode::ReplLinks::default();
    let cap = file.metadata().ok().map_or(64 * 1024, |m| m.len().clamp(8 * 1024, 256 * 1024) as usize);
    for raw in BufReader::with_capacity(cap, file).split(b'\n') {
        let raw = raw?;
        let line = String::from_utf8_lossy(&raw);
        let Some(value) = pyjson::loads_lossless(line.trim_end_matches('\r')) else { continue };
        let Value::Object(obj) = &value else { continue };
        let events = match provider {
            Provider::Claude | Provider::ClaudeHeadless | Provider::OpenCode => {
                let mut events = claude::parse_obj(obj, peer::name_of_pid);
                repl.apply(&mut events, None, 0);
                events
            }
            Provider::Codex => codex::parse_rollout_obj(&value),
            Provider::Pi | Provider::Omp => pi.feed(&value),
            Provider::Kimi => super::parse_kimi_object(&value),
            Provider::Antigravity => agy.feed(&value),
            Provider::Orq => return Ok(()),
        };
        for event in events {
            if !visit(event) { return Ok(()); }
        }
    }
    for event in pi.flush() { if !visit(event) { break; } }
    Ok(())
}

/// Bloco lido por vez na busca de limites de linha de trás para frente.
const BACK_BLOCK: u64 = 1024 * 1024;
/// Começo da linha que diz o tipo dela: linha maior que isso só é lida inteira se o começo puder ser pedido.
const LINE_HEAD: usize = 16 * 1024;

/// Provedores cuja linha de pedido a varredura de trás para frente reconhece.
pub fn scans(provider: Provider) -> bool {
    provider.claude_lines() || matches!(provider, Provider::Codex | Provider::Antigravity)
}

/// O último evento que `want` aceita nas linhas inteiras de `[floor, before)`, da última para a primeira. Só a
/// linha que pode ser mensagem do usuário passa pelo parser; de resultado de ferramenta e imagem só o começo é
/// lido. A memória é um bloco e a maior linha de pedido, nunca o arquivo. Provedor sem varredura: `None`.
pub fn last_event_before(provider: Provider, jsonl: &Path, floor: u64, before: u64, want: impl Fn(&ChatEvent) -> bool) -> io::Result<Option<ChatEvent>> {
    if !scans(provider) { return Ok(None); }
    let mut f = match File::open(jsonl) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let before = before.min(f.metadata()?.len());
    let floor = floor.min(before);
    // A linha que começa exatamente no teto também conta.
    let floor_starts_line = floor == 0 || { let mut prev = Vec::new(); read_at(&mut f, floor - 1, 1, &mut prev)?; prev == b"\n" };
    let mut agy = super::AgyStream::for_transcript(Some(jsonl));
    let (mut block, mut spill) = (Vec::new(), Vec::new());
    let (mut pos, mut end) = (before, before);
    loop {
        let from = pos.saturating_sub(BACK_BLOCK).max(floor);
        block.resize((pos - from) as usize, 0);
        f.seek(SeekFrom::Start(from))?;
        f.read_exact(&mut block)?;
        let mut cut = block.len();
        loop {
            let nl = memchr::memrchr(b'\n', &block[..cut]);
            let start = match nl {
                Some(nl) => from + nl as u64 + 1,
                None if from == floor && floor_starts_line => floor,
                // A linha começa antes do bloco (ou antes do teto): o próximo bloco a fecha.
                None => break,
            };
            if end > start {
                let event = if end <= pos {
                    event_of_line(provider, &block[(start - from) as usize..(end - from) as usize], &mut agy, &want)
                } else {
                    // A linha passa do bloco: o resto dela só é lido se o começo puder ser pedido.
                    let len = end - start;
                    read_at(&mut f, start, len.min(LINE_HEAD as u64), &mut spill)?;
                    let big = len > LINE_HEAD as u64;
                    if big && !sniff_head(provider, &spill) { None } else {
                        if big { read_at(&mut f, start, len, &mut spill)?; }
                        event_of_line(provider, &spill, &mut agy, &want)
                    }
                };
                if let Some(mut event) = event {
                    event.offset.get_or_insert(start);
                    return Ok(Some(event));
                }
            }
            match nl {
                Some(nl) => { end = from + nl as u64; cut = nl; }
                None => return Ok(None),
            }
        }
        if from <= floor { return Ok(None); }
        pos = from;
    }
}

fn read_at(f: &mut File, at: u64, len: u64, buf: &mut Vec<u8>) -> io::Result<()> {
    buf.resize(len as usize, 0);
    f.seek(SeekFrom::Start(at))?;
    f.read_exact(buf)
}

/// Pelo começo de uma linha grande: `false` só quando ele mostra que ela não é pedido (resposta, saída de ferramenta).
fn sniff_head(provider: Provider, head: &[u8]) -> bool {
    let has = |p: &str| memchr::memmem::find(head, p.as_bytes()).is_some();
    match provider {
        Provider::Claude | Provider::ClaudeHeadless | Provider::OpenCode => {
            if has(r#""type":"user""#) {
                return !has(r#""content":[{"tool_use_id""#) && !has(r#""content":[{"type":"tool_result""#);
            }
            if has(r#""type":"attachment""#) { return has(r#""queued_command""#) || !has(r#""attachment":{"type":""#); }
            !has(r#""type":"assistant""#)
        }
        Provider::Codex => {
            if has(r#""type":"response_item""#) {
                return (has(r#""payload":{"type":"message""#) && has(r#""role":"user""#)) || !has(r#""payload":{"type":""#);
            }
            !has(r#""type":"event_msg""#)
        }
        Provider::Antigravity => has(r#""type":"USER_INPUT""#) || has(r#""type":"SYSTEM_MESSAGE""#) || !has(r#""type":""#),
        _ => false,
    }
}

fn event_of_line(provider: Provider, raw: &[u8], agy: &mut super::AgyStream, want: &impl Fn(&ChatEvent) -> bool) -> Option<ChatEvent> {
    if raw.len() > LINE_HEAD && !sniff_head(provider, &raw[..LINE_HEAD]) { return None; }
    let text = String::from_utf8_lossy(raw);
    let text = text.trim_end_matches('\r');
    if !maybe_user_line(provider, text) { return None; }
    let value = pyjson::loads_lossless(text)?;
    let events = match provider {
        Provider::Claude | Provider::ClaudeHeadless | Provider::OpenCode => claude::parse_obj(value.as_object()?, peer::name_of_pid),
        Provider::Codex => codex::parse_rollout_obj(&value),
        // Só pedido e recado passam por aqui: os dois não usam o pareamento de ferramentas, que a ordem invertida quebraria.
        Provider::Antigravity => agy.feed(&value),
        _ => return None,
    };
    events.into_iter().rev().find(|ev| want(ev))
}

/// Só os campos que dizem o tipo da linha; o resto é pulado sem ser guardado.
#[derive(serde::Deserialize)]
struct LineHead<'a> {
    #[serde(rename = "type", borrow, default)]
    kind: Option<std::borrow::Cow<'a, str>>,
    #[serde(borrow, default)]
    message: Option<MessageHead<'a>>,
    #[serde(borrow, default)]
    attachment: Option<KindHead<'a>>,
    #[serde(borrow, default)]
    payload: Option<PayloadHead<'a>>,
}

#[derive(serde::Deserialize)]
struct MessageHead<'a> {
    #[serde(borrow, default)]
    content: Option<&'a serde_json::value::RawValue>,
}

#[derive(serde::Deserialize)]
struct KindHead<'a> {
    #[serde(rename = "type", borrow, default)]
    kind: Option<std::borrow::Cow<'a, str>>,
}

#[derive(serde::Deserialize)]
struct PayloadHead<'a> {
    #[serde(rename = "type", borrow, default)]
    kind: Option<std::borrow::Cow<'a, str>>,
    #[serde(borrow, default)]
    role: Option<std::borrow::Cow<'a, str>>,
}

/// A linha pode virar mensagem do usuário no parser do provedor. Na dúvida (linha que a leitura leve não lê), sim.
fn maybe_user_line(provider: Provider, text: &str) -> bool {
    let Ok(head) = serde_json::from_str::<LineHead>(text) else { return true };
    let kind = head.kind.as_deref();
    match provider {
        Provider::Claude | Provider::ClaudeHeadless | Provider::OpenCode => match kind {
            Some("queue-operation" | "system") => true,
            Some("attachment") => head.attachment.and_then(|a| a.kind).as_deref() == Some("queued_command"),
            // Linha só de tool_result é saída de ferramenta: é ela que traz as imagens.
            Some("user") => match head.message.and_then(|m| m.content) {
                Some(raw) if !raw.get().trim_start().starts_with('"') => serde_json::from_str::<Vec<KindHead>>(raw.get())
                    .map_or(true, |items| items.iter().any(|item| item.kind.as_deref() != Some("tool_result"))),
                _ => true,
            },
            _ => false,
        },
        Provider::Codex => kind == Some("response_item")
            && head.payload.is_some_and(|p| p.kind.as_deref() == Some("message") && p.role.as_deref() == Some("user")),
        Provider::Antigravity => matches!(kind, Some("USER_INPUT" | "SYSTEM_MESSAGE")),
        _ => false,
    }
}

/// Até onde se volta procurando o começo do turno para as notas; turno maior que isso fica sem nota.
const TURN_SEED_MAX: u64 = 4 * 1024 * 1024;

fn find_seed_start(path: &Path, before: u64, needle: &[u8], matches_line: impl Fn(&Value) -> bool) -> io::Result<u64> {
    if before == 0 { return Ok(0); }
    let mut f = File::open(path)?;
    let mut window = 64 * 1024;
    loop {
        let from = before.saturating_sub(window);
        let mut buf = Vec::new();
        f.seek(SeekFrom::Start(from))?;
        (&mut f).take(before - from).read_to_end(&mut buf)?;
        let mut search_end = buf.len();
        let mut cut_at_start = false;
        while let Some(hit) = memchr::memmem::rfind(&buf[..search_end], needle) {
            let line_start = match buf[..hit].iter().rposition(|&b| b == b'\n') {
                Some(nl) => nl + 1,
                None if from == 0 => 0,
                // A linha começa antes do bloco: cresce, nunca devolve o meio dela nem valida linha cortada.
                None => {
                    cut_at_start = true;
                    break;
                }
            };
            let line_end = buf[hit..].iter().position(|&b| b == b'\n').map_or(buf.len(), |i| hit + i);
            let line = String::from_utf8_lossy(&buf[line_start..line_end]);
            if let Some(value) = pyjson::loads_lossless(strip(&line))
                && matches_line(&value)
            {
                return Ok(from + line_start as u64);
            }
            if line_start == 0 {
                break;
            }
            search_end = line_start - 1;
        }
        if !cut_at_start && from == 0 {
            return Ok(0);
        }
        if window >= TURN_SEED_MAX {
            return Ok(before);
        }
        window = (window * 4).min(TURN_SEED_MAX);
    }
}

/// Começo da linha do último `turn_duration` antes de `before`; sem ele, o começo do arquivo (se coube) ou o
/// próprio `before`. As notas só contam a partir de um começo de turno, e a janela da cauda não cobre um turno longo.
/// Valida a linha JSON para ignorar o literal citado dentro de `tool_result` ou texto de código.
pub fn turn_seed_start(path: &Path, before: u64) -> u64 {
    match find_seed_start(path, before, b"\"turn_duration\"", |v| v["type"] == "system" && v["subtype"] == "turn_duration") {
        Ok(pos) => pos,
        Err(e) => {
            if hangar_core::warn_limit::allow(None, "transcript_notice_seed") {
                tracing::warn!(code = "transcript_notice_seed", path = %path.display(), "notas: começo do turno ilegível; somas podem sair incompletas: {e}");
            }
            before
        }
    }
}

/// Começo da linha do último `PLANNER_RESPONSE` antes de `before`, para semear as chamadas pendentes
/// do Antigravity quando a leitura começa no meio de resultados (`GENERIC`) em paralelo.
/// Valida a linha JSON para ignorar o literal citado dentro de `tool_result` ou logs.
pub fn agy_seed_start(path: &Path, before: u64) -> u64 {
    find_seed_start(path, before, b"\"PLANNER_RESPONSE\"", |v| v["type"] == "PLANNER_RESPONSE").unwrap_or(before)
}

fn seed_agy(path: &Path, agy: &mut super::AgyStream, from: u64, to: u64) {
    if from >= to { return; }
    let Ok(file) = File::open(path) else { return };
    let cap = (to - from).clamp(8 * 1024, 256 * 1024) as usize;
    let mut rd = BufReader::with_capacity(cap, file);
    if rd.seek(SeekFrom::Start(from)).is_err() { return; }
    let mut at = from;
    let mut raw = Vec::new();
    while at < to {
        raw.clear();
        let n = match rd.read_until(b'\n', &mut raw) {
            Ok(n) if n > 0 && raw.last() == Some(&b'\n') => n as u64,
            _ => break,
        };
        at += n;
        let line = String::from_utf8_lossy(&raw);
        if let Some(value) = pyjson::loads_lossless(strip(&line)) {
            agy.seed(&value);
        }
    }
}

/// O fim do trecho antes da janela: o tamanho da compactação pode estar nele, com o resumo já dentro da janela.
fn seed_compact(path: &Path, compact: &mut claude::CompactSize, offset: u64) -> io::Result<()> {
    // A linha do tamanho lista as mensagens mantidas e chega a dezenas de KB; sobra para as que a CLI grava até o resumo.
    const REACH: u64 = 256 * 1024;
    let from = offset.saturating_sub(REACH);
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(from))?;
    let mut raw = Vec::new();
    file.take(offset - from).read_to_end(&mut raw)?;
    for line in raw.split(|byte| *byte == b'\n') {
        let line = String::from_utf8_lossy(line);
        if !line.contains("compact_boundary") && !line.contains("isCompactSummary") { continue; }
        if let Some(Value::Object(obj)) = pyjson::loads_lossless(&line) {
            compact.apply(&obj, &mut []);
        }
    }
    Ok(())
}

/// Passa `[from, to)` só pelo fold das notas: a janela do `/history` que começa no meio do turno conta as falhas
/// desde o começo dele, como a cauda ao vivo. O filtro de reescrita é à parte: não muda o que a janela mostra.
fn seed_notices(path: &Path, fold: &mut claude::NoticeFold, from: u64, to: u64) {
    let failed = |e: io::Error| {
        if hangar_core::warn_limit::allow(None, "transcript_notice_seed") {
            tracing::warn!(code = "transcript_notice_seed", path = %path.display(), "notas: semeadura do turno parou; somas podem sair incompletas: {e}");
        }
    };
    if from == 0 {
        fold.file_start();
    } else {
        fold.defer_seed_hooks(path, from);
    }
    if from >= to {
        return;
    }
    let mut rd = match File::open(path).and_then(|f| { let mut rd = BufReader::new(f); rd.seek(SeekFrom::Start(from)).map(|_| rd) }) {
        Ok(rd) => rd,
        Err(e) => return failed(e),
    };
    let mut rewrite = claude::RewriteFilter::default();
    let (mut at, mut raw) = (from, Vec::new());
    while at < to {
        raw.clear();
        match rd.read_until(b'\n', &mut raw) {
            Ok(0) => return,
            Ok(n) => at += n as u64,
            Err(e) => return failed(e),
        }
        if let Some(Value::Object(obj)) = pyjson::loads_lossless(&String::from_utf8_lossy(&raw)) {
            if rewrite.keep(&obj) {
                fold.feed_seed(&obj);
            }
        }
    }
}

/// `_tail_offset` (pqueue.py:961): primeira linha completa dentro dos últimos `window` bytes.
pub fn tail_offset(path: &Path, window: u64) -> u64 {
    let read = || -> io::Result<u64> {
        let mut f = File::open(path)?;
        let size = f.metadata()?.len();
        tail_offset_in(&mut f, size, window)
    };
    read().unwrap_or(0)
}

fn tail_offset_in(f: &mut File, size: u64, window: u64) -> io::Result<u64> {
    if size <= window {
        return Ok(0);
    }
    f.seek(SeekFrom::Start(size - window))?;
    let n = BufReader::new(f).skip_until(b'\n')?;
    Ok((size - window + n as u64).min(size))
}

/// `_ts_of_obj` (pqueue.py:227), menos o bool, que o Python conta como 1 ms.
fn ts_of_obj(obj: &Map<String, Value>) -> f64 {
    if let Some(t) = obj.get("timestamp").and_then(Value::as_str) {
        return py::iso_timestamp(&t.replace('Z', "+00:00")).unwrap_or(0.0);
    }
    // Antigravity: `created_at` em ISO.
    if let Some(t) = obj.get("created_at").and_then(Value::as_str) {
        return py::iso_timestamp(&t.replace('Z', "+00:00")).unwrap_or(0.0);
    }
    if let Some(n) = obj.get("message").and_then(Value::as_object).and_then(|m| m.get("timestamp")).and_then(Value::as_f64) {
        return n / 1000.0;
    }
    ["time", "created_at"].iter().find_map(|k| obj.get(*k).and_then(Value::as_f64)).map_or(0.0, |n| n / 1000.0)
}

/// `_transcript_start_ts` (pqueue.py:258) com o `or 0.0` de quem só poda.
pub fn transcript_start_ts(path: &Path) -> f64 {
    let Ok(f) = File::open(path) else { return 0.0 };
    let mut rd = BufReader::new(f);
    let mut raw = Vec::new();
    loop {
        raw.clear();
        match rd.read_until(b'\n', &mut raw) {
            Ok(0) | Err(_) => return 0.0,
            Ok(_) => {}
        }
        if let Some(Value::Object(obj)) = pyjson::loads_lossless(&String::from_utf8_lossy(&raw)) {
            let ts = ts_of_obj(&obj);
            if ts > 0.0 {
                return ts;
            }
        }
    }
}

#[derive(Clone)]
struct ChunkItem {
    ts: f64,
    /// `true` quando a linha não tinha relógio próprio e estava antes do primeiro relógio do bloco:
    /// herda o `last_ts` do bloco anterior na montagem.
    needs_carry_ts: bool,
    order: u64,
    ev: ChatEvent,
}

#[derive(Clone)]
struct Chunk {
    /// Até onde a leitura foi.
    end: u64,
    items: Vec<ChunkItem>,
    first_ts: f64,
    last_ts: f64,
    rewrite_max: f64,
    /// Marca das linhas que o filtro do `--resume` ainda compara no fim do bloco.
    rewrite_recent: Vec<u64>,
    /// Hora e marca das linhas que o filtro deixou passar.
    rewrite_kept: Vec<(f64, u64)>,
    /// Alguma nota do bloco depende do turno que começou no anterior.
    notice_unsynced_at_start: bool,
    unsure_until: f64,
    rewritten_at: Option<u64>,
    final_notices: Option<claude::NoticeFold>,
    /// Para Pi/omp: evento retido na fronteira direita de um bloco intermediário.
    pi_tail: Option<(super::PiStream, f64, bool, u64)>,
    /// Para Pi/omp: primeira linha JSON válida do bloco (offset e, se for `claude-hook-context`, o valor).
    pi_head: Option<(u64, Option<Value>)>,
}

#[cfg(test)]
thread_local! {
    static TEST_PARSED_LINES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(crate) fn is_dedup_id(id: &str) -> bool {
    id.starts_with("held:") || id.starts_with("delivery:") || id.starts_with("repl-eval:")
}

/// Verifica se alguma fronteira de `chunks` (armazenados do mais novo para o mais antigo) tem estado
/// cross-bloco que exige `parse_from` contínuo a partir de `loaded_from`.
fn chunks_need_reparse_rev(chunks_rev: &[Chunk]) -> bool {
    let (mut max, mut recent) = (0.0f64, HashSet::new());
    for (idx, chunk) in chunks_rev.iter().rev().enumerate() {
        // Descartada com o bloco anterior lido junto: velha demais, ou igual a uma linha que ele ainda compara.
        let rewritten = |(ts, mark): &(f64, u64)| *ts < max - REWRITE_WINDOW_S || recent.contains(mark);
        if idx > 0 && (chunk.notice_unsynced_at_start || chunk.rewrite_kept.iter().any(rewritten)) {
            return true;
        }
        max = max.max(chunk.rewrite_max);
        recent.extend(chunk.rewrite_recent.iter().copied());
    }
    false
}

/// Lê de trás para frente em blocos disjuntos `[off_k, off_{k-1})`, sem reler nem reparsear os
/// trechos finais já processados quando a janela precisa crescer. Em casos raros de estado que
/// atravessa a fronteira (ex.: `--resume` regravado sobre a fronteira ou turno > 4 MiB sem
/// `turn_duration` com `notices`), recorre ao `parse_from` na faixa atual e continua expandindo se
/// os descartes reduzirem a contagem abaixo de `target_count`.
fn read_incremental_tail(
    req: &HistoryRequest,
    max_window: u64,
    notices: bool,
    target_count: usize,
    fixed_8x: bool,
    mut count_event: impl FnMut(&ChatEvent) -> bool,
) -> io::Result<Parsed> {
    let mut probe = match File::open(&req.jsonl) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Ok(Parsed::default());
        }
        Err(e) => return Err(e),
    };
    let size = probe.metadata()?.len();
    if size == 0 {
        return Ok(Parsed::default());
    }
    let mut window = req.tail_window.max(1).min(max_window);
    let mut loaded_from = size;
    let mut cursor_to: Option<u64> = None;
    let mut chunks: Vec<Chunk> = Vec::new();
    let mut seen_dedup: HashSet<String> = HashSet::new();
    let mut counted = 0usize;
    let mut start_ts_cache: Option<f64> = None;
    let mut get_start_ts = |from: u64| -> f64 {
        if from > 0 && req.queue.is_some() {
            *start_ts_cache.get_or_insert_with(|| transcript_start_ts(&req.jsonl))
        } else {
            0.0
        }
    };
    loop {
        let off = tail_offset_in(&mut probe, size, window)?;
        if off < loaded_from || (cursor_to.is_none() && (off == 0 || window >= max_window)) {
            let chunk = parse_range(req, off, cursor_to, notices)?;
            for item in &chunk.items {
                if is_dedup_id(&item.ev.id) && !seen_dedup.insert(item.ev.id.clone()) {
                    continue;
                }
                if count_event(&item.ev) {
                    counted += 1;
                }
            }
            loaded_from = off;
            cursor_to = Some(off);
            chunks.push(chunk);
        }
        if off == 0 || window >= max_window {
            break;
        }
        if counted >= target_count {
            if chunks_need_reparse_rev(&chunks) {
                let start_ts = get_start_ts(loaded_from);
                let parsed = parse_from(req, loaded_from, start_ts, notices)?;
                let real_count = parsed.items.iter().filter(|(_, _, _, ev)| count_event(ev)).count();
                if real_count >= target_count {
                    return Ok(parsed);
                }
                // `--resume` descartou linhas regravadas: atualiza a densidade e segue expandindo.
                counted = real_count;
            } else {
                break;
            }
        }
        if fixed_8x {
            window = window.saturating_mul(8).min(max_window);
        } else {
            // Da segunda volta em diante a densidade acumulada estima quanto falta (folga de 1,5×, teto ×8).
            // A primeira continua ×4: a cauda curta costuma ser só tool_result.
            let found = counted.max(1) as u64;
            let guess = window.saturating_mul(target_count as u64).saturating_mul(3) / found.saturating_mul(2);
            let grow = if window <= req.tail_window { 4 } else { 8 };
            window = guess.clamp(window.saturating_mul(4), window.saturating_mul(grow)).min(max_window);
        }
    }
    let start_ts = get_start_ts(loaded_from);
    if chunks.is_empty() {
        return Ok(Parsed { start_ts, from: loaded_from, ..Parsed::default() });
    }
    if chunks_need_reparse_rev(&chunks) {
        return parse_from(req, loaded_from, start_ts, notices);
    }
    chunks.reverse();
    Ok(Parsed { from: loaded_from, ..assemble_chunks(chunks, start_ts) })
}

fn assemble_chunks(chunks: Vec<Chunk>, start_ts: f64) -> Parsed {
    let mut p = Parsed { start_ts, ..Parsed::default() };
    let mut held_ids = HashSet::new();
    let mut final_notices: Option<claude::NoticeFold> = None;
    let mut pending_pi: Option<(super::PiStream, f64, bool, u64)> = None;

    for mut chunk in chunks {
        p.unsure_until = p.unsure_until.max(chunk.unsure_until);
        p.rewritten_at = p.rewritten_at.max(chunk.rewritten_at);
        if let Some((at, hook_val)) = chunk.pi_head.take()
            && let Some((mut pi, tail_ts, tail_needs_carry, tail_order)) = pending_pi.take()
        {
            let eff_ts = if tail_needs_carry { p.prev_ts } else { tail_ts };
            let mut flushed = match hook_val {
                Some(hook_val) => pi.feed(&hook_val),
                None => pi.flush(),
            };
            for ev in &mut flushed {
                ev.offset.get_or_insert(at);
            }
            absorb(&mut p, eff_ts, tail_order, flushed, &mut held_ids);
        }
        if p.start_ts == 0.0 && chunk.first_ts > 0.0 {
            p.start_ts = chunk.first_ts;
        }
        let carry_ts = p.prev_ts;
        for item in chunk.items {
            let ts = if item.needs_carry_ts { carry_ts } else { item.ts };
            absorb_one(&mut p, ts, item.order, item.ev, &mut held_ids);
        }
        if chunk.last_ts > 0.0 {
            p.prev_ts = chunk.last_ts;
        }
        if chunk.final_notices.is_some() {
            final_notices = chunk.final_notices;
        }
        if chunk.pi_tail.is_some() {
            pending_pi = chunk.pi_tail;
        }
    }

    if let Some((mut pi, tail_ts, tail_needs_carry, tail_order)) = pending_pi.take() {
        let eff_ts = if tail_needs_carry { p.prev_ts } else { tail_ts };
        absorb(&mut p, eff_ts, tail_order, pi.flush(), &mut held_ids);
    }
    if let Some(fold) = final_notices.as_mut()
        && p.items.iter().any(|(_, _, _, ev)| ev.id.starts_with("hookfail:"))
    {
        fold.ensure_hooks_seeded();
        p.items.iter_mut().for_each(|(_, _, _, ev)| fold.stamp(ev));
    }
    p
}

/// `_parse_from` (pqueue.py:1021).
/// `start_ts`: relógio da primeira linha do arquivo quando `offset > 0` (0.0 quando lê do início).
fn parse_from(req: &HistoryRequest, offset: u64, start_ts: f64, notices: bool) -> io::Result<Parsed> {
    let chunk = parse_range(req, offset, None, notices)?;
    Ok(Parsed { from: offset, ..assemble_chunks(vec![chunk], start_ts) })
}

/// Parseia apenas as linhas com início em `[offset, end_at)` (ou até EOF quando `end_at` é `None`).
fn parse_range(req: &HistoryRequest, offset: u64, end_at: Option<u64>, notices: bool) -> io::Result<Chunk> {
    parse_range_with(req, offset, end_at, notices, None)
}

/// Quanto o filtro do `--resume` olha para trás: quem lê do meio começa esse tempo antes.
pub const REWRITE_WINDOW_S: f64 = claude::WINDOW_S;

/// A hora da linha cobre mensagens sem data própria, sem carregar todo o histórico. `visit` recebe a hora do evento e a
/// do relógio do filtro do `--resume`, que só anda com fala e resposta; sem o filtro, as duas são a mesma.
/// `offset` é o início de uma linha. Para no fim da linha em que `visit` devolve `false`; o retorno é até onde leu.
pub fn each_dated_event(req: &HistoryRequest, offset: u64, mut visit: impl FnMut(f64, f64, ChatEvent) -> bool) -> io::Result<u64> {
    parse_range_with(req, offset, None, false, Some(&mut visit)).map(|chunk| chunk.end)
}

fn parse_range_with(req: &HistoryRequest, offset: u64, end_at: Option<u64>, notices: bool,
                    mut visit: Option<&mut dyn FnMut(f64, f64, ChatEvent) -> bool>) -> io::Result<Chunk> {
    let mut chunk = Chunk {
        end: offset,
        items: Vec::new(),
        first_ts: 0.0,
        last_ts: 0.0,
        rewrite_max: 0.0,
        rewrite_recent: Vec::new(),
        rewrite_kept: Vec::new(),
        notice_unsynced_at_start: false,
        unsure_until: 0.0,
        rewritten_at: None,
        final_notices: None,
        pi_tail: None,
        pi_head: None,
    };
    // Só a ausência é histórico vazio: um 200 vazio com ETag faria o aparelho apagar a conversa.
    // Sumido depois de lida a parte nova, o vazio passaria pelo começo da conversa.
    let file = match File::open(&req.jsonl) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound && end_at.is_none() => return Ok(chunk),
        Err(e) => return Err(e),
    };
    let cap = end_at
        .map(|end| end.saturating_sub(offset))
        .or_else(|| file.metadata().ok().map(|m| m.len().saturating_sub(offset)))
        .map_or(64 * 1024, |n| n.clamp(8 * 1024, 256 * 1024) as usize);
    let mut rd = BufReader::with_capacity(cap, file);
    rd.seek(SeekFrom::Start(offset))?;
    // Reescrita do `--resume`: só o Claude regrava o jsonl.
    let mut rewrite = req.provider.claude_lines().then(claude::RewriteFilter::default);
    let mut notices_fold = (notices && rewrite.is_some()).then(|| claude::NoticeFold::new(offset == 0));
    if let Some(fold) = notices_fold.as_mut().filter(|_| offset > 0) {
        let seed_from = turn_seed_start(&req.jsonl, offset);
        if seed_from >= offset {
            chunk.notice_unsynced_at_start = true;
        }
        seed_notices(&req.jsonl, fold, seed_from, offset);
    }
    let mut pi = super::PiStream::default();
    let mut agy = super::AgyStream::for_transcript(Some(&req.jsonl));
    if req.provider == Provider::Antigravity {
        if offset == 0 {
            agy.file_start();
        } else {
            let from = agy_seed_start(&req.jsonl, offset);
            if from == 0 {
                agy.file_start();
            } else {
                agy.defer_seed_bg(&req.jsonl, from);
            }
            seed_agy(&req.jsonl, &mut agy, from, offset);
        }
    }
    let mut repl = super::code_mode::ReplLinks::default();
    let mut compact = claude::CompactSize::default();
    if offset > 0 && req.provider.claude_lines() {
        seed_compact(&req.jsonl, &mut compact, offset)?;
    }
    let mut raw = Vec::new();
    let mut next_at = offset;
    let mut prev_ts = 0.0f64;
    let mut first_valid_pi_line = matches!(req.provider, Provider::Pi | Provider::Omp);
    loop {
        if end_at.is_some_and(|limit| next_at >= limit) {
            break;
        }
        raw.clear();
        let line_at = next_at;
        let read = rd.read_until(b'\n', &mut raw)?;
        if read == 0 {
            break;
        }
        next_at += read as u64;
        #[cfg(test)]
        TEST_PARSED_LINES.with(|c| c.set(c.get() + 1));
        // O Python lê em modo texto: "\r\n" chega como "\n".
        // Linha UTF-8 válida é emprestada do buffer, sem cópia; só a inválida ou com "\r\n" aloca.
        let mut line = String::from_utf8_lossy(&raw);
        if line.ends_with("\r\n") {
            let fixed = line.to_mut();
            fixed.truncate(fixed.len() - 2);
            fixed.push('\n');
        }
        let silent = rewrite.as_ref().and_then(|_| claude::silent_line_timestamp(&line, notices_fold.is_some()));
        let (line_ts, evs) = match silent {
            Some(Some(att)) => (py::iso_timestamp(&att.replace('Z', "+00:00")).unwrap_or(0.0), Vec::new()),
            Some(None) => (0.0, Vec::new()),
            None => {
                // Só o chat pede as notas: os outros leitores precisam do texto inteiro da ferramenta.
                let small = if notices_fold.is_some() { super::wire::shrink_line(&line) } else { line.as_ref().into() };
                let Some(value) = pyjson::loads_lossless(&small) else {
                    if !strip(&line).is_empty() {
                        SKIPPED_LINES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                    continue;
                };
                let Value::Object(obj) = &value else {
                    SKIPPED_LINES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    continue;
                };
                if first_valid_pi_line {
                    first_valid_pi_line = false;
                    let hook = (value["type"] == "custom_message" && value["customType"] == "claude-hook-context")
                        .then(|| value.clone());
                    chunk.pi_head = Some((line_at, hook));
                }
                if let Some(rw) = rewrite.as_mut() {
                    if !rw.keep(obj) {
                        chunk.rewritten_at = Some(line_at);
                        continue;
                    }
                    if visit.is_none() { chunk.rewrite_kept.extend(rw.last_kept()); }
                }
                let mut evs = match req.provider {
                    Provider::Claude | Provider::ClaudeHeadless | Provider::OpenCode => {
                        let mut evs = claude::parse_obj(obj, peer::name_of_pid);
                        repl.apply(&mut evs, Some(&req.jsonl), line_at);
                        compact.apply(obj, &mut evs);
                        evs
                    }
                    Provider::Codex => codex::parse_rollout_obj(&value),
                    Provider::Pi | Provider::Omp => pi.feed_with_offset(&value, Some(line_at)),
                    Provider::Kimi => super::parse_kimi_object(&value),
                    Provider::Antigravity => agy.feed(&value),
                    Provider::Orq => super::parse_orq(&value, req.jsonl.parent()),
                };
                if let Some(fold) = notices_fold.as_mut() { fold.feed(obj, &mut evs); }
                // Início da linha, como no leitor ao vivo: o divisor da troca de agente se posiciona por ele.
                for ev in &mut evs { ev.offset.get_or_insert(line_at); }
                let ts = if req.provider == Provider::Orq {
                    obj.get("ts").and_then(Value::as_str).and_then(py::iso_timestamp).unwrap_or(0.0)
                } else { ts_of_obj(obj) };
                (ts, evs)
            }
        };
        if line_ts > 0.0 {
            if chunk.first_ts == 0.0 {
                chunk.first_ts = line_ts;
            }
            prev_ts = line_ts;
        }
        if notices_fold.as_ref().is_some_and(claude::NoticeFold::misses_notes) { chunk.unsure_until = chunk.unsure_until.max(prev_ts); }
        if evs.is_empty() {
            continue;
        }
        let needs_carry_ts = line_ts == 0.0 && prev_ts == 0.0;
        let ts = if line_ts != 0.0 { line_ts } else { prev_ts };
        prev_ts = ts;
        let mut more = true;
        for ev in evs {
            if let Some(visit) = visit.as_mut() {
                let ts = ev.ts.filter(|t| *t != 0.0).unwrap_or(ts);
                more &= visit(ts, rewrite.as_ref().map_or(ts, claude::RewriteFilter::max_ts), ev);
            } else {
                chunk.items.push(ChunkItem { ts, needs_carry_ts, order: line_at, ev });
            }
        }
        if !more {
            chunk.end = next_at;
            return Ok(chunk);
        }
    }
    chunk.end = next_at;
    chunk.notice_unsynced_at_start &= notices_fold.as_ref().is_some_and(claude::NoticeFold::guessed_turn);
    chunk.last_ts = prev_ts;
    if let Some(rw) = &rewrite {
        chunk.rewrite_max = rw.max_ts();
        chunk.rewrite_recent = rw.recent_marks().collect();
    }
    if end_at.is_none() {
        let needs_carry_ts = prev_ts == 0.0;
        for ev in pi.flush() {
            if let Some(visit) = visit.as_mut() {
                let ts = ev.ts.filter(|t| *t != 0.0).unwrap_or(prev_ts);
                visit(ts, ts, ev);
            } else {
                chunk.items.push(ChunkItem { ts: prev_ts, needs_carry_ts, order: next_at, ev });
            }
        }
        chunk.final_notices = notices_fold;
    } else if pi.has_pending() {
        chunk.pi_tail = Some((pi, prev_ts, prev_ts == 0.0, next_at));
    }
    Ok(chunk)
}

/// `_absorve` (pqueue.py:1044).
fn absorb(p: &mut Parsed, ts: f64, order: u64, evs: Vec<ChatEvent>, held_ids: &mut HashSet<String>) {
    for ev in evs {
        absorb_one(p, ts, order, ev, held_ids);
    }
}

fn absorb_one(p: &mut Parsed, ts: f64, order: u64, ev: ChatEvent, held_ids: &mut HashSet<String>) {
    // Cada reenvio de um prompt barrado repete o id "held:", anexo e `remove` repetem "delivery:",
    // e entregas repetidas do Code Mode repetem "repl-eval:": a lista leva um só.
    if is_dedup_id(&ev.id) && !held_ids.insert(ev.id.clone()) {
        return;
    }
    let ets = ev.ts.filter(|t| *t != 0.0).unwrap_or(ts);
    if matches!(ev.kind, ChatKind::UserMsg) {
        if let Some(text) = ev.text.as_deref().filter(|t| !t.is_empty()) {
            let blocks = ev.commit_blocks.iter().flatten().flat_map(|block| chaves_de_commit(block));
            for ln in chaves_de_commit(text).into_iter().chain(blocks) {
                if ets > p.committed.get(&ln).copied().unwrap_or(0.0) {
                    p.committed.insert(ln, ets);
                }
            }
        }
    }
    p.items.push((ets, false, order, ev));
}

pub fn strip_attach(text: &str) -> String {
    ATTACH.replace(text, "").into_owned()
}

/// `_chaves_de_commit` (pqueue.py:301). Repetição não importa: quem usa só compara o relógio.
pub fn chaves_de_commit(text: &str) -> Vec<String> {
    let t = strip(text);
    let base = IMG_PREFIX.replace(t, "").into_owned();
    let fonte = IMG_SOURCE.replace_all(t, |c: &regex::Captures| format!("📎 imagem: {}", &c[1])).into_owned();
    let mut out = Vec::new();
    for variant in [t.to_string(), base.clone(), strip_attach(t), strip_attach(&base), fonte] {
        let v = strip(&variant);
        if v.is_empty() {
            continue;
        }
        out.push(v.to_string());
        out.extend(v.split('\n').map(strip).filter(|ln| !ln.is_empty()).map(str::to_string));
    }
    out.extend(typed_command(t));
    out.extend(peer_bodies(t).into_iter().map(str::to_string));
    out
}

/// `/comando args` digitado vira `<command-name>/comando</command-name>` + `<command-args>` no
/// transcript. Só a mensagem que É o comando conta (citar a tag não conta), e ela volta inteira.
pub(crate) fn typed_command(text: &str) -> Option<String> {
    let t = strip(text);
    if !t.starts_with("<command-name>") && !t.starts_with("<command-message>") { return None; }
    let c = COMMAND_NAME.captures(t)?;
    let args = COMMAND_ARGS.captures(t).map(|a| strip(&a[1]).to_string()).unwrap_or_default();
    Some(strip(&format!("{} {args}", strip(&c[1])))).filter(|s| s.starts_with('/')).map(str::to_string)
}

/// `PromptQueue.load` (pqueue.py:875): `splitlines` do Python, linha que não é objeto JSON pula.
fn load_queue(path: &Path) -> io::Result<Vec<Map<String, Value>>> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let text = String::from_utf8_lossy(&bytes);
    Ok(py::splitlines(&text)
        .into_iter()
        .map(strip)
        .filter(|l| !l.is_empty())
        .filter_map(|l| match pyjson::loads_lossless(l) {
            Some(Value::Object(m)) => Some(m),
            _ => None,
        })
        .collect())
}

pub fn is_local_output(entry: &Map<String, Value>) -> bool {
    entry.get("papel").and_then(Value::as_str) == Some("assistant")
}

/// `_da_sessao_atual` (pqueue.py:171) com o relógio já resolvido.
pub fn from_current_session(entry: &Map<String, Value>, min_ts: f64, ts: f64) -> bool {
    let grace = if py::truthy(entry.get("pre_transcript")) { HANDOFF_GRACE_S } else { 0.0 };
    ts >= min_ts - grace
}

/// Mandada "Na conversa": a bolha fica na conversa, nunca no painel da fila.
fn is_conversation(entry: &Map<String, Value>) -> bool {
    entry.get("conversation") == Some(&Value::Bool(true))
}

/// O aviso guardado é recado de outra sessão: na conversa ele aparece como os outros, e não como fala do agente.
fn is_held_notice(entry: &Map<String, Value>) -> bool {
    is_local_output(entry) && entry.get("id").and_then(Value::as_str).is_some_and(|id| id.starts_with(hangar_api::chat::HELD_NOTICE))
}

/// `_entry_event` (pqueue.py:210).
pub fn entry_event(entry: &Map<String, Value>) -> ChatEvent {
    let id = entry.get("id").map_or_else(|| "None".to_string(), py::py_str);
    let text = entry.get("text").and_then(Value::as_str).map(str::to_string);
    let hook_error = entry.get("hook_error").and_then(Value::as_str).filter(|_| is_local_output(entry));
    let mut ev = if let Some(hook_error) = hook_error {
        let notice = entry.get("notice").and_then(Value::as_str).unwrap_or("hook_failed");
        ChatEvent { text: Some(notice.into()), hook_error: Some(hook_error.into()), ..event(ChatKind::Notice, format!("local-{id}")) }
    } else if is_held_notice(entry) {
        ChatEvent { text, queued_ts: entry.get("ts").and_then(py::number), ..event(ChatKind::UserMsg, format!("local-{id}")) }
    } else if is_local_output(entry) {
        ChatEvent { text, ..event(ChatKind::AssistantMsg, format!("local-{id}")) }
    } else {
        ChatEvent {
            text: entry.get("text").and_then(Value::as_str).map(hangar_core::handoff::strip_inline_dossier),
            queued_delivered: entry.get("delivered").and_then(Value::as_bool),
            desistiu: py::truthy(entry.get("desistiu")).then_some(true),
            queued_consumed: (entry.get("consumed") == Some(&Value::Bool(true))).then_some(true),
            queued_ts: entry.get("ts").and_then(py::number),
            queued_conversation: is_conversation(entry).then_some(true),
            ..event(ChatKind::UserMsg, format!("queued-{id}"))
        }
    };
    if is_local_output(entry) {
        ev.notice_meta = entry.get("notice_meta").and_then(Value::as_object).cloned();
    }
    finish(&mut ev);
    ev
}

/// Junção da fila (pqueue.py:1107-1137).
fn merge_queue(path: &Path, p: &mut Parsed) -> io::Result<()> {
    for entry in load_queue(path)? {
        let Some(text) = entry.get("text").and_then(Value::as_str).map(strip) else { continue };
        if text.is_empty() {
            continue;
        }
        // `float(entry.get("ts") or prev_ts)`.
        // ponytail: texto que o float() do Python não lê derrubaria a rota; aqui vira prev_ts.
        let ts = match entry.get("ts") {
            Some(Value::String(s)) if !s.is_empty() => strip(s).parse().unwrap_or(p.prev_ts),
            v if py::truthy(v) => v.and_then(py::number).unwrap_or(p.prev_ts),
            _ => p.prev_ts,
        };
        if is_local_output(&entry) {
            if p.start_ts == 0.0 || from_current_session(&entry, p.start_ts, ts) {
                p.items.push((ts, true, 0, entry_event(&entry)));
            }
            continue;
        }
        if py::truthy(entry.get("confirmed")) {
            continue;
        }
        let cap = strip(&strip_attach(text)).to_string();
        let committed = |k: &str| p.committed.get(k).copied().unwrap_or(-1.0);
        let shown = hangar_core::handoff::strip_notices(text);
        let committed_at = committed(text).max(committed(strip(&shown))).max(if cap.is_empty() { -1.0 } else { committed(&cap) });
        if committed_at >= ts {
            continue;
        }
        if p.start_ts != 0.0 && !from_current_session(&entry, p.start_ts, ts) {
            continue;
        }
        p.items.push((ts, true, 0, entry_event(&entry)));
    }
    Ok(())
}

/// O painel da fila: as entradas que esperam a vez no Hangar, na ordem da fila. A regra de esperar é a da fila
/// (`row_waits`); o recorte de conversa é o do `/history` (texto vazio fora, de antes da conversa atual fora).
/// `start_ts` é o `transcript_start_ts` da conversa. `session`: a chave da sessão, que diz qual entrada é um pedido de tarefa.
pub fn queue_panel_entries(queue: &Path, session: Option<&str>, start_ts: f64) -> io::Result<QueuePanel> {
    let rows: Vec<Value> = load_queue(queue)?.into_iter().map(Value::Object).collect();
    let mut masked = hangar_task_cards::waiting(session, &hangar_task_cards::queued_entries(&rows, hangar_core::queue_row::row_waits));
    let present = rows.iter().map(|entry| entry.get("id").map_or_else(|| "None".to_string(), py::py_str)).collect();
    let entries = rows
        .into_iter()
        .filter(|entry| {
            let ts = entry.get("ts").and_then(py::number).unwrap_or(0.0);
            // A "Na conversa" ainda não escrita (limite, escrita incerta, adiada) espera como a da Fila: no
            // painel, onde pode ser cancelada. `row_waits` já tira a escrita, que vira bolha na conversa.
            entry.get("text").and_then(Value::as_str).is_some_and(|text| !strip(text).is_empty())
                && (start_ts == 0.0 || entry.as_object().is_some_and(|entry| from_current_session(entry, start_ts, ts)))
        })
        .filter(hangar_core::queue_row::row_waits)
        .map(|entry| {
            let id = entry.get("id").map_or_else(|| "None".to_string(), py::py_str);
            let text = entry["text"].as_str().map(hangar_core::handoff::strip_inline_dossier).unwrap_or_default();
            let ts = entry.get("ts").and_then(py::number);
            let masked = masked.remove(&id);
            let task_request = masked.is_some();
            let mut row = serde_json::json!({"id": id, "text": masked.unwrap_or(text), "ts": ts});
            // Editar por este texto mandaria ao agente o que está escondido: os aplicativos não oferecem, e o servidor recusa.
            if task_request { row["task_request"] = true.into(); }
            row
        })
        .collect();
    Ok(QueuePanel { entries, present })
}

/// As entradas do painel e os ids que a projeção ainda tem, em qualquer estado: a que esperava e sumiu
/// daqui foi apagada (a entregue continua como linha entregue), e os aparelhos retiram a bolha dela.
pub struct QueuePanel {
    pub entries: Vec<Value>,
    pub present: std::collections::HashSet<String>,
}

/// Tamanho e mtime: muda a cada escrita do arquivo.
pub fn stamp(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos();
    Some(format!("{}.{mtime}", meta.len()))
}

// Os mesmos bytes rendem outra resposta quando o parser muda: o binário novo invalida o ETag.
static CODE_MARK: LazyLock<u128> = LazyLock::new(|| {
    std::env::current_exe()
        .and_then(std::fs::metadata)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos())
});

/// Validador do `/history` pelos metadados do transcript e da fila (o papel de `historico_etag`,
/// pqueue.py:1155). Formato próprio: o cliente só devolve o valor. Sem transcript, sem validador.
pub fn history_etag(req: &HistoryRequest) -> Option<String> {
    let transcript = stamp(&req.jsonl)?;
    let queue_stamp = req.queue.as_deref().and_then(stamp).unwrap_or_else(|| "-".into());
    let limit = req.limit.map_or_else(|| "None".to_string(), |n| n.to_string());
    // O cartão de uma tarefa muda a resposta sem mudar o arquivo.
    let cards = hangar_task_cards::mark(&super::session_key(&req.jsonl.to_string_lossy())).map_or_else(String::new, |mark| format!("-{mark:x}"));
    Some(format!("\"rs-{transcript}-{queue_stamp}-{}-{limit}-{}{cards}\"", req.provider.as_str(), *CODE_MARK))
}

#[cfg(test)]
mod tests {
    #[test]
    fn queued_bubble_and_panel_hide_the_handoff_envelope() {
        let text = "<hangar-handoff-context kind=\"machine_move\" move_id=\"m\">\nVeio de outra máquina\n</hangar-handoff-context>\n\nNada";
        let row = serde_json::json!({"id":"q1","text":text,"ts":10.0,"delivered":false});
        assert_eq!(super::entry_event(row.as_object().unwrap()).text.as_deref(), Some("Nada"));

        let dir = tempfile::tempdir().unwrap();
        let queue = dir.path().join("fila.jsonl");
        std::fs::write(&queue, format!("{row}\n")).unwrap();
        let panel = super::queue_panel_entries(&queue, None, 0.0).unwrap();
        assert_eq!(panel.entries[0]["text"], "Nada");
    }

    #[test]
    fn a_window_that_opens_at_the_summary_keeps_the_compaction_size() {
        let dir = tempfile::tempdir().unwrap();
        let jsonl = dir.path().join("s.jsonl");
        let before = format!("{}\n{}\n", serde_json::json!({"type":"system","subtype":"compact_boundary","uuid":"b","compactMetadata":{"trigger":"auto","preTokens":518590}}),
            serde_json::json!({"type":"progress","uuid":"p"}));
        std::fs::write(&jsonl, &before).unwrap();
        let mut compact = super::claude::CompactSize::default();
        super::seed_compact(&jsonl, &mut compact, before.len() as u64).unwrap();
        let summary = serde_json::json!({"type":"user","uuid":"s","isCompactSummary":true,"message":{"role":"user","content":"resumo"}});
        let mut events = super::claude::parse_obj(summary.as_object().unwrap(), |_| None);
        compact.apply(summary.as_object().unwrap(), &mut events);
        assert_eq!(events[0].compacted_tokens, Some(518_590));
    }

    #[test]
    fn trailing_coordination_marker_follows_who_opened_the_turn() {
        use crate::{LineParser, Provider};
        let user = |id: &str, text: &str| serde_json::json!({"type":"user","uuid":id,"timestamp":"2026-12-22T23:00:00Z","message":{"role":"user","content":text}});
        let reply = |id: &str| serde_json::json!({"type":"assistant","uuid":id,"timestamp":"2026-12-22T23:00:01Z",
            "message":{"id":id,"role":"assistant","content":[{"type":"text","text":"Nada mesclado.\n\n[coord-update]"}]}});
        let dir = tempfile::tempdir().unwrap();
        for (opener, expected) in [("[de: filha] [filha] PRONTO", "[coord-update]\nNada mesclado."), ("The acme plugin sent a message: build verde", "[coord-update]\nNada mesclado."), ("como está?", "Nada mesclado.")] {
            let (ask, answer) = (format!("{}\n", user("u1", opener)), format!("{}\n", reply("a1")));
            let jsonl = dir.path().join("s.jsonl");
            // O "continue" automático não muda quem abriu o turno.
            let resumed = format!("{ask}{}\n{answer}", user("u2", hangar_api::auto_continue::REBOOT));
            std::fs::write(&jsonl, resumed).unwrap();
            let req = super::HistoryRequest { provider: Provider::Claude, jsonl: jsonl.clone(), queue: None, limit: None, tail_window: 1 };
            assert_eq!(super::merged_history(&req).unwrap().last().unwrap().text.as_deref(), Some(expected), "{opener}");
            std::fs::write(&jsonl, format!("{ask}{answer}")).unwrap();
            // Com 1 evento a janela não traz quem abriu o turno.
            for limit in [None, Some(1)] {
                let req = super::HistoryRequest { provider: Provider::Claude, jsonl: jsonl.clone(), queue: None, limit, tail_window: 1 };
                assert_eq!(super::merged_history(&req).unwrap().last().unwrap().text.as_deref(), Some(expected), "{opener} {limit:?}");
            }
            // Ao vivo, lendo tudo e começando já na resposta.
            let mut whole = LineParser::new(Provider::Claude).with_path(&jsonl);
            whole.feed(ask.as_bytes(), 0);
            let mut late = LineParser::new(Provider::Claude).with_path(&jsonl);
            for parser in [&mut whole, &mut late] {
                assert_eq!(parser.feed(answer.as_bytes(), ask.len() as u64)[0].text.as_deref(), Some(expected), "{opener}");
            }
        }
    }

    #[test]
    fn english_attachment_marker_leaves_the_caption() {
        assert_eq!(super::strip_attach("look — 📎 image: /a.png 📎 file: /b.txt"), "look");
        assert_eq!(super::strip_attach("olha — 📎 arquivo: /b.txt"), "olha");
    }

    #[test]
    fn local_row_with_hook_error_is_a_hook_notice_with_its_own_code() {
        let row = serde_json::json!({"id":"a1","text":"Hook falhou — p · postToolUse: exit 127","papel":"assistant","confirmed":true,
            "hook_error":"p · postToolUse: exit 127","notice":"hook_failed"});
        let event = super::entry_event(row.as_object().unwrap());
        assert_eq!(event.kind, hangar_api::chat::ChatKind::Notice);
        assert_eq!(event.text.as_deref(), Some("hook_failed"));
        assert_eq!(event.hook_error.as_deref(), Some("p · postToolUse: exit 127"));
        assert_eq!(event.id, "local-a1");
        let plain = serde_json::json!({"id":"a2","text":"outro aviso","papel":"assistant","confirmed":true});
        assert_eq!(super::entry_event(plain.as_object().unwrap()).kind, hangar_api::chat::ChatKind::AssistantMsg);
    }

    /// O mapa do aviso é só acréscimo: cliente antigo segue vendo o mesmo tipo e o mesmo texto.
    #[test]
    fn local_note_row_keeps_kind_and_text_and_carries_the_map() {
        let row = serde_json::json!({"id":"a1","text":"⚙️ x","papel":"assistant","confirmed":true,"notice_meta":{"key":"note:retry"}});
        let event = super::entry_event(row.as_object().unwrap());
        assert_eq!(event.kind, hangar_api::chat::ChatKind::AssistantMsg);
        assert_eq!(event.text.as_deref(), Some("⚙️ x"));
        assert_eq!(serde_json::to_value(&event).unwrap()["notice_meta"], serde_json::json!({"key":"note:retry"}));
        let plain = serde_json::json!({"id":"a2","text":"saída de /cost","papel":"assistant","confirmed":true});
        let json = serde_json::to_value(super::entry_event(plain.as_object().unwrap())).unwrap();
        assert!(json.get("notice_meta").is_none(), "sem mapa, o campo não sai: {json}");
        // Entrada da pessoa com o campo forjado não vira aviso.
        let user = serde_json::json!({"id":"q1","text":"oi","delivered":false,"notice_meta":{"key":"x"}});
        assert!(super::entry_event(user.as_object().unwrap()).notice_meta.is_none());
    }

    #[test]
    fn a_held_notice_shows_as_the_message_of_who_sent_it() {
        let row = serde_json::json!({"id":"notice-1","text":"[grupo: api] terminei","ts":7.0,"papel":"assistant","confirmed":true,"notice_meta":null});
        let event = super::entry_event(row.as_object().unwrap());
        assert_eq!((&event.kind, event.id.as_str(), event.text.as_deref()), (&hangar_api::chat::ChatKind::UserMsg, "local-notice-1", Some("[grupo: api] terminei")));
        assert!(event.is_held_notice() && !event.reached_agent());
        assert!(event.notice_meta.is_none(), "com o mapa, os apps o desenhariam como linha de aviso, sem quem o mandou");
    }

    /// "Na conversa": a bolha leva a marca; a entrada comum fica como era, sem o campo no JSON.
    #[test]
    fn conversation_row_carries_its_mark_and_plain_rows_do_not() {
        let row = serde_json::json!({"id":"c1","text":"olha isso","delivered":true,"steered":true,"conversation":true});
        let event = super::entry_event(row.as_object().unwrap());
        assert_eq!((event.id.as_str(), event.queued_conversation, event.queued_delivered), ("queued-c1", Some(true), Some(true)));
        let plain = serde_json::json!({"id":"p1","text":"comum","delivered":false});
        let json = serde_json::to_value(super::entry_event(plain.as_object().unwrap())).unwrap();
        assert!(json.get("queued_conversation").is_none(), "sem marca, o campo não sai: {json}");
    }

    /// A "Na conversa" escrita sai do painel; a que não foi escrita espera nele como a da Fila, onde pode ser cancelada.
    #[test]
    fn queue_panel_keeps_conversation_rows_only_while_unwritten() {
        let dir = tempfile::tempdir().unwrap();
        let queue = dir.path().join("q.jsonl");
        let rows = [
            serde_json::json!({"id":"conv","text":"na conversa","ts":10.0,"delivered":true,"steered":true,"conversation":true}),
            serde_json::json!({"id":"adiada","text":"não escrita","ts":10.5,"delivered":false,"conversation":true}),
            serde_json::json!({"id":"fila","text":"na fila","ts":11.0,"delivered":false}),
        ];
        std::fs::write(&queue, rows.iter().map(|r| format!("{r}\n")).collect::<String>()).unwrap();
        let panel = queue_panel_entries(&queue, None, 0.0).unwrap();
        let ids: Vec<&str> = panel.entries.iter().map(|e| e["id"].as_str().unwrap()).collect();
        assert_eq!(ids, vec!["adiada", "fila"]);
        assert!(panel.present.contains("conv"), "segue na projeção: os aparelhos não tiram a bolha dela");
    }

    use super::{chaves_de_commit, merged_history, merged_history_capped, queue_panel_entries, transcript_start_ts, HistoryRequest, Provider, TAIL_WINDOW};

    #[test]
    fn queue_panel_lists_only_waiting_entries_of_the_current_conversation() {
        let dir = tempfile::tempdir().unwrap();
        let (queue, jsonl) = (dir.path().join("q.jsonl"), dir.path().join("t.jsonl"));
        std::fs::write(&jsonl, "{\"type\":\"user\",\"timestamp\":\"2026-10-14T12:00:00Z\",\"message\":{\"content\":\"oi\"}}\n").unwrap();
        // O relógio da fila parte do próprio transcript: a conversa atual começa nele.
        let start = transcript_start_ts(&jsonl);
        assert_eq!(start, 1_791_979_200.0);
        let rows = [
            serde_json::json!({"id":"old","text":"antes do /clear","ts":start - 10.0,"delivered":false}),
            serde_json::json!({"id":"b","text":"segunda","ts":start + 2.0,"delivered":false}),
            serde_json::json!({"id":"a","text":"primeira","ts":start + 1.0,"delivered":false}),
            serde_json::json!({"id":"sent","text":"entregue","ts":start + 3.0,"delivered":true}),
            serde_json::json!({"id":"lost","text":"perdida","ts":start + 4.0,"delivered":false,"desistiu":true}),
            serde_json::json!({"id":"ans","text":"resposta","ts":start + 5.0,"delivered":false,"reserved":true}),
            serde_json::json!({"id":"local","text":"saída","ts":start + 6.0,"delivered":true,"confirmed":true,"papel":"assistant"}),
            serde_json::json!({"id":"blank","text":"  ","ts":start + 7.0,"delivered":false}),
        ];
        std::fs::write(&queue, rows.iter().map(|r| format!("{r}\n")).collect::<String>()).unwrap();
        let panel = queue_panel_entries(&queue, None, start).unwrap();
        let ids: Vec<&str> = panel.entries.iter().map(|e| e["id"].as_str().unwrap()).collect();
        assert_eq!(ids, vec!["b", "a"], "a ordem é a da fila, não a do relógio");
        assert_eq!(panel.entries[0], serde_json::json!({"id":"b","text":"segunda","ts":start + 2.0}));
        assert!(panel.present.contains("sent") && panel.present.contains("old"), "a projeção conta toda linha, não só as do painel");
    }

    #[test]
    fn queue_panel_leaves_out_local_output_even_when_it_looks_waiting() {
        let dir = tempfile::tempdir().unwrap();
        let (queue, jsonl) = (dir.path().join("q.jsonl"), dir.path().join("t.jsonl"));
        let rows = [
            serde_json::json!({"id":"local","text":"saída do comando","ts":5.0,"delivered":false,"papel":"assistant"}),
            serde_json::json!({"id":"a","text":"primeira","ts":6.0,"delivered":false}),
        ];
        std::fs::write(&queue, rows.iter().map(|r| format!("{r}\n")).collect::<String>()).unwrap();
        let panel = queue_panel_entries(&queue, None, transcript_start_ts(&jsonl)).unwrap();
        let ids: Vec<&str> = panel.entries.iter().map(|e| e["id"].as_str().unwrap()).collect();
        assert_eq!(ids, vec!["a"], "a saída local não é mensagem esperando");
    }

    #[test]
    fn queue_panel_of_a_missing_queue_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert!(queue_panel_entries(&dir.path().join("nada.jsonl"), None, transcript_start_ts(&dir.path().join("t.jsonl"))).unwrap().entries.is_empty());
    }

    #[test]
    fn capped_window_stops_before_reading_the_whole_transcript() {
        let dir = tempfile::tempdir().unwrap();
        let jsonl = dir.path().join("s.jsonl");
        let assistant = |id: &str, text: &str| {
            format!(
                "{{\"type\":\"assistant\",\"uuid\":\"{id}\",\"timestamp\":\"2026-01-01T00:00:00Z\",\
                 \"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"text\",\"text\":\"{text}\"}}]}}}}\n"
            )
        };
        // Cauda de ~1 MiB sem evento entre a resposta antiga e o começo do arquivo.
        let filler = "{\"type\":\"progress\",\"pad\":\"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\"}\n".repeat(16_000);
        std::fs::write(&jsonl, format!("{}{filler}", assistant("old", "antiga"))).unwrap();
        let req = HistoryRequest { provider: Provider::Claude, jsonl, queue: None, limit: Some(8), tail_window: 1024 };
        let texts = |evs: Vec<hangar_api::chat::ChatEvent>| evs.into_iter().filter_map(|e| e.text).collect::<Vec<_>>();
        assert_eq!(texts(merged_history(&req).unwrap()), ["antiga"]);
        assert!(texts(merged_history_capped(&req, TAIL_WINDOW).unwrap()).is_empty());
    }

    #[test]
    fn multi_line_entry_merged_with_another_is_absorbed_by_its_block() {
        let dir = tempfile::tempdir().unwrap();
        let (jsonl, queue) = (dir.path().join("t.jsonl"), dir.path().join("q.jsonl"));
        let lines = [
            serde_json::json!({"type":"user","uuid":"u0","timestamp":"2026-01-01T00:00:00Z","message":{"content":"inicio"}}),
            serde_json::json!({"type":"user","uuid":"u1","timestamp":"2026-01-01T00:01:40Z","message":{"content":[
                {"type":"text","text":"linha um\nlinha dois"},{"type":"text","text":"outra entrada"}]}}),
        ];
        std::fs::write(&jsonl, lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
        let commit = 1_767_225_700.0;
        let rows = [
            serde_json::json!({"id":"e1","text":"linha um\nlinha dois","ts":commit - 5.0,"delivered":true}),
            serde_json::json!({"id":"e2","text":"outra entrada","ts":commit - 4.0,"delivered":true}),
        ];
        std::fs::write(&queue, rows.iter().map(|r| format!("{r}\n")).collect::<String>()).unwrap();
        let req = HistoryRequest { provider: Provider::Claude, jsonl, queue: Some(queue), limit: None, tail_window: TAIL_WINDOW };
        let got: Vec<(String, Option<String>)> = merged_history(&req).unwrap().into_iter().map(|e| (e.id, e.text)).collect();
        assert_eq!(got, [("u0".to_string(), Some("inicio".to_string())),
            ("u1".to_string(), Some("linha um\nlinha dois\noutra entrada".to_string()))], "nenhuma bolha da fila repetida");
    }

    #[test]
    fn typed_slash_command_matches_its_transcript_form() {
        let skill = "<command-message>acme:deploy</command-message>\n<command-name>/acme:deploy</command-name>";
        assert!(chaves_de_commit(skill).contains(&"/acme:deploy".to_string()));
        let with_args = "<command-name>/btw</command-name>\n<command-args>qual a cor do céu</command-args>";
        assert!(chaves_de_commit(with_args).contains(&"/btw qual a cor do céu".to_string()));
        let quoting = "veja como fica <command-name>/compact</command-name> no transcript";
        assert!(!chaves_de_commit(quoting).contains(&"/compact".to_string()));
        let multiline = "<command-name>/x</command-name>\n<command-args>a\nb</command-args>";
        let keys = chaves_de_commit(multiline);
        assert!(keys.contains(&"/x a\nb".to_string()) && !keys.contains(&"b".to_string()));
    }

    #[test]
    fn incremental_tail_does_not_reparse_already_read_suffix_and_matches_full_parse() {
        let dir = tempfile::tempdir().unwrap();
        let jsonl = dir.path().join("big.jsonl");
        let mut content = String::new();
        let mut total_lines = 0usize;
        for i in 0..40 {
            // Cada bloco tem uma mensagem + 20 linhas de filler sem evento para forçar várias expansões de janela.
            let line = format!(
                "{{\"type\":\"user\",\"uuid\":\"u{i}\",\"timestamp\":\"2026-01-01T00:{m:02}:{s:02}Z\",\
                 \"message\":{{\"role\":\"user\",\"content\":\"msg {i}\"}}}}\n",
                m = i / 60,
                s = i % 60
            );
            content.push_str(&line);
            total_lines += 1;
            for _ in 0..20 {
                content.push_str("{\"type\":\"progress\",\"pad\":\"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\"}\n");
                total_lines += 1;
            }
        }
        // Linha sem timestamp no fim para provar herança de `prev_ts` entre blocos.
        content.push_str("{\"type\":\"assistant\",\"uuid\":\"a_nots\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"sem ts\"}]}}\n");
        total_lines += 1;
        std::fs::write(&jsonl, &content).unwrap();

        let small_req = HistoryRequest { provider: Provider::Claude, jsonl: jsonl.clone(), queue: None, limit: Some(30), tail_window: 512 };
        let full_req = HistoryRequest { provider: Provider::Claude, jsonl, queue: None, limit: Some(30), tail_window: u64::MAX };

        super::TEST_PARSED_LINES.with(|c| c.set(0));
        let got = merged_history(&small_req).unwrap();
        let parsed_small = super::TEST_PARSED_LINES.with(|c| c.get());
        let expected = merged_history(&full_req).unwrap();

        assert_eq!(got, expected, "leitura incremental em blocos deve devolver exatamente os mesmos eventos");
        assert!(parsed_small <= total_lines, "não deve reparsear linhas já lidas: {parsed_small} > {total_lines}");
    }

    use super::ChatEvent;

    fn stamped(mut line: serde_json::Value, second: usize) -> String {
        line["timestamp"] = serde_json::json!(format!("2026-01-01T{:02}:{:02}:{:02}.5Z", second / 3600, second / 60 % 60, second % 60));
        line.to_string() + "\n"
    }
    fn said(role: &str, id: &str, text: &str) -> serde_json::Value {
        serde_json::json!({"type":role,"uuid":id,"entrypoint":"cli","message":{"id":id,"role":role,"content":[{"type":"text","text":text}]}})
    }
    fn called(id: &str, name: &str) -> serde_json::Value {
        serde_json::json!({"type":"assistant","uuid":id,"entrypoint":"cli","message":{"id":id,"role":"assistant",
            "content":[{"type":"tool_use","id":format!("t-{id}"),"name":name,"input":{"file_path":"/a","content":"x".repeat(200)}}]}})
    }
    fn answered(id: &str, text: &str) -> serde_json::Value {
        serde_json::json!({"type":"user","uuid":format!("r-{id}"),"entrypoint":"cli","message":{"role":"user",
            "content":[{"type":"tool_result","tool_use_id":format!("t-{id}"),"content":text}]}})
    }

    #[test]
    fn the_resume_line_is_the_last_event_unless_a_rewritten_line_comes_after_it() {
        let dir = tempfile::tempdir().unwrap();
        let jsonl = dir.path().join("resume_line.jsonl");
        let req = HistoryRequest { provider: Provider::Claude, jsonl: jsonl.clone(), queue: None, limit: Some(400), tail_window: TAIL_WINDOW };
        let read = |text: &str| {
            std::fs::write(&jsonl, text).unwrap();
            let (events, at) = super::merged_history_resumable(&req).unwrap();
            (events.into_iter().map(|event| event.id).collect::<Vec<_>>(), at)
        };
        assert_eq!(super::merged_history_resumable(&req).unwrap(), (Vec::new(), None), "transcript que ainda não existe");
        let first = stamped(said("user", "u1", "pedido"), 0);
        let (_, only) = read(&first);
        assert_eq!(only, Some(0));

        let mut text = first.clone() + &stamped(said("assistant", "a1", "resposta"), 400);
        let answer = first.len() as u64;
        let (shown, at) = read(&text);
        assert_eq!((shown.len(), at), (2, Some(answer)));
        // Linha que não vira evento e linha ainda em gravação não mudam a retomada.
        let (_, at) = read(&format!("{text}{}{{\"type\":\"user\"", stamped(serde_json::json!({"type":"progress"}), 401)));
        assert_eq!(at, Some(answer));

        text += &stamped(said("user", "copia", "pedido"), 0);
        assert_eq!(read(&text), (shown, None), "a cópia não aparece e segura a retomada");
        let next = text.len() as u64;
        text += &stamped(said("user", "u2", "outro pedido"), 500);
        assert_eq!(read(&text).1, Some(next), "com evento novo depois dela, volta a valer");
    }

    fn page_of(events: &[ChatEvent], before: &str, summary: bool, limit: usize, trusted: usize) -> Option<Vec<ChatEvent>> {
        use crate::work_summary::{page_before, summarized_page};
        if summary { summarized_page(events, before, Some(limit), trusted) } else { page_before(events, before, Some(limit), trusted) }
    }

    /// Lê a página pelo fim e confere com a do histórico inteiro `all`.
    fn checked_page(req: &HistoryRequest, all: &[ChatEvent], before: &str, summary: bool, limit: usize) -> Vec<ChatEvent> {
        let page = super::read_page(req, Some(limit), |events, trusted| page_of(&events, before, summary, limit, trusted)).unwrap();
        assert_eq!(page, page_of(all, before, summary, limit, 0), "antes de {before}, resumo {summary}");
        page.expect("o cursor está na conversa")
    }

    fn whole(jsonl: std::path::PathBuf) -> (HistoryRequest, Vec<ChatEvent>) {
        let req = HistoryRequest { provider: Provider::Claude, jsonl, queue: None, limit: None, tail_window: 2048 };
        let all = super::merged_history_with_notices(&req).unwrap();
        (req, all)
    }

    #[test]
    fn older_pages_match_the_whole_history_without_rereading_it() {
        let dir = tempfile::tempdir().unwrap();
        let jsonl = dir.path().join("long.jsonl");
        let (mut lines, mut copies): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
        for turn in 0..1000 {
            lines.push(stamped(said("user", &format!("u{turn}"), &format!("pedido {turn}")), lines.len()));
            if turn < 100 { copies.push(stamped(said("user", &format!("copia{turn}"), &format!("pedido {turn}")), lines.len() - 1)); }
            let id = |call: usize| format!("c{turn}-{call}");
            for call in 0..turn % 13 {
                lines.push(stamped(called(&id(call), ["Read", "Bash", "Agent", "Edit", "ToolSearch"][(turn + call) % 5]), lines.len()));
                if call % 2 == 1 {
                    // O resultado da anterior chega depois da chamada seguinte.
                    for done in [call, call - 1] { lines.push(stamped(answered(&id(done), "ok"), lines.len())); }
                }
            }
            if turn % 50 == 49 {
                lines.push(stamped(said("assistant", &format!("atrasada{turn}"), "hora antiga"), lines.len() - 300));
                let notice = "<task-notification>\n<task-id>b1</task-id>\n<status>completed</status>\n<summary>fim</summary>\n</task-notification>";
                lines.push(stamped(said("user", &format!("aviso{turn}"), notice), lines.len()));
            }
            lines.push(stamped(said("assistant", &format!("a{turn}"), &format!("resposta {turn}")), lines.len()));
            lines.push(stamped(serde_json::json!({"type":"system","subtype":"turn_duration","uuid":format!("d{turn}"),"entrypoint":"cli"}), lines.len()));
            // O `--resume` regravou o começo da conversa aqui, com a hora de antes.
            if turn == 980 { lines.append(&mut copies); }
        }
        std::fs::write(&jsonl, lines.concat()).unwrap();
        let (req, all) = whole(jsonl);
        assert!(!all.iter().any(|event| event.id.starts_with("copia") || event.id.starts_with("atrasada")));

        // Do fim da conversa, e perto do começo até acabar.
        for (summary, start) in [(false, all.len() - 30), (true, all.len() - 30), (false, 45), (true, 45)] {
            let mut before = all[start].id.clone();
            for number in 0..20 {
                super::TEST_PARSED_LINES.with(|c| c.set(0));
                let page = checked_page(&req, &all, &before, summary, 30);
                let read = super::TEST_PARSED_LINES.with(|c| c.get());
                assert!(start == 45 || number > 0 || read < lines.len() / 2, "a primeira página leu {read} de {} linhas", lines.len());
                let Some(first) = page.first() else { break };
                before.clone_from(&first.id);
            }
            assert_eq!(before == all[0].id, start == 45, "parou em {before}");
        }
        assert!(super::read_page(&req, Some(30), |events, trusted| page_of(&events, "sumiu", false, 30, trusted)).unwrap().is_none());
    }

    #[test]
    fn a_page_that_depends_on_an_earlier_turn_start_waits_for_it() {
        let dir = tempfile::tempdir().unwrap();
        let retry = serde_json::json!({"type":"system","subtype":"api_error","uuid":"falha","entrypoint":"cli","retryAttempt":1,"maxRetries":10,
            "error":{"formatted":"529"}});
        // O pedido do dono fica longe, antes de mais de 4 MiB do mesmo turno: a filha que fala no meio não o tira dele.
        let mut lines = vec![said("user", "dono", "como está?"), called("grande", "Bash"), answered("grande", &"x".repeat(4_500_000)),
            retry, called("b", "Bash"), said("user", "filha", "[de: filha] [filha] PRONTO"), called("c", "Bash"),
            said("assistant", "resposta", "Nada mesclado.\n\n[coord-update]")];
        for i in 0..12 {
            lines.push(said("user", &format!("u{i}"), "segue"));
            lines.push(said("assistant", &format!("a{i}"), "certo"));
        }
        let jsonl = dir.path().join("turn.jsonl");
        std::fs::write(&jsonl, lines.into_iter().enumerate().map(|(second, line)| stamped(line, second)).collect::<String>()).unwrap();
        let (req, all) = whole(jsonl);
        assert!(all.iter().any(|event| event.id == "retry:falha"));
        assert_eq!(all.iter().find(|event| event.id == "resposta").unwrap().text.as_deref(), Some("Nada mesclado."));
        for event in all.iter().skip(1) {
            for summary in [false, true] { checked_page(&req, &all, &event.id, summary, 2); }
        }
    }

    #[test]
    fn a_growing_window_does_not_reread_what_it_already_has() {
        let dir = tempfile::tempdir().unwrap();
        let jsonl = dir.path().join("headless.jsonl");
        // Sem terminal não há `turn_duration`, e a saída grande deixa o começo do turno fora de alcance.
        let mut lines = vec![said("user", "u", "começa"), called("grande", "Bash"), answered("grande", &"x".repeat(4_500_000))];
        for i in 0..600 {
            lines.push(called(&format!("c{i}"), "Bash"));
            lines.push(answered(&format!("c{i}"), "ok"));
            if i % 5 == 4 { lines.push(said("assistant", &format!("a{i}"), &format!("resposta {i}"))); }
        }
        for _ in 0..20 { lines.push(serde_json::json!({"type":"progress","uuid":"p"})); }
        let count = lines.len();
        // Cada hora se repete em três linhas seguidas, como nos blocos de uma mesma resposta.
        let text: String = lines.into_iter().enumerate().map(|(at, mut line)| { line["entrypoint"] = "sdk-cli".into(); stamped(line, at / 3) }).collect();
        std::fs::write(&jsonl, text).unwrap();
        let (req, all) = whole(jsonl);
        // O fim sem nenhum evento não chega a `page`: não haveria posição confiável.
        let mut asked = Vec::new();
        super::read_page(&HistoryRequest { tail_window: 64, ..req.clone() }, Some(1), |events, trusted| { asked.push((events.len(), trusted)); (events.len() > 5).then_some(()) }).unwrap();
        assert!(!asked.is_empty() && asked.iter().all(|(len, trusted)| trusted <= len), "{asked:?}");
        for at in [all.len() - 20, all.len() / 2, 40] {
            for summary in [false, true] {
                super::TEST_PARSED_LINES.with(|c| c.set(0));
                checked_page(&req, &all, &all[at].id, summary, 30);
                let read = super::TEST_PARSED_LINES.with(|c| c.get());
                assert!(read <= count, "antes do item {at}, resumo {summary}: leu {read} de {count} linhas");
            }
        }
    }

    #[test]
    fn the_newest_unread_time_is_found_across_blocks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        let time = r#""timestamp":"2026-01-01T00:00:09.250Z""#;
        let newest = |end: usize| super::UnreadTimes::read(&path, end as u64).unwrap().newest_before(end as u64).unwrap();
        for split in 0..=time.len() {
            // A hora cai na emenda dos blocos em cada posição.
            let pad = "x".repeat(super::BACK_BLOCK as usize + 64 - split);
            let text = format!(r#"{pad}{time},"timestamp":"2026-01-01T00:00:01Z","fim":1"#);
            std::fs::write(&path, &text).unwrap();
            assert_eq!(newest(text.len()), crate::ts_of_iso("2026-01-01T00:00:09.250Z").unwrap(), "{split}");
            // Perguntada depois para um trecho menor, com a hora ainda dentro ou já cortada.
            let times = super::UnreadTimes::read(&path, text.len() as u64).unwrap();
            assert_eq!(times.newest_before((pad.len() + time.len()) as u64).unwrap(), crate::ts_of_iso("2026-01-01T00:00:09.250Z").unwrap(), "{split}");
            assert_eq!(times.newest_before((pad.len() + time.len() - 1) as u64).unwrap(), f64::INFINITY, "{split}");
        }
        assert_eq!(newest(100), f64::INFINITY);
        // Hora de outro fuso, maior só como texto.
        let text = r#"{"timestamp":"2026-01-01T20:00:00+09:00"}{"timestamp":"2026-01-01T12:00:00Z"}"#;
        std::fs::write(&path, text).unwrap();
        assert_eq!(newest(text.len()), crate::ts_of_iso("2026-01-01T12:00:00Z").unwrap());
    }

    #[test]
    fn a_rewritten_prompt_does_not_say_who_opened_the_turn() {
        let dir = tempfile::tempdir().unwrap();
        let jsonl = dir.path().join("turn.jsonl");
        // A cópia do pedido do dono, com a hora de antes, cai no turno que a filha abriu.
        let mut lines = vec![(0, said("user", "dono", "como está?")), (1, said("assistant", "a", "Está indo.")),
            (200, said("user", "filha", "[de: filha] [filha] PRONTO")), (0, said("user", "copia", "como está?")),
            (201, called("b", "Bash")), (202, said("assistant", "resposta", "Nada mesclado.\n\n[coord-update]"))];
        for i in 0..12 { lines.push((203 + i, said("user", &format!("u{i}"), "segue"))); }
        std::fs::write(&jsonl, lines.into_iter().map(|(second, line)| stamped(line, second)).collect::<String>()).unwrap();
        let (mut req, all) = whole(jsonl);
        assert_eq!(all.iter().find(|event| event.id == "resposta").unwrap().text.as_deref(), Some("[coord-update]\nNada mesclado."));
        // Cada tamanho começa a janela numa linha diferente.
        for tail_window in (100..4000).step_by(50) {
            req.tail_window = tail_window;
            for event in &all { checked_page(&req, &all, &event.id, false, 1); }
        }
    }

    #[test]
    fn incremental_tail_handles_claude_resume_rewrite_and_notices_across_chunk_boundary() {
        let dir = tempfile::tempdir().unwrap();
        let jsonl = dir.path().join("resume.jsonl");
        let mut content = String::new();
        // Turno 1 com primeira falha de hook.
        content.push_str("{\"type\":\"user\",\"entrypoint\":\"cli\",\"uuid\":\"u1\",\"timestamp\":\"2026-01-01T00:00:01Z\",\"message\":{\"role\":\"user\",\"content\":\"inicio\"}}\n");
        content.push_str("{\"type\":\"attachment\",\"entrypoint\":\"cli\",\"uuid\":\"h1\",\"timestamp\":\"2026-01-01T00:00:02Z\",\"attachment\":{\"type\":\"hook_non_blocking_error\",\"hookName\":\"lint\",\"stderr\":\"falhou 1\",\"exitCode\":1}}\n");
        content.push_str("{\"type\":\"system\",\"entrypoint\":\"cli\",\"subtype\":\"turn_duration\",\"uuid\":\"td1\",\"timestamp\":\"2026-01-01T00:00:03Z\"}\n");
        // Filler para forçar separação em múltiplos blocos.
        for _ in 0..30 {
            content.push_str("{\"type\":\"progress\",\"pad\":\"yyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyy\"}\n");
        }
        // Turno 2 com segunda falha do mesmo hook + reescrita do `--resume` de `u1`.
        content.push_str("{\"type\":\"user\",\"entrypoint\":\"cli\",\"uuid\":\"u2\",\"timestamp\":\"2026-01-01T00:01:00Z\",\"message\":{\"role\":\"user\",\"content\":\"meio\"}}\n");
        content.push_str("{\"type\":\"attachment\",\"entrypoint\":\"cli\",\"uuid\":\"h2\",\"timestamp\":\"2026-01-01T00:01:01Z\",\"attachment\":{\"type\":\"hook_non_blocking_error\",\"hookName\":\"lint\",\"stderr\":\"falhou 2\",\"exitCode\":1}}\n");
        // Reescrita com timestamp antigo (deve ser filtrada pelo RewriteFilter mesmo cruzando blocos).
        content.push_str("{\"type\":\"user\",\"entrypoint\":\"cli\",\"uuid\":\"u1_rewritten\",\"timestamp\":\"2026-01-01T00:00:01Z\",\"message\":{\"role\":\"user\",\"content\":\"inicio\"}}\n");
        content.push_str("{\"type\":\"assistant\",\"entrypoint\":\"cli\",\"uuid\":\"a2\",\"timestamp\":\"2026-01-01T00:01:05Z\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"fim\"}]}}\n");
        std::fs::write(&jsonl, &content).unwrap();

        let small_req = HistoryRequest { provider: Provider::Claude, jsonl: jsonl.clone(), queue: None, limit: Some(10), tail_window: 300 };
        let full_req = HistoryRequest { provider: Provider::Claude, jsonl, queue: None, limit: Some(10), tail_window: u64::MAX };

        let got = super::merged_history_with_notices(&small_req).unwrap();
        let expected = super::merged_history_with_notices(&full_req).unwrap();
        assert_eq!(got, expected);
        assert!(!got.iter().any(|e| e.id == "u1_rewritten"), "linha regravada pelo --resume deve sumir");
        assert!(got.iter().any(|e| e.hook_error.as_deref().is_some_and(|s| s.contains("2 vezes"))), "contagem de falhas de hook preservada entre blocos");
    }

    #[test]
    fn incremental_tail_preserves_pi_hook_context_across_chunk_boundary() {
        let dir = tempfile::tempdir().unwrap();
        let jsonl = dir.path().join("pi.jsonl");
        let lines = [
            serde_json::json!({"type":"message","id":"m1","timestamp":"2026-01-01T00:00:01Z","message":{"role":"user","content":[{"type":"text","text":"primeira"}]}}),
            serde_json::json!({"type":"message","id":"m2","timestamp":"2026-01-01T00:00:02Z","message":{"role":"user","content":[{"type":"text","text":"ctx\nsegunda"}]}}),
            serde_json::json!({"type":"custom_message","id":"c2","parentId":"m2","customType":"claude-hook-context","content":"ctx","timestamp":"2026-01-01T00:00:02Z"}),
            serde_json::json!({"type":"message","id":"m3","timestamp":"2026-01-01T00:00:03Z","message":{"role":"assistant","content":[{"type":"text","text":"resposta"}]}}),
        ];
        std::fs::write(&jsonl, lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
        let expected = merged_history(&HistoryRequest { provider: Provider::Pi, jsonl: jsonl.clone(), queue: None, limit: Some(10), tail_window: u64::MAX }).unwrap();
        // Testa vários tamanhos de janela para cruzar exatamente entre `m2` e `c2`.
        for window in [60u64, 100, 150, 200, 250, 300] {
            let got = merged_history(&HistoryRequest { provider: Provider::Pi, jsonl: jsonl.clone(), queue: None, limit: Some(10), tail_window: window }).unwrap();
            assert_eq!(got, expected, "window={window}");
        }
    }

    #[test]
    fn incremental_tail_keeps_expanding_when_resume_rewrite_reduces_count_below_limit() {
        let dir = tempfile::tempdir().unwrap();
        let jsonl = dir.path().join("resume_expand.jsonl");
        let mut content = String::new();
        // 4 mensagens antigas antes de um bloco de filler.
        for i in 0..4 {
            content.push_str(&format!(
                "{{\"type\":\"user\",\"uuid\":\"old{i}\",\"timestamp\":\"2026-01-01T00:00:0{i}Z\",\"message\":{{\"role\":\"user\",\"content\":\"antiga {i}\"}}}}\n"
            ));
        }
        for _ in 0..20 {
            content.push_str("{\"type\":\"progress\",\"pad\":\"zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz\"}\n");
        }
        // Mensagem recente + 3 reescritas com timestamp antigo (passam no filtro isolado do bloco final,
        // mas são descartadas quando o bloco anterior entra).
        content.push_str("{\"type\":\"user\",\"uuid\":\"mid\",\"timestamp\":\"2026-01-01T00:05:00Z\",\"message\":{\"role\":\"user\",\"content\":\"meio\"}}\n");
        for _ in 0..10 {
            content.push_str("{\"type\":\"progress\",\"pad\":\"wwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwww\"}\n");
        }
        for i in 0..3 {
            content.push_str(&format!(
                "{{\"type\":\"user\",\"uuid\":\"dup{i}\",\"timestamp\":\"2026-01-01T00:00:0{i}Z\",\"message\":{{\"role\":\"user\",\"content\":\"antiga {i}\"}}}}\n"
            ));
        }
        content.push_str("{\"type\":\"assistant\",\"uuid\":\"fin\",\"timestamp\":\"2026-01-01T00:06:00Z\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"final\"}]}}\n");
        std::fs::write(&jsonl, &content).unwrap();

        let got = merged_history(&HistoryRequest { provider: Provider::Claude, jsonl: jsonl.clone(), queue: None, limit: Some(5), tail_window: 300 }).unwrap();
        let expected = merged_history(&HistoryRequest { provider: Provider::Claude, jsonl, queue: None, limit: Some(5), tail_window: u64::MAX }).unwrap();
        assert_eq!(got.len(), 5, "não deve parar com menos que limit após descartar reescritas");
        assert_eq!(got, expected);
    }

    #[test]
    fn seed_start_ignores_quoted_marker_literals_in_tool_results() {
        let dir = tempfile::tempdir().unwrap();
        let jsonl = dir.path().join("agy_quote.jsonl");
        let real_planner = "{\"step_index\":1,\"type\":\"PLANNER_RESPONSE\",\"status\":\"DONE\",\"tool_calls\":[{\"name\":\"run_command\",\"args\":{\"CommandLine\":\"echo 1\"}}]}\n";
        let fake_mention = "{\"step_index\":2,\"type\":\"GENERIC\",\"status\":\"DONE\",\"content\":\"encontrei \\\"PLANNER_RESPONSE\\\" no codigo\"}\n";
        let after = "{\"step_index\":3,\"type\":\"GENERIC\",\"status\":\"DONE\",\"content\":\"fim\"}\n";
        std::fs::write(&jsonl, format!("{real_planner}{fake_mention}{after}")).unwrap();
        let before = (real_planner.len() + fake_mention.len()) as u64;
        assert_eq!(super::agy_seed_start(&jsonl, before), 0, "deve ignorar o literal citado em GENERIC e achar o PLANNER_RESPONSE real");
    }
}
