//! Rotas `/api/music/*`, todas só do dono (`Edge::owner_only`); o convidado é recusado antes, mesmo com o
//! token do dono no pedido.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::{ConnectInfo, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Router;
use hangar_core::auth::query_param;
use hangar_core::edge::Edge;
use hangar_core::guest::{caller, Caller};
use hangar_core::http::{detail, json_response};
use serde::Deserialize;
use serde_json::json;

use crate::model::{code, Art, Command, MusicError, MusicState, PlayerId};
use crate::service::MusicService;

/// Recusa do convidado, que nunca controla a música da máquina do dono.
const OWNER_ONLY: (&str, &str) = ("music_owner_only", "só o dono controla a música desta máquina");
const STATE: &str = "/api/music/state";
const COMMAND: &str = "/api/music/command";
const ACTIVE: &str = "/api/music/active";
const ART: &str = "/api/music/art";
/// Caminho e método de cada rota; 404, 405 e barra final saem daqui pelo mecanismo comum.
const ROUTES: &[(&str, &str)] = &[(STATE, "GET"), (COMMAND, "POST"), (ACTIVE, "PUT"), (ART, "GET")];
const BODY_LIMIT: usize = 64 * 1024;
/// O `?v=art_key` quebra o cache do cliente quando a capa muda: a mesma URL pode durar. Sem ele, a URL é a mesma para
/// toda faixa.
const ART_CACHE: &str = "private, max-age=86400";
const ART_NO_CACHE: &str = "private, no-store";
const NO_ART: &str = "music_no_art";

/// O caminho é uma rota da música, com ou sem a barra final e em qualquer método (os recusados também são
/// respondidos aqui).
pub fn owns_path(path: &str) -> bool {
    let path = path.strip_suffix('/').unwrap_or(path);
    ROUTES.iter().any(|(route, _)| *route == path)
}

pub(crate) struct Ctx {
    pub(crate) edge: Edge,
    pub(crate) service: Arc<MusicService>,
}

type Peer = Result<ConnectInfo<SocketAddr>, axum::extract::rejection::ExtensionRejection>;

/// As rotas do dono, para o servidor montar.
pub fn router<S: Clone + Send + Sync + 'static>(edge: Edge, service: Arc<MusicService>) -> Router<S> {
    let ctx = Arc::new(Ctx { edge, service });
    ROUTES
        .iter()
        .fold(Router::new(), |router, (path, _)| {
            router.route(path, axum::routing::any(owner)).route(&format!("{path}/"), axum::routing::any(owner))
        })
        .with_state(ctx)
}

async fn owner(State(ctx): State<Arc<Ctx>>, peer: Peer, request: Request) -> Response {
    if let Some(response) = hangar_core::http_cors::preflight(request.method(), request.headers()) {
        return response;
    }
    let mut origin = HeaderMap::new();
    if let Some(value) = request.headers().get(header::ORIGIN) {
        origin.insert(header::ORIGIN, value.clone());
    }
    let mut response = owner_reply(&ctx, peer.ok().map(|peer| peer.0), request).await;
    hangar_core::http_cors::apply(&origin, &mut response);
    response
}

pub(crate) async fn owner_reply(ctx: &Ctx, peer: Option<SocketAddr>, request: Request) -> Response {
    // O porteiro pode deixar o convidado passar com o token do dono no pedido: aqui ele nunca entra.
    if hangar_core::edge::on_guest_port(&request) || matches!(caller(&request), Some(Caller::Guest(_))) {
        return detail(StatusCode::FORBIDDEN, OWNER_ONLY.0, OWNER_ONLY.1, json!({}));
    }
    let socket = peer.unwrap_or_else(|| SocketAddr::from(([0, 0, 0, 0], 0)));
    if let Err(response) = ctx.edge.owner_only(socket, &request, OWNER_ONLY).await {
        return response;
    }
    let path = hangar_core::http::uvicorn_path(request.uri().path());
    let decision = hangar_core::http_contract::resolve(ROUTES, request.method().as_str(), &path);
    let (_, https) = ctx.edge.trusted.resolve(socket.ip(), request.headers());
    if let Some(response) =
        hangar_core::http_route_response::response(&decision, request.method(), request.uri(), request.headers(), https, "")
    {
        return response;
    }
    let query = request.uri().query().unwrap_or_default().to_owned();
    let method = request.method().clone();
    let body = match axum::body::to_bytes(request.into_body(), BODY_LIMIT).await {
        Ok(body) => body,
        Err(_) => return invalid("corpo grande demais ou ilegível"),
    };
    handle(&ctx.service, &method, &path, &query, &body).await
}

#[derive(Deserialize)]
struct CommandBody {
    player: Option<PlayerId>,
    #[serde(flatten)]
    command: Command,
}

#[derive(Deserialize)]
struct ActiveBody {
    player: PlayerId,
}

/// Uma rota do dono, já autorizada e conferida contra `ROUTES`.
pub(crate) async fn handle(service: &Arc<MusicService>, method: &Method, path: &str, query: &str, body: &[u8]) -> Response {
    match (method.clone(), path) {
        (Method::GET, STATE) => state(service.state().await),
        (Method::POST, COMMAND) => match serde_json::from_slice::<CommandBody>(body) {
            Ok(body) => state(service.command(body.player, body.command).await),
            Err(error) => invalid(&format!("comando inválido: {error}")),
        },
        (Method::PUT, ACTIVE) => match serde_json::from_slice::<ActiveBody>(body) {
            Ok(body) => state(service.set_manual(body.player).await),
            Err(error) => invalid(&format!("player inválido: {error}")),
        },
        (Method::GET, ART) => {
            let Some(player) = query_param(Some(query), "player").filter(|p| !p.is_empty()) else {
                return invalid("falta o player da capa");
            };
            let version = query_param(Some(query), "v");
            match service.art(&PlayerId(player), version.as_deref()).await {
                Ok(Some(art)) => image(art, if version.is_some() { ART_CACHE } else { ART_NO_CACHE }),
                Ok(None) => detail(StatusCode::NOT_FOUND, NO_ART, "o player não tem capa", json!({})),
                // A capa de quem não existe é só uma imagem que não há.
                Err(error) if error.code == code::NO_PLAYER => detail(StatusCode::NOT_FOUND, error.code, &error.msg, json!({})),
                Err(error) => failure(&error),
            }
        }
        // `ROUTES` já respondeu o resto: só chega aqui rota da tabela sem braço.
        _ => detail(StatusCode::NOT_FOUND, "erro_nao_encontrado", "rota de música desconhecida", json!({})),
    }
}

fn image(art: Art, cache: &'static str) -> Response {
    let mut response = (StatusCode::OK, art.bytes).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(art.mime));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    response
}

/// O `MusicState` vai por referência: o serviço o guarda em `Arc`.
fn state(result: Result<Arc<MusicState>, MusicError>) -> Response {
    match result.and_then(|state| serde_json::to_value(&*state).map_err(|e| MusicError::unavailable(e.to_string()))) {
        Ok(value) => json_response(StatusCode::OK, value),
        Err(error) => failure(&error),
    }
}

fn failure(error: &MusicError) -> Response {
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
    detail(status, error.code, &error.msg, json!({}))
}

fn invalid(msg: &str) -> Response {
    detail(StatusCode::UNPROCESSABLE_ENTITY, code::INVALID_COMMAND, msg, json!({}))
}

#[cfg(test)]
mod tests;
