//! Continuar a sessão em outra máquina: o lado que manda (`outgoing`), o que recebe (`incoming`),
//! a prévia e a trava que impede reviver a sessão enquanto ela pode estar na outra.
use axum::http::{Method, StatusCode};
use axum::response::Response;
use serde_json::Value;

use crate::session_open::OpenError;

pub use hangar_runtime::machine_move::guard;
pub mod incoming;
pub mod outgoing;
pub mod preview;

pub use hangar_machine_move::{PACKAGE_BUNDLE, PACKAGE_CONVERSATION, PACKAGE_MANIFEST, cache_dir, now, record_error, records_dir};

/// A resposta das rotas: recusa sai como a da abertura, com o código no diário.
pub(crate) fn reply(result: Result<(StatusCode, Value), OpenError>) -> Response {
    match result {
        Ok((status, body)) => crate::session_write::json_response(status, body),
        Err(error) => crate::session_open::server::reply(&error),
    }
}

/// O pedido vem de uma sessão (tool do MCP, `hangar-send` ou cabeçalho de identidade), não da tela do dono: a
/// compartilhada não muda de máquina por ele.
pub(crate) fn from_agent(headers: &axum::http::HeaderMap) -> bool {
    let agent = headers.get(axum::http::header::USER_AGENT).and_then(|value| value.to_str().ok()).unwrap_or_default();
    crate::mcp::identity::presented(headers) || agent.starts_with("hangar-send") || agent.starts_with("hangar-mcp")
}

/// As rotas de A e de B que o Rust atende sem repassar (`owned_routes`).
pub(crate) fn matches(method: &Method, path: &str) -> bool {
    let id = |s: &str| !s.is_empty() && !s.contains('/');
    if let Some(tail) = path.strip_prefix("/api/sessions/").and_then(|rest| rest.split_once('/')).filter(|(name, _)| id(name)).map(|(_, tail)| tail) {
        return matches!((method.as_str(), tail), ("POST" | "DELETE", "move") | ("GET", "move/preview"));
    }
    if let Some(rest) = path.strip_prefix("/api/machine-moves/") && !rest.starts_with("incoming") {
        return match rest.split_once('/') {
            None => id(rest) && *method == Method::GET,
            Some((move_id, "back")) => id(move_id) && *method == Method::POST,
            _ => false,
        };
    }
    let Some(rest) = path.strip_prefix("/api/machine-moves/incoming") else { return false };
    let id = |s: &str| !s.is_empty() && !s.contains('/');
    match rest.strip_prefix('/') {
        None => rest.is_empty() && *method == Method::POST,
        Some(tail) => match tail.split_once('/') {
            None => id(tail) && *method == Method::GET,
            Some((name, action)) => id(name) && matches!((method.as_str(), action), ("PUT", "package") | ("POST", "open" | "commit" | "abort")),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_outgoing_routes_are_known_and_nothing_else() {
        assert!(matches(&Method::GET, "/api/sessions/s1/move/preview"));
        assert!(matches(&Method::POST, "/api/sessions/s1/move"));
        assert!(matches(&Method::DELETE, "/api/sessions/s1/move"));
        assert!(matches(&Method::GET, "/api/machine-moves/m1"));
        assert!(matches(&Method::POST, "/api/machine-moves/m1/back"));
        assert!(!matches(&Method::GET, "/api/sessions/s1/move"));
        assert!(!matches(&Method::POST, "/api/sessions/s1/conta"));
        assert!(!matches(&Method::GET, "/api/machine-moves/m1/back"));
        assert!(!matches(&Method::DELETE, "/api/machine-moves/m1"));
    }

    #[test]
    fn the_incoming_routes_are_known_and_nothing_else() {
        assert!(matches(&Method::POST, "/api/machine-moves/incoming"));
        assert!(matches(&Method::GET, "/api/machine-moves/incoming/m1"));
        assert!(matches(&Method::PUT, "/api/machine-moves/incoming/m1/package"));
        for action in ["open", "commit", "abort"] {
            assert!(matches(&Method::POST, &format!("/api/machine-moves/incoming/m1/{action}")));
        }
        assert!(!matches(&Method::GET, "/api/machine-moves/incoming"));
        assert!(!matches(&Method::POST, "/api/machine-moves/incoming/m1/package"));
        assert!(!matches(&Method::POST, "/api/machine-moves/incoming//open"));
        assert!(!matches(&Method::GET, "/api/machine-moves/incoming/m1/x/y"));
    }
}
