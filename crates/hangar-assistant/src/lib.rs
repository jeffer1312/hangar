//! O Assistente: conversa, cartões, rodadas e configuração guardados em `~/.hangar/assistant/`.
#![forbid(unsafe_code)]

mod error;
mod store;

pub use error::Error;
pub use store::{Store, store_path};
