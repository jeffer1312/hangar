//! O que o cano observa nos dois sentidos para montar o snapshot, e as linhas que ele mesmo
//! escreve. Port de `cano.py:103-158` e `cano.py:183,213-221`.

use std::borrow::Cow;
use std::collections::{BTreeMap, VecDeque};

use serde::de::{self, IgnoredAny};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

pub const VERSION: u32 = 2;
pub const MAX_FRAME: usize = 16 * 1024 * 1024;
pub const MAX_ENVELOPE: usize = 2 * MAX_FRAME + 1024;

#[derive(Serialize)]
struct ClaudePrefix {
    complete: bool,
    text: String,
    thinking: String,
    tool: ToolPrefix,
}

impl Default for ClaudePrefix {
    fn default() -> Self {
        Self { complete: true, text: String::new(), thinking: String::new(), tool: ToolPrefix::default() }
    }
}

#[derive(Default, Serialize)]
struct ToolPrefix { name: Option<String>, input: String, index: Option<u64> }

#[derive(Serialize)]
struct CodexPrefix {
    complete: bool,
    text: String,
    #[serde(rename = "itemId")]
    item_id: Option<String>,
    #[serde(rename = "turnId")]
    turn_id: Option<String>,
}

impl Default for CodexPrefix {
    fn default() -> Self {
        Self { complete: true, text: String::new(), item_id: None, turn_id: None }
    }
}

/// Antigravity (`agy acp`): texto e pensamento do turno desde a última ferramenta.
#[derive(Default, Serialize)]
struct AcpPrefix { complete: bool, text: String, thinking: String, #[serde(skip)] overflowed: bool }

#[derive(Default, Serialize)]
struct Inflight {
    claude: ClaudePrefix,
    codex: BTreeMap<String, CodexPrefix>,
    acp: AcpPrefix,
}

/// Pedidos do cliente ACP cuja resposta muda o retrato: abrir a conversa e o prompt (o turno).
const ACP_TRACKED: [&str; 4] = ["session/new", "session/resume", "session/load", "session/prompt"];

#[derive(Default)]
pub struct Tracker {
    pub init: Option<String>,
    pub turn_open: bool,
    // Ordem de inserção, como o dict do Python: o snapshot lista os pendentes nessa ordem.
    pending: Vec<(String, String)>,
    /// ACP: id do pedido do cliente → método, até a resposta do agente chegar.
    acp_calls: Vec<(String, String)>,
    pub last_result: Option<String>,
    pub rate_limit: Option<String>,
    inflight: Inflight,
    pub child_revision: u64,
    pub result_revision: u64,
}

impl Tracker {
    /// Linha que o filho escreveu (`cano.py:103`). Devolve `true` se o frame é um delta/batimento
    /// descartável quando a fila de saída enche (frames críticos nunca são descartados).
    pub fn observe_child(&mut self, line: &str) -> bool {
        // Caminho rápido sem montar `Map<String, Value>` para frames frequentes do Claude (`stream_event`,
        // `tool_progress`, `keep_alive`, `result`), que respondem pela maior parte do tráfego em streaming.
        if let Some(droppable) = self.try_observe_claude_fast(line) {
            return droppable;
        }
        let Some(ev) = parse_object(line) else { return false };
        let droppable = is_droppable_child_frame(&ev);
        self.child_revision += 1;
        let control = str_field(&ev, "type").is_some_and(|t| t.starts_with("control_") || t == "sdk_control_request");
        if ev.get("parent_tool_use_id").is_some_and(|v| !v.is_null()) && !control {
            return droppable;
        }
        self.observe_prefix(&ev);
        match ev.get("type").and_then(Value::as_str) {
            Some("system") if str_field(&ev, "subtype") == Some("init") => {
                self.init = Some(line.to_owned());
            }
            Some("command_lifecycle") if str_field(&ev, "state") == Some("started") => {
                self.turn_open = true;
            }
            Some("control_request" | "sdk_control_request") => {
                self.put(py_str(ev.get("request_id")), line);
            }
            Some("control_cancel_request") => self.remove(&py_str(ev.get("request_id"))),
            Some("result") => {
                self.result_revision = self.child_revision;
                self.turn_open = false;
                self.last_result = Some(line.to_owned());
                self.pending.clear();
            }
            Some("rate_limit_event") => self.rate_limit = Some(line.to_owned()),
            // Guarda que falha cai aqui, como o `elif` do Python.
            _ if ev.contains_key("method") => self.observe_rpc(&ev, line),
            None if ev.contains_key("id") => self.observe_acp_response(&ev, line),
            _ => {}
        }
        droppable
    }

    /// Trata `stream_event`, `tool_progress` e `keep_alive` sem alocar `Map<String, Value>`.
    /// Qualquer frame com `method`, tipo diferente (incluindo `result`, validado pelo parser completo
    /// antes de entrar no snapshot), erro de parse (ex.: surrogate solto) ou formato fora do esperado
    /// devolve `None` e segue pelo caminho completo `parse_object`.
    fn try_observe_claude_fast(&mut self, line: &str) -> Option<bool> {
        // Evita até o desserializador tipado em linhas JSON-RPC/ACP ou sem `type` de caminho rápido.
        if !line.contains("\"stream_event\"")
            && !line.contains("\"tool_progress\"")
            && !line.contains("\"keep_alive\"")
        {
            return None;
        }
        let probe = serde_json::from_str::<MapOnly<ChildProbe<'_>>>(line).ok()?.0;
        if probe.has_method {
            return None;
        }
        match probe.kind.as_deref() {
            Some("stream_event") => {
                let event = probe.event.as_ref().map(|e| &e.0);
                let event_type = event.and_then(|e| e.kind.as_deref());
                let droppable = event_type == Some("content_block_delta");
                self.child_revision += 1;
                if probe.parent_tool_use_id.is_some() {
                    return Some(droppable);
                }
                if let Some(event) = event {
                    self.observe_claude_stream_event(event);
                }
                Some(droppable)
            }
            Some("tool_progress" | "keep_alive") => {
                self.child_revision += 1;
                Some(true)
            }
            _ => None,
        }
    }

    fn observe_claude_stream_event(&mut self, event: &ClaudeStreamEvent<'_>) {
        let prefix = &mut self.inflight.claude;
        match event.kind.as_deref() {
            Some("content_block_start") => {
                let Some(block) = event.content_block.as_ref().map(|b| &b.0) else { return };
                match block.kind.as_deref() {
                    Some("text") => { prefix.text.clear(); prefix.complete = true; }
                    Some("thinking") => { prefix.thinking.clear(); }
                    Some("tool_use" | "server_tool_use" | "mcp_tool_use") => {
                        prefix.tool = ToolPrefix {
                            name: block.name.as_deref().map(str::to_owned),
                            input: String::new(),
                            index: event.index,
                        };
                    }
                    _ => {}
                }
            }
            Some("content_block_delta") if prefix.complete => {
                let Some(delta) = event.delta.as_ref().map(|d| &d.0) else { return };
                let piece = delta.text.as_deref()
                    .or(delta.thinking.as_deref())
                    .or(delta.partial_json.as_deref())
                    .unwrap_or("");
                if prefix.text.len() + prefix.thinking.len() + prefix.tool.input.len() + piece.len() > MAX_FRAME / 2 {
                    prefix.complete = false;
                    prefix.text.clear();
                    prefix.thinking.clear();
                    prefix.tool.input.clear();
                    return;
                }
                match delta.kind.as_deref() {
                    Some("text_delta") => prefix.text.push_str(piece),
                    Some("thinking_delta") => prefix.thinking.push_str(piece),
                    Some("input_json_delta") => prefix.tool.input.push_str(piece),
                    _ => {}
                }
            }
            Some("content_block_stop") => prefix.tool = ToolPrefix::default(),
            _ => {}
        }
    }

    /// Resposta do `agy acp` a um pedido do cliente: a do `session/new`/`resume` é o `init` (a conversa
    /// aberta neste processo), a do `session/prompt` fecha o turno e leva os pedidos dele.
    fn observe_acp_response(&mut self, ev: &Map<String, Value>, line: &str) {
        let key = py_str(ev.get("id"));
        let Some(at) = self.acp_calls.iter().position(|(k, _)| *k == key) else { return };
        let (_, method) = self.acp_calls.remove(at);
        if method == "session/prompt" {
            self.inflight.acp = AcpPrefix::default();
            if self.acp_calls.iter().any(|(_, m)| m == "session/prompt") { return; }
            self.result_revision = self.child_revision;
            self.turn_open = false;
            self.last_result = Some(line.to_owned());
            self.pending.clear();
        } else if ev.contains_key("result") {
            self.init = Some(line.to_owned());
        }
    }

    fn observe_prefix(&mut self, ev: &Map<String, Value>) {
        match str_field(ev, "type") {
            Some("stream_event") => {
                let event = ev.get("event").unwrap_or(&Value::Null);
                let prefix = &mut self.inflight.claude;
                match event["type"].as_str() {
                    Some("content_block_start") => {
                        match event["content_block"]["type"].as_str() {
                            Some("text") => { prefix.text.clear(); prefix.complete = true; }
                            Some("thinking") => { prefix.thinking.clear(); }
                            Some("tool_use" | "server_tool_use" | "mcp_tool_use") => {
                                prefix.tool = ToolPrefix { name: event["content_block"]["name"].as_str().map(str::to_owned),
                                    input: String::new(), index: event["index"].as_u64() };
                            }
                            _ => {}
                        }
                    }
                    Some("content_block_delta") if prefix.complete => {
                        let delta = &event["delta"];
                        let piece = delta["text"].as_str().or_else(|| delta["thinking"].as_str())
                            .or_else(|| delta["partial_json"].as_str()).unwrap_or("");
                        if prefix.text.len() + prefix.thinking.len() + prefix.tool.input.len() + piece.len() > MAX_FRAME / 2 {
                            prefix.complete = false;
                            prefix.text.clear(); prefix.thinking.clear(); prefix.tool.input.clear();
                            return;
                        }
                        match delta["type"].as_str() {
                            Some("text_delta") => prefix.text.push_str(piece),
                            Some("thinking_delta") => prefix.thinking.push_str(piece),
                            Some("input_json_delta") => prefix.tool.input.push_str(piece),
                            _ => {}
                        }
                    }
                    Some("content_block_stop") => prefix.tool = ToolPrefix::default(),
                    _ => {}
                }
            }
            Some("result" | "conversation_reset") => self.inflight.claude = ClaudePrefix::default(),
            Some("assistant") if ev.get("local_command_source").is_none() => {
                if let Some(blocks) = ev.get("message").and_then(|m| m.get("content")).and_then(Value::as_array) {
                    for block in blocks {
                        match block["type"].as_str() {
                            Some("text") => self.inflight.claude.text.clear(),
                            Some("thinking") => self.inflight.claude.thinking.clear(),
                            Some("tool_use") => self.inflight.claude.tool = ToolPrefix::default(),
                            _ => {}
                        }
                    }
                }
            }
            _ => {}
        }
        let Some(params) = params(ev) else { return };
        if str_field(ev, "method") == Some("session/update") {
            self.observe_acp_update(params);
            return;
        }
        let Some(thread) = str_field(params, "threadId") else { return };
        if !matches!(str_field(ev, "method"), Some("turn/started" | "turn/completed" | "item/agentMessage/delta" | "item/started" | "item/completed")) { return; }
        let prefix = self.inflight.codex.entry(thread.to_owned()).or_default();
        match str_field(ev, "method") {
            Some("turn/started") => {
                *prefix = CodexPrefix::default();
                prefix.turn_id = params.get("turn").and_then(|t| t.get("id")).and_then(Value::as_str).map(str::to_owned);
            }
            Some("item/agentMessage/delta") => {
                let item = str_field(params, "itemId").map(str::to_owned);
                if prefix.item_id.is_some() && prefix.item_id != item { *prefix = CodexPrefix::default(); }
                prefix.item_id = item;
                prefix.turn_id = str_field(params, "turnId").map(str::to_owned);
                let piece = str_field(params, "delta").unwrap_or("");
                if prefix.text.len() + piece.len() > MAX_FRAME / 2 {
                    prefix.complete = false;
                    prefix.text.clear();
                } else if prefix.complete { prefix.text.push_str(piece); }
            }
            Some("turn/completed") => { self.inflight.codex.remove(thread); }
            Some("item/started" | "item/completed") if params.get("item")
                .and_then(|i| i.get("type")).and_then(Value::as_str) == Some("agentMessage") => {
                prefix.text.clear(); prefix.complete = true;
            }
            _ => {}
        }
    }

    fn observe_acp_update(&mut self, params: &Map<String, Value>) {
        let update = params.get("update").unwrap_or(&Value::Null);
        let prefix = &mut self.inflight.acp;
        let piece = update["content"]["text"].as_str().unwrap_or("");
        match update["sessionUpdate"].as_str() {
            Some(kind @ ("agent_message_chunk" | "agent_thought_chunk")) => {
                if !piece.trim().is_empty() {
                    if kind == "agent_message_chunk" { prefix.thinking.clear(); } else { prefix.text.clear(); }
                }
                if prefix.text.len() + prefix.thinking.len() + piece.len() > MAX_FRAME / 2 {
                    *prefix = AcpPrefix { overflowed:true,..AcpPrefix::default() };
                    return;
                }
                // Depois do estouro só o fim chegaria: a prévia fica incompleta até a próxima mensagem.
                if prefix.overflowed { return; }
                prefix.complete = true;
                if kind == "agent_message_chunk" { prefix.text.push_str(piece) } else { prefix.thinking.push_str(piece) }
            }
            // Toda resposta do agy termina em `usage_update`, e texto depois de ferramenta é outra mensagem.
            Some("tool_call" | "usage_update") => *prefix = AcpPrefix::default(),
            _ => {}
        }
    }

    /// JSON-RPC do app-server do Codex (`cano.py:125-142`).
    fn observe_rpc(&mut self, ev: &Map<String, Value>, line: &str) {
        if let Some(id) = ev.get("id").filter(|v| !v.is_null()) {
            self.put(py_str(Some(id)), line);
            return;
        }
        match ev.get("method").and_then(Value::as_str) {
            Some("serverRequest/resolved") => {
                self.remove(&py_str(params(ev).and_then(|p| p.get("requestId"))));
            }
            Some("turn/completed") => {
                // Turno fechado leva os pedidos da thread junto, senão o snapshot repovoa um
                // cartão que o servidor já esqueceu.
                let thread = params(ev).and_then(|p| p.get("threadId")).cloned().unwrap_or(Value::Null);
                self.pending.retain(|(_, raw)| match parse_object(raw) {
                    None => true,
                    Some(req) => params(&req).and_then(|p| p.get("threadId")).unwrap_or(&Value::Null) != &thread,
                });
            }
            _ => {}
        }
    }

    /// Linha que o cliente mandou ao filho (`cano.py:144`).
    pub fn observe_client(&mut self, line: &str) {
        let Some(ev) = parse_object(line) else { return };
        match ev.get("type") {
            Some(Value::String(t)) if t == "user" => self.turn_open = true,
            Some(Value::String(t)) if t == "control_response" => {
                let rid = ev.get("response").and_then(Value::as_object).and_then(|r| r.get("request_id"));
                self.remove(&py_str(rid));
            }
            None | Some(Value::Null) if ev.get("method").and_then(Value::as_str).is_some_and(|m| ACP_TRACKED.contains(&m)) => {
                let Some(id) = ev.get("id").filter(|v| !v.is_null()) else { return };
                let method = str_field(&ev, "method").unwrap_or_default().to_owned();
                if method == "session/prompt" {
                    if !self.turn_open { self.inflight.acp = AcpPrefix::default(); }
                    self.turn_open = true;
                }
                self.acp_calls.push((py_str(Some(id)), method));
            }
            // Resposta JSON-RPC a um pedido do servidor.
            None | Some(Value::Null) if !ev.contains_key("method") => {
                if let Some(id) = ev.get("id").filter(|v| !v.is_null()) {
                    self.remove(&py_str(Some(id)));
                }
            }
            _ => {}
        }
    }

    pub fn snapshot(&self, pid: u32, stderr_tail: &VecDeque<String>, exited: Option<i64>) -> String {
        to_json(&Snapshot {
            kind: "cano_snapshot",
            versao: VERSION,
            pid,
            init: self.init.as_deref(),
            aberto: self.turn_open,
            pendentes: self.pending.iter().map(|(_, raw)| raw.as_str()).collect(),
            ultimo_result: self.last_result.as_deref(),
            rate_limit: self.rate_limit.as_deref(),
            stderr_tail,
            saiu: exited,
            inflight: &self.inflight,
        })
    }

    fn put(&mut self, key: String, line: &str) {
        if key == "invalid" { return; }
        // Chave repetida troca o valor e mantém a posição, como no dict.
        match self.pending.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = line.to_owned(),
            None => self.pending.push((key, line.to_owned())),
        }
    }

    fn remove(&mut self, key: &str) {
        self.pending.retain(|(k, _)| k != key);
    }
}

/// Campos e ordem de `cano.py:214-221`.
#[derive(Serialize)]
struct Snapshot<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    versao: u32,
    pid: u32,
    init: Option<&'a str>,
    aberto: bool,
    pendentes: Vec<&'a str>,
    ultimo_result: Option<&'a str>,
    rate_limit: Option<&'a str>,
    stderr_tail: &'a VecDeque<String>,
    saiu: Option<i64>,
    inflight: &'a Inflight,
}

#[derive(Serialize)]
struct StderrLine<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    linha: &'a str,
}

#[derive(Serialize)]
struct ExitLine<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    rc: Option<i64>,
    stderr_tail: &'a VecDeque<String>,
}

/// Serializa `cano_output` já terminado em `\n`, sem alocar `serde_json::Value` intermediário.
pub fn output_line(frame: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(frame.len() + 40);
    out.extend_from_slice(br#"{"type":"cano_output","frame":"#);
    serde_json::to_writer(&mut out, frame).expect("serializar string em Vec nunca falha");
    out.extend_from_slice(b"}\n");
    out
}

/// Resposta JSON-RPC pulada por passar do teto, trocada por um erro com o mesmo `id`: quem pediu sabe na hora que
/// ela não vem. `head` é o começo da linha. Pedido, notificação e linha do Claude devolvem `None`.
pub fn oversized_reply(head: &[u8], size: usize) -> Option<String> {
    let mut rest = head.trim_ascii_start().strip_prefix(b"{")?;
    let mut id = None;
    loop {
        let key = take_value(&mut rest)?;
        rest = rest.trim_ascii_start().strip_prefix(b":")?;
        match key.as_str()? {
            "result" | "error" => break,
            "id" => id = take_value(&mut rest).filter(|id| id.is_string() || id.is_number()),
            "jsonrpc" => { take_value(&mut rest)?; }
            _ => return None,
        }
        rest = rest.trim_ascii_start().strip_prefix(b",")?;
    }
    let id = id?;
    let mib = |bytes: usize| bytes.div_ceil(1024 * 1024);
    Some(serde_json::json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000,
        "message": format!("a resposta tem {} MB e passa do limite de {} MB do Hangar", mib(size), mib(MAX_FRAME)),
        "data": {"reason": "oversized_line", "bytes": size}}}).to_string())
}

/// Tira o próximo valor JSON do começo de `rest`.
fn take_value(rest: &mut &[u8]) -> Option<Value> {
    let input = *rest;
    let mut values = serde_json::Deserializer::from_slice(input).into_iter::<Value>();
    let value = values.next()?.ok()?;
    *rest = &input[values.byte_offset()..];
    Some(value)
}

/// `cano.py:101`.
pub fn stderr_line(line: &str) -> String {
    to_json(&StderrLine { kind: "cano_stderr", linha: line })
}

/// `cano.py:183`.
pub fn exit_line(rc: Option<i64>, stderr_tail: &VecDeque<String>) -> String {
    to_json(&ExitLine { kind: "cano_saiu", rc, stderr_tail })
}

/// Serializa `cano_input_ack` já terminado em `\n`, sem montar `serde_json::Value`.
#[allow(dead_code)] // incluído também em `tests/cano_v2.rs` via `mod protocol`.
pub fn input_ack_line(operation_id: &str, outcome: &str) -> Vec<u8> {
    #[derive(Serialize)]
    struct Ack<'a> {
        #[serde(rename = "type")]
        kind: &'static str,
        operation_id: &'a str,
        outcome: &'a str,
    }
    let mut out = Vec::with_capacity(operation_id.len() + outcome.len() + 64);
    serde_json::to_writer(&mut out, &Ack { kind: "cano_input_ack", operation_id, outcome })
        .expect("struct sem mapa sempre vira JSON");
    out.push(b'\n');
    out
}

fn deserialize_present<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    let _ = IgnoredAny::deserialize(d)?;
    Ok(true)
}

/// Exige objeto JSON (rejeitando arrays posicionais aceitos pelo `Deserialize` derivado de struct).
struct MapOnly<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for MapOnly<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> de::Visitor<'de> for V<T> {
            type Value = MapOnly<T>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("objeto JSON")
            }
            fn visit_map<A: de::MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                T::deserialize(de::value::MapAccessDeserializer::new(map)).map(MapOnly)
            }
        }
        deserializer.deserialize_map(V(std::marker::PhantomData))
    }
}

#[derive(Deserialize)]
struct ChildProbe<'a> {
    #[serde(rename = "type", default, borrow)]
    kind: Option<Cow<'a, str>>,
    #[serde(default)]
    parent_tool_use_id: Option<IgnoredAny>,
    #[serde(rename = "method", default, deserialize_with = "deserialize_present")]
    has_method: bool,
    #[serde(default, borrow)]
    event: Option<MapOnly<ClaudeStreamEvent<'a>>>,
}

#[derive(Deserialize)]
struct ClaudeStreamEvent<'a> {
    #[serde(rename = "type", default, borrow)]
    kind: Option<Cow<'a, str>>,
    #[serde(default)]
    index: Option<u64>,
    #[serde(default, borrow)]
    content_block: Option<MapOnly<ClaudeContentBlock<'a>>>,
    #[serde(default, borrow)]
    delta: Option<MapOnly<ClaudeDelta<'a>>>,
}

#[derive(Deserialize)]
struct ClaudeContentBlock<'a> {
    #[serde(rename = "type", default, borrow)]
    kind: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    name: Option<Cow<'a, str>>,
}

#[derive(Deserialize)]
struct ClaudeDelta<'a> {
    #[serde(rename = "type", default, borrow)]
    kind: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    text: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    thinking: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    partial_json: Option<Cow<'a, str>>,
}

fn to_json<T: Serialize>(v: &T) -> String {
    serde_json::to_string(v).expect("struct sem mapa sempre vira JSON")
}

fn str_field<'a>(ev: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    ev.get(key).and_then(Value::as_str)
}

/// Apenas deltas parciais e batimentos podem ser descartados sob pressão de fila; controle,
/// ciclo de vida, `result`, `message_start`/`message_delta`, eco `user` e `system/init` nunca são descartados.
fn is_droppable_child_frame(ev: &Map<String, Value>) -> bool {
    match str_field(ev, "type") {
        Some("stream_event") => ev.get("event")
            .and_then(Value::as_object)
            .and_then(|inner| str_field(inner, "type"))
            == Some("content_block_delta"),
        Some("tool_progress" | "keep_alive") => true,
        Some(_) => false,
        None => {
            if ev.contains_key("id") {
                return false;
            }
            let Some(method) = str_field(ev, "method") else { return false };
            if method.ends_with("/delta") || method.ends_with("Delta") {
                return true;
            }
            method == "session/update"
                && params(ev)
                    .and_then(|p| p.get("update"))
                    .and_then(Value::as_object)
                    .and_then(|u| str_field(u, "sessionUpdate"))
                    .is_some_and(|kind| matches!(kind, "agent_message_chunk" | "agent_thought_chunk"))
        }
    }
}

/// `ev.get("params") or {}`: o que não é objeto conta como vazio.
fn params(ev: &Map<String, Value>) -> Option<&Map<String, Value>> {
    ev.get("params").and_then(Value::as_object)
}

// O tipo do ID faz parte da correlação JSON-RPC.
fn py_str(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => format!("s:{s}"),
        Some(Value::Number(n)) if n.is_i64() => format!("i:{n}"),
        _ => "invalid".to_owned(),
    }
}

fn parse_object(line: &str) -> Option<Map<String, Value>> {
    let value: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        // O `json.loads` aceita `\ud800` sem par e o serde_json não; a linha guardada é a crua,
        // então trocar o escape só para ler os campos não muda nada do que sai.
        Err(_) => serde_json::from_str(&scrub_lone_surrogates(line)?).ok()?,
    };
    match value {
        Value::Object(m) => Some(m),
        _ => None,
    }
}

/// Troca escape de surrogate (D800-DFFF) sem par pelo escape de U+FFFD. None quando não havia nada para trocar.
fn scrub_lone_surrogates(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let (mut i, mut copied, mut changed) = (0, 0, false);
    while i < b.len() {
        if b[i] != b'\\' {
            i += 1;
            continue;
        }
        if b.get(i + 1) != Some(&b'u') {
            i += 2; // outro escape, inclusive `\\`
            continue;
        }
        let Some(cp) = hex4(b, i + 2) else {
            i += 2;
            continue;
        };
        if (0xD800..0xDC00).contains(&cp)
            && b.get(i + 6) == Some(&b'\\')
            && b.get(i + 7) == Some(&b'u')
            && hex4(b, i + 8).is_some_and(|lo| (0xDC00..0xE000).contains(&lo))
        {
            i += 12;
            continue;
        }
        if (0xD800..0xE000).contains(&cp) {
            out.push_str(&s[copied..i]);
            out.push_str("\\ufffd");
            copied = i + 6;
            changed = true;
        }
        i += 6;
    }
    if !changed {
        return None;
    }
    out.push_str(&s[copied..]);
    Some(out)
}

fn hex4(b: &[u8], at: usize) -> Option<u32> {
    let digits = std::str::from_utf8(b.get(at..at + 4)?).ok()?;
    u32::from_str_radix(digits, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(t: &Tracker) -> Value {
        serde_json::from_str(&t.snapshot(42, &VecDeque::from(["aviso".to_owned()]), None)).unwrap()
    }

    fn pending_ids(t: &Tracker) -> Vec<Value> {
        snap(t)["pendentes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|raw| {
                let ev: Value = serde_json::from_str(raw.as_str().unwrap()).unwrap();
                ev.get("request_id").or_else(|| ev.get("id")).cloned().unwrap()
            })
            .collect()
    }

    #[test]
    fn only_a_reply_above_the_ceiling_becomes_an_error_with_its_id() {
        let reply = |head: &str| oversized_reply(head.as_bytes(), 21_599_052)
            .map(|line| serde_json::from_str::<Value>(&line).unwrap());
        for (head, id) in [
            (r#"{"id":"hangar:1:2","result":{"thread":{"id":"t1"#, serde_json::json!("hangar:1:2")),
            (r#"{ "jsonrpc": "2.0", "id": 7, "result": {"x":"#, serde_json::json!(7)),
        ] {
            let error = reply(head).unwrap();
            assert_eq!(error["id"], id);
            assert_eq!(error["error"]["data"], serde_json::json!({"reason": "oversized_line", "bytes": 21_599_052}));
            assert!(error["error"]["message"].as_str().unwrap().contains("21 MB"), "{error}");
        }
        for head in [
            r#"{"id":7,"method":"item/tool/call","params":{"x":"#,
            r#"{"method":"item/completed","params":{"x":"#,
            r#"{"type":"user","message":{"x":"#,
            r#"{"result":{"x":"#,
            r#"{"id":null,"result":{"x":"#,
            "",
        ] {
            assert_eq!(reply(head), None, "{head}");
        }
    }

    #[test]
    fn snapshot_has_the_fields_and_types_of_cano_py() {
        let mut t = Tracker::default();
        let init = r#"{"type": "system", "subtype": "init", "session_id": "sid-1"}"#;
        t.observe_child(init);
        let s = snap(&t);
        let keys: Vec<&str> = s.as_object().unwrap().keys().map(String::as_str).collect();
        let mut expected = vec![
            "type", "versao", "pid", "init", "aberto", "pendentes", "ultimo_result", "rate_limit",
            "stderr_tail", "saiu", "inflight",
        ];
        let mut got = keys.clone();
        got.sort();
        expected.sort();
        assert_eq!(got, expected);
        assert_eq!(s["type"], "cano_snapshot");
        assert_eq!(s["versao"], 2);
        assert_eq!(s["pid"], 42);
        assert_eq!(s["init"], init); // a linha crua, como string
        assert_eq!(s["aberto"], false);
        assert_eq!(s["pendentes"], serde_json::json!([]));
        assert!(s["ultimo_result"].is_null() && s["rate_limit"].is_null() && s["saiu"].is_null());
        assert_eq!(s["stderr_tail"], serde_json::json!(["aviso"]));
    }

    #[test]
    fn claude_turn_with_pending_permission_then_answered() {
        let mut t = Tracker::default();
        t.observe_client(r#"{"type": "user", "message": {"content": []}}"#);
        t.observe_child(r#"{"type": "control_request", "request_id": "perm-1", "request": {"subtype": "can_use_tool"}}"#);
        assert_eq!(snap(&t)["aberto"], true);
        assert_eq!(pending_ids(&t), vec![Value::from("perm-1")]);
        t.observe_client(r#"{"type": "control_response", "response": {"subtype": "success", "request_id": "perm-1"}}"#);
        assert!(pending_ids(&t).is_empty());
        let result = r#"{"type": "result", "subtype": "success"}"#;
        t.observe_child(result);
        let s = snap(&t);
        assert_eq!(s["aberto"], false);
        assert_eq!(s["ultimo_result"], result);
    }

    #[test]
    fn result_clears_pending_and_lifecycle_opens_turn() {
        let mut t = Tracker::default();
        t.observe_child(r#"{"type": "command_lifecycle", "state": "started"}"#);
        t.observe_child(r#"{"type": "sdk_control_request", "request_id": 7}"#);
        t.observe_child(r#"{"type": "command_lifecycle", "state": "finished"}"#);
        assert_eq!(snap(&t)["aberto"], true);
        assert_eq!(pending_ids(&t), vec![Value::from(7)]);
        t.observe_child(r#"{"type": "result"}"#);
        assert_eq!(snap(&t)["aberto"], false);
        assert!(pending_ids(&t).is_empty());
    }

    #[test]
    fn cancel_and_rate_limit() {
        let mut t = Tracker::default();
        t.observe_child(r#"{"type": "control_request", "request_id": "a"}"#);
        t.observe_child(r#"{"type": "control_request", "request_id": "b"}"#);
        t.observe_child(r#"{"type": "control_cancel_request", "request_id": "a"}"#);
        assert_eq!(pending_ids(&t), vec![Value::from("b")]);
        let rl = r#"{"type": "rate_limit_event", "rate_limit_info": {}}"#;
        t.observe_child(rl);
        assert_eq!(snap(&t)["rate_limit"], rl);
    }

    #[test]
    fn repeated_id_keeps_its_position() {
        let mut t = Tracker::default();
        t.observe_child(r#"{"type": "control_request", "request_id": "a", "v": 1}"#);
        t.observe_child(r#"{"type": "control_request", "request_id": "b"}"#);
        t.observe_child(r#"{"type": "control_request", "request_id": "a", "v": 2}"#);
        let s = snap(&t);
        let first: Value = serde_json::from_str(s["pendentes"][0].as_str().unwrap()).unwrap();
        assert_eq!((first["request_id"].clone(), first["v"].clone()), (Value::from("a"), Value::from(2)));
        assert_eq!(pending_ids(&t), vec![Value::from("a"), Value::from("b")]);
    }

    #[test]
    fn jsonrpc_requests_resolutions_and_turn_completed() {
        let mut t = Tracker::default();
        t.observe_child(r#"{"jsonrpc": "2.0", "id": 0, "method": "item/commandExecution/requestApproval", "params": {"threadId": "th"}}"#);
        t.observe_child(r#"{"jsonrpc": "2.0", "id": 1, "method": "item/fileChange/requestApproval", "params": {"threadId": "th"}}"#);
        t.observe_child(r#"{"jsonrpc": "2.0", "id": 2, "method": "item/fileChange/requestApproval", "params": {"threadId": "outra"}}"#);
        t.observe_child(r#"{"jsonrpc": "2.0", "id": 3, "method": "x/requestApproval", "params": {"threadId": "th"}}"#);
        assert_eq!(pending_ids(&t).len(), 4);
        // resposta do cliente: sem type e sem method
        t.observe_client(r#"{"jsonrpc": "2.0", "id": 0, "result": {"decision": "accept"}}"#);
        // outro cliente respondeu: o servidor avisa
        t.observe_child(r#"{"jsonrpc": "2.0", "method": "serverRequest/resolved", "params": {"threadId": "th", "requestId": 3}}"#);
        assert_eq!(pending_ids(&t), vec![Value::from(1), Value::from(2)]);
        t.observe_child(r#"{"jsonrpc": "2.0", "method": "turn/completed", "params": {"threadId": "th"}}"#);
        assert_eq!(pending_ids(&t), vec![Value::from(2)]);
    }

    #[test]
    fn integer_and_string_ids_remain_distinct() {
        let mut t = Tracker::default();
        t.observe_child(r#"{"jsonrpc": "2.0", "id": 1, "method": "m"}"#);
        t.observe_client(r#"{"id": "1"}"#);
        assert_eq!(pending_ids(&t), vec![Value::from(1)]);
    }

    #[test]
    fn client_line_with_method_is_not_an_answer() {
        let mut t = Tracker::default();
        t.observe_child(r#"{"jsonrpc": "2.0", "id": 5, "method": "m"}"#);
        t.observe_client(r#"{"jsonrpc": "2.0", "id": 5, "method": "turn/start"}"#);
        assert_eq!(pending_ids(&t), vec![Value::from(5)]);
    }

    #[test]
    fn failed_guard_falls_through_to_jsonrpc_like_elif() {
        let mut t = Tracker::default();
        t.observe_child(r#"{"type": "system", "subtype": "status", "method": "x", "id": 9}"#);
        assert!(snap(&t)["init"].is_null());
        assert_eq!(pending_ids(&t), vec![Value::from(9)]);
    }

    #[test]
    fn lone_surrogate_line_is_still_observed_and_kept_raw() {
        let mut t = Tracker::default();
        let line = "{\"type\": \"control_request\", \"request_id\": \"p\", \"input\": \"corte \\ud83d\"}";
        t.observe_child(line);
        assert_eq!(snap(&t)["pendentes"][0], line);
        let result = "{\"type\": \"result\", \"result\": \"fim \\udc00 e \\\\ud800\"}";
        t.observe_child(result);
        assert_eq!(snap(&t)["aberto"], false);
        assert_eq!(snap(&t)["ultimo_result"], result);
    }

    #[test]
    fn scrub_keeps_valid_pairs_and_escaped_backslashes() {
        let pair = "\"\\ud83d\\ude00\"";
        assert_eq!(scrub_lone_surrogates(pair), None);
        assert_eq!(scrub_lone_surrogates("\"\\\\ud800\""), None); // barra escapada: texto, não escape
        let lone_then_pair = "\"a\\ud800\\ud83d\\ude00b\"";
        let fixed = "\"a\\ufffd\\ud83d\\ude00b\"";
        assert_eq!(scrub_lone_surrogates(lone_then_pair).as_deref(), Some(fixed));
    }

    /// Linhas reais do `agy acp` (`crates/hangar-antigravity/tests/fixtures/acp-permission.jsonl`), com os
    /// pedidos do cliente entre elas.
    #[test]
    fn an_acp_turn_opens_on_the_prompt_keeps_the_permission_and_closes_on_the_answer() {
        let mut t = Tracker::default();
        t.observe_client(r#"{"jsonrpc":"2.0","id":3,"method":"session/new","params":{"cwd":"/w","mcpServers":[]}}"#);
        let opened = r#"{"jsonrpc":"2.0","id":3,"result":{"sessionId":"9abf1fce-b58c-43c2-98be-8071a4843f8d"}}"#;
        t.observe_child(opened);
        assert_eq!(snap(&t)["init"], opened);
        assert_eq!(snap(&t)["aberto"], false);
        t.observe_client(r#"{"jsonrpc":"2.0","id":4,"method":"session/prompt","params":{"sessionId":"9abf1fce-b58c-43c2-98be-8071a4843f8d","prompt":[]}}"#);
        assert_eq!(snap(&t)["aberto"], true);
        t.observe_child(r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Vou "}}}}"#);
        t.observe_child(r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"apagar."}}}}"#);
        assert_eq!(snap(&t)["inflight"]["acp"]["text"], "Vou apagar.");
        t.observe_child(r#"{"jsonrpc":"2.0","id":"1","method":"session/request_permission","params":{"sessionId":"s","toolCall":{"toolCallId":"t1"},"options":[]}}"#);
        assert_eq!(pending_ids(&t), vec![Value::from("1")]);
        t.observe_client(r#"{"jsonrpc":"2.0","id":"1","result":{"outcome":{"outcome":"selected","optionId":"deny"}}}"#);
        assert!(pending_ids(&t).is_empty());
        t.observe_child(r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"tool_call","toolCallId":"t2"}}}"#);
        assert_eq!(snap(&t)["inflight"]["acp"]["text"], "");
        let ended = r#"{"jsonrpc":"2.0","id":4,"result":{"stopReason":"end_turn"}}"#;
        t.observe_child(ended);
        let s = snap(&t);
        assert_eq!(s["aberto"], false);
        assert_eq!(s["ultimo_result"], ended);
        assert_eq!(s["init"], opened, "o fim do turno não troca a conversa aberta");
    }

    /// Orientação: um segundo prompt no meio do turno; o turno só fecha quando os dois responderem.
    #[test]
    fn a_second_acp_prompt_keeps_the_turn_open_until_both_answer() {
        let mut t = Tracker::default();
        t.observe_client(r#"{"jsonrpc":"2.0","id":4,"method":"session/prompt","params":{}}"#);
        t.observe_client(r#"{"jsonrpc":"2.0","id":5,"method":"session/prompt","params":{}}"#);
        t.observe_child(r#"{"jsonrpc":"2.0","id":4,"result":{"stopReason":"cancelled"}}"#);
        assert_eq!(snap(&t)["aberto"], true);
        t.observe_child(r#"{"jsonrpc":"2.0","id":5,"result":{"stopReason":"end_turn"}}"#);
        assert_eq!(snap(&t)["aberto"], false);
    }

    /// Resposta que o cliente não pediu (ou com erro na abertura) não vira conversa aberta.
    #[test]
    fn an_acp_error_on_open_is_not_the_init() {
        let mut t = Tracker::default();
        t.observe_child(r#"{"jsonrpc":"2.0","id":9,"result":{"sessionId":"x"}}"#);
        t.observe_client(r#"{"jsonrpc":"2.0","id":3,"method":"session/resume","params":{}}"#);
        t.observe_child(r#"{"jsonrpc":"2.0","id":3,"error":{"code":-32000,"message":"not found"}}"#);
        assert!(snap(&t)["init"].is_null());
    }

    #[test]
    fn invalid_or_non_object_lines_are_ignored() {
        let mut t = Tracker::default();
        t.observe_child("não é json");
        t.observe_child("[1, 2]");
        t.observe_client(r#""user""#);
        let s = snap(&t);
        assert_eq!(s["aberto"], false);
        assert!(s["init"].is_null());
    }

    #[test]
    fn stderr_and_exit_lines() {
        let s: Value = serde_json::from_str(&stderr_line("tchau")).unwrap();
        assert_eq!(s, serde_json::json!({"type": "cano_stderr", "linha": "tchau"}));
        let tail = VecDeque::from(["tchau".to_owned()]);
        let e: Value = serde_json::from_str(&exit_line(Some(3), &tail)).unwrap();
        assert_eq!(e, serde_json::json!({"type": "cano_saiu", "rc": 3, "stderr_tail": ["tchau"]}));
    }

    #[test]
    fn droppable_classification_protects_lifecycle_and_drops_chunks() {
        let mut t = Tracker::default();
        assert!(t.observe_child(r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"a"}}}"#));
        assert!(!t.observe_child(r#"{"type":"stream_event","event":{"type":"message_start"}}"#));
        assert!(!t.observe_child(r#"{"type":"stream_event","event":{"type":"message_delta","usage":{"output_tokens":1}}}"#));
        assert!(!t.observe_child(r#"{"type":"stream_event","event":{"type":"content_block_stop"}}"#));
        assert!(t.observe_child(r#"{"type":"tool_progress"}"#));
        assert!(t.observe_child(r#"{"type":"keep_alive"}"#));
        assert!(t.observe_child(r#"{"jsonrpc":"2.0","method":"item/agentMessage/delta","params":{}}"#));
        assert!(t.observe_child(r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk"}}}"#));
        assert!(t.observe_child(r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_thought_chunk"}}}"#));
        assert!(!t.observe_child(r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"tool_call"}}}"#));
        assert!(!t.observe_child(r#"{"jsonrpc":"2.0","id":1,"method":"session/request_permission","params":{}}"#));
    }

    #[test]
    fn fast_path_matches_inflight_and_handles_surrogates_and_subagents() {
        let mut t = Tracker::default();
        assert!(!t.observe_child(r#"{"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"text"}}}"#));
        assert!(t.observe_child(r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"olá "}}}"#));
        // Delta de subagente (parent_tool_use_id preenchido) é descartável e não entra na prévia da raiz.
        assert!(t.observe_child(r#"{"type":"stream_event","parent_tool_use_id":"toolu_1","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"sub"}}}"#));
        // Delta com surrogate UTF-16 solto cai no fallback com scrub e continua sendo observado.
        assert!(t.observe_child("{\"type\":\"stream_event\",\"event\":{\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"\\ud83d\"}}}"));
        assert_eq!(snap(&t)["inflight"]["claude"]["text"], "olá \u{FFFD}");

        // Bloco de ferramenta no caminho rápido.
        assert!(!t.observe_child(r#"{"type":"stream_event","event":{"type":"content_block_start","index":2,"content_block":{"type":"tool_use","name":"Bash"}}}"#));
        assert!(t.observe_child(r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"input_json_delta","partial_json":"{\"cmd\":\"ls\"}"}}}"#));
        assert_eq!(snap(&t)["inflight"]["claude"]["tool"]["name"], "Bash");
        assert_eq!(snap(&t)["inflight"]["claude"]["tool"]["index"], 2);
        assert_eq!(snap(&t)["inflight"]["claude"]["tool"]["input"], "{\"cmd\":\"ls\"}");
        assert!(!t.observe_child(r#"{"type":"stream_event","event":{"type":"content_block_stop"}}"#));
        assert!(snap(&t)["inflight"]["claude"]["tool"]["name"].is_null());

        // `output_line` gera envelope v2 válido terminado em `\n`.
        let raw = r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"a\"b\\c"}}}"#;
        let encoded = output_line(raw);
        assert!(encoded.ends_with(b"\n"));
        let envelope: Value = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(envelope["type"], "cano_output");
        assert_eq!(envelope["frame"], raw);
    }

    #[test]
    fn fast_path_rejects_positional_arrays_and_deep_results() {
        let mut t = Tracker::default();
        let prev_result = r#"{"type":"result","subtype":"success"}"#;
        t.observe_child(prev_result);
        t.observe_client(r#"{"type":"user","message":{"role":"user","content":"oi"}}"#);
        t.observe_child(r#"{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool"}}"#);
        assert_eq!(snap(&t)["aberto"], true);

        // Arrays posicionais não podem fechar turno, limpar permissões nem poluir inflight.
        assert!(!t.observe_child(r#"["result"]"#));
        assert!(!t.observe_child(r#"["stream_event",null,false,["content_block_delta",null,null,["text_delta","x"]]]"#));
        assert!(!t.observe_child(r#"{"type":"stream_event","event":["content_block_delta",null,null,["text_delta","y"]]}"#));
        assert_eq!(snap(&t)["aberto"], true);
        assert_eq!(pending_ids(&t), vec![Value::from("r1")]);
        assert_eq!(snap(&t)["inflight"]["claude"]["text"], "");

        // `result` acima do limite de profundidade do `serde_json::Value` é rejeitado preservando o snapshot anterior.
        let deep = format!(r#"{{"type":"result","extra":{}{}}}"#, "[".repeat(130), "]".repeat(130));
        assert!(!t.observe_child(&deep));
        let s = snap(&t);
        assert_eq!(s["aberto"], true);
        assert_eq!(s["ultimo_result"], prev_result);
        assert_eq!(pending_ids(&t), vec![Value::from("r1")]);
    }

    #[test]
    fn acp_inflight_resets_between_replies_on_usage_thought_and_new_prompt() {
        let mut t = Tracker::default();
        t.observe_client(r#"{"jsonrpc":"2.0","id":4,"method":"session/prompt","params":{}}"#);
        t.observe_child(r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Primeira."}}}}"#);
        assert_eq!(snap(&t)["inflight"]["acp"]["text"], "Primeira.");
        // `usage_update` fecha a resposta em voo no snapshot de religação.
        t.observe_child(r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"usage_update","used":100,"size":1000}}}"#);
        assert_eq!(snap(&t)["inflight"]["acp"]["text"], "");
        assert_eq!(snap(&t)["inflight"]["acp"]["thinking"], "");

        // Transição texto -> pensamento -> texto limpa o buffer anterior.
        t.observe_child(r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Antes."}}}}"#);
        t.observe_child(r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"Pensando"}}}}"#);
        assert_eq!(snap(&t)["inflight"]["acp"]["text"], "");
        assert_eq!(snap(&t)["inflight"]["acp"]["thinking"], "Pensando");
        t.observe_child(r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Depois."}}}}"#);
        assert_eq!(snap(&t)["inflight"]["acp"]["thinking"], "");
        assert_eq!(snap(&t)["inflight"]["acp"]["text"], "Depois.");

        // Novo `session/prompt` com turno fechado zera prévia residual de saída espontânea.
        let mut t2 = Tracker::default();
        t2.observe_child(r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Avulso."}}}}"#);
        assert_eq!(snap(&t2)["inflight"]["acp"]["text"], "Avulso.");
        t2.observe_client(r#"{"jsonrpc":"2.0","id":1,"method":"session/prompt","params":{}}"#);
        assert_eq!(snap(&t2)["inflight"]["acp"]["text"], "");

        // Resposta de prompt anterior enquanto um segundo prompt (`Steer`) segue aberto zera `inflight.acp`.
        let mut t3 = Tracker::default();
        t3.observe_client(r#"{"jsonrpc":"2.0","id":1,"method":"session/prompt","params":{}}"#);
        t3.observe_child(r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Cancelado."}}}}"#);
        t3.observe_client(r#"{"jsonrpc":"2.0","id":2,"method":"session/prompt","params":{}}"#);
        t3.observe_child(r#"{"jsonrpc":"2.0","id":1,"result":{"stopReason":"cancelled"}}"#);
        assert_eq!(snap(&t3)["aberto"], true);
        assert_eq!(snap(&t3)["inflight"]["acp"]["text"], "");
        t3.observe_child(r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Novo."}}}}"#);
        assert_eq!(snap(&t3)["inflight"]["acp"]["text"], "Novo.");
    }
}
