//! O terminal de uma sessão do OpenCode: outro cliente da conversa que o chat já usa, no pane de mesmo nome. Abrir e
//! fechar o pane não mexe na conversa nem no ator.
use std::sync::Arc;

use serde_json::{Value, json};

use super::open::OpenHost;
use super::terminal::{self, PaneSpec, Presence};
use super::{AgentProvider, PermissionMode, SessionSpec, server::ServerHost};
use crate::accounts::environment::AccountEnvironment;
use crate::routes::AppState;
use crate::runtime::gateway::RuntimeRegistry;
use crate::runtime::protocol::RuntimeError;
use crate::state::capture::{MuxProcess, TIMEOUT};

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
    let mut extra = super::claude::jev_pairs(meta["jev"] == true, &crate::runtime::codex_launch::runtime_config(env), proxy.as_ref());
    extra.push(("HANGAR_CLAUDE_SETTINGS".into(), String::new()));
    Ok(PaneSpec { name: name.into(), cwd: text("cwd")?, provider: AgentProvider::OpenCode, key: text("key")?, env: extra, config_dir: None,
        command: vec!["opencode".into(), "--session".into(), conversation] })
}

/// Abre o pane na conversa. Ela precisa já existir com as regras da sessão: o `opencode --session` cria a que falta, sem elas.
pub async fn open_terminal(st: &Arc<AppState>, runtime: &Arc<RuntimeRegistry>, name: &str) -> Result<(), RuntimeError> {
    let missing = || RuntimeError::new("runtime_binding", "não há sessão do OpenCode com esse nome");
    runtime.open_opencode(name, true).await.ok_or_else(missing)??;
    runtime.opencode_ready(name).await?;
    let meta = runtime.opencode_meta(name).await?.ok_or_else(missing)?;
    let host = ServerHost::new(st.clone()).await;
    match terminal::presence(host.mux(), host.terminal(), name).await {
        (Presence::Present, _) => return Ok(()),
        (Presence::Unknown, _) => return Err(RuntimeError::new("close_kill_mux", "o multiplexador não respondeu; o terminal não foi aberto")),
        (Presence::Absent, _) => {}
    }
    terminal::spawn(host.mux(), host.terminal(), &pane(&AccountEnvironment::from_map(host.env().clone()), name, &meta)?).await.map_err(|error| {
        tracing::warn!(session = %name, code = error.code, "terminal do OpenCode não criado");
        RuntimeError::new(error.code, "o terminal do OpenCode não abriu; a conversa segue no chat")
    })?;
    st.list.invalidate();
    Ok(())
}

pub async fn close_terminal(st: &Arc<AppState>, name: &str) -> Result<(), RuntimeError> {
    let host = ServerHost::new(st.clone()).await;
    if MuxProcess::new(&host.terminal().program, TIMEOUT).kill_session(name).await != Some(true) {
        return Err(RuntimeError::new("session_kill_unconfirmed", "o terminal do OpenCode não fechou"));
    }
    Ok(())
}
