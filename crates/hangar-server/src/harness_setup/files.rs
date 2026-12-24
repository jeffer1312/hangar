//! Caminhos dos agentes e escrita atômica com o modo do arquivo existente.
pub use hangar_core::account_env::directory;
use std::{
    fs,
    path::Path,
};
pub fn write_preserving(path: &Path, text: &str) -> Result<(), String> {
    let old = fs::metadata(path).ok().map(|m| m.permissions());
    crate::runtime::queue::atomic_write(path, text.as_bytes()).map_err(|e| e.to_string())?;
    if let Some(mode) = old {
        fs::set_permissions(path, mode).map_err(|e| e.to_string())?;
    }
    Ok(())
}
