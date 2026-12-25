//! Os cabeçalhos com que uma sessão se identifica; quem os resolve é o MCP do servidor.
use axum::http::HeaderMap;

/// O valor sem espaços nas pontas; vazio conta como ausente.
pub fn header<'h>(headers: &'h HeaderMap, name: &str) -> Option<&'h [u8]> {
    headers.get(name).map(|v| v.as_bytes().trim_ascii()).filter(|v| !v.is_empty())
}

/// Quem chama mandou algum cabeçalho de identidade; sem nenhum é cliente com o bearer do dono.
pub fn presented(headers: &HeaderMap) -> bool {
    ["x-hangar-voice", "x-hangar-key", "x-hangar-pane", "x-hangar-session"].iter().any(|name| header(headers, name).is_some())
}
