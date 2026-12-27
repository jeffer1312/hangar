//! As rotas da saúde e da instalação dos harnesses; o resto é do `hangar-harness-setup`, reexportado no mesmo caminho.
pub use hangar_harness_setup::harness_setup::*;
pub mod http;
pub mod routing;

/// `spawn_optional_skills` com o ambiente e a integração do Codex deste servidor.
pub fn sync_optional_skills_async(state: &crate::routes::AppState) {
    spawn_optional_skills(state.accounts.env.clone(), state.codex_setup.get().and_then(|r| r.as_ref().ok()).cloned());
}
