//! O caminho resolvido como o `Path.resolve` do Python.
use std::path::{Path, PathBuf};

/// `Path.resolve(strict=False)`: segue o link no que existe e junta o resto como está.
pub fn resolve_lenient(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() { path.to_path_buf() } else { std::env::current_dir().unwrap_or_default().join(path) };
    // O link é seguido antes do `..`, como no `resolve`; só o pedaço que não existe é lexical.
    for base in abs.ancestors() {
        if let Ok(real) = std::fs::canonicalize(base) {
            let real = hangar_core::fs::without_verbatim(real);
            return match abs.strip_prefix(base) {
                Ok(rest) if !rest.as_os_str().is_empty() => hangar_workspace::worktrees::normpath(&real.join(rest)),
                _ => real,
            };
        }
    }
    hangar_workspace::worktrees::normpath(&abs)
}
