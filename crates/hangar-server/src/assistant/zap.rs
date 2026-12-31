//! O WhatsApp do agente (`service::zap`) neste servidor.
use std::sync::Arc;

use tokio::task::JoinHandle;

use super::shared;
use crate::routes::AppState;

pub use super::service::zap::*;

/// A sessão do push do Assistente (`push::send`): o horário de silêncio dela vale para o aviso pelo WhatsApp.
const PUSH_SESSION: &str = "assistant";

/// O horário de silêncio do push vale para o aviso pelo WhatsApp. Sem as preferências lidas, o aviso fica segurado, como o
/// push do Assistente.
pub(crate) async fn owner_quiet(st: &Arc<AppState>) -> bool {
    match crate::push::send::Sender::from_state(st.clone()) {
        Ok(sender) => {
            let gate = sender.gate(PUSH_SESSION).await;
            gate.quiet || gate.muted
        }
        Err(code) => {
            tracing::warn!(code, "preferências do push ilegíveis; aviso pelo WhatsApp do agente segurado");
            true
        }
    }
}

/// Só o horário de silêncio, sem os avisos do Assistente desligados. Sem as preferências lidas, o contato vigiado não espera.
pub(crate) async fn quiet_hours(st: &Arc<AppState>) -> bool {
    match crate::push::send::Sender::from_state(st.clone()) {
        Ok(sender) => sender.quiet().await,
        Err(code) => {
            tracing::warn!(code, "preferências do push ilegíveis; os contatos vigiados seguem sem horário de silêncio");
            false
        }
    }
}

/// [`forward_post`](super::service::zap::forward_post) neste servidor.
pub fn forward_post(st: &Arc<AppState>, message_id: &str, text: &str) -> JoinHandle<()> {
    super::service::zap::forward_post(&shared(st), message_id, text)
}
