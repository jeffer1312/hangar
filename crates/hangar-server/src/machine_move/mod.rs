//! Continuar a sessão em outra máquina (#788): o lado que manda (`outgoing`), o que recebe (`incoming`),
//! a prévia e a trava que impede reviver a sessão enquanto ela pode estar na outra.
use std::path::{Path, PathBuf};

use axum::http::{Method, StatusCode};
use axum::response::Response;
use hangar_machine_move::record::RecordError;
use serde_json::Value;

use crate::session_open::OpenError;

pub mod guard;
pub mod incoming;
pub mod outgoing;
pub mod preview;

/// Nomes dentro do `tar` do pacote, os mesmos nas duas pontas.
pub const PACKAGE_MANIFEST: &str = "manifest.json";
pub const PACKAGE_BUNDLE: &str = "repo.bundle";
/// Pasta da conversa no pacote; dentro dela, os nomes do `portable::collect`.
pub const PACKAGE_CONVERSATION: &str = "conversation";

/// `~/.hangar/machine-moves`: os registros de A; os de B ficam em `incoming/`.
pub fn records_dir(home: &Path) -> PathBuf { home.join(".hangar").join("machine-moves") }

/// Pacote e extração em disco: `/tmp` costuma ser memória, e o pacote vai a 100 MiB.
pub fn cache_dir(home: &Path) -> PathBuf { home.join(".cache").join("hangar").join("machine-moves") }

/// Registro concluído ou desfeito, dos dois lados, fica este tempo para a tela, a consulta da outra ponta e o diário.
pub(crate) const KEEP_SECS: f64 = 7.0 * 24.0 * 3600.0;

pub(crate) fn now() -> f64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64()) }

/// A resposta das rotas: recusa sai como a da abertura, com o código no diário.
pub(crate) fn reply(result: Result<(StatusCode, Value), OpenError>) -> Response {
    match result {
        Ok((status, body)) => crate::session_write::json_response(status, body),
        Err(error) => crate::session_open::server::reply(&error),
    }
}

pub(crate) fn record_error(error: RecordError) -> OpenError {
    let status = if matches!(error, RecordError::BadId) { 422 } else { 500 };
    OpenError::new(status, error.code(), error.to_string())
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
