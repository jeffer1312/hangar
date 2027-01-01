//! Regras que transformam um pedido de abertura em uma configuração de sessão.
#![forbid(unsafe_code)]

mod description;
mod model;
pub mod model_catalog;
mod names;
mod quota;
mod resolve;

pub use model::{
    Account, AccountSource, AgentProvider, BENCH_OPEN_REFUSED, BENCH_OWNER_ONLY, BenchEnv, ChangeReason, ClaudeCustomizations, Defaults, OpenError,
    PermissionMode, SPEC_VERSION, ServiceTier, SessionChange, SessionOpenRequest, SessionOptions,
    SessionSpec, Surface, WorktreeSpec,
};
pub use description::{DESCRIPTION_MAX_CHARS, DescriptionTooLong, fit_description_suggestion, normalize_description};
pub use names::{sanitize_session_name, scheduled_base};
pub use quota::{FULL_PCT, LOGIN_SPENT_S, SpentAccounts, SpentMark};
pub use resolve::{
    CodexCatalogError, CodexLogin, CreatorFacts, GUEST_MODE_REFUSED, OpenCaller, OpenFacts, ProviderCatalog, Resolved,
    ServerDefaults, antigravity_default, check_effort, choose_provider, creator_codex_mode, creator_mode, fit_name, folder_base,
    folder_pattern, known_config_dir, provider_catalog, Login, charged_by_key, decided_provider, resolve_open, task_provider, valid_model, valid_model_of,
};

/// A recusa da criação, da reabertura e da troca quando `supports_ultrafast` diz não.
pub const ULTRAFAST_REFUSED: &str = "Ultra Fast exige conta ChatGPT Pro ou Pro Max fixa no CLIProxyAPI local";

#[cfg(test)]
mod tests;
