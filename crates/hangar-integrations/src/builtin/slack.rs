//! Ferramentas do Slack pela Web API, com o token de usuário da integração.

use std::sync::Arc;

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, JsonObject,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool, ToolAnnotations,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tokio::sync::Mutex;
use zeroize::Zeroizing;

use hangar_core::net::http_client;

use super::{AUTH_EXPIRED_CODE, BuiltinAccount, BuiltinAuth, SlackFile, SlackFileError, SlackFileMeta};
use crate::client::{ClientError, TokenRefresher};
use crate::oauth::{OAuthError, TokenResponse, map_oauth_error_code, read_bounded_body};

pub(super) const SLACK_API_BASE: &str = "https://slack.com/api";

/// O Slack separa os escopos por vírgula; o OAuth padrão, por espaço.
pub(super) const SCOPE_SEPARATOR: &str = ",";

// Folga larga sobre a maior página das ferramentas (100 resultados de busca).
const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

// O download do anexo tem o teto do chamador; o prazo cobre áudio longo numa rede lenta.
const DOWNLOAD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);
const MAX_REDIRECTS: usize = 5;
/// O arquivo só sai destes domínios (e dos subdomínios): o token vai junto no primeiro pedido.
const SLACK_DOMAINS: [&str; 3] = ["slack.com", "slack-edge.com", "slack-files.com"];

// Vale para conversations.history e conversations.replies de app fora do Marketplace.
const UNLISTED_APP_NOTE: &str = "Limite do Slack para apps fora do Marketplace: até 15 mensagens por \
chamada e cerca de 1 chamada por minuto (Tier 1). Use next_cursor para continuar.";

pub(super) struct SlackServer {
    api_base: String,
    http: reqwest::Client,
    integration_id: String,
    token: Mutex<Zeroizing<String>>,
    refresher: Option<Arc<dyn TokenRefresher>>,
}

enum SlackError {
    MissingArgument(&'static str),
    Api(String),
    /// O login não tem a permissão que o método pede (`needed`, quando o Slack diz qual).
    MissingScope(Option<String>),
    RateLimited(Option<u64>),
    Http(u16),
    Network(String),
    Refresh(ClientError),
}

/// Resposta do `oauth.v2.access`: erro vem com HTTP 200 e `ok: false`; na troca do código o token do usuário vem em
/// `authed_user`, na renovação vem no topo (e `authed_user` pode vir só com o `id`).
#[derive(Deserialize)]
struct TokenEnvelope {
    ok: bool,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    authed_user: Option<Value>,
}

impl SlackServer {
    pub(super) fn new(http: reqwest::Client, api_base: &str, auth: BuiltinAuth) -> Self {
        Self {
            api_base: api_base.trim_end_matches('/').to_owned(),
            http,
            integration_id: auth.integration_id,
            token: Mutex::new(auth.access_token),
            refresher: auth.refresher,
        }
    }

    async fn run(&self, tool: &str, args: &JsonObject) -> Option<Result<Value, SlackError>> {
        let result = match tool {
            "search_messages" => self.search_messages(args).await,
            "channel_history" => self.channel_history(args).await,
            "thread_replies" => self.thread_replies(args).await,
            "list_channels" => self.list_channels(args).await,
            "user_info" => self.user_info(args).await,
            "send_message" => self.send_message(args).await,
            _ => return None,
        };
        Some(result)
    }

    async fn search_messages(&self, args: &JsonObject) -> Result<Value, SlackError> {
        let count = number_arg(args, "count").unwrap_or(20).clamp(1, 100);
        let page = number_arg(args, "page").unwrap_or(1).max(1);
        let form = vec![
            ("query", required(args, "query")?),
            ("count", count.to_string()),
            ("page", page.to_string()),
        ];
        let body = self.call("search.messages", form).await?;
        let messages = &body["messages"];
        Ok(json!({
            "total": messages["total"],
            "page": messages["paging"]["page"],
            "pages": messages["paging"]["pages"],
            "matches": map_array(&messages["matches"], search_match),
        }))
    }

    async fn channel_history(&self, args: &JsonObject) -> Result<Value, SlackError> {
        let limit = number_arg(args, "limit").unwrap_or(15).clamp(1, 999);
        let mut form = vec![("channel", required(args, "channel")?), ("limit", limit.to_string())];
        push_optional(&mut form, args, &["cursor", "oldest", "latest"]);
        let body = self.call("conversations.history", form).await?;
        Ok(message_page(&body))
    }

    async fn thread_replies(&self, args: &JsonObject) -> Result<Value, SlackError> {
        let mut form = vec![("channel", required(args, "channel")?), ("ts", required(args, "ts")?)];
        push_optional(&mut form, args, &["cursor"]);
        let body = self.call("conversations.replies", form).await?;
        Ok(message_page(&body))
    }

    async fn list_channels(&self, args: &JsonObject) -> Result<Value, SlackError> {
        let types = text_arg(args, "types").unwrap_or_else(|| "public_channel,private_channel".to_owned());
        // Páginas grandes e sem arquivados por padrão: a lista inteira sai em menos chamadas ao Slack.
        let limit = number_arg(args, "limit").unwrap_or(1000).clamp(1, 1000).to_string();
        let exclude_archived = args.get("exclude_archived").and_then(Value::as_bool).unwrap_or(true).to_string();
        let mut form = vec![("types", types), ("limit", limit), ("exclude_archived", exclude_archived)];
        push_optional(&mut form, args, &["cursor"]);
        let body = self.call("conversations.list", form).await?;
        Ok(json!({
            "channels": map_array(&body["channels"], |channel| {
                Value::Object(pick(channel, &["id", "name", "is_private", "is_archived", "is_member", "num_members"]))
            }),
            "next_cursor": next_cursor(&body),
        }))
    }

    async fn user_info(&self, args: &JsonObject) -> Result<Value, SlackError> {
        let body = self.call("users.info", vec![("user", required(args, "user")?)]).await?;
        let user = &body["user"];
        let mut out = pick(user, &["id", "name", "real_name", "deleted", "is_bot", "tz"]);
        for key in ["display_name", "title"] {
            if let Some(value) = user["profile"][key].as_str().filter(|value| !value.is_empty()) {
                out.insert(key.to_owned(), Value::from(value));
            }
        }
        Ok(Value::Object(out))
    }

    async fn send_message(&self, args: &JsonObject) -> Result<Value, SlackError> {
        let mut form = vec![("channel", required(args, "channel")?), ("text", required(args, "text")?)];
        push_optional(&mut form, args, &["thread_ts"]);
        let body = self.call("chat.postMessage", form).await?;
        let mut out = pick(&body, &["channel", "ts"]);
        insert_date(&mut out, &body);
        Ok(Value::Object(out))
    }

    /// Um anexo pelo id: `files.info` diz o nome, o tipo e o tamanho; `cap` dá o teto do tipo (`None` recusa) antes
    /// do download, que só segue redirecionamento para os domínios do Slack.
    pub(super) async fn file(&self, file_id: &str, cap: impl FnOnce(&SlackFileMeta) -> Option<u64>) -> Result<SlackFile, SlackFileError> {
        let body = self.call("files.info", vec![("file", file_id.trim().to_owned())]).await?;
        let file = &body["file"];
        let text = |key: &str| file[key].as_str().unwrap_or_default().to_owned();
        let meta = SlackFileMeta { name: text("name"), mimetype: text("mimetype"), filetype: text("filetype"), size: file["size"].as_u64().unwrap_or(0) };
        let Some(max_bytes) = cap(&meta) else {
            return Err(SlackFileError::NotAccepted(meta));
        };
        if meta.size > max_bytes {
            return Err(SlackFileError::TooLarge { size: meta.size, max: max_bytes });
        }
        let failed = |why: &str| SlackFileError::Failed(why.to_owned());
        if is_hidden(file) {
            return Err(SlackFileError::Hidden);
        }
        let address = file["url_private_download"].as_str().or_else(|| file["url_private"].as_str())
            .ok_or_else(|| failed("o Slack não deu o endereço do arquivo"))?;
        let own = reqwest::Url::parse(&self.api_base).ok();
        let url = reqwest::Url::parse(address).map_err(|_| failed("o Slack deu um endereço de arquivo inválido"))?;
        if !slack_url(&url, own.as_ref()) {
            return Err(failed("o endereço do arquivo não é do Slack"));
        }
        let client = download_client(own)?;
        let mut token = self.token.lock().await.clone();
        let mut response = download(&client, &url, &token).await?;
        // Token recusado no download: renova uma vez, como `call`; recusado de novo, o login caiu.
        if is_refused(response.status()) {
            let Some(refresher) = &self.refresher else {
                return Err(SlackFileError::Login(ClientError::AuthExpired(SlackError::Http(response.status().as_u16()).to_string())));
            };
            token = self.renew(refresher.as_ref(), &token).await?;
            response = download(&client, &url, &token).await?;
            if is_refused(response.status()) {
                refresher.mark_rejected(&self.integration_id, &token).await;
                return Err(SlackFileError::Login(ClientError::AuthExpired(SlackError::Http(response.status().as_u16()).to_string())));
            }
        }
        if !response.status().is_success() {
            return Err(SlackFileError::Failed(SlackError::Http(response.status().as_u16()).to_string()));
        }
        // Sem a permissão de arquivo o Slack responde 200 com a página de login.
        let html = response.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with("text/html"));
        if html {
            return Err(failed("o Slack devolveu uma página em vez do arquivo; reconecte o Slack em Integrações para autorizar a leitura de arquivos"));
        }
        if let Some(size) = response.content_length().filter(|size| *size > max_bytes) {
            return Err(SlackFileError::TooLarge { size, max: max_bytes });
        }
        // Sem tamanho declarado, o teto vale enquanto chega: passou dele, para e diz quanto já veio.
        let mut data = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|error| SlackFileError::Failed(network_error(error).to_string()))? {
            let size = (data.len() + chunk.len()) as u64;
            if size > max_bytes {
                return Err(SlackFileError::TooLarge { size, max: max_bytes });
            }
            data.extend_from_slice(&chunk);
        }
        Ok(SlackFile { meta, data })
    }

    /// A conta e o token que o `auth.test` usou (o renovado, se o Slack recusou o primeiro).
    pub(super) async fn account(&self) -> Result<(BuiltinAccount, Zeroizing<String>), ClientError> {
        let body = self.call("auth.test", Vec::new()).await.map_err(|error| {
            if error.lost_login() {
                ClientError::AuthExpired(error.to_string())
            } else if error.transient() {
                ClientError::Transport(error.to_string())
            } else {
                ClientError::Protocol(error.to_string())
            }
        })?;
        let text = |key: &str| body[key].as_str().unwrap_or_default().to_owned();
        let used = self.token.lock().await.clone();
        Ok((BuiltinAccount { team: text("team"), user: text("user") }, used))
    }

    /// Chama o método e, se o Slack recusar o token, renova uma vez e repete. Token recusado de vez marca o
    /// login como expirado no cofre, para a recusa sobreviver ao reinício.
    async fn call(&self, method: &str, form: Vec<(&str, String)>) -> Result<Value, SlackError> {
        let mut used = self.token.lock().await.clone();
        let mut result = self.post(method, &form, &used).await;
        if let (Err(SlackError::Api(code)), Some(refresher)) = (&result, &self.refresher)
            && is_auth_error(code)
        {
            used = self.renew(refresher.as_ref(), &used).await?;
            result = self.post(method, &form, &used).await;
        }
        if let (Err(error @ SlackError::Api(_)), Some(refresher)) = (&result, &self.refresher)
            && error.lost_login()
        {
            refresher.mark_rejected(&self.integration_id, &used).await;
        }
        result
    }

    /// A trava fica presa durante a renovação: chamadas paralelas com o mesmo token recusado
    /// esperam e reusam o token novo, porque renovar de novo gastaria o refresh já trocado.
    async fn renew(&self, refresher: &dyn TokenRefresher, failed: &str) -> Result<Zeroizing<String>, SlackError> {
        let mut token = self.token.lock().await;
        if token.as_str() == failed {
            let fresh = Zeroizing::new(refresher.refresh(&self.integration_id).await.map_err(SlackError::Refresh)?);
            if fresh.trim().is_empty() {
                return Err(SlackError::Refresh(ClientError::AuthExpired("token renovado vazio".into())));
            }
            *token = fresh;
        }
        Ok(token.clone())
    }

    async fn post(&self, method: &str, form: &[(&str, String)], token: &str) -> Result<Value, SlackError> {
        let body = form_urlencoded::Serializer::new(String::new())
            .extend_pairs(form)
            .finish();
        let response = self
            .http
            .post(format!("{}/{method}", self.api_base))
            .bearer_auth(token)
            .header(reqwest::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(body)
            .send()
            .await
            .map_err(network_error)?;
        let status = response.status();
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            let retry_after = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.trim().parse().ok());
            return Err(SlackError::RateLimited(retry_after));
        }
        if !status.is_success() {
            return Err(SlackError::Http(status.as_u16()));
        }
        let bytes = read_bounded_body(response, MAX_RESPONSE_BYTES)
            .await
            .map_err(SlackError::Network)?;
        let value: Value = serde_json::from_slice(&bytes)
            .map_err(|error| SlackError::Network(format!("resposta que não é JSON: {error}")))?;
        match value["error"].as_str() {
            _ if value["ok"].as_bool() == Some(true) => Ok(value),
            Some("missing_scope") => Err(SlackError::MissingScope(value["needed"].as_str().map(str::to_owned))),
            code => Err(SlackError::Api(code.unwrap_or("unknown_error").to_owned())),
        }
    }
}

impl From<SlackError> for SlackFileError {
    fn from(error: SlackError) -> Self {
        match &error {
            SlackError::Api(code) if matches!(code.as_str(), "file_not_found" | "file_deleted") => Self::NotFound,
            _ if error.lost_login() => Self::Login(ClientError::AuthExpired(error.to_string())),
            _ => Self::Failed(error.to_string()),
        }
    }
}

impl SlackError {
    /// Token recusado sem renovação possível: a pessoa precisa entrar de novo. Renovação que caiu na rede não
    /// derruba o login: a próxima chamada tenta de novo.
    fn lost_login(&self) -> bool {
        match self {
            Self::Refresh(error) => matches!(error, ClientError::AuthExpired(_) | ClientError::AuthRequired(_)),
            Self::Api(code) => is_auth_error(code) || is_revoked(code),
            _ => false,
        }
    }

    /// Falha que passa sozinha: limite, rede, Slack fora do ar ou renovação que não chegou ao provedor.
    fn transient(&self) -> bool {
        match self {
            Self::RateLimited(_) | Self::Network(_) => true,
            Self::Http(status) => *status >= 500,
            Self::Api(code) => is_transient(code),
            Self::Refresh(error) => matches!(error, ClientError::Transport(_) | ClientError::Timeout(_)),
            Self::MissingArgument(_) | Self::MissingScope(_) => false,
        }
    }
}

impl std::fmt::Display for SlackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingArgument(name) => write!(f, "falta o campo obrigatório {name}"),
            Self::Api(code) => write!(f, "o Slack recusou o pedido: {code}"),
            Self::MissingScope(needed) => write!(f, "o login do Slack não tem a permissão {} que este pedido precisa (missing_scope): \
                reconecte o Slack em Integrações para autorizar", needed.as_deref().unwrap_or("nova")),
            Self::RateLimited(Some(seconds)) => {
                write!(f, "o Slack limitou as chamadas (HTTP 429); tente de novo em {seconds} s")
            }
            Self::RateLimited(None) => write!(f, "o Slack limitou as chamadas (HTTP 429); tente de novo mais tarde"),
            Self::Http(status) => write!(f, "o Slack respondeu HTTP {status}"),
            Self::Network(reason) => write!(f, "falha ao falar com o Slack: {reason}"),
            Self::Refresh(error) => write!(f, "o Slack recusou o token e a renovação falhou: {error}"),
        }
    }
}

impl ServerHandler for SlackServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(tools()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let args = request.arguments.unwrap_or_default();
        let Some(result) = self.run(&request.name, &args).await else {
            return Err(ErrorData::invalid_params(format!("ferramenta desconhecida: {}", request.name), None));
        };
        let output = match result {
            Ok(value) => CallToolResult::success(vec![ContentBlock::text(value.to_string())]),
            Err(error) if error.lost_login() => {
                return Err(ErrorData::new(AUTH_EXPIRED_CODE, error.to_string(), None));
            }
            Err(error) => CallToolResult::error(vec![ContentBlock::text(error.to_string())]),
        };
        Ok(CallToolResponse::Complete(output))
    }
}

/// Token de usuário na resposta do `oauth.v2.access`, na troca do código ou na renovação.
pub(super) fn user_token(body: &[u8]) -> Result<TokenResponse, OAuthError> {
    let invalid = || OAuthError::Network("resposta JSON do endpoint de token inválida".into());
    let envelope: TokenEnvelope = serde_json::from_slice(body).map_err(|_| invalid())?;
    if !envelope.ok {
        let error = envelope.error.unwrap_or_default();
        if matches!(error.as_str(), "invalid_refresh_token" | "token_expired") {
            return Err(OAuthError::InvalidGrant(format!(
                "{error}: autorização expirada ou revogada pelo provedor"
            )));
        }
        // Rede, não login: o chamador recebe erro comum e os tokens ficam.
        if is_transient(&error) {
            return Err(OAuthError::Network(format!("o Slack está indisponível agora ({error})")));
        }
        let (code, message) = map_oauth_error_code(&error, None);
        return Err(OAuthError::ProviderError {
            error: code,
            description: Some(message),
        });
    }
    match envelope.authed_user.filter(|user| user["access_token"].is_string()) {
        Some(user) => serde_json::from_value(user).map_err(|_| invalid()),
        None => serde_json::from_slice(body).map_err(|_| invalid()),
    }
}

fn tools() -> Vec<Tool> {
    vec![
        tool(
            "search_messages",
            "Busca mensagens no Slack com a sintaxe de busca do Slack (in:#canal, from:@pessoa, after:2026-01-31).",
            json!({
                "query": { "type": "string", "description": "Texto e filtros da busca do Slack" },
                "count": { "type": "integer", "minimum": 1, "maximum": 100, "description": "Resultados por página (padrão 20)" },
                "page": { "type": "integer", "minimum": 1, "description": "Página, a partir de 1" }
            }),
            &["query"],
            true,
        ),
        tool(
            "channel_history",
            "Lê as mensagens mais recentes de um canal ou conversa. O Slack entrega até 15 por chamada a este app; use next_cursor para continuar.",
            json!({
                "channel": { "type": "string", "description": "Id do canal ou da conversa (C…, G…, D…)" },
                "limit": { "type": "integer", "minimum": 1, "description": "Mensagens pedidas (o Slack corta em 15)" },
                "cursor": { "type": "string", "description": "next_cursor da página anterior" },
                "oldest": { "type": "string", "description": "ts mínimo (epoch em segundos)" },
                "latest": { "type": "string", "description": "ts máximo (epoch em segundos)" }
            }),
            &["channel"],
            true,
        ),
        tool(
            "thread_replies",
            "Lê as respostas de uma conversa (thread). O Slack entrega até 15 por chamada a este app; use next_cursor para continuar.",
            json!({
                "channel": { "type": "string", "description": "Id do canal da conversa" },
                "ts": { "type": "string", "description": "ts da mensagem que abriu a conversa" },
                "cursor": { "type": "string", "description": "next_cursor da página anterior" }
            }),
            &["channel", "ts"],
            true,
        ),
        tool(
            "list_channels",
            "Lista os canais a que a pessoa tem acesso, com id, nome, privacidade e número de membros.",
            json!({
                "types": {
                    "type": "string",
                    "enum": ["public_channel,private_channel", "public_channel", "private_channel"],
                    "description": "Canais públicos, privados ou os dois (padrão)"
                },
                "cursor": { "type": "string", "description": "next_cursor da página anterior" },
                "limit": { "type": "integer", "minimum": 1, "maximum": 1000, "description": "Canais por página (padrão 1000)" },
                "exclude_archived": { "type": "boolean", "description": "Deixa de fora os arquivados (padrão sim)" }
            }),
            &[],
            true,
        ),
        tool(
            "user_info",
            "Mostra id, nome, nome real e nome de exibição de uma pessoa do Slack.",
            json!({ "user": { "type": "string", "description": "Id da pessoa (U…)" } }),
            &["user"],
            true,
        ),
        tool(
            "send_message",
            "Envia uma mensagem no Slack com o nome da pessoa conectada; com thread_ts, responde na conversa.",
            json!({
                "channel": { "type": "string", "description": "Id do canal ou da conversa direta" },
                "text": { "type": "string", "description": "Texto da mensagem" },
                "thread_ts": { "type": "string", "description": "ts da mensagem da conversa a responder" }
            }),
            &["channel", "text"],
            false,
        ),
    ]
}

fn tool(name: &'static str, description: &'static str, properties: Value, required: &[&str], read_only: bool) -> Tool {
    let schema = json!({ "type": "object", "properties": properties, "required": required });
    let schema = schema.as_object().cloned().unwrap_or_default();
    Tool::new(name, description, Arc::new(schema)).with_annotations(ToolAnnotations::new().read_only(read_only))
}

fn is_auth_error(code: &str) -> bool {
    matches!(code, "invalid_auth" | "token_expired")
}

fn is_transient(code: &str) -> bool {
    matches!(code, "internal_error" | "service_unavailable" | "fatal_error" | "request_timeout" | "ratelimited")
}

// Renovar não traz de volta app removido, token revogado ou conta desativada.
fn is_revoked(code: &str) -> bool {
    matches!(code, "token_revoked" | "account_inactive" | "not_authed")
}

fn network_error(error: reqwest::Error) -> SlackError {
    SlackError::Network(error.without_url().to_string())
}

fn message_page(body: &Value) -> Value {
    json!({
        "messages": map_array(&body["messages"], message),
        "has_more": body["has_more"].as_bool().unwrap_or(false),
        "next_cursor": next_cursor(body),
        "note": UNLISTED_APP_NOTE,
    })
}

fn message(source: &Value) -> Value {
    let mut out = pick(source, &["user", "text", "ts", "thread_ts", "reply_count"]);
    insert_files(&mut out, source);
    insert_date(&mut out, source);
    Value::Object(out)
}

fn search_match(source: &Value) -> Value {
    let mut out = pick(source, &["user", "username", "text", "ts", "permalink"]);
    out.insert(
        "channel".to_owned(),
        Value::Object(pick(&source["channel"], &["id", "name", "is_private"])),
    );
    insert_files(&mut out, source);
    insert_date(&mut out, source);
    Value::Object(out)
}

/// Os anexos da mensagem, curtos: o id abre a foto ou o áudio pelo `assistant_media`.
fn insert_files(out: &mut Map<String, Value>, source: &Value) {
    let files = map_array(&source["files"], |file| {
        let mut out = pick(file, &["id", "name", "title", "mimetype", "filetype", "size"]);
        // O plano gratuito esconde o arquivo antigo: o modelo vê que ele existe e que não abre.
        if is_hidden(file) {
            out.insert("hidden".to_owned(), Value::Bool(true));
        }
        Value::Object(out)
    });
    if !files.is_empty() {
        out.insert("files".to_owned(), Value::Array(files));
    }
}

fn is_hidden(file: &Value) -> bool {
    file["mode"].as_str() == Some("hidden_by_limit")
}

fn is_refused(status: reqwest::StatusCode) -> bool {
    matches!(status, reqwest::StatusCode::UNAUTHORIZED | reqwest::StatusCode::FORBIDDEN)
}

async fn download(client: &reqwest::Client, url: &reqwest::Url, token: &str) -> Result<reqwest::Response, SlackFileError> {
    client.get(url.clone()).bearer_auth(token).send().await.map_err(|error| {
        if error.is_redirect() {
            SlackFileError::Failed("o Slack mandou o arquivo para fora dos domínios dele; o download parou".to_owned())
        } else {
            SlackFileError::Failed(network_error(error).to_string())
        }
    })
}

/// O endereço é do Slack: https num dos domínios dele, ou a origem da própria API (o dublê dos testes).
fn slack_url(url: &reqwest::Url, own: Option<&reqwest::Url>) -> bool {
    if own.is_some_and(|own| own.origin() == url.origin()) {
        return true;
    }
    let Some(host) = url.host_str() else { return false };
    url.scheme() == "https" && SLACK_DOMAINS.iter().any(|domain| host == *domain || host.strip_suffix(domain).is_some_and(|rest| rest.ends_with('.')))
}

/// Cliente do download: cada redirecionamento passa pela mesma conferência de domínio do primeiro endereço.
fn download_client(own: Option<reqwest::Url>) -> Result<reqwest::Client, SlackFileError> {
    let policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= MAX_REDIRECTS || !slack_url(attempt.url(), own.as_ref()) {
            attempt.error("redirecionamento recusado: o arquivo só sai dos domínios do Slack")
        } else {
            attempt.follow()
        }
    });
    http_client().timeout(DOWNLOAD_TIMEOUT).redirect(policy).build()
        .map_err(|error| SlackFileError::Failed(format!("o cliente do download não abriu: {error}")))
}

fn next_cursor(body: &Value) -> Value {
    body["response_metadata"]["next_cursor"]
        .as_str()
        .filter(|cursor| !cursor.is_empty())
        .map_or(Value::Null, Value::from)
}

/// Data ISO em UTC do `ts` do Slack (segundos epoch com micro, em texto).
fn insert_date(out: &mut Map<String, Value>, source: &Value) {
    let seconds = source["ts"]
        .as_str()
        .and_then(|ts| ts.split('.').next())
        .and_then(|seconds| seconds.parse().ok());
    if let Some(date) = seconds.and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0)) {
        out.insert(
            "date".to_owned(),
            Value::from(date.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
        );
    }
}

fn map_array(value: &Value, shape: impl Fn(&Value) -> Value) -> Vec<Value> {
    value.as_array().map(|items| items.iter().map(shape).collect()).unwrap_or_default()
}

fn pick(source: &Value, keys: &[&str]) -> Map<String, Value> {
    keys.iter()
        .filter_map(|key| {
            source
                .get(*key)
                .filter(|value| !value.is_null())
                .map(|value| ((*key).to_owned(), value.clone()))
        })
        .collect()
}

fn push_optional(form: &mut Vec<(&'static str, String)>, args: &JsonObject, keys: &[&'static str]) {
    for key in keys {
        if let Some(value) = text_arg(args, key) {
            form.push((key, value));
        }
    }
}

fn required(args: &JsonObject, key: &'static str) -> Result<String, SlackError> {
    text_arg(args, key).ok_or(SlackError::MissingArgument(key))
}

fn text_arg(args: &JsonObject, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_owned)
}

fn number_arg(args: &JsonObject, key: &str) -> Option<u64> {
    args.get(key).and_then(Value::as_u64)
}

#[cfg(test)]
mod tests;
