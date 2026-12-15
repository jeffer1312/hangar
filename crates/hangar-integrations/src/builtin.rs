//! Integrações servidas no próprio processo do Hangar, sem servidor MCP externo.

mod slack;

use std::sync::Arc;

use rmcp::model::ErrorCode;
use rmcp::{ServerHandler, ServiceExt};
use serde::Serialize;
use tokio::io::DuplexStream;
use zeroize::Zeroizing;

use crate::client::{ClientError, TokenRefresher};
use crate::model::BuiltinService;

const DUPLEX_BUFFER_BYTES: usize = 64 * 1024;

/// Erro MCP do serviço nativo quando o login caiu; o gerenciador o traduz em [`ClientError::AuthExpired`].
pub(crate) const AUTH_EXPIRED_CODE: ErrorCode = ErrorCode(-32_041);

/// Token de usuário de uma integração nativa e quem o renova quando o provedor o recusa.
pub struct BuiltinAuth {
    pub integration_id: String,
    pub access_token: Zeroizing<String>,
    pub refresher: Option<Arc<dyn TokenRefresher>>,
}

/// Time e usuário donos do token, como o provedor os informa.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BuiltinAccount {
    pub team: String,
    pub user: String,
}

/// Sobe o servidor MCP do serviço numa tarefa do processo e devolve a ponta do cliente, que vira
/// transporte rmcp direto (`client_info().serve(stream)`). O servidor termina quando a ponta fecha.
/// `api_base` troca a API do provedor (dublê em teste).
///
/// # Panics
///
/// Fora de um runtime tokio.
pub fn serve_builtin(service: BuiltinService, api_base: Option<&str>, auth: BuiltinAuth) -> DuplexStream {
    match service {
        BuiltinService::Slack => spawn(slack_server(api_base, auth)),
    }
}

/// Conta dona do token, pelo `auth.test` do provedor; token recusado é renovado uma vez.
///
/// # Errors
///
/// [`ClientError::AuthExpired`] quando o provedor recusa o token e a renovação falha ou falta;
/// [`ClientError::Transport`] nas demais falhas do provedor.
pub async fn builtin_account(
    service: BuiltinService,
    api_base: Option<&str>,
    auth: BuiltinAuth,
) -> Result<BuiltinAccount, ClientError> {
    match service {
        BuiltinService::Slack => slack_server(api_base, auth).account().await,
    }
}

fn slack_server(api_base: Option<&str>, auth: BuiltinAuth) -> slack::SlackServer {
    slack::SlackServer::new(api_base.unwrap_or(slack::SLACK_API_BASE), auth)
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
