//! Decodificador do Agent Client Protocol falado pelo `agy acp`: JSON-RPC 2.0, uma mensagem por linha no stdin/stdout.
//! `feed` recebe uma linha do agente, sem I/O, e devolve o que escrever e o que aconteceu. Os pedidos do cliente e
//! as respostas a eles são do motor.
use serde_json::{json, Value};

/// O agy 1.5.13 responde 1 a um pedido de 2; as mensagens usadas aqui são as mesmas nas duas.
pub const PROTOCOL_VERSION: u64 = 2;
pub const AUTH_PERSONAL: &str = "oauth-personal";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice { pub id: String, pub name: String }

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    TextDelta(String),
    /// O agy manda a falha do modelo (cota, rede) como texto da resposta e encerra o turno como se fosse normal.
    TurnFailed(String),
    ThoughtDelta(String),
    ToolStarted { id: String, name: Option<String>, title: Option<String>, kind: Option<String>, input: Option<Value> },
    ToolUpdated { id: String, status: Option<String> },
    /// `rpc_id` volta igual na resposta: o agy manda texto (`"1"`), não número.
    PermissionAsked { rpc_id: Value },
    /// Perguntas do `ask_question` pelo formulário (`elicitation/create`); a resposta vai por `form::accept`.
    QuestionsAsked { rpc_id: Value },
    ModeChanged(String),
    Commands(Vec<String>),
    Title(String),
    ContextUsage { used: u64, size: u64 },
}

impl Event {
    /// Pedido do agy que espera a escolha da pessoa (permissão ou formulário de perguntas).
    pub fn is_request(&self) -> bool { matches!(self, Event::PermissionAsked { .. } | Event::QuestionsAsked { .. }) }
}

const MODEL_FAILURE: &str = "⚠ agent executor error:";

/// O texto que vai à tela: cota com o prazo de volta, rede com a causa final, o resto como veio.
fn model_failure(text: &str) -> Option<String> {
    Some(failure_text(text.trim().strip_prefix(MODEL_FAILURE)?.trim()))
}

/// A falha do modelo como a pessoa lê, sem e com terminal (o passo `ERROR_MESSAGE` do transcript).
pub fn failure_text(message: &str) -> String {
    let message = message.trim();
    if message.contains("RESOURCE_EXHAUSTED") || message.contains("HTTP 429") {
        let resets = message.split("Resets in ").nth(1).and_then(|rest| rest.split('.').next()).filter(|s| !s.is_empty());
        return resets.map_or_else(|| "Cota do Antigravity esgotada".to_owned(), |r| format!("Cota do Antigravity esgotada; volta em {r}"));
    }
    // A conversa salva traz um pensamento sem assinatura válida: toda mensagem seguinte falha igual.
    if message.contains(".thinking.signature: Field required") || message.contains("Invalid `signature` in `thinking` block") {
        return "A conversa salva do Antigravity não pode mais ir ao modelo (assinatura de pensamento inválida); abra uma conversa nova para continuar".to_owned();
    }
    if message.contains("request failed:") {
        return format!("O Antigravity não alcançou o Google: {}", message.rsplit(": ").next().unwrap_or(message));
    }
    message.chars().take(300).collect()
}

/// Indica se a mensagem de erro do Antigravity (crua ou formatada por `failure_text`) representa esgotamento de cota.
pub fn is_quota_limit_error(message: &str) -> bool {
    let trimmed = message.trim();
    trimmed.contains("RESOURCE_EXHAUSTED")
        || trimmed.contains("HTTP 429")
        || trimmed.contains("ResourceExhausted")
        || trimmed.starts_with("Cota do Antigravity esgotada")
}

/// Extrai em segundos o tempo até o reset informado em uma mensagem de erro de cota do Antigravity.
pub fn quota_limit_reset_secs(message: &str) -> Option<f64> {
    if !is_quota_limit_error(message) {
        return None;
    }
    let after = message
        .split("Resets in ")
        .nth(1)
        .or_else(|| message.split("volta em ").nth(1))?;
    let token = after
        .split(|c: char| matches!(c, '.' | ',' | '\n' | '\r') || c.is_whitespace())
        .next()
        .filter(|s| !s.is_empty())?;
    parse_duration_secs(token)
}

fn parse_duration_secs(token: &str) -> Option<f64> {
    let mut total = 0.0_f64;
    let mut number = String::new();
    let mut matched = false;
    for ch in token.chars() {
        if ch.is_ascii_digit() {
            number.push(ch);
            continue;
        }
        if number.is_empty() {
            return None;
        }
        let value: f64 = number.parse().ok()?;
        number.clear();
        let mult = match ch {
            'd' => 86_400.0,
            'h' => 3_600.0,
            'm' => 60.0,
            's' => 1.0,
            _ => return None,
        };
        total += value * mult;
        matched = true;
    }
    if !number.is_empty() || !matched || !total.is_finite() || total <= 0.0 {
        return None;
    }
    Some(total)
}

#[derive(Debug, PartialEq)]
pub enum Out {
    Write(String),
    Event(Event),
}

/// O que o Hangar declara no `initialize`.
/// Com `readTextFile` ligado o agy pede `fs/read_text_file` ao cliente e o turno espera a resposta.
/// Sem `elicitation.form` o `ask_question` vira texto no chat e a mensagem seguinte responde todas as perguntas.
pub fn client_capabilities() -> Value {
    json!({ "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false, "elicitation": { "form": {} } })
}

/// Resposta a pedido do cliente não gera nada aqui: ela traz `id` sem `method`.
pub fn feed(text: &str) -> Vec<Out> {
    let Ok(Value::Object(msg)) = serde_json::from_str::<Value>(text.trim()) else { return Vec::new() };
    match (msg.get("method").and_then(Value::as_str), msg.get("id")) {
        (Some(method), Some(id)) => agent_request(method, id.clone(), msg.get("params").unwrap_or(&Value::Null)),
        (Some("session/update"), None) => update(msg.get("params").map(|p| &p["update"]).unwrap_or(&Value::Null)),
        _ => Vec::new(),
    }
}

fn agent_request(method: &str, rpc_id: Value, params: &Value) -> Vec<Out> {
    if method == crate::form::METHOD {
        if crate::form::parse(params).is_some() { return vec![Out::Event(Event::QuestionsAsked { rpc_id })]; }
        // Formulário que o cartão não mostra (outro formato, link): fechado sem resposta, senão prende o turno.
        return vec![Out::Write(line(&json!({ "jsonrpc": "2.0", "id": rpc_id, "result": crate::form::cancel() })))];
    }
    if method != "session/request_permission" {
        // Pedido que não sabemos atender responde erro: pendurado, ele prende o turno.
        return vec![Out::Write(line(&json!({ "jsonrpc": "2.0", "id": rpc_id, "error": { "code": -32601, "message": format!("method not supported: {method}") } })))];
    }
    vec![Out::Event(Event::PermissionAsked { rpc_id })]
}

fn update(update: &Value) -> Vec<Out> {
    let event = match update["sessionUpdate"].as_str() {
        Some("agent_message_chunk") => update["content"]["text"].as_str()
            .map(|t| model_failure(t).map_or_else(|| Event::TextDelta(t.to_owned()), Event::TurnFailed)),
        Some("agent_thought_chunk") => update["content"]["text"].as_str().map(|t| Event::ThoughtDelta(t.to_owned())),
        Some("tool_call") => text_of(&update["toolCallId"]).map(|id| Event::ToolStarted {
            id,
            name: text_of(&update["name"]),
            title: text_of(&update["title"]),
            kind: text_of(&update["kind"]),
            input: update.get("rawInput").filter(|v| !v.is_null()).cloned(),
        }),
        Some("tool_call_update") => text_of(&update["toolCallId"]).map(|id| Event::ToolUpdated {
            id,
            status: text_of(&update["status"]),
        }),
        Some("current_mode_update") => text_of(&update["currentModeId"]).map(Event::ModeChanged),
        Some("available_commands_update") => Some(Event::Commands(
            update["availableCommands"].as_array().into_iter().flatten().filter_map(|c| text_of(&c["name"])).collect(),
        )),
        Some("session_info_update") => text_of(&update["title"]).map(Event::Title),
        Some("usage_update") => match (update["used"].as_u64(), update["size"].as_u64()) {
            (Some(used), Some(size)) => Some(Event::ContextUsage { used, size }),
            _ => None,
        },
        _ => None,
    };
    event.map(Out::Event).into_iter().collect()
}

fn line(value: &Value) -> String {
    let mut text = value.to_string();
    text.push('\n');
    text
}

fn text_of(value: &Value) -> Option<String> { value.as_str().filter(|s| !s.is_empty()).map(str::to_owned) }

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Vec<String> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name);
        std::fs::read_to_string(path).unwrap().lines().map(str::to_owned).collect()
    }

    fn replay(name: &str) -> Vec<Event> {
        fixture(name).iter().flat_map(|text| feed(text)).map(|out| match out {
            Out::Event(event) => event,
            Out::Write(text) => panic!("a conversa gravada não pede escrita: {text}"),
        }).collect()
    }

    #[test]
    fn decodes_the_permission_and_the_tool_end_of_the_recorded_turn() {
        let events = replay("acp-permission.jsonl");
        let Some(Event::PermissionAsked { rpc_id }) = events.iter().find(|e| matches!(e, Event::PermissionAsked { .. })) else { panic!("sem permissão") };
        assert_eq!(rpc_id, &Value::String("1".into()));
        assert!(events.iter().any(|e| matches!(e, Event::ToolUpdated { status: Some(s), .. } if s == "failed")));
    }

    fn answer_chunk(text: &str) -> String {
        json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}}}}).to_string()
    }

    #[test]
    fn a_model_failure_in_the_answer_is_a_turn_failure_and_not_text() {
        let quota = "\n⚠ agent executor error: generating and executing: transport error (ResourceExhausted, HTTP 429): Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 3h5m1s.: RESOURCE_EXHAUSTED (code 429): Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 3h5m1s.\n";
        assert_eq!(feed(&answer_chunk(quota)), [Out::Event(Event::TurnFailed("Cota do Antigravity esgotada; volta em 3h5m1s".into()))]);
        let gateway = "\n⚠ agent executor error: generating and executing: request failed: Post \"https://daily-cloudcode-pa.googleapis.com/v1internal:streamGenerateContent?alt=sse\": Bad Gateway\n";
        assert_eq!(feed(&answer_chunk(gateway)), [Out::Event(Event::TurnFailed("O Antigravity não alcançou o Google: Bad Gateway".into()))]);
        let dns = "\n⚠ agent executor error: generating and executing: request failed: Post \"https://daily-cloudcode-pa.googleapis.com/v1internal:streamGenerateContent?alt=sse\": dial tcp: lookup daily-cloudcode-pa.googleapis.com: Temporary failure in name resolution\n";
        assert_eq!(feed(&answer_chunk(dns)), [Out::Event(Event::TurnFailed("O Antigravity não alcançou o Google: Temporary failure in name resolution".into()))]);
        assert_eq!(feed(&answer_chunk("⚠ cuidado com o rm")), [Out::Event(Event::TextDelta("⚠ cuidado com o rm".into()))]);
    }

    #[test]
    fn a_text_turn_streams_the_answer() {
        let events = replay("acp-text.jsonl");
        let text: String = events.iter().filter_map(|e| match e { Event::TextDelta(t) => Some(t.as_str()), _ => None }).collect();
        assert!(!text.trim().is_empty());
    }

    #[test]
    fn an_unexpected_agent_request_gets_an_error_instead_of_hanging() {
        let out = feed(r#"{"jsonrpc":"2.0","id":"7","method":"fs/read_text_file","params":{"path":"/etc/passwd"}}"#);
        let [Out::Write(text)] = out.as_slice() else { panic!("{out:?}") };
        let reply: Value = serde_json::from_str(text).unwrap();
        assert_eq!(reply["id"], "7");
        assert_eq!(reply["error"]["code"], -32601);
    }

    #[test]
    fn quota_limit_detection_and_reset_duration_parsing() {
        let raw_full = "RESOURCE_EXHAUSTED (code 429): Individual quota reached. Resets in 3h5m1s.";
        assert!(is_quota_limit_error(raw_full));
        assert_eq!(quota_limit_reset_secs(raw_full), Some(3.0 * 3600.0 + 5.0 * 60.0 + 1.0));

        assert!(is_quota_limit_error("transport error (HTTP 429): Resets in 45m."));
        assert_eq!(quota_limit_reset_secs("transport error (HTTP 429): Resets in 45m."), Some(45.0 * 60.0));

        assert_eq!(quota_limit_reset_secs("RESOURCE_EXHAUSTED: Resets in 12s"), Some(12.0));
        assert_eq!(quota_limit_reset_secs("RESOURCE_EXHAUSTED: Resets in 1d2h."), Some(86400.0 + 7200.0));

        assert!(is_quota_limit_error("HTTP 429 Too Many Requests"));
        assert_eq!(quota_limit_reset_secs("HTTP 429 Too Many Requests"), None);

        // Texto já formatado por `failure_text` (como vem em `TurnFailed` e `AgyLiveTool::failure`).
        let formatted = failure_text(raw_full);
        assert!(is_quota_limit_error(&formatted));
        assert_eq!(quota_limit_reset_secs(&formatted), Some(3.0 * 3600.0 + 5.0 * 60.0 + 1.0));
        assert!(is_quota_limit_error("Cota do Antigravity esgotada"));
        assert_eq!(quota_limit_reset_secs("Cota do Antigravity esgotada"), None);

        // Erro de rede não é limite de cota.
        assert!(!is_quota_limit_error("request failed: Bad Gateway"));
        assert_eq!(quota_limit_reset_secs("request failed: Bad Gateway"), None);
    }
}
