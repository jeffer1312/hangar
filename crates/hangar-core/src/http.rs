//! Respostas HTTP do próprio Rust com o formato que os clientes já conhecem do Python.
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

/// Mesmo teto do middleware de corpo do Python (`uploads.MAX_BYTES`), que recusa antes da rota.
pub const BODY_LIMIT: usize = 100 * 1024 * 1024;
const BUSY_MSG: &str = "A sessão está trocando de agente; tente novamente quando terminar.";

/// Envelope do `HTTPException(detail=erro(...))` do Python (`mensagens.py`).
pub fn detail(status: StatusCode, code: &str, msg: &str, params: Value) -> Response {
    json_response(status, detail_body(code, msg, params))
}

pub fn detail_body(code: &str, msg: &str, params: Value) -> Value {
    json!({"detail": {"code": code, "params": params, "msg": msg}})
}

pub fn json_response(status: StatusCode, body: Value) -> Response {
    (status, [(header::CONTENT_TYPE, "application/json")], body.to_string()).into_response()
}

/// Igual ao `_BodySizeLimitMiddleware`: texto puro, e o CORS por fora dele.
pub fn too_large(headers: &HeaderMap) -> Response {
    let mut response = (StatusCode::PAYLOAD_TOO_LARGE, [(header::CONTENT_TYPE, "text/plain; charset=utf-8")], "request body too large").into_response();
    cors(headers, response.headers_mut());
    response
}

pub fn busy_body() -> Value { detail_body("session_transfer_busy", BUSY_MSG, json!({})) }

/// O 404 do FastAPI, que os clientes já tratam.
pub fn not_found(headers: &HeaderMap) -> Response {
    let mut resp = (StatusCode::NOT_FOUND, [(header::CONTENT_TYPE, "application/json")], r#"{"detail":"Not Found"}"#).into_response();
    cors(headers, resp.headers_mut());
    resp
}

/// CORS das respostas do próprio Rust, como o CORSMiddleware do Python: `*`, sem credenciais,
/// ETag legível pelo JS. Preflight não chega aqui: vai sem token e é repassado.
pub fn cors(req: &HeaderMap, resp: &mut HeaderMap) {
    if req.contains_key(header::ORIGIN) {
        resp.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
        resp.insert(header::ACCESS_CONTROL_EXPOSE_HEADERS, HeaderValue::from_static("ETag"));
    }
}

/// O caminho como o uvicorn o veria: `%2F` decodificado e `//` juntos, então `/api//x%2Fy` é `/api/x/y`.
/// Quem confere o dono pelo caminho usa este, para variação de escrita não escapar da conferência.
pub fn uvicorn_path(path: &str) -> String {
    let decoded = percent_encoding::percent_decode_str(path).decode_utf8_lossy();
    let mut out = String::with_capacity(decoded.len());
    for c in decoded.chars() {
        if !(c == '/' && out.ends_with('/')) {
            out.push(c);
        }
    }
    out
}

/// Limiar a partir do qual o gzip roda em `spawn_blocking` para não bloquear workers do Tokio.
pub const GZIP_BLOCKING_THRESHOLD: usize = 32 * 1024;

fn should_gzip(req: &HeaderMap, resp: &HeaderMap, len: usize, minimum: usize) -> bool {
    let wants = req
        .get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("gzip"));
    let sse = resp
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("text/event-stream"));
    wants && !sse && len >= minimum
}

fn compress_gzip(body: &[u8]) -> Vec<u8> {
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::new(5));
    std::io::Write::write_all(&mut enc, body).expect("escrita em memória");
    enc.finish().expect("escrita em memória")
}

/// Gzip só quando o cliente pede e o corpo passa de 1 KB. SSE nunca: o gzip seguraria os quadros.
pub fn maybe_gzip(req: &HeaderMap, resp: &mut HeaderMap, body: Vec<u8>) -> Vec<u8> {
    gzip_with_minimum(req, resp, body, 1024)
}

pub fn gzip_with_minimum(req: &HeaderMap, resp: &mut HeaderMap, body: Vec<u8>, minimum: usize) -> Vec<u8> {
    if !should_gzip(req, resp, body.len(), minimum) {
        return body;
    }
    let encoded = compress_gzip(&body);
    resp.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    resp.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    encoded
}

/// Versão assíncrona: corpos a partir de `GZIP_BLOCKING_THRESHOLD` são comprimidos em `spawn_blocking`.
pub async fn maybe_gzip_async(req: &HeaderMap, resp: &mut HeaderMap, body: Vec<u8>) -> Vec<u8> {
    gzip_with_minimum_async(req, resp, body, 1024).await
}

pub async fn gzip_with_minimum_async(req: &HeaderMap, resp: &mut HeaderMap, body: Vec<u8>, minimum: usize) -> Vec<u8> {
    if !should_gzip(req, resp, body.len(), minimum) {
        return body;
    }
    let encoded = if body.len() >= GZIP_BLOCKING_THRESHOLD {
        match tokio::task::spawn_blocking(move || compress_gzip(&body)).await {
            Ok(encoded) => encoded,
            Err(error) => std::panic::resume_unwind(error.into_panic()),
        }
    } else {
        compress_gzip(&body)
    };
    resp.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    resp.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[tokio::test]
    async fn maybe_gzip_async_compresses_above_and_below_blocking_threshold() {
        let mut req = HeaderMap::new();
        req.insert(header::ACCEPT_ENCODING, HeaderValue::from_static("gzip"));

        for len in [2048usize, GZIP_BLOCKING_THRESHOLD + 4096] {
            let input = vec![b'a'; len];
            let mut resp = HeaderMap::new();
            let packed = maybe_gzip_async(&req, &mut resp, input.clone()).await;
            assert_eq!(resp.get(header::CONTENT_ENCODING).and_then(|v| v.to_str().ok()), Some("gzip"));
            assert_eq!(resp.get(header::VARY).and_then(|v| v.to_str().ok()), Some("Accept-Encoding"));
            let mut decoded = Vec::new();
            flate2::read::GzDecoder::new(packed.as_slice()).read_to_end(&mut decoded).unwrap();
            assert_eq!(decoded, input);
        }

        let mut sse = HeaderMap::new();
        sse.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
        let raw = vec![b'x'; GZIP_BLOCKING_THRESHOLD + 100];
        assert_eq!(maybe_gzip_async(&req, &mut sse, raw.clone()).await, raw);
        assert!(sse.get(header::CONTENT_ENCODING).is_none());
    }
}
