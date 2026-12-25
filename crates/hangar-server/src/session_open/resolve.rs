//! Reúne as regras que o servidor usa na abertura e em seus demais fluxos.
pub use hangar_session_open_policy::{
    CodexCatalogError, CodexLogin, CreatorFacts, OpenCaller, OpenFacts, ProviderCatalog, Resolved,
    ServerDefaults, choose_provider, creator_codex_mode, creator_mode, fit_name, folder_pattern,
    resolve_open, valid_model,
};
#[cfg(test)]
pub(crate) use hangar_session_open_policy::folder_base;
