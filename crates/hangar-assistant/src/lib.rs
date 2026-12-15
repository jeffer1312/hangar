//! O Assistente: conversa, cartões, rodadas e configuração guardados em `~/.hangar/assistant/`.
#![forbid(unsafe_code)]

mod dispatcher;
mod error;
pub mod prompt;
mod schedule;
mod store;

pub use dispatcher::{DispatchHandle, Dispatcher, Host, HostFuture};
pub use error::Error;
pub use schedule::{Next, next_round};
pub use store::{Store, store_path};
