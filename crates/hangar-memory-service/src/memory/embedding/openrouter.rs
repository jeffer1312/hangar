//! Contrato fixo de envio. A resposta de erro pode conter parte do pedido.
use std::sync::OnceLock;
use std::time::Duration;

use hangar_memory::semantic::{self, DIMENSIONS, MODEL};
use serde::Deserialize;
use serde_json::json;

pub(super) const PRICE_PER_MILLION: f64 = 0.02;
const ENDPOINT: &str = "https://openrouter.ai/api/v1/embeddings";
const INSTRUCTION: &str = "Instruct: Given a search query, retrieve relevant project notes that answer the query\nQuery: ";
static CLIENT: OnceLock<Result<reqwest::Client, Failure>> = OnceLock::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::memory) enum Failure {
    InvalidKey,
    Quota,
    /// O pedido foi recusado pelo que levava; traz o status HTTP (0 = recusado aqui, antes de sair).
    Rejected(u16),
    Unconfirmed,
    Unavailable,
}

#[derive(Deserialize)]
struct Response {
    model: String,
    usage: Usage,
    data: Vec<Row>,
}

#[derive(Deserialize)]
struct Usage {
    prompt_tokens: u64,
    total_tokens: u64,
    cost: f64,
}

#[derive(Deserialize)]
struct Row {
    index: usize,
    embedding: Vec<f32>,
}

pub(super) fn prepare_query(query: &str) -> Option<String> {
    if query.len() > 1024 {
        return None;
    }
    let query = query.trim();
    if query.is_empty()
        || query.contains('\0')
        || identifier(query)
        || hangar_dream::secrets::scrub(query) != query
    {
        return None;
    }
    Some(format!("{INSTRUCTION}{query}"))
}

pub(super) fn identifier(query: &str) -> bool {
    !query.chars().any(char::is_whitespace)
        && (query.contains(['_', '/', '\\', '.', ':', '-'])
            || query.chars().any(|c| c.is_ascii_digit())
            || (query.len() >= 16 && query.bytes().all(|b| b.is_ascii_hexdigit()))
            || query.chars().skip(1).any(|c| c.is_ascii_uppercase()))
}

fn request(inputs: &[&str]) -> String {
    json!({
        "model": MODEL,
        "input": inputs,
        "encoding_format":"float",
        "provider":{"zdr":true,"data_collection":"deny","max_price":{"prompt":PRICE_PER_MILLION}}
    })
    .to_string()
}

fn client() -> Result<&'static reqwest::Client, Failure> {
    CLIENT
        .get_or_init(|| {
            hangar_core::net::http_client()
                .no_proxy()
                .https_only(true)
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|_| Failure::Unavailable)
        })
        .as_ref()
        .map_err(|e| *e)
}

/// Manda o pedido e devolve o corpo de uma resposta 200 com até `max` bytes. O log nunca leva o texto.
pub(in crate::memory) async fn post(
    endpoint: &'static str,
    key: &str,
    body: String,
    timeout: Duration,
    max: usize,
) -> Result<Vec<u8>, Failure> {
    if body.contains(key) {
        return Err(rejected("local_check", 0));
    }
    let mut response = client()?
        .post(endpoint)
        .bearer_auth(key)
        .header("content-type", "application/json")
        .timeout(timeout)
        .body(body)
        .send()
        .await
        .map_err(|error| {
            let reason = if error.is_timeout() {
                "timeout"
            } else if error.is_connect() {
                "connect"
            } else if error.is_builder() {
                "builder"
            } else {
                "request"
            };
            let failure = if error.is_connect() || error.is_builder() {
                Failure::Unavailable
            } else {
                Failure::Unconfirmed
            };
            let timeout_ms = u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX);
            tracing::warn!(?failure, reason, endpoint, timeout_ms, "envio ao OpenRouter falhou");
            failure
        })?;
    let code = response.status().as_u16();
    if let Err(failure) = status(code) {
        tracing::warn!(?failure, reason = "http_status", endpoint, status = code, "OpenRouter recusou o pedido");
        return Err(failure);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| {
        // A conexão caiu no meio da resposta: os textos não têm culpa.
        let failure = Failure::Unconfirmed;
        tracing::warn!(?failure, reason = "chunk_read", endpoint, "resposta do OpenRouter interrompida");
        failure
    })? {
        if bytes.len() + chunk.len() > max {
            return Err(rejected("body_too_large", code));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

pub(super) async fn embed(
    key: &str,
    inputs: &[&str],
    timeout: Duration,
) -> Result<Vec<Vec<f32>>, Failure> {
    if inputs.is_empty()
        || inputs.len() > 32
        || inputs.iter().map(|s| s.len()).sum::<usize>() > 96 * 1024
    {
        return Err(Failure::Unavailable);
    }
    if inputs
        .iter()
        .any(|s| s.trim().is_empty())
    {
        return Err(rejected("local_check", 0));
    }
    let max = inputs.len() * DIMENSIONS * 32 + 8192;
    let bytes = post(ENDPOINT, key, request(inputs), timeout, max).await?;
    let count = inputs.len();
    tokio::task::spawn_blocking(move || decode(&bytes, count))
        .await
        .map_err(|_| rejected("decode_join", 200))?
        .map_err(|reason| rejected(reason, 200))
}

pub(in crate::memory) fn rejected(reason: &'static str, status: u16) -> Failure {
    let failure = Failure::Rejected(status);
    tracing::warn!(?failure, reason, "pedido ou resposta do OpenRouter rejeitados");
    failure
}

fn status(code: u16) -> Result<(), Failure> {
    match code {
        200 => Ok(()),
        401 | 403 => Err(Failure::InvalidKey),
        402 | 429 => Err(Failure::Quota),
        400 | 413 | 422 => Err(Failure::Rejected(code)),
        _ => Err(Failure::Unavailable),
    }
}

fn decode(bytes: &[u8], count: usize) -> Result<Vec<Vec<f32>>, &'static str> {
    let response: Response = serde_json::from_slice(bytes).map_err(|_| "invalid_json")?;
    let usage = response.usage;
    if !response.model.eq_ignore_ascii_case(MODEL) {
        return Err("model_mismatch");
    }
    if response.data.len() != count {
        return Err("count_mismatch");
    }
    if usage.prompt_tokens == 0
        || usage.total_tokens < usage.prompt_tokens
        || !usage.cost.is_finite()
        || usage.cost < 0.0
    {
        return Err("invalid_usage");
    }
    let mut output = vec![Vec::new(); count];
    for row in response.data {
        let slot = output.get_mut(row.index).ok_or("invalid_index")?;
        if !slot.is_empty() {
            return Err("duplicate_index");
        }
        if row.embedding.len() != DIMENSIONS {
            return Err("dimension_mismatch");
        }
        *slot = semantic::normalize(row.embedding).map_err(|_| "normalize_failed")?;
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_embedding_contract_pins_model_privacy_and_query_format() {
        let raw = request(&["projeto"]);
        let payload: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(payload["model"], "qwen/qwen3-embedding-8b");
        assert_eq!(payload["provider"]["zdr"], true);
        assert_eq!(payload["provider"]["data_collection"], "deny");
        assert_eq!(
            payload["provider"]["max_price"]["prompt"],
            PRICE_PER_MILLION
        );
        assert_eq!(payload["input"], json!(["projeto"]));
        assert!(
            prepare_query("Qual a regra?")
                .unwrap()
                .ends_with("\nQuery: Qual a regra?")
        );
        for text in [
            "",
            "  ",
            "LIV-417",
            "process_timeout",
            "readFile",
            "cofre token=exemplo",
            "AKIA0123456789012345",
        ] {
            assert!(prepare_query(text).is_none());
        }
        assert!(prepare_query(&format!("{}pergunta", " ".repeat(1024))).is_none());
        assert_eq!(status(401), Err(Failure::InvalidKey));
        assert_eq!(status(429), Err(Failure::Quota));
        assert_eq!(status(503), Err(Failure::Unavailable));
        assert_eq!(status(400), Err(Failure::Rejected(400)));
    }

    #[test]
    fn memory_embedding_contract_reorders_and_rejects_mixed_vectors() {
        let mut a = vec![0.0; DIMENSIONS];
        a[0] = 2.0;
        let mut b = vec![0.0; DIMENSIONS];
        b[1] = 1.0;
        let mut response = json!({"model":"Qwen/Qwen3-Embedding-8B",
            "data":[{"index":1,"embedding":b},{"index":0,"embedding":a}],
            "usage":{"prompt_tokens":6,"total_tokens":6,"cost":0.00000006}});
        let parse = |v: &serde_json::Value| decode(&serde_json::to_vec(v).unwrap(), 2);
        let result = parse(&response).unwrap();
        assert_eq!((result[0][0], result[1][1]), (1.0, 1.0));
        for (pointer, value, expected) in [
            ("/model", json!("qwen/outro"), "model_mismatch"),
            ("/data/0/index", json!(0), "duplicate_index"),
            ("/data/1/index", json!(2), "invalid_index"),
            ("/data/1/embedding", json!([0.2]), "dimension_mismatch"),
            ("/usage/cost", json!(-1.0), "invalid_usage"),
            ("/usage/total_tokens", json!(3), "invalid_usage"),
        ] {
            let mut bad = response.clone();
            *bad.pointer_mut(pointer).unwrap() = value;
            assert_eq!(parse(&bad), Err(expected), "{pointer}");
        }
        response["data"].as_array_mut().unwrap().pop();
        assert_eq!(parse(&response), Err("count_mismatch"));
        assert_eq!(decode(b"not-json", 1), Err("invalid_json"));
    }
}
