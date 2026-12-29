//! O que um turno do agente deixou no transcript, para a telemetria por resposta: modelo, esforço, modo rápido,
//! permissão, plano, desfecho, subagente e tokens. Sai o valor cru do agente; quem conta fecha cada um numa lista.
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use memchr::memmem;
use serde_json::Value;

use crate::Provider;

/// Começo do arquivo lido como contexto: Kimi, Pi, omp e Codex gravam modelo, esforço e permissão na abertura.
const HEAD: u64 = 256 * 1024;
/// Trecho antes do turno: o pedido da pessoa (permissão do Claude) e o contexto do turno do Codex vêm antes do sinal.
const BACK: u64 = 1024 * 1024;
/// A leitura roda a cada resposta: turno maior que isto fica sem fatos.
const MAX_TURN: u64 = 64 * 1024 * 1024;
/// Sufixo de esforço no id de modelo do agy (`gemini-4-neon-high`); a telemetria corta os mesmos.
const AGY_EFFORTS: &[&str] = &["minimal", "low", "medium", "high", "xhigh", "max"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TurnOutcome {
    Completed,
    Failed,
    Interrupted,
    #[default]
    Unknown,
}

/// Soma do turno por tipo; `None` quando o agente não informa aquele tipo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TurnTokens {
    pub input: Option<u64>,
    pub cache_read: Option<u64>,
    pub cache_write: Option<u64>,
    pub output: Option<u64>,
    pub reasoning: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TurnFacts {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub tier: Option<String>,
    pub permission: Option<String>,
    pub plan: Option<bool>,
    pub outcome: TurnOutcome,
    pub subagents: bool,
    pub tokens: TurnTokens,
}

struct Acc {
    provider: Provider,
    needles: Vec<memmem::Finder<'static>>,
    facts: TurnFacts,
    /// Claude grava o mesmo uso em várias linhas da mesma mensagem; o Codex, o total de cada turno dele.
    by_message: HashMap<String, TurnTokens>,
    /// Uso por resposta do Codex (`payload.usage` pelo `response_id`): só vale sem o total do turno.
    codex_responses: HashMap<String, TurnTokens>,
    /// Contagem por chamada do Codex: só vale sem o total do turno nem o uso por resposta, que a repetem.
    codex_counts: TurnTokens,
    /// O Codex repete o `token_count` sem uso novo; só conta quando o total da sessão muda.
    codex_total: Option<u64>,
    /// A conversa dona do rollout (o primeiro `session_meta`): uso de outra `thread_id` não é deste turno.
    codex_thread: Option<String>,
    /// O `claude --resume` regrava respostas antigas no fim do arquivo: elas não são deste turno.
    rewrite: crate::claude::RewriteFilter,
}

impl TurnTokens {
    fn add(&mut self, other: TurnTokens) {
        fn sum(total: &mut Option<u64>, part: Option<u64>) {
            if let Some(part) = part { *total = Some(total.unwrap_or(0).saturating_add(part)); }
        }
        sum(&mut self.input, other.input);
        sum(&mut self.cache_read, other.cache_read);
        sum(&mut self.cache_write, other.cache_write);
        sum(&mut self.output, other.output);
        sum(&mut self.reasoning, other.reasoning);
    }
}

impl Acc {
    fn new(provider: Provider) -> Acc {
        Acc { provider, needles: needles(provider).iter().map(|needle| memmem::Finder::new(needle.as_bytes())).collect(),
            facts: TurnFacts::default(), by_message: HashMap::new(), codex_responses: HashMap::new(),
            codex_counts: TurnTokens::default(), codex_total: None, codex_thread: None, rewrite: crate::claude::RewriteFilter::default() }
    }

    fn line(&mut self, value: &Value, turn: bool) {
        match self.provider {
            Provider::Claude | Provider::ClaudeHeadless | Provider::OpenCode => self.claude(value, turn),
            Provider::Codex => self.codex(value, turn),
            Provider::Kimi => self.kimi(value, turn),
            Provider::Pi | Provider::Omp => self.pi(value, turn),
            Provider::Antigravity => self.antigravity(value, turn),
            Provider::Orq => {}
        }
    }

    fn set_model(&mut self, model: Option<&str>) {
        if let Some(model) = model.map(str::trim).filter(|m| !m.is_empty()) { self.facts.model = Some(model.to_owned()); }
    }

    fn set_effort(&mut self, effort: Option<&str>) {
        if let Some(effort) = effort.map(str::trim).filter(|e| !e.is_empty()) { self.facts.effort = Some(effort.to_owned()); }
    }

    fn claude(&mut self, value: &Value, turn: bool) {
        if value["isSidechain"] == true { return; }
        if let Some(object) = value.as_object() && !self.rewrite.keep(object) { return; }
        match value["type"].as_str() {
            Some("user") => {
                if let Some(mode) = value["permissionMode"].as_str() {
                    self.facts.permission = Some(mode.to_owned());
                    self.facts.plan = Some(mode == "plan");
                }
                if turn && claude_interrupted(&value["message"]["content"]) { self.facts.outcome = TurnOutcome::Interrupted; }
            }
            Some("assistant") => {
                if turn && value["isApiErrorMessage"] == true {
                    self.facts.outcome = TurnOutcome::Failed;
                    return;
                }
                let message = &value["message"];
                if message["model"].as_str().is_none_or(|m| m == "<synthetic>") { return; }
                self.set_model(message["model"].as_str());
                self.set_effort(value["effort"].as_str());
                if !turn { return; }
                let blocks = message["content"].as_array().into_iter().flatten();
                if blocks.filter(|b| b["type"] == "tool_use").any(|b| matches!(b["name"].as_str(), Some("Agent" | "Task"))) {
                    self.facts.subagents = true;
                }
                let usage = &message["usage"];
                if let Some(speed) = usage["speed"].as_str() { self.facts.tier = Some(speed.to_owned()); }
                if usage.is_object() {
                    let tokens = TurnTokens {
                        input: usage["input_tokens"].as_u64(),
                        cache_read: usage["cache_read_input_tokens"].as_u64(),
                        cache_write: usage["cache_creation_input_tokens"].as_u64(),
                        output: usage["output_tokens"].as_u64(),
                        reasoning: usage["output_tokens_details"]["thinking_tokens"].as_u64(),
                    };
                    match message["id"].as_str().or_else(|| value["requestId"].as_str()) {
                        Some(key) => { self.by_message.insert(key.to_owned(), tokens); }
                        None => self.facts.tokens.add(tokens),
                    }
                }
                // Linha parcial sai sem `stop_reason`: só a resposta fechada diz que o turno acabou.
                self.facts.outcome = match message["stop_reason"].as_str() { None | Some("tool_use") => TurnOutcome::Unknown, Some(_) => TurnOutcome::Completed };
            }
            Some("system") if turn && value["subtype"] == "turn_duration" && self.facts.outcome == TurnOutcome::Unknown => {
                self.facts.outcome = TurnOutcome::Completed;
            }
            _ => {}
        }
    }

    fn codex(&mut self, value: &Value, turn: bool) {
        let payload = &value["payload"];
        match value["type"].as_str() {
            Some("session_meta") if self.codex_thread.is_none() => {
                self.codex_thread = payload["id"].as_str().or_else(|| payload["session_id"].as_str()).map(str::to_owned);
            }
            Some("turn_context") => {
                self.set_model(payload["model"].as_str());
                self.set_effort(payload["effort"].as_str());
                if let Some(sandbox) = payload["sandbox_policy"]["type"].as_str() { self.facts.permission = Some(sandbox.to_owned()); }
                if let Some(mode) = payload["collaboration_mode"]["mode"].as_str() { self.facts.plan = Some(mode == "plan"); }
            }
            Some("event_msg") => match payload["type"].as_str() {
                Some("thread_settings_applied") => {
                    let settings = &payload["thread_settings"];
                    self.set_model(settings["model"].as_str());
                    self.set_effort(settings["reasoning_effort"].as_str());
                    if let Some(tier) = settings["service_tier"].as_str() { self.facts.tier = Some(tier.to_owned()); }
                    if let Some(mode) = settings["collaboration_mode"]["mode"].as_str() { self.facts.plan = Some(mode == "plan"); }
                }
                Some("token_count") => {
                    let total = payload["info"]["total_token_usage"]["total_tokens"].as_u64();
                    let repeated = total.is_some() && total == self.codex_total;
                    if total.is_some() { self.codex_total = total; }
                    if turn && !repeated && let Some(last) = payload["info"]["last_token_usage"].as_object() {
                        self.codex_counts.add(codex_usage(last));
                    }
                }
                Some("task_complete") if turn => {
                    self.facts.outcome = if payload["error"].is_null() { TurnOutcome::Completed } else { TurnOutcome::Failed };
                }
                Some("turn_aborted") if turn => self.facts.outcome = TurnOutcome::Interrupted,
                Some("item_completed") if turn && matches!(payload["item"]["type"].as_str(), Some("SubAgentActivity" | "CollabAgentToolCall")) => {
                    self.facts.subagents = true;
                }
                _ => {}
            },
            Some("response_item") if turn && payload["type"] == "function_call" && payload["name"] == "spawn_agent" => {
                self.facts.subagents = true;
            }
            Some("token_usage_record") if turn => {
                let thread = payload["thread_id"].as_str().filter(|t| !t.is_empty());
                if thread.is_some_and(|t| self.codex_thread.as_deref().is_some_and(|own| own != t)) { return; }
                if let Some(usage) = payload["turn_token_usage"].as_object() {
                    let key = payload["turn_id"].as_str().filter(|id| !id.is_empty()).map_or_else(
                        || format!("sem-id:{}", self.by_message.len()), str::to_owned);
                    self.by_message.insert(key, codex_usage(usage));
                } else if let Some(usage) = payload["usage"].as_object() {
                    // Versão do Codex sem o total do turno grava só o uso de cada resposta.
                    // Resposta sem id não se deduplica: ganha chave própria em vez de apagar outra.
                    let key = payload["response_id"].as_str().filter(|id| !id.is_empty()).map_or_else(
                        || format!("sem-id:{}", self.codex_responses.len()), str::to_owned);
                    self.codex_responses.insert(key, codex_usage(usage));
                }
            }
            _ => {}
        }
    }

    fn kimi(&mut self, value: &Value, turn: bool) {
        if value["agentId"].as_str().is_some_and(|agent| agent != "main") { return; }
        match value["type"].as_str() {
            Some("permission.set_mode") => self.facts.permission = value["mode"].as_str().map(str::to_owned),
            Some("profile.bind" | "config.update") => {
                let alias = value["modelAlias"].as_str().filter(|a| !a.is_empty());
                // Como na barra da sessão: modelo trocado sem o campo não herda o esforço do anterior.
                let switched = alias.is_some_and(|alias| self.facts.model.as_deref() != Some(alias));
                if value.get("thinkingEffort").is_some() || switched {
                    self.facts.effort = value["thinkingEffort"].as_str().filter(|e| !e.is_empty()).map(str::to_owned);
                }
                self.set_model(alias);
                if let Some(profile) = value["profileName"].as_str() { self.facts.plan = Some(profile == "plan"); }
            }
            Some("usage.record") if turn => {
                self.set_model(value["model"].as_str());
                let usage = &value["usage"];
                self.facts.tokens.add(TurnTokens { input: usage["inputOther"].as_u64(), cache_read: usage["inputCacheRead"].as_u64(),
                    cache_write: usage["inputCacheCreation"].as_u64(), output: usage["output"].as_u64(), reasoning: None });
            }
            Some("turn.ended") if turn => {
                self.facts.outcome = match value["reason"].as_str() {
                    Some("completed") => TurnOutcome::Completed,
                    Some("failed") => TurnOutcome::Failed,
                    Some("cancelled") => TurnOutcome::Interrupted,
                    _ => TurnOutcome::Unknown,
                };
            }
            Some("tool.call") if turn && kimi_subagent(value) => self.facts.subagents = true,
            Some("context.append_loop_event") if turn && value["event"]["type"] == "tool.call" && kimi_subagent(&value["event"]) => {
                self.facts.subagents = true;
            }
            _ => {}
        }
    }

    fn pi(&mut self, value: &Value, turn: bool) {
        match value["type"].as_str() {
            Some("model_change") => {
                let model = value["model"].as_str().or_else(|| value["modelId"].as_str());
                self.set_model(model);
            }
            Some("thinking_level_change") => self.set_effort(value["thinkingLevel"].as_str()),
            Some("mode_change") => self.facts.plan = value["mode"].as_str().map(|mode| mode == "plan"),
            Some("message") if value["message"]["role"] == "assistant" => {
                let message = &value["message"];
                self.set_model(message["model"].as_str());
                if !turn { return; }
                let blocks = message["content"].as_array().into_iter().flatten();
                if blocks.filter(|b| b["type"] == "toolCall").any(|b| matches!(b["name"].as_str(), Some("subagent" | "task" | "Task"))) {
                    self.facts.subagents = true;
                }
                let usage = &message["usage"];
                if usage.is_object() {
                    let reasoning = usage["reasoning"].as_u64().or_else(|| usage["reasoningTokens"].as_u64());
                    self.facts.tokens.add(TurnTokens { input: usage["input"].as_u64(), cache_read: usage["cacheRead"].as_u64(),
                        cache_write: usage["cacheWrite"].as_u64(), output: usage["output"].as_u64(), reasoning });
                }
                self.facts.outcome = match message["stopReason"].as_str() {
                    Some("stop" | "length") => TurnOutcome::Completed,
                    Some("error") => TurnOutcome::Failed,
                    Some("aborted") => TurnOutcome::Interrupted,
                    _ => TurnOutcome::Unknown,
                };
            }
            _ => {}
        }
    }

    fn antigravity(&mut self, value: &Value, turn: bool) {
        match value["type"].as_str() {
            Some("PLANNER_RESPONSE") => {
                if let Some(model) = value["model"].as_str().map(str::trim).filter(|m| !m.is_empty()) {
                    self.facts.effort = model.rsplit('-').next().filter(|suffix| AGY_EFFORTS.contains(suffix)).map(str::to_owned);
                    self.facts.model = Some(model.to_owned());
                }
                if !turn { return; }
                if value["tool_calls"].as_array().into_iter().flatten().any(|call| call["name"] == "invoke_subagent") {
                    self.facts.subagents = true;
                }
                self.facts.tokens.add(TurnTokens { input: value["input_tokens"].as_u64(), cache_read: value["cache_read_tokens"].as_u64(),
                    output: value["output_tokens"].as_u64(), ..TurnTokens::default() });
                self.facts.outcome = match value["status"].as_str() {
                    Some("DONE") => TurnOutcome::Completed,
                    Some("ERROR") => TurnOutcome::Failed,
                    _ => TurnOutcome::Unknown,
                };
            }
            Some("ERROR_MESSAGE") if turn => self.facts.outcome = TurnOutcome::Failed,
            _ => {}
        }
    }

    fn finish(mut self) -> TurnFacts {
        let parts = if !self.by_message.is_empty() { self.by_message } else { self.codex_responses };
        if parts.is_empty() { self.facts.tokens.add(self.codex_counts); }
        for tokens in parts.into_values() { self.facts.tokens.add(tokens); }
        self.facts
    }
}

/// Lê o turno que começou no byte `start` do transcript `path` e terminou em `end` (sem ele, no fim do arquivo):
/// a mensagem seguinte da fila pode já ter começado a gravar quando a leitura roda.
///
/// # Errors
/// Arquivo ilegível, provedor sem leitor, `start` além do fim (arquivo trocado) ou turno acima de `MAX_TURN`.
pub fn read_turn(provider: Provider, path: &Path, start: u64, end: Option<u64>) -> io::Result<TurnFacts> {
    if provider == Provider::Orq {
        return Err(io::Error::new(io::ErrorKind::Unsupported, "turn_facts_provider"));
    }
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    // Arquivo menor que o fim medido foi trocado ou cortado: o recorte não seria o turno.
    if end.is_some_and(|end| end > len) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "turn_facts_range"));
    }
    let len = end.unwrap_or(len);
    if start > len || len - start > MAX_TURN {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "turn_facts_range"));
    }
    let back = start.saturating_sub(BACK);
    let mut acc = Acc::new(provider);
    // O Kimi começa em manual; a escolha grava `permission.set_mode`, que só se descarta lendo tudo antes do turno.
    if provider == Provider::Kimi && back == 0 { acc.facts.permission = Some("manual".to_owned()); }
    // Com um trecho sem ler no meio, o começo do arquivo só dá a conversa dona do rollout do Codex: modelo, esforço e
    // modo dali podem ter mudado no trecho pulado.
    if back > 0 && provider == Provider::Codex {
        feed(&mut file, 0, HEAD.min(back), false, false, &mut acc)?;
        acc.facts = TurnFacts::default();
    }
    let mid_line = back > 0 && {
        file.seek(SeekFrom::Start(back - 1))?;
        let mut before = [0u8; 1];
        file.read_exact(&mut before)?;
        before[0] != b'\n'
    };
    feed(&mut file, back, start, mid_line, false, &mut acc)?;
    feed(&mut file, start, len, false, true, &mut acc)?;
    Ok(acc.finish())
}

/// Confere em `[start, EOF)` se o turno terminou interrompido ou falhou — incluindo, no Claude,
/// `hook_non_blocking_error` (inclusive repetido), `stop_reason: "refusal"` e `system/api_error`
/// após o marcador final, sem reler o contexto anterior nem deduplicar avisos de UI.
///
/// # Errors
/// Arquivo ilegível ou `start` inválido / distância acima de `MAX_TURN`.
pub fn failed_or_interrupted_after(provider: Provider, path: &Path, start: u64) -> io::Result<bool> {
    if provider == Provider::Orq {
        return Ok(false);
    }
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    if start > len || len - start > MAX_TURN {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "turn_facts_range"));
    }
    if len == start {
        return Ok(false);
    }
    let mut acc = Acc::new(provider);
    let claude = provider.claude_lines();
    let claude_extra: Vec<memmem::Finder<'static>> = if claude {
        ["hook_non_blocking_error", "\"refusal\"", "\"api_error\""]
            .into_iter()
            .map(memmem::Finder::new)
            .collect()
    } else {
        Vec::new()
    };
    file.seek(SeekFrom::Start(start))?;
    let mut reader = BufReader::new((&mut file).take(len - start));
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        let hit_acc = acc.needles.iter().any(|needle| needle.find(&line).is_some());
        let hit_extra = claude && claude_extra.iter().any(|needle| needle.find(&line).is_some());
        if !hit_acc && !hit_extra {
            continue;
        }
        let Ok(value) = serde_json::from_slice::<Value>(&line) else { continue };
        if !value.is_object() {
            continue;
        }
        if claude && is_claude_post_marker_failure(&value) {
            return Ok(true);
        }
        if hit_acc {
            acc.line(&value, true);
        }
    }
    Ok(matches!(acc.finish().outcome, TurnOutcome::Interrupted | TurnOutcome::Failed))
}

fn is_claude_post_marker_failure(value: &Value) -> bool {
    match value["type"].as_str() {
        Some("attachment") => value["attachment"]["type"].as_str() == Some("hook_non_blocking_error"),
        Some("assistant") => value["message"]["stop_reason"].as_str() == Some("refusal"),
        Some("system") => value["subtype"].as_str() == Some("api_error"),
        _ => false,
    }
}

/// Linhas que o leitor de cada agente usa; as outras (saída de ferramenta, texto) nem viram JSON.
fn needles(provider: Provider) -> &'static [&'static str] {
    match provider {
        Provider::Claude | Provider::ClaudeHeadless | Provider::OpenCode => &["\"assistant\"", "permissionMode", "[Request interrupted", "turn_duration"],
        Provider::Codex => &["session_meta", "turn_context", "thread_settings_applied", "token_count", "token_usage_record", "task_complete",
            "turn_aborted", "spawn_agent", "item_completed"],
        Provider::Kimi => &["permission.set_mode", "profile.bind", "config.update", "usage.record", "turn.ended", "tool.call"],
        Provider::Pi | Provider::Omp => &["model_change", "thinking_level_change", "mode_change", "\"assistant\""],
        Provider::Antigravity => &["PLANNER_RESPONSE", "ERROR_MESSAGE"],
        Provider::Orq => &[],
    }
}

/// `skip_first`: o trecho começa no meio de uma linha. A linha cortada no fim não vira JSON e fica de fora.
fn feed(file: &mut File, from: u64, to: u64, skip_first: bool, turn: bool, acc: &mut Acc) -> io::Result<()> {
    if to <= from { return Ok(()); }
    file.seek(SeekFrom::Start(from))?;
    let mut reader = BufReader::new((&mut *file).take(to - from));
    let mut line = Vec::new();
    let mut first = true;
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 { return Ok(()); }
        if std::mem::take(&mut first) && skip_first { continue; }
        if !acc.needles.iter().any(|needle| needle.find(&line).is_some()) { continue; }
        if let Ok(value) = serde_json::from_slice::<Value>(&line) && value.is_object() {
            acc.line(&value, turn);
        }
    }
}

/// O `input_tokens` do Codex já inclui o cache lido e o gravado; a entrada fica só com a parte nova, como nos outros agentes.
fn codex_usage(usage: &serde_json::Map<String, Value>) -> TurnTokens {
    let field = |key: &str| usage.get(key).and_then(Value::as_u64);
    let (cache_read, cache_write) = (field("cached_input_tokens"), field("cache_write_input_tokens"));
    let input = field("input_tokens").map(|all| all.saturating_sub(cache_read.unwrap_or(0).saturating_add(cache_write.unwrap_or(0))));
    TurnTokens { input, cache_read, cache_write, output: field("output_tokens"), reasoning: field("reasoning_output_tokens") }
}

fn kimi_subagent(call: &Value) -> bool { matches!(call["name"].as_str(), Some("Agent" | "AgentSwarm")) }

fn claude_interrupted(content: &Value) -> bool {
    match content {
        Value::String(text) => crate::claude::is_interrupt_marker(text),
        Value::Array(blocks) => blocks.iter().any(|b| b["text"].as_str().is_some_and(crate::claude::is_interrupt_marker)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    /// Grava `before` e `during` e lê o turno a partir do fim de `before`.
    fn turn(provider: Provider, before: &[Value], during: &[Value]) -> TurnFacts {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        let mut file = File::create(&path).unwrap();
        for line in before { writeln!(file, "{line}").unwrap(); }
        let start = file.metadata().unwrap().len();
        for line in during { writeln!(file, "{line}").unwrap(); }
        drop(file);
        read_turn(provider, &path, start, None).unwrap()
    }

    fn claude_reply(id: &str, model: &str, usage: Value, stop: &str) -> Value {
        json!({"type": "assistant", "effort": "high", "message": {"id": id, "model": model, "stop_reason": stop, "usage": usage,
            "content": [{"type": "text", "text": "ok"}]}})
    }

    #[test]
    fn claude_turn_sums_each_message_once_and_takes_the_mode_of_the_prompt_before_it() {
        let usage = json!({"input_tokens": 10, "cache_read_input_tokens": 1000, "cache_creation_input_tokens": 50, "output_tokens": 7,
            "speed": "fast", "output_tokens_details": {"thinking_tokens": 3}});
        let before = [json!({"type": "user", "permissionMode": "plan", "message": {"content": "faz"}})];
        let during = [
            claude_reply("m1", "claude-opus-5-5", usage.clone(), "tool_use"),
            claude_reply("m1", "claude-opus-5-5", usage.clone(), "tool_use"),
            json!({"type": "assistant", "message": {"id": "m2", "model": "claude-opus-5-5", "stop_reason": "tool_use", "usage": usage,
                "content": [{"type": "tool_use", "name": "Agent"}]}}),
            claude_reply("m3", "claude-sonnet-5-5", json!({"input_tokens": 1, "output_tokens": 1}), "end_turn"),
            json!({"type": "system", "subtype": "turn_duration", "durationMs": 9}),
        ];
        let facts = turn(Provider::Claude, &before, &during);
        assert_eq!(facts.model.as_deref(), Some("claude-sonnet-5-5"), "troca de modelo no meio vale a última");
        assert_eq!((facts.permission.as_deref(), facts.plan), (Some("plan"), Some(true)));
        assert_eq!((facts.effort.as_deref(), facts.tier.as_deref()), (Some("high"), Some("fast")));
        assert_eq!(facts.outcome, TurnOutcome::Completed);
        assert!(facts.subagents);
        assert_eq!(facts.tokens, TurnTokens { input: Some(21), cache_read: Some(2000), cache_write: Some(100), output: Some(15), reasoning: Some(6) });
    }

    #[test]
    fn claude_turn_before_the_start_is_context_only() {
        let before = [claude_reply("old", "claude-opus-5-5", json!({"input_tokens": 999, "output_tokens": 999}), "end_turn")];
        let during = [json!({"type": "user", "message": {"content": [{"type": "text", "text": "[Request interrupted by user]"}]}})];
        let facts = turn(Provider::ClaudeHeadless, &before, &during);
        assert_eq!(facts.outcome, TurnOutcome::Interrupted);
        assert_eq!(facts.model.as_deref(), Some("claude-opus-5-5"), "sem resposta no turno, o modelo vem de antes");
        assert_eq!(facts.tokens, TurnTokens::default(), "sem uso no turno não há número, nem zero");
    }

    #[test]
    fn claude_api_error_fails_the_turn_and_synthetic_lines_have_no_model() {
        let during = [
            json!({"type": "assistant", "isApiErrorMessage": true, "message": {"model": "<synthetic>", "content": []}}),
        ];
        let facts = turn(Provider::Claude, &[], &during);
        assert_eq!(facts.outcome, TurnOutcome::Failed);
        assert_eq!(facts.model, None);
    }

    #[test]
    fn codex_turn_reads_context_before_the_start_and_the_turn_total() {
        let before = [
            json!({"type": "event_msg", "payload": {"type": "thread_settings_applied", "thread_settings": {"service_tier": "priority"}}}),
            json!({"type": "turn_context", "payload": {"model": "gpt-6.2-sol", "effort": "xhigh", "sandbox_policy": {"type": "danger-full-access"},
                "collaboration_mode": {"mode": "plan"}}}),
        ];
        let total = |input: u64| json!({"input_tokens": input, "cached_input_tokens": 80, "cache_write_input_tokens": 5, "output_tokens": 30,
            "reasoning_output_tokens": 12});
        let during = [
            json!({"type": "response_item", "payload": {"type": "function_call", "name": "spawn_agent"}}),
            json!({"type": "token_usage_record", "payload": {"turn_id": "t1", "turn_token_usage": total(90)}}),
            json!({"type": "token_usage_record", "payload": {"turn_id": "t1", "turn_token_usage": total(100)}}),
            json!({"type": "event_msg", "payload": {"type": "turn_aborted", "reason": "interrupted"}}),
        ];
        let facts = turn(Provider::Codex, &before, &during);
        assert_eq!(facts.model.as_deref(), Some("gpt-6.2-sol"));
        assert_eq!((facts.effort.as_deref(), facts.tier.as_deref()), (Some("xhigh"), Some("priority")));
        assert_eq!((facts.permission.as_deref(), facts.plan), (Some("danger-full-access"), Some(true)));
        assert_eq!(facts.outcome, TurnOutcome::Interrupted);
        assert!(facts.subagents);
        assert_eq!(facts.tokens, TurnTokens { input: Some(15), cache_read: Some(80), cache_write: Some(5), output: Some(30), reasoning: Some(12) },
            "a entrada do Codex desconta o cache lido e o gravado");
    }

    #[test]
    fn codex_usage_of_another_thread_is_not_this_turn() {
        let before = [json!({"type": "session_meta", "payload": {"id": "dono"}})];
        let record = |thread: &str, turn: &str| json!({"type": "token_usage_record", "payload": {"thread_id": thread, "turn_id": turn,
            "turn_token_usage": {"input_tokens": 10, "output_tokens": 3}}});
        let facts = turn(Provider::Codex, &before, &[record("dono", "t1"), record("subagente", "t9")]);
        assert_eq!(facts.tokens.output, Some(3));
    }

    #[test]
    fn codex_failed_turn_without_usage_records_sums_the_counts() {
        let count = |total: u64| json!({"type": "event_msg", "payload": {"type": "token_count", "info": {"total_token_usage": {"total_tokens": total},
            "last_token_usage": {"input_tokens": 50, "cached_input_tokens": 40, "output_tokens": 2, "reasoning_output_tokens": 1}}}});
        let during = [count(10), count(10), count(20),
            json!({"type": "event_msg", "payload": {"type": "task_complete", "error": {"message": "x"}}})];
        let facts = turn(Provider::Codex, &[], &during);
        assert_eq!(facts.outcome, TurnOutcome::Failed);
        assert_eq!(facts.tokens, TurnTokens { input: Some(20), cache_read: Some(80), cache_write: None, output: Some(4), reasoning: Some(2) },
            "token_count repetido não soma de novo");
        let record = json!({"type": "token_usage_record", "payload": {"turn_id": "t1", "turn_token_usage": {"input_tokens": 1,
            "output_tokens": 1}}});
        let both = turn(Provider::Codex, &[count(5)], &[count(5), count(30), record]);
        assert_eq!(both.tokens.output, Some(1), "o total do turno vence as contagens, sem somar as duas");
    }

    #[test]
    fn kimi_turn_starts_manual_and_skips_subagents() {
        let before = [json!({"type": "profile.bind", "modelAlias": "kimi-code/k3", "thinkingEffort": "max"})];
        let usage = json!({"inputOther": 5, "inputCacheRead": 100, "inputCacheCreation": 3, "output": 9});
        let during = [
            json!({"type": "usage.record", "model": "kimi-code/k3", "usage": usage.clone()}),
            json!({"type": "usage.record", "agentId": "sub-1", "model": "kimi-code/k3", "usage": usage}),
            json!({"type": "context.append_loop_event", "event": {"type": "tool.call", "name": "Agent"}}),
            json!({"type": "turn.ended", "reason": "failed"}),
        ];
        let facts = turn(Provider::Kimi, &before, &during);
        assert_eq!((facts.model.as_deref(), facts.effort.as_deref()), (Some("kimi-code/k3"), Some("max")));
        assert_eq!(facts.permission.as_deref(), Some("manual"));
        assert_eq!(facts.outcome, TurnOutcome::Failed);
        assert!(facts.subagents);
        assert_eq!(facts.tokens, TurnTokens { input: Some(5), cache_read: Some(100), cache_write: Some(3), output: Some(9), reasoning: None });
    }

    #[test]
    fn kimi_long_session_does_not_presume_manual() {
        let pad = json!({"type": "context.append_message", "pad": "a".repeat(1024)});
        let mut before = vec![json!({"type": "permission.set_mode", "mode": "auto"})];
        before.extend(std::iter::repeat_n(pad.clone(), 300));
        before.push(json!({"type": "permission.set_mode", "mode": "yolo"}));
        before.extend(std::iter::repeat_n(pad, 1200));
        let facts = turn(Provider::Kimi, &before, &[json!({"type": "turn.ended", "reason": "completed"})]);
        assert_eq!(facts.permission, None, "a troca ficou no trecho pulado: nem manual nem o auto do começo");
    }

    #[test]
    fn pi_turn_ends_by_the_stop_reason_of_the_last_reply() {
        let before = [json!({"type": "thinking_level_change", "thinkingLevel": "medium"}), json!({"type": "mode_change", "mode": "plan"})];
        let reply = |stop: &str| json!({"type": "message", "message": {"role": "assistant", "model": "gpt-5.6-luna", "stopReason": stop,
            "usage": {"input": 4, "output": 2, "cacheRead": 10, "cacheWrite": 1, "reasoningTokens": 1},
            "content": [{"type": "toolCall", "name": "task"}]}});
        let facts = turn(Provider::Omp, &before, &[reply("toolUse"), reply("aborted")]);
        assert_eq!((facts.effort.as_deref(), facts.plan), (Some("medium"), Some(true)));
        assert_eq!(facts.outcome, TurnOutcome::Interrupted);
        assert!(facts.subagents);
        assert_eq!(facts.tokens, TurnTokens { input: Some(8), cache_read: Some(20), cache_write: Some(2), output: Some(4), reasoning: Some(2) });
    }

    #[test]
    fn antigravity_effort_comes_from_the_model_id_and_cache_write_is_unavailable() {
        let during = [json!({"type": "PLANNER_RESPONSE", "model": "gemini-4-neon-high", "status": "DONE", "input_tokens": 3,
            "cache_read_tokens": 7, "output_tokens": 2, "tool_calls": [{"name": "invoke_subagent"}]})];
        let facts = turn(Provider::Antigravity, &[], &during);
        assert_eq!((facts.model.as_deref(), facts.effort.as_deref()), (Some("gemini-4-neon-high"), Some("high")));
        assert_eq!(facts.outcome, TurnOutcome::Completed);
        assert!(facts.subagents);
        assert_eq!(facts.tokens, TurnTokens { input: Some(3), cache_read: Some(7), cache_write: None, output: Some(2), reasoning: None });
        let partial = turn(Provider::Antigravity, &[], &[json!({"type": "PLANNER_RESPONSE", "status": "DONE", "cache_read_tokens": 12})]);
        assert_eq!(partial.tokens, TurnTokens { cache_read: Some(12), ..TurnTokens::default() }, "campo ausente não vira zero");
    }

    #[test]
    fn start_past_the_end_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        std::fs::write(&path, b"{}\n").unwrap();
        assert!(read_turn(Provider::Claude, &path, 10, None).is_err(), "arquivo trocado no meio do turno");
    }

    #[test]
    fn claude_resume_rewrite_of_old_answers_is_not_this_turn() {
        let at = |ts: &str, id: &str, out: u64| json!({"type": "assistant", "timestamp": ts, "message": {"id": id, "model": "claude-opus-5-5",
            "stop_reason": "end_turn", "usage": {"input_tokens": 1, "output_tokens": out}}});
        let before = [at("2026-12-09T12:00:00.000Z", "m-recente", 1)];
        let during = [at("2026-12-01T08:00:00.000Z", "m-antiga", 50_000), at("2026-12-09T12:00:30.000Z", "m-nova", 7)];
        assert_eq!(turn(Provider::Claude, &before, &during).tokens.output, Some(7));
    }

    #[test]
    fn kimi_model_switch_without_effort_drops_the_old_effort() {
        let before = [json!({"type": "profile.bind", "modelAlias": "kimi-code/k3", "thinkingEffort": "max"}),
            json!({"type": "config.update", "modelAlias": "kimi-code/kimi-for-coding"})];
        assert_eq!(turn(Provider::Kimi, &before, &[json!({"type": "turn.ended", "reason": "completed"})]).effort, None);
    }

    #[test]
    fn codex_without_turn_totals_sums_each_response_once() {
        let before = [json!({"type": "session_meta", "payload": {"id": "dono"}})];
        let record = |response: &str, out: u64| json!({"type": "token_usage_record", "payload": {"thread_id": "dono", "turn_id": "t1",
            "response_id": response, "usage": {"input_tokens": 10, "output_tokens": out}}});
        let facts = turn(Provider::Codex, &before, &[record("r1", 10), record("r1", 10), record("r2", 30)]);
        assert_eq!(facts.tokens.output, Some(40));
        let no_id = |out: u64| json!({"type": "token_usage_record", "payload": {"thread_id": "dono", "turn_id": "t1",
            "usage": {"input_tokens": 1, "output_tokens": out}}});
        assert_eq!(turn(Provider::Codex, &before, &[no_id(2), no_id(3)]).tokens.output, Some(5), "resposta sem id não apaga a outra");
    }

    #[test]
    fn a_line_that_starts_exactly_at_the_context_window_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        let filler = format!("{{\"pad\":\"{}\"}}\n", "a".repeat(2000));
        let mode = json!({"type": "user", "permissionMode": "plan", "message": {"content": "x"}}).to_string() + "\n";
        let mut body = filler.clone();
        let mode_at = body.len() as u64;
        body.push_str(&mode);
        while (body.len() as u64) < mode_at + BACK + 1 { body.push_str(&filler); }
        std::fs::write(&path, &body).unwrap();
        let facts = read_turn(Provider::Claude, &path, mode_at + BACK, None).unwrap();
        assert_eq!(facts.plan, Some(true), "a janela começa no início da linha do pedido: ela não é um pedaço cortado");
    }

    #[test]
    fn the_next_turn_written_before_the_read_stays_out() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        let reply = |id: &str, out: u64| json!({"type": "assistant", "message": {"id": id, "model": "claude-opus-5-5", "stop_reason": "end_turn",
            "usage": {"input_tokens": 1, "output_tokens": out}}}).to_string() + "\n";
        let this = reply("m1", 5);
        std::fs::write(&path, this.clone() + &reply("m2", 700)).unwrap();
        let facts = read_turn(Provider::Claude, &path, 0, Some(this.len() as u64)).unwrap();
        assert_eq!(facts.tokens.output, Some(5));
        assert!(read_turn(Provider::Claude, &path, 0, Some(10_000)).is_err(), "arquivo menor que o fim medido foi trocado");
    }
}
