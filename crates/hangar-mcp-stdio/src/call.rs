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
        let answers: Vec<Value> = messages.iter().zip(&refused).filter_map(|(message, reason)| {
            let id = message.get("id").filter(|id| !id.is_null() && message.get("method").is_some())?;
            let text = reason.clone().unwrap_or_else(|| "agent_call_batch_refused: o lote levava uma ferramenta fora da ligação".into());
            Some(json!({"jsonrpc": "2.0", "id": id, "result": {"content": [{"type": "text", "text": text}], "isError": true}}))
        }).collect();
        return Screened::Refused(if batch { Value::Array(answers) } else { answers.into_iter().next().unwrap_or(Value::Null) });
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

/// O corpo tem um pedido de `tools/list`: a resposta dele passa por [`filter_listing`].
#[must_use]
pub fn lists_tools(body: &[u8]) -> bool {
    let listing = |message: &Value| message.get("method").and_then(Value::as_str) == Some("tools/list");
    match serde_json::from_slice::<Value>(body) {
        Ok(Value::Array(items)) => items.iter().any(listing),
        Ok(message) => listing(&message),
        Err(_) => false,
    }
}

/// A resposta do MCP do Assistente (JSON ou SSE) com a lista de ferramentas cortada à da ligação.
#[must_use]
pub fn filter_listing(mode: Mode, body: &str) -> String {
    let cut = |text: &str| -> Option<String> {
        let mut value: Value = serde_json::from_str(text).ok()?;
        let messages = match &mut value {
            Value::Array(items) => items.iter_mut().collect::<Vec<_>>(),
            one => vec![one],
        };
        for message in messages {
            if let Some(list) = message.pointer_mut("/result/tools").and_then(Value::as_array_mut) {
                list.retain(|tool| tool.get("name").and_then(Value::as_str).is_some_and(|name| tools(mode).contains(&name)));
            }
        }
        Some(value.to_string())
    };
    if let Some(json) = cut(body) {
        return json;
    }
    body.split('\n').map(|line| {
        let (line, cr) = line.strip_suffix('\r').map_or((line, ""), |line| (line, "\r"));
        match line.strip_prefix("data:").and_then(|data| cut(data.trim_start())) {
            Some(data) => format!("data: {data}{cr}"),
            None => format!("{line}{cr}"),
        }
    }).collect::<Vec<_>>().join("\n")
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
