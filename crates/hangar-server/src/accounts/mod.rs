//! As rotas das contas; o resto é do `hangar-accounts-service`, reexportado no mesmo caminho.
pub use hangar_accounts_service::accounts::*;
pub(crate) mod antigravity_routes;
mod credential_routes;
mod login_browser_routes;
pub mod http;
pub mod order_routes;
mod quota_routes;
pub(crate) mod release;
