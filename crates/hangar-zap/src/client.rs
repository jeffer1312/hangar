//! As rotas do zap que o Hangar chama: estado, perfil, conta, pareamento, a fila do agente e os
//! eventos. Cada pedido abre uma conexão própria, sem reaproveitar conexão que o zap já fechou.

use std::path::Path;
use std::pin::Pin;
use std::time::Duration;

use futures_util::{Stream, StreamExt as _};
use http_body_util::{BodyDataStream, BodyExt as _, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::{Method, Request, Response, StatusCode, header};
use hyper_util::rt::TokioIo;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::events::decode;
use crate::transport::Endpoint;
use crate::types::{
    AgentAccount, AgentRequest, AgentState, Connection, Contact, Outcome, OwnerCall, PairingCode, Profile, SentMessage, Status, TranscriptLine,
    ZapEvent,
};

/// Prazo padrão de um pedido; o código de pareamento espera o WhatsApp gerá-lo.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);
/// Prazo do `/agente/ligar`: o zap responde no atendimento, na recusa ou nos 30 s que o dono tem para atender.
const CALL_OWNER_TIMEOUT: Duration = Duration::from_secs(120);
/// Teto de um corpo JSON lido inteiro.
const MAX_BODY: usize = 8 << 20;
/// O zap manda `: ping` a cada 25 s: sem nenhum byte do `/eventos` por mais que isto, a conexão está morta.
const EVENTS_IDLE: Duration = Duration::from_secs(90);
/// O que fica como está no JID dentro do caminho, como o próprio zap codifica: letras, dígitos e `-_.~`.
const PATH_SEGMENT: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~');

/// Os eventos de uma conexão com `GET /eventos`, até ela cair.
pub type EventStream = Pin<Box<dyn Stream<Item = Result<ZapEvent, ZapError>> + Send>>;

/// Falha ao falar com o zap.
#[derive(Debug, thiserror::Error)]
pub enum ZapError {
    /// Ninguém atende no endereço: o zap não está rodando ou ainda não subiu.
    #[error("o zap não atende em {endpoint}: {source}")]
    Unavailable {
        endpoint: String,
        #[source]
        source: std::io::Error,
    },
    /// O zap respondeu com erro; `message` é o `{"erro"}` do corpo.
    #[error("o zap respondeu {status}: {message}")]
    Status { status: u16, message: String },
    #[error("o zap não respondeu em {} s", .0.as_secs())]
    Timeout(Duration),
    #[error("resposta inválida do zap: {0}")]
    Protocol(String),
}

impl ZapError {
    /// O status HTTP da resposta de erro.
    pub fn status(&self) -> Option<u16> {
        match self {
            Self::Status { status, .. } => Some(*status),
            _ => None,
        }
    }
}

/// Cliente do zap de uma conta.
#[derive(Debug, Clone)]
pub struct ZapClient {
    endpoint: Endpoint,
    timeout: Duration,
}

impl ZapClient {
    pub fn new(endpoint: Endpoint) -> Self {
        Self { endpoint, timeout: DEFAULT_TIMEOUT }
    }

    /// O zap da conta `account` na pasta de dados `data_dir`.
    pub fn for_account(data_dir: &Path, account: &str) -> Self {
        Self::new(Endpoint::for_account(data_dir, account))
    }

    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// `GET /status`.
    pub async fn status(&self) -> Result<Status, ZapError> {
        self.get("/status").await
    }

    /// `GET /api/perfil`.
    pub async fn profile(&self) -> Result<Profile, ZapError> {
        self.get("/api/perfil").await
    }

    /// `GET /api/estado`: a conexão e o pareamento em andamento.
    pub async fn connection(&self) -> Result<Connection, ZapError> {
        self.get("/api/estado").await
    }

    /// `GET /conta`: quem pode pedir ao agente.
    pub async fn account(&self) -> Result<AgentAccount, ZapError> {
        self.get("/conta").await
    }

    /// `POST /conta`: grava e devolve o que ficou gravado.
    pub async fn save_account(&self, account: &AgentAccount) -> Result<AgentAccount, ZapError> {
        self.post("/conta", account, &[]).await
    }

    /// `GET /contatos?q=`: os contatos e grupos da conta de agente cujo nome tem `query` (ou cujo número tem os algarismos
    /// dela, a partir de três), até 50; vazia, os primeiros.
    pub async fn contacts(&self, query: &str) -> Result<Vec<Contact>, ZapError> {
        #[derive(Deserialize)]
        struct List {
            #[serde(default, rename = "contatos")]
            contacts: Vec<Contact>,
        }
        let query = percent_encoding::utf8_percent_encode(query.trim(), percent_encoding::NON_ALPHANUMERIC);
        let list: List = self.get(&format!("/contatos?q={query}")).await?;
        Ok(list.contacts)
    }

    /// `POST /api/pareamento/qr`: o QR code chega depois, pelo evento `pareamento`.
    pub async fn request_pairing_qr(&self) -> Result<(), ZapError> {
        self.post::<Ignored>("/api/pareamento/qr", &json!({}), &[]).await.map(drop)
    }

    /// `POST /api/pareamento/codigo`: o código para digitar no celular de `phone`.
    pub async fn request_pairing_code(&self, phone: &str) -> Result<PairingCode, ZapError> {
        self.post("/api/pareamento/codigo", &json!({"telefone": phone}), &[]).await
    }

    /// `POST /api/desconectar`: logout no WhatsApp; a conta volta a pedir pareamento, com o histórico no lugar.
    /// `Some(motivo)` quando o WhatsApp não confirmou (502): a sessão daqui saiu mesmo assim. A recusa sem mudar nada
    /// (409: sem sessão, sem conexão ou outro logout em andamento) volta como erro.
    pub async fn disconnect(&self) -> Result<Option<String>, ZapError> {
        match self.post::<Ignored>("/api/desconectar", &json!({}), &[]).await {
            Ok(_) => Ok(None),
            Err(ZapError::Status { status: 502, message }) => Ok(Some(message)),
            Err(error) => Err(error),
        }
    }

    /// `POST /agente/iniciar`: o zap marca como incerto o que outro gateway deixou em execução.
    pub async fn start_agent(&self, gateway: &str, name: &str) -> Result<(), ZapError> {
        self.post::<Ignored>("/agente/iniciar", &json!({"gateway": gateway, "nome": name}), &[]).await.map(drop)
    }

    /// `GET /automacao`: o estado da fila do agente; vazio numa conta que não é de agente.
    pub async fn agent_state(&self) -> Result<AgentState, ZapError> {
        #[derive(Deserialize)]
        struct Automation {
            estado: Option<AgentState>,
        }
        let automation: Automation = self.get("/automacao").await?;
        Ok(automation.estado.unwrap_or_default())
    }

    /// `GET /agente/pendentes`: até 100 pedidos pendentes com `seq` maior que `after`, em ordem.
    pub async fn pending(&self, after: i64) -> Result<Vec<AgentRequest>, ZapError> {
        self.get(&format!("/agente/pendentes?depois={after}")).await
    }

    /// `POST /agente/assumir`: 409 quando outro já assumiu ou o pedido deixou de valer.
    pub async fn claim(&self, gateway: &str, seq: i64) -> Result<(), ZapError> {
        self.post::<Ignored>("/agente/assumir", &json!({"seq": seq, "gateway": gateway}), &[]).await.map(drop)
    }

    /// `POST /agente/concluir`.
    pub async fn finish(&self, gateway: &str, seq: i64, outcome: Outcome, error: &str) -> Result<(), ZapError> {
        let body = json!({"seq": seq, "gateway": gateway, "estado": outcome.wire(), "erro": error});
        self.post::<Ignored>("/agente/concluir", &body, &[]).await.map(drop)
    }

    /// Responde ao pedido assumido por `gateway`, na conversa dele. A `key` faz a resposta sair uma
    /// vez só (até 200 bytes). Os cabeçalhos provam ao zap que este gateway assumiu o pedido: sem
    /// eles, a resposta num grupo é recusada.
    pub async fn reply(&self, gateway: &str, request: &AgentRequest, key: &str, text: &str) -> Result<SentMessage, ZapError> {
        let headers = [("x-zap-seq", request.seq.to_string()), ("x-zap-gateway", gateway.to_owned())];
        self.post("/agente/enviar", &json!({"chave": key, "para": request.chat, "texto": text}), &headers).await
    }

    /// Envia `text` à conversa direta `to` (do dono ou de um autorizado), fora de um pedido.
    pub async fn send(&self, key: &str, to: &str, text: &str) -> Result<SentMessage, ZapError> {
        self.post("/agente/enviar", &json!({"chave": key, "para": to, "texto": text}), &[]).await
    }

    /// `POST /api/conversas/{jid}/lida`: marca a conversa `chat` como lida.
    pub async fn mark_read(&self, chat: &str) -> Result<(), ZapError> {
        self.post::<Ignored>(&chat_path(chat, "lida"), &json!({}), &[]).await.map(drop)
    }

    /// `POST /api/conversas/{jid}/digitando`: liga (`on`) ou desliga o "digitando…" na conversa `chat`.
    pub async fn set_typing(&self, chat: &str, on: bool) -> Result<(), ZapError> {
        self.post::<Ignored>(&chat_path(chat, "digitando"), &json!({"sim": on}), &[]).await.map(drop)
    }

    /// `POST /chamadas/desligar`: desliga a ligação em andamento na conta; sem nenhuma, 409.
    pub async fn hang_up(&self) -> Result<(), ZapError> {
        self.post::<Ignored>("/chamadas/desligar", &json!({}), &[]).await.map(drop)
    }

    /// `POST /agente/ligar`: liga para o dono, com o `reason` que vai à ponte de áudio no texto `chamada`. Sem a ponte
    /// ligada, o zap responde 503 `agente_desconectado`; com outra ligação, 409 `ocupado`.
    pub async fn call_owner(&self, reason: &str) -> Result<OwnerCall, ZapError> {
        self.clone().with_timeout(CALL_OWNER_TIMEOUT).post("/agente/ligar", &json!({"motivo": reason}), &[]).await
    }

    /// `POST /agente/chamadas/transcricao`: troca a transcrição da ligação `id`; 404 quando o zap não a conhece.
    pub async fn save_transcript(&self, id: &str, lines: &[TranscriptLine]) -> Result<(), ZapError> {
        self.post::<Ignored>("/agente/chamadas/transcricao", &json!({"id": id, "itens": lines}), &[]).await.map(drop)
    }

    /// `GET /eventos`: o fluxo até a conexão cair, ou até `EVENTS_IDLE` sem nenhum byte, que termina com
    /// `ZapError::Timeout`. O `: ping` do zap é comentário SSE e não vira evento, mas conta como sinal de vida.
    pub async fn events(&self) -> Result<EventStream, ZapError> {
        let response = self.within(self.open(Method::GET, "/eventos", &[], None)).await?;
        if response.status() != StatusCode::OK {
            let status = response.status();
            let body = self.within(read_body(response.into_body())).await?;
            return Err(refusal(status, &body));
        }
        let body = Box::pin(BodyDataStream::new(response.into_body()));
        Ok(Box::pin(decode(until_idle(body, EVENTS_IDLE))))
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, ZapError> {
        self.call(Method::GET, path, &[], None).await
    }

    async fn post<T: DeserializeOwned>(&self, path: &str, body: &impl Serialize, headers: &[(&'static str, String)]) -> Result<T, ZapError> {
        let body = serde_json::to_vec(body).map_err(|error| ZapError::Protocol(error.to_string()))?;
        self.call(Method::POST, path, headers, Some(body)).await
    }

    async fn call<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        headers: &[(&'static str, String)],
        body: Option<Vec<u8>>,
    ) -> Result<T, ZapError> {
        let bytes = self
            .within(async {
                let response = self.open(method, path, headers, body).await?;
                let status = response.status();
                let bytes = read_body(response.into_body()).await?;
                if status.is_success() { Ok(bytes) } else { Err(refusal(status, &bytes)) }
            })
            .await?;
        serde_json::from_slice(&bytes).map_err(|error| ZapError::Protocol(format!("{path}: {error}")))
    }

    async fn within<T>(&self, work: impl Future<Output = Result<T, ZapError>>) -> Result<T, ZapError> {
        tokio::time::timeout(self.timeout, work).await.map_err(|_| ZapError::Timeout(self.timeout))?
    }

    async fn open(
        &self,
        method: Method,
        path: &str,
        headers: &[(&'static str, String)],
        body: Option<Vec<u8>>,
    ) -> Result<Response<Incoming>, ZapError> {
        let stream = self.endpoint.connect().await.map_err(|source| ZapError::Unavailable {
            endpoint: self.endpoint.path().display().to_string(),
            source,
        })?;
        let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.map_err(protocol)?;
        // A conexão termina sozinha quando a resposta é lida inteira ou solta.
        tokio::spawn(async move {
            let _ = connection.await;
        });
        let mut request = Request::builder().method(method).uri(path).header(header::HOST, "localhost");
        if body.is_some() {
            request = request.header(header::CONTENT_TYPE, "application/json");
        }
        for (name, value) in headers {
            request = request.header(*name, value);
        }
        let request = request.body(Full::new(Bytes::from(body.unwrap_or_default()))).map_err(protocol)?;
        sender.send_request(request).await.map_err(protocol)
    }
}

/// Os pedaços do corpo, terminando com `ZapError::Timeout` quando nenhum byte chega em `idle`. Conta o corpo, e não o
/// evento: o decodificador SSE descarta o comentário `: ping`, que é o que o zap quieto manda.
fn until_idle<S, E>(body: S, idle: Duration) -> impl Stream<Item = Result<Bytes, ZapError>> + Send
where
    S: Stream<Item = Result<Bytes, E>> + Send + Unpin,
    E: std::fmt::Display + Send,
{
    futures_util::stream::unfold(Some(body), move |body| async move {
        let mut body = body?;
        match tokio::time::timeout(idle, body.next()).await {
            Ok(Some(Ok(chunk))) => Some((Ok(chunk), Some(body))),
            Ok(Some(Err(error))) => Some((Err(protocol(error)), None)),
            Ok(None) => None,
            Err(_) => Some((Err(ZapError::Timeout(idle)), None)),
        }
    })
}

/// `/api/conversas/{jid}/{action}`, com o JID codificado.
fn chat_path(chat: &str, action: &str) -> String {
    format!("/api/conversas/{}/{action}", percent_encoding::utf8_percent_encode(chat, PATH_SEGMENT))
}

/// Corpo que só confirma (`{"ok": true}`).
#[derive(Deserialize)]
struct Ignored {}

async fn read_body(body: Incoming) -> Result<Bytes, ZapError> {
    Limited::new(body, MAX_BODY).collect().await.map(|collected| collected.to_bytes()).map_err(|error| ZapError::Protocol(error.to_string()))
}

/// O erro com a mensagem do `{"erro"}`, ou o corpo cru quando ele não vem nesse formato.
fn refusal(status: StatusCode, body: &[u8]) -> ZapError {
    #[derive(Deserialize)]
    struct Body {
        erro: String,
    }
    let message = serde_json::from_slice::<Body>(body).map_or_else(|_| String::from_utf8_lossy(body).into_owned(), |b| b.erro);
    ZapError::Status { status: status.as_u16(), message }
}

fn protocol(error: impl std::fmt::Display) -> ZapError {
    ZapError::Protocol(error.to_string())
}
