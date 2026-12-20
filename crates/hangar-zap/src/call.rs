//! A ponte de áudio da ligação: o WebSocket `/agente/chamada` do zap, ligado o tempo todo (sem
//! ele o zap recusa a ligação), entre o WhatsApp e um [`VoiceEngine`].
//!
//! - Do zap: texto `{"tipo":"chamada","id","com","direcao","motivo"}` e `{"tipo":"fim","id","motivo"}`,
//!   e quadros binários de PCM s16le mono 16 kHz.
//! - Ao zap: a fala do motor em quadros de 1920 bytes, um a cada 60 ms. O zap guarda só 300 ms do
//!   agente, então a fala sai no ritmo real e o excesso fica na fila com teto da [`Speech`].
//!   Desligar é o texto `{"tipo":"desligar","id"}`.
//! - O contexto vem do `com` do texto `chamada` contra o `dono` de `/conta`, relido a cada ligação.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures_util::stream::BoxStream;
use futures_util::{SinkExt as _, StreamExt as _};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::MissedTickBehavior;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

use crate::client::ZapClient;
use crate::listener::{Backoff, Pause};
use crate::transport::Stream;
use crate::voice::{CallDirection, CallEnd, CallLine, CallMode, CallStart, Speech, VoiceEngine};

/// O endereço do WebSocket no socket da conta; o host não importa.
const CALL_URL: &str = "ws://localhost/agente/chamada";
/// Prazo da abertura do WebSocket.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// A duração de um quadro.
pub const FRAME_DURATION: Duration = Duration::from_millis(60);
/// Prazo da leitura de `/conta` no começo da ligação: o WebSocket fica parado enquanto isso.
const ACCOUNT_TIMEOUT: Duration = Duration::from_secs(5);
/// Quadros do WhatsApp esperando o motor ler; cheio, o novo se perde.
const HEARD_BUFFER: usize = 16;

/// O compasso da fala de uma ligação: cada item libera um quadro. Chamado no começo de cada
/// ligação; o teste troca pelo relógio dele.
pub type FrameClock = Arc<dyn Fn() -> BoxStream<'static, ()> + Send + Sync>;

/// Um quadro a cada [`FRAME_DURATION`]; o atraso de um quadro empurra os seguintes, sem rajada.
pub fn real_time_clock() -> FrameClock {
    Arc::new(|| {
        let mut interval = tokio::time::interval(FRAME_DURATION);
        interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
        futures_util::stream::unfold(interval, |mut interval| async move {
            interval.tick().await;
            Some(((), interval))
        })
        .boxed()
    })
}

pub struct CallBridgeOptions {
    pub backoff: Backoff,
    pub pause: Pause,
    pub clock: FrameClock,
}

impl Default for CallBridgeOptions {
    fn default() -> Self {
        Self {
            backoff: Backoff::default(),
            pause: Arc::new(|duration| Box::pin(tokio::time::sleep(duration))),
            clock: real_time_clock(),
        }
    }
}

/// A ponte rodando. Soltar ou [`ZapCallBridge::stop`] encerra a tarefa e a ligação em andamento.
pub struct ZapCallBridge {
    task: Mutex<Option<JoinHandle<()>>>,
}

impl ZapCallBridge {
    /// Liga o WebSocket do zap de `client` e o mantém ligado, entregando cada ligação a `engine`.
    pub fn spawn(client: ZapClient, engine: Arc<dyn VoiceEngine>, options: CallBridgeOptions) -> Self {
        let task = tokio::spawn(run(client, engine, options));
        Self { task: Mutex::new(Some(task)) }
    }

    /// Para a ponte e espera a tarefa terminar; a ligação em andamento acaba como
    /// [`CallEnd::Disconnected`].
    pub async fn stop(&self) {
        let task = self.task.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(task) = task {
            task.abort();
            // O fim por `abort` é o pedido.
            let _ = task.await;
        }
    }
}

impl Drop for ZapCallBridge {
    fn drop(&mut self) {
        if let Some(task) = self.task.get_mut().unwrap_or_else(PoisonError::into_inner).as_ref() {
            task.abort();
        }
    }
}

type Socket = WebSocketStream<Box<dyn Stream>>;

async fn run(client: ZapClient, engine: Arc<dyn VoiceEngine>, options: CallBridgeOptions) {
    let backoff = options.backoff;
    let mut delay = backoff.initial;
    let mut failing = false;
    loop {
        match connect(&client).await {
            Ok(socket) => {
                delay = backoff.initial;
                failing = false;
                Session::new(&client, &engine, &options.clock).run(socket).await;
                tracing::info!("ponte de áudio do zap fechada; religando");
            }
            Err(error) if failing => tracing::debug!("ponte de áudio do zap ainda indisponível: {error}"),
            Err(error) => {
                tracing::warn!("ponte de áudio do zap indisponível: {error}");
                failing = true;
            }
        }
        (options.pause)(delay).await;
        delay = delay.saturating_mul(2).min(backoff.max);
    }
}

async fn connect(client: &ZapClient) -> Result<Socket, String> {
    let open = async {
        let stream = client.endpoint().connect().await.map_err(|error| error.to_string())?;
        let (socket, _) = tokio_tungstenite::client_async(CALL_URL, stream).await.map_err(|error| error.to_string())?;
        Ok(socket)
    };
    tokio::time::timeout(CONNECT_TIMEOUT, open)
        .await
        .map_err(|_| format!("o zap não abriu o WebSocket em {} s", CONNECT_TIMEOUT.as_secs()))?
}

/// O texto do zap ao agente.
#[derive(Deserialize)]
#[serde(tag = "tipo", rename_all = "snake_case")]
enum FromZap {
    Chamada {
        id: String,
        com: String,
        #[serde(default)]
        direcao: String,
        #[serde(default)]
        motivo: Option<String>,
    },
    Fim {
        id: String,
        #[serde(default)]
        motivo: String,
    },
    #[serde(other)]
    Other,
}

/// A ligação que passa pela ponte. Soltá-la encerra a ligação no motor.
struct Active {
    id: String,
    heard: Option<mpsc::Sender<Vec<i16>>>,
    speech: Speech,
    ticks: BoxStream<'static, ()>,
    end: CallEnd,
    engine: Arc<dyn VoiceEngine>,
}

impl Drop for Active {
    fn drop(&mut self) {
        self.speech.close();
        self.heard.take();
        self.engine.ended(&self.id, self.end);
    }
}

/// Uma conexão do WebSocket, até ela cair.
struct Session<'a> {
    client: &'a ZapClient,
    engine: &'a Arc<dyn VoiceEngine>,
    clock: &'a FrameClock,
    hang_up: mpsc::UnboundedSender<String>,
    hang_ups: mpsc::UnboundedReceiver<String>,
    active: Option<Active>,
}

impl<'a> Session<'a> {
    fn new(client: &'a ZapClient, engine: &'a Arc<dyn VoiceEngine>, clock: &'a FrameClock) -> Self {
        let (hang_up, hang_ups) = mpsc::unbounded_channel();
        Self { client, engine, clock, hang_up, hang_ups, active: None }
    }

    async fn run(mut self, mut socket: Socket) {
        loop {
            let tick = async {
                match self.active.as_mut() {
                    Some(active) => active.ticks.next().await,
                    None => std::future::pending().await,
                }
            };
            let outgoing = tokio::select! {
                received = socket.next() => match received {
                    Some(Ok(Message::Text(text))) => {
                        self.on_text(text.as_str()).await;
                        None
                    }
                    Some(Ok(Message::Binary(bytes))) => {
                        self.on_audio(&bytes);
                        None
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(error)) => {
                        tracing::warn!("ponte de áudio do zap interrompida: {error}");
                        break;
                    }
                    Some(Ok(_)) => None,
                },
                Some(id) = self.hang_ups.recv() => self
                    .active
                    .as_ref()
                    .filter(|active| active.id == id)
                    .map(|_| Message::text(json!({"tipo": "desligar", "id": id}).to_string())),
                Some(()) = tick => self.active.as_ref().and_then(|active| active.speech.next_frame()).map(|frame| {
                    let bytes: Vec<u8> = frame.iter().flat_map(|sample| sample.to_le_bytes()).collect();
                    Message::Binary(bytes.into())
                }),
            };
            if let Some(message) = outgoing
                && let Err(error) = socket.send(message).await
            {
                tracing::warn!("ponte de áudio do zap: envio falhou: {error}");
                break;
            }
        }
    }

    async fn on_text(&mut self, text: &str) {
        match serde_json::from_str::<FromZap>(text) {
            Ok(FromZap::Chamada { id, com, direcao, motivo }) => self.start(id, com, &direcao, motivo).await,
            Ok(FromZap::Fim { id, motivo }) => {
                if let Some(mut active) = self.active.take_if(|active| active.id == id) {
                    active.end = match motivo.as_str() {
                        "queda" => CallEnd::Dropped,
                        "agente" => CallEnd::ByEngine,
                        "desligou" => CallEnd::HungUp,
                        other => {
                            tracing::warn!("ligação {id}: fim com motivo desconhecido {other:?}");
                            CallEnd::HungUp
                        }
                    };
                }
            }
            Ok(FromZap::Other) => tracing::debug!("ponte de áudio do zap: texto ignorado: {text}"),
            Err(error) => tracing::warn!("ponte de áudio do zap: texto que não se lê: {error}"),
        }
    }

    async fn start(&mut self, id: String, with: String, direction: &str, reason: Option<String>) {
        if let Some(mut previous) = self.active.take() {
            tracing::warn!("ligação {} substituída pela {id} sem o fim", previous.id);
            previous.end = CallEnd::Dropped;
        }
        let mode = mode(self.client, &with).await;
        let direction = if direction == "saida" { CallDirection::Outgoing } else { CallDirection::Incoming };
        let (heard, heard_rx) = mpsc::channel(HEARD_BUFFER);
        let speech = Speech::new(id.clone(), self.hang_up.clone());
        self.active = Some(Active {
            id: id.clone(),
            heard: Some(heard),
            speech: speech.clone(),
            ticks: (self.clock)(),
            end: CallEnd::Disconnected,
            engine: Arc::clone(self.engine),
        });
        let call = CallStart { id, with, direction, reason: reason.filter(|r| !r.is_empty()), mode };
        self.engine.started(call, CallLine { heard: heard_rx, speech });
    }

    fn on_audio(&self, bytes: &[u8]) {
        let Some(heard) = self.active.as_ref().and_then(|active| active.heard.as_ref()) else {
            return;
        };
        if !bytes.len().is_multiple_of(2) {
            tracing::debug!("ponte de áudio do zap: bloco de {} bytes descartado", bytes.len());
            return;
        }
        let samples = bytes.as_chunks::<2>().0.iter().map(|pair| i16::from_le_bytes(*pair)).collect();
        if heard.try_send(samples).is_err() {
            tracing::debug!("ponte de áudio do zap: motor lento, quadro descartado");
        }
    }
}

/// Só o dono confirmado por `/conta` ganha o contexto dele; sem a confirmação, modo recado.
async fn mode(client: &ZapClient, with: &str) -> CallMode {
    match tokio::time::timeout(ACCOUNT_TIMEOUT, client.account()).await {
        Ok(Ok(account)) if !account.owner.is_empty() && account.owner == with => CallMode::Owner,
        Ok(Ok(_)) => CallMode::Message,
        Ok(Err(error)) => {
            tracing::warn!("ligação de {with} em modo recado: /conta ilegível: {error}");
            CallMode::Message
        }
        Err(_) => {
            tracing::warn!("ligação de {with} em modo recado: /conta sem resposta em {} s", ACCOUNT_TIMEOUT.as_secs());
            CallMode::Message
        }
    }
}
