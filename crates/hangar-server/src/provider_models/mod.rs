//! As rotas de modelo e o OpenCode; o resto é do `hangar-accounts-service`, reexportado no mesmo caminho.
pub use hangar_accounts_service::provider_models::*;
mod opencode;
pub use hangar_runtime::provider_models::opencode_list;
pub(crate) use opencode::{catalog as opencode_catalog, hangar_folder as opencode_folder};
mod routes;
pub(crate) use routes::{antigravity_catalog, install_endpoint, kimi_working};
pub use routes::{allowed_method, catalog_request, inbox_http_request, matches, serve};

#[cfg(test)]
mod route_tests;
