//! Cliente HTTP do transporte Streamable HTTP que aproveita resposta JSON-RPC entregue com status
//! de erro HTTP.

use std::collections::HashMap;
use std::sync::Arc;

use futures_util::stream::BoxStream;
use hangar_core::net::http_client;
use http::{HeaderName, HeaderValue};
use rmcp::model::{
    ClientJsonRpcMessage, ClientRequest, JsonRpcMessage, RequestId, ServerJsonRpcMessage,
};
use rmcp::transport::streamable_http_client::{
    SseError, StreamableHttpClient, StreamableHttpError, StreamableHttpPostResponse,
};
use sse_stream::Sse;

/// Cliente comum do servidor com as opções do cliente padrão do rmcp, mais uma tolerância: o rmcp só
/// aproveita corpo de erro JSON-RPC em status HTTP não 2xx, e o MCP do Google responde 403 com
/// `result` válido (a lista de ferramentas, ou o aviso de API desligada no `tools/call`).
#[derive(Clone)]
pub(super) struct McpHttpClient(reqwest::Client);

impl McpHttpClient {
    pub(super) fn new() -> Self {
        Self(
            http_client()
                .pool_max_idle_per_host(0)
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("cliente reqwest padrão"),
        )
    }
}

/// Resposta JSON-RPC ao pedido `request_id` dentro do texto `HTTP <status>: <corpo>` que o rmcp
/// monta para status HTTP não 2xx; só vale com o mesmo `id` do pedido. O 401 fica como erro para a
/// renovação do OAuth rodar.
fn result_behind_error_status(
    request_id: &RequestId,
    error_text: &str,
) -> Option<ServerJsonRpcMessage> {
    let (status, body) = error_text.strip_prefix("HTTP ")?.split_once(": ")?;
    if status.starts_with("401") {
        return None;
    }
    let message = serde_json::from_str::<ServerJsonRpcMessage>(body).ok()?;
    matches!(&message, JsonRpcMessage::Response(response) if &response.id == request_id)
        .then_some(message)
}

/// O `initialize` fica de fora: o texto do erro perdeu o `Mcp-Session-Id`, e seguir sem ele faria os
/// pedidos seguintes falharem longe da causa.
fn recoverable_request(message: &ClientJsonRpcMessage) -> Option<RequestId> {
    match message {
        JsonRpcMessage::Request(request)
            if !matches!(request.request, ClientRequest::InitializeRequest(_)) =>
        {
            Some(request.id.clone())
        }
        _ => None,
    }
}

impl StreamableHttpClient for McpHttpClient {
    type Error = reqwest::Error;

    async fn post_message(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session_id: Option<Arc<str>>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<StreamableHttpPostResponse, StreamableHttpError<Self::Error>> {
        let request_id = recoverable_request(&message);
        let outcome = self
            .0
            .post_message(uri, message, session_id, auth_header, custom_headers)
            .await;
        recover(request_id.as_ref(), outcome)
    }

    async fn post_message_with_max_sse_event_size(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session_id: Option<Arc<str>>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
        max_sse_event_size: usize,
    ) -> Result<StreamableHttpPostResponse, StreamableHttpError<Self::Error>> {
        let request_id = recoverable_request(&message);
        let outcome = self
            .0
            .post_message_with_max_sse_event_size(
                uri,
                message,
                session_id,
                auth_header,
                custom_headers,
                max_sse_event_size,
            )
            .await;
        recover(request_id.as_ref(), outcome)
    }

    async fn delete_session(
        &self,
        uri: Arc<str>,
        session_id: Arc<str>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<(), StreamableHttpError<Self::Error>> {
        self.0
            .delete_session(uri, session_id, auth_header, custom_headers)
            .await
    }

    async fn get_stream(
        &self,
        uri: Arc<str>,
        session_id: Option<Arc<str>>,
        last_event_id: Option<String>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<BoxStream<'static, Result<Sse, SseError>>, StreamableHttpError<Self::Error>> {
        self.0
            .get_stream(uri, session_id, last_event_id, auth_header, custom_headers)
            .await
    }

    async fn get_stream_with_max_sse_event_size(
        &self,
        uri: Arc<str>,
        session_id: Option<Arc<str>>,
        last_event_id: Option<String>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
        max_sse_event_size: usize,
    ) -> Result<BoxStream<'static, Result<Sse, SseError>>, StreamableHttpError<Self::Error>> {
        self.0
            .get_stream_with_max_sse_event_size(
                uri,
                session_id,
                last_event_id,
                auth_header,
                custom_headers,
                max_sse_event_size,
            )
            .await
    }
}

fn recover(
    request_id: Option<&RequestId>,
    outcome: Result<StreamableHttpPostResponse, StreamableHttpError<reqwest::Error>>,
) -> Result<StreamableHttpPostResponse, StreamableHttpError<reqwest::Error>> {
    match outcome {
        Err(StreamableHttpError::UnexpectedServerResponse(text)) => {
            match request_id.and_then(|id| result_behind_error_status(id, &text)) {
                Some(response) => {
                    let status = text.split_once(": ").map_or("", |(status, _)| status);
                    tracing::warn!(
                        status,
                        "resposta JSON-RPC aproveitada de status HTTP de erro"
                    );
                    Ok(StreamableHttpPostResponse::Json(response, None))
                }
                None => Err(StreamableHttpError::UnexpectedServerResponse(text)),
            }
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn request(method: &str) -> ClientJsonRpcMessage {
        let params = if method == "initialize" {
            json!({"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}})
        } else {
            json!({})
        };
        serde_json::from_value(
            json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": params}),
        )
        .unwrap()
    }

    fn error_text(status: &str, id: u64) -> String {
        format!(r#"HTTP {status}: {{"jsonrpc":"2.0","id":{id},"result":{{"tools":[]}}}}"#)
    }

    #[test]
    fn keeps_the_result_of_a_403_with_the_same_id() {
        let id = recoverable_request(&request("tools/list")).unwrap();
        assert!(result_behind_error_status(&id, &error_text("403 Forbidden", 7)).is_some());
        assert!(result_behind_error_status(&id, &error_text("403 Forbidden", 8)).is_none());
    }

    #[test]
    fn leaves_401_and_initialize_as_errors() {
        let id = recoverable_request(&request("tools/list")).unwrap();
        assert!(result_behind_error_status(&id, &error_text("401 Unauthorized", 7)).is_none());
        assert!(recoverable_request(&request("initialize")).is_none());
    }
}
