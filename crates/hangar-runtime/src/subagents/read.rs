//! A leitura dos subagentes no disco, um leitor por layout, sem o estado do servidor.
use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use hangar_api::chat::{ChatEvent, ChatKind};
use regex::Regex;
use serde_json::{Map, Value, json};

use super::codex::{Stamp, stamp};
use crate::list::capped::{Capped, SESSION_CAP};
use crate::transcript::wire::{clip_for_wire, clip_page};
use crate::transcript::{LineParser, Provider, decode_line};

pub const LIST_TAIL: usize = 12;
pub const DETAIL_TAIL: usize = 40;

// ── leitura ───────────────────────────────────────────────────────────────────

/// Todos os subagentes da conversa, do mais recém-escrito pro mais antigo. Os do Codex saem de `codex::list_checked`.
pub fn list_subagents(provider: &str, jsonl: &Path) -> Vec<Map<String, Value>> {
    let mut out = Vec::new();
    if let Some((brain, conversation)) = agy_place(provider, jsonl) {
        let ids = hangar_antigravity::paths::subagent_ids(&brain, &conversation).unwrap_or_else(|error| {
            tracing::warn!(code = "agy_subagents_unreadable", kind = ?error.kind(), "subagents: pasta de subagentes do Antigravity ilegível");
            Vec::new()
        });
        let signals = if ids.is_empty() { AgyParentSignals::default() } else { agy_parent_signals(jsonl) };
        let statusline = if ids.is_empty() { None } else { read_agy_statusline(&brain, &conversation) };
        for id in ids {
            let descriptor = hangar_antigravity::paths::subagent_descriptor(&brain, &conversation, &id).unwrap_or_default();
            let killed = hangar_antigravity::paths::subagent_state(&brain, &conversation, &id).as_deref() == Some(AGY_KILLED);
            if let Some((mut agent, f)) = read_agent_agy(&brain, &descriptor, &id, LIST_TAIL, killed) {
                apply_agy_signals(&mut agent, &f, &id, killed, &signals, statusline.as_ref());
                out.push(agent);
            }
        }
    } else if let Some(root) = pi_agents_dir(provider, jsonl) {
        for task in sorted_dirs(&root) {
            let Some(run) = pi_run_dir(&task) else { continue };
            let id = file_name(&task);
            out.push(read_agent_pi(&task, &run, LIST_TAIL).unwrap_or_else(|| unreadable(&id, mtime(&run.join("session.jsonl")))));
        }
    } else if let Some(root) = kimi_agents_dir(jsonl) {
        for d in sorted_dirs(&root) {
            let id = file_name(&d);
            if id == "main" {
                continue;
            }
            out.push(read_agent_kimi(&d, LIST_TAIL).unwrap_or_else(|| unreadable(&id, mtime(&d.join("wire.jsonl")))));
        }
    } else {
        let mut files: Vec<PathBuf> = std::fs::read_dir(jsonl.with_extension("").join("subagents")).into_iter().flatten().flatten()
            .map(|e| e.path())
            .filter(|p| { let n = file_name(p); n.starts_with("agent-") && n.ends_with(".jsonl") })
            .collect();
        files.sort();
        for f in files {
            let id = claude_id(&f);
            out.push(read_agent_claude(&f, LIST_TAIL).unwrap_or_else(|| unreadable(&id, mtime(&f))));
        }
    }
    out.sort_by(|a, b| num(b, "mtime").total_cmp(&num(a, "mtime")));
    out
}

/// Onde o Claude, e o Hangar pelo OpenCode, gravam a conversa de um subagente.
pub fn claude_agent_file(jsonl: &Path, id: &str) -> PathBuf { jsonl.with_extension("").join("subagents").join(format!("agent-{id}.jsonl")) }

/// Um subagente com a cauda maior e, com `events != 0`, o transcript dele nos `ChatEvent` do chat.
/// Os do Codex saem de `codex::get_checked`.
/// None = não existe (404); arquivo existente e ilegível volta marcado `ilegivel`.
pub fn get_subagent(provider: &str, jsonl: &Path, agent_id: &str, events: i64) -> Option<Map<String, Value>> {
    let limit = usize::try_from(events.max(0)).unwrap_or(0);
    let (mut a, file, kind) = if let Some((brain, conversation)) = agy_place(provider, jsonl) {
        // A lista mostra o subagente mesmo com o descritor ilegível: o detalhe abre o mesmo.
        let ids = hangar_antigravity::paths::subagent_ids(&brain, &conversation)
            .map_err(|error| tracing::warn!(code = "agy_subagents_unreadable", kind = ?error.kind(), "subagents: pasta de subagentes do Antigravity ilegível")).ok()?;
        if !ids.iter().any(|id| id == agent_id) { return None; }
        let descriptor = hangar_antigravity::paths::subagent_descriptor(&brain, &conversation, agent_id).unwrap_or_default();
        let killed = hangar_antigravity::paths::subagent_state(&brain, &conversation, agent_id).as_deref() == Some(AGY_KILLED);
        let (mut agent, f) = read_agent_agy(&brain, &descriptor, agent_id, DETAIL_TAIL, killed)?;
        let signals = agy_parent_signals(jsonl);
        let statusline = read_agy_statusline(&brain, &conversation);
        apply_agy_signals(&mut agent, &f, agent_id, killed, &signals, statusline.as_ref());
        (agent, f, Layout::Agy)
    } else if let Some(root) = pi_agents_dir(provider, jsonl) {
        let task = child(&root, agent_id)?;
        let run = pi_run_dir(&task)?;
        let f = run.join("session.jsonl");
        (read_agent_pi(&task, &run, DETAIL_TAIL).unwrap_or_else(|| unreadable(agent_id, mtime(&f))), f, Layout::Pi)
    } else if let Some(root) = kimi_agents_dir(jsonl) {
        if agent_id == "main" {
            return None;
        }
        let d = child(&root, agent_id)?;
        let f = d.join("wire.jsonl");
        if !f.is_file() {
            return None;
        }
        (read_agent_kimi(&d, DETAIL_TAIL).unwrap_or_else(|| unreadable(agent_id, mtime(&f))), f, Layout::Kimi)
    } else {
        if agent_id.contains(['/', '\\']) || agent_id.contains(':') {
            return None;
        }
        let f = claude_agent_file(jsonl, agent_id);
        if !f.is_file() {
            return None;
        }
        (read_agent_claude(&f, DETAIL_TAIL).unwrap_or_else(|| unreadable(agent_id, mtime(&f))), f, Layout::Claude)
    };
    if a.contains_key("ilegivel") || events == 0 {
        return Some(a);
    }
    // Falha de leitura deixa a chave ausente: lista vazia diria "nenhuma ferramenta chamada".
    let page = if matches!(kind, Layout::Claude) { claude_events(&file, limit) } else { tail_events(&file, limit, kind).map(|ev| json!(clip_page(ev, None))) };
    if let Some(ev) = page {
        a.insert("events".into(), ev);
    }
    Some(a)
}

#[derive(Clone, Copy)]
pub enum Layout {
    Claude,
    Kimi,
    Pi,
    Agy,
}

/// Pasta filha de nome `id`, conferida pelo caminho resolvido: `..`, caminho absoluto, `D:x` e
/// symlink para fora da pasta não abrem nada.
pub fn child(base: &Path, id: &str) -> Option<PathBuf> {
    let d = base.join(id);
    let real = std::fs::canonicalize(&d).ok()?;
    (real.parent()? == std::fs::canonicalize(base).ok()?).then_some(d)
}

pub fn sorted_dirs(root: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(root).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    v.sort();
    v
}

pub fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

pub fn claude_id(f: &Path) -> String {
    let stem = f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    stem.strip_prefix("agent-").map(str::to_owned).unwrap_or(stem)
}

pub fn mtime(f: &Path) -> f64 {
    f.metadata().and_then(|m| m.modified()).ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0.0, |d| d.as_secs_f64())
}

pub fn num(a: &Map<String, Value>, k: &str) -> f64 {
    a.get(k).and_then(Value::as_f64).unwrap_or(0.0)
}

/// Linhas JSON-objeto do arquivo, uma por vez: o transcript inteiro em `Value` custava várias
/// vezes o tamanho dele. None se não abriu; item None = falha de leitura no meio (já registrada).
pub fn objects(f: &Path) -> Option<impl Iterator<Item = Option<Map<String, Value>>>> {
    let file = File::open(f).map_err(|e| tracing::warn!("subagents: não consegui ler {}: {e}", f.display())).ok()?;
    let shown = f.display().to_string();
    Some(BufReader::new(file).split(b'\n').filter_map(move |line| match line {
        Err(e) => {
            tracing::warn!("subagents: não consegui ler {shown}: {e}");
            Some(None)
        }
        Ok(line) => match decode_line(&line) {
            Some(Value::Object(o)) => Some(Some(o)),
            _ => None,
        },
    }))
}

pub fn s<'a>(o: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    o.get(k).and_then(Value::as_str)
}

pub fn chars(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

/// Texto de um `content` (string ou lista de blocos `text`).
pub fn text_of(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(t)) => t.clone(),
        Some(Value::Array(blocks)) => blocks.iter().filter_map(Value::as_object)
            .filter(|b| s(b, "type") == Some("text"))
            .map(|b| s(b, "text").unwrap_or("")).collect::<Vec<_>>().join(" ").trim().to_owned(),
        _ => String::new(),
    }
}

/// Uma linha curta do que a tool está tocando: caminho, comando ou padrão.
pub fn tool_target(name: &str, input: Option<&Value>) -> String {
    let Some(inp) = input.and_then(Value::as_object) else { return String::new() };
    for k in ["file_path", "path", "notebook_path"] {
        if let Some(v) = s(inp, k) {
            return v.to_owned();
        }
    }
    // Case-fold: o Pi chama a tool de `bash`.
    if name.eq_ignore_ascii_case("bash") {
        return s(inp, "command").unwrap_or("").to_owned();
    }
    if matches!(name, "exec_command" | "functions.exec_command") {
        return s(inp, "cmd").unwrap_or("").to_owned();
    }
    ["pattern", "query", "url", "prompt", "description"].iter().find_map(|k| s(inp, k)).unwrap_or("").to_owned()
}

/// O que as três leituras acumulam, no mesmo dicionário de saída.
#[derive(Clone, Default)]
pub struct Acc {
    pub prompt: Option<String>,
    pub agent_type: Option<String>,
    pub tools: Vec<(String, usize)>,
    pub calls: Vec<Value>,
    pub last_text: String,
    pub started: String,
    pub updated: String,
}

impl Acc {
    pub fn when(&mut self, ts: String) {
        if self.started.is_empty() {
            self.started = ts.clone();
        }
        self.updated = ts;
    }

    pub fn call(&mut self, name: &str, input: Option<&Value>) {
        match self.tools.iter_mut().find(|(n, _)| n == name) {
            Some((_, c)) => *c += 1,
            None => self.tools.push((name.to_owned(), 1)),
        }
        self.calls.push(json!({"name": name, "target": chars(&tool_target(name, input), 200)}));
    }

    pub fn into_map(mut self, id: &str, mtime: f64, tail: usize) -> Map<String, Value> {
        // Estável: empate fica na ordem em que a tool apareceu, como o `sorted` do Python.
        self.tools.sort_by_key(|(_, c)| std::cmp::Reverse(*c));
        let total: usize = self.tools.iter().map(|(_, c)| c).sum();
        let recent = self.calls.split_off(self.calls.len().saturating_sub(tail));
        let Value::Object(m) = json!({
            "agentId": id, "agentType": self.agent_type, "prompt": self.prompt,
            "startedAt": self.started, "updatedAt": self.updated, "mtime": mtime,
            "toolCalls": total,
            "tools": self.tools.iter().map(|(n, c)| json!({"name": n, "count": c})).collect::<Vec<_>>(),
            "recent": recent, "lastText": chars(&self.last_text, 2000),
        }) else { unreachable!() };
        m
    }
}

/// Subagente que existe mas não deu pra ler agora: aparece marcado em vez de sumir da lista.
pub fn unreadable(id: &str, mtime: f64) -> Map<String, Value> {
    let Value::Object(m) = json!({"agentId": id, "agentType": null, "prompt": null, "startedAt": "", "updatedAt": "",
        "mtime": mtime, "toolCalls": 0, "tools": [], "recent": [], "lastText": "", "ilegivel": true}) else { unreachable!() };
    m
}

// ── Claude ────────────────────────────────────────────────────────────────────

pub const FORK_DIRECTIVE: &str = "\nYour directive: ";
pub static TEAMMATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)^\s*<teammate-message\b[^>]*>\n?(.*?)\n?</teammate-message>\s*$").unwrap());

pub type FileStamp = (std::time::SystemTime, u64);
pub type ClaudeStamp = (Stamp, Option<FileStamp>);

/// Teto de entradas nos caches de resumo de subagentes: sessões ativas acumulam dezenas de subagentes.
pub const SUBAGENT_CAP: usize = SESSION_CAP * 4;

pub fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = path.metadata().ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

pub fn system_time_secs(t: std::time::SystemTime) -> f64 {
    t.duration_since(std::time::UNIX_EPOCH).ok().map_or(0.0, |d| d.as_secs_f64())
}

/// Resumo por (arquivo, cauda); a lista é pedida a cada 5 s enquanto a sessão trabalha e só o
/// arquivo que cresceu precisa ser relido.
pub static CLAUDE_AGENTS: LazyLock<Mutex<Capped<(PathBuf, usize), (ClaudeStamp, Map<String, Value>)>>> =
    LazyLock::new(|| Mutex::new(Capped::new(SUBAGENT_CAP)));

pub fn read_agent_claude(f: &Path, tail: usize) -> Option<Map<String, Value>> {
    let stamp = stamp(f).map(|main| (main, file_stamp(&f.with_extension("meta.json"))));
    let key = (f.to_path_buf(), tail);
    if let Some(stamp) = stamp
        && let Some((seen, agent)) = CLAUDE_AGENTS.lock().unwrap_or_else(PoisonError::into_inner).get(&key)
        && *seen == stamp
    {
        return Some(agent.clone());
    }
    let agent = parse_agent_claude(f, tail)?;
    if let Some(stamp) = stamp {
        CLAUDE_AGENTS.lock().unwrap_or_else(PoisonError::into_inner).insert(key, (stamp, agent.clone()));
    }
    Some(agent)
}

/// Bytes do fim do trecho lido que são conferidos na volta. As linhas do Claude terminam quase iguais (pasta, sessão,
/// versão): a folga alcança o `uuid` e o horário, que mudam em cada uma.
const PROOF: usize = 4096;

/// Onde a leitura de um arquivo que só cresce parou, sempre no fim de uma linha inteira.
#[derive(Default)]
struct Cursor {
    stamp: Stamp,
    offset: u64,
    proof: Vec<u8>,
}

impl Cursor {
    /// O arquivo aberto onde a leitura parou, e se ela recomeça do zero. Continua só com a prova de que ele apenas
    /// cresceu: mesmo nascimento (outro arquivo no lugar tem o seu), maior que antes (mudar sem crescer é regravação) e
    /// os mesmos bytes antes da posição (cortado ou regravado no lugar e já maior).
    fn open(&mut self, f: &Path) -> std::io::Result<(BufReader<File>, bool)> {
        let mut file = File::open(f)?;
        let meta = file.metadata()?;
        let now: Stamp = (meta.modified().ok(), meta.len(), meta.created().ok());
        let mut found = vec![0; self.proof.len()];
        let grew = now.2 == self.stamp.2 && (now == self.stamp || now.1 > self.stamp.1)
            && file.seek(SeekFrom::Start(self.offset - found.len() as u64)).is_ok()
            && file.read_exact(&mut found).is_ok()
            && found == self.proof;
        if !grew {
            *self = Self::default();
            file.rewind()?;
        }
        self.stamp = now;
        Ok((BufReader::new(file), !grew))
    }

    /// A próxima linha inteira em `line`, sem o `\n`, e o byte onde ela começa. No fim devolve None e deixa em `line`
    /// o que ainda não terminou, sem avançar.
    fn next_line(&mut self, reader: &mut BufReader<File>, line: &mut Vec<u8>) -> std::io::Result<Option<u64>> {
        line.clear();
        let read = reader.read_until(b'\n', line)?;
        if line.last() != Some(&b'\n') {
            return Ok(None);
        }
        let kept = &line[read.saturating_sub(PROOF)..];
        let spare = (self.proof.len() + kept.len()).saturating_sub(PROOF);
        self.proof.drain(..spare);
        self.proof.extend_from_slice(kept);
        line.pop();
        let at = self.offset;
        self.offset += read as u64;
        Ok(Some(at))
    }
}

fn unread(f: &Path, e: &std::io::Error) {
    tracing::warn!("subagents: não consegui ler {}: {e}", f.display());
}

/// Extrai o identificador alfanumérico logo após um marcador no texto de resultado de ferramenta.
pub fn word_after<'a>(text: &'a str, marker: &str) -> Option<&'a str> {
    let rest = text[text.find(marker)? + marker.len()..].trim_start();
    let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')).unwrap_or(rest.len());
    (end > 0).then(|| &rest[..end])
}

/// Só o `<summary>` indica espera interina: `<result>` de uma conclusão pode citar a frase.
pub fn is_waiting_notification(notification: &str) -> bool {
    notification.split_once("<summary>")
        .and_then(|(_, rest)| rest.split_once("</summary>"))
        .is_some_and(|(summary, _)| summary.contains("is waiting on its own background work"))
}

/// Rastreia tarefas em segundo plano abertas pelo próprio subagente Claude para não marcá-lo como
/// encerrado enquanto espera o próprio trabalho de fundo.
pub fn track_claude_bg_user(r: &Map<String, Value>, content: Option<&Value>, bg_pending: &mut HashSet<String>, open_bg: &mut HashSet<String>) {
    if let Some(Value::Array(blocks)) = content {
        for b in blocks.iter().filter_map(Value::as_object).filter(|b| s(b, "type") == Some("tool_result")) {
            let Some(tuid) = s(b, "tool_use_id") else { continue };
            if !bg_pending.remove(tuid) { continue; }
            let result_text = text_of(b.get("content"));
            let launched = r.get("toolUseResult").and_then(Value::as_object).and_then(|res| {
                s(res, "backgroundTaskId").or_else(|| (s(res, "status") == Some("async_launched")).then(|| s(res, "agentId")).flatten())
            }).or_else(|| word_after(&result_text, "Command running in background with ID:"))
              .or_else(|| result_text.contains("Async agent launched").then(|| word_after(&result_text, "agentId:")).flatten());
            if let Some(id) = launched { open_bg.insert(id.to_owned()); }
        }
    }
    let full = text_of(content);
    let mut rest = full.as_str();
    while let Some((_, after_open)) = rest.split_once("<task-notification>") {
        let (block, tail) = after_open.split_once("</task-notification>").unwrap_or((after_open, ""));
        rest = tail;
        if is_waiting_notification(block) { continue; }
        if let Some((_, after_id)) = block.split_once("<task-id>")
            && let Some((id, _)) = after_id.split_once("</task-id>")
        {
            open_bg.remove(id.trim());
        }
    }
}

/// O que o resumo acumula linha a linha, sem o que vem de fora do transcript (`.meta.json`, data do arquivo).
#[derive(Clone, Default)]
struct ClaudeFold {
    acc: Acc,
    failed: bool,
    model: Option<String>,
    interrupted: Option<Option<String>>,
    bg_pending: HashSet<String>,
    open_bg: HashSet<String>,
    /// `Some(None)`: acabou numa linha sem horário, e vale a data do arquivo na hora de mostrar.
    turn_ended: Option<Option<String>>,
}

impl ClaudeFold {
    fn feed(&mut self, r: &Map<String, Value>) {
        if let Some(ts) = s(r, "timestamp") {
            self.acc.when(ts.to_owned());
        }
        let message = r.get("message").and_then(Value::as_object);
        let content = message.and_then(|m| m.get("content"));
        let kind = s(r, "type");
        if matches!(kind, Some("user" | "assistant")) {
            self.interrupted = (kind == Some("user") && text_of(content).starts_with("[Request interrupted by user"))
                .then(|| s(r, "timestamp").map(str::to_owned));
        }
        if kind == Some("user") {
            self.turn_ended = None;
            track_claude_bg_user(r, content, &mut self.bg_pending, &mut self.open_bg);
        }
        if kind == Some("assistant") {
            // Erro de API gravado como última resposta (529, 429); resposta normal depois desfaz.
            self.failed = r.get("isApiErrorMessage") == Some(&Value::Bool(true));
            // Erro de API vem com modelo `<synthetic>`: não é quem respondeu.
            if let Some(m) = message.and_then(|m| s(m, "model")).filter(|m| !m.is_empty() && *m != "<synthetic>") {
                self.model = Some(m.to_owned());
            }
        }
        if kind == Some("user") && self.acc.prompt.is_none() {
            let mut t = text_of(content);
            if !t.is_empty() {
                if t.trim_start().starts_with("<fork-boilerplate>") && t.contains(FORK_DIRECTIVE) {
                    t = t.split_once(FORK_DIRECTIVE).map(|(_, d)| d.trim().to_owned()).unwrap_or(t);
                } else if let Some(m) = TEAMMATE.captures(&t).and_then(|c| c.get(1)) {
                    t = m.as_str().trim().to_owned();
                }
                self.acc.prompt = Some(t);
            }
        } else if kind == Some("assistant") {
            let mut has_tool_use = false;
            if let Some(Value::Array(blocks)) = content {
                for b in blocks.iter().filter_map(Value::as_object) {
                    match s(b, "type") {
                        Some("tool_use") => {
                            has_tool_use = true;
                            let name = s(b, "name").filter(|n| !n.is_empty()).unwrap_or("?");
                            if matches!(name, "Bash" | "Agent")
                                && b.get("input").and_then(Value::as_object).and_then(|i| i.get("run_in_background")) == Some(&Value::Bool(true))
                                && let Some(id) = s(b, "id")
                            {
                                self.bg_pending.insert(id.to_owned());
                            }
                            // O `Poll` só espera pelo script: não é ação do subagente.
                            if name != "Poll" { self.acc.call(name, b.get("input")); }
                            if self.acc.calls.len() > DETAIL_TAIL { self.acc.calls.remove(0); }
                        }
                        Some("text") => {
                            let t = s(b, "text").unwrap_or("").trim();
                            if !t.is_empty() {
                                self.acc.last_text = t.to_owned();
                            }
                        }
                        _ => {}
                    }
                }
            }
            let stop = message.and_then(|m| s(m, "stop_reason"));
            if !self.failed && !has_tool_use && self.open_bg.is_empty() && matches!(stop, Some("end_turn" | "stop_sequence" | "max_tokens" | "refusal")) {
                self.turn_ended = Some(s(r, "timestamp").map(str::to_owned));
            } else {
                self.turn_ended = None;
            }
        }
    }
}

type ClaudeRead = Arc<Mutex<(Cursor, ClaudeFold)>>;

/// Uma trava por arquivo: o pedido simultâneo do mesmo subagente espera a leitura em curso e aproveita o que ela leu;
/// o de outro não espera.
static CLAUDE_READS: LazyLock<Mutex<Capped<PathBuf, ClaudeRead>>> = LazyLock::new(|| Mutex::new(Capped::new(SUBAGENT_CAP)));

/// Lê só o que o arquivo cresceu desde a última vez. `tail` vai até `DETAIL_TAIL`, o que o acumulado guarda.
pub fn parse_agent_claude(f: &Path, tail: usize) -> Option<Map<String, Value>> {
    let read = {
        let mut reads = CLAUDE_READS.lock().unwrap_or_else(PoisonError::into_inner);
        let known = reads.get(f).cloned();
        known.unwrap_or_else(|| {
            let read = ClaudeRead::default();
            reads.insert(f.to_path_buf(), Arc::clone(&read));
            read
        })
    };
    let mut line = Vec::new();
    let mut fold = {
        let mut read = read.lock().unwrap_or_else(PoisonError::into_inner);
        let (cursor, fold) = &mut *read;
        let (mut reader, restarted) = cursor.open(f).map_err(|e| unread(f, &e)).ok()?;
        if restarted { *fold = ClaudeFold::default(); }
        while cursor.next_line(&mut reader, &mut line).map_err(|e| unread(f, &e)).ok()?.is_some() {
            if let Some(Value::Object(r)) = decode_line(&line) { fold.feed(&r); }
        }
        fold.clone()
    };
    // A última linha ainda sem `\n` aparece, mas só entra no acumulado quando terminar.
    if let Some(Value::Object(r)) = decode_line(&line) { fold.feed(&r); }
    let ClaudeFold { mut acc, failed, model, interrupted, turn_ended, .. } = fold;
    let meta = std::fs::read(f.with_extension("meta.json")).ok().and_then(|b| decode_line(&b));
    acc.agent_type = meta.as_ref().and_then(|m| m.get("agentType")).and_then(Value::as_str).map(str::to_owned);
    let mut m = acc.into_map(&claude_id(f), mtime(f), tail);
    // A frase curta que o agente deu ao lançar: o pedido inteiro raramente abre dizendo o que fazer.
    if let Some(description) = meta.as_ref().and_then(|m| m.get("description")).and_then(Value::as_str) {
        m.insert("description".into(), json!(description));
    }
    // Lançado por outro subagente: a conversa do pai nunca traz a chamada dele.
    if let Some(parent) = meta.as_ref().and_then(|m| m.get("parentAgentId")).and_then(Value::as_str) {
        m.insert("parentAgentId".into(), json!(parent));
    }
    // Só a falha: quem diz que terminou é o tool_result no transcript do pai.
    m.insert("failed".into(), Value::Bool(failed));
    // Interrompido não manda aviso ao pai: sem isto o agente ficaria "rodando" para sempre.
    if let Some(ended) = interrupted {
        m.insert("state".into(), json!("failed"));
        m.insert("endedAt".into(), json!(ended));
    } else if let Some(ended) = finished_in_meta(f, meta.as_ref()) {
        m.insert("state".into(), json!("finished"));
        m.insert("endedAt".into(), json!(ended));
    } else if let Some(ended) = turn_ended {
        m.insert("state".into(), json!("finished"));
        m.insert("endedAt".into(), json!(ended.unwrap_or_else(|| ms_iso(Some(&json!(mtime(f) * 1000.0))))));
    }
    if let Some(model) = model { m.insert("model".into(), Value::String(model)); }
    Some(m)
}

/// O Claude Code regrava o `.meta.json` com `finished` no fim de cada execução, e o agente lançado de dentro de
/// um script não avisa o fim ao plugin nem ao runtime. Escrita do agente depois disso é retomada.
pub fn finished_in_meta(f: &Path, meta: Option<&Value>) -> Option<String> {
    if meta?.get("finished") != Some(&Value::Bool(true)) { return None; }
    let done = f.with_extension("meta.json").metadata().and_then(|m| m.modified()).ok()?;
    let wrote = f.metadata().and_then(|m| m.modified()).ok()?;
    // A última linha do agente chega ao disco logo depois do `.meta.json`.
    (wrote <= done + Duration::from_secs(2))
        .then(|| chrono::DateTime::<chrono::Utc>::from(done).to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
}

/// Eventos guardados de cada detalhe, qualquer que seja a página pedida: "mostrar anteriores" pede 200, 400, 600… e não
/// pode reler o arquivo a cada passo. Página maior que isto é lida inteira a cada pedido, como antes.
const CACHED_EVENTS: usize = 1000;
/// Detalhes guardados: cada um segura até `CACHED_EVENTS` na memória, e poucos ficam abertos ao mesmo tempo.
const CACHED_DETAILS: usize = 4;

struct ClaudeDetail {
    cursor: Cursor,
    parser: LineParser,
    /// Os últimos `CACHED_EVENTS`, já como vão para o aparelho.
    events: VecDeque<ChatEvent>,
    /// Tem recado de outra sessão: o nome dela vem de fora do arquivo e pode mudar, então a página é refeita a cada pedido.
    live_names: bool,
}

thread_local! { static PEER_ASKED: Cell<bool> = const { Cell::new(false) } }

/// No lugar de quem troca o pid pelo nome vivo: só anota que o leitor precisou do nome. O evento sem ele não é mostrado.
fn note_peer(_pid: i64) -> Option<String> {
    PEER_ASKED.set(true);
    None
}

impl ClaudeDetail {
    fn new() -> Self {
        let parser = LineParser::new(Provider::Claude).with_peer_resolver(note_peer);
        Self { cursor: Cursor::default(), parser, events: VecDeque::new(), live_names: false }
    }

    /// Lê o que o arquivo cresceu e devolve o que ainda não terminou em `\n`.
    fn grow(&mut self, f: &Path) -> std::io::Result<Vec<u8>> {
        let (mut reader, restarted) = self.cursor.open(f)?;
        if restarted { *self = Self { cursor: std::mem::take(&mut self.cursor), ..Self::new() }; }
        let mut line = Vec::new();
        while let Some(at) = self.cursor.next_line(&mut reader, &mut line)? {
            for mut ev in self.parser.feed(&line, at) {
                crate::transcript::finish(&mut ev);
                if self.events.len() == CACHED_EVENTS { self.events.pop_front(); }
                self.events.push_back(clip_for_wire(ev, None));
            }
            self.live_names |= PEER_ASKED.take();
        }
        Ok(line)
    }
}

/// Do usado há mais tempo ao mais recente.
static CLAUDE_DETAILS: Mutex<Vec<(PathBuf, Arc<Mutex<ClaudeDetail>>)>> = Mutex::new(Vec::new());

/// A mesma página de `tail_events` já cortada para o aparelho, lendo só o que o arquivo cresceu. A primeira abertura lê
/// o arquivo inteiro: o descarte de linha regravada depende de todas as anteriores.
fn claude_events(f: &Path, limit: usize) -> Option<Value> {
    let whole = || tail_events(f, limit, Layout::Claude).map(|ev| json!(clip_page(ev, None)));
    if limit == 0 || limit > CACHED_EVENTS {
        return whole();
    }
    let detail = {
        let mut open = CLAUDE_DETAILS.lock().unwrap_or_else(PoisonError::into_inner);
        let entry = match open.iter().position(|(path, _)| path == f) {
            Some(i) => open.remove(i),
            None => (f.to_path_buf(), Arc::new(Mutex::new(ClaudeDetail::new()))),
        };
        let detail = Arc::clone(&entry.1);
        open.push(entry);
        if open.len() > CACHED_DETAILS { open.remove(0); }
        detail
    };
    let mut detail = detail.lock().unwrap_or_else(PoisonError::into_inner);
    let line = detail.grow(f).map_err(|e| unread(f, &e)).ok()?;
    // Linha completa ainda sem `\n` aparece, e o leitor guardado não tem como desfazê-la depois.
    if detail.live_names || matches!(decode_line(&line), Some(Value::Object(_))) {
        drop(detail);
        return whole();
    }
    Some(json!(detail.events.iter().skip(detail.events.len().saturating_sub(limit)).collect::<Vec<_>>()))
}

// ── Kimi ──────────────────────────────────────────────────────────────────────

/// A pasta `brain` e a conversa de uma sessão Antigravity: os subagentes moram em
/// `brain/<conversa>/.system_generated/subagents/<id>.json`, cada um com conversa própria em `brain/<id>`.
pub fn agy_place(provider: &str, jsonl: &Path) -> Option<(PathBuf, String)> {
    if provider != "antigravity" { return None; }
    hangar_antigravity::paths::place_of_transcript(jsonl)
}

/// O subagente pelo leitor do chat: o pedido é o primeiro recado do principal. O arquivo do `agy` mantém
/// `SUBAGENT_STATE_ALIVE` mesmo quando o subagente terminou o turno ou foi cancelado pelo pai; o fim vem do
/// próprio transcript (`PLANNER_RESPONSE` DONE sem pendências), do cancelamento forçado no pai, do erro ou de `KILLED`.
/// `None` só para id que não é UUID; transcript que não abre volta marcado `ilegivel`.
pub const AGY_ALIVE: &str = "SUBAGENT_STATE_ALIVE";
pub const AGY_KILLED: &str = "SUBAGENT_STATE_KILLED";
/// Marcas de leitura rápida antes de decodificar a linha: o principal tem milhares de passos.
pub const AGY_DIED_MARK: &[u8] = b"encountered an error";
pub const AGY_FORCE_CANCEL_MARK: &[u8] = b"All your subagents and background tasks have been stopped due to user force cancellation";

/// Folga entre o aviso do sistema e a última escrita do subagente que morreu.
pub const AGY_REVIVED_AFTER_SECS: f64 = 60.0;
/// Folga curta para o último flush do subagente ao receber o cancelamento forçado do pai.
pub const AGY_CANCEL_FLUSH_SECS: f64 = 5.0;
/// Retrato da statusline só decide se for mais recente que a última escrita do subagente.
pub const AGY_STATUSLINE_GRACE_SECS: f64 = 2.0;

#[derive(Clone, Default)]
pub struct AgyParentSignals {
    pub died: HashMap<String, f64>,
    pub last_force_cancel_at: Option<f64>,
}

pub static AGY_PARENT_SIGNALS: LazyLock<Mutex<Capped<PathBuf, (FileStamp, AgyParentSignals)>>> =
    LazyLock::new(|| Mutex::new(Capped::new(SESSION_CAP)));

pub fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

/// Sinais do transcript do principal sobre subagentes: morte por erro (cota, rede) e cancelamento forçado em bloco.
pub fn agy_parent_signals(parent: &Path) -> AgyParentSignals {
    let stamp = file_stamp(parent);
    if let Some(stamp) = stamp
        && let Some((seen, signals)) = AGY_PARENT_SIGNALS.lock().unwrap_or_else(PoisonError::into_inner).get(parent)
        && *seen == stamp
    {
        return signals.clone();
    }
    let file = match File::open(parent) {
        Ok(file) => file,
        Err(error) => {
            tracing::warn!(code = "agy_parent_unreadable", kind = ?error.kind(), "subagents: transcript do principal do Antigravity ilegível");
            return AgyParentSignals::default();
        }
    };
    let mut signals = AgyParentSignals::default();
    let mut complete = true;
    let fallback_mtime = stamp.map_or_else(|| mtime(parent), |(t, _)| system_time_secs(t));
    for line in BufReader::new(file).split(b'\n') {
        let line = match line {
            Ok(line) => line,
            Err(error) => {
                tracing::warn!(code = "agy_parent_unreadable", kind = ?error.kind(), "subagents: leitura do transcript do principal do Antigravity parou");
                complete = false;
                break;
            }
        };
        let has_died = contains_bytes(&line, AGY_DIED_MARK);
        let has_cancel = contains_bytes(&line, AGY_FORCE_CANCEL_MARK);
        if !has_died && !has_cancel { continue; }
        let Some(value) = decode_line(&line).filter(|value| value["type"] == "SYSTEM_MESSAGE") else { continue };
        let parsed_at = value["created_at"].as_str()
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
            .map(|t| t.timestamp_millis() as f64 / 1000.0);
        if has_died && let Some(id) = value["content"].as_str().and_then(crate::transcript::agy_failed_subagent) {
            signals.died.insert(id, parsed_at.unwrap_or(0.0));
        }
        if has_cancel && value["content"].as_str().is_some_and(crate::transcript::agy_is_force_cancellation) {
            let at = parsed_at.unwrap_or(fallback_mtime);
            signals.last_force_cancel_at = Some(signals.last_force_cancel_at.map_or(at, |prev| prev.max(at)));
        }
    }
    if complete && let Some(stamp) = stamp {
        AGY_PARENT_SIGNALS.lock().unwrap_or_else(PoisonError::into_inner).insert(parent.to_path_buf(), (stamp, signals.clone()));
    }
    signals
}

/// O agy revive o subagente morto quando o principal lhe manda outra mensagem: escrita bem depois do aviso é vida.
/// Um erro relatado depois de um turno concluído (ex.: falha ao tentar reviver) sobrescreve o `finished` anterior,
/// salvo quando o subagente foi explicitamente encerrado (`KILLED`).
pub fn mark_died(agent: &mut Map<String, Value>, transcript: &Path, died_at: f64, killed: bool) {
    if killed { return; }
    let mt = mtime(transcript);
    if mt > died_at + AGY_REVIVED_AFTER_SECS { return; }
    if agent.get("state").and_then(Value::as_str) == Some("finished") && died_at <= mt + 1.0 { return; }
    agent.insert("state".into(), json!("failed"));
    if died_at > 0.0 {
        agent.insert("endedAt".into(), json!(ms_iso(Some(&json!(died_at * 1000.0)))));
    }
}

/// Cancelamento forçado encerra todos os subagentes sem trocar o JSON para `KILLED`; escrita posterior indica revivificação.
pub fn mark_force_cancelled(agent: &mut Map<String, Value>, transcript: &Path, cancelled_at: f64) {
    if matches!(agent.get("state").and_then(Value::as_str), Some("finished" | "failed")) { return; }
    let mt = mtime(transcript);
    if mt > cancelled_at + AGY_CANCEL_FLUSH_SECS { return; }
    let end_ts = if cancelled_at > 0.0 { cancelled_at } else { mt };
    agent.insert("state".into(), json!("finished"));
    agent.insert("endedAt".into(), json!(ms_iso(Some(&json!(end_ts * 1000.0)))));
}

pub fn read_agy_statusline(brain: &Path, conversation: &str) -> Option<(f64, Value)> {
    let data = brain.parent()?;
    let path = hangar_antigravity::status::path(data, conversation)?;
    let status_mtime = mtime(&path);
    let snapshot = hangar_antigravity::status::read(data, conversation)?;
    Some((status_mtime, snapshot))
}

/// A statusline traz subagentes só por `role` (sem UUID): só afirma desfecho quando mais nova que a escrita
/// do subagente e nenhum item com o mesmo `role` consta como `running`.
pub fn agy_statusline_state(role: &str, sub_mtime: f64, status_mtime: f64, snapshot: &Value) -> Option<&'static str> {
    if role.trim().is_empty() || status_mtime <= sub_mtime + AGY_STATUSLINE_GRACE_SECS { return None; }
    let matches: Vec<&str> = snapshot["subagents"].as_array().into_iter().flatten()
        .filter(|sub| sub["role"].as_str() == Some(role))
        .filter_map(|sub| sub["status"].as_str())
        .collect();
    if matches.is_empty() || matches.iter().any(|st| *st == "running") { return None; }
    Some(if matches.iter().all(|st| *st == "failed") { "failed" } else { "finished" })
}

pub fn mark_agy_statusline(agent: &mut Map<String, Value>, transcript: &Path, status_mtime: f64, snapshot: &Value) {
    if matches!(agent.get("state").and_then(Value::as_str), Some("finished" | "failed")) { return; }
    let sub_mtime = mtime(transcript);
    let Some(role) = agent.get("nickname").and_then(Value::as_str) else { return };
    let Some(state) = agy_statusline_state(role, sub_mtime, status_mtime, snapshot) else { return };
    agent.insert("state".into(), json!(state));
    agent.insert("endedAt".into(), json!(ms_iso(Some(&json!(sub_mtime * 1000.0)))));
}

pub fn apply_agy_signals(
    agent: &mut Map<String, Value>,
    transcript: &Path,
    id: &str,
    killed: bool,
    signals: &AgyParentSignals,
    statusline: Option<&(f64, Value)>,
) {
    if let Some(at) = signals.died.get(id) { mark_died(agent, transcript, *at, killed); }
    if let Some(at) = signals.last_force_cancel_at { mark_force_cancelled(agent, transcript, at); }
    if let Some((status_mtime, snapshot)) = statusline { mark_agy_statusline(agent, transcript, *status_mtime, snapshot); }
}

#[derive(Clone)]
pub struct AgyCached {
    pub base: Map<String, Value>,
    pub errored: bool,
    pub completed: bool,
    pub ended_at: Option<String>,
    pub mtime: f64,
}

pub static AGY_AGENTS: LazyLock<Mutex<Capped<(PathBuf, usize), (FileStamp, AgyCached)>>> =
    LazyLock::new(|| Mutex::new(Capped::new(SUBAGENT_CAP)));

pub fn parse_agent_agy(f: &Path, id: &str, tail: usize, file_mtime: f64) -> Option<AgyCached> {
    let file = File::open(f).ok()?;
    let mut stream = crate::transcript::AgyStream::for_transcript(Some(f));
    let mut acc = Acc::default();
    let mut errored = false;
    let mut turn_done = false;
    let mut step_running = false;
    let mut pending_calls: usize = 0;
    let mut open_bg: HashSet<String> = HashSet::new();
    let mut ended_at: Option<String> = None;
    for line in BufReader::new(file).split(b'\n') {
        let line = line.ok()?;
        let Some(value) = decode_line(&line) else { continue };
        let kind = value["type"].as_str();
        let status = value["status"].as_str();
        errored = kind == Some("ERROR_MESSAGE");
        for ev in stream.feed(&value) {
            if let Some(ts) = ev.ts { acc.when(ms_iso(Some(&json!(ts * 1000.0)))); }
            match ev.kind {
                ChatKind::UserMsg if acc.prompt.is_none() => {
                    let main = format!("[de: {}] ", crate::transcript::AGY_MAIN_SENDER);
                    acc.prompt = ev.text.as_deref().map(|t| t.strip_prefix(main.as_str()).unwrap_or(t).to_owned());
                }
                ChatKind::ToolUse => acc.call(ev.tool_name.as_deref().unwrap_or("?"), ev.tool_input.map(Value::Object).as_ref()),
                ChatKind::AssistantMsg => if let Some(text) = ev.text.as_deref().map(str::trim).filter(|t| !t.is_empty()) { acc.last_text = text.to_owned(); },
                ChatKind::ToolResult => {
                    if let Some(bg_id) = ev.bg_agent_id.as_deref() {
                        open_bg.insert(bg_id.to_owned());
                    }
                    if let Some(task) = ev.result.as_deref().and_then(|res| res.strip_prefix("Command running in background with ID: ")) {
                        open_bg.insert(task.trim().to_owned());
                    }
                    if let Some(task) = ev.tool_use_id.as_deref().and_then(|tid| tid.strip_prefix("task:")) {
                        open_bg.remove(task);
                    }
                }
                _ => {}
            }
        }
        if matches!(status, Some("RUNNING" | "PENDING")) {
            step_running = true;
            turn_done = false;
        } else {
            step_running = false;
            match kind {
                Some("USER_INPUT" | "CHECKPOINT" | "ERROR_MESSAGE") => {
                    pending_calls = 0;
                    turn_done = false;
                }
                Some("SYSTEM_MESSAGE") => {
                    let content = value["content"].as_str().unwrap_or("");
                    // Mensagem de alta prioridade (pedido novo ou retomada pelo pai) inicia turno novo.
                    if content.contains("[Message]") && !content.contains("priority=MESSAGE_PRIORITY_LOW") {
                        pending_calls = 0;
                        turn_done = false;
                    }
                }
                Some("PLANNER_RESPONSE") => {
                    let calls = value["tool_calls"].as_array().map_or(0, Vec::len);
                    pending_calls = calls;
                    if calls == 0 && status == Some("DONE") && open_bg.is_empty() {
                        turn_done = true;
                        ended_at = value["created_at"].as_str().map(str::to_owned);
                    } else {
                        turn_done = false;
                    }
                }
                Some("GENERIC" | "RUN_COMMAND") => {
                    pending_calls = pending_calls.saturating_sub(1);
                    turn_done = false;
                }
                _ => {}
            }
        }
    }
    let completed = turn_done && !step_running && pending_calls == 0 && open_bg.is_empty();
    Some(AgyCached { base: acc.into_map(id, file_mtime, tail), errored, completed, ended_at, mtime: file_mtime })
}

pub fn read_cached_agy(f: &Path, id: &str, tail: usize) -> Option<AgyCached> {
    let stamp = file_stamp(f);
    let key = (f.to_path_buf(), tail);
    if let Some(stamp) = stamp
        && let Some((seen, parsed)) = AGY_AGENTS.lock().unwrap_or_else(PoisonError::into_inner).get(&key)
        && *seen == stamp
    {
        return Some(parsed.clone());
    }
    let file_mtime = stamp.map_or_else(|| mtime(f), |(t, _)| system_time_secs(t));
    let parsed = parse_agent_agy(f, id, tail, file_mtime)?;
    if let Some(stamp) = stamp {
        AGY_AGENTS.lock().unwrap_or_else(PoisonError::into_inner).insert(key, (stamp, parsed.clone()));
    }
    Some(parsed)
}

pub fn read_agent_agy(brain: &Path, descriptor: &Value, id: &str, tail: usize, killed: bool) -> Option<(Map<String, Value>, PathBuf)> {
    let f = hangar_antigravity::paths::transcript_in(brain, id)?;
    let Some(cached) = read_cached_agy(&f, id, tail) else {
        return Some((unreadable(id, mtime(&f)), f));
    };
    // `descriptor` e `killed` vêm do JSON de estado fora do transcript e podem mudar sem reescrever o JSONL.
    let mut m = cached.base;
    if let Some(agent_type) = descriptor["typeName"].as_str() {
        m.insert("agentType".into(), Value::String(agent_type.to_owned()));
    }
    if let Some(role) = descriptor["role"].as_str().filter(|r| !r.trim().is_empty()) {
        m.insert("nickname".into(), role.into());
    }
    let (ended_state, ended_at) = if killed {
        (Some("finished"), ms_iso(Some(&json!(cached.mtime * 1000.0))))
    } else if cached.errored {
        (Some("failed"), ms_iso(Some(&json!(cached.mtime * 1000.0))))
    } else if cached.completed {
        (Some("finished"), cached.ended_at.unwrap_or_else(|| ms_iso(Some(&json!(cached.mtime * 1000.0)))))
    } else {
        (None, String::new())
    };
    if let Some(state) = ended_state {
        m.insert("state".into(), json!(state));
        m.insert("endedAt".into(), json!(ended_at));
    }
    Some((m, f))
}

/// Menor idade (em segundos desde a última escrita) entre subagentes Antigravity ainda em execução
/// dentro da janela `window_s`; `None` quando não há atividade recente de subagente ativo.
pub fn agy_active_subagent_age(brain: &Path, conversation: &str, window_s: f64, now_epoch_s: f64) -> Option<f64> {
    if !window_s.is_finite() || window_s <= 0.0 { return None; }
    let ids = hangar_antigravity::paths::subagent_ids(brain, conversation).ok()?;
    if ids.is_empty() { return None; }
    let signals = hangar_antigravity::paths::transcript_in(brain, conversation)
        .map(|p| agy_parent_signals(&p))
        .unwrap_or_default();
    let statusline = read_agy_statusline(brain, conversation);
    let mut best_age: Option<f64> = None;
    for id in ids {
        if hangar_antigravity::paths::subagent_state(brain, conversation, &id).as_deref() != Some(AGY_ALIVE) {
            continue;
        }
        let Some(transcript) = hangar_antigravity::paths::transcript_in(brain, &id) else { continue };
        let (file_mtime, has_transcript) = if let Some(stamp) = file_stamp(&transcript) {
            (system_time_secs(stamp.0), true)
        } else {
            // Subagente recém-criado ainda sem transcript: confere o descritor `<id>.json`.
            let desc = hangar_antigravity::paths::subagents_dir(brain, conversation).join(format!("{id}.json"));
            let Some(stamp) = file_stamp(&desc) else { continue };
            (system_time_secs(stamp.0), false)
        };
        let age_s = (now_epoch_s - file_mtime).max(0.0);
        if age_s >= window_s { continue; }
        if let Some(&died_at) = signals.died.get(&id) && file_mtime <= died_at + AGY_REVIVED_AFTER_SECS {
            continue;
        }
        if let Some(cancelled_at) = signals.last_force_cancel_at && file_mtime <= cancelled_at + AGY_CANCEL_FLUSH_SECS {
            continue;
        }
        if has_transcript && read_cached_agy(&transcript, &id, LIST_TAIL).is_some_and(|c| c.errored || c.completed) {
            continue;
        }
        if let Some((status_mtime, snapshot)) = &statusline
            && let Some(role) = hangar_antigravity::paths::subagent_descriptor(brain, conversation, &id)
                .as_ref()
                .and_then(hangar_antigravity::paths::subagent_name)
            && agy_statusline_state(&role, file_mtime, *status_mtime, snapshot).is_some()
        {
            continue;
        }
        best_age = Some(best_age.map_or(age_s, |b| b.min(age_s)));
    }
    best_age
}

/// A pasta `agents/` quando o transcript é o `agents/main/wire.jsonl` do Kimi.
pub fn kimi_agents_dir(jsonl: &Path) -> Option<PathBuf> {
    let main = jsonl.parent()?;
    let agents = main.parent()?;
    (file_name(jsonl) == "wire.jsonl" && file_name(main) == "main" && file_name(agents) == "agents").then(|| agents.to_path_buf())
}

/// Epoch em milissegundos -> ISO, como o `datetime.isoformat()` do Python.
pub fn ms_iso(ms: Option<&Value>) -> String {
    let Some(ms) = ms.filter(|v| v.is_number()).and_then(Value::as_f64).filter(|m| *m > 0.0) else { return String::new() };
    let Some(dt) = chrono::DateTime::from_timestamp_micros((ms * 1000.0).round() as i64) else { return String::new() };
    if dt.timestamp_subsec_micros() == 0 { dt.format("%Y-%m-%dT%H:%M:%S+00:00").to_string() } else { dt.format("%Y-%m-%dT%H:%M:%S%.6f+00:00").to_string() }
}

pub fn truthy(v: Option<&Value>) -> Option<&Value> {
    v.filter(|v| !matches!(v, Value::Null | Value::Bool(false)) && v.as_f64() != Some(0.0) && v.as_str() != Some(""))
}

pub static KIMI_AGENTS: LazyLock<Mutex<Capped<(PathBuf, usize), (FileStamp, Map<String, Value>)>>> =
    LazyLock::new(|| Mutex::new(Capped::new(SUBAGENT_CAP)));

pub fn read_agent_kimi(d: &Path, tail: usize) -> Option<Map<String, Value>> {
    let f = d.join("wire.jsonl");
    let stamp = file_stamp(&f);
    let key = (f.clone(), tail);
    if let Some(stamp) = stamp
        && let Some((seen, agent)) = KIMI_AGENTS.lock().unwrap_or_else(PoisonError::into_inner).get(&key)
        && *seen == stamp
    {
        return Some(agent.clone());
    }
    let file_mtime = stamp.map_or_else(|| mtime(&f), |(t, _)| system_time_secs(t));
    let agent = parse_agent_kimi(d, &f, tail, file_mtime)?;
    if let Some(stamp) = stamp {
        KIMI_AGENTS.lock().unwrap_or_else(PoisonError::into_inner).insert(key, (stamp, agent.clone()));
    }
    Some(agent)
}

pub fn parse_agent_kimi(d: &Path, f: &Path, tail: usize, file_mtime: f64) -> Option<Map<String, Value>> {
    let mut acc = Acc::default();
    let mut ended = false;
    let mut failed = false;
    for r in objects(f)? {
        let r = r?;
        let when = ms_iso(truthy(r.get("time")).or(r.get("created_at")));
        if !when.is_empty() {
            acc.when(when);
        }
        match s(&r, "type") {
            Some("profile.bind") => {
                if let Some(v) = s(&r, "profileName") {
                    acc.agent_type = Some(v.to_owned());
                }
            }
            Some("turn.prompt") => {
                ended = false;
                failed = false;
                if acc.prompt.is_none() {
                    let parts: Vec<&str> = r.get("input").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object)
                        .filter(|b| s(b, "type") == Some("text")).map(|b| s(b, "text").unwrap_or("")).collect();
                    // O bloco <git-context> é igual em todos os subagentes: viraria o título de todos.
                    let joined = parts.join(" ");
                    let text = joined.find("</git-context>").map_or(joined.as_str(), |i| &joined[i + "</git-context>".len()..]).trim();
                    if !text.is_empty() {
                        acc.prompt = Some(text.to_owned());
                    }
                }
            }
            Some("turn.ended") => {
                ended = true;
                failed = matches!(s(&r, "reason"), Some("failed" | "error" | "aborted" | "cancelled" | "interrupted"));
            }
            Some("turn.aborted" | "turn.failed" | "turn.cancelled") => {
                ended = true;
                failed = true;
            }
            _ => {}
        }
        let Some(ev) = r.get("event").and_then(Value::as_object) else { continue };
        match s(ev, "type") {
            Some("tool.call") => acc.call(s(ev, "name").filter(|n| !n.is_empty()).unwrap_or("?"), ev.get("args")),
            Some("content.part") => {
                if let Some(part) = ev.get("part").and_then(Value::as_object).filter(|p| s(p, "type") == Some("text")) {
                    let t = s(part, "text").unwrap_or("").trim();
                    if !t.is_empty() {
                        acc.last_text = t.to_owned();
                    }
                }
            }
            _ => {}
        }
    }
    let mut m = acc.into_map(&file_name(d), file_mtime, tail);
    // O Kimi diz sozinho que o subagente acabou (`turn.ended` no próprio wire).
    m.insert("finished".into(), Value::Bool(ended));
    if failed {
        m.insert("state".into(), json!("failed"));
        let ended_at = m.get("updatedAt").filter(|v| v.as_str().is_some_and(|t| !t.is_empty())).cloned().unwrap_or(Value::Null);
        m.insert("endedAt".into(), ended_at);
    }
    Some(m)
}

/// `adapters/kimi/transcript.parse_obj`: o wire nos `ChatEvent` do chat.
pub fn kimi_events(obj: &Map<String, Value>) -> Vec<ChatEvent> {
    let ts = obj.get("time").filter(|v| v.is_number()).and_then(Value::as_f64).map(|t| t / 1000.0);
    let ev_of = |kind, id: &str| ChatEvent { ts, ..crate::transcript::event(kind, id.to_owned()) };
    if s(obj, "type") == Some("context.append_message") {
        let Some(msg) = obj.get("message").and_then(Value::as_object) else { return Vec::new() };
        let from_user = msg.get("origin").and_then(Value::as_object).is_some_and(|o| s(o, "kind") == Some("user"));
        if s(msg, "role") != Some("user") || !from_user {
            return Vec::new();
        }
        let base = s(msg, "id").unwrap_or("");
        return msg.get("content").and_then(Value::as_array).into_iter().flatten().enumerate()
            .filter_map(|(k, b)| {
                let b = b.as_object().filter(|b| s(b, "type") == Some("text"))?;
                let t = s(b, "text").filter(|t| !t.trim().is_empty())?;
                let id = if k == 0 { base.to_owned() } else { format!("{base}:{k}") };
                Some(ChatEvent { text: Some(t.to_owned()), ..ev_of(ChatKind::UserMsg, &id) })
            })
            .collect();
    }
    if s(obj, "type") != Some("context.append_loop_event") {
        return Vec::new();
    }
    let Some(ev) = obj.get("event").and_then(Value::as_object) else { return Vec::new() };
    let eid = s(ev, "uuid").unwrap_or("");
    match s(ev, "type") {
        Some("content.part") => {
            let Some(part) = ev.get("part").and_then(Value::as_object) else { return Vec::new() };
            if s(part, "type") == Some("text") && s(part, "text").is_some_and(|t| !t.trim().is_empty()) {
                return vec![ChatEvent { text: s(part, "text").map(str::to_owned), ..ev_of(ChatKind::AssistantMsg, eid) }];
            }
            match s(part, "think") {
                Some(t) if s(part, "type") == Some("think") && !t.trim().is_empty() => vec![ChatEvent { text: Some(t.to_owned()), ..ev_of(ChatKind::Thinking, eid) }],
                _ => Vec::new(),
            }
        }
        Some("tool.call") => vec![ChatEvent {
            tool_name: s(ev, "name").map(str::to_owned),
            tool_input: Some(ev.get("args").and_then(Value::as_object).cloned().unwrap_or_default()),
            tool_use_id: s(ev, "toolCallId").map(str::to_owned),
            ..ev_of(ChatKind::ToolUse, eid)
        }],
        Some("tool.result") => {
            let result = ev.get("result");
            let is_error = result.and_then(Value::as_object).and_then(|r| r.get("isError")).is_some_and(|v| truthy(Some(v)).is_some());
            let text = match result {
                Some(Value::Object(r)) => match r.get("output") {
                    Some(Value::String(o)) => o.clone(),
                    _ => crate::transcript::pyjson::dumps_unicode(result.unwrap(), false),
                },
                Some(Value::String(t)) => t.clone(),
                _ => String::new(),
            };
            // O tool.result não tem `uuid`: o id sai do toolCallId, com prefixo para não colidir.
            let cid = [s(ev, "toolCallId"), s(ev, "parentUuid"), Some(eid)].into_iter().flatten().find(|c| !c.is_empty()).unwrap_or("");
            let id = if cid.is_empty() { String::new() } else { format!("res:{cid}") };
            vec![ChatEvent { tool_use_id: s(ev, "toolCallId").map(str::to_owned), result: Some(text), is_error: Some(is_error),
                ..ev_of(ChatKind::ToolResult, &id) }]
        }
        _ => Vec::new(),
    }
}

// ── Pi ────────────────────────────────────────────────────────────────────────

pub static RUN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^run-(\d+)$").unwrap());
pub static SUB_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^subagent-(.+?)-[0-9a-f]{8}-[0-9a-f-]+-\d+$").unwrap());
pub static ANSI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-9;:?]*[ -/]*[@-~]").unwrap());
/// `stopReason` que encerra o run; `toolUse` é "vou chamar mais uma ferramenta".
pub const PI_ENDED: [&str; 5] = ["stop", "error", "length", "aborted", "cancelled"];
pub const PI_FAILED: [&str; 3] = ["error", "aborted", "cancelled"];

/// A pasta dos subagentes de um transcript do Pi: `<transcript sem .jsonl>/`.
pub fn pi_agents_dir(provider: &str, jsonl: &Path) -> Option<PathBuf> {
    let d = jsonl.with_extension("");
    (provider == "pi" && jsonl.extension().is_some_and(|e| e == "jsonl") && d.is_dir()).then_some(d)
}

/// O `run-<n>` mais alto com `session.jsonl`: os outros são retentativas abandonadas.
pub fn pi_run_dir(task: &Path) -> Option<PathBuf> {
    std::fs::read_dir(task).ok()?.flatten()
        .filter_map(|e| {
            let n: u64 = RUN.captures(&e.file_name().to_string_lossy())?.get(1)?.as_str().parse().ok()?;
            e.path().join("session.jsonl").is_file().then(|| (n, e.path()))
        })
        .max_by_key(|(n, _)| *n)
        .map(|(_, p)| p)
}

pub static PI_AGENTS: LazyLock<Mutex<Capped<(PathBuf, usize), (FileStamp, Map<String, Value>)>>> =
    LazyLock::new(|| Mutex::new(Capped::new(SUBAGENT_CAP)));

pub fn read_agent_pi(task: &Path, run: &Path, tail: usize) -> Option<Map<String, Value>> {
    let f = run.join("session.jsonl");
    let stamp = file_stamp(&f);
    let key = (f.clone(), tail);
    if let Some(stamp) = stamp
        && let Some((seen, agent)) = PI_AGENTS.lock().unwrap_or_else(PoisonError::into_inner).get(&key)
        && *seen == stamp
    {
        return Some(agent.clone());
    }
    let file_mtime = stamp.map_or_else(|| mtime(&f), |(t, _)| system_time_secs(t));
    let agent = parse_agent_pi(task, &f, tail, file_mtime)?;
    if let Some(stamp) = stamp {
        PI_AGENTS.lock().unwrap_or_else(PoisonError::into_inner).insert(key, (stamp, agent.clone()));
    }
    Some(agent)
}

pub fn parse_agent_pi(task: &Path, f: &Path, tail: usize, file_mtime: f64) -> Option<Map<String, Value>> {
    let mut acc = Acc::default();
    let mut last: (Option<String>, Option<String>) = (None, None);
    for r in objects(f)? {
        let r = r?;
        if let Some(ts) = s(&r, "timestamp") {
            acc.when(ts.to_owned());
        }
        if s(&r, "type") == Some("session_info") && acc.agent_type.is_none() {
            acc.agent_type = SUB_NAME.captures(s(&r, "name").unwrap_or("")).and_then(|c| c.get(1)).map(|m| m.as_str().to_owned());
            continue;
        }
        if s(&r, "type") != Some("message") {
            continue;
        }
        let Some(msg) = r.get("message").and_then(Value::as_object) else { continue };
        let Some(blocks) = msg.get("content").and_then(Value::as_array) else { continue };
        let role = s(msg, "role");
        last = (role.map(str::to_owned), s(msg, "stopReason").map(str::to_owned));
        if role == Some("user") && acc.prompt.is_none() {
            let t = text_of(msg.get("content"));
            if !t.is_empty() {
                acc.prompt = Some(t);
            }
        } else if role == Some("assistant") {
            for b in blocks.iter().filter_map(Value::as_object) {
                match s(b, "type") {
                    Some("toolCall") => acc.call(s(b, "name").filter(|n| !n.is_empty()).unwrap_or("?"), b.get("arguments")),
                    Some("text") => {
                        let t = s(b, "text").unwrap_or("").trim();
                        if !t.is_empty() {
                            acc.last_text = t.to_owned();
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    let finished = last.0.as_deref() == Some("assistant") && last.1.as_deref().is_some_and(|r| PI_ENDED.contains(&r));
    let failed = last.0.as_deref() == Some("assistant") && last.1.as_deref().is_some_and(|r| PI_FAILED.contains(&r));
    let mut m = acc.into_map(&file_name(task), file_mtime, tail);
    // O pai do Pi nunca cita o taskId: sem isto todo subagente ficaria "rodando" pra sempre.
    m.insert("finished".into(), Value::Bool(finished));
    if failed {
        m.insert("state".into(), json!("failed"));
        let ended_at = m.get("updatedAt").filter(|v| v.as_str().is_some_and(|t| !t.is_empty())).cloned().unwrap_or(Value::Null);
        m.insert("endedAt".into(), ended_at);
    }
    Some(m)
}

/// `adapters/pi/transcript.parse_obj`: uma linha do Pi nos `ChatEvent` do chat.
pub fn pi_events(obj: &Map<String, Value>) -> Vec<ChatEvent> {
    let clean = |t: &str| {
        let mut out = ANSI.replace_all(t, "").into_owned();
        crate::transcript::py::scrub_str(&mut out);
        out
    };
    if s(obj, "type") != Some("message") {
        return Vec::new();
    }
    let Some(msg) = obj.get("message").and_then(Value::as_object) else { return Vec::new() };
    let Some(content) = msg.get("content").and_then(Value::as_array) else { return Vec::new() };
    let node = s(obj, "id").unwrap_or("");
    let ts = msg.get("timestamp").filter(|v| v.is_number()).and_then(Value::as_f64).map(|t| t / 1000.0);
    let ev_of = |kind, k: usize| ChatEvent { ts, ..crate::transcript::event(kind, if k == 0 { node.to_owned() } else { format!("{node}:{k}") }) };
    let blocks = content.iter().enumerate().filter_map(|(k, b)| b.as_object().map(|b| (k, b)));
    match s(msg, "role") {
        Some("toolResult") => {
            let text: Vec<String> = blocks.filter_map(|(_, b)| match s(b, "type") {
                Some("text") => Some(clean(s(b, "text").unwrap_or(""))),
                Some("image") => Some(format!("[imagem {}]", s(b, "mimeType").filter(|m| !m.is_empty()).unwrap_or("desconhecida"))),
                _ => None,
            }).filter(|p| !p.is_empty()).collect();
            vec![ChatEvent { tool_use_id: s(msg, "toolCallId").map(str::to_owned), result: Some(text.join("\n")),
                is_error: Some(truthy(msg.get("isError")).is_some()), ..ev_of(ChatKind::ToolResult, 0) }]
        }
        Some("user") => blocks.filter(|(_, b)| s(b, "type") == Some("text") && s(b, "text").is_some_and(|t| !t.trim().is_empty()))
            .map(|(k, b)| ChatEvent { text: Some(clean(s(b, "text").unwrap_or(""))), ..ev_of(ChatKind::UserMsg, k) })
            .collect(),
        Some("assistant") => {
            let cache_read = msg.get("usage").and_then(Value::as_object).and_then(|u| u.get("cacheRead")).and_then(Value::as_u64);
            blocks.filter_map(|(k, b)| match s(b, "type") {
                Some("text") if s(b, "text").is_some_and(|t| !t.trim().is_empty()) =>
                    Some(ChatEvent { text: Some(clean(s(b, "text").unwrap_or(""))), cache_read, ..ev_of(ChatKind::AssistantMsg, k) }),
                Some("thinking") if s(b, "thinking").is_some_and(|t| !t.trim().is_empty()) =>
                    Some(ChatEvent { text: Some(clean(s(b, "thinking").unwrap_or(""))), ..ev_of(ChatKind::Thinking, k) }),
                Some("toolCall") => Some(ChatEvent {
                    tool_name: s(b, "name").map(str::to_owned),
                    tool_input: Some(b.get("arguments").and_then(Value::as_object).cloned().unwrap_or_default()),
                    tool_use_id: s(b, "id").map(str::to_owned),
                    ..ev_of(ChatKind::ToolUse, k)
                }),
                _ => None,
            }).collect()
        }
        _ => Vec::new(),
    }
}

/// A cauda do transcript do subagente nos `ChatEvent` do chat; None se não deu pra ler.
pub fn tail_events(f: &Path, limit: usize, layout: Layout) -> Option<Vec<ChatEvent>> {
    let file = File::open(f).map_err(|e| tracing::warn!("subagents: não consegui ler os eventos de {}: {e}", f.display())).ok()?;
    let mut out = VecDeque::with_capacity(limit.min(1024));
    let mut claude = LineParser::new(Provider::Claude);
    let mut agy = crate::transcript::AgyStream::for_transcript(Some(f));
    let mut offset = 0u64;
    for line in BufReader::new(file).split(b'\n') {
        let line = line.map_err(|e| tracing::warn!("subagents: não consegui ler os eventos de {}: {e}", f.display())).ok()?;
        let evs = match layout {
            Layout::Claude => claude.feed(&line, offset),
            Layout::Agy => match decode_line(&line) { Some(value) => agy.feed(&value), None => Vec::new() },
            Layout::Kimi | Layout::Pi => match decode_line(&line) {
                Some(Value::Object(o)) => if matches!(layout, Layout::Kimi) { kimi_events(&o) } else { pi_events(&o) },
                _ => Vec::new(),
            },
        };
        offset += line.len() as u64 + 1;
        for mut ev in evs {
            if limit == 0 {
                continue;
            }
            crate::transcript::finish(&mut ev);
            if out.len() == limit {
                out.pop_front();
            }
            out.push_back(ev);
        }
    }
    Some(out.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::time::SystemTime;

    fn place(root: &Path) -> (PathBuf, PathBuf) {
        let parent = root.join("c.jsonl");
        let agent = claude_agent_file(&parent, "a1");
        std::fs::create_dir_all(agent.parent().unwrap()).unwrap();
        (parent, agent)
    }

    fn shown(parent: &Path) -> Value {
        json!([list_subagents("claude", parent), get_subagent("claude", parent, "a1", 200), get_subagent("claude", parent, "a1", 3)])
    }

    fn date(path: &Path, at: SystemTime) { File::options().write(true).open(path).unwrap().set_modified(at).unwrap(); }

    /// O que uma leitura do zero mostra: a mesma cópia, com a mesma data, num caminho nunca lido.
    fn from_scratch(agent: &Path) -> Value {
        let dir = tempfile::tempdir().unwrap();
        let (parent, copy) = place(dir.path());
        std::fs::write(&copy, std::fs::read(agent).unwrap()).unwrap();
        date(&copy, agent.metadata().unwrap().modified().unwrap());
        shown(&parent)
    }

    fn append(agent: &Path, bytes: &[u8]) { File::options().create(true).append(true).open(agent).unwrap().write_all(bytes).unwrap(); }

    fn user(at: u32, content: Value) -> Value {
        json!({"type": "user", "uuid": format!("u{at}"), "timestamp": format!("2026-12-26T10:00:{at:02}.000Z"), "message": {"role": "user", "content": content}})
    }

    fn answer(at: u32, stop: &str, block: Value) -> Value {
        json!({"type": "assistant", "uuid": format!("a{at}"), "timestamp": format!("2026-12-26T10:00:{at:02}.000Z"),
            "message": {"id": format!("m{at}"), "role": "assistant", "model": "claude-x", "stop_reason": stop, "content": [block]}})
    }

    const PEER_MESSAGE: &str = "<cross-session-message from=\"uds:/tmp/s/7.sock\" from-name=\"outra\">oi</cross-session-message>";

    /// Cada linha muda algo que o acumulado guarda; a repetida é a que o `--resume` regrava.
    fn conversation() -> Vec<Value> {
        let tool = |at, name: &str, input: Value| answer(at, "tool_use", json!({"type": "tool_use", "id": format!("t{at}"), "name": name, "input": input}));
        let result = |at, id: &str, text: &str| user(at, json!([{"type": "tool_result", "tool_use_id": id, "content": text}]));
        let mut undated = answer(12, "end_turn", json!({"type": "text", "text": "sem horário"}));
        undated.as_object_mut().unwrap().remove("timestamp");
        vec![
            user(1, json!("faz á é")),
            tool(2, "Bash", json!({"command": "sleep 9", "run_in_background": true})),
            result(3, "t2", "Command running in background with ID: b1"),
            answer(4, "end_turn", json!({"type": "text", "text": "esperando"})),
            user(5, json!("<task-notification><task-id>b1</task-id><summary>fim</summary></task-notification>")),
            answer(6, "end_turn", json!({"type": "text", "text": "pronto"})),
            tool(7, "REPL", json!({"code": "1"})),
            result(8, "t7", "(dispatched #1)"),
            tool(2, "Bash", json!({"command": "sleep 9", "run_in_background": true})),
            result(9, "x", "<system>authentic event nonces for this delivery: N1 — x</system>\n<event nonce=\"N1\" kind=\"repl-eval\" at=\"2026-12-26T10:00:09Z\" eval=\"1\" status=\"settled\">\n<result>42</result>\n</event>"),
            json!("linha que não é objeto"),
            user(10, json!([{"type": "text", "text": "[Request interrupted by user]"}])),
            tool(11, "Read", json!({"file_path": "/a"})),
            // Ferramenta que cita um recado de outra sessão não é recado.
            result(11, "t11", PEER_MESSAGE),
            result(11, "t11", r#"{"origin":{"kind":"peer","body":"oi","verifiedPeerPid":7}}"#),
            undated,
        ]
    }

    #[test]
    fn a_growing_transcript_reads_the_same_as_from_scratch() {
        let dir = tempfile::tempdir().unwrap();
        let (parent, agent) = place(dir.path());
        for line in conversation() {
            let line = line.to_string();
            // Pela metade, completa ainda sem `\n`, e terminada.
            let (start, end) = line.as_bytes().split_at(line.len() / 2);
            for piece in [start, end, b"\n"] {
                append(&agent, piece);
                assert_eq!(shown(&parent), from_scratch(&agent), "{line}");
            }
        }
        let last = shown(&parent);
        assert_eq!(last[0][0]["toolCalls"], 4);
        assert!(last[1]["events"].as_array().unwrap().iter().any(|ev| ev["tool_use_id"] == "t7" && ev["result"] == "42"), "{last}");
        let mut detail = ClaudeDetail::new();
        detail.grow(&agent).unwrap();
        assert!(!detail.live_names, "marca só citada não faz reler o arquivo");
    }

    #[test]
    fn a_message_from_another_session_asks_for_its_live_name() {
        let mut from_pid = user(20, json!("oi"));
        from_pid["origin"] = json!({"kind": "peer", "body": "oi", "verifiedPeerPid": 7});
        let queued = json!({"type": "queue-operation", "operation": "remove", "timestamp": "2026-12-26T10:00:21.000Z", "content": PEER_MESSAGE});
        let blocked = json!({"type": "system", "timestamp": "2026-12-26T10:00:22.000Z",
            "content": format!("UserPromptSubmit operation blocked by hook: x\n\nOriginal prompt: {PEER_MESSAGE}")});
        for line in [from_pid, queued, blocked] {
            let dir = tempfile::tempdir().unwrap();
            let (_, agent) = place(dir.path());
            append(&agent, format!("{}\n{line}\n", user(1, json!("faz"))).as_bytes());
            let mut detail = ClaudeDetail::new();
            detail.grow(&agent).unwrap();
            assert!(detail.live_names, "{line}");
        }
    }

    #[test]
    fn a_cut_rewritten_or_replaced_transcript_starts_over() {
        let dir = tempfile::tempdir().unwrap();
        let (parent, agent) = place(dir.path());
        let text = |lines: &[Value]| lines.iter().map(|line| format!("{line}\n")).collect::<String>();
        let all = conversation();
        append(&agent, text(&all).as_bytes());
        let before = shown(&parent);

        std::fs::write(&agent, text(&all[..6])).unwrap();
        assert_eq!(shown(&parent), from_scratch(&agent), "cortado");

        // Mesmo tamanho: a data é o único sinal, e fixa ela não depende do relógio do disco.
        let changed = text(&all[..6]).replace("pronto", "mudado");
        std::fs::write(&agent, &changed).unwrap();
        date(&agent, SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000));
        assert_eq!(shown(&parent), from_scratch(&agent), "regravado com o mesmo tamanho");
        assert_eq!(shown(&parent)[0][0]["lastText"], "mudado");

        std::fs::write(&agent, text(&all).replace("claude-x", "claude-y")).unwrap();
        assert_eq!(shown(&parent), from_scratch(&agent), "regravado maior");
        assert_eq!(shown(&parent)[0][0]["model"], "claude-y");

        let other = dir.path().join("outro");
        std::fs::write(&other, text(&all[3..])).unwrap();
        std::fs::rename(&other, &agent).unwrap();
        assert_eq!(shown(&parent), from_scratch(&agent), "trocado");
        assert_ne!(shown(&parent), before);
    }

    #[test]
    fn a_page_of_any_size_is_the_end_of_the_whole_file() {
        let dir = tempfile::tempdir().unwrap();
        let (_, agent) = place(dir.path());
        let count = CACHED_EVENTS + 5;
        append(&agent, (0..count).map(|n| format!("{}\n", user(1, json!(format!("pedido {n}"))))).collect::<String>().as_bytes());
        let mut detail = ClaudeDetail::new();
        detail.grow(&agent).unwrap();
        assert_eq!(detail.events.len(), CACHED_EVENTS);
        for limit in [2, 200, 400, CACHED_EVENTS, count, 2] {
            let page = claude_events(&agent, limit).unwrap();
            assert_eq!(page.as_array().unwrap().len(), limit);
            assert_eq!(page, json!(clip_page(tail_events(&agent, limit, Layout::Claude).unwrap(), None)), "{limit}");
        }
    }

    #[test]
    fn a_grown_file_is_read_only_from_where_it_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("f");
        let mut cursor = Cursor::default();
        let mut read = || {
            let (mut reader, _) = cursor.open(&file).unwrap();
            let (mut line, mut lines) = (Vec::new(), Vec::new());
            while let Some(at) = cursor.next_line(&mut reader, &mut line).unwrap() { lines.push((at, String::from_utf8(line.clone()).unwrap())); }
            (lines, String::from_utf8(line).unwrap())
        };
        append(&file, b"um\ndois\ntr");
        assert_eq!(read(), (vec![(0, "um".into()), (3, "dois".into())], "tr".into()));
        assert_eq!(read(), (vec![], "tr".into()));
        append(&file, b"es\n");
        assert_eq!(read(), (vec![(8, "tres".into())], String::new()));
    }
}
