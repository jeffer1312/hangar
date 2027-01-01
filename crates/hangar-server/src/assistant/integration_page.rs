//! Uma página de uma ferramenta de leitura de integração, pedida pelo servidor como o Assistente, sem rodada e sem cartão: a
//! agenda de hoje e os canais do Slack.
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use axum::Router;
use axum::http::HeaderMap;
use hangar_integrations::{IntegrationConfig, TRUNCATION_NOTICE, unwrap_external_result, without_external_notice};
use rmcp::model::CallToolResult;
use serde_json::Value;

use super::call::excerpt;
use crate::mcp::identity::Origin;
use crate::mcp::integrations as checked;
use crate::routes::AppState;

const REASON_MAX: usize = 300;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum PageError {
    /// A chamada não saiu ou caiu; `code` é o do serviço de integrações.
    Failed { code: String, reason: String },
    /// A ferramenta respondeu com erro.
    Refused(String),
    /// A resposta passou do teto, e um JSON cortado não se lê.
    Cut,
    /// O começo do que veio fora do formato.
    Odd(String),
}

impl PageError {
    fn failed(integration: &str, error: &str) -> Self {
        let is_code = |code: &str| code.contains('_') && code.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_');
        let (code, reason) = error.split_once(": ").filter(|(code, _)| is_code(code)).unwrap_or(("failed", error));
        Self::Failed { code: code.to_owned(), reason: shown(integration, reason) }
    }

    pub(super) fn odd(page: &Value) -> Self {
        Self::Odd(excerpt(&page.to_string(), REASON_MAX))
    }

    /// O que vai ao log: o resto pode trazer o texto de fora.
    pub(super) fn kind(&self) -> &str {
        match self {
            Self::Failed { code, .. } => code,
            Self::Refused(_) => "refused",
            Self::Cut => "cut",
            Self::Odd(_) => "odd",
        }
    }

    /// O motivo para a tela; `service` com o artigo ("o Slack").
    pub(super) fn reason(self, service: &str) -> String {
        match self {
            Self::Failed { reason, .. } | Self::Refused(reason) => reason,
            Self::Cut => format!("{service} respondeu mais do que cabe numa leitura"),
            Self::Odd(body) => format!("{service} respondeu fora do formato: {body}"),
        }
    }
}

fn shown(integration: &str, text: &str) -> String {
    excerpt(&without_external_notice(integration, text), REASON_MAX)
}

/// O JSON que `tool` devolveu. Quem chama confere os campos dele.
pub(super) async fn read_page(st: &AppState, api: &Router, config: &IntegrationConfig, tool: &str, args: Value) -> Result<Value, PageError> {
    let result = checked::execute_checked_call(st, api, &st.current_server_id(), &HeaderMap::new(), Origin::Assistant.as_str(),
        Origin::Assistant, None, config.clone(), tool, args, None, false, Arc::new(AtomicBool::new(false))).await
        .map_err(|error| PageError::failed(&config.id, &error))?;
    parsed(&config.id, &result)
}

fn parsed(integration: &str, result: &CallToolResult) -> Result<Value, PageError> {
    let text = result.content.first().and_then(|content| content.as_text()).map_or("", |content| content.text.as_str());
    if result.is_error == Some(true) {
        return Err(PageError::Refused(shown(integration, text)));
    }
    if text.ends_with(TRUNCATION_NOTICE) {
        return Err(PageError::Cut);
    }
    let body = unwrap_external_result(integration, text).unwrap_or(text);
    serde_json::from_str(body).map_err(|_| PageError::Odd(excerpt(body, REASON_MAX)))
}

#[cfg(test)]
mod tests {
    use hangar_integrations::{MAX_RESPONSE_BYTES, wrap_external_result};
    use rmcp::model::ContentBlock;
    use serde_json::json;

    use super::*;

    fn wrapped(text: &str) -> Vec<ContentBlock> {
        vec![ContentBlock::text(wrap_external_result("slack-1", text))]
    }

    #[test]
    fn a_page_is_read_through_the_external_content_envelope() {
        let page = json!({"channels": [{"id": "C1", "name": "geral"}], "next_cursor": ""});
        assert_eq!(parsed("slack-1", &CallToolResult::success(wrapped(&page.to_string()))), Ok(page));
        let cut = "x".repeat(MAX_RESPONSE_BYTES + 1);
        assert_eq!(parsed("slack-1", &CallToolResult::success(wrapped(&cut))), Err(PageError::Cut));
        assert_eq!(parsed("slack-1", &CallToolResult::success(wrapped("sem acesso"))), Err(PageError::Odd("sem acesso".into())));
        assert_eq!(parsed("slack-1", &CallToolResult::error(wrapped("sem permissão"))), Err(PageError::Refused("sem permissão".into())));
    }

    #[test]
    fn the_reason_is_for_the_person_and_the_log_gets_only_the_code() {
        let remote = format!("integration_upstream_error: erro remoto MCP (-32603):\n{}", wrap_external_result("slack-1", &"ana@example.com ".repeat(100)));
        let error = PageError::failed("slack-1", &remote);
        assert_eq!(error.kind(), "integration_upstream_error");
        let reason = error.reason("o Slack");
        assert!(reason.starts_with("erro remoto MCP (-32603): ana@example.com"), "sem o código nem o aviso para a IA: {reason}");
        assert!(reason.chars().count() <= REASON_MAX + 1, "{}", reason.len());
        for error in [PageError::failed("slack-1", "Plantão: ana@example.com"), PageError::Refused("ana@example.com".into()), PageError::Odd("ana@example.com".into())] {
            assert!(!error.kind().contains("ana"), "{error:?}");
        }
    }
}
