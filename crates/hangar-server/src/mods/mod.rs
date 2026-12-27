//! Interface dos mods do Claude Code no Hangar: estado, modelo, tela e cliques vivem em `hangar-mods`;
//! aqui ficam as pontes HTTP e de terminal ligadas ao `AppState`.
pub use hangar_mods::{click, model, screen, state, surface, tree};
pub mod bridge;
pub(crate) mod http;
pub mod routes;
pub use hangar_runtime::mods::terminal;
pub use hangar_session_base::plugin_token as token;
