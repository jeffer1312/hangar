//! Tipos, limites e validações das pontes de webhook e das requisições capturadas no inspetor.
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use crate::ip::parse_ip_rule;

/// Porta loopback dedicada ao listener de webhooks (fora de `hangar_auth`).
pub const WEBHOOK_PORT: u16 = 8770;
/// Quantidade máxima de requisições mantidas em memória por ponte.
pub const RING_CAPACITY: usize = 50;
/// Teto padrão de corpo aceito em cada pedido recebido pela borda (1 MiB).
pub const DEFAULT_MAX_BODY_BYTES: usize = 1024 * 1024;
/// Teto máximo configurável de corpo (10 MiB).
pub const HARD_MAX_BODY_BYTES: usize = 10 * 1024 * 1024;
/// Teto de bytes guardados em memória por corpo (requisição ou resposta) no inspetor (256 KiB).
pub const CAPTURE_BODY_LIMIT: usize = 256 * 1024;
/// Teto configurável de pedidos por minuto.
pub const MAX_RATE_LIMIT_PER_MIN: u32 = 6000;
/// Quantidade máxima de pontes cadastradas simultaneamente na máquina.
pub const MAX_BRIDGES: usize = 100;

/// Ciclo de vida de uma ponte de webhook.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebhookScope {
    /// Persiste em `~/.hangar/webhooks.json` e sobrevive a reinícios.
    Machine,
    /// Fica em memória e é removida ao fechar a sessão vinculada.
    Session,
}

/// Definição interna de uma ponte de webhook.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct WebhookRecord {
    pub id: String,
    pub token: String,
    pub name: String,
    pub port: u16,
    #[serde(default)]
    pub target_path: String,
    pub scope: WebhookScope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_name: Option<String>,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub allowed_methods: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_limit_per_min: Option<u32>,
    #[serde(default = "default_max_body")]
    pub max_body_bytes: usize,
    #[serde(default)]
    pub allowed_ips: Vec<String>,
    pub created_at: u64,
    pub updated_at: u64,
}

fn default_max_body() -> usize {
    DEFAULT_MAX_BODY_BYTES
}

/// Visão pública de uma ponte de webhook enviada para a UI, MCP e CLI.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebhookView {
    pub id: String,
    pub token: String,
    pub name: String,
    pub port: u16,
    pub target_path: String,
    pub scope: WebhookScope,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_name: Option<String>,
    pub paused: bool,
    pub allowed_methods: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate_limit_per_min: Option<u32>,
    pub max_body_bytes: usize,
    pub allowed_ips: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub request_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_status: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_request_at_ms: Option<u64>,
    pub created_at: u64,
    pub updated_at: u64,
}

/// Pedido de criação de uma ponte de webhook.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateWebhook {
    pub name: String,
    pub port: u16,
    #[serde(default)]
    pub target_path: String,
    #[serde(default = "default_scope")]
    pub scope: WebhookScope,
    #[serde(default)]
    pub session_name: Option<String>,
    #[serde(default)]
    pub allowed_methods: Vec<String>,
    #[serde(default)]
    pub rate_limit_per_min: Option<u32>,
    #[serde(default)]
    pub max_body_bytes: Option<usize>,
    #[serde(default)]
    pub allowed_ips: Vec<String>,
}

fn default_scope() -> WebhookScope {
    WebhookScope::Machine
}

fn deserialize_double_option<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

/// Pedido de atualização parcial de uma ponte existente.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateWebhook {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub target_path: Option<String>,
    #[serde(default)]
    pub paused: Option<bool>,
    #[serde(default)]
    pub allowed_methods: Option<Vec<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub rate_limit_per_min: Option<Option<u32>>,
    #[serde(default)]
    pub max_body_bytes: Option<usize>,
    #[serde(default)]
    pub allowed_ips: Option<Vec<String>>,
}

/// Requisição capturada em memória para o inspetor ao vivo e reenvio.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapturedRequest {
    pub id: String,
    pub webhook_id: String,
    pub received_at_ms: u64,
    pub method: String,
    pub subpath: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    pub target_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_ip: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub duration_ms: u64,
    pub is_replay: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replay_of: Option<String>,
    pub request_headers: Vec<(String, String)>,
    pub request_body: String,
    pub request_body_is_binary: bool,
    pub request_body_truncated: bool,
    pub request_size: usize,
    pub response_headers: Vec<(String, String)>,
    pub response_body: String,
    pub response_body_is_binary: bool,
    pub response_body_truncated: bool,
    pub response_size: usize,
}

/// Erro de domínio das operações de webhook, pronto para resposta HTTP com código estruturado.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebhookError {
    pub status: StatusCode,
    pub code: &'static str,
    pub msg: String,
}

impl WebhookError {
    pub fn new(status: StatusCode, code: &'static str, msg: impl Into<String>) -> Self {
        Self { status, code, msg: msg.into() }
    }

    pub fn invalid(code: &'static str, msg: impl Into<String>) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, code, msg)
    }

    pub fn not_found(code: &'static str, msg: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, code, msg)
    }
}

pub(crate) fn normalize_name(raw: &str) -> Result<String, WebhookError> {
    let trimmed = raw.trim();
    let count = trimmed.chars().count();
    if count == 0 || count > 80 {
        return Err(WebhookError::invalid("erro_webhook_nome_invalido", "o nome do webhook precisa ter entre 1 e 80 caracteres"));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(WebhookError::invalid("erro_webhook_nome_invalido", "o nome do webhook não pode conter caracteres de controle"));
    }
    Ok(trimmed.to_owned())
}

pub(crate) fn normalize_target_path(raw: &str) -> Result<String, WebhookError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "/" {
        return Ok(String::new());
    }
    if trimmed.len() > 256
        || trimmed.contains(['?', '#', '\\'])
        || trimmed.chars().any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(WebhookError::invalid(
            "erro_webhook_caminho_invalido",
            "o caminho-alvo local não pode ter espaços, query nem caracteres inválidos",
        ));
    }
    let normalized = if trimmed.starts_with('/') { trimmed.to_owned() } else { format!("/{trimmed}") };
    if normalized.split('/').any(|seg| seg == "..") {
        return Err(WebhookError::invalid(
            "erro_webhook_caminho_invalido",
            "o caminho-alvo local não pode conter '..'",
        ));
    }
    Ok(normalized.trim_end_matches('/').to_owned())
}

pub(crate) fn normalize_methods(methods: &[String]) -> Result<Vec<String>, WebhookError> {
    const ALLOWED: [&str; 7] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];
    let mut out = Vec::new();
    for raw in methods {
        let upper = raw.trim().to_ascii_uppercase();
        if upper.is_empty() {
            continue;
        }
        if !ALLOWED.contains(&upper.as_str()) {
            return Err(WebhookError::invalid(
                "erro_webhook_metodo_invalido",
                format!("método HTTP não permitido: {upper}"),
            ));
        }
        if !out.contains(&upper) {
            out.push(upper);
        }
    }
    Ok(out)
}

pub(crate) fn validate_rate_limit(limit: Option<u32>) -> Result<Option<u32>, WebhookError> {
    if let Some(value) = limit
        && !(1..=MAX_RATE_LIMIT_PER_MIN).contains(&value)
    {
        return Err(WebhookError::invalid(
            "erro_webhook_limite_invalido",
            format!("o limite por minuto precisa estar entre 1 e {MAX_RATE_LIMIT_PER_MIN}"),
        ));
    }
    Ok(limit)
}

pub(crate) fn validate_max_body(max_body: usize) -> Result<usize, WebhookError> {
    if !(1024..=HARD_MAX_BODY_BYTES).contains(&max_body) {
        return Err(WebhookError::invalid(
            "erro_webhook_corpo_invalido",
            format!("o tamanho máximo do corpo precisa estar entre 1024 e {HARD_MAX_BODY_BYTES} bytes"),
        ));
    }
    Ok(max_body)
}

pub(crate) fn normalize_allowed_ips(ips: &[String]) -> Result<Vec<String>, WebhookError> {
    let mut out = Vec::new();
    for raw in ips {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if parse_ip_rule(trimmed).is_none() {
            return Err(WebhookError::invalid(
                "erro_webhook_ip_invalido",
                format!("IP ou CIDR inválido: {trimmed}"),
            ));
        }
        if !out.iter().any(|existing| existing == trimmed) {
            out.push(trimmed.to_owned());
        }
    }
    Ok(out)
}

pub(crate) fn normalize_session_name(scope: WebhookScope, raw: Option<&str>) -> Result<Option<String>, WebhookError> {
    match scope {
        WebhookScope::Machine => Ok(None),
        WebhookScope::Session => {
            let trimmed = raw.map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| {
                WebhookError::invalid("erro_webhook_sessao_obrigatoria", "informe a sessão para um webhook ligado à sessão")
            })?;
            Ok(Some(trimmed.to_owned()))
        }
    }
}
