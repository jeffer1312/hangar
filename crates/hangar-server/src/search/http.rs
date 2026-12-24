// crates/hangar-server/src/search/http.rs
//! `GET /api/search?q=`: o dono, e o convidado com login só nas conversas de pasta dentro da dele.
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::Response;
use serde_json::json;

use super::host::{Admitted, Host};
use hangar_core::edge::route_failed;
use hangar_core::http::{cors, detail_body, json_response};

/// Quantas conversas a busca considerou; o corpo segue sendo a lista, que a voz espera.
const CONVERSATIONS: &str = "x-hangar-conversations";

pub async fn route(State(host): State<Arc<dyn Host>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let Admitted { req, guest } = match host.admit(peer, req, Method::GET).await { Ok(admitted) => admitted, Err(response) => return response };
    // Parâmetro repetido: vale o último, como no FastAPI.
    let query: HashMap<String, String> = form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).into_owned().collect();
    let q = query.get("q").cloned().unwrap_or_default();
    let mut resp = match live_names(&*host).await {
        Err(code) => json_response(StatusCode::SERVICE_UNAVAILABLE,
            detail_body("erro_lista_indisponivel", "a lista de sessões está indisponível", json!({"detalhe": code}))),
        Ok(live) => {
            let index = host.machine().index;
            let shown = guest.is_none();
            match tokio::task::spawn_blocking(move || super::hits::as_viewer(guest.as_deref(),
                |viewer| super::hits::search_counted_in(&index, &q, &live, super::hits::MAX_HITS, viewer))).await {
                Ok(Ok((hits, considered))) => {
                    let mut resp = json_response(StatusCode::OK, json!(hits));
                    // A contagem é de todas as conversas da máquina: o convidado não a recebe.
                    if shown { resp.headers_mut().insert(CONVERSATIONS, HeaderValue::from(considered)); }
                    resp
                }
                Ok(Err(code)) => json_response(StatusCode::SERVICE_UNAVAILABLE,
                    detail_body("erro_busca_contas", "as contas Claude não puderam ser lidas", json!({"detalhe": code}))),
                Err(_) => return route_failed(&host.diag(), req.headers(), "rust.search_failed", "", "search_panic", "a busca caiu no servidor"),
            }
        }
    };
    cors(req.headers(), resp.headers_mut());
    if resp.headers().contains_key(header::ACCESS_CONTROL_EXPOSE_HEADERS) {
        resp.headers_mut().insert(header::ACCESS_CONTROL_EXPOSE_HEADERS, HeaderValue::from_static("ETag, X-Hangar-Conversations"));
    }
    resp
}

/// realpath do transcript → nome de cada sessão viva, relido a cada pedido (nome não é identidade).
pub(crate) async fn live_names(host: &dyn Host) -> Result<HashMap<String, String>, &'static str> {
    Ok(host.live_sessions().await?.into_iter().map(|row| (hangar_core::fs::real_text(&row.jsonl), row.name)).collect())
}
