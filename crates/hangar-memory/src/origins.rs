//! O projeto em que cada sessão nasceu, gravado antes de a captura começar.
use std::path::{Path, PathBuf};

use crate::{
    Error, project,
    settings::{self, Settings, SummaryMode},
};

/// A captura automática está ligada.
pub fn active(settings: &Settings) -> bool {
    settings.enabled && settings.summary != SummaryMode::Manual && settings.capture_since > 0
}

// A vida só pode alimentar o projeto em que nasceu, mesmo que a origem Git mude depois.
pub fn origin_path(root: &Path, key: &str) -> Result<PathBuf, Error> {
    let directory = root.join("origins");
    let path = directory.join(hangar_core::ids::sha256_hex(key.as_bytes()));
    if directory.is_symlink() || path.is_symlink() {
        return Err(Error::Unavailable);
    }
    Ok(path)
}

/// Guarda o projeto da sessão nova; sem captura ligada não grava nada.
pub fn remember_project(dir: &Path, key: &str, cwd: &Path) {
    let Ok(state) = settings::read(dir) else {
        return;
    };
    if !active(&state) {
        return;
    }
    let recorded = settings::with_enabled(dir, state.generation, |root| {
        let path = origin_path(root, key)?;
        if !path.try_exists()? {
            let id = project::resolve(root, cwd)?;
            std::fs::create_dir_all(root.join("origins"))?;
            hangar_core::fs::atomic_write(&path, id.as_bytes())?;
        }
        Ok(())
    });
    // A sessão continua utilizável sem captura.
    if recorded.is_err() {
        tracing::warn!(
            code = "memory_capture_origin_missing",
            "captura indisponível para a nova conversa"
        );
    }
}
