//! Hangar Connect sem o servidor: configuração, binário do Caddy, ligação, aparelhos, túnel e supervisão do túnel e do Caddy.
//! Rota e porteiro (`AppState`, `Request`) ficam no `hangar-server`, que só liga este crate.
#![deny(unsafe_code)]

use axum::http::StatusCode;

pub mod account_devices;
pub mod binaries;
pub mod certificate;
pub mod config;
pub mod devices;
pub mod guests;
pub mod inbox;
pub mod peers;
pub mod preview;
pub mod state;
// `prctl` no filho (Linux) e `kill` do grupo (Unix).
#[allow(unsafe_code)]
pub mod supervisor;
pub mod tunnel;

pub const CONNECT_PORT: u16 = 8768;
pub const GUEST_PORT: u16 = 8766;
pub const WEBHOOK_PORT: u16 = 8770;

/// Falha com código: vira resposta HTTP, e o `msg` aparece em `error` de `GET /api/connect`.
#[derive(Clone, Debug)]
pub struct ConnectError {
    pub status: StatusCode,
    pub code: &'static str,
    pub msg: String,
}

impl ConnectError {
    pub fn new(status: StatusCode, code: &'static str, msg: impl Into<String>) -> Self {
        Self { status, code, msg: msg.into() }
    }
}
