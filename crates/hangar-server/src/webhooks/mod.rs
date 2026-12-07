//! Rotas do dono para Webhooks pelo Hangar Connect (`/api/webhooks*`) e stream SSE do inspetor.
//!
//! Montado em `owner_share_router` (somente porta do dono, atrás de `owner_only` + CORS; nunca na 8766).
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::to_bytes;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use futures_util::stream;
use hangar_webhooks::{CreateWebhook, RING_CAPACITY, UpdateWebhook, WebhookError};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;

use crate::mcp::shared_guard;
use crate::routes::AppState;
use crate::session_write::json_response;
use crate::share_reach::{Failure, check_answer_until};

const BODY_LIMIT: usize = 32 * 1024;

#[derive(Clone, Debug, Serialize)]
pub struct WebhooksStatus {
    pub connect_linked: bool,
    pub connect_running: bool,
    pub connect_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hook_host: Option<String>,
    pub hook_published: bool,
    pub hook_reached: bool,
    pub listener_open: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub listener_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connect_error: Option<String>,
}

#[derive(Deserialize)]
struct RequestsQuery {
    #[serde(default)]
    limit: Option<usize>,
}

/// Roteador montado em `owner_share_router` (dono + CORS já garantidos pela camada externa).
pub fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/api/webhooks", get(list).post(create))
        .route("/api/webhooks/{id}", get(get_one).patch(update).delete(delete_one))
        .route("/api/webhooks/{id}/pause", post(pause))
        .route("/api/webhooks/{id}/resume", post(resume))
        .route("/api/webhooks/{id}/rotate", post(rotate))
        .route("/api/webhooks/{id}/requests", get(requests).delete(clear_requests))
        .route("/api/webhooks/{id}/events", get(events))
        .route("/api/webhooks/{id}/requests/{req_id}/replay", post(replay))
        .with_state(state)
}

/// Tabela para `owned_routes::rust_route`.
pub fn matches(method: &Method, path: &str) -> bool {
    if path == "/api/webhooks" {
        return matches!(*method, Method::GET | Method::POST);
    }
    let Some(rest) = path.strip_prefix("/api/webhooks/") else {
        return false;
    };
    let parts: Vec<&str> = rest.split('/').collect();
    match (method.as_str(), parts.as_slice()) {
        ("GET" | "PATCH" | "DELETE", [id]) => !id.is_empty(),
        ("POST", [id, "pause" | "resume" | "rotate"]) => !id.is_empty(),
        ("GET" | "DELETE", [id, "requests"]) => !id.is_empty(),
        ("GET", [id, "events"]) => !id.is_empty(),
        ("POST", [id, "requests", req_id, "replay"]) => !id.is_empty() && !req_id.is_empty(),
        _ => false,
    }
}

fn error_response(status: StatusCode, code: &str, msg: &str) -> Response {
    json_response(status, json!({"detail": {"code": code, "params": {}, "msg": msg}}))
}

fn from_webhook_error(err: WebhookError) -> Response {
    error_response(err.status, err.code, &err.msg)
}

async fn check_session_header(st: &AppState, headers: &HeaderMap) -> Result<(), Response> {
    let Some(session) = headers
        .get("x-hangar-session")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(());
    };
    shared_guard::ensure_unshared_http(st, session, shared_guard::WEBHOOKS)
        .await
        .map(|_| ())
        .map_err(|msg| error_response(StatusCode::FORBIDDEN, "erro_webhook_sessao_compartilhada", &msg))
}

async fn parse_json<T: serde::de::DeserializeOwned>(req: Request) -> Result<T, Response> {
    let bytes = to_bytes(req.into_body(), BODY_LIMIT)
        .await
        .map_err(|_| error_response(StatusCode::BAD_REQUEST, "erro_corpo_invalido", "corpo inválido"))?;
    serde_json::from_slice(&bytes)
        .map_err(|_| error_response(StatusCode::BAD_REQUEST, "erro_corpo_invalido", "corpo JSON inválido"))
}

pub async fn current_status(st: &AppState) -> WebhooksStatus {
    let connect = st.connect_supervisor.status();
    let linked = st.connect_supervisor.linked().await;
    let hook_host = linked.as_ref().and_then(|l| l.resolved_hook_host());
    // Sincroniza o host público na loja para que pontes persistidas mostrem a URL completa após reinício.
    st.webhooks.set_hook_host(hook_host.clone());
    WebhooksStatus {
        connect_linked: linked.is_some(),
        connect_running: connect.running,
        connect_enabled: connect.enabled,
        hook_host,
        hook_published: linked.as_ref().is_some_and(|l| l.hook_published),
        hook_reached: st.connect_supervisor.hook_reached(),
        listener_open: st.connect_supervisor.hook_port_open(),
        listener_error: st.connect_supervisor.hook_port_error(),
        connect_error: connect.error,
    }
}

async fn list(State(st): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    if let Err(resp) = check_session_header(&st, &headers).await {
        return resp;
    }
    let status = current_status(&st).await;
    let webhooks = st.webhooks.list();
    json_response(StatusCode::OK, json!({ "status": status, "webhooks": webhooks }))
}

async fn create(State(st): State<Arc<AppState>>, req: Request) -> Response {
    if let Err(resp) = check_session_header(&st, req.headers()).await {
        return resp;
    }
    let input: CreateWebhook = match parse_json(req).await {
        Ok(body) => body,
        Err(resp) => return resp,
    };
    // Valida antes de tocar no Connect: entrada inválida nunca gasta certificado.
    if let Err(err) = st.webhooks.validate_create(&input) {
        return from_webhook_error(err);
    }
    let session_gen = if input.scope == hangar_webhooks::WebhookScope::Session {
        let Some(sess) = input.session_name.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            return error_response(
                StatusCode::BAD_REQUEST,
                "erro_webhook_sessao_obrigatoria",
                "informe o nome da sessão",
            );
        };
        // Lê a geração ANTES da checagem de vida: se a sessão fechar durante `fresh_session`, `publish_hook`
        // ou `check_answer_until`, `remove_for_session` avança a geração e `create_checked` recusa atomicamente.
        let close_gen = st.webhooks.session_close_generation(sess);
        match st.list.fresh_session(sess).await {
            Ok(Some(_)) => Some(close_gen),
            Ok(None) => {
                return error_response(
                    StatusCode::CONFLICT,
                    "erro_webhook_sessao_encerrada",
                    "a sessão não está aberta ou já foi encerrada",
                );
            }
            Err(_) => {
                return error_response(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "erro_webhook_sessao_encerrada",
                    "não foi possível confirmar se a sessão está aberta",
                );
            }
        }
    } else {
        None
    };

    let supervisor = st.connect_supervisor.clone();
    let (host, unconfirmed) = match tokio::spawn(async move { supervisor.publish_hook().await }).await {
        Ok(Ok(published)) => published,
        Ok(Err(failure)) => return error_response(failure.status, failure.code, &failure.msg),
        Err(_) => {
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "connect_start_failed",
                "a operação do Connect foi interrompida",
            );
        }
    };

    // O listener `8770` devolve 404 para `GET /` (sem token), sinalizando que o site `--hook` abriu de fora.
    st.webhooks.set_hook_host(Some(host.clone()));
    if unconfirmed {
        let reach = &st.connect_webhook_reach;
        if let Err(failure) = check_answer_until(&reach.probe, &host, 404, reach.every, reach.deadline).await {
            let (Failure::Dns { detail } | Failure::Funnel { detail }) = failure;
            return error_response(
                StatusCode::CONFLICT,
                "connect_hook_reach_failed",
                &format!("o site de webhooks não abriu de fora: {detail}"),
            );
        }
        st.connect_supervisor.hook_answered();
    }

    match st.webhooks.create_checked(input, session_gen) {
        Ok(webhook) => {
            let status = current_status(&st).await;
            json_response(StatusCode::CREATED, json!({ "webhook": webhook, "status": status }))
        }
        Err(err) => from_webhook_error(err),
    }
}

async fn get_one(State(st): State<Arc<AppState>>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    if let Err(resp) = check_session_header(&st, &headers).await {
        return resp;
    }
    let _ = current_status(&st).await;
    match st.webhooks.get(&id) {
        Some(webhook) => json_response(StatusCode::OK, json!({ "webhook": webhook })),
        None => error_response(StatusCode::NOT_FOUND, "erro_webhook_nao_encontrado", "webhook não encontrado"),
    }
}

async fn update(State(st): State<Arc<AppState>>, Path(id): Path<String>, req: Request) -> Response {
    if let Err(resp) = check_session_header(&st, req.headers()).await {
        return resp;
    }
    let patch: UpdateWebhook = match parse_json(req).await {
        Ok(body) => body,
        Err(resp) => return resp,
    };
    let _ = current_status(&st).await;
    match st.webhooks.update(&id, patch) {
        Ok(webhook) => json_response(StatusCode::OK, json!({ "webhook": webhook })),
        Err(err) => from_webhook_error(err),
    }
}

async fn delete_one(State(st): State<Arc<AppState>>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    if let Err(resp) = check_session_header(&st, &headers).await {
        return resp;
    }
    match st.webhooks.delete(&id) {
        Ok(()) => json_response(StatusCode::OK, json!({ "ok": true })),
        Err(err) => from_webhook_error(err),
    }
}

async fn pause(State(st): State<Arc<AppState>>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    if let Err(resp) = check_session_header(&st, &headers).await {
        return resp;
    }
    let _ = current_status(&st).await;
    match st.webhooks.set_paused(&id, true) {
        Ok(webhook) => json_response(StatusCode::OK, json!({ "webhook": webhook })),
        Err(err) => from_webhook_error(err),
    }
}

async fn resume(State(st): State<Arc<AppState>>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    if let Err(resp) = check_session_header(&st, &headers).await {
        return resp;
    }
    let _ = current_status(&st).await;
    match st.webhooks.set_paused(&id, false) {
        Ok(webhook) => json_response(StatusCode::OK, json!({ "webhook": webhook })),
        Err(err) => from_webhook_error(err),
    }
}

async fn rotate(State(st): State<Arc<AppState>>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    if let Err(resp) = check_session_header(&st, &headers).await {
        return resp;
    }
    let _ = current_status(&st).await;
    match st.webhooks.rotate(&id) {
        Ok(webhook) => json_response(StatusCode::OK, json!({ "webhook": webhook })),
        Err(err) => from_webhook_error(err),
    }
}

async fn requests(
    State(st): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(query): Query<RequestsQuery>,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = check_session_header(&st, &headers).await {
        return resp;
    }
    match st.webhooks.requests(&id, query.limit) {
        Ok(items) => json_response(
            StatusCode::OK,
            json!({ "requests": items, "capacity": RING_CAPACITY }),
        ),
        Err(err) => from_webhook_error(err),
    }
}

async fn clear_requests(State(st): State<Arc<AppState>>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    if let Err(resp) = check_session_header(&st, &headers).await {
        return resp;
    }
    match st.webhooks.clear_requests(&id) {
        Ok(()) => json_response(StatusCode::OK, json!({ "ok": true })),
        Err(err) => from_webhook_error(err),
    }
}

async fn events(State(st): State<Arc<AppState>>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    if let Err(resp) = check_session_header(&st, &headers).await {
        return resp;
    }
    let rx = match st.webhooks.subscribe(&id) {
        Ok(rx) => rx,
        Err(err) => return from_webhook_error(err),
    };
    let live = stream::unfold(rx, |mut rx| async move {
        loop {
            match rx.recv().await {
                Ok(captured) => {
                    let data = serde_json::to_string(&captured).unwrap_or_else(|_| "{}".to_owned());
                    return Some((Ok::<Event, Infallible>(Event::default().event("request").data(data)), rx));
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return None,
            }
        }
    });
    Sse::new(live)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(10)).event(Event::default().event("ping").data("1")))
        .into_response()
}

async fn replay(
    State(st): State<Arc<AppState>>,
    Path((id, req_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = check_session_header(&st, &headers).await {
        return resp;
    }
    match st.webhooks.replay(&id, &req_id).await {
        Ok(request) => json_response(StatusCode::OK, json!({ "request": request })),
        Err(err) => from_webhook_error(err),
    }
}

#[allow(dead_code)]
fn _keep_value(_: Value) {}
