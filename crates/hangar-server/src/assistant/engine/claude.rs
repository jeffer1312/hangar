//! O que o `claude -p` da rodada escreve em `stream-json` e como o fim dele se lê.
use hangar_api::assistant::RoundCall;
use hangar_dream::run::ModelError;
use serde_json::Value;

use super::Classified;
use crate::claude_p::Output;
use crate::dream::cli;

/// Nome do servidor no `--mcp-config`: as ferramentas chegam ao modelo como `mcp__assistant__<nome>`.
const MCP_PREFIX: &str = "mcp__assistant__";

pub fn classify(out: &Output) -> Classified {
    match cli::classify(out) {
        Ok(_) => Classified::Done,
        Err(ModelError::Limited) => Classified::Limited,
        Err(ModelError::NotLoggedIn) => Classified::NotLoggedIn,
        Err(ModelError::Budget { .. }) => Classified::Budget,
        Err(ModelError::NoCredit) => Classified::Failed("a conta está sem crédito.".into()),
        Err(ModelError::Other(reason)) if reason == "dream_unparsed_output" => {
            Classified::Failed(format!("o claude -p saiu sem resultado (código {}): {}", out.code, cli::last_line(&out.stderr)))
        }
        Err(ModelError::Other(reason)) => Classified::Failed(reason),
        Err(ModelError::Timeout { .. } | ModelError::Stopped { .. }) => Classified::Failed("foi interrompida.".into()),
    }
}

/// O `total_cost_usd` da linha final do `claude -p`.
pub(super) fn result_cost(line: &str) -> Option<f64> {
    if !line.starts_with("{\"type\":\"result\"") {
        return None;
    }
    serde_json::from_str::<Value>(line).ok()?["total_cost_usd"].as_f64()
}

/// Só a ferramenta e os argumentos das chamadas do modelo, nunca o que as ferramentas devolveram; com o `id` do
/// `tool_use`, que o resultado cita. Nasce `failed`: a chamada que fica sem resultado (rodada interrompida) não foi feita.
pub(super) fn tool_calls(line: &str) -> Vec<(String, RoundCall)> {
    if !line.starts_with("{\"type\":\"assistant\"") {
        return Vec::new();
    }
    let Ok(value) = serde_json::from_str::<Value>(line) else { return Vec::new() };
    value["message"]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|block| block["type"] == "tool_use")
        .filter_map(|block| {
            let name = block["name"].as_str()?;
            let id = block["id"].as_str().unwrap_or_default().to_owned();
            Some((id, RoundCall { tool: name.strip_prefix(MCP_PREFIX).unwrap_or(name).to_owned(), arguments: block["input"].clone(), failed: true,
                unread: false, file: None }))
        })
        .collect()
}

/// O `tool_use_id` de cada resultado e, no que voltou com erro (`is_error`), o código que abre o texto dele
/// (`código: frase`, como o MCP do Assistente responde), sem ler o resto.
pub(super) fn tool_results(line: &str) -> Vec<(String, Option<String>)> {
    if !line.starts_with("{\"type\":\"user\"") {
        return Vec::new();
    }
    let Ok(value) = serde_json::from_str::<Value>(line) else { return Vec::new() };
    value["message"]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|block| block["type"] == "tool_result")
        .filter_map(|block| {
            let id = block["tool_use_id"].as_str()?.to_owned();
            Some((id, (block["is_error"] == true).then(|| error_code(&block["content"]))))
        })
        .collect()
}

/// O código antes do primeiro `:` do texto do erro; vazio quando o texto não abre com um.
fn error_code(content: &Value) -> String {
    let text = match content {
        Value::String(text) => text.as_str(),
        Value::Array(blocks) => blocks.iter().find_map(|block| block["text"].as_str()).unwrap_or_default(),
        _ => "",
    };
    let code = text.split_once(':').map_or("", |(code, _)| code);
    let is_code = code.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if is_code { code.to_owned() } else { String::new() }
}
