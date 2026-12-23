//! Sidecar da sessão do OpenCode (`~/.hangar/opencode-sessions/<nome>.json`), no formato e com a trava dos outros.
//! É dele que a sessão nasce na lista e volta depois de reiniciar o servidor: não há processo próprio a adotar.
//! Bloqueante: chamar fora do runtime (`spawn_blocking`).
use super::protocol::RuntimeError;
use serde_json::Value;
use std::path::{Path,PathBuf};

pub fn dir(home:&Path) -> PathBuf { home.join(".hangar").join("opencode-sessions") }

/// Campos que o ator grava pelo `session.patch_meta`; a conversa é fixa desde a abertura.
const CATALOG:&[&str] = &["model","effort","apply_choices","permission_mode","problema"];

pub fn patch(dir:&Path,name:&str,key:&str,payload:&Value,view:&Value) -> Result<Value,RuntimeError> {
    super::antigravity_sidecar::patch_fields(dir,name,key,payload,view,CATALOG,
        |error|RuntimeError::new("opencode_sidecar_io",&format!("sidecar do OpenCode inacessível: {:?}",error.kind())))
}
