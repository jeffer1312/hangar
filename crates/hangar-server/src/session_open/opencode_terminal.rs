//! O terminal de uma sessão do OpenCode: outro cliente da conversa que o chat já usa, no pane de mesmo nome. Abrir e
//! fechar o pane não mexe na conversa nem no ator.
use std::sync::Arc;

use super::open::OpenHost;
use super::opencode::pane;
use super::server::ServerHost;
use super::terminal::{self, Presence};
use crate::accounts::environment::AccountEnvironment;
use crate::routes::AppState;
use crate::runtime::gateway::RuntimeRegistry;
use crate::runtime::protocol::RuntimeError;
use crate::state::capture::{MuxProcess, TIMEOUT};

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
