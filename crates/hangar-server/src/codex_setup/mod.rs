//! As rotas do preparo do Codex e a ligação dele com o estado; o resto é do `hangar-harness-setup`, reexportado no mesmo caminho.
pub use hangar_harness_setup::codex_setup::*;
pub mod options_http;
pub(crate) mod personal_hooks_http;
pub(crate) mod service_binding;
