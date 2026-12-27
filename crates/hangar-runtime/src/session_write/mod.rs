//! Quem atende uma escrita na sessão; as rotas ficam no servidor.
pub use hangar_interaction_policy::answer;
pub use hangar_session_base::session_write::table;
pub mod route;

pub use route::{Write, enter_then_find, route_write};
pub use table::{Owner, Provider, WriteRoute, decide};
