// crates/hangar-server/src/transcript/claude.rs
//! Porte de `parse_obj`, `RewriteFilter` e `silent_attachment_timestamp` (backend/app/transcript.py).
//! Campo com tipo errado, que no Python levanta exceção e derruba a leitura, aqui conta como ausente.

use std::collections::HashMap;
use std::sync::LazyLock;

use hangar_api::chat::{ChatEvent, ChatKind, PatchHunk};
use regex::Regex;
use serde_json::{Map, Value};

use super::py::{self, lstrip, py_re, strip};
use super::{event, finish, pyjson};

// transcript.py:40-45
static IMAGE_SOURCE: LazyLock<Regex> = LazyLock::new(|| py_re(r"\A\[Image(?:\]|: [^\]]*\])\z"));
static IMAGE_MARKER: LazyLock<Regex> = LazyLock::new(|| py_re(r"\[Image #\d+\]\s*"));
static INTERRUPTED: LazyLock<Regex> = LazyLock::new(|| py_re(r"\A\[Request interrupted by user[^\]]*\]\z"));
// transcript.py:76, 89, 95, 102-103
static META_BLOCK: LazyLock<Regex> = LazyLock::new(|| py_re(r"(?s)<system-reminder>.*?</system-reminder>"));
static TASK_NOTIF: LazyLock<Regex> = LazyLock::new(|| py_re(r"<task-id>([^<]+)</task-id>"));
// Parada pelo usuário: o Claude Code avisa só com as descrições dos agentes, sem task-id.
static STOPPED_ONE: LazyLock<Regex> = LazyLock::new(|| py_re(r#"(?s)\ABackground agent "(.*)" was stopped by the user\.\z"#));
static STOPPED_MANY: LazyLock<Regex> = LazyLock::new(|| py_re(r#"(?s)\A\d+ background agents were stopped by the user: "(.*)"\.\z"#));

pub(crate) fn is_interrupt_marker(text: &str) -> bool { INTERRUPTED.is_match(strip(text)) }

/// `_stopped_agents` (transcript.py): um fim de tarefa por descrição parada.
fn stopped_agents(text: &str, id: &str, at: Option<f64>) -> Option<Vec<ChatEvent>> {
    let text = strip(text);
    let names: Vec<&str> = if let Some(m) = STOPPED_ONE.captures(text) {
        vec![m.get(1)?.as_str()]
    } else {
        STOPPED_MANY.captures(text)?.get(1)?.as_str().split("\", \"").collect()
    };
    Some(names.into_iter().enumerate().map(|(k, name)| ChatEvent {
        tool_use_id: Some(format!("task:stopped:{name}")),
        result: Some("task-notification".into()),
        ts: at,
        ..event(ChatKind::ToolResult, format!("{id}:{k}"))
    }).collect())
}
static AGENT_MSG: LazyLock<Regex> =
    LazyLock::new(|| py_re(r#"(?s)\A<agent-message from="([^"]+)"[^>]*>(.*)</agent-message>\z"#));
static TEAMMATE_START: LazyLock<Regex> =
    LazyLock::new(|| py_re(r"\A(?:Another Claude session sent a message:\s*)?<teammate-message\b"));
static TEAMMATE_BLOCK: LazyLock<Regex> =
    LazyLock::new(|| py_re(r"(?s)<teammate-message\b([^>]*)>\n?(.*?)\n?</teammate-message>"));
// transcript.py:163-166
static PEER_WRAP: LazyLock<Regex> = LazyLock::new(|| {
    py_re(r"(?s)\A<cross-session-message\b([^>]*)>\n?(.*?)\n?</cross-session-message>\z")
});
static PEER_ATTR: LazyLock<Regex> = LazyLock::new(|| py_re(r#"([\w-]+)="([^"]*)""#));
static SOCK_PID: LazyLock<Regex> = LazyLock::new(|| py_re(r"/(\d+)\.sock"));
static PEER_PREFIX: LazyLock<Regex> = LazyLock::new(|| py_re(r"\A\[(de|grupo|painel):\s*[^\]]+\]"));
// transcript.py:263
static ORIGINAL_PROMPT: LazyLock<Regex> = LazyLock::new(|| {
    py_re(r"(?s)UserPromptSubmit operation blocked by hook:\s*(.*?)\s*Original prompt: (.+)$")
});
// transcript.py:375-378
static ATTACHMENT_HEAD: LazyLock<Regex> = LazyLock::new(|| {
    py_re(r#"\A\{"parentUuid":(?:null|"[^"\\]*"),"isSidechain":(?:true|false),"attachment":\{"type":"([^"\\]*)""#)
});
const ATTACHMENT_TAIL: &str = r#"},"type":"attachment","uuid":""#;
static ATTACHMENT_TAIL_RE: LazyLock<Regex> =
    LazyLock::new(|| py_re(r#"\A\},"type":"attachment","uuid":"[^"\\]*","timestamp":"([^"\\]*)""#));
// transcript.py:57-72
const COMMAND_META_PREFIXES: [&str; 12] = [
    "<command-name>", "<command-message>", "<command-args>", "<local-command-caveat>",
    "<local-command-stdout>", "<local-command-stderr>", "<bash-input>", "<bash-stdout>", "<bash-stderr>",
    "Base directory for this skill:", "<task-notification>", "<system-reminder>",
];

pub(crate) const WINDOW_S: f64 = 60.0;

/// `RewriteFilter` (transcript.py:315): descarta o que o `claude --resume` regravou.
#[derive(Default)]
pub struct RewriteFilter {
    max: f64,
    recent: HashMap<(String, String), f64>,
    /// Hora e marca da última linha, quando ela é das que o filtro compara e passou.
    last_kept: Option<(f64, u64)>,
}

fn mark_of(fp: &(String, String)) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    fp.hash(&mut hasher);
    hasher.finish()
}

impl RewriteFilter {
    pub fn keep(&mut self, obj: &Map<String, Value>) -> bool {
        self.last_kept = None;
        if !matches!(obj.get("type").and_then(Value::as_str), Some("user" | "assistant")) {
            return true;
        }
        let Some(t) = obj.get("timestamp").and_then(Value::as_str) else { return true };
        let Some(ts) = py::iso_timestamp(&t.replace('Z', "+00:00")) else { return true };
        if ts < self.max - WINDOW_S {
            return false;
        }
        let content = obj.get("message").and_then(Value::as_object).and_then(|m| m.get("content"));
        // ensure_ascii=True no lugar do False do Python: a igualdade entre duas linhas é a mesma, e o
        // surrogate solto que derruba o md5 do Python aqui passa.
        let fp = (t.to_string(), py::md5_hex(&pyjson::dumps(content.unwrap_or(&Value::Null), true)));
        if self.recent.contains_key(&fp) {
            return false;
        }
        self.last_kept = Some((ts, mark_of(&fp)));
        self.recent.insert(fp, ts);
        if ts > self.max {
            self.max = ts;
            if self.recent.len() > 256 {
                self.recent.retain(|_, v| *v >= ts - WINDOW_S);
            }
        }
        true
    }

    pub(crate) fn max_ts(&self) -> f64 {
        self.max
    }

    pub(crate) fn last_kept(&self) -> Option<(f64, u64)> {
        self.last_kept
    }

    pub(crate) fn recent_marks(&self) -> impl Iterator<Item = u64> + '_ {
        self.recent.keys().map(mark_of)
    }

    /// Estado para continuar o filtro noutra leitura do mesmo arquivo (o índice lê aos pedaços).
    pub fn to_state(&self) -> String {
        let recent: Vec<(&str, &str, f64)> = self.recent.iter().map(|((t, h), ts)| (t.as_str(), h.as_str(), *ts)).collect();
        serde_json::json!({"max": self.max, "recent": recent}).to_string()
    }

    pub fn from_state(state: &str) -> Option<Self> {
        #[derive(serde::Deserialize)]
        struct Saved { max: f64, recent: Vec<(String, String, f64)> }
        let saved: Saved = serde_json::from_str(state).ok()?;
        Some(Self { max: saved.max, recent: saved.recent.into_iter().map(|(t, h, ts)| ((t, h), ts)).collect(), last_kept: None })
    }
}

/// `silent_attachment_timestamp` (transcript.py:381): relógio de um anexo que nunca vira bolha,
/// lido sem json. A falha de hook só vira nota quem pediu as notas (`notices`).
pub(crate) fn silent_attachment_timestamp(line: &str, notices: bool) -> Option<&str> {
    if !line.ends_with("}\n") {
        return None;
    }
    let head = ATTACHMENT_HEAD.captures(line)?;
    if matches!(&head[1], "queued_command" | "hook_additional_context" | "poll_events") || (notices && &head[1] == "hook_non_blocking_error") {
        return None;
    }
    let i = line.rfind(ATTACHMENT_TAIL)?;
    Some(ATTACHMENT_TAIL_RE.captures(&line[i..])?.get(1)?.as_str())
}

/// Pula sem parsear JSON linhas do Claude cujo `"type"` de topo nunca gera evento nem entra em
/// `RewriteFilter`/`NoticeFold` (ex.: `api-request-blob`, `data-flow-records`, `file-history-snapshot`).
/// Retorna `Some(maybe_timestamp)` quando a linha pode ser ignorada com segurança, sem ler `"timestamp"` aninhado.
pub(crate) fn silent_line_timestamp(line: &str, notices: bool) -> Option<Option<&str>> {
    if let Some(ts) = silent_attachment_timestamp(line, notices) {
        return Some(Some(ts));
    }
    if !line.ends_with("}\n") {
        return None;
    }
    let rest = line.strip_prefix("{\"type\":\"")?;
    let end = rest.find('"')?;
    let etype = &rest[..end];
    match etype {
        // Tipos sem `"timestamp"` na raiz (muitos com blobs de vários MB ou `"timestamp"` aninhado em `snapshot`):
        // pula em O(1) sem varrer o corpo da linha.
        "api-request-blob"
        | "data-flow-records"
        | "file-history-snapshot"
        | "last-prompt"
        | "ai-title"
        | "custom-title"
        | "agent-name"
        | "mode"
        | "permission-mode"
        | "repl-mode"
        | "session-owner"
        | "atis-latch"
        | "bridge-session"
        | "cost-state"
        | "tools-used"
        | "api-request-route"
        | "derived-from"
        | "data-flow-incomplete" => Some(None),
        // Tipos com `"timestamp"` no prefixo raiz: só lê antes de qualquer objeto/array aninhado.
        // Quando não encontra no prefixo, retorna `None` para cair no parsing JSON completo.
        "api-request" | "api-request-shape" | "file-history-delta" => {
            let after_type = &rest[end + 1..];
            let prefix_limit = after_type.floor_char_boundary(
                after_type.find(['{', '[']).unwrap_or(after_type.len()).min(384),
            );
            let head = &after_type[..prefix_limit];
            let ts = head.find("\"timestamp\":\"").and_then(|pos| {
                let after = &head[pos + "\"timestamp\":\"".len()..];
                let close = after.find('"')?;
                let candidate = &after[..close];
                (!candidate.contains('\\')).then_some(candidate)
            });
            ts.map(Some)
        }
        _ => None,
    }
}

/// `parse_obj` (transcript.py:397), já com o `scrub_surrogates` do `ChatEvent`.
pub(crate) fn parse_obj(obj: &Map<String, Value>, resolve: PeerResolver) -> Vec<ChatEvent> {
    let mut out = parse_raw(obj, resolve);
    out.iter_mut().for_each(finish);
    for ev in out.iter_mut().filter(|ev| ev.kind == ChatKind::UserMsg && ev.ts.is_none()) { ev.line_ts = ts(obj); }
    out
}

fn parse_raw(obj: &Map<String, Value>, resolve: PeerResolver) -> Vec<ChatEvent> {
    let etype = obj.get("type").and_then(Value::as_str);
    let uid = obj.get("uuid").and_then(Value::as_str).unwrap_or("");
    match etype {
        Some("system") => return system(obj, resolve),
        Some("queue-operation") => return queue_operation(obj, resolve),
        Some("attachment") => return attachment(obj, uid),
        _ => {}
    }
    let Some(msg) = obj.get("message").and_then(Value::as_object) else { return Vec::new() };
    let content = msg.get("content");
    match (etype, content) {
        (Some("user"), _) => user(obj, uid, content, resolve),
        (Some("assistant"), Some(Value::Array(items))) => assistant(obj, msg, uid, items),
        // O snapshot transferido conserva respostas em texto puro, aceitas pelo parser original.
        (Some("assistant"), Some(Value::String(text))) if !strip(text).is_empty() =>
            assistant(obj, msg, uid, &[serde_json::json!({"type":"text", "text":text})]),
        _ => Vec::new(),
    }
}

/// O tamanho da compactação automática está na linha `compact_boundary`; o aviso nasce da linha do resumo, que vem depois.
#[derive(Default)]
pub(crate) struct CompactSize(Option<u64>);

impl CompactSize {
    pub(crate) fn apply(&mut self, obj: &Map<String, Value>, events: &mut [ChatEvent]) {
        if obj.get("subtype").and_then(Value::as_str) == Some("compact_boundary") {
            self.0 = obj.get("compactMetadata").filter(|meta| meta["trigger"] == "auto").and_then(|meta| meta["preTokens"].as_u64());
        } else if obj.get("isCompactSummary") == Some(&Value::Bool(true)) {
            let tokens = self.0.take();
            if let Some(event) = events.iter_mut().find(|event| event.text.as_deref() == Some("compacted")) { event.compacted_tokens = tokens; }
        }
    }
}

/// Avisos da CLI que o terminal mostra e o transcript grava, como no Claude sem terminal.
/// Só linhas `"entrypoint":"cli"`: as do sem terminal (`sdk-cli`) já viram nota pelo ator.
#[derive(Clone, Default)]
pub(crate) struct NoticeFold {
    /// Já viu um começo ou fim de turno, ou leu do começo do arquivo: lido a partir do meio, a 2ª falha viraria
    /// uma "primeira" com outro id. Não volta a falso.
    synced: bool,
    /// Turno em curso: a mensagem da fila (`queued_command`) no meio dele é injetada no turno, não abre outro.
    turn_open: bool,
    /// Falhas do arquivo por `hookName`: a primeira vira nota, as outras só somam nela. Por nome: o `stderr`
    /// muda a cada chamada.
    hooks: std::collections::BTreeMap<String, HookFails>,
    /// As falhas de antes desta leitura já foram contadas (ou ela começou no byte 0): sem isso a repetição
    /// viraria uma "primeira" com outro id.
    hooks_known: bool,
    /// Semeadura preguiçosa de `[0, to)`: só varre o arquivo se aparecer um `hook_non_blocking_error` na janela lida.
    pending_seed: Option<(std::path::PathBuf, u64)>,
    /// Falhas recebidas enquanto a semeadura adiada falhou por I/O transitório; processadas assim que ela concluir.
    deferred_failures: Vec<DeferredHookFailure>,
    /// Maior tentativa do grupo aberto pela `retryAttempt == 1`.
    retries: Option<u64>,
    /// Antes da sincronia passou por uma falha da API, ou pela resposta que pode ter vindo depois de uma: sem nota.
    skipped_retry: bool,
}

#[derive(Clone)]
struct DeferredHookFailure {
    uid: String,
    name: String,
    detail: String,
    command: Option<String>,
    at: Option<f64>,
    emit: bool,
}

#[derive(Clone)]
struct HookFails {
    id: String,
    detail: String,
    count: u32,
}

const HOOK_FAILURE: &str = "hook_non_blocking_error";

/// Varredura de `[0, to)` de um transcript: cada falha de hook (byte de início, hook e, na primeira do hook, id e
/// detalhe da nota) e os últimos bytes lidos, que provam na volta que o arquivo só cresceu.
#[derive(Clone)]
struct HookScan {
    to: u64,
    tail: Vec<u8>,
    lines: Vec<HookLine>,
}

#[derive(Clone)]
struct HookLine {
    at: u64,
    name: String,
    first: Option<(String, String)>,
}

static HOOK_SCANS: LazyLock<std::sync::Mutex<HashMap<std::path::PathBuf, HookScan>>> = LazyLock::new(Default::default);
const HOOK_SCANS_MAX: usize = 256;
const HOOK_SCAN_TAIL: usize = 64;

/// Hook e detalhe da nota de uma linha de falha de hook; `None` para as outras linhas.
fn hook_fields(obj: &Map<String, Value>) -> Option<(&Map<String, Value>, String, String)> {
    let att = obj.get("attachment").and_then(Value::as_object).filter(|att| att.get("type").and_then(Value::as_str) == Some(HOOK_FAILURE))?;
    let name = att.get("hookName").or_else(|| att.get("hookEvent")).and_then(Value::as_str).unwrap_or("hook").to_owned();
    let reason = hook_failure_reason(att.get("stderr").and_then(Value::as_str), att.get("exitCode").and_then(Value::as_i64));
    let detail = format!("{name}: {reason}");
    Some((att, name, detail))
}

/// Continua a varredura guardada até `to`; arquivo menor ou com outros bytes no ponto guardado é relido do começo.
fn hook_scan(path: &std::path::Path, cached: Option<HookScan>, to: u64) -> std::io::Result<HookScan> {
    use std::io::{BufRead, Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let mut scan = match cached {
        Some(scan) if scan.to <= len && {
            let mut tail = Vec::new();
            file.seek(SeekFrom::Start(scan.to - scan.tail.len() as u64))?;
            (&mut file).take(scan.tail.len() as u64).read_to_end(&mut tail)?;
            tail == scan.tail
        } => scan,
        _ => HookScan { to: 0, tail: Vec::new(), lines: Vec::new() },
    };
    if scan.to >= to {
        return Ok(scan);
    }
    file.seek(SeekFrom::Start(scan.to))?;
    let cap = (to - scan.to).clamp(8 * 1024, 256 * 1024) as usize;
    let mut rd = std::io::BufReader::with_capacity(cap, file);
    let mut seen: std::collections::HashSet<String> = scan.lines.iter().map(|line| line.name.clone()).collect();
    let (mut at, mut raw) = (scan.to, Vec::new());
    while at < to {
        raw.clear();
        let n = rd.read_until(b'\n', &mut raw)?;
        // Linha sem fim ainda está sendo gravada: a próxima leitura a vê inteira.
        if n == 0 || raw.last() != Some(&b'\n') {
            break;
        }
        if memchr::memmem::find(&raw, HOOK_FAILURE.as_bytes()).is_some()
            && let Some(Value::Object(obj)) = pyjson::loads_lossless(&String::from_utf8_lossy(&raw))
            && obj.get("entrypoint").and_then(Value::as_str) == Some("cli") && obj.get("type").and_then(Value::as_str) == Some("attachment")
            && let Some((_, name, detail)) = hook_fields(&obj) {
            let first = seen.insert(name.clone()).then(|| (format!("hookfail:{}", obj.get("uuid").and_then(Value::as_str).unwrap_or("")), detail));
            scan.lines.push(HookLine { at, name, first });
        }
        at += n as u64;
        let keep = n.min(HOOK_SCAN_TAIL);
        scan.tail.clear();
        scan.tail.extend_from_slice(&raw[raw.len() - keep..]);
    }
    scan.to = at;
    Ok(scan)
}
const HOOK_STDERR_PREFIX: &str = "Failed with non-blocking status code: ";

impl NoticeFold {
    /// Leitura que começa no byte 0 sabe onde está: a falha do `SessionStart`, antes do primeiro prompt, também conta.
    pub(crate) fn new(from_file_start: bool) -> Self {
        Self { synced: from_file_start, hooks_known: from_file_start, ..Self::default() }
    }

    /// Está num turno que começou antes da leitura e que, lido do começo, teria mais notas.
    pub(crate) fn misses_notes(&self) -> bool {
        self.skipped_retry && !self.synced
    }

    /// Alguma nota desta leitura depende de linhas de antes dela.
    pub(crate) fn guessed_turn(&self) -> bool {
        self.skipped_retry
    }

    pub(crate) fn file_start(&mut self) {
        self.synced = true;
        self.hooks_known = true;
        self.pending_seed = None;
        self.deferred_failures.clear();
    }

    /// Adia a varredura de `[0, to)` até que a janela realmente encontre um `hook_non_blocking_error`.
    /// Em transcripts de centenas de MB sem falhas de hook, evita ler o arquivo inteiro do byte 0.
    pub(crate) fn defer_seed_hooks(&mut self, path: &std::path::Path, to: u64) {
        if !self.hooks_known && self.pending_seed.is_none() {
            self.pending_seed = Some((path.to_owned(), to));
        }
    }

    /// Conta as falhas de hook de `[0, to)` sem gerar nota, uma vez por leitor. As linhas com a marca ficam guardadas
    /// por arquivo (`HOOK_SCANS`): a leitura seguinte só lê o que o transcript cresceu, em vez de relê-lo inteiro.
    pub(crate) fn seed_hooks(&mut self, path: &std::path::Path, to: u64) -> std::io::Result<()> {
        // Só fica conhecido depois de ler: com a leitura falha, a falha seguinte não vira uma "primeira" duplicada.
        if self.hooks_known {
            return Ok(());
        }
        // Cópia, não retirada: leitores do mesmo arquivo ao mesmo tempo (o ao vivo e o `/history`) aproveitam a varredura.
        let cached = HOOK_SCANS.lock().ok().and_then(|scans| scans.get(path).cloned());
        let scan = hook_scan(path, cached, to)?;
        for line in scan.lines.iter().take_while(|line| line.at < to) {
            if let Some(fails) = self.hooks.get_mut(&line.name) { fails.count += 1; }
            else if let Some((id, detail)) = &line.first { self.hooks.insert(line.name.clone(), HookFails { id: id.clone(), detail: detail.clone(), count: 1 }); }
        }
        self.hooks_known = true;
        if let Ok(mut scans) = HOOK_SCANS.lock() {
            // ponytail: limpa tudo no teto; LRU só se muitos transcripts abertos ao mesmo tempo pesarem.
            if scans.len() >= HOOK_SCANS_MAX { scans.clear(); }
            scans.insert(path.to_owned(), scan);
        }
        Ok(())
    }

    /// O total entra na nota da primeira falha, que é a única que a conversa mostra.
    pub(crate) fn stamp(&self, event: &mut ChatEvent) {
        if let Some(fails) = self.hooks.values().find(|fails| fails.count > 1 && fails.id == event.id) {
            event.hook_error = Some(format!("{} (falhou {} vezes)", fails.detail, fails.count));
            if let Some(meta) = event.notice_meta.as_mut() {
                meta.insert("count".into(), fails.count.into());
            }
        }
    }

    /// Notas da linha: o fecho do turno anterior entra antes dos eventos dela (o prompt novo vem depois), o resto depois.
    pub(crate) fn feed(&mut self, obj: &Map<String, Value>, events: &mut Vec<ChatEvent>) {
        self.feed_inner(obj, Some(events));
    }

    /// Semeadura de linha anterior à janela/cauda: atualiza estado e contagem de hooks sem emitir eventos.
    pub(crate) fn feed_seed(&mut self, obj: &Map<String, Value>) {
        self.feed_inner(obj, None);
    }

    fn feed_inner(&mut self, obj: &Map<String, Value>, mut events: Option<&mut Vec<ChatEvent>>) {
        if obj.get("entrypoint").and_then(Value::as_str) != Some("cli") {
            return;
        }
        let uid = obj.get("uuid").and_then(Value::as_str).unwrap_or("");
        let at = ts(obj);
        match obj.get("type").and_then(Value::as_str) {
            // Turno interrompido não grava `turn_duration`: o prompt seguinte também fecha, e a marca da CLI
            // ("[Request interrupted by user]") conta como prompt.
            Some("user") if is_prompt(obj) => self.open_turn(),
            // Recado de outra sessão: `isMeta`, sem prompt; com a sessão parada é ele que abre o turno.
            Some("user") if !self.turn_open && obj.get("origin").and_then(|o| o.get("kind")).and_then(Value::as_str) == Some("peer") => {
                self.wake()
            }
            Some("user") => self.retries = None,
            Some("system") => match obj.get("subtype").and_then(Value::as_str) {
                Some("turn_duration") => {
                    self.synced = true;
                    self.turn_open = false;
                    self.retries = None;
                }
                Some("api_error") => {
                    self.skipped_retry |= !self.synced;
                    let attempt = obj.get("retryAttempt").and_then(Value::as_u64).unwrap_or(0);
                    if attempt == 1 && self.synced {
                        let why = obj.get("error").and_then(|e| e.get("formatted")).and_then(Value::as_str).unwrap_or("erro");
                        let max = obj.get("maxRetries").and_then(Value::as_u64).unwrap_or(1);
                        if let Some(out) = events.as_deref_mut() {
                            out.push(note(format!("retry:{uid}"), Some("note:retry"), format!("⚙️ A API falhou ({why}); nova tentativa 1 de {max}"), at));
                        }
                        self.retries = Some(1);
                    } else if let Some(seen) = self.retries.as_mut() {
                        *seen = (*seen).max(attempt);
                    }
                }
                _ => {}
            },
            Some("attachment") => self.on_attachment(obj, uid, at, events),
            Some("assistant") => {
                self.skipped_retry |= !self.synced;
                // Só a resposta fecha o grupo: um anexo no meio (mensagem digitada na espera) não.
                if let Some(failed) = self.retries.take() {
                    if failed > 1 && obj.get("isApiErrorMessage") != Some(&Value::Bool(true))
                        && let Some(out) = events.as_deref_mut()
                    {
                        out.push(note(format!("retry-ok:{uid}"), Some("note:retry"), format!("⚙️ A API voltou na {}ª tentativa", failed + 1), at));
                    }
                }
                let stop = obj.get("message").and_then(|m| m.get("stop_reason")).and_then(Value::as_str);
                if stop == Some("refusal") && let Some(out) = events.as_deref_mut() {
                    // Bloqueio real: sem chave de ignorar.
                    out.push(note(format!("refusal:{uid}"), None, "⚙️ O modelo recusou responder".into(), at));
                }
            }
            _ => {}
        }
    }

    /// Fila ou recado com a sessão parada. Antes da sincronia não se sabe se ela estava parada (a leitura pode ter
    /// começado no meio de um turno, onde a fila é injetada): só marca o turno.
    fn wake(&mut self) {
        if self.synced {
            self.open_turn();
        } else {
            self.turn_open = true;
        }
    }

    fn open_turn(&mut self) {
        self.synced = true;
        self.turn_open = true;
        self.retries = None;
    }

    /// Executa a semeadura adiada de `[0, to)` quando necessária (ex.: ao encontrar um `hook_non_blocking_error`
    /// ou ao carimbar `(falhou N vezes)` em `assemble_chunks`). Em erro transitório, mantém `pending_seed`.
    pub(crate) fn ensure_hooks_seeded(&mut self) {
        self.ensure_hooks_seeded_into(None);
    }

    fn ensure_hooks_seeded_into(&mut self, mut events: Option<&mut Vec<ChatEvent>>) {
        if self.hooks_known {
            return;
        }
        let Some((path, to)) = self.pending_seed.take() else { return };
        if let Err(e) = self.seed_hooks(&path, to) {
            self.pending_seed = Some((path.clone(), to));
            if hangar_core::warn_limit::allow(None, "transcript_notice_seed") {
                tracing::warn!(code = "transcript_notice_seed", path = %path.display(), "notas: falhas de hook anteriores não lidas: {e}");
            }
            return;
        }
        let deferred = std::mem::take(&mut self.deferred_failures);
        for item in deferred {
            if let Some(ev) = self.record_hook_failure(&item.uid, item.name, item.detail, item.command.as_deref(), item.at)
                && item.emit
                && let Some(out) = events.as_deref_mut()
            {
                out.push(ev);
            }
        }
    }

    /// Prompt que vem da fila com a sessão parada abre turno; falha de hook (não bloqueio) vira nota.
    fn on_attachment(&mut self, obj: &Map<String, Value>, uid: &str, at: Option<f64>, mut events: Option<&mut Vec<ChatEvent>>) {
        match obj.get("attachment").and_then(|att| att.get("type")).and_then(Value::as_str) {
            Some("queued_command") if !self.turn_open => self.wake(),
            Some(HOOK_FAILURE) => {
                self.ensure_hooks_seeded_into(events.as_deref_mut());
                if self.hooks_known {
                    if let Some(ev) = self.hook_failure(obj, uid, at)
                        && let Some(out) = events.as_deref_mut()
                    {
                        out.push(ev);
                    }
                } else if let Some((att, name, detail)) = hook_fields(obj) {
                    self.deferred_failures.push(DeferredHookFailure {
                        uid: uid.to_owned(),
                        name,
                        detail,
                        command: att.get("command").and_then(Value::as_str).map(str::to_owned),
                        at,
                        emit: events.is_some(),
                    });
                }
            }
            _ => {}
        }
    }

    /// A primeira falha de cada hook no arquivo vira nota; as seguintes só somam nela.
    fn hook_failure(&mut self, obj: &Map<String, Value>, uid: &str, at: Option<f64>) -> Option<ChatEvent> {
        let (att, name, detail) = hook_fields(obj)?;
        let command = att.get("command").and_then(Value::as_str);
        self.record_hook_failure(uid, name, detail, command, at)
    }

    fn record_hook_failure(&mut self, uid: &str, name: String, detail: String, command: Option<&str>, at: Option<f64>) -> Option<ChatEvent> {
        if let Some(fails) = self.hooks.get_mut(&name) {
            fails.count += 1;
            return None;
        }
        let id = format!("hookfail:{uid}");
        let event = hook_note(id.clone(), &name, detail.clone(), command, at);
        self.hooks.insert(name, HookFails { id, detail, count: 1 });
        Some(event)
    }
}

/// Prompt da pessoa (ou de quem fala por ela): abre um turno. Resultado de ferramenta, resumo da compactação
/// (cai no meio do turno) e `/comando` local (não grava `turn_duration`) não.
fn is_prompt(obj: &Map<String, Value>) -> bool {
    if py::truthy(obj.get("isMeta")) || py::truthy(obj.get("isCompactSummary")) {
        return false;
    }
    match obj.get("message").and_then(|m| m.get("content")) {
        Some(Value::String(text)) => !strip(text).is_empty() && !is_command_meta(text),
        Some(Value::Array(blocks)) => !blocks.iter().any(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"))
            && blocks.iter().find(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                .is_some_and(|b| !is_command_meta(b.get("text").and_then(Value::as_str).unwrap_or(""))),
        _ => false,
    }
}

/// Motivo da falha de hook, o mesmo com e sem terminal: primeira linha com texto, cortada; senão o código de saída.
pub fn hook_failure_reason<'a>(texts: impl IntoIterator<Item = &'a str>, exit: Option<i64>) -> String {
    texts.into_iter().map(|text| text.strip_prefix(HOOK_STDERR_PREFIX).unwrap_or(text)).flat_map(str::lines).map(str::trim)
        .find(|row| !row.is_empty())
        .map(|row| match row.char_indices().nth(300) { Some((at, _)) => format!("{}…", &row[..at]), None => row.to_owned() })
        .or_else(|| exit.map(|code| format!("exit {code}")))
        .unwrap_or_else(|| "sem mensagem de erro".into())
}

/// Nota de aviso da CLI no formato de resposta: não é a resposta do modelo (prévia, última resposta).
pub fn is_cli_note(id: &str) -> bool {
    ["retry:", "retry-ok:", "refusal:"].iter().any(|prefix| id.starts_with(prefix))
}

/// `ignore_key`: a chave de ignorar; sem ela o aviso é bloqueio real e os clientes não oferecem "Ignorar".
fn note(id: String, ignore_key: Option<&str>, text: String, at: Option<f64>) -> ChatEvent {
    let meta = ignore_key.map(|key| ("key".to_owned(), Value::from(key))).into_iter().collect();
    let mut ev = ChatEvent { ts: at, notice_meta: Some(meta), ..text_event(ChatKind::AssistantMsg, id, text) };
    finish(&mut ev);
    ev
}

/// O comando só decide a ação: ele pode carregar segredo, e o aviso chega a convidados.
fn hook_note(id: String, name: &str, detail: String, command: Option<&str>, at: Option<f64>) -> ChatEvent {
    let mut meta: Map<String, Value> = [("key", format!("hook:{name}")), ("subject", name.to_owned())].into_iter().map(|(k, v)| (k.to_owned(), Value::from(v))).collect();
    meta.extend(hangar_notice_actions::hook_action(&detail, command, hangar_notice_actions::exists_on_disk));
    let mut ev = ChatEvent { ts: at, hook_error: Some(detail), notice_meta: Some(meta), ..text_event(ChatKind::Notice, id, "hook_failed".into()) };
    finish(&mut ev);
    ev
}

fn ts(obj: &Map<String, Value>) -> Option<f64> {
    py::ts_of_iso(obj.get("timestamp")?.as_str()?)
}

fn md5_8(s: &str) -> String {
    let mut h = py::md5_hex(s);
    h.truncate(8);
    h
}

fn sub_id(uid: &str, k: usize) -> String {
    if k == 0 { uid.to_string() } else { format!("{uid}:{k}") }
}

fn text_event(kind: ChatKind, id: String, text: String) -> ChatEvent {
    ChatEvent { text: Some(text), ..event(kind, id) }
}

/// Aviso de um subagente que só parou para esperar o próprio trabalho de fundo: vem com status
/// `completed`, mas ele segue vivo e o fim de verdade chega noutro aviso com o mesmo task-id.
/// Vira `task:waiting:<id>`: o cliente mostra a espera sem fechar o agente.
/// Só o `<summary>`: o `<result>` do fim de verdade pode citar a frase.
fn interim_notification(text: &str) -> bool {
    text.split_once("<summary>").and_then(|(_, rest)| rest.split_once("</summary>"))
        .is_some_and(|(summary, _)| summary.contains("is waiting on its own background work"))
}

pub(crate) fn task_result(id: String, task: &str) -> ChatEvent {
    ChatEvent {
        tool_use_id: Some(format!("task:{task}")),
        result: Some("task-notification".into()),
        ..event(ChatKind::ToolResult, id)
    }
}

fn first<'a>(items: &'a [Value], type_name: &str) -> Option<&'a Map<String, Value>> {
    items
        .iter()
        .filter_map(Value::as_object)
        .find(|it| it.get("type").and_then(Value::as_str) == Some(type_name))
}

pub fn is_command_meta(text: &str) -> bool {
    let t = lstrip(text);
    COMMAND_META_PREFIXES.iter().any(|p| t.starts_with(p))
}

/// `_strip_meta_blocks` (transcript.py:300).
pub fn strip_meta_blocks(text: &str) -> String {
    let text = hangar_core::handoff::strip_inline_dossier(text);
    strip(&strip_pasted(&META_BLOCK.replace_all(&text, ""))).to_string()
}

/// `_PASTED_RE.sub(r"\2", …)` (transcript.py:83). O `regex` não tem retrorreferência, então o
/// fechamento com o mesmo id é procurado à mão: o primeiro depois da abertura, sem um "\n" de cada
/// lado do conteúdo.
fn strip_pasted(text: &str) -> String {
    const OPEN: &str = "<pasted_content id=\"";
    let mut out = String::with_capacity(text.len());
    let (mut copied, mut search) = (0, 0);
    while let Some(rel) = text[search..].find(OPEN) {
        let at = search + rel;
        let id_start = at + OPEN.len();
        let Some(id_len) = text[id_start..].find('"') else { break };
        let after = id_start + id_len + 1;
        if !text[after..].starts_with('>') {
            search = at + 1;
            continue;
        }
        let id = &text[id_start..id_start + id_len];
        let mut body = after + 1;
        if text[body..].starts_with('\n') {
            body += 1;
        }
        let close = format!("</pasted_content id=\"{id}\">");
        let Some(rel_close) = text[body..].find(&close) else {
            search = at + 1;
            continue;
        };
        let end = body + rel_close + close.len();
        let mut body_end = body + rel_close;
        if body_end > body && text[..body_end].ends_with('\n') {
            body_end -= 1;
        }
        out.push_str(&text[copied..at]);
        out.push_str(&text[body..body_end]);
        copied = end;
        search = end;
    }
    out.push_str(&text[copied..]);
    out
}

pub(crate) fn attrs(raw: &str) -> HashMap<&str, &str> {
    PEER_ATTR.captures_iter(raw).map(|c| (c.get(1).unwrap().as_str(), c.get(2).unwrap().as_str())).collect()
}

/// O `teammate_id` que o Claude Code dá à sessão que montou a equipe.
const TEAM_LEAD: &str = "team-lead";

/// `_teammate_textos` (transcript.py:106): (recados a mostrar, colegas que ficaram ociosos).
fn teammate_texts(text: Option<&Value>) -> Option<(Vec<String>, Vec<(String, Option<f64>)>)> {
    let t = lstrip(text?.as_str()?);
    if !TEAMMATE_START.is_match(t) {
        return None;
    }
    let blocks: Vec<_> = TEAMMATE_BLOCK.captures_iter(t).collect();
    if blocks.is_empty() {
        return None;
    }
    let (mut out, mut idle) = (Vec::new(), Vec::new());
    for b in blocks {
        let body = strip(&b[2]);
        let name = attrs(&b[1]).get("teammate_id").copied().filter(|n| !n.is_empty()).unwrap_or("colega");
        if body.starts_with('{') {
            if let Some(Value::Object(aviso)) = pyjson::loads_lossless(body) {
                if aviso.get("type").and_then(Value::as_str) == Some("idle_notification") {
                    idle.push((name.to_string(), ts(&aviso)));
                }
                continue;
            }
        }
        if !body.is_empty() {
            // Dentro do colega, o recado do líder é pedido, e não relato.
            out.push(if name == TEAM_LEAD { format!("[de: {name}] {body}") }
                else { format!("[de: {name}] [{}] {body}", hangar_delegation::coord_marker::SUBAGENT_CHANNEL) });
        }
    }
    Some((out, idle))
}

/// `_teammate_eventos` (transcript.py).
fn teammate_events(text: Option<&Value>, id: &str) -> Option<Vec<ChatEvent>> {
    let (texts, idle) = teammate_texts(text)?;
    let mut events: Vec<_> =
        texts.into_iter().enumerate().map(|(k, t)| text_event(ChatKind::UserMsg, sub_id(id, k), t)).collect();
    // O ts e o do aviso, nao o da entrega: ele chega ao lider depois do SendMessage que ja reacordou
    // o colega, e o fold so fecha com aviso posterior a esse SendMessage.
    let n = events.len();
    events.extend(idle.into_iter().enumerate().map(|(j, (name, at))| ChatEvent {
        ts: at,
        ..task_result(sub_id(id, n + j), &format!("teammate:{name}"))
    }));
    Some(events)
}

/// `_agent_msg` (transcript.py:138).
fn agent_msg(text: Option<&Value>, id: &str) -> Option<Vec<ChatEvent>> {
    let m = AGENT_MSG.captures(strip(text?.as_str()?))?;
    let body = &m[2];
    if body.contains("<agent-message") || body.contains("</agent-message>") {
        return None;
    }
    if !body.contains("[Subagent hand-back]") {
        return Some(Vec::new());
    }
    Some(vec![task_result(id.to_string(), &m[1])])
}

/// Resolve o pid do remetente no nome da sessão tmux (`peer::name_of_pid`; nos testes, um fake).
pub(crate) type PeerResolver = fn(i64) -> Option<String>;

/// `_peer_nome` (transcript.py:170): o nome tmux do pid; sem ele, o título que veio no recado.
fn peer_name(pid: Option<i64>, fallback: Option<&str>, resolve: PeerResolver) -> String {
    if let Some(name) = pid.and_then(resolve) {
        return name;
    }
    match fallback.map(strip) {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => "sessão".to_string(),
    }
}

/// `_peer_msg` (transcript.py:194).
fn peer_msg(obj: &Map<String, Value>, resolve: PeerResolver) -> Option<String> {
    let origin = obj.get("origin")?.as_object()?;
    if origin.get("kind").and_then(Value::as_str) != Some("peer") {
        return None;
    }
    let body = origin.get("body")?.as_str()?;
    if strip(body).is_empty() {
        return None;
    }
    if PEER_PREFIX.is_match(lstrip(body)) {
        return Some(strip(body).to_string());
    }
    let pid = origin.get("verifiedPeerPid").and_then(py::int_of).and_then(|p| i64::try_from(p).ok());
    let name = peer_name(pid, origin.get("name").and_then(Value::as_str), resolve);
    Some(format!("[de: {name}] {}", strip(body)))
}

/// `_peer_msg_embrulhado` (transcript.py:218).
fn wrapped_peer_msg(text: &str, resolve: PeerResolver) -> Option<String> {
    let t = strip(text);
    if !t.starts_with("<cross-session-message") || !t.ends_with("</cross-session-message>") {
        return None;
    }
    let m = PEER_WRAP.captures(t)?;
    let body = strip(&m[2]);
    if body.is_empty() || body.contains("<cross-session-message") || body.contains("</cross-session-message>") {
        return None;
    }
    if PEER_PREFIX.is_match(body) {
        return Some(body.to_string());
    }
    let attrs = attrs(&m[1]);
    let pid = SOCK_PID.captures(attrs.get("from").copied().unwrap_or("")).and_then(|c| c[1].parse().ok());
    Some(format!("[de: {}] {body}", peer_name(pid, attrs.get("from-name").copied(), resolve)))
}

/// `_blocked_prompt` (transcript.py:267). O aviso de "parece recado" do Python fica de fora: ele
/// levaria texto da conversa ao log.
fn blocked_prompt(content: Option<&Value>, resolve: PeerResolver) -> Option<(String, String)> {
    let m = ORIGINAL_PROMPT.captures(content?.as_str()?)?;
    let text = strip(&m[2]);
    if text.is_empty() {
        return None;
    }
    Some((wrapped_peer_msg(text, resolve).unwrap_or_else(|| text.to_string()), m[1].to_string()))
}

fn system(obj: &Map<String, Value>, resolve: PeerResolver) -> Vec<ChatEvent> {
    let Some((text, error)) = blocked_prompt(obj.get("content"), resolve) else { return Vec::new() };
    vec![ChatEvent {
        ts: ts(obj),
        desistiu: Some(true),
        hook_error: (!error.is_empty()).then_some(error),
        ..text_event(ChatKind::UserMsg, format!("held:{}", md5_8(&text)), text)
    }]
}

fn queue_operation(obj: &Map<String, Value>, resolve: PeerResolver) -> Vec<ChatEvent> {
    let Some(q) = obj.get("content").and_then(Value::as_str) else { return Vec::new() };
    // O resultado de script entregue fora do turno: a mesma entrega grava enqueue e remove, só um vale.
    if crate::code_mode::is_queued_event(q) {
        let remove = obj.get("operation").and_then(Value::as_str) == Some("remove");
        return if remove { crate::code_mode::queued_event(q).into_iter().collect() } else { Vec::new() };
    }
    let queued = obj.get("content");
    let h = md5_8(q);
    if let Some(a) = agent_msg(queued, &format!("queued-agent:{h}")) {
        return a;
    }
    if let Some(c) = teammate_events(queued, &format!("queued-teammate:{h}")) {
        return c;
    }
    if let Some(stopped) = stopped_agents(q, &format!("queued-stopped:{h}"), None) {
        return stopped;
    }
    if lstrip(q).starts_with("<task-notification>") {
        return match TASK_NOTIF.captures(q) {
            Some(m) => {
                let tid = strip(&m[1]);
                // O hash separa os fins de um subagente retomado; as linhas do mesmo aviso continuam iguais.
                if interim_notification(q) {
                    return vec![task_result(format!("queued-task-waiting:{tid}:{h}"), &format!("waiting:{tid}"))];
                }
                vec![task_result(format!("queued-task:{tid}:{h}"), tid)]
            }
            None => Vec::new(),
        };
    }
    if obj.get("operation").and_then(Value::as_str) != Some("remove") {
        return Vec::new();
    }
    let delivery = delivery_id(obj.get("deliveryId"));
    // Com entrega, este evento pode substituir o do anexo no SSE: leva o próprio horário.
    let delivery_ts = if delivery.is_some() { ts(obj) } else { None };
    let id = delivery
        .unwrap_or_else(|| format!("queued:{}:{h}", obj.get("timestamp").map_or_else(String::new, py::py_str)));
    if let Some(peer) = wrapped_peer_msg(q, resolve) {
        return vec![ChatEvent { ts: delivery_ts, ..text_event(ChatKind::UserMsg, id, peer) }];
    }
    if is_command_meta(q) {
        return Vec::new();
    }
    let cleaned = strip_meta_blocks(q);
    if cleaned.is_empty() || IMAGE_SOURCE.is_match(&cleaned) {
        return Vec::new();
    }
    let cleaned = strip(&IMAGE_MARKER.replace_all(&cleaned, "")).to_string();
    if cleaned.is_empty() {
        return Vec::new();
    }
    vec![ChatEvent { ts: delivery_ts, ..text_event(ChatKind::UserMsg, id, cleaned) }]
}

/// Sem terminal, a mesma entrega grava o anexo `queued_command` e o `remove`: o id comum vira uma bolha só.
fn delivery_id(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).filter(|v| !v.is_empty()).map(|v| format!("delivery:{v}"))
}

fn attachment(obj: &Map<String, Value>, uid: &str) -> Vec<ChatEvent> {
    let Some(att) = obj.get("attachment").and_then(Value::as_object) else { return Vec::new() };
    let atype = att.get("type").and_then(Value::as_str);
    if atype == Some("poll_events") {
        return att.get("envelopes").and_then(Value::as_array).into_iter().flatten()
            .filter_map(Value::as_str).filter(|e| crate::code_mode::is_queued_event(e)).filter_map(crate::code_mode::queued_event).collect();
    }
    if atype == Some("queued_command") {
        let parts: Vec<&str> = match att.get("prompt") {
            Some(Value::Array(blocks)) => blocks
                .iter()
                .filter_map(Value::as_object)
                .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                .map(|b| b.get("text").and_then(Value::as_str).unwrap_or(""))
                .collect(),
            _ => Vec::new(),
        };
        let joined = parts.join("\n");
        let prompt = att.get("prompt").and_then(Value::as_str).unwrap_or(&joined);
        if crate::code_mode::is_queued_event(prompt) {
            return crate::code_mode::queued_event(prompt).into_iter().collect();
        }
        if let Some(stopped) = stopped_agents(prompt, uid, ts(obj)) {
            return stopped;
        }
        let text = strip(&joined);
        if text.is_empty() || is_command_meta(text) {
            return Vec::new();
        }
        let text = strip_meta_blocks(text);
        if !text.is_empty() {
            let id = delivery_id(att.get("delivery_id")).unwrap_or_else(|| uid.into());
            return vec![ChatEvent { ts: ts(obj), ..text_event(ChatKind::UserMsg, id, text) }];
        }
    }
    if atype == Some("hook_additional_context") && att.get("hookEvent").and_then(Value::as_str) == Some("Stop") {
        let content = att.get("content");
        let text = match content {
            Some(Value::Array(items)) => items.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"),
            Some(v) if py::truthy(content) => py::py_str(v),
            _ => String::new(),
        };
        let t = strip(&text);
        if !t.is_empty() {
            return vec![ChatEvent {
                hook_error: Some(t.to_string()),
                ts: ts(obj),
                ..text_event(ChatKind::Notice, uid.into(), "hook_prompt".into())
            }];
        }
    }
    Vec::new()
}

fn user(obj: &Map<String, Value>, uid: &str, content: Option<&Value>, resolve: PeerResolver) -> Vec<ChatEvent> {
    if let Some(origin) = obj.get("origin").and_then(Value::as_object) {
        if let Some(c) = teammate_events(origin.get("body"), uid) {
            return c;
        }
    }
    if let Some(peer) = peer_msg(obj, resolve) {
        return vec![text_event(ChatKind::UserMsg, uid.into(), peer)];
    }
    if obj.get("isCompactSummary") == Some(&Value::Bool(true)) {
        return vec![text_event(ChatKind::Notice, uid.into(), "compacted".into())];
    }
    if obj.get("isMeta") == Some(&Value::Bool(true)) {
        return Vec::new();
    }
    let first_text = first_text(content);
    if let Some(a) = agent_msg(first_text, uid) {
        return a;
    }
    if let Some(c) = teammate_events(first_text, uid) {
        return c;
    }
    match content {
        // A entrega de script consumida da fila chega como mensagem do usuário.
        Some(Value::String(s)) if crate::code_mode::is_queued_event(s) => crate::code_mode::queued_event(s).into_iter().collect(),
        Some(Value::String(s)) => user_text(uid, s),
        Some(Value::Array(items)) => user_blocks(obj, uid, items),
        _ => Vec::new(),
    }
}

fn user_text(uid: &str, s: &str) -> Vec<ChatEvent> {
    if lstrip(s).starts_with("<task-notification>") {
        return match TASK_NOTIF.captures(s) {
            Some(m) if interim_notification(s) => vec![task_result(uid.into(), &format!("waiting:{}", strip(&m[1])))],
            Some(m) => vec![task_result(uid.into(), strip(&m[1]))],
            None => Vec::new(),
        };
    }
    if is_command_meta(s) {
        // O `/clear` abre a conversa nova; mostrá-lo seria a primeira bolha dela.
        return super::history::typed_command(s)
            .filter(|c| c.split_whitespace().next() != Some("/clear"))
            .map(|c| vec![text_event(ChatKind::UserMsg, uid.into(), c)])
            .unwrap_or_default();
    }
    if is_interrupt_marker(s) {
        return vec![text_event(ChatKind::Notice, uid.into(), "interrupted".into())];
    }
    let cleaned = strip_meta_blocks(s);
    if cleaned.is_empty() || IMAGE_SOURCE.is_match(&cleaned) {
        return Vec::new();
    }
    vec![text_event(ChatKind::UserMsg, uid.into(), cleaned)]
}

/// `_PATCH_MAX_LINES` (transcript.py).
const PATCH_MAX_LINES: usize = 2000;

/// `_patch_hunks` (transcript.py): os trechos do `structuredPatch`, sem o arquivo inteiro. Qualquer
/// trecho fora do formato derruba o patch todo. Posição só aceita inteiro JSON (`6.0` é float no
/// Python e cai) e até `u32::MAX`, o teto do tipo compartilhado, igual ao lado Python.
fn patch_hunks(obj: &Map<String, Value>) -> Option<Vec<PatchHunk>> {
    let raw = obj.get("toolUseResult")?.as_object()?.get("structuredPatch")?.as_array()?;
    if raw.is_empty() {
        return None;
    }
    let start = |h: &Map<String, Value>, key: &str| -> Option<u32> {
        // ponytail: `-0` diverge do Python. Lá é o inteiro 0 e o patch fica com início 0; aqui o
        // serde_json o lê como float (`-0.0`) e o patch cai. O Claude Code nunca grava `-0` como
        // posição de linha, então a divergência não aparece na prática.
        h.get(key)?.as_u64().and_then(|u| u32::try_from(u).ok())
    };
    let mut total = 0;
    let mut hunks = Vec::with_capacity(raw.len());
    for h in raw {
        let h = h.as_object()?;
        let (old_start, new_start) = (start(h, "oldStart")?, start(h, "newStart")?);
        let lines = h
            .get("lines")?
            .as_array()?
            .iter()
            .map(|l| l.as_str().map(str::to_string))
            .collect::<Option<Vec<_>>>()?;
        total += lines.len();
        if total > PATCH_MAX_LINES {
            return None;
        }
        hunks.push(PatchHunk { old_start, new_start, lines });
    }
    Some(hunks)
}

/// `_bg_agent_id` (transcript.py): o id do subagente só quando o resultado é o lançamento em segundo plano.
fn bg_agent_id(obj: &Map<String, Value>) -> Option<String> {
    let tur = obj.get("toolUseResult")?.as_object()?;
    if tur.get("status").and_then(Value::as_str) == Some("teammate_spawned") {
        return tur.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()).map(|n| format!("teammate:{n}"));
    }
    if tur.get("status").and_then(Value::as_str) != Some("async_launched") {
        return None;
    }
    tur.get("agentId").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string)
}

/// `_parado_por_taskstop` (transcript.py): o trabalho que o `TaskStop` parou, que não manda mais notificação.
fn stopped_by_taskstop(obj: &Map<String, Value>) -> Option<String> {
    let tur = obj.get("toolUseResult")?.as_object()?;
    tur.get("task_type").and_then(Value::as_str)?;
    tur.get("task_id").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string)
}

/// Primeiro texto do conteúdo de um `tool_result`, em string ou em blocos.
/// O texto da mensagem, ou o do primeiro bloco de texto.
fn first_text(content: Option<&Value>) -> Option<&Value> {
    match content {
        Some(Value::String(_)) => content,
        Some(Value::Array(items)) => first(items, "text").and_then(|b| b.get("text")),
        _ => None,
    }
}

fn user_blocks(obj: &Map<String, Value>, uid: &str, items: &[Value]) -> Vec<ChatEvent> {
    let is_type = |it: &&Map<String, Value>, t: &str| it.get("type").and_then(Value::as_str) == Some(t);
    let trs: Vec<_> = items.iter().filter_map(Value::as_object).filter(|it| is_type(it, "tool_result")).collect();
    if !trs.is_empty() {
        let ts = ts(obj);
        // O `toolUseResult` é um por linha: com dois resultados não dá para saber de quem é.
        let single = trs.len() == 1;
        let mut out: Vec<ChatEvent> = Vec::new();
        let mut deliveries = false;
        for (k, tr) in trs.into_iter().enumerate() {
            if let Some(evs) = first_text(tr.get("content")).and_then(Value::as_str).and_then(crate::code_mode::delivery_events) {
                out.extend(evs);
                deliveries = true;
                continue;
            }
            let mut result = match tr.get("content") {
                Some(Value::Array(blocks)) => Some(
                    blocks
                        .iter()
                        .filter_map(Value::as_object)
                        .map(|b| b.get("text").map_or_else(String::new, py::py_str))
                        .collect::<Vec<_>>()
                        .join(" "),
                ),
                None | Some(Value::Null) => None,
                Some(other) => Some(py::py_str(other)),
            };
            if single && result.as_deref().is_none_or(str::is_empty) && let Some(real) = crate::code_mode::virtual_result(obj) {
                result = Some(real);
            }
            let failed = py::truthy(tr.get("is_error"));
            out.push(ChatEvent {
                tool_use_id: tr.get("tool_use_id").and_then(Value::as_str).map(str::to_string),
                result,
                is_error: Some(failed),
                patch: if single && !failed { patch_hunks(obj) } else { None },
                bg_agent_id: if single { bg_agent_id(obj) } else { None },
                ts,
                ..event(ChatKind::ToolResult, sub_id(uid, k))
            });
        }
        if single && !deliveries && out[0].is_error != Some(true) {
            if let Some(stopped) = stopped_by_taskstop(obj) {
                out.push(ChatEvent {
                    tool_use_id: Some(format!("task:{stopped}")),
                    result: Some("task-notification".into()),
                    ts,
                    ..event(ChatKind::ToolResult, sub_id(uid, 1))
                });
            }
        }
        return out;
    }
    let img_count = items.iter().filter_map(Value::as_object).filter(|it| is_type(it, "image")).count();
    let texts: Vec<&str> = items
        .iter()
        .filter_map(Value::as_object)
        .filter(|it| is_type(it, "text"))
        .map(|b| b.get("text").and_then(Value::as_str).unwrap_or(""))
        .collect();
    let t = texts.first().copied().unwrap_or("");
    if is_command_meta(t) {
        return Vec::new();
    }
    if is_interrupt_marker(t) {
        return vec![text_event(ChatKind::Notice, uid.into(), "interrupted".into())];
    }
    // Entradas que chegaram durante o turno: a CLI as junta num `user` só, um bloco de texto por entrada.
    // Todas aparecem, uma por linha: só a primeira sumia da conversa com as outras, que o modelo recebeu.
    let mut parts = Vec::with_capacity(texts.len());
    for (k, text) in texts.iter().enumerate() {
        let cleaned = strip_meta_blocks(text);
        // Bloco seguinte que, sem os `<system-reminder>`, é marcação do harness (comando, notificação,
        // skill) não é texto digitado; o que sobra de texto depois do lembrete fica.
        if k > 0 && is_command_meta(&cleaned) {
            continue;
        }
        if IMAGE_SOURCE.is_match(&cleaned) {
            if k == 0 {
                return Vec::new();
            }
            continue;
        }
        let cleaned = strip(&IMAGE_MARKER.replace_all(&cleaned, "")).to_string();
        if !cleaned.is_empty() {
            parts.push(cleaned);
        }
    }
    let cleaned = parts.join("\n");
    if cleaned.is_empty() && img_count == 0 {
        return Vec::new();
    }
    vec![ChatEvent {
        image_count: (img_count > 0).then(|| img_count.try_into().ok()).flatten(),
        // Entrada de várias linhas juntada a outra não é linha da mensagem: o `/history` casa pelo bloco.
        commit_blocks: (parts.len() > 1).then_some(parts),
        ..text_event(ChatKind::UserMsg, uid.into(), cleaned)
    }]
}

/// `_cache_info` (transcript.py:633).
fn cache_info(msg: &Map<String, Value>) -> (Option<u64>, Option<u64>) {
    let Some(usage) = msg.get("usage").and_then(Value::as_object) else { return (None, None) };
    let read = usage.get("cache_read_input_tokens").and_then(py::int_trunc).and_then(|n| u64::try_from(n).ok());
    let creation = usage.get("cache_creation").and_then(Value::as_object);
    // `_tok`: bool não conta como número aqui.
    let tok = |k: &str| creation.and_then(|c| c.get(k)).filter(|v| !v.is_boolean()).and_then(py::int_trunc).unwrap_or(0);
    let ttl = if tok("ephemeral_1h_input_tokens") > 0 {
        Some(3600)
    } else if tok("ephemeral_5m_input_tokens") > 0 {
        Some(300)
    } else {
        None
    };
    (read, ttl)
}

fn assistant(obj: &Map<String, Value>, msg: &Map<String, Value>, uid: &str, items: &[Value]) -> Vec<ChatEvent> {
    let (cache_read, cache_ttl_s) = cache_info(msg);
    let ts = ts(obj);
    // O erro da API vem gravado como resposta do modelo; o mapa sem chave diz aos clientes que é bloqueio real.
    let api_error = (obj.get("isApiErrorMessage") == Some(&Value::Bool(true)))
        .then(|| Map::from_iter([("level".to_owned(), Value::from("error"))]));
    let mut out = Vec::new();
    for it in items.iter().filter_map(Value::as_object) {
        let id = sub_id(uid, out.len());
        match it.get("type").and_then(Value::as_str) {
            Some("tool_use") if crate::code_mode::is_poll_call(it) => {}
            Some("tool_use") => out.push(ChatEvent {
                tool_name: it.get("name").and_then(Value::as_str).map(str::to_string),
                tool_use_id: it.get("id").and_then(Value::as_str).map(str::to_string),
                tool_input: Some(match it.get("input") {
                    Some(Value::Object(m)) => m.clone(),
                    _ => Map::new(),
                }),
                ts,
                ..event(ChatKind::ToolUse, id)
            }),
            Some("text") => out.push(ChatEvent {
                // `it.get("text", "")`: ausente vira "", null fica null.
                text: match it.get("text") {
                    None => Some(String::new()),
                    Some(v) => v.as_str().map(str::to_string),
                },
                ts,
                cache_read,
                cache_ttl_s,
                notice_meta: api_error.clone(),
                ..event(ChatKind::AssistantMsg, id)
            }),
            Some("thinking") => {
                if let Some(p) = it.get("thinking").and_then(Value::as_str).filter(|p| !strip(p).is_empty()) {
                    let progress_update = (obj.get("thinkingDisplay").and_then(Value::as_str) == Some("updates")).then_some(true);
                    out.push(ChatEvent { ts, progress_update, ..text_event(ChatKind::Thinking, id, p.to_string()) });
                }
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use hangar_api::chat::{ChatEvent, ChatKind, PatchHunk};
    use serde_json::{json, Value};

    fn hook_fail(uuid: &str) -> String {
        json!({"type":"attachment","entrypoint":"cli","uuid":uuid,
            "attachment":{"type":"hook_non_blocking_error","hookName":"Stop","stderr":"boom","exitCode":1}}).to_string() + "\n"
    }

    fn seeded(path: &std::path::Path, to: u64) -> Option<(String, u32)> {
        let mut fold = super::NoticeFold::new(false);
        fold.seed_hooks(path, to).unwrap();
        fold.hooks.get("Stop").map(|fails| (fails.id.clone(), fails.count))
    }

    #[test]
    fn only_the_automatic_compaction_carries_its_size() {
        let notice = |trigger: &str| {
            let mut parser = crate::LineParser::new(crate::Provider::Claude);
            let boundary = json!({"type":"system","subtype":"compact_boundary","uuid":"b","compactMetadata":{"trigger":trigger,"preTokens":518590}});
            let summary = json!({"type":"user","uuid":"s","isCompactSummary":true,"message":{"role":"user","content":"resumo"}});
            assert!(parser.feed(boundary.to_string().as_bytes(), 0).is_empty());
            let events = parser.feed(summary.to_string().as_bytes(), 1);
            assert_eq!(events[0].text.as_deref(), Some("compacted"));
            events[0].compacted_tokens
        };
        assert_eq!(notice("auto"), Some(518_590));
        assert_eq!(notice("manual"), None);
    }

    #[test]
    fn hook_seed_reads_only_what_grew_and_rereads_a_rewritten_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        let other = "{\"type\":\"user\"}\n";
        let body = format!("{}{other}{}", hook_fail("a"), hook_fail("b"));
        std::fs::write(&path, &body).unwrap();
        let len = body.len() as u64;
        assert_eq!(seeded(&path, len), Some(("hookfail:a".into(), 2)));
        // Pedido que começa antes do já lido conta só o que vem antes dele.
        assert_eq!(seeded(&path, hook_fail("a").len() as u64), Some(("hookfail:a".into(), 1)));
        let grown = format!("{body}{}{other}", hook_fail("c"));
        std::fs::write(&path, &grown).unwrap();
        assert_eq!(seeded(&path, grown.len() as u64), Some(("hookfail:a".into(), 3)));
        // Regravado com outro conteúdo: a varredura guardada não vale mais.
        let rewritten = format!("{other}{}{other}{other}{other}{other}", hook_fail("z"));
        std::fs::write(&path, &rewritten).unwrap();
        assert_eq!(seeded(&path, rewritten.len() as u64), Some(("hookfail:z".into(), 1)));
    }

    #[test]
    fn defer_seed_hooks_skips_file_until_hook_failure_and_silent_line_skips_metadata_types() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lazy.jsonl");
        let first = hook_fail("a");
        std::fs::write(&path, &first).unwrap();

        // Sem falha de hook na janela: `defer_seed_hooks` não lê o arquivo nem popula `hooks_known`.
        let mut fold = super::NoticeFold::new(false);
        fold.defer_seed_hooks(&path, first.len() as u64);
        let user_line: serde_json::Map<String, Value> = serde_json::from_str("{\"type\":\"user\",\"entrypoint\":\"cli\"}").unwrap();
        let mut evs = Vec::new();
        fold.feed(&user_line, &mut evs);
        assert!(!fold.hooks_known);

        // Ao chegar um `hook_non_blocking_error`, a semeadura roda na hora e soma corretamente.
        let second_line: serde_json::Map<String, Value> = serde_json::from_str(hook_fail("b").trim()).unwrap();
        fold.feed(&second_line, &mut evs);
        assert!(fold.hooks_known);
        assert_eq!(fold.hooks.get("Stop").map(|f| (f.id.as_str(), f.count)), Some(("hookfail:a", 2)));
        assert!(evs.is_empty(), "segunda falha do mesmo hook não abre nota nova");

        // Fast-skip pula linhas de metadados/blob sem ler `"timestamp"` aninhado e preserva os 5 tipos relevantes.
        assert_eq!(
            super::silent_line_timestamp("{\"type\":\"file-history-snapshot\",\"snapshot\":{\"timestamp\":\"2020-01-01T00:00:00Z\"}}\n", true),
            Some(None)
        );
        assert_eq!(
            super::silent_line_timestamp("{\"type\":\"api-request\",\"sessionId\":\"s\",\"timestamp\":\"2026-12-10T00:00:00Z\"}\n", true),
            Some(Some("2026-12-10T00:00:00Z"))
        );
        // Prefixo longo com UTF-8 multibyte cruzando o byte 384 não pode entrar em pânico e cai no parsing completo (`None`).
        let utf8_line = format!("{{\"type\":\"file-history-delta\",\"trackingPath\":\"{}\",\"timestamp\":\"2026-12-10T00:00:00Z\"}}\n", "á".repeat(220));
        assert_eq!(super::silent_line_timestamp(&utf8_line, true), None);
        assert_eq!(
            super::silent_line_timestamp("{\"type\":\"api-request\",\"request\":{},\"timestamp\":\"2026-12-10T00:00:02Z\"}\n", true),
            None
        );
        assert_eq!(super::silent_line_timestamp("{\"type\":\"api-request-blob\",\"message\":{\"timestamp\":\"2020-01-01\"}}\n", true), Some(None));
        assert_eq!(super::silent_line_timestamp("{\"type\":\"unknown-corrupted\"}\n", true), None);
        assert_eq!(super::silent_line_timestamp("{\"type\":\"user\",\"message\":{}}\n", true), None);
        assert_eq!(super::silent_line_timestamp("{\"type\":\"assistant\",\"message\":{}}\n", true), None);
        assert_eq!(super::silent_line_timestamp("{\"type\":\"system\",\"subtype\":\"turn_duration\"}\n", true), None);
    }

    #[test]
    fn deferred_seed_hook_failure_updates_count_without_leaking_into_live_events() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("transient.jsonl");
        let seeded_line: serde_json::Map<String, Value> = serde_json::from_str(hook_fail("seed").trim()).unwrap();
        let live_line: serde_json::Map<String, Value> = serde_json::from_str(hook_fail("live").trim()).unwrap();

        let mut fold = super::NoticeFold::new(false);
        fold.defer_seed_hooks(&path, 16);
        // Durante a semeadura o arquivo falha ao abrir: a falha fica retida com `emit: false`.
        fold.feed_seed(&seeded_line);
        assert!(!fold.hooks_known);

        // Quando o arquivo volta e chega nova falha do mesmo hook na cauda ao vivo,
        // a falha da semeadura entra só na contagem e nunca vaza como evento da janela.
        std::fs::write(&path, "").unwrap();
        let mut evs = Vec::new();
        fold.feed(&live_line, &mut evs);
        assert!(fold.hooks_known);
        assert_eq!(fold.hooks.get("Stop").map(|f| (f.id.as_str(), f.count)), Some(("hookfail:seed", 2)));
        assert!(evs.is_empty(), "falha retida na semeadura não deve ser emitida na janela ao vivo");
    }

    use super::super::{LineParser, Provider};

    fn hunk() -> Value {
        json!({"oldStart": 6, "oldLines": 3, "newStart": 6, "newLines": 3, "lines": [" a", "-b", "+B", " c"]})
    }

    fn parse(tool_use_result: Value, extra: Vec<Value>, is_error: Value) -> Vec<ChatEvent> {
        let mut content = vec![json!({
            "type": "tool_result", "tool_use_id": "toolu_1", "is_error": is_error,
            "content": "The file /a.ts has been updated successfully."})];
        content.extend(extra);
        let line = json!({
            "type": "user", "uuid": "u1", "timestamp": "2026-10-04T19:11:00.000Z",
            "message": {"role": "user", "content": content}, "toolUseResult": tool_use_result});
        LineParser::new(Provider::Claude).feed(line.to_string().as_bytes(), 0)
    }

    fn patch_of(tool_use_result: Value) -> Option<Vec<PatchHunk>> {
        let [ev] = <[ChatEvent; 1]>::try_from(parse(tool_use_result, vec![], Value::Null)).expect("um evento");
        assert_eq!(ev.kind, ChatKind::ToolResult);
        ev.patch
    }

    #[test]
    fn api_error_reply_is_marked_as_a_blocking_error_and_a_plain_reply_is_not() {
        let line = |flag: bool| json!({"type": "assistant", "uuid": "a1", "timestamp": "2026-11-15T08:56:00.000Z",
            "isApiErrorMessage": flag, "error": "authentication_failed",
            "message": {"role": "assistant", "content": [{"type": "text", "text": "Failed to refresh OAuth token"}]}});
        let meta = |flag: bool| LineParser::new(Provider::Claude).feed(line(flag).to_string().as_bytes(), 0)
            .into_iter().map(|e| (e.kind, e.notice_meta)).collect::<Vec<_>>();
        let error = json!({"level": "error"}).as_object().cloned();
        assert_eq!(meta(true), vec![(ChatKind::AssistantMsg, error)]);
        assert_eq!(meta(false), vec![(ChatKind::AssistantMsg, None)]);
    }

    #[test]
    fn headless_delivery_attachment_and_remove_share_one_id() {
        let att = json!({"type": "attachment", "uuid": "u-att", "timestamp": "2026-10-09T23:06:03.448Z",
            "attachment": {"type": "queued_command", "delivery_id": "d-1",
                "prompt": [{"type": "text", "text": "A DESCULPA ERA B"}]}});
        let rem = json!({"type": "queue-operation", "operation": "remove", "deliveryId": "d-1",
            "reason": "absorbed_mid_turn", "timestamp": "2026-10-09T23:06:10.249Z", "content": "A DESCULPA ERA B"});
        let ids = |line: Value| LineParser::new(Provider::Claude).feed(line.to_string().as_bytes(), 0)
            .into_iter().map(|e| e.id).collect::<Vec<_>>();
        assert_eq!(ids(att), vec!["delivery:d-1".to_string()]);
        assert_eq!(ids(rem), vec!["delivery:d-1".to_string()]);
    }

    #[test]
    fn stop_by_the_user_ends_each_agent_by_its_description() {
        let feed = |line: Value| LineParser::new(Provider::Claude).feed(line.to_string().as_bytes(), 0);
        let many = feed(json!({"type": "attachment", "uuid": "u-stop", "timestamp": "2026-10-16T10:31:21.479Z",
            "attachment": {"type": "queued_command", "commandMode": "task-notification",
                "prompt": "2 background agents were stopped by the user: \"Revisar a Task 4\", \"Validar a tela\"."}}));
        let got: Vec<_> = many.iter().map(|e| (e.id.as_str(), e.tool_use_id.as_deref(), e.result.as_deref(), e.ts.is_some())).collect();
        assert_eq!(got, vec![("u-stop:0", Some("task:stopped:Revisar a Task 4"), Some("task-notification"), true),
            ("u-stop:1", Some("task:stopped:Validar a tela"), Some("task-notification"), true)]);
        let one = feed(json!({"type": "queue-operation", "operation": "enqueue",
            "content": "Background agent \"Validar a tela\" was stopped by the user."}));
        assert_eq!(one.iter().map(|e| e.tool_use_id.as_deref()).collect::<Vec<_>>(), vec![Some("task:stopped:Validar a tela")]);
        assert!(one[0].id.starts_with("queued-stopped:") && one[0].id.ends_with(":0"));
        let blocks = feed(json!({"type": "attachment", "uuid": "u-b", "timestamp": "2026-10-16T10:31:21.479Z",
            "attachment": {"type": "queued_command", "commandMode": "task-notification",
                "prompt": [{"type": "text", "text": "Background agent \"Validar a tela\" was stopped by the user."}]}}));
        assert_eq!(blocks.iter().map(|e| (e.id.as_str(), e.tool_use_id.as_deref())).collect::<Vec<_>>(),
            vec![("u-b:0", Some("task:stopped:Validar a tela"))]);
    }

    #[test]
    fn each_queued_end_of_a_resumed_subagent_keeps_its_own_id() {
        let notice = |status: &str| json!({"type": "queue-operation", "operation": "enqueue",
            "content": format!("<task-notification>\n<task-id>a45</task-id>\n<status>{status}</status>\n</task-notification>")});
        let ids = |line: Value| LineParser::new(Provider::Claude).feed(line.to_string().as_bytes(), 0)
            .into_iter().map(|e| (e.id, e.tool_use_id)).collect::<Vec<_>>();
        let (first, again, resumed) = (ids(notice("completed")), ids(notice("completed")), ids(notice("killed")));
        assert_eq!(first, again);
        assert_eq!(resumed[0].1.as_deref(), Some("task:a45"));
        assert_ne!(first[0].0, resumed[0].0);
    }

    #[test]
    fn interim_notice_of_a_waiting_subagent_is_marked_waiting() {
        let notice = |summary: &str| format!("<task-notification>\n<task-id>a45</task-id>\n<status>completed</status>\n\
            <summary>Agent \"R1\" {summary}</summary>\n<result>x</result>\n</task-notification>");
        let parse = |line: Value| LineParser::new(Provider::Claude).feed(line.to_string().as_bytes(), 0)
            .into_iter().map(|e| e.tool_use_id).collect::<Vec<_>>();
        let waiting = notice("is waiting on its own background work");
        let marked = vec![Some("task:waiting:a45".to_string())];
        assert_eq!(parse(json!({"type": "queue-operation", "operation": "enqueue", "content": waiting.clone()})), marked);
        assert_eq!(parse(json!({"type": "user", "uuid": "u-w", "message": {"role": "user", "content": waiting}})), marked);
        let done = notice("completed").replace("<result>x</result>", "<result>is waiting on its own background work</result>");
        assert_eq!(parse(json!({"type": "user", "uuid": "u-d", "message": {"role": "user", "content": done}})),
            vec![Some("task:a45".to_string())], "o fim que cita a frase no resultado continua sendo fim");
    }

    #[test]
    fn merged_queued_inputs_show_every_text_block() {
        // Duas entradas que chegaram durante o turno: a CLI grava um `user` só, um bloco por entrada.
        let line = json!({"type": "user", "uuid": "u-merged", "timestamp": "2026-10-14T12:00:00.000Z",
            "message": {"role": "user", "content": [
                {"type": "text", "text": "fila A editada\n"},
                {"type": "text", "text": "<system-reminder>lembrete</system-reminder>"},
                {"type": "text", "text": "fila C terceira"}]}});
        let [ev] = <[ChatEvent; 1]>::try_from(LineParser::new(Provider::Claude).feed(line.to_string().as_bytes(), 0))
            .expect("um evento");
        assert_eq!((&ev.kind, ev.text.as_deref()), (&ChatKind::UserMsg, Some("fila A editada\nfila C terceira")));
        assert_eq!(ev.commit_blocks.as_deref(), Some(["fila A editada".to_string(), "fila C terceira".to_string()].as_slice()));
        assert!(!serde_json::to_string(&ev).unwrap().contains("commit_blocks"));
        // Bloco seguinte que é marcação do harness não entra na bolha.
        let meta = json!({"type": "user", "uuid": "u-meta", "message": {"content": [
            {"type": "text", "text": "pedido"},
            {"type": "text", "text": "<task-notification><task-id>t-1</task-id></task-notification>"},
            {"type": "text", "text": "Base directory for this skill: /s"},
            {"type": "text", "text": "<system-reminder>x</system-reminder>\n<command-name>/y</command-name>"},
            {"type": "text", "text": "<system-reminder>lembrete</system-reminder>\ndepois do lembrete"}]}});
        let [ev] = <[ChatEvent; 1]>::try_from(LineParser::new(Provider::Claude).feed(meta.to_string().as_bytes(), 0))
            .expect("um evento");
        assert_eq!(ev.text.as_deref(), Some("pedido\ndepois do lembrete"));
        // A fonte da imagem num bloco seguinte não vira texto; a primeira continua tirando a linha da conversa.
        let with_source = json!({"type": "user", "uuid": "u-img", "message": {"content": [
            {"type": "text", "text": "[Image #1] veja"}, {"type": "image"}, {"type": "text", "text": "[Image: source: /tmp/a.png]"}]}});
        let [ev] = <[ChatEvent; 1]>::try_from(LineParser::new(Provider::Claude).feed(with_source.to_string().as_bytes(), 0))
            .expect("um evento");
        assert_eq!((ev.text.as_deref(), ev.image_count), (Some("veja"), Some(1)));
        let source_first = json!({"type": "user", "uuid": "u-src", "message": {"content": [
            {"type": "text", "text": "[Image: source: /tmp/a.png]"}, {"type": "text", "text": "outra"}]}});
        assert!(LineParser::new(Provider::Claude).feed(source_first.to_string().as_bytes(), 0).is_empty());
    }

    #[test]
    fn typed_command_shows_as_the_text_the_user_typed() {
        let feed = |content: &str| LineParser::new(Provider::Claude)
            .feed(json!({"type": "user", "uuid": "u-cmd", "message": {"role": "user", "content": content}}).to_string().as_bytes(), 0)
            .into_iter().map(|e| (e.kind, e.text)).collect::<Vec<_>>();
        let user = |t: &str| vec![(ChatKind::UserMsg, Some(t.to_string()))];
        assert_eq!(feed("<command-message>pr-review-auto</command-message>\n<command-name>/pr-review-auto</command-name>\n<command-args>225</command-args>"), user("/pr-review-auto 225"));
        assert_eq!(feed("<command-name>/effort</command-name>\n            <command-message>effort</command-message>\n            <command-args>xhigh</command-args>"), user("/effort xhigh"));
        // A fronteira da conversa nova e o que o comando local imprime seguem fora.
        assert!(feed("<command-name>/clear</command-name>\n            <command-message>clear</command-message>\n            <command-args></command-args>").is_empty());
        assert!(feed("<local-command-stdout>Set model to opus</local-command-stdout>").is_empty());
        assert!(feed("Base directory for this skill: /s\n\n# Skill").is_empty());
        // Só o que a pessoa digita começa com `/`.
        assert!(feed("<command-name>skill</command-name>").is_empty());
    }

    #[test]
    fn handoff_envelope_before_the_first_message_never_shows() {
        let feed = |content: &str| LineParser::new(Provider::Claude)
            .feed(json!({"type": "user", "uuid": "u-move", "message": {"role": "user", "content": content}}).to_string().as_bytes(), 0)
            .into_iter().map(|e| (e.kind, e.text)).collect::<Vec<_>>();
        let envelope = hangar_core::handoff::envelope("kind=\"machine_move\" move_id=\"m1\"", "Pasta de agora: /repo");
        assert_eq!(feed(&format!("{envelope}\n\nJá está em casa")), vec![(ChatKind::UserMsg, Some("Já está em casa".to_string()))]);
        // Citada no meio do texto, a tag é da pessoa e fica.
        let quoted = format!("olha isso: {envelope}");
        assert_eq!(feed(&quoted), vec![(ChatKind::UserMsg, Some(quoted.clone()))]);
    }

    #[test]
    fn held_notices_that_went_with_a_message_never_show() {
        let block = hangar_core::handoff::notices_block(&["[24/12 14:03] [grupo: api] terminei".into()]);
        let from_peer = format!("[de: x] oi{block}");
        let wrapped = format!("<cross-session-message from=\"uds:/x\" from-name=\"x\">\n{from_peer}\n</cross-session-message>");
        for (record, shown) in [
            (json!({"type": "user", "uuid": "u", "message": {"role": "user", "content": format!("pode seguir{block}")}}), "pode seguir"),
            (json!({"type": "user", "uuid": "u", "origin": {"kind": "peer", "name": "x", "body": from_peer},
                "message": {"role": "user", "content": format!("Another Claude session sent a message:\n{wrapped}")}}), "[de: x] oi"),
            (json!({"type": "queue-operation", "operation": "remove", "deliveryId": "d-1", "timestamp": "2026-12-24T17:03:00.000Z", "content": wrapped}), "[de: x] oi"),
        ] {
            let events = LineParser::new(Provider::Claude).feed(record.to_string().as_bytes(), 0);
            assert_eq!(events.iter().map(|e| e.text.as_deref().unwrap()).collect::<Vec<_>>(), [shown]);
        }
    }

    #[test]
    fn headless_peer_delivery_keeps_the_remove_timestamp() {
        let rem = json!({"type": "queue-operation", "operation": "remove", "deliveryId": "d-1",
            "timestamp": "2026-10-09T23:06:10.249Z",
            "content": "<cross-session-message from=\"uds:/x\" from-name=\"x\">\n[de: x] oi\n</cross-session-message>"});
        let [ev] = <[ChatEvent; 1]>::try_from(LineParser::new(Provider::Claude).feed(rem.to_string().as_bytes(), 0))
            .expect("um evento");
        assert_eq!((ev.id.as_str(), ev.text.as_deref()), ("delivery:d-1", Some("[de: x] oi")));
        assert!((ev.ts.expect("ts") - 1_791_587_170.249).abs() < 1e-3);
    }

    #[test]
    fn edit_result_carries_patch_hunks_without_the_original_file() {
        let patch = patch_of(json!({"filePath": "/a.ts", "originalFile": "x".repeat(5000), "structuredPatch": [hunk()]}));
        let want = PatchHunk {
            old_start: 6,
            new_start: 6,
            lines: [" a", "-b", "+B", " c"].map(String::from).to_vec(),
        };
        assert_eq!(patch, Some(vec![want]));
    }

    #[test]
    fn serialized_event_has_no_original_file_and_no_line_counts() {
        let [ev] = <[ChatEvent; 1]>::try_from(parse(
            json!({"originalFile": "xxxxx", "structuredPatch": [hunk()]}), vec![], Value::Null))
        .unwrap();
        let out = serde_json::to_string(&ev).unwrap();
        assert!(!out.contains("xxxxx") && !out.contains("oldLines") && !out.contains("newLines"), "{out}");
        assert!(out.contains(r#""patch":[{"old_start":6,"new_start":6,"#), "{out}");
    }

    #[test]
    fn created_file_and_text_result_have_no_patch() {
        assert_eq!(patch_of(json!({"type": "create", "structuredPatch": []})), None);
        assert_eq!(patch_of(json!("Error: String to replace not found in file.")), None);
    }

    #[test]
    fn malformed_patch_is_dropped_and_the_result_still_parses() {
        let bad = |k: &str, v: Value| {
            let mut h = hunk();
            h[k] = v;
            h
        };
        for h in [
            bad("oldStart", json!("6")),
            bad("newStart", json!(true)),
            bad("oldStart", json!(6.0)),
            bad("oldStart", json!(6.5)),
            bad("lines", json!("ab")),
            bad("lines", json!([" a", 3])),
            bad("oldStart", json!(-1)),
            bad("oldStart", json!(4_294_967_296_u64)),
            bad("newStart", json!(u64::MAX)),
            json!("hunk"),
        ] {
            assert_eq!(patch_of(json!({"structuredPatch": [h.clone()]})), None, "{h}");
        }
        // Um trecho ruim derruba o patch inteiro, mesmo com o outro válido.
        assert_eq!(patch_of(json!({"structuredPatch": [hunk(), "hunk"]})), None);
        assert_eq!(patch_of(json!({"structuredPatch": "x"})), None);
    }

    #[test]
    fn negative_zero_position_drops_the_patch_and_the_event_still_comes_out() {
        // O serde_json lê `-0` como float; o Python o lê como int 0. Divergência conhecida (ver patch_hunks).
        let line = r#"{"type":"user","uuid":"u1","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t","content":"ok"}]},"toolUseResult":{"structuredPatch":[{"oldStart":-0,"newStart":1,"lines":["+x"]}]}}"#;
        let [ev] = <[ChatEvent; 1]>::try_from(LineParser::new(Provider::Claude).feed(line.as_bytes(), 0)).unwrap();
        assert_eq!((ev.kind, ev.patch), (ChatKind::ToolResult, None));
    }

    #[test]
    fn u32_max_is_the_last_accepted_position() {
        let mut h = hunk();
        h["oldStart"] = json!(u32::MAX);
        let patch = patch_of(json!({"structuredPatch": [h]})).expect("patch");
        assert_eq!(patch[0].old_start, u32::MAX);
    }

    #[test]
    fn patch_ceiling_is_two_thousand_lines_summed_over_hunks() {
        let with = |n: usize| {
            let mut h = hunk();
            h["lines"] = json!(vec!["+x"; n]);
            h
        };
        assert!(patch_of(json!({"structuredPatch": [with(2000)]})).is_some());
        assert_eq!(patch_of(json!({"structuredPatch": [with(2001)]})), None);
        assert_eq!(patch_of(json!({"structuredPatch": [with(1000), with(1001)]})), None);
        assert!(patch_of(json!({"structuredPatch": [with(1000), with(1000)]})).is_some());
    }

    #[test]
    fn line_with_two_results_carries_no_patch() {
        let other = json!({"type": "tool_result", "tool_use_id": "toolu_2", "content": "ok"});
        let events = parse(json!({"structuredPatch": [hunk()]}), vec![other], Value::Null);
        assert_eq!(events.len(), 2);
        assert!(events.iter().all(|e| e.patch.is_none()));
    }

    #[test]
    fn lone_surrogate_in_a_patch_line_becomes_the_replacement_char() {
        let line = r#"{"type":"user","uuid":"u1","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t","content":"ok"}]},"toolUseResult":{"structuredPatch":[{"oldStart":1,"newStart":1,"lines":["+meio \ud83d emoji"]}]}}"#;
        let [ev] = <[ChatEvent; 1]>::try_from(LineParser::new(Provider::Claude).feed(line.as_bytes(), 0)).unwrap();
        assert_eq!(ev.patch.unwrap()[0].lines, vec!["+meio \u{FFFD} emoji".to_string()]);
    }

    #[test]
    fn background_agent_launch_carries_the_agent_id() {
        let [ev] = <[ChatEvent; 1]>::try_from(parse(json!({"status": "async_launched", "agentId": "ag1"}), vec![], Value::Null)).unwrap();
        let [fin] = <[ChatEvent; 1]>::try_from(parse(json!({"agentId": "ag1"}), vec![], Value::Null)).unwrap();
        assert_eq!(ev.bg_agent_id.as_deref(), Some("ag1"));
        assert_eq!(fin.bg_agent_id, None);
    }

    #[test]
    fn taskstop_closes_the_stopped_task() {
        let stop = json!({"message": "Successfully stopped task: ag1 (Animar)", "task_id": "ag1", "task_type": "local_agent", "command": "Animar"});
        let evs = parse(stop, vec![], Value::Null);
        assert_eq!(evs.iter().map(|e| e.tool_use_id.as_deref()).collect::<Vec<_>>(), vec![Some("toolu_1"), Some("task:ag1")]);
        assert_ne!(evs[0].id, evs[1].id);
        let plain = parse(json!({"task_id": "ag1"}), vec![], Value::Null);
        assert_eq!(plain.iter().map(|e| e.tool_use_id.as_deref()).collect::<Vec<_>>(), vec![Some("toolu_1")]);
    }

    #[test]
    fn teammate_spawn_runs_until_its_idle_notification() {
        let spawn = json!({"status": "teammate_spawned", "agentId": "areconf-c-b72", "name": "reconf-c"});
        let [ev] = <[ChatEvent; 1]>::try_from(parse(spawn, vec![], Value::Null)).unwrap();
        assert_eq!(ev.bg_agent_id.as_deref(), Some("teammate:reconf-c"));

        let user = |body: &str| {
            let text = format!("Another Claude session sent a message:\n<teammate-message teammate_id=\"frente-c\"{body}</teammate-message>\n\nThis came from another Claude session.");
            let line = json!({"type": "user", "uuid": "u2", "message": {"role": "user", "content": text}});
            LineParser::new(Provider::Claude).feed(line.to_string().as_bytes(), 0)
        };
        let idle = user(" color=\"blue\">\n{\"type\":\"idle_notification\",\"from\":\"frente-c\"}\n");
        let [fim] = <[ChatEvent; 1]>::try_from(idle).unwrap();
        assert_eq!((fim.kind, fim.tool_use_id.as_deref()), (ChatKind::ToolResult, Some("task:teammate:frente-c")));
        let idle = user(" color=\"blue\">
{\"type\":\"idle_notification\",\"from\":\"frente-c\",\"timestamp\":\"2026-10-01T13:59:53.812Z\"}
");
        assert!(idle[0].ts.is_some_and(|t| (t - 1_790_863_193.812).abs() < 1e-3));

        let recado = user(" summary=\"x\">\nfecho a frente agora.\n");
        assert!(recado.iter().all(|e| e.kind == ChatKind::UserMsg));
        assert_eq!(recado.len(), 1);
        assert_eq!(recado[0].text.as_deref(), Some("[de: frente-c] [subagente] fecho a frente agora."));
        let from_lead = super::teammate_texts(Some(&json!("<teammate-message teammate_id=\"team-lead\">\nrevise\n</teammate-message>"))).unwrap().0;
        assert_eq!(from_lead, ["[de: team-lead] revise"]);
    }

    #[test]
    fn failed_result_carries_no_patch() {
        for failed in [json!(true), json!(1), json!("sim")] {
            let [ev] = <[ChatEvent; 1]>::try_from(parse(json!({"structuredPatch": [hunk()]}), vec![], failed))
                .unwrap();
            assert_eq!(ev.is_error, Some(true));
            assert_eq!(ev.patch, None);
        }
    }
}
    #[test]
    fn only_the_update_display_marks_a_thought_as_a_progress_update() {
        let marks = |display: Value| {
            let line = serde_json::json!({"type":"assistant", "uuid":"u", "thinkingDisplay":display,
                "message":{"role":"assistant","content":[{"type":"thinking","thinking":"Publicado."}]}});
            let [ev] = <[_; 1]>::try_from(crate::parse_claude_object(line.as_object().unwrap())).unwrap();
            assert_eq!(ev.kind, hangar_api::chat::ChatKind::Thinking);
            (ev.is_progress_update(), serde_json::to_value(&ev).unwrap().get("progress_update").cloned())
        };
        assert_eq!(marks(serde_json::json!("updates")), (true, Some(true.into())));
        assert_eq!(marks(serde_json::json!("summarized")), (false, None));
        assert_eq!(marks(Value::Null), (false, None));
    }

    #[test]
    fn imported_plain_text_assistant_is_the_same_event_as_a_text_block() {
        let line = |content: Value| serde_json::json!({"type":"assistant", "uuid":"transferred", "timestamp":"2026-01-01T00:03:00Z",
            "message":{"role":"assistant","content":content}});
        let string = line(serde_json::json!("antigo"));
        let blocks = line(serde_json::json!([{"type":"text","text":"antigo"}]));
        let events = |value: Value| crate::parse_claude_object(value.as_object().unwrap());
        assert_eq!(serde_json::to_value(events(string)).unwrap(), serde_json::to_value(events(blocks)).unwrap());
        assert!(events(line(serde_json::json!(" \n\t"))).is_empty());
    }
