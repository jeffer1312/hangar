//! `/mcp/call/`: o MCP da identidade limitada da ligação. Só desta máquina e só com o token da ligação aberta;
//! o bearer do dono e o de uma rodada não valem aqui, e o da ligação não vale no `/mcp/` nem no `/mcp/assistant/`.
//! Cada pedido passa pela conferência de `hangar_mcp_stdio::call` antes de seguir: a ligação com o dono vai ao MCP
//! do Assistente com o token da rodada dela, sem o `owner_request`; o recado e a ligação sem rodada vão a um MCP
//! sem ferramentas. O fim da ligação corta o pedido em voo, antes da resposta ou no meio do corpo dela.
use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use futures_util::StreamExt as _;
use hangar_mcp_stdio::call::{Mode, Screened, filter_listing, initializes, lists_tools, screen};
use rmcp::model::{ServerCapabilities, ServerConfig};
use rmcp::ServerHandler;
use tokio::sync::watch;
use tower_service::Service as _;

use crate::routes::AppState;

pub(crate) const PATH: &str = "/mcp/call/";
const ASSISTANT: &str = "/mcp/assistant/";
/// Teto do pedido do motor e da lista de ferramentas que volta.
const MAX_BODY: usize = 4 << 20;

/// O MCP da ligação que não alcança o Assistente: responde o handshake e lista nada.
#[derive(Clone)]
struct Silent;

impl ServerHandler for Silent {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }
}

#[derive(Clone)]
struct Upstream {
    assistant: Router,
    silent: Router,
}

/// `/mcp/call` e `/mcp/call/`. `assistant` é o roteador do `/mcp/assistant/` (`assistant::mcp::router`).
pub fn router(st: Arc<AppState>, assistant: Router) -> Router {
    let silent = Router::new().route_service(PATH, crate::mcp::service(Silent));
    let upstream = Arc::new(Upstream { assistant, silent });
    Router::new().route("/mcp/call", any(handle)).route(PATH, any(handle)).with_state((st, upstream))
}

fn refusal(status: StatusCode) -> Response {
    let detail = if status == StatusCode::FORBIDDEN { r#"{"detail":"so na maquina do backend"}"# } else { r#"{"detail":"unauthorized"}"# };
    (status, [("content-type", "application/json")], detail).into_response()
}

fn unreadable_listing() -> Response {
    (StatusCode::BAD_GATEWAY, [("content-type", "application/json")], r#"{"detail":"lista de ferramentas ilegível"}"#).into_response()
}

/// Acorda quando a ligação acaba: ninguém manda valor, só o remetente solto pela revogação fecha o canal.
async fn call_ended(mut end: watch::Receiver<()>) {
    while end.changed().await.is_ok() {}
}

/// O corpo da resposta, que para no fim da ligação.
fn until_ended(body: Body, end: watch::Receiver<()>) -> Body {
    Body::from_stream(body.into_data_stream().take_until(call_ended(end)))
}

async fn handle(State((st, upstream)): State<(Arc<AppState>, Arc<Upstream>)>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request)
    -> Response {
    let (client_ip, _) = st.cfg.trusted.resolve(peer.ip(), req.headers());
    if !client_ip.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback()) {
        return refusal(StatusCode::FORBIDDEN);
    }
    let token = req.headers().get(header::AUTHORIZATION).and_then(|v| v.as_bytes().strip_prefix(b"Bearer ")).unwrap_or_default();
    let Some(grant) = st.agent_call.grant_for(token) else { return refusal(StatusCode::UNAUTHORIZED) };
    let (mut parts, body) = req.into_parts();
    let Ok(body) = to_bytes(body, MAX_BODY).await else {
        return (StatusCode::PAYLOAD_TOO_LARGE, [("content-type", "application/json")], r#"{"detail":"pedido grande demais"}"#).into_response();
    };
    let post = parts.method == Method::POST;
    let listing = post && lists_tools(&body);
    let initialize = post && initializes(&body);
    let body = if post {
        match screen(grant.mode, &body) {
            Screened::Forward(body) => body,
            Screened::Refused(answer) => return hangar_core::http::json_response(StatusCode::OK, answer),
            Screened::Unanswered => return StatusCode::ACCEPTED.into_response(),
        }
    } else {
        body.to_vec()
    };
    // O token da rodada nunca sai do servidor: o motor só tem o da ligação.
    let (mut target, path) = match grant.round.as_deref().filter(|_| grant.mode == Mode::Owner) {
        Some(round) => match HeaderValue::from_str(&format!("Bearer {round}")) {
            Ok(bearer) => {
                parts.headers.insert(header::AUTHORIZATION, bearer);
                (upstream.assistant.clone(), ASSISTANT)
            }
            Err(_) => return refusal(StatusCode::UNAUTHORIZED),
        },
        None => {
            parts.headers.remove(header::AUTHORIZATION);
            (upstream.silent.clone(), PATH)
        }
    };
    parts.uri = axum::http::Uri::from_static(path);
    parts.headers.remove(header::CONTENT_LENGTH);
    // O `Router` está sempre pronto: o `poll_ready` dele não espera nada.
    let response = tokio::select! {
        biased;
        () = call_ended(grant.ended.clone()) => return refusal(StatusCode::UNAUTHORIZED),
        response = target.call(Request::from_parts(parts, Body::from(body))) => {
            let Ok(response) = response;
            response
        }
    };
    if initialize && response.status().is_success() {
        grant.mark_ready();
    }
    let (mut parts, body) = response.into_parts();
    let body = until_ended(body, grant.ended.clone());
    // Resposta de erro (a sessão que o SDK não conhece, por exemplo) não traz lista e segue igual.
    if !listing || !parts.status.is_success() {
        return Response::from_parts(parts, body);
    }
    let Ok(body) = to_bytes(body, MAX_BODY).await else { return unreadable_listing() };
    let Some(listing) = filter_listing(grant.mode, &String::from_utf8_lossy(&body)) else { return unreadable_listing() };
    parts.headers.remove(header::CONTENT_LENGTH);
    Response::from_parts(parts, Body::from(listing))
}
