//! Integrações servidas no próprio processo do Hangar, sem servidor MCP externo.

mod slack;

use std::sync::Arc;
use std::time::Duration;

use rmcp::model::ErrorCode;
use rmcp::{ServerHandler, ServiceExt};
use serde::Deserialize;
use tokio::io::DuplexStream;
use zeroize::Zeroizing;

use hangar_core::net::http_client;

use crate::catalog::{HangarAppOAuth, is_google_app};
use crate::client::{ClientError, TokenRefresher};
use crate::model::BuiltinService;
use crate::oauth::{OAuthError, TokenResponse, read_bounded_body};
use crate::registry::IntegrationRegistry;
use crate::secrets::SecretStore;

const DUPLEX_BUFFER_BYTES: usize = 64 * 1024;
const HTTP_TIMEOUT: Duration = Duration::from_secs(30);
const GOOGLE_USERINFO_URL: &str = "https://openidconnect.googleapis.com/v1/userinfo";
const MAX_USERINFO_BYTES: usize = 64 * 1024;

/// Prazo curto da consulta do nome da conta, para não atrasar o callback; sem rótulo a tempo, o Testar grava depois.
pub(crate) const ACCOUNT_LABEL_TIMEOUT: Duration = Duration::from_secs(5);

/// Erro MCP do serviço nativo quando o login caiu; o gerenciador o traduz em [`ClientError::AuthExpired`].
pub(crate) const AUTH_EXPIRED_CODE: ErrorCode = ErrorCode(-32_041);

/// Cliente HTTP dos provedores do app do Hangar (Slack e Google), um só para os gerenciadores, e as bases deles.
#[derive(Clone)]
pub struct BuiltinApi {
    http: reqwest::Client,
    /// Outra base no lugar da do provedor (dublê em teste).
    slack_base: Option<String>,
    google: Option<GoogleDouble>,
}

/// Google dublê: base do token e do userinfo, e o segredo do cliente no lugar do que vem do build.
#[derive(Clone)]
struct GoogleDouble {
    base: String,
    client_secret: Option<String>,
}

/// Token de usuário de uma integração nativa e quem o renova quando o provedor o recusa.
pub(crate) struct BuiltinAuth {
    pub(crate) integration_id: String,
    pub(crate) access_token: Zeroizing<String>,
    pub(crate) refresher: Option<Arc<dyn TokenRefresher>>,
}

/// O que o `files.info` do Slack diz de um anexo, antes do download.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlackFileMeta {
    pub name: String,
    pub mimetype: String,
    /// O tipo curto do Slack (`png`, `m4a`, `webm`), também quando o nome não tem extensão.
    pub filetype: String,
    pub size: u64,
}

/// Um anexo do Slack baixado.
#[derive(Debug)]
pub struct SlackFile {
    pub meta: SlackFileMeta,
    pub data: Vec<u8>,
}

/// Por que o anexo não veio.
#[derive(Debug)]
pub enum SlackFileError {
    /// O login caiu ou falta: a pessoa precisa entrar de novo.
    Login(ClientError),
    /// O tipo do arquivo não é o que o chamador aceita; nada foi baixado.
    NotAccepted(SlackFileMeta),
    /// O tamanho, em bytes, passa do teto que o chamador deu ao tipo; nada (ou só até o teto) foi baixado.
    TooLarge { size: u64, max: u64 },
    /// O Slack não tem o arquivo (`file_not_found`, `file_deleted`): o id pedido está errado ou o anexo saiu.
    NotFound,
    /// O plano gratuito do Slack esconde o arquivo (`hidden_by_limit`): ele existe, mas não abre.
    Hidden,
    /// O Slack recusou, a rede falhou ou o endereço não era do Slack; o texto diz qual.
    Failed(String),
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

    /// Fala com um Google dublê em `base` (`{base}/token`, `{base}/userinfo`), com `client_secret` no lugar do
    /// segredo do build (`None` simula o build sem ele).
    pub fn with_google_base(base: impl Into<String>, client_secret: Option<&str>) -> Self {
        let google = GoogleDouble { base: base.into(), client_secret: client_secret.map(str::to_owned) };
        Self { google: Some(google), ..Self::default() }
    }

    /// O app do Hangar como o login o usa: o do preset, ou o endpoint de token (e, no Google, o segredo) do dublê.
    pub(crate) fn login_app(&self, mut app: HangarAppOAuth) -> HangarAppOAuth {
        if let (Some(BuiltinService::Slack), Some(base)) = (app.service, &self.slack_base) {
            app.token_url = format!("{base}/oauth.v2.access");
        } else if let Some(google) = self.google.as_ref().filter(|_| is_google_app(&app)) {
            app.token_url = format!("{}/token", google.base);
            app.client_secret.clone_from(&google.client_secret);
        }
        app
    }

    fn google_userinfo_url(&self) -> String {
        self.google
            .as_ref()
            .map_or_else(|| GOOGLE_USERINFO_URL.to_owned(), |google| format!("{}/userinfo", google.base))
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
        Self { http, slack_base: None, google: None }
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

/// Baixa um anexo do Slack até o teto que `cap` dá ao que o `files.info` diz dele; `None` recusa o tipo.
pub(crate) async fn slack_file(
    api: &BuiltinApi,
    auth: BuiltinAuth,
    file_id: &str,
    cap: impl FnOnce(&SlackFileMeta) -> Option<u64>,
) -> Result<SlackFile, SlackFileError> {
    slack_server(api, auth).file(file_id, cap).await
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

/// Por que o userinfo do Google não deu o e-mail; a causa já foi para o log.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum UserinfoFailure {
    /// O Google recusou o token (401): vale renovar e tentar de novo.
    Unauthorized,
    Other,
}

/// E-mail da conta Google dona do token, pelo userinfo do OpenID, com prazo curto; erro quando o Google não o
/// informa a tempo, porque o rótulo é só exibição e o login vale sem ele.
pub(crate) async fn google_account_label(api: &BuiltinApi, access_token: &str) -> Result<String, UserinfoFailure> {
    #[derive(Deserialize)]
    struct UserInfo {
        #[serde(default)]
        email: Option<String>,
    }
    let response = api
        .http
        .get(api.google_userinfo_url())
        .bearer_auth(access_token)
        .timeout(ACCOUNT_LABEL_TIMEOUT)
        .send()
        .await;
    let response = match response {
        Ok(response) if response.status().is_success() => response,
        Ok(response) if response.status() == reqwest::StatusCode::UNAUTHORIZED => {
            tracing::warn!("userinfo do Google recusou o token (401)");
            return Err(UserinfoFailure::Unauthorized);
        }
        Ok(response) => {
            tracing::warn!(status = response.status().as_u16(), "userinfo do Google recusou; a conta fica sem nome");
            return Err(UserinfoFailure::Other);
        }
        Err(error) => {
            tracing::warn!(error = %error.without_url(), "userinfo do Google falhou; a conta fica sem nome");
            return Err(UserinfoFailure::Other);
        }
    };
    let bytes = read_bounded_body(response, MAX_USERINFO_BYTES).await.map_err(|error| {
        tracing::warn!(%error, "não deu para ler a resposta do userinfo do Google; a conta fica sem nome");
        UserinfoFailure::Other
    })?;
    let info = serde_json::from_slice::<UserInfo>(&bytes).map_err(|error| {
        tracing::warn!(%error, "userinfo do Google com JSON inválido; a conta fica sem nome");
        UserinfoFailure::Other
    })?;
    match info.email.map(|email| email.trim().to_owned()).filter(|email| !email.is_empty()) {
        Some(email) => Ok(email),
        None => {
            tracing::warn!("userinfo do Google sem e-mail; a conta fica sem nome");
            Err(UserinfoFailure::Other)
        }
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
