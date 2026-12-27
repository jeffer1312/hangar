//! Reserva pré-aquecida do Claude sem terminal: enquanto a tela de nova conversa está aberta, um
//! `claude -p` já sobe no cano, sem sidecar (fica fora da lista), e a abertura o adota no envio.
//! Passa pelo lançador único: `resolve_open`, o começo da abertura (`open::prepare_account`) e a
//! subida do cano sem sessão registrada (`gateway::spawn_unregistered`). Plano:
//! `docs/superpowers/plans/2026-10-22-reserva-pre-aquecida-claude.md`.
pub mod http;
pub mod launcher;
pub use hangar_runtime::prewarm::{plan, store};
#[cfg(test)]
mod tests;

pub use launcher::ServerLauncher;
pub use plan::*;
pub use store::{Reserve, Store, Ticket};
