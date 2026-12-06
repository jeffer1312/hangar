//! Listener HTTP da porta `8770` (fora de `hangar_auth`) e encaminhamento loopback para `127.0.0.1:<porta>`.
//!
//! Nunca segue redirecionamento do projeto local, remove cookies do Hangar e entrega o corpo cru intacto
//! para que validações HMAC (Stripe, GitHub, Meta, Mercado Pago) continuem válidas.
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use http_body_util::BodyExt;
use hyper_util::rt::TokioIo;
use tokio::net::TcpStream;

use crate::ip::extract_source_ip;
use crate::store::{
    Webhooks, build_captured, build_target_url, join_local_path, now_ms,
};

const UPSTREAM_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_RESPONSE_BODY_BYTES: usize = 4 * 1024 * 1024;
const HOP_HEADERS: [&str; 7] = [
    "connection",
    "keep-alive",
    "proxy-connection",
    "transfer-encoding",
    "te",
    "trailer",
    "upgrade",
];
const STRIPPED_HEADERS: [&str; 4] = ["host", "proxy-authorization", "x-forwarded-host", "forwarded"];
const HANGAR_COOKIES: [&str; 4] = ["__Host-hangar_preview", "cp_token", "__Host-cp_token", "cp_sync"];

/// Roteador do listener público de webhooks (`127.0.0.1:8770`).
pub fn router(webhooks: Arc<Webhooks>) -> Router {
    Router::new().fallback(handle).with_state(webhooks)
}

fn plain_status(status: StatusCode, body: &'static str) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], body).into_response()
}

fn same_host(presented: &str, expected: &str) -> bool {
    presented.strip_suffix(":443").unwrap_or(presented).eq_ignore_ascii_case(expected)
}

fn parse_token_and_subpath(path: &str) -> Option<(&str, String)> {
    let trimmed = path.strip_prefix('/')?;
    if trimmed.is_empty() {
        return None;
    }
    match trimmed.split_once('/') {
        Some((token, rest)) if !token.is_empty() => Some((token, format!("/{rest}"))),
        None => Some((trimmed, "/".to_owned())),
        _ => None,
    }
}

fn is_hangar_cookie(name: &str) -> bool {
    HANGAR_COOKIES.iter().any(|known| known.eq_ignore_ascii_case(name))
}

fn cookie_name(chunk: &str) -> &str {
    chunk.split_once('=').map_or(chunk, |(name, _)| name).trim()
}

fn strip_hop_headers(headers: &mut HeaderMap) {
    let named: Vec<HeaderName> = headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|val| val.to_str().ok())
        .flat_map(|raw| raw.split(','))
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .filter_map(|name| HeaderName::from_bytes(name.as_bytes()).ok())
        .collect();
    for name in named {
        headers.remove(name);
    }
    for name in HOP_HEADERS {
        headers.remove(name);
    }
}

pub(crate) fn strip_hangar_headers(headers: &mut HeaderMap) {
    strip_hop_headers(headers);
    for name in STRIPPED_HEADERS {
        headers.remove(name);
    }
    let kept: Vec<String> = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|val| val.to_str().ok())
        .flat_map(|raw| raw.split(';'))
        .map(str::trim)
        .filter(|chunk| !chunk.is_empty() && !is_hangar_cookie(cookie_name(chunk)))
        .map(str::to_owned)
        .collect();
    headers.remove(header::COOKIE);
    if !kept.is_empty()
        && let Ok(val) = HeaderValue::from_str(&kept.join("; "))
    {
        headers.insert(header::COOKIE, val);
    }
}

fn collect_headers(headers: &HeaderMap) -> Vec<(String, String)> {
    headers
        .iter()
        .map(|(k, v)| (k.as_str().to_owned(), String::from_utf8_lossy(v.as_bytes()).into_owned()))
        .collect()
}

async fn read_body_capped(mut body: Body, max_bytes: usize) -> Result<Vec<u8>, StatusCode> {
    let mut out = Vec::new();
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|_| StatusCode::BAD_REQUEST)?;
        if let Some(chunk) = frame.data_ref() {
            if out.len().saturating_add(chunk.len()) > max_bytes {
                return Err(StatusCode::PAYLOAD_TOO_LARGE);
            }
            out.extend_from_slice(chunk);
        }
    }
    Ok(out)
}

async fn handle(State(webhooks): State<Arc<Webhooks>>, req: Request) -> Response {
    if req.uri().authority().is_some() || matches!(*req.method(), Method::CONNECT | Method::TRACE) {
        return plain_status(StatusCode::BAD_REQUEST, "requisição inválida");
    }

    let Some((token, subpath)) = parse_token_and_subpath(req.uri().path()) else {
        return plain_status(StatusCode::NOT_FOUND, "webhook não encontrado");
    };

    if let Some(expected_host) = webhooks.hook_host() {
        let mut hosts = req.headers().get_all(header::HOST).iter();
        let presented = hosts.next().and_then(|v| v.to_str().ok()).filter(|_| hosts.next().is_none());
        if !presented.is_some_and(|h| same_host(h, &expected_host)) {
            return plain_status(StatusCode::MISDIRECTED_REQUEST, "host inválido");
        }
    }

    let Some(bridge) = webhooks.match_token(token) else {
        return plain_status(StatusCode::NOT_FOUND, "webhook não encontrado");
    };
    if bridge.paused {
        return plain_status(StatusCode::SERVICE_UNAVAILABLE, "ponte de webhook pausada");
    }
    if webhooks.refused_port(bridge.port) {
        return plain_status(StatusCode::UNPROCESSABLE_ENTITY, "porta de destino recusada");
    }
    if !bridge.allowed_methods.is_empty() && !bridge.allowed_methods.iter().any(|m| m == req.method().as_str()) {
        return plain_status(StatusCode::METHOD_NOT_ALLOWED, "método HTTP não permitido nesta ponte");
    }

    let peer_ip: Option<IpAddr> = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|ci| ci.0.ip());
    let source_ip = extract_source_ip(req.headers(), peer_ip);
    if !bridge.allowed_ips.is_empty() && !source_ip.is_some_and(|ip| bridge.allowed_ips.iter().any(|rule| rule.matches(ip))) {
        return plain_status(StatusCode::FORBIDDEN, "origem não permitida nesta ponte");
    }
    if !webhooks.check_rate(&bridge.id) {
        return plain_status(StatusCode::TOO_MANY_REQUESTS, "limite de requisições por minuto atingido");
    }

    let method = req.method().clone();
    let query = req.uri().query().map(str::to_owned);
    let mut headers = req.headers().clone();
    strip_hangar_headers(&mut headers);
    let captured_req_headers = collect_headers(&headers);

    let raw_body = match read_body_capped(req.into_body(), bridge.max_body_bytes).await {
        Ok(bytes) => bytes,
        Err(status) => return plain_status(status, "corpo acima do limite permitido"),
    };
    let request_size = raw_body.len();
    let started = Instant::now();
    let received_at_ms = now_ms();

    let outcome = forward_to_local(
        bridge.port,
        &bridge.target_path,
        &subpath,
        query.as_deref(),
        method.clone(),
        &headers,
        raw_body.clone(),
    )
    .await;
    let duration_ms = started.elapsed().as_millis() as u64;
    let target_url = build_target_url(bridge.port, &bridge.target_path, &subpath, query.as_deref());

    let client_response = outcome.to_http_response();
    let captured = build_captured(
        &bridge.id,
        received_at_ms,
        method.as_str(),
        &subpath,
        query,
        target_url,
        source_ip.map(|ip| ip.to_string()),
        duration_ms,
        false,
        None,
        captured_req_headers,
        &raw_body,
        false,
        request_size,
        outcome,
    );
    webhooks.record_capture(&bridge.id, captured, raw_body);
    client_response
}

pub(crate) enum ForwardOutcome {
    Response {
        status: StatusCode,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    },
    BadGateway(String),
    GatewayTimeout(String),
}

impl ForwardOutcome {
    fn to_http_response(&self) -> Response {
        match self {
            Self::Response { status, headers, body } => {
                let mut builder = Response::builder().status(*status);
                for (k, v) in headers {
                    if let (Ok(name), Ok(val)) = (HeaderName::from_bytes(k.as_bytes()), HeaderValue::from_str(v)) {
                        builder = builder.header(name, val);
                    }
                }
                builder
                    .body(Body::from(Bytes::copy_from_slice(body)))
                    .unwrap_or_else(|_| plain_status(StatusCode::BAD_GATEWAY, "erro ao montar resposta"))
            }
            Self::BadGateway(_) => plain_status(StatusCode::BAD_GATEWAY, "porta local não respondeu"),
            Self::GatewayTimeout(_) => plain_status(StatusCode::GATEWAY_TIMEOUT, "tempo esgotado aguardando porta local"),
        }
    }
}

/// Encaminha a requisição diretamente para `127.0.0.1:<port>` sem seguir redirecionamentos.
pub(crate) async fn forward_to_local(
    port: u16,
    target_path: &str,
    subpath: &str,
    query: Option<&str>,
    method: Method,
    headers: &HeaderMap,
    raw_body: Vec<u8>,
) -> ForwardOutcome {
    let joined = join_local_path(target_path, subpath);
    let path_and_query = match query {
        Some(q) if !q.is_empty() => format!("{joined}?{q}"),
        _ => joined,
    };
    let Ok(uri) = path_and_query.parse::<Uri>() else {
        return ForwardOutcome::BadGateway("caminho de destino inválido".to_owned());
    };

    let fut = async {
        let stream = TcpStream::connect(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))
            .await
            .map_err(|_| ForwardOutcome::BadGateway(format!("porta local 127.0.0.1:{port} não respondeu")))?;
        let _ = stream.set_nodelay(true);
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|_| ForwardOutcome::BadGateway("falha no handshake HTTP local".to_owned()))?;
        tokio::spawn(async move {
            let _ = conn.await;
        });

        let mut req_builder = hyper::Request::builder().method(method).uri(uri);
        for (name, val) in headers {
            if name != header::CONTENT_LENGTH && name != header::HOST {
                req_builder = req_builder.header(name, val);
            }
        }
        req_builder = req_builder
            .header(header::HOST, format!("127.0.0.1:{port}"))
            .header(header::CONTENT_LENGTH, raw_body.len().to_string());
        let request = req_builder
            .body(http_body_util::Full::new(Bytes::from(raw_body)))
            .map_err(|_| ForwardOutcome::BadGateway("falha ao montar requisição local".to_owned()))?;

        let response = sender
            .send_request(request)
            .await
            .map_err(|_| ForwardOutcome::BadGateway("conexão encerrada pelo servidor local".to_owned()))?;
        let status = response.status();
        let mut resp_headers = response.headers().clone();
        strip_hop_headers(&mut resp_headers);
        resp_headers.remove("clear-site-data");
        resp_headers.remove(header::CONTENT_LENGTH);
        let headers_vec = collect_headers(&resp_headers);

        let mut body_bytes = Vec::new();
        let mut incoming = response.into_body();
        while let Some(frame) = incoming.frame().await {
            let frame = frame.map_err(|_| ForwardOutcome::BadGateway("falha ao ler resposta local".to_owned()))?;
            if let Some(chunk) = frame.data_ref() {
                if body_bytes.len().saturating_add(chunk.len()) > MAX_RESPONSE_BODY_BYTES {
                    return Err(ForwardOutcome::BadGateway(
                        "resposta da porta local excedeu o limite máximo permitido".to_owned(),
                    ));
                }
                body_bytes.extend_from_slice(chunk);
            }
        }
        Ok(ForwardOutcome::Response { status, headers: headers_vec, body: body_bytes })
    };

    match tokio::time::timeout(UPSTREAM_TIMEOUT, fut).await {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(outcome)) => outcome,
        Err(_) => ForwardOutcome::GatewayTimeout("tempo esgotado aguardando resposta da porta local".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CreateWebhook, WebhookScope};
    use axum::routing::post;
    use tempfile::tempdir;
    use tower::ServiceExt;

    async fn spawn_echo_server() -> (u16, tokio::task::JoinHandle<()>) {
        let app = Router::new().fallback(post(|headers: HeaderMap, body: Bytes| async move {
            let sig = headers.get("stripe-signature").and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
            let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
            let resp = serde_json::json!({
                "sig": sig,
                "cookie": cookie,
                "raw": String::from_utf8_lossy(&body),
            });
            (StatusCode::OK, [("content-type", "application/json")], resp.to_string())
        }));
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (port, handle)
    }

    #[tokio::test]
    async fn forwards_raw_body_strips_hangar_cookies_and_supports_replay() {
        let (port, handle) = spawn_echo_server().await;
        let dir = tempdir().unwrap();
        let store = Arc::new(Webhooks::open(dir.path().join("webhooks.json")));
        store.set_hook_host(Some("casa--hook.acme.hangar.dev.br".to_owned()));

        let created = store
            .create(CreateWebhook {
                name: "Stripe local".to_owned(),
                port,
                target_path: "/api/webhooks/stripe".to_owned(),
                scope: WebhookScope::Machine,
                session_name: None,
                allowed_methods: vec!["POST".to_owned()],
                rate_limit_per_min: Some(10),
                max_body_bytes: None,
                allowed_ips: vec!["54.187.205.0/24".to_owned()],
            })
            .unwrap();
        assert_eq!(created.url.as_deref(), Some(format!("https://casa--hook.acme.hangar.dev.br/{}", created.token).as_str()));

        let app = router(store.clone());
        let raw_payload = r#"{"id":"evt_1","raw":true}"#;
        let req = Request::builder()
            .method(Method::POST)
            .uri(format!("/{}/events?mode=test", created.token))
            .header(header::HOST, "casa--hook.acme.hangar.dev.br")
            .header("stripe-signature", "t=123,v1=deadbeef")
            .header("x-forwarded-for", "54.187.205.235")
            .header(header::COOKIE, "cp_token=segredo; __Host-hangar_preview=x; app_cookie=ok")
            .body(Body::from(raw_payload))
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = res.into_body().collect().await.unwrap().to_bytes();
        let parsed: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(parsed["sig"], "t=123,v1=deadbeef");
        assert_eq!(parsed["cookie"], "app_cookie=ok");
        assert_eq!(parsed["raw"], raw_payload);

        // IP fora da lista -> 403
        let bad_ip = Request::builder()
            .method(Method::POST)
            .uri(format!("/{}/events", created.token))
            .header(header::HOST, "casa--hook.acme.hangar.dev.br")
            .header("x-forwarded-for", "1.2.3.4")
            .body(Body::from("{}"))
            .unwrap();
        assert_eq!(app.clone().oneshot(bad_ip).await.unwrap().status(), StatusCode::FORBIDDEN);

        // Método fora da lista -> 405
        let bad_method = Request::builder()
            .method(Method::GET)
            .uri(format!("/{}/events", created.token))
            .header(header::HOST, "casa--hook.acme.hangar.dev.br")
            .header("x-forwarded-for", "54.187.205.235")
            .body(Body::empty())
            .unwrap();
        assert_eq!(app.clone().oneshot(bad_method).await.unwrap().status(), StatusCode::METHOD_NOT_ALLOWED);

        // Inspetor capturou a 1ª requisição e o Replay gera nova entrada marcada is_replay = true
        let reqs = store.requests(&created.id, None).unwrap();
        assert_eq!(reqs.len(), 1);
        assert!(!reqs[0].is_replay);
        let replayed = store.replay(&created.id, &reqs[0].id).await.unwrap();
        assert!(replayed.is_replay);
        assert_eq!(replayed.replay_of.as_deref(), Some(reqs[0].id.as_str()));
        assert_eq!(replayed.status, Some(200));

        // Pausa -> 503 sem bater na porta
        store.set_paused(&created.id, true).unwrap();
        let paused_req = Request::builder()
            .method(Method::POST)
            .uri(format!("/{}/events", created.token))
            .header(header::HOST, "casa--hook.acme.hangar.dev.br")
            .header("x-forwarded-for", "54.187.205.235")
            .body(Body::from("{}"))
            .unwrap();
        assert_eq!(app.clone().oneshot(paused_req).await.unwrap().status(), StatusCode::SERVICE_UNAVAILABLE);

        // Girar URL invalida o token antigo imediatamente
        store.set_paused(&created.id, false).unwrap();
        let rotated = store.rotate(&created.id).unwrap();
        assert_ne!(rotated.token, created.token);
        let old_req = Request::builder()
            .method(Method::POST)
            .uri(format!("/{}/events", created.token))
            .header(header::HOST, "casa--hook.acme.hangar.dev.br")
            .body(Body::from("{}"))
            .unwrap();
        assert_eq!(app.oneshot(old_req).await.unwrap().status(), StatusCode::NOT_FOUND);

        // Persistência em disco: recarrega ponte fixa com o token girado
        let reloaded = Webhooks::open(dir.path().join("webhooks.json"));
        let items = reloaded.list();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].token, rotated.token);

        handle.abort();
    }

    #[tokio::test]
    async fn closed_local_port_returns_502_and_captures_for_replay() {
        // Pega uma porta efêmera e solta imediatamente para garantir porta fechada.
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let dead_port = listener.local_addr().unwrap().port();
        drop(listener);

        let store = Arc::new(Webhooks::in_memory());
        let created = store
            .create(CreateWebhook {
                name: "Offline".to_owned(),
                port: dead_port,
                target_path: String::new(),
                scope: WebhookScope::Session,
                session_name: Some("sess-1".to_owned()),
                allowed_methods: Vec::new(),
                rate_limit_per_min: None,
                max_body_bytes: None,
                allowed_ips: Vec::new(),
            })
            .unwrap();

        let app = router(store.clone());
        let req = Request::builder()
            .method(Method::POST)
            .uri(format!("/{}/hook", created.token))
            .body(Body::from("hello=1"))
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::BAD_GATEWAY);

        let reqs = store.requests(&created.id, None).unwrap();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].status, Some(502));
        assert_eq!(reqs[0].request_body, "hello=1");

        // Fechar sessão remove ponte ligada à sessão
        assert_eq!(store.remove_for_session("sess-1"), 1);
        assert!(store.list().is_empty());
    }

    #[test]
    fn refuses_reserved_ports() {
        let store = Webhooks::in_memory();
        for port in [0, 8765, 8766, 8768, 8769, 8770, 8317, 18080, 18443] {
            let err = store
                .create(CreateWebhook {
                    name: "Bad".to_owned(),
                    port,
                    target_path: String::new(),
                    scope: WebhookScope::Machine,
                    session_name: None,
                    allowed_methods: Vec::new(),
                    rate_limit_per_min: None,
                    max_body_bytes: None,
                    allowed_ips: Vec::new(),
                })
                .unwrap_err();
            assert_eq!(err.code, "erro_webhook_porta_reservada", "port={port}");
        }
    }
}
