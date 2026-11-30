// crates/hangar-server/src/search/http.rs
//! `GET /api/search?q=`: o dono, e o convidado com login só nas conversas de pasta dentro da dele.
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::Response;
use serde_json::json;

use crate::routes::{AppState, cors, gate, pass, route_failed};
use crate::session_write::{detail_body, json_response};

/// Quantas conversas a busca considerou; o corpo segue sendo a lista, que a voz espera.
const CONVERSATIONS: &str = "x-hangar-conversations";

pub async fn route(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (forward, owner) = match gate(&st, peer, &req).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    let guest = if owner { None } else { req.extensions().get::<crate::login_guests::gate::Login>().map(|login| login.guest.clone()) };
    if (!owner && guest.is_none()) || req.method() != Method::GET {
        return pass(&st, req, &forward).await;
    }
    // Parâmetro repetido: vale o último, como no FastAPI.
    let query: HashMap<String, String> = form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).into_owned().collect();
    let q = query.get("q").cloned().unwrap_or_default();
    let mut resp = match live_names(&st).await {
        Err(code) => json_response(StatusCode::SERVICE_UNAVAILABLE,
            detail_body("erro_lista_indisponivel", "a lista de sessões está indisponível", json!({"detalhe": code}))),
        Ok(live) => {
            let index = st.search.clone();
            let store = st.login_guests.store.clone();
            let shown = guest.is_none();
            match tokio::task::spawn_blocking(move || super::hits::as_viewer(&store, guest.as_ref(),
                |viewer| super::hits::search_counted_in(&index, &q, &live, super::hits::MAX_HITS, viewer))).await {
                Ok(Ok((hits, considered))) => {
                    let mut resp = json_response(StatusCode::OK, json!(hits));
                    // A contagem é de todas as conversas da máquina: o convidado não a recebe.
                    if shown { resp.headers_mut().insert(CONVERSATIONS, HeaderValue::from(considered)); }
                    resp
                }
                Ok(Err(code)) => json_response(StatusCode::SERVICE_UNAVAILABLE,
                    detail_body("erro_busca_contas", "as contas Claude não puderam ser lidas", json!({"detalhe": code}))),
                Err(_) => return route_failed(&st, req.headers(), "rust.search_failed", "", "search_panic", "a busca caiu no servidor"),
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
pub(crate) async fn live_names(st: &AppState) -> Result<HashMap<String, String>, &'static str> {
    let produced = st.list.snapshot().await.map_err(|e| e.code)?;
    Ok(produced.rows.iter()
        .filter_map(|row| Some((crate::list::discover::real(row.jsonl.as_deref()?), row.name.clone())))
        .collect())
}
