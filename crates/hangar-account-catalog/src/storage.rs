use std::{fs, path::Path};

pub const PENDING: &str = ".hangar-account-pending";
pub const CLAUDE_MARKER: &str = hangar_core::account_env::CLAUDE_ACCOUNT_MARKER;
pub const CODEX_MARKER: &str = ".hangar-codex-conta";

pub fn real_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && !m.file_type().is_symlink())
}
pub fn real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
}
pub fn pending(path: &Path) -> bool {
    fs::symlink_metadata(path.join(PENDING)).is_ok()
}
