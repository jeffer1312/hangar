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
pub(super) enum Failure {
    InvalidKey,
    Quota,
    Rejected,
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

pub(super) async fn embed(
    key: &str,
    inputs: &[&str],
    timeout: Duration,
) -> Result<Vec<Vec<f32>>, Failure> {
    if inputs.is_empty()
        || inputs.len() > 32
        || inputs.iter().map(|s| s.len()).sum::<usize>() > 96 * 1024
        || inputs
            .iter()
            .any(|s| s.trim().is_empty() || s.contains(key))
    {
        return Err(Failure::Unavailable);
    }
    let client = CLIENT
        .get_or_init(|| {
            crate::http_client()
                .no_proxy()
                .https_only(true)
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|_| Failure::Unavailable)
        })
        .as_ref()
        .map_err(|e| *e)?;
    let mut response = client
        .post(ENDPOINT)
        .bearer_auth(key)
        .header("content-type", "application/json")
        .timeout(timeout)
        .body(request(inputs))
        .send()
        .await
        .map_err(|error| {
            if error.is_connect() || error.is_builder() {
                Failure::Unavailable
            } else {
                Failure::Unconfirmed
            }
        })?;
    status(response.status().as_u16())?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| Failure::Rejected)? {
        if bytes.len() + chunk.len() > inputs.len() * DIMENSIONS * 32 + 8192 {
            return Err(Failure::Rejected);
        }
        bytes.extend_from_slice(&chunk);
    }
    let count = inputs.len();
    tokio::task::spawn_blocking(move || decode(&bytes, count).map_err(|_| Failure::Rejected))
        .await
        .map_err(|_| Failure::Rejected)?
}

fn status(code: u16) -> Result<(), Failure> {
    match code {
        200 => Ok(()),
        401 | 403 => Err(Failure::InvalidKey),
        402 | 429 => Err(Failure::Quota),
        _ => Err(Failure::Unavailable),
    }
}

fn decode(bytes: &[u8], count: usize) -> Result<Vec<Vec<f32>>, Failure> {
    let response: Response = serde_json::from_slice(bytes).map_err(|_| Failure::Unavailable)?;
    let usage = response.usage;
    if !response.model.eq_ignore_ascii_case(MODEL)
        || response.data.len() != count
        || usage.prompt_tokens == 0
        || usage.total_tokens < usage.prompt_tokens
        || !usage.cost.is_finite()
        || usage.cost < 0.0
    {
        return Err(Failure::Unavailable);
    }
    let mut output = vec![Vec::new(); count];
    for row in response.data {
        let slot = output.get_mut(row.index).ok_or(Failure::Unavailable)?;
        if !slot.is_empty() || row.embedding.len() != DIMENSIONS {
            return Err(Failure::Unavailable);
        }
        *slot = semantic::normalize(row.embedding).map_err(|_| Failure::Unavailable)?;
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
        for (pointer, value) in [
            ("/model", json!("qwen/outro")),
            ("/data/0/index", json!(0)),
            ("/data/1/index", json!(2)),
            ("/data/1/embedding", json!([0.2])),
            ("/usage/cost", json!(-1.0)),
            ("/usage/total_tokens", json!(3)),
        ] {
            let mut bad = response.clone();
            *bad.pointer_mut(pointer).unwrap() = value;
            assert!(parse(&bad).is_err(), "{pointer}");
        }
        response["data"].as_array_mut().unwrap().pop();
        assert!(parse(&response).is_err());
    }
}
