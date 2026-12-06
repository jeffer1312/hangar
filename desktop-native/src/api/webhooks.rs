//! Rotas `/api/webhooks*` no app desktop nativo.
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Api, Failure};

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct WebhooksStatus {
    #[serde(default)]
    pub connect_linked: bool,
    #[serde(default)]
    pub connect_running: bool,
    #[serde(default)]
    pub connect_enabled: bool,
    #[serde(default)]
    pub hook_host: Option<String>,
    #[serde(default)]
    pub hook_published: bool,
    #[serde(default)]
    pub hook_reached: bool,
    #[serde(default)]
    pub listener_open: bool,
    #[serde(default)]
    pub listener_error: Option<String>,
    #[serde(default)]
    pub connect_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct WebhookBridge {
    pub id: String,
    pub token: String,
    pub name: String,
    pub port: u16,
    #[serde(default)]
    pub target_path: String,
    pub scope: String,
    #[serde(default)]
    pub session_name: Option<String>,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub allowed_methods: Vec<String>,
    #[serde(default)]
    pub rate_limit_per_min: Option<u32>,
    #[serde(default)]
    pub max_body_bytes: usize,
    #[serde(default)]
    pub allowed_ips: Vec<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub request_count: u64,
    #[serde(default)]
    pub last_status: Option<u16>,
    #[serde(default)]
    pub last_request_at_ms: Option<u64>,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub updated_at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct CapturedWebhookRequest {
    pub id: String,
    pub webhook_id: String,
    #[serde(default)]
    pub received_at_ms: u64,
    pub method: String,
    pub subpath: String,
    #[serde(default)]
    pub query: Option<String>,
    pub target_url: String,
    #[serde(default)]
    pub source_ip: Option<String>,
    #[serde(default)]
    pub status: Option<u16>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub is_replay: bool,
    #[serde(default)]
    pub replay_of: Option<String>,
    #[serde(default)]
    pub request_headers: Vec<(String, String)>,
    #[serde(default)]
    pub request_body: String,
    #[serde(default)]
    pub request_body_is_binary: bool,
    #[serde(default)]
    pub request_body_truncated: bool,
    #[serde(default)]
    pub request_size: usize,
    #[serde(default)]
    pub response_headers: Vec<(String, String)>,
    #[serde(default)]
    pub response_body: String,
    #[serde(default)]
    pub response_body_is_binary: bool,
    #[serde(default)]
    pub response_body_truncated: bool,
    #[serde(default)]
    pub response_size: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct WebhooksList {
    pub status: WebhooksStatus,
    #[serde(default)]
    pub webhooks: Vec<WebhookBridge>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct WebhookRequestsList {
    #[serde(default)]
    pub requests: Vec<CapturedWebhookRequest>,
    #[serde(default)]
    pub capacity: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct CreateWebhookBody {
    pub name: String,
    pub port: u16,
    pub target_path: String,
    pub scope: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_name: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub allowed_methods: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate_limit_per_min: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_body_bytes: Option<usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub allowed_ips: Vec<String>,
}

fn parse<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, Failure> {
    serde_json::from_value(value).map_err(|_| Failure::local("invalid_response"))
}

pub fn build_curl(req: &CapturedWebhookRequest) -> String {
    let esc = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let mut parts = vec![format!("curl -X {}", esc(&req.method)), esc(&req.target_url)];
    for (k, v) in &req.request_headers {
        if k.eq_ignore_ascii_case("content-length") || k.eq_ignore_ascii_case("host") {
            continue;
        }
        parts.push(format!("-H {}", esc(&format!("{k}: {v}"))));
    }
    if !req.request_body.is_empty() && !req.request_body_is_binary {
        parts.push(format!("--data-raw {}", esc(&req.request_body)));
    }
    parts.join(" \\\n  ")
}

impl Api {
    pub async fn list_webhooks(&self) -> Result<WebhooksList, Failure> {
        parse(self.server_read(&["webhooks"], &[], 15).await?)
    }

    pub async fn create_webhook(&self, body: &CreateWebhookBody) -> Result<(WebhookBridge, WebhooksStatus), Failure> {
        let payload = serde_json::to_value(body).map_err(|_| Failure::local("invalid_body"))?;
        let val = self.server_send(Method::POST, &["webhooks"], Some(payload), 60).await?;
        let webhook: WebhookBridge = parse(val.get("webhook").cloned().unwrap_or(Value::Null))?;
        let status: WebhooksStatus = parse(val.get("status").cloned().unwrap_or(Value::Null))?;
        Ok((webhook, status))
    }

    pub async fn pause_webhook(&self, id: &str) -> Result<WebhookBridge, Failure> {
        let val = self.server_send(Method::POST, &["webhooks", id, "pause"], Some(json!({})), 15).await?;
        parse(val.get("webhook").cloned().unwrap_or(Value::Null))
    }

    pub async fn resume_webhook(&self, id: &str) -> Result<WebhookBridge, Failure> {
        let val = self.server_send(Method::POST, &["webhooks", id, "resume"], Some(json!({})), 15).await?;
        parse(val.get("webhook").cloned().unwrap_or(Value::Null))
    }

    pub async fn rotate_webhook(&self, id: &str) -> Result<WebhookBridge, Failure> {
        let val = self.server_send(Method::POST, &["webhooks", id, "rotate"], Some(json!({})), 15).await?;
        parse(val.get("webhook").cloned().unwrap_or(Value::Null))
    }

    pub async fn delete_webhook(&self, id: &str) -> Result<(), Failure> {
        let _ = self.server_send(Method::DELETE, &["webhooks", id], None, 15).await?;
        Ok(())
    }

    pub async fn list_webhook_requests(&self, id: &str, limit: usize) -> Result<WebhookRequestsList, Failure> {
        let limit_s = limit.to_string();
        parse(self.server_read(&["webhooks", id, "requests"], &[("limit", &limit_s)], 15).await?)
    }

    pub async fn clear_webhook_requests(&self, id: &str) -> Result<(), Failure> {
        let _ = self.server_send(Method::DELETE, &["webhooks", id, "requests"], None, 15).await?;
        Ok(())
    }

    pub async fn replay_webhook_request(&self, id: &str, req_id: &str) -> Result<CapturedWebhookRequest, Failure> {
        let val = self
            .server_send(Method::POST, &["webhooks", id, "requests", req_id, "replay"], Some(json!({})), 35)
            .await?;
        parse(val.get("request").cloned().unwrap_or(Value::Null))
    }

    /// Abre o stream SSE do inspetor (`GET /api/webhooks/{id}/events`).
    pub async fn webhook_events(&self, id: &str) -> Result<reqwest::Response, Failure> {
        self.server_events(&["webhooks", id, "events"]).await
    }
}
