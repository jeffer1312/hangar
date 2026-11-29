//! Catálogo efetivo de contas, sem autenticação, renovação ou processos de CLI.
#![forbid(unsafe_code)]

mod catalog;
mod error;
mod paths;
mod provider;
mod storage;

pub use catalog::{AccountCatalog, projects_mtime};
pub use error::AccountError;
pub use hangar_core::account_env::Account;
pub use hangar_core::ids::valid_config_name as valid_name;
pub use paths::{canonical_account_home, normalize_windows_path, resolve_missing};
pub use provider::Provider;
pub use storage::{CLAUDE_MARKER, CODEX_MARKER, PENDING, pending, real_dir, real_file};

#[cfg(test)]
mod tests;
