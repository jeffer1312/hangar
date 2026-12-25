//! O arquivo e o pane de uma sessão do OpenCode; quem abre e fecha o terminal dela é `opencode_terminal`.
use serde_json::{Value, json};

use super::terminal::PaneSpec;
use super::{AgentProvider, PermissionMode, SessionSpec};
use crate::accounts::environment::AccountEnvironment;
use crate::runtime::protocol::RuntimeError;

/// O arquivo da sessão. `headless`: o ator nunca depende de pane; o terminal é um cliente à parte.
pub(crate) fn sidecar(spec: &SessionSpec) -> Value {
    let mut meta = json!({"name": spec.name, "provider": "opencode", "headless": true, "key": spec.key, "cwd": spec.cwd, "conversation_id": spec.conversation,
        "model": spec.model, "effort": spec.effort, "permission_mode": spec.permission_mode.map(PermissionMode::name), "jev": spec.jev,
        "created": crate::accounts::quotas::now()});
    super::open::worktree_origin(spec, &mut meta);
    meta
}

pub(crate) fn pane(env: &AccountEnvironment, name: &str, meta: &Value) -> Result<PaneSpec, RuntimeError> {
    let text = |field: &str| meta[field].as_str().filter(|value| !value.is_empty()).map(str::to_owned)
        .ok_or_else(|| RuntimeError::new("launch_meta", &format!("sidecar sem `{field}`")));
    let conversation = text("conversation_id")?;
    // Vai ao comando do shell: só a forma que o OpenCode usa.
    if !hangar_opencode::client::valid_id("ses_", &conversation) {
        return Err(RuntimeError::new("launch_meta", "conversa do OpenCode fora do formato no sidecar"));
    }
    let proxy = hangar_jev_aux_usage::ProxyAccess::from_env(|key| env.base.get(key).cloned());
    let mut extra = super::claude::jev_pairs(meta["jev"] == true, &hangar_core::account_env::runtime_config(env), proxy.as_ref());
    extra.push(("HANGAR_CLAUDE_SETTINGS".into(), String::new()));
    Ok(PaneSpec { name: name.into(), cwd: text("cwd")?, provider: AgentProvider::OpenCode, key: text("key")?, env: extra, config_dir: None,
        command: vec!["opencode".into(), "--session".into(), conversation] })
}
