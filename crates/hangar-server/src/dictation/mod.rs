//! Organização opcional do ditado, independente da transcrição e da conversa de destino.
pub use hangar_accounts_service::dictation::{catalog, context, process};
pub mod guards;
pub mod harness;
pub mod model;
pub mod prompts;
pub mod references;
pub mod rename_suggestion;
pub mod routes;
pub mod service;
pub mod target;
pub(crate) mod timing;

pub mod http;
mod http_body;
