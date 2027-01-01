//! Continuar a sessão em outra máquina: o lado que manda (`outgoing`), o que recebe (`incoming`),
//! a prévia e a trava que impede reviver a sessão enquanto ela pode estar na outra.
use axum::http::StatusCode;
use axum::response::Response;
use serde_json::Value;

use crate::session_open::OpenError;

pub use hangar_runtime::machine_move::guard;
pub mod incoming;
pub mod outgoing;
pub mod preview;
pub(crate) mod ssh;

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
