//! Apps de fora ligados ao Hangar pelo MCP (Muse, ChatGPT, Claude, Grok…): as rotas do dono e a porta deles. A ligação,
//! a credencial e os recados moram em `hangar-outside-apps`; as tools, em `mcp/outside.rs`.
pub(crate) mod oauth;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::Response;
use axum::routing::{delete, get, post};
use futures_util::StreamExt as _;
use hangar_core::auth::query_param;
use hangar_core::http::{detail, json_response};
use hangar_outside_apps::{Decision, Refusal, Service};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::connect::gate::DeviceCaller;
use crate::mcp::outside::PATH as MCP_PATH;
use crate::routes::AppState;

const FILE: &str = "outside-apps.json";
/// Teto da espera por mudança: o estado das sessões dos apps não a acorda.
const WATCH_FOR: Duration = Duration::from_secs(8);
const HISTORY_PAGE: usize = 30;
/// De quanto em quanto tempo a resposta em curso reconfere o aparelho que aprovou o app: revogá-lo não avisa aqui.
const RECHECK: Duration = Duration::from_secs(5);

pub(crate) fn service(hangar_dir: &std::path::Path) -> Arc<Service> {
    let service = Service::new(hangar_dir.join(FILE));
    if let Some(fault) = service.fault() { tracing::error!(code = "outside_apps_unreadable", "apps de fora desligados: {fault}"); }
    Arc::new(service)
}

pub(crate) fn router(st: Arc<AppState>) -> Router {
    Router::new()
        .route("/api/outside-apps", get(list))
        .route("/api/outside-apps/window", post(open))
        .route("/api/outside-apps/window/{id}", delete(close))
        .route("/api/outside-apps/requests/{id}", post(decide))
        .route("/api/outside-apps/{id}", delete(disconnect))
        .route("/api/outside-apps/{id}/history", get(history))
        .route("/api/outside-apps/{id}/notes", post(leave_note))
        .route("/api/outside-apps/{id}/notes/{note}", delete(remove_note))
        .with_state(st.clone())
        .merge(oauth::router(st))
}

/// O endereço desta máquina no Connect; sem ele nenhum app de fora chega aqui.
pub(crate) fn origin(st: &AppState) -> Option<String> {
    st.connect_supervisor.status().host.map(|host| format!("https://{host}"))
}

pub(crate) fn device_active(st: &AppState) -> impl Fn(&str) -> bool { move |id| st.connect_devices.is_active(id) }

/// O que os apps de fora alcançam pelo Connect. Fora destes caminhos, o porteiro segue negando.
pub(crate) fn owns(path: &str) -> bool { is_mcp(path) || oauth::owns(path) }

fn is_mcp(path: &str) -> bool { path.strip_suffix('/').unwrap_or(path) == MCP_PATH }

/// A credencial do app, conferida no porteiro: o resto do servidor nunca a vê.
pub(crate) async fn admit(st: &Arc<AppState>, mut req: Request, next: Next) -> Response {
    let token = req.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer")).map(|(_, token)| token.trim().to_owned());
    req.headers_mut().remove(header::AUTHORIZATION);
    req.headers_mut().remove(header::COOKIE);
    if !is_mcp(req.uri().path()) { return next.run(req).await; }
    let caller = token.as_deref().and_then(|token| hangar_core::fs::off_runtime(|| st.outside_apps.verify(token, device_active(st))));
    let Some(caller) = caller else { return unauthorized(st, token.is_some()) };
    let id = caller.id.clone();
    req.extensions_mut().insert(caller);
    let (parts, body) = next.run(req).await.into_parts();
    // Desconectar corta também a resposta em curso.
    Response::from_parts(parts, Body::from_stream(body.into_data_stream().take_until(unlinked(st.clone(), id))))
}

/// Termina quando o app perde o acesso.
pub(crate) async fn unlinked(st: Arc<AppState>, id: String) {
    let mut changes = st.outside_apps.changes();
    while st.outside_apps.is_linked(&id, device_active(&st)) {
        if matches!(tokio::time::timeout(RECHECK, changes.changed()).await, Ok(Err(_))) { return; }
    }
}

/// Diz ao app onde se autorizar (RFC 9728): é por aqui que ele descobre o resto.
fn unauthorized(st: &AppState, presented: bool) -> Response {
    let mut response = json_response(StatusCode::UNAUTHORIZED, json!({"error": "invalid_token", "error_description": "autorize este app no Hangar"}));
    let origin = origin(st).unwrap_or_default();
    let error = if presented { ", error=\"invalid_token\"" } else { "" };
    if let Ok(value) = HeaderValue::from_str(&format!("Bearer resource_metadata=\"{origin}{}\"{error}", oauth::RESOURCE_METADATA)) {
        response.headers_mut().insert(header::WWW_AUTHENTICATE, value);
    }
    if !presented { st.outside_apps.noticed(); }
    response
}

fn refused(refusal: Refusal) -> Response {
    let (status, code, msg) = match refusal {
        Refusal::Unknown => (StatusCode::NOT_FOUND, "outside_app_unknown", "este app ou pedido não existe mais"),
        Refusal::Closed => (StatusCode::CONFLICT, "outside_app_window_closed", "abra a tela de conectar e tente de novo"),
        Refusal::Busy => (StatusCode::TOO_MANY_REQUESTS, "outside_app_busy", "há pedidos demais esperando"),
        Refusal::Empty => (StatusCode::UNPROCESSABLE_ENTITY, "outside_app_note_empty", "escreva o recado"),
        Refusal::TooLong => (StatusCode::UNPROCESSABLE_ENTITY, "outside_app_note_too_long", "recado grande demais"),
        Refusal::Io(error) => {
            tracing::warn!(code = "outside_apps_write_failed", %error, "apps de fora não gravados");
            (StatusCode::SERVICE_UNAVAILABLE, "outside_apps_write_failed", "não foi possível gravar os apps conectados")
        }
    };
    detail(status, code, msg, json!({}))
}

fn answer(done: Result<(), Refusal>) -> Response {
    match done { Ok(()) => json_response(StatusCode::OK, json!({"ok": true})), Err(refusal) => refused(refusal) }
}

/// O pedido é lido antes do `await`: o corpo dele não atravessa threads emprestado.
fn owner(st: &AppState, peer: SocketAddr, req: &Request) -> impl Future<Output = Result<(), Response>> + Send + use<> {
    st.edge().owner_only(peer, req, ("outside_apps_owner_only", "Só o dono conecta apps."))
}

async fn body<T: DeserializeOwned>(req: Request) -> Result<T, Response> {
    let raw = to_bytes(req.into_body(), 64 * 1024).await.unwrap_or_default();
    serde_json::from_slice(&raw).map_err(|_| detail(StatusCode::UNPROCESSABLE_ENTITY, "erro_corpo_invalido", "corpo inválido", json!({})))
}

/// Disco: fora da thread que atende a rede.
async fn apply(st: &Arc<AppState>, op: impl FnOnce(&Service) -> Result<(), Refusal> + Send + 'static) -> Response {
    let service = st.outside_apps.clone();
    answer(tokio::task::spawn_blocking(move || op(&service)).await.unwrap_or_else(|error| Err(Refusal::Io(std::io::Error::other(error)))))
}

/// `GET /api/outside-apps`; com `since`, espera o `rev` passar dele, até `WATCH_FOR`.
async fn list(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    if let Err(response) = owner(&st, peer, &req).await { return response; }
    let since = query_param(req.uri().query(), "since").and_then(|value| value.parse::<u64>().ok());
    if let Some(since) = since {
        let mut changes = st.outside_apps.changes();
        let _ = tokio::time::timeout(WATCH_FOR, changes.wait_for(|rev| *rev != since)).await;
    }
    json_response(StatusCode::OK, view(&st).await)
}

async fn view(st: &Arc<AppState>) -> Value {
    let view = st.outside_apps.view(device_active(st));
    let rows = st.list.snapshot().await.ok();
    let state = |session: &str| {
        if session.contains("::") { return "elsewhere"; }
        let Some(rows) = &rows else { return "unknown" };
        match rows.rows.iter().find(|row| row.name == session).map(|row| row.state.as_str()) {
            None => "closed",
            Some("working") => "working",
            Some("awaiting_input") => "asking",
            Some(_) => "done",
        }
    };
    let mut out = json!(view);
    for app in out["apps"].as_array_mut().into_iter().flatten() {
        for opened in app["opened"].as_array_mut().into_iter().flatten() {
            let delivered = opened["delivered"].is_string() && opened["delivered"] != opened["before"];
            let session = opened["session"].as_str().unwrap_or_default().to_owned();
            *opened = json!({"session": session, "at": opened["at"], "state": state(&session), "delivered": delivered});
        }
    }
    let status = st.connect_supervisor.status();
    out["address"] = json!(status.host.as_ref().filter(|_| status.running).map(|host| format!("https://{host}{MCP_PATH}")));
    out["fault"] = json!(st.outside_apps.fault().is_some());
    out
}

/// `GET /api/outside-apps/{id}/history`: o que o app fez, da mais nova à mais velha; `before` é o `id` da última já mostrada.
async fn history(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(id): Path<String>, req: Request) -> Response {
    if let Err(response) = owner(&st, peer, &req).await { return response; }
    let before = query_param(req.uri().query(), "before").and_then(|value| value.parse::<u64>().ok());
    let mut items = match st.outside_apps.history(&id, before, HISTORY_PAGE + 1) { Ok(items) => items, Err(refusal) => return refused(refusal) };
    let more = items.len() > HISTORY_PAGE;
    items.truncate(HISTORY_PAGE);
    json_response(StatusCode::OK, json!({"items": items, "more": more}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Open { app: String, id: String }

async fn open(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    if let Err(response) = owner(&st, peer, &req).await { return response; }
    let asked: Open = match body(req).await { Ok(asked) => asked, Err(response) => return response };
    if origin(&st).is_none() {
        return detail(StatusCode::CONFLICT, "outside_apps_need_connect", "ligue o Hangar Connect para apps de fora chegarem a este computador", json!({}));
    }
    answer(st.outside_apps.open_window(&asked.app, &asked.id))
}

/// Só a janela `id`: a que outro aparelho abriu depois continua.
async fn close(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(id): Path<String>, req: Request) -> Response {
    if let Err(response) = owner(&st, peer, &req).await { return response; }
    st.outside_apps.close_window(&id);
    answer(Ok(()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Decide { decision: Decision }

async fn decide(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(id): Path<String>, req: Request) -> Response {
    if let Err(response) = owner(&st, peer, &req).await { return response; }
    let by = req.extensions().get::<DeviceCaller>().map(|device| device.id.clone());
    let asked: Decide = match body(req).await { Ok(asked) => asked, Err(response) => return response };
    answer(st.outside_apps.decide(&id, asked.decision, by))
}

async fn disconnect(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(id): Path<String>, req: Request) -> Response {
    if let Err(response) = owner(&st, peer, &req).await { return response; }
    apply(&st, move |service| service.disconnect(&id)).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Leave {
    text: String,
    /// A sessão de outra máquina que mandou (`servidor::sessao`); sem ela, foi a pessoa.
    #[serde(default)]
    from: Option<String>,
}

async fn leave_note(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(id): Path<String>, req: Request) -> Response {
    if let Err(response) = owner(&st, peer, &req).await { return response; }
    let asked: Leave = match body(req).await { Ok(asked) => asked, Err(response) => return response };
    apply(&st, move |service| service.leave_note(&id, &asked.text, asked.from.as_deref()).map(drop)).await
}

async fn remove_note(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path((id, note)): Path<(String, String)>, req: Request) -> Response {
    if let Err(response) = owner(&st, peer, &req).await { return response; }
    apply(&st, move |service| service.remove_note(&id, &note)).await
}
