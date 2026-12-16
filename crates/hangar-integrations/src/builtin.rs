//! Integrações servidas no próprio processo do Hangar, sem servidor MCP externo.

mod slack;

use std::sync::Arc;
use std::time::Duration;

use rmcp::model::ErrorCode;
use rmcp::{ServerHandler, ServiceExt};
use tokio::io::DuplexStream;
use zeroize::Zeroizing;

use hangar_core::net::http_client;

use crate::catalog::HangarAppOAuth;
use crate::client::{ClientError, TokenRefresher};
use crate::model::BuiltinService;
use crate::oauth::{OAuthError, TokenResponse};
use crate::registry::IntegrationRegistry;
use crate::secrets::SecretStore;

const DUPLEX_BUFFER_BYTES: usize = 64 * 1024;
const HTTP_TIMEOUT: Duration = Duration::from_secs(30);

/// Erro MCP do serviço nativo quando o login caiu; o gerenciador o traduz em [`ClientError::AuthExpired`].
pub(crate) const AUTH_EXPIRED_CODE: ErrorCode = ErrorCode(-32_041);

/// Cliente HTTP dos serviços nativos, um só para os gerenciadores, e a base da Web API do Slack.
#[derive(Clone)]
pub struct BuiltinApi {
    http: reqwest::Client,
    /// Outra base no lugar da do provedor (dublê em teste).
    slack_base: Option<String>,
}

/// Token de usuário de uma integração nativa e quem o renova quando o provedor o recusa.
pub(crate) struct BuiltinAuth {
    pub(crate) integration_id: String,
    pub(crate) access_token: Zeroizing<String>,
    pub(crate) refresher: Option<Arc<dyn TokenRefresher>>,
}

/// Time e usuário donos do token, como o provedor os informa.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuiltinAccount {
    pub team: String,
    pub user: String,
}

impl BuiltinApi {
    /// Fala com a Web API do Slack em `base` (`{base}/oauth.v2.access`, `{base}/auth.test`…), para dublê em teste.
    pub fn with_slack_base(base: impl Into<String>) -> Self {
        Self { slack_base: Some(base.into()), ..Self::default() }
    }

    /// Endpoint de token do app do Hangar: o do preset, ou o da base trocada.
    pub(crate) fn token_url(&self, app: &HangarAppOAuth) -> String {
        match (app.service, &self.slack_base) {
            (BuiltinService::Slack, Some(base)) => format!("{base}/oauth.v2.access"),
            (BuiltinService::Slack, None) => app.token_url.clone(),
        }
    }
}

impl Default for BuiltinApi {
    fn default() -> Self {
        let http = http_client().timeout(HTTP_TIMEOUT).build().unwrap_or_else(|error| {
            tracing::warn!(%error, "builtin integrations: shared HTTP client unavailable, using the default TLS client");
            reqwest::Client::builder()
                .timeout(HTTP_TIMEOUT)
                .build()
                .unwrap_or_else(|_| reqwest::Client::new())
        });
        Self { http, slack_base: None }
    }
}

impl BuiltinAccount {
    /// Rótulo exibido da conta, `"<time> · <usuário>"` sem as partes vazias; `None` sem nenhuma.
    pub fn label(&self) -> Option<String> {
        let parts: Vec<&str> = [self.team.as_str(), self.user.as_str()]
            .into_iter()
            .filter(|part| !part.trim().is_empty())
            .collect();
        (!parts.is_empty()).then(|| parts.join(" · "))
    }
}

/// Sobe o servidor MCP do serviço numa tarefa do processo e devolve a ponta do cliente, que vira
/// transporte rmcp direto (`client_info().serve(stream)`). O servidor termina quando a ponta fecha.
///
/// # Panics
///
/// Fora de um runtime tokio.
pub(crate) fn serve_builtin(service: BuiltinService, api: &BuiltinApi, auth: BuiltinAuth) -> DuplexStream {
    match service {
        BuiltinService::Slack => spawn(slack_server(api, auth)),
    }
}

/// Conta dona do token, pelo `auth.test` do provedor, e o token usado; token recusado é renovado uma vez.
///
/// # Errors
///
/// [`ClientError::AuthExpired`] quando o provedor recusa o token e a renovação falha ou falta;
/// [`ClientError::Transport`] na falha que passa sozinha (limite, rede, provedor fora do ar);
/// [`ClientError::Protocol`] nas demais recusas do provedor.
pub(crate) async fn builtin_account(
    service: BuiltinService,
    api: &BuiltinApi,
    auth: BuiltinAuth,
) -> Result<(BuiltinAccount, Zeroizing<String>), ClientError> {
    match service {
        BuiltinService::Slack => slack_server(api, auth).account().await,
    }
}

/// Grava o rótulo só se `access_token` ainda for o do cofre: `auth.test` antigo não sobrescreve a conta de um
/// login mais novo.
pub(crate) async fn save_account_label(
    registry: Arc<IntegrationRegistry>,
    secrets: &SecretStore,
    integration_id: &str,
    access_token: Zeroizing<String>,
    label: Option<String>,
) {
    let id = integration_id.to_owned();
    let saved = secrets
        .update_with(integration_id, move |slot| {
            let current = slot
                .as_ref()
                .and_then(|secrets| secrets.oauth.as_ref())
                .is_some_and(|oauth| oauth.access_token.as_str() == access_token.as_str());
            Ok(current.then(|| registry.set_account_label(&id, label)))
        })
        .await;
    // O rótulo é só exibição: o login vale mesmo sem ele.
    match saved {
        Ok(Some(Ok(_))) => {}
        Ok(None) => tracing::debug!("login trocado durante o auth.test; o nome da conta antiga fica de fora"),
        Ok(Some(Err(error))) => tracing::warn!(%error, "não deu para gravar o nome da conta"),
        Err(error) => tracing::warn!(%error, "não deu para conferir o token antes de gravar o nome da conta"),
    }
}

/// Separador dos escopos na URL de autorização do app do Hangar.
pub(crate) fn scope_separator(service: BuiltinService) -> &'static str {
    match service {
        BuiltinService::Slack => slack::SCOPE_SEPARATOR,
    }
}

/// Token de usuário na resposta do endpoint de token do app do Hangar.
///
/// # Errors
///
/// [`OAuthError`] quando o provedor recusa a troca ou a resposta não traz o token.
pub(crate) fn user_token(service: BuiltinService, body: &[u8]) -> Result<TokenResponse, OAuthError> {
    match service {
        BuiltinService::Slack => slack::user_token(body),
    }
}

fn slack_server(api: &BuiltinApi, auth: BuiltinAuth) -> slack::SlackServer {
    let base = api.slack_base.as_deref().unwrap_or(slack::SLACK_API_BASE);
    slack::SlackServer::new(api.http.clone(), base, auth)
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
