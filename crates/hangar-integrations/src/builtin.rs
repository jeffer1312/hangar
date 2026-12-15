//! Integrações servidas no próprio processo do Hangar, sem servidor MCP externo.

mod slack;

use std::sync::Arc;

use rmcp::{ServerHandler, ServiceExt};
use tokio::io::DuplexStream;
use zeroize::Zeroizing;

use crate::client::TokenRefresher;
use crate::model::BuiltinService;

const DUPLEX_BUFFER_BYTES: usize = 64 * 1024;

/// Token de usuário de uma integração nativa e quem o renova quando o provedor o recusa.
pub struct BuiltinAuth {
    pub integration_id: String,
    pub access_token: Zeroizing<String>,
    pub refresher: Option<Arc<dyn TokenRefresher>>,
}

/// Sobe o servidor MCP do serviço numa tarefa do processo e devolve a ponta do cliente, que vira
/// transporte rmcp direto (`client_info().serve(stream)`). O servidor termina quando a ponta fecha.
///
/// # Panics
///
/// Fora de um runtime tokio.
pub fn serve_builtin(service: BuiltinService, auth: BuiltinAuth) -> DuplexStream {
    match service {
        BuiltinService::Slack => spawn(slack::SlackServer::new(slack::SLACK_API_BASE, auth)),
    }
}

fn spawn<S: ServerHandler>(server: S) -> DuplexStream {
    let (client_end, server_end) = tokio::io::duplex(DUPLEX_BUFFER_BYTES);
    tokio::spawn(async move {
        match server.serve(server_end).await {
            Ok(running) => {
                let _ = running.waiting().await;
            }
            Err(error) => tracing::debug!(%error, "serviço nativo não completou o início da sessão MCP"),
        }
    });
    client_end
}
