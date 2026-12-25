//! API HTTP do serviço local do OpenCode.

use reqwest::{Method, header};
use serde_json::Value;
use std::fmt;
use std::time::Duration;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const CALL_TIMEOUT: Duration = Duration::from_secs(30);
/// O serviço manda sinais de vida: mais que isto calado é ligação morta.
const SILENCE: Duration = Duration::from_secs(45);

/// Desfecho de um pedido que não deu certo. `NotSent` é o único que prova que o serviço não o recebeu.
#[derive(Clone, Debug, PartialEq)]
pub enum CallError {
    NotSent(String),
    Unknown(String),
    Refused { status: u16, tag: String, message: String },
}

impl CallError {
    pub fn status(&self) -> Option<u16> { if let Self::Refused { status, .. } = self { Some(*status) } else { None } }

    /// O que pode ir ao registro: a mensagem da recusa é texto do OpenCode.
    pub fn cause(&self) -> String {
        match self { Self::Refused { status, tag, .. } => format!("{status} {tag}"), Self::NotSent(detail) | Self::Unknown(detail) => detail.clone() }
    }
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotSent(detail) | Self::Unknown(detail) => f.write_str(detail),
            Self::Refused { status, tag, message } if message.is_empty() => write!(f, "{status} {tag}"),
            Self::Refused { message, .. } => write!(f, "{message:.500}"),
        }
    }
}

/// Dublê do serviço nos testes: recebe método, caminho e corpo.
#[cfg(any(test, feature = "test-support"))]
pub type Responder = std::sync::Arc<dyn Fn(&str, &str, Option<&Value>) -> Result<Value, CallError> + Send + Sync>;

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client, base: String, password: String,
    /// Processo do serviço: outro número é outra execução dele.
    service: u32,
    #[cfg(any(test, feature = "test-support"))]
    fake: Option<Responder>,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.debug_struct("Client").field("base", &self.base).finish_non_exhaustive() }
}

impl Client {
    pub fn new(base: &str, password: &str) -> Result<Self, String> {
        let http = hangar_core::net::http_client().no_proxy().redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT_TIMEOUT).build().map_err(|error| format!("cliente HTTP: {error}"))?;
        Ok(Self {
            http, base: base.trim_end_matches('/').to_owned(), password: password.to_owned(), service: 0,
            #[cfg(any(test, feature = "test-support"))]
            fake: None,
        })
    }

    pub(crate) fn of(self, service: u32) -> Self { Self { service, ..self } }

    pub fn service(&self) -> u32 { self.service }

    #[cfg(any(test, feature = "test-support"))]
    pub fn fake(answer: impl Fn(&str, &str, Option<&Value>) -> Result<Value, CallError> + Send + Sync + 'static) -> Self {
        Self { fake: Some(std::sync::Arc::new(answer)), ..Self::new("http://127.0.0.1:1", "x").unwrap() }
    }

    pub async fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, CallError> {
        self.call_within(CALL_TIMEOUT, method, path, body).await
    }

    pub async fn call_within(&self, limit: Duration, method: &str, path: &str, body: Option<&Value>) -> Result<Value, CallError> {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(fake) = &self.fake { return fake(method, path, body); }
        let method = Method::from_bytes(method.as_bytes()).map_err(|_| CallError::NotSent("método HTTP inválido".into()))?;
        let mut request = self.request(method, path)?.timeout(limit);
        if let Some(body) = body { request = request.header(header::CONTENT_TYPE, "application/json").body(body.to_string()); }
        let response = request.send().await.map_err(failed)?;
        let status = response.status();
        let raw = response.bytes().await.map_err(failed)?;
        if !status.is_success() { return Err(refused(status.as_u16(), &raw)); }
        if raw.is_empty() { return Ok(Value::Null); }
        serde_json::from_slice(&raw).map_err(|_| CallError::Unknown("o OpenCode respondeu algo que não é JSON".into()))
    }

    pub async fn events(&self) -> Result<Events, CallError> {
        let opening = self.request(Method::GET, "/api/event")?.header(header::ACCEPT, "text/event-stream").send();
        let response = tokio::time::timeout(CALL_TIMEOUT, opening).await
            .map_err(|_| CallError::Unknown("o OpenCode não abriu os eventos".into()))?.map_err(failed)?;
        let status = response.status();
        if !status.is_success() { return Err(refused(status.as_u16(), b"")); }
        Ok(Events { response, lines: Sse::default() })
    }

    fn request(&self, method: Method, path: &str) -> Result<reqwest::RequestBuilder, CallError> {
        if !path.starts_with("/api/") { return Err(CallError::NotSent("caminho fora da API do OpenCode".into())); }
        Ok(self.http.request(method, format!("{}{path}", self.base)).basic_auth("opencode", Some(&self.password)))
    }
}

fn failed(error: reqwest::Error) -> CallError {
    let connecting = error.is_connect() || error.is_builder();
    let detail = error.without_url().to_string();
    if connecting { CallError::NotSent(detail) } else { CallError::Unknown(detail) }
}

fn refused(status: u16, raw: &[u8]) -> CallError {
    let body = serde_json::from_slice::<Value>(raw).unwrap_or_default();
    let text = |name: &str| body[name].as_str().unwrap_or_default();
    CallError::Refused { status, tag: text("_tag").chars().take(500).collect(), message: text("message").into() }
}

/// Id do OpenCode (`ses_…`, `msg_…`) que pode entrar num caminho da API ou num nome de arquivo.
pub fn valid_id(prefix: &str, id: &str) -> bool {
    id.strip_prefix(prefix).is_some_and(|rest| !rest.is_empty() && rest.len() <= 128 && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
}

/// Texto alheio num pedaço do caminho ou da consulta.
pub fn segment(text: &str) -> String { percent_encoding::utf8_percent_encode(text, percent_encoding::NON_ALPHANUMERIC).to_string() }

/// Parâmetro que escolhe a pasta do projeto nas rotas de catálogo.
pub fn directory_query(directory: &str) -> String {
    format!("location%5Bdirectory%5D={}", segment(directory))
}

pub struct Events { response: reqwest::Response, lines: Sse }

impl Events {
    /// Os eventos do próximo pedaço; vazio no sinal de vida. Erro é o fim da ligação.
    pub async fn next(&mut self) -> Result<Vec<Value>, CallError> {
        match tokio::time::timeout(SILENCE, self.response.chunk()).await {
            Ok(Ok(Some(chunk))) => Ok(self.lines.push(&chunk)),
            Ok(Ok(None)) => Err(CallError::Unknown("o OpenCode fechou os eventos".into())),
            Ok(Err(error)) => Err(failed(error)),
            Err(_) => Err(CallError::Unknown("o OpenCode parou de mandar sinal de vida".into())),
        }
    }
}

#[derive(Default)]
struct Sse { pending: Vec<u8>, scanned: usize, data: Vec<u8> }

impl Sse {
    fn push(&mut self, chunk: &[u8]) -> Vec<Value> {
        self.pending.extend_from_slice(chunk);
        let (mut found, mut start) = (Vec::new(), 0);
        while let Some(at) = self.pending[self.scanned..].iter().position(|byte| *byte == b'\n').map(|at| at + self.scanned) {
            let line = &self.pending[start..at];
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            if let Some(rest) = line.strip_prefix(b"data:") {
                if !self.data.is_empty() { self.data.push(b'\n'); }
                self.data.extend_from_slice(rest.strip_prefix(b" ").unwrap_or(rest));
            } else if line.is_empty() && !self.data.is_empty() {
                match serde_json::from_slice(&self.data) {
                    Ok(event) => found.push(event),
                    Err(error) => tracing::warn!(%error, "evento do OpenCode ilegível"),
                }
                self.data.clear();
            }
            start = at + 1;
            self.scanned = start;
        }
        self.pending.drain(..start);
        self.scanned = self.pending.len();
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_event_cut_between_chunks_arrives_whole_and_the_heartbeat_is_not_an_event() {
        let mut lines = Sse::default();
        assert!(lines.push(b": heartbeat\n\ndata: {\"type\":\"session.te").is_empty());
        assert!(lines.push("xt.delta\",\"data\":{\"delta\":\"ç".as_bytes()).is_empty());
        let found = lines.push(b"\"}}\r\n\r\ndata: {\"type\":\"b\"}\n\ndata: {");
        assert_eq!(found.iter().map(|event| event["type"].as_str().unwrap()).collect::<Vec<_>>(), ["session.text.delta", "b"]);
        assert_eq!(found[0]["data"]["delta"], "ç");
    }

    #[test]
    fn an_id_never_leaves_its_path_segment() {
        assert!(valid_id("ses_", "ses_4fdfaa27"));
        for bad in ["ses_", "msg_1", "ses_../x", "ses_a/b", "ses_a?x", "ses_a%2f"] { assert!(!valid_id("ses_", bad), "{bad}"); }
    }

    #[test]
    fn the_password_never_shows_in_debug() {
        let shown = format!("{:?}", Client::new("http://127.0.0.1:1", "segredo-de-teste").unwrap());
        assert!(!shown.contains("segredo-de-teste"), "{shown}");
    }

    #[test]
    fn a_refusal_keeps_the_reason_the_service_gave() {
        let error = refused(404, br#"{"_tag":"SessionNotFoundError","message":"Session not found"}"#);
        assert_eq!((error.status(), error.to_string().as_str()), (Some(404), "Session not found"));
        assert_eq!(refused(502, b"<html>").status(), Some(502));
    }
}
