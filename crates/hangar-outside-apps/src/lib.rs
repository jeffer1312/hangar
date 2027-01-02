//! Apps de fora (Muse, ChatGPT, Claude, Grok…) que a pessoa liga ao Hangar pelo MCP: o pedido de ligação com código,
//! a credencial de cada app, os recados deixados para ele e as sessões que ele abriu. Sem HTTP: as rotas são do servidor.
mod history;
pub mod oauth;
pub mod service;
mod state;

pub use history::{Action, Deed};
pub use service::{Authorize, Browser, Caller, Decision, Refusal, Service, Tokens, View};
pub use state::{Note, Opened};
