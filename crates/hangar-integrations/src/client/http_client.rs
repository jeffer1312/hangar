//! Cliente HTTP do transporte Streamable HTTP que aproveita resposta JSON-RPC entregue com status
//! de erro HTTP.

use std::collections::HashMap;
use std::sync::Arc;

use futures_util::stream::BoxStream;
use http::{HeaderName, HeaderValue};
use rmcp::model::{ClientJsonRpcMessage, JsonRpcMessage, RequestId, ServerJsonRpcMessage};
use rmcp::transport::streamable_http_client::{
    SseError, StreamableHttpClient, StreamableHttpError, StreamableHttpPostResponse,
};
use sse_stream::Sse;

/// `reqwest::Client` com a configuração do cliente padrão do rmcp, mais uma tolerância: o rmcp só
/// aproveita corpo de erro JSON-RPC em status HTTP não 2xx, e o MCP do Google responde 403 com
/// `result` válido (a lista de ferramentas, ou o aviso de API desligada no `tools/call`).
#[derive(Clone)]
pub(super) struct HttpClient(reqwest::Client);

impl HttpClient {
    pub(super) fn new() -> Self {
        Self(
            reqwest::Client::builder()
                .pool_max_idle_per_host(0)
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("cliente reqwest padrão"),
        )
    }
}

/// Resposta JSON-RPC ao pedido `request_id` dentro do texto `HTTP <status>: <corpo>` que o rmcp
/// 3.5 monta para status HTTP não 2xx; só vale com o mesmo `id` do pedido.
fn result_behind_error_status(
    request_id: &RequestId,
    error_text: &str,
) -> Option<ServerJsonRpcMessage> {
    let (_, body) = error_text.strip_prefix("HTTP ")?.split_once(": ")?;
    match serde_json::from_str::<ServerJsonRpcMessage>(body).ok()? {
        JsonRpcMessage::Response(response) if &response.id == request_id => {
            Some(JsonRpcMessage::Response(response))
        }
        _ => None,
    }
}

fn request_id(message: &ClientJsonRpcMessage) -> Option<RequestId> {
    match message {
        JsonRpcMessage::Request(request) => Some(request.id.clone()),
        _ => None,
    }
}

impl StreamableHttpClient for HttpClient {
    type Error = reqwest::Error;

    async fn post_message(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session_id: Option<Arc<str>>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<StreamableHttpPostResponse, StreamableHttpError<Self::Error>> {
        let request_id = request_id(&message);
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
        let request_id = request_id(&message);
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
                Some(response) => Ok(StreamableHttpPostResponse::Json(response, None)),
                None => Err(StreamableHttpError::UnexpectedServerResponse(text)),
            }
        }
        other => other,
    }
}
