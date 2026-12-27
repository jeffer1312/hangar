//! Respostas HTTP do próprio Rust com o formato que os clientes já conhecem do Python.
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::{Value, json};

/// Mesmo teto do middleware de corpo do Python (`uploads.MAX_BYTES`), que recusa antes da rota.
pub const BODY_LIMIT: usize = 100 * 1024 * 1024;
const BUSY_MSG: &str = "A sessão está trocando de agente; tente novamente quando terminar.";

/// Segmento de caminho como o app mandaria: só os não reservados ficam crus.
const SEGMENT: &AsciiSet = &NON_ALPHANUMERIC.remove(b'_').remove(b'.').remove(b'-').remove(b'~');

pub fn path_segment(name: &str) -> String { utf8_percent_encode(name, SEGMENT).to_string() }

/// Envelope do `HTTPException(detail=erro(...))` do Python (`mensagens.py`).
pub fn detail(status: StatusCode, code: &str, msg: &str, params: Value) -> Response {
    json_response(status, detail_body(code, msg, params))
}

pub fn detail_body(code: &str, msg: &str, params: Value) -> Value {
    json!({"detail": {"code": code, "params": params, "msg": msg}})
}

/// O 422 do FastAPI para o corpo, no formato que os clientes já leem.
pub fn unprocessable_body(msg: &str) -> Response {
    json_response(StatusCode::UNPROCESSABLE_ENTITY, json!({"detail": [{"type": "value_error", "loc": ["body"], "msg": msg, "input": null}]}))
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

/// Limiar a partir do qual a compressão roda em `spawn_blocking` para não bloquear workers do Tokio.
pub const GZIP_BLOCKING_THRESHOLD: usize = 32 * 1024;
const ZSTD_LEVEL: i32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ContentEncoding {
    Zstd,
    Gzip,
}

impl ContentEncoding {
    fn header_value(self) -> HeaderValue {
        match self {
            Self::Zstd => HeaderValue::from_static("zstd"),
            Self::Gzip => HeaderValue::from_static("gzip"),
        }
    }
}

fn parse_q(params: &str) -> f32 {
    for param in params.split(';') {
        let trimmed = param.trim();
        if let Some((k, v)) = trimmed.split_once('=')
            && k.trim().eq_ignore_ascii_case("q")
        {
            return v.trim().parse::<f32>().ok().filter(|q| q.is_finite() && (0.0..=1.0).contains(q)).unwrap_or(0.0);
        }
    }
    1.0
}

fn pick_encoding(req: &HeaderMap) -> Option<ContentEncoding> {
    let mut zstd_q: Option<f32> = None;
    let mut gzip_q: Option<f32> = None;
    for raw in req.get_all(header::ACCEPT_ENCODING) {
        let Ok(value) = raw.to_str() else { continue };
        for item in value.split(',') {
            let mut parts = item.splitn(2, ';');
            let token = parts.next().unwrap_or("").trim();
            let q = parts.next().map_or(1.0, parse_q);
            if token.eq_ignore_ascii_case("zstd") {
                zstd_q = Some(zstd_q.map_or(q, |prev| prev.max(q)));
            } else if token.eq_ignore_ascii_case("gzip") {
                gzip_q = Some(gzip_q.map_or(q, |prev| prev.max(q)));
            }
        }
    }
    let z = zstd_q.filter(|&q| q > 0.0);
    let g = gzip_q.filter(|&q| q > 0.0);
    match (z, g) {
        (Some(zq), Some(gq)) => Some(if zq >= gq { ContentEncoding::Zstd } else { ContentEncoding::Gzip }),
        (Some(_), None) => Some(ContentEncoding::Zstd),
        (None, Some(_)) => Some(ContentEncoding::Gzip),
        (None, None) => None,
    }
}

pub fn accepts_compressed(req: &HeaderMap) -> bool {
    pick_encoding(req).is_some()
}

fn negotiate_encoding(req: &HeaderMap, resp: &HeaderMap, len: usize, minimum: usize) -> Option<ContentEncoding> {
    if len < minimum || resp.contains_key(header::CONTENT_ENCODING) {
        return None;
    }
    let sse = resp
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("text/event-stream"));
    if sse {
        return None;
    }
    pick_encoding(req)
}

fn compress_body(encoding: ContentEncoding, body: &[u8]) -> Vec<u8> {
    match encoding {
        ContentEncoding::Zstd => zstd::bulk::compress(body, ZSTD_LEVEL).expect("compressão zstd em memória"),
        ContentEncoding::Gzip => {
            let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::new(5));
            std::io::Write::write_all(&mut enc, body).expect("escrita em memória");
            enc.finish().expect("escrita em memória")
        }
    }
}

/// Comprime (`zstd` preferencial, `gzip` fallback) só quando o cliente pede e o corpo passa de 1 KB.
/// SSE nunca é comprimido: o buffer seguraria os quadros.
pub fn maybe_gzip(req: &HeaderMap, resp: &mut HeaderMap, body: Vec<u8>) -> Vec<u8> {
    gzip_with_minimum(req, resp, body, 1024)
}

pub fn gzip_with_minimum(req: &HeaderMap, resp: &mut HeaderMap, body: Vec<u8>, minimum: usize) -> Vec<u8> {
    let Some(encoding) = negotiate_encoding(req, resp, body.len(), minimum) else {
        return body;
    };
    let encoded = compress_body(encoding, &body);
    resp.insert(header::CONTENT_ENCODING, encoding.header_value());
    resp.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    encoded
}

/// Versão assíncrona: corpos a partir de `GZIP_BLOCKING_THRESHOLD` são comprimidos em `spawn_blocking`.
pub async fn maybe_gzip_async(req: &HeaderMap, resp: &mut HeaderMap, body: Vec<u8>) -> Vec<u8> {
    gzip_with_minimum_async(req, resp, body, 1024).await
}

pub async fn gzip_with_minimum_async(req: &HeaderMap, resp: &mut HeaderMap, body: Vec<u8>, minimum: usize) -> Vec<u8> {
    let Some(encoding) = negotiate_encoding(req, resp, body.len(), minimum) else {
        return body;
    };
    let encoded = if body.len() >= GZIP_BLOCKING_THRESHOLD {
        match tokio::task::spawn_blocking(move || compress_body(encoding, &body)).await {
            Ok(encoded) => encoded,
            Err(error) => std::panic::resume_unwind(error.into_panic()),
        }
    } else {
        compress_body(encoding, &body)
    };
    resp.insert(header::CONTENT_ENCODING, encoding.header_value());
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

    #[tokio::test]
    async fn negotiates_zstd_over_gzip_and_respects_q_weights() {
        for header_val in ["zstd", "gzip, zstd", "deflate, gzip;q=0.8, zstd;q=1.0"] {
            let mut req = HeaderMap::new();
            req.insert(header::ACCEPT_ENCODING, HeaderValue::from_static(header_val));
            assert!(accepts_compressed(&req));
            for len in [2048usize, GZIP_BLOCKING_THRESHOLD + 4096] {
                let input = vec![b'z'; len];
                let mut resp = HeaderMap::new();
                let packed = maybe_gzip_async(&req, &mut resp, input.clone()).await;
                assert_eq!(resp.get(header::CONTENT_ENCODING).and_then(|v| v.to_str().ok()), Some("zstd"), "header={header_val}");
                assert_eq!(resp.get(header::VARY).and_then(|v| v.to_str().ok()), Some("Accept-Encoding"));
                let decoded = zstd::bulk::decompress(&packed, len + 64).unwrap();
                assert_eq!(decoded, input);
            }
        }

        // q=0 desabilita zstd e cai para gzip.
        let mut req_q0_gzip = HeaderMap::new();
        req_q0_gzip.insert(header::ACCEPT_ENCODING, HeaderValue::from_static("zstd;q=0, gzip"));
        let mut resp = HeaderMap::new();
        let packed = maybe_gzip_async(&req_q0_gzip, &mut resp, vec![b'g'; 2048]).await;
        assert_eq!(resp.get(header::CONTENT_ENCODING).and_then(|v| v.to_str().ok()), Some("gzip"));
        let mut decoded = Vec::new();
        flate2::read::GzDecoder::new(packed.as_slice()).read_to_end(&mut decoded).unwrap();
        assert_eq!(decoded.len(), 2048);

        // Peso maior em gzip vence zstd.
        let mut req_prefer_gzip = HeaderMap::new();
        req_prefer_gzip.insert(header::ACCEPT_ENCODING, HeaderValue::from_static("zstd;q=0.5, gzip;q=1.0"));
        let mut resp = HeaderMap::new();
        let _ = maybe_gzip_async(&req_prefer_gzip, &mut resp, vec![b'g'; 2048]).await;
        assert_eq!(resp.get(header::CONTENT_ENCODING).and_then(|v| v.to_str().ok()), Some("gzip"));

        // Apenas zstd;q=0 devolve sem compressão.
        let mut req_none = HeaderMap::new();
        req_none.insert(header::ACCEPT_ENCODING, HeaderValue::from_static("zstd;q=0"));
        assert!(!accepts_compressed(&req_none));
        let mut resp = HeaderMap::new();
        let raw = vec![b'n'; 2048];
        assert_eq!(maybe_gzip_async(&req_none, &mut resp, raw.clone()).await, raw);
        assert!(resp.get(header::CONTENT_ENCODING).is_none());

        // SSE nunca é comprimido mesmo com Accept-Encoding: zstd.
        let mut req_z = HeaderMap::new();
        req_z.insert(header::ACCEPT_ENCODING, HeaderValue::from_static("zstd"));
        let mut sse = HeaderMap::new();
        sse.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
        let raw = vec![b's'; GZIP_BLOCKING_THRESHOLD + 100];
        assert_eq!(maybe_gzip_async(&req_z, &mut sse, raw.clone()).await, raw);
        assert!(sse.get(header::CONTENT_ENCODING).is_none());
    }
}
