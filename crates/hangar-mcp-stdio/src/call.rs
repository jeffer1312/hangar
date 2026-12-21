//! A identidade limitada "ligação do agente": o MCP que o motor de voz da ligação do WhatsApp do agente usa. Ela
//! vale só durante a ligação, pelo token que o servidor gera ao abri-la, e alcança só leitura e as ferramentas que
//! viram cartão para o dono aprovar. A ponte em modo ligação lê o endereço e o token do arquivo da ligação, nunca do
//! `.env`, e não manda a identidade de sessão nenhuma. Quem confere é o servidor, em `/mcp/call/`, com as funções
//! daqui: o que o motor pedir fora da lista volta recusado sem chegar ao Assistente.
use std::path::Path;

use serde_json::{Value, json};

/// Com quem é a ligação, que decide o que ela alcança.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// O dono: lê os dados dele e propõe cartões.
    Owner,
    /// Outra pessoa da lista (recado): nada do dono e nenhuma ação.
    Message,
}

/// O que a ligação com o dono alcança no MCP do Assistente.
pub const OWNER_TOOLS: [&str; 16] = [
    // Leitura.
    "assistant_memory_search", "assistant_memory_read", "assistant_journal_search", "assistant_journal_read",
    "integrations_list", "integration_tools", "integration_call", "sessions", "machines", "session_read",
    "scheduled_tasks", "whatsapp_chats", "whatsapp_read", "whatsapp_search",
    // Viram cartão que o dono aprova.
    "assistant_propose_action", "assistant_suggest_task",
];

/// O trecho da ordem do dono que deixaria a ação sair direto (`owner_request`): a voz nunca o leva, e a ação vira
/// cartão.
const OWNER_REQUEST: &str = "owner_request";

/// A descrição, na ligação, das ferramentas cuja descrição do Assistente promete a ação direta com `owner_request`.
const CALL_DESCRIPTIONS: [(&str, &str); 1] = [
    ("assistant_propose_action", "Cartão de ação numa ferramenta access=propose; nada sai sem o dono aprovar. Devolve o card_id."),
];

/// As ferramentas da ligação neste modo.
#[must_use]
pub fn tools(mode: Mode) -> &'static [&'static str] {
    match mode {
        Mode::Owner => &OWNER_TOOLS,
        Mode::Message => &[],
    }
}

/// A chamada `tool` com estes argumentos cabe na ligação: a agenda só lista.
#[must_use]
pub fn allowed(mode: Mode, tool: &str, arguments: Option<&Value>) -> bool {
    if !tools(mode).contains(&tool) {
        return false;
    }
    tool != "scheduled_tasks" || arguments.and_then(|a| a.get("action")).and_then(Value::as_str) == Some("list")
}

/// O corpo de um POST ao `/mcp/call/` depois da conferência.
#[derive(Debug, PartialEq)]
pub enum Screened {
    /// Segue ao Assistente, sem o `owner_request`.
    Forward(Vec<u8>),
    /// A resposta que volta ao motor no lugar do Assistente.
    Refused(Value),
    /// Recusado sem resposta: notificação (sem `id`) não leva resposta no JSON-RPC.
    Unanswered,
}

/// Confere as chamadas de ferramenta do corpo (mensagem ou lote). Corpo que não é JSON não segue: o Assistente leria
/// outra coisa que não a conferida.
#[must_use]
pub fn screen(mode: Mode, body: &[u8]) -> Screened {
    let Ok(parsed) = serde_json::from_slice::<Value>(body) else {
        return Screened::Refused(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "agent_call_invalid_json"}}));
    };
    let (mut messages, batch) = match parsed {
        Value::Array(items) => (items, true),
        one => (vec![one], false),
    };
    let refused: Vec<Option<String>> = messages.iter_mut().map(|message| check(mode, message)).collect();
    if refused.iter().any(Option::is_some) {
        // Um lote com uma ferramenta de fora não segue em parte: tudo nele volta recusado.
        let mut answers: Vec<Value> = messages.iter().zip(&refused).filter_map(|(message, reason)| {
            let id = message.get("id").filter(|id| !id.is_null() && message.get("method").is_some())?;
            let text = reason.clone().unwrap_or_else(|| "agent_call_batch_refused: o lote levava uma ferramenta fora da ligação".into());
            Some(json!({"jsonrpc": "2.0", "id": id, "result": {"content": [{"type": "text", "text": text}], "isError": true}}))
        }).collect();
        if answers.is_empty() {
            return Screened::Unanswered;
        }
        return Screened::Refused(if batch { Value::Array(answers) } else { answers.swap_remove(0) });
    }
    let out = if batch { Value::Array(messages) } else { messages.swap_remove(0) };
    Screened::Forward(out.to_string().into_bytes())
}

/// O motivo da recusa do pedido fora da ligação; a chamada que cabe perde o `owner_request`.
fn check(mode: Mode, message: &mut Value) -> Option<String> {
    match message.get("method").and_then(Value::as_str) {
        // Resposta do motor a um pedido do servidor.
        None => return None,
        Some("tools/call") => {}
        Some("initialize" | "ping" | "tools/list") => return None,
        Some(method) if method.starts_with("notifications/") => return None,
        // Recursos, prompts e o resto do protocolo ficam fora: a ligação só lista e chama ferramentas.
        Some(method) => return Some(format!("agent_call_method_refused: a ligação não usa '{method}'")),
    }
    let name = message.pointer("/params/name").and_then(Value::as_str).unwrap_or_default().to_owned();
    if !allowed(mode, &name, message.pointer("/params/arguments")) {
        return Some(match mode {
            Mode::Owner => format!("agent_call_tool_refused: a ligação não alcança '{name}'; ela tem {} (scheduled_tasks só com action=list)",
                OWNER_TOOLS.join(", ")),
            Mode::Message => "agent_call_tool_refused: nesta ligação não há ferramenta nenhuma".to_owned(),
        });
    }
    if let Some(arguments) = message.pointer_mut("/params/arguments").and_then(Value::as_object_mut) {
        arguments.remove(OWNER_REQUEST);
    }
    None
}

/// O corpo tem um pedido do método `method` (mensagem ou lote).
fn has_method(body: &[u8], method: &str) -> bool {
    let asks = |message: &Value| message.get("method").and_then(Value::as_str) == Some(method);
    match serde_json::from_slice::<Value>(body) {
        Ok(Value::Array(items)) => items.iter().any(asks),
        Ok(message) => asks(&message),
        Err(_) => false,
    }
}

/// O corpo tem um pedido de `tools/list`: a resposta dele passa por [`filter_listing`].
#[must_use]
pub fn lists_tools(body: &[u8]) -> bool {
    has_method(body, "tools/list")
}

/// O corpo abre a sessão MCP (`initialize`): o motor subiu e chegou ao MCP da ligação.
#[must_use]
pub fn initializes(body: &[u8]) -> bool {
    has_method(body, "initialize")
}

/// A resposta do MCP do Assistente (JSON ou SSE) com a lista de ferramentas cortada à da ligação. `None` quando
/// uma parte não se lê: passada adiante, ela levaria a lista inteira.
#[must_use]
pub fn filter_listing(mode: Mode, body: &str) -> Option<String> {
    if let Ok(mut value) = serde_json::from_str::<Value>(body) {
        cut_listing(mode, &mut value);
        return Some(value.to_string());
    }
    let mut lines = Vec::new();
    for line in body.split('\n') {
        let (line, cr) = line.strip_suffix('\r').map_or((line, ""), |line| (line, "\r"));
        let kept = match line.strip_prefix("data:") {
            Some(data) if data.trim().is_empty() => line.to_owned(),
            Some(data) => {
                let mut value: Value = serde_json::from_str(data.trim_start()).ok()?;
                cut_listing(mode, &mut value);
                format!("data: {value}")
            }
            None if sse_field(line) => line.to_owned(),
            None => return None,
        };
        lines.push(format!("{kept}{cr}"));
    }
    Some(lines.join("\n"))
}

/// Linha de SSE sem dados: em branco, comentário, `id:`, `event:` ou `retry:`.
fn sse_field(line: &str) -> bool {
    line.is_empty() || line.starts_with(':') || ["id:", "event:", "retry:"].iter().any(|field| line.starts_with(field))
}

fn cut_listing(mode: Mode, value: &mut Value) {
    let messages = match value {
        Value::Array(items) => items.iter_mut().collect::<Vec<_>>(),
        one => vec![one],
    };
    for message in messages {
        let Some(list) = message.pointer_mut("/result/tools").and_then(Value::as_array_mut) else { continue };
        list.retain(|tool| tool.get("name").and_then(Value::as_str).is_some_and(|name| tools(mode).contains(&name)));
        list.iter_mut().for_each(without_owner_request);
    }
}

/// O `check` tira o `owner_request` de toda chamada: o esquema e a descrição da ferramenta não o oferecem.
fn without_owner_request(tool: &mut Value) {
    if let Some(schema) = tool.get_mut("inputSchema") {
        if let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) {
            properties.remove(OWNER_REQUEST);
        }
        if let Some(required) = schema.get_mut("required").and_then(Value::as_array_mut) {
            required.retain(|name| name.as_str() != Some(OWNER_REQUEST));
        }
    }
    let name = tool.get("name").and_then(Value::as_str).unwrap_or_default();
    let description = CALL_DESCRIPTIONS.iter().find(|(listed, _)| *listed == name).map(|(_, description)| *description);
    if let Some(description) = description {
        tool["description"] = Value::from(description);
    }
}

/// O arquivo da ligação: o endereço do `/mcp/call/` e o token dela.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Credential {
    pub url: String,
    pub token: String,
}

impl Credential {
    /// Grava só para o dono do arquivo (0600), trocando o anterior de uma vez.
    ///
    /// # Errors
    ///
    /// A falha da gravação.
    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        let text = json!({"url": self.url, "token": self.token}).to_string();
        hangar_core::fs::atomic_write(path, text.as_bytes())
    }

    /// # Errors
    ///
    /// O arquivo que não abre ou que não traz `url` e `token`.
    pub fn read(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|error| format!("não consegui ler {}: {error}", path.display()))?;
        let value: Value = serde_json::from_str(&text).map_err(|error| format!("{} não é JSON: {error}", path.display()))?;
        let field = |name: &str| value.get(name).and_then(Value::as_str).filter(|v| !v.is_empty()).map(str::to_owned)
            .ok_or_else(|| format!("{} sem {name}", path.display()));
        Ok(Self { url: field("url")?, token: field("token")? })
    }
}
