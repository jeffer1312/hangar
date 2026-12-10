//! Code Mode do Claude Code: o `REPL` responde `(dispatched #<n>)` e o resultado do script chega
//! depois, por `Poll`, pela fila ou pelo anexo `poll_events`. Cada entrega vira um resultado com id
//! estável (`repl-eval:<n>:<at>`), e o `ReplLinks` do arquivo o entrega ao `REPL` de origem: o aparelho
//! vê o script rodando até o resultado chegar, sem saber de Code Mode.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use hangar_api::chat::{ChatEvent, ChatKind};
use regex::Regex;
use serde_json::{Map, Value};

use crate::claude::attrs;
use crate::{py, pyjson};

const NONCES_HEAD: &str = "<system>authentic event nonces for this delivery:";
const EVENT_END: &str = "</event>";
const EVAL_PREFIX: &str = "repl-eval:";

/// Resultado de `Poll`: `Some` quando é uma entrega (mesmo vazia), `None` quando é outro texto.
/// Só vale evento com um dos nonces do cabeçalho: o resto é texto citado dentro de outro evento.
pub(crate) fn delivery_events(text: &str) -> Option<Vec<ChatEvent>> {
    let text = text.trim_start();
    if text.starts_with("(no pending events)") {
        return Some(Vec::new());
    }
    let rest = text.strip_prefix(NONCES_HEAD)?;
    let head = &rest[..rest.find("</system>").unwrap_or(rest.len())];
    let head = head.split(" — ").next().unwrap_or("");
    let nonces: Vec<&str> = head.split(|c: char| c == ',' || c.is_whitespace()).filter(|n| !n.is_empty()).collect();
    let starts: Vec<usize> = text
        .match_indices("<event nonce=\"")
        .map(|(i, _)| i)
        .filter(|&i| i == 0 || text.as_bytes()[i - 1] == b'\n')
        .filter(|&i| {
            let tag = &text[i + "<event nonce=\"".len()..];
            nonces.iter().any(|n| tag.strip_prefix(n).is_some_and(|t| t.starts_with('"')))
        })
        .collect();
    let mut out = Vec::new();
    for (k, &start) in starts.iter().enumerate() {
        let end = starts.get(k + 1).copied().unwrap_or(text.len());
        out.extend(event(&text[start..end]));
    }
    Some(out)
}

/// Texto da fila ou envelope do anexo `poll_events` com um evento do Code Mode (`repl-…`).
pub(crate) fn is_queued_event(text: &str) -> bool {
    let text = text.trim_start();
    text.starts_with("<event ") && text.find('>').is_some_and(|close| attrs(&text[..close]).get("kind").is_some_and(|k| k.starts_with("repl-")))
}

/// O evento de `is_queued_event`: um só, do começo ao último `</event>`.
pub(crate) fn queued_event(text: &str) -> Option<ChatEvent> {
    event(text.trim())
}

/// O `Poll` só espera: o resultado que ele traz aparece no script, nunca como chamada própria.
pub(crate) fn is_poll_call(item: &Map<String, Value>) -> bool {
    item.get("name").and_then(Value::as_str) == Some("Poll")
}

/// Chamada feita dentro do script: o `content` vem vazio e o resultado real fica no `toolUseResult`.
pub(crate) fn virtual_result(obj: &Map<String, Value>) -> Option<String> {
    if obj.get("isVirtual") != Some(&Value::Bool(true)) {
        return None;
    }
    match obj.get("toolUseResult")? {
        Value::String(s) => Some(s.clone()),
        Value::Object(m) if let Some(text) = m.get("file").and_then(|f| f.get("content")).and_then(Value::as_str) => Some(text.to_owned()),
        Value::Object(m) if let Some(path) = m.get("filePath").and_then(Value::as_str) => Some(path.to_owned()),
        Value::Object(m) if m.contains_key("stdout") || m.contains_key("stderr") => Some(
            ["stdout", "stderr"]
                .iter()
                .filter_map(|k| m.get(*k).and_then(Value::as_str))
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        Value::Object(m) if let Some(files) = m.get("filenames").and_then(Value::as_array) =>
            Some(files.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n")),
        // Agent: o relatório em blocos e o id do subagente, como a CLI escreve quando a chamada não vem de um script.
        Value::Object(m) if let Some(blocks) = m.get("content").and_then(Value::as_array) => {
            let mut parts: Vec<String> = blocks.iter().filter_map(|b| b.get("text").and_then(Value::as_str)).map(str::to_owned).collect();
            if let Some(id) = m.get("agentId").and_then(Value::as_str).filter(|id| !id.is_empty()) {
                parts.push(format!("agentId: {id}"));
            }
            (!parts.is_empty()).then(|| parts.join("\n"))
        }
        Value::Object(m) if let Some(text) = ["content", "result"].iter().find_map(|k| m.get(*k).and_then(Value::as_str)) =>
            Some(text.to_owned()),
        _ => None,
    }
}

fn event(raw: &str) -> Option<ChatEvent> {
    let close = raw.find('>')?;
    let found = attrs(&raw[..close]);
    let attr = |key: &str| found.get(key).copied();
    // `late`: o harness avisando o modelo que as chamadas deixadas rodando acabaram.
    if attr("kind") != Some("repl-eval") || attr("status") == Some("late") {
        return None;
    }
    let (n, at) = (attr("eval")?, attr("at")?);
    let body = raw[close + 1..].trim_end();
    let body = body.strip_suffix(EVENT_END).unwrap_or(body).trim();
    let (text, failed) = body_text(body);
    Some(ChatEvent {
        kind: ChatKind::ToolResult,
        id: format!("{EVAL_PREFIX}{n}:{at}"),
        tool_use_id: Some(format!("{EVAL_PREFIX}{n}")),
        result: Some(text),
        is_error: Some(failed),
        ts: crate::ts_of_iso(at),
        ..ChatEvent::default()
    })
}

/// `<log>` primeiro, depois `<result>` ou `<error>` até o fim: o que vem dentro pode citar as mesmas marcas.
fn body_text(body: &str) -> (String, bool) {
    let mut rest = body;
    let mut parts = Vec::new();
    while let Some(after) = rest.strip_prefix("<log>") {
        let Some(end) = after.find("</log>") else { break };
        parts.push(after[..end].to_string());
        rest = after[end + "</log>".len()..].trim_start();
    }
    let mut failed = false;
    let last = if rest == "<result/>" {
        ""
    } else if let Some(inner) = rest.strip_prefix("<result>").and_then(|r| r.strip_suffix("</result>")) {
        inner
    } else if let Some(inner) = rest.strip_prefix("<error>").and_then(|r| r.strip_suffix("</error>")) {
        failed = true;
        inner
    } else {
        rest
    };
    if !last.is_empty() {
        parts.push(last.to_string());
    }
    (parts.join("\n"), failed)
}

/// Pedaço lido por vez ao procurar, para trás, o `REPL` que o leitor não viu.
const BLOCK: u64 = 1 << 20;
/// Janela local para busca reversa rápida (256 KiB) na primeira consulta antes de indexar o arquivo inteiro.
const LOCAL_DISPATCH_WINDOW: u64 = 256 * 1024;
const DISPATCH_INDEX_MAX_FILES: usize = 128;
const DISPATCH_TAIL_LEN: usize = 64;
const DISPATCH_MARKER: &[u8] = b"(dispatched #";
/// Entregas lembradas para descartar a repetição: o `Poll`, a fila e o anexo trazem a mesma em sequência.
const DELIVERED_MAX: usize = 256;

#[derive(Clone)]
struct DispatchScan {
    to: u64,
    tail: Vec<u8>,
    entries: HashMap<String, Vec<(u64, String)>>,
}

struct DispatchEntry {
    scan: Arc<DispatchScan>,
    touched: u64,
}

static DISPATCH_TICK: AtomicU64 = AtomicU64::new(1);
static DISPATCH_INDEX: LazyLock<Mutex<HashMap<PathBuf, DispatchEntry>>> = LazyLock::new(Default::default);

static DISPATCHED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A\(dispatched #(\d+)\)\z").expect("regex"));

/// Por arquivo: qual `REPL` despachou cada número, as últimas entregas e os números que a busca no arquivo
/// não achou (até outro despacho do mesmo número).
#[derive(Default)]
pub struct ReplLinks {
    calls: HashMap<String, String>,
    delivered: VecDeque<String>,
    missing: HashSet<String>,
}

impl ReplLinks {
    /// `(dispatched #n)` não é resultado: some e só anota o `REPL`. A entrega vai para o `REPL` com o id dele;
    /// repetida ou sem `REPL` conhecido, some. `path`/`at`: onde procurar o despacho anterior ao leitor.
    pub fn apply(&mut self, evs: &mut Vec<ChatEvent>, path: Option<&Path>, at: u64) {
        evs.retain_mut(|ev| {
            if ev.kind != ChatKind::ToolResult {
                return true;
            }
            if let Some(n) = dispatched(ev.result.as_deref()) {
                if let Some(call) = &ev.tool_use_id {
                    self.missing.remove(n);
                    self.calls.insert(n.to_owned(), call.clone());
                }
                return false;
            }
            let Some(n) = ev.tool_use_id.as_deref().and_then(|id| id.strip_prefix(EVAL_PREFIX)).map(str::to_owned) else { return true };
            if self.delivered.contains(&ev.id) {
                return false;
            }
            if self.delivered.len() == DELIVERED_MAX {
                self.delivered.pop_front();
            }
            self.delivered.push_back(ev.id.clone());
            let Some(call) = self.call_of(&n, path, at) else { return false };
            ev.tool_use_id = Some(call);
            true
        });
    }

    fn call_of(&mut self, n: &str, path: Option<&Path>, at: u64) -> Option<String> {
        if let Some(call) = self.calls.get(n) {
            return Some(call.clone());
        }
        if self.missing.contains(n) {
            return None;
        }
        match path.and_then(|p| find_dispatch(p, at, n)) {
            Some(call) => Some(self.calls.entry(n.to_owned()).or_insert(call).clone()),
            None => {
                self.missing.insert(n.to_owned());
                None
            }
        }
    }
}

fn dispatched(result: Option<&str>) -> Option<&str> {
    DISPATCHED.captures(result?.trim()).and_then(|c| c.get(1)).map(|m| m.as_str())
}

/// Procura `(dispatched #n)"` nos últimos `max_bytes` antes de `at`.
/// Retorna `Some(call)` se achou, ou `None` (com `reached_start = true` quando chegou ao byte 0).
fn find_dispatch_local(path: &Path, at: u64, n: &str, max_bytes: u64) -> Option<(Option<String>, bool)> {
    let mut file = std::fs::File::open(path).ok()?;
    let needle = format!("(dispatched #{n})\"");
    let floor = at.saturating_sub(max_bytes);
    let mut to = at;
    let mut carry = Vec::new();
    while to > floor {
        let from = to.saturating_sub(BLOCK).max(floor);
        file.seek(SeekFrom::Start(from)).ok()?;
        let mut buf = Vec::new();
        (&mut file).take(to - from).read_to_end(&mut buf).ok()?;
        buf.append(&mut carry);
        let mut end = buf.len();
        while let Some(hit) = memchr::memmem::rfind(&buf[..end], needle.as_bytes()) {
            let start = buf[..hit].iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
            let stop = buf[hit..].iter().position(|&b| b == b'\n').map_or(buf.len(), |i| hit + i);
            if start > 0 || from == 0 {
                let line = String::from_utf8_lossy(&buf[start..stop]);
                if let Some(Value::Object(obj)) = pyjson::loads_lossless(py::strip(&line)) {
                    let found = crate::claude::parse_obj(&obj, |_| None)
                        .into_iter()
                        .find(|ev| ev.kind == ChatKind::ToolResult && dispatched(ev.result.as_deref()) == Some(n));
                    if let Some(call) = found.and_then(|ev| ev.tool_use_id) {
                        return Some((Some(call), from == 0));
                    }
                }
            }
            end = hit;
        }
        buf.truncate(buf.iter().position(|&b| b == b'\n').unwrap_or(buf.len()));
        carry = buf;
        to = from;
    }
    Some((None, floor == 0))
}

fn tail_matches(file: &mut std::fs::File, scan: &DispatchScan, len: u64) -> std::io::Result<bool> {
    if scan.to > len {
        return Ok(false);
    }
    let mut tail = Vec::with_capacity(scan.tail.len());
    file.seek(SeekFrom::Start(scan.to - scan.tail.len() as u64))?;
    file.take(scan.tail.len() as u64).read_to_end(&mut tail)?;
    Ok(tail == scan.tail)
}

fn lookup_dispatch(scan: &DispatchScan, n: &str, at: u64) -> Option<String> {
    let list = scan.entries.get(n)?;
    let idx = list.partition_point(|(off, _)| *off < at);
    idx.checked_sub(1).map(|i| list[i].1.clone())
}

/// Atualiza o índice incremental de `(dispatched #N)` de `[0, to)` em uma única passagem com `memmem`.
/// Evita que múltiplos `repl-eval:` em arquivos de centenas de MB façam varreduras O(N × tamanho).
fn scan_dispatches(path: &Path, cached: Option<Arc<DispatchScan>>, to: u64) -> std::io::Result<Arc<DispatchScan>> {
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let target = to.min(len);
    if let Some(ref existing) = cached
        && existing.to >= target
        && tail_matches(&mut file, existing, len)?
    {
        return Ok(Arc::clone(existing));
    }
    let mut scan = match cached {
        Some(existing) if tail_matches(&mut file, &existing, len)? => (*existing).clone(),
        _ => DispatchScan { to: 0, tail: Vec::new(), entries: HashMap::new() },
    };
    if scan.to >= target {
        return Ok(Arc::new(scan));
    }
    file.seek(SeekFrom::Start(scan.to))?;
    let cap = (target - scan.to).clamp(8 * 1024, 256 * 1024) as usize;
    let mut rd = BufReader::with_capacity(cap, file);
    let finder = memchr::memmem::Finder::new(DISPATCH_MARKER);
    let (mut at, mut raw) = (scan.to, Vec::new());
    while at < target {
        raw.clear();
        let n = rd.read_until(b'\n', &mut raw)?;
        if n == 0 || raw.last() != Some(&b'\n') {
            break;
        }
        if finder.find(&raw).is_some() {
            let line = String::from_utf8_lossy(&raw);
            if let Some(Value::Object(obj)) = pyjson::loads_lossless(py::strip(&line)) {
                for ev in crate::claude::parse_obj(&obj, |_| None) {
                    if ev.kind == ChatKind::ToolResult
                        && let Some(num) = dispatched(ev.result.as_deref())
                        && let Some(call) = ev.tool_use_id
                    {
                        scan.entries.entry(num.to_owned()).or_default().push((at, call));
                    }
                }
            }
        }
        at += n as u64;
        let keep = n.min(DISPATCH_TAIL_LEN);
        scan.tail.clear();
        scan.tail.extend_from_slice(&raw[raw.len() - keep..]);
    }
    scan.to = at;
    Ok(Arc::new(scan))
}

/// O último `REPL` que despachou `n` antes de `at`: usa o índice incremental já quente quando disponível
/// (O(log K), sem reler o disco), senão tenta a janela local (256 KiB) antes de indexar o arquivo uma vez.
fn find_dispatch(path: &Path, at: u64, n: &str) -> Option<String> {
    if at == 0 {
        return None;
    }
    let cached = DISPATCH_INDEX.lock().ok().and_then(|mut map| {
        let entry = map.get_mut(path)?;
        entry.touched = DISPATCH_TICK.fetch_add(1, Ordering::Relaxed);
        Some(Arc::clone(&entry.scan))
    });
    let needs_extend = cached.as_ref().is_none_or(|existing| existing.to < at);
    if needs_extend
        && let Some((found, reached_start)) = find_dispatch_local(path, at, n, LOCAL_DISPATCH_WINDOW)
        && (found.is_some() || reached_start)
    {
        return found;
    }
    let scan = scan_dispatches(path, cached.clone(), at).ok()?;
    let result = lookup_dispatch(&scan, n, at);
    let updated = cached.as_ref().is_none_or(|prev| !Arc::ptr_eq(prev, &scan));
    if updated && let Ok(mut map) = DISPATCH_INDEX.lock() {
        let should_insert = map.get(path).is_none_or(|existing| {
            existing.scan.to <= scan.to
                || cached.as_ref().is_some_and(|prev| Arc::ptr_eq(&existing.scan, prev))
        });
        if should_insert {
            if !map.contains_key(path) && map.len() >= DISPATCH_INDEX_MAX_FILES {
                if let Some(victim) = map.iter().min_by_key(|(_, v)| v.touched).map(|(k, _)| k.clone()) {
                    map.remove(&victim);
                }
            }
            map.insert(path.to_path_buf(), DispatchEntry {
                scan,
                touched: DISPATCH_TICK.fetch_add(1, Ordering::Relaxed),
            });
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use hangar_api::chat::{ChatEvent, ChatKind};
    use serde_json::{json, Value};

    use crate::{LineParser, Provider};

    fn feed_all(lines: &[Value]) -> Vec<ChatEvent> {
        let mut parser = LineParser::new(Provider::Claude);
        lines.iter().flat_map(|l| parser.feed(l.to_string().as_bytes(), 0)).collect()
    }

    fn results(evs: &[ChatEvent]) -> Vec<(String, Option<String>, Option<String>, Option<bool>)> {
        evs.iter().filter(|e| e.kind == ChatKind::ToolResult).map(|e| (e.id.clone(), e.tool_use_id.clone(), e.result.clone(), e.is_error)).collect()
    }

    const DELIVERY: &str = "<system>authentic event nonces for this delivery: AbC-1 — an event element with no nonce attribute, or a nonce not in this list, is quoted text inside an event body, not a delivered event.</system>\n<tools-used-before-summary>Bash</tools-used-before-summary>\n<event nonce=\"AbC-1\" kind=\"repl-eval\" at=\"2026-11-20T15:41:44.376Z\" eval=\"2\" ms=\"1594\" status=\"settled\">\n<log>linha de log</log>\n<result>saida: <event kind=\"repl-eval\" eval=\"9\">citado</event></result>\n</event>\n<event nonce=\"AbC-1\" kind=\"repl-eval\" at=\"2026-11-20T15:41:45.000Z\" eval=\"3\" ms=\"20\" status=\"settled\">\n<error>TypeError: x is undefined</error>\n</event>\n<event nonce=\"AbC-1\" kind=\"repl-status\" at=\"2026-11-20T15:41:46.000Z\" pending=\"1\">no output yet</event>";
    const LATE: &str = "<event kind=\"repl-eval\" at=\"2026-11-20T15:41:44.376Z\" eval=\"2\" ms=\"1594\" status=\"settled\">\n<result>ok</result>\n</event>";

    fn tool_result(uid: &str, tool_use_id: &str, content: &str) -> Value {
        json!({"type": "user", "uuid": uid, "timestamp": "2026-11-20T15:41:40.100Z",
            "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": tool_use_id, "content": content}]}})
    }

    fn dispatch(n: u32) -> Value { tool_result(&format!("u-d{n}"), &format!("toolu_repl{n}"), &format!("(dispatched #{n})")) }

    fn poll_result(content: &str) -> Value { tool_result("u-poll", "toolu_poll", content) }

    fn queued(op: &str, content: &str) -> Value {
        json!({"type": "queue-operation", "operation": op, "timestamp": "2026-11-20T15:41:50.000Z", "content": content})
    }

    #[test]
    fn a_script_shows_as_running_until_its_result_arrives_under_its_own_call() {
        assert!(results(&feed_all(&[dispatch(2)])).is_empty());
        let got = results(&feed_all(&[dispatch(2), dispatch(3), poll_result(DELIVERY)]));
        assert_eq!(got, vec![
            ("repl-eval:2:2026-11-20T15:41:44.376Z".into(), Some("toolu_repl2".into()),
                Some("linha de log\nsaida: <event kind=\"repl-eval\" eval=\"9\">citado</event>".into()), Some(false)),
            ("repl-eval:3:2026-11-20T15:41:45.000Z".into(), Some("toolu_repl3".into()),
                Some("TypeError: x is undefined".into()), Some(true)),
        ]);
    }

    #[test]
    fn the_script_result_carries_the_moment_it_finished() {
        let evs = feed_all(&[dispatch(2), dispatch(3), poll_result(DELIVERY)]);
        assert_eq!(evs[0].ts, crate::ts_of_iso("2026-11-20T15:41:44.376Z"));
    }

    #[test]
    fn a_late_delivery_from_the_queue_completes_the_script_and_is_never_a_user_bubble() {
        for op in ["enqueue", "remove", "dequeue"] {
            let evs = feed_all(&[dispatch(2), queued(op, LATE)]);
            assert!(evs.iter().all(|e| e.kind != ChatKind::UserMsg), "{op}");
            let want = if op == "remove" {
                vec![("repl-eval:2:2026-11-20T15:41:44.376Z".to_string(), Some("toolu_repl2".to_string()), Some("ok".to_string()), Some(false))]
            } else { vec![] };
            assert_eq!(results(&evs), want, "{op}");
        }
    }

    #[test]
    fn the_same_delivery_by_poll_queue_and_attachment_shows_once() {
        let env = "<event nonce=\"Zz9\" kind=\"repl-eval\" at=\"2026-11-20T15:41:44.376Z\" eval=\"2\" ms=\"1594\" status=\"settled\">\n<result>ok</result>\n</event>";
        let attachment = json!({"type": "attachment", "uuid": "a1", "timestamp": "2026-11-20T15:41:50.000Z",
            "attachment": {"type": "poll_events", "envelopes": [env], "kinds": ["repl-eval"]}});
        let evs = feed_all(&[dispatch(2), attachment, queued("remove", LATE), poll_result(DELIVERY)]);
        let ids: Vec<_> = results(&evs).into_iter().map(|r| r.0).collect();
        assert_eq!(ids, vec!["repl-eval:2:2026-11-20T15:41:44.376Z"]);
    }

    #[test]
    fn the_late_output_notice_of_a_finished_script_stays_out_and_an_empty_result_keeps_the_logs() {
        let first = "<event kind=\"repl-eval\" at=\"2026-11-20T15:47:55.731Z\" eval=\"2\" ms=\"10\" status=\"settled\">\n<log>aviso</log>\n<result/>\n</event>";
        let late = "<event kind=\"repl-eval\" at=\"2026-11-20T15:47:55.929Z\" eval=\"2\" status=\"late\">\n<log>[late output from eval #2 (settled earlier) — delivered below.]</log>\n</event>";
        let got = results(&feed_all(&[dispatch(2), queued("remove", first), queued("remove", late)]));
        assert_eq!(got, vec![("repl-eval:2:2026-11-20T15:47:55.731Z".into(), Some("toolu_repl2".into()), Some("aviso".into()), Some(false))]);
    }

    #[test]
    fn a_delivery_whose_script_is_unknown_is_left_out() {
        assert!(results(&feed_all(&[poll_result(DELIVERY), queued("remove", LATE)])).is_empty());
    }

    #[test]
    fn a_reader_started_after_the_dispatch_finds_it_earlier_in_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        let head = format!("{}\n{}\n", dispatch(2), json!({"type": "user", "uuid": "x", "message": {"role": "user", "content": "outro turno"}}));
        std::fs::write(&path, &head).unwrap();
        let mut parser = LineParser::new(Provider::Claude).with_path(&path);
        let evs = parser.feed(queued("remove", LATE).to_string().as_bytes(), head.len() as u64);
        assert_eq!(results(&evs).into_iter().map(|r| r.1).collect::<Vec<_>>(), vec![Some("toolu_repl2".to_string())]);
    }

    #[test]
    fn a_dispatch_far_back_in_a_big_file_is_still_found() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        // Prints em base64 enchem o arquivo: o despacho fica mais de 8 MiB antes da entrega.
        let filler = format!("{}\n", json!({"type": "user", "uuid": "f", "message": {"role": "user", "content": "x".repeat(1 << 20)}}));
        let head = format!("{}\n{}", dispatch(2), filler.repeat(9));
        std::fs::write(&path, &head).unwrap();
        let mut parser = LineParser::new(Provider::Claude).with_path(&path);
        let evs = parser.feed(queued("remove", LATE).to_string().as_bytes(), head.len() as u64);
        assert_eq!(results(&evs).into_iter().map(|r| r.1).collect::<Vec<_>>(), vec![Some("toolu_repl2".to_string())]);
    }

    #[test]
    fn a_seeded_reader_knows_the_dispatch_of_the_turn() {
        let mut parser = LineParser::new(Provider::Claude);
        parser.seed(dispatch(2).to_string().as_bytes(), 0);
        let evs = parser.feed(poll_result(DELIVERY).to_string().as_bytes(), 1);
        assert_eq!(results(&evs).into_iter().map(|r| r.1).collect::<Vec<_>>(), vec![Some("toolu_repl2".to_string())]);
    }

    #[test]
    fn the_poll_call_and_an_empty_poll_leave_nothing_on_screen() {
        let call = feed_all(&[json!({"type": "assistant", "uuid": "a2", "timestamp": "2026-11-20T15:41:40.000Z",
            "message": {"role": "assistant", "content": [
                {"type": "tool_use", "id": "toolu_poll", "name": "Poll", "input": {}, "caller": {"type": "direct"}},
                {"type": "tool_use", "id": "toolu_repl", "name": "REPL", "input": {"code": "1", "description": "d"}}]}})]);
        assert_eq!(call.iter().map(|e| e.tool_name.as_deref()).collect::<Vec<_>>(), vec![Some("REPL")]);
        assert!(feed_all(&[poll_result("(no pending events)")]).is_empty());
        let status_only = "<system>authentic event nonces for this delivery: Q1 — x</system>\n<event nonce=\"Q1\" kind=\"repl-status\" at=\"2026-11-20T15:41:46.000Z\" pending=\"1\">no output yet</event>";
        assert!(feed_all(&[poll_result(status_only)]).is_empty());
    }

    #[test]
    fn a_call_made_inside_a_script_shows_its_real_result() {
        let inner = |tur: Value| feed_all(&[json!({"type": "user", "uuid": "u-in", "timestamp": "2026-11-20T15:41:44.377Z",
            "isVirtual": true, "turnCompanion": true, "toolUseResult": tur,
            "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "repl_abc", "content": "", "is_error": false}]}})]);
        let page = r#"{"hangar_page":{"id":"p1","title":"T"}}"#;
        assert_eq!(inner(Value::from(page))[0].result.as_deref(), Some(page));
        assert_eq!(inner(json!({"stdout": "saida", "stderr": "", "interrupted": false}))[0].result.as_deref(), Some("saida"));
        assert_eq!(inner(json!({"stdout": "a", "stderr": "b"}))[0].result.as_deref(), Some("a\nb"));
        let read = json!({"type": "text", "file": {"filePath": "/a.rs", "content": "fn main() {}", "numLines": 1}});
        assert_eq!(inner(read)[0].result.as_deref(), Some("fn main() {}"));
        let edit = json!({"type": "update", "filePath": "/a.rs", "structuredPatch": []});
        assert_eq!(inner(edit)[0].result.as_deref(), Some("/a.rs"));
    }

    #[test]
    fn a_normal_empty_result_stays_empty() {
        let evs = feed_all(&[json!({"type": "user", "uuid": "u-n", "timestamp": "2026-11-20T15:41:44.377Z",
            "toolUseResult": {"stdout": "nao usar"},
            "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_x", "content": ""}]}})]);
        assert_eq!(evs[0].result.as_deref(), Some(""));
    }

    #[test]
    fn the_history_reads_a_delivery_that_came_only_by_the_poll_events_attachment() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        let env = "<event nonce=\"Zz9\" kind=\"repl-eval\" at=\"2026-11-20T15:41:44.376Z\" eval=\"2\" ms=\"1594\" status=\"settled\">\n<result>ok</result>\n</event>";
        // Como a CLI grava o anexo: o leitor do histórico decide pelo começo e pelo fim da linha crua.
        let attachment = format!(r#"{{"parentUuid":"u-d2","isSidechain":false,"attachment":{{"type":"poll_events","envelopes":[{}],"kinds":["repl-eval"]}},"type":"attachment","uuid":"a1","timestamp":"2026-11-20T15:41:50.000Z"}}"#,
            serde_json::to_string(env).unwrap());
        std::fs::write(&path, format!("{}\n{attachment}\n", dispatch(2))).unwrap();
        let req = crate::HistoryRequest { provider: Provider::Claude, jsonl: path, queue: None, limit: None, tail_window: crate::TAIL_WINDOW };
        let got: Vec<_> = crate::merged_history(&req).unwrap().into_iter().filter(|e| e.kind == ChatKind::ToolResult)
            .map(|e| (e.tool_use_id, e.result)).collect();
        assert_eq!(got, vec![(Some("toolu_repl2".to_string()), Some("ok".to_string()))]);
    }

    #[test]
    fn a_delivery_written_as_a_queued_command_or_a_user_message_is_never_a_user_bubble() {
        let attachment = json!({"type": "attachment", "uuid": "a1", "timestamp": "2026-11-20T15:41:50.000Z",
            "attachment": {"type": "queued_command", "prompt": [{"type": "text", "text": LATE}]}});
        let message = json!({"type": "user", "uuid": "u-q", "timestamp": "2026-11-20T15:41:51.000Z",
            "message": {"role": "user", "content": LATE}});
        for line in [attachment, message] {
            let evs = feed_all(&[dispatch(2), line.clone()]);
            assert!(evs.iter().all(|e| e.kind != ChatKind::UserMsg), "{line}");
            assert_eq!(results(&evs).into_iter().map(|r| (r.1, r.2)).collect::<Vec<_>>(),
                vec![(Some("toolu_repl2".to_string()), Some("ok".to_string()))], "{line}");
        }
    }

    #[test]
    fn a_poll_with_arguments_is_hidden_too() {
        let call = feed_all(&[json!({"type": "assistant", "uuid": "a3", "timestamp": "2026-11-20T15:41:40.000Z",
            "message": {"role": "assistant", "content": [{"type": "tool_use", "id": "toolu_poll", "name": "Poll", "input": {"timeout": 30}}]}})]);
        assert!(call.is_empty());
    }

    #[test]
    fn a_search_made_inside_a_script_shows_the_files_not_the_raw_json() {
        let evs = feed_all(&[json!({"type": "user", "uuid": "u-g", "timestamp": "2026-11-20T15:41:44.377Z",
            "isVirtual": true, "toolUseResult": {"mode": "files_with_matches", "filenames": ["a.rs", "b.rs"], "numFiles": 2},
            "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "repl_g", "content": ""}]}})]);
        assert_eq!(evs[0].result.as_deref(), Some("a.rs\nb.rs"));
    }

    #[test]
    fn an_agent_called_inside_a_script_shows_its_report_and_its_id() {
        let evs = feed_all(&[json!({"type": "user", "uuid": "u-a", "timestamp": "2026-11-27T16:35:42.739Z",
            "isVirtual": true, "toolUseResult": {"status": "completed", "agentId": "aa4752a94f4767aad",
                "content": [{"type": "text", "text": "Relatório da tarefa"}]},
            "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_cc_f2d6", "content": ""}]}})]);
        assert_eq!(evs[0].result.as_deref(), Some("Relatório da tarefa\nagentId: aa4752a94f4767aad"));
    }

    #[test]
    fn a_result_of_blocks_without_text_stays_without_result() {
        let evs = feed_all(&[json!({"type": "user", "uuid": "u-b", "timestamp": "2026-11-27T16:35:42.739Z",
            "isVirtual": true, "toolUseResult": {"content": [{"type": "image"}]},
            "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_cc_img", "content": ""}]}})]);
        assert_eq!(evs[0].result.as_deref(), Some(""));
    }

    #[test]
    fn the_history_shows_a_script_result_once_under_its_call() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        let lines = [
            json!({"type": "assistant", "uuid": "a1", "timestamp": "2026-11-20T15:41:40.000Z",
                "message": {"role": "assistant", "content": [{"type": "tool_use", "id": "toolu_repl2", "name": "REPL", "input": {"code": "1"}}]}}),
            dispatch(2), dispatch(3),
            queued("remove", LATE),
            poll_result(DELIVERY),
        ];
        std::fs::write(&path, lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
        let req = crate::HistoryRequest { provider: Provider::Claude, jsonl: path, queue: None, limit: None, tail_window: crate::TAIL_WINDOW };
        let got: Vec<_> = crate::merged_history(&req).unwrap().into_iter().filter(|e| e.kind == ChatKind::ToolResult)
            .map(|e| (e.id, e.tool_use_id)).collect();
        assert_eq!(got, vec![
            ("repl-eval:2:2026-11-20T15:41:44.376Z".to_string(), Some("toolu_repl2".to_string())),
            ("repl-eval:3:2026-11-20T15:41:45.000Z".to_string(), Some("toolu_repl3".to_string())),
        ]);
    }

    #[test]
    fn find_dispatch_uses_incremental_index_beyond_local_window_and_invalidates_on_rewrite() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("big-repl.jsonl");
        let d2 = format!("{}\n", dispatch(2));
        let pad_line = format!("{{\"type\":\"api-request-blob\",\"pad\":\"{}\"}}\n", "x".repeat(4096));
        let mut body = d2.clone();
        // Mais que `LOCAL_DISPATCH_WINDOW` (256 KiB) para acionar o índice incremental.
        for _ in 0..80 {
            body.push_str(&pad_line);
        }
        let at1 = body.len() as u64;
        std::fs::write(&path, &body).unwrap();
        assert_eq!(super::find_dispatch(&path, at1, "2").as_deref(), Some("toolu_repl2"));
        assert_eq!(super::find_dispatch(&path, at1, "99"), None);

        // Acréscimo de novo despacho do mesmo número após `at1`: respeita `off < at`.
        let d2_new = format!("{}\n", tool_result("u-d2-new", "toolu_repl2_v2", "(dispatched #2)"));
        body.push_str(&d2_new);
        let at2 = body.len() as u64;
        std::fs::write(&path, &body).unwrap();
        assert_eq!(super::find_dispatch(&path, at1, "2").as_deref(), Some("toolu_repl2"));
        assert_eq!(super::find_dispatch(&path, at2, "2").as_deref(), Some("toolu_repl2_v2"));

        // Reescrita com outro conteúdo e arquivo MENOR invalida e substitui o índice guardado.
        let mut rewritten = format!("{}\n", tool_result("u-d2-rw", "toolu_repl2_rw", "(dispatched #2)"));
        for _ in 0..68 {
            rewritten.push_str(&pad_line);
        }
        let at_rw = rewritten.len() as u64;
        assert!(at_rw < at1);
        std::fs::write(&path, &rewritten).unwrap();
        assert_eq!(super::find_dispatch(&path, at_rw, "2").as_deref(), Some("toolu_repl2_rw"));
        assert_eq!(super::find_dispatch(&path, at_rw, "2").as_deref(), Some("toolu_repl2_rw"));
    }
}
