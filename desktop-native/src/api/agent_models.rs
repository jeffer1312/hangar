//! Os modelos que cada conta dos agentes oferece (`S/agent_models.rs`), para o `@` do campo de mensagem.
use hangar_api::agent_models::AgentModels;
use super::{Api, Failure};

impl Api {
    /// `wait_ms` espera a primeira leitura de cada conta. `None`: servidor de versão antiga, sem a rota, ou convidado,
    /// que não abre sessão com as contas do dono.
    pub async fn agent_models(&self, wait_ms: u32) -> Result<Option<AgentModels>, Failure> {
        let wait = wait_ms.to_string();
        match self.server_read(&["agent-models"], &[("wait_ms", &wait)], 15 + u64::from(wait_ms) / 1000).await {
            Err(error) if matches!(error.status, Some(403 | 404)) => Ok(None),
            result => result.and_then(|value| serde_json::from_value(value).map_err(|_| Failure::local("invalid_response"))).map(Some),
        }
    }
}
