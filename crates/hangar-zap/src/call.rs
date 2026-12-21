//! A ponte de áudio da ligação: o WebSocket `/agente/chamada` do zap, ligado o tempo todo (sem
//! ele o zap recusa a ligação), entre o WhatsApp e um [`VoiceEngine`].
//!
//! - Do zap: texto `{"tipo":"chamada","id","com","direcao","motivo"}` e `{"tipo":"fim","id","motivo"}`,
//!   e quadros binários de PCM s16le mono 16 kHz.
//! - Ao zap: a fala do motor em quadros de 1920 bytes, um a cada 60 ms, mais dois de folga no
//!   começo de cada fala. O zap guarda só 300 ms do agente, então a fala sai no ritmo real e o
//!   excesso fica na fila com teto da [`Speech`]. Desligar é o texto `{"tipo":"desligar","id"}`,
//!   mandado depois que a fala na fila tocou.
//! - O contexto vem do `com` do texto `chamada` contra o `dono` de `/conta`, relido a cada ligação.

use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures_util::stream::BoxStream;
use futures_util::{SinkExt as _, StreamExt as _};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TrySendError;
use tokio::task::JoinHandle;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

use crate::client::ZapClient;
use crate::listener::{Backoff, Pause, real_pause};
use crate::transport::Stream;
use crate::voice::{CallDirection, CallEnd, CallLine, CallMode, CallStart, SAMPLE_RATE, Speech, VoiceEngine};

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

/// O compasso da fala de uma ligação: cada item diz quantos períodos de [`FRAME_DURATION`] passaram
/// desde o anterior. Chamado no começo de cada ligação; o teste troca pelo relógio dele.
pub type FrameClock = Arc<dyn Fn() -> BoxStream<'static, u32> + Send + Sync>;

/// Um tique a cada [`FRAME_DURATION`] contado do começo da ligação: o tique atrasado conta os
/// períodos que passaram e não empurra os seguintes, que o zap consome no mesmo compasso.
pub fn real_time_clock() -> FrameClock {
    Arc::new(|| {
        let start = tokio::time::Instant::now();
        futures_util::stream::unfold(0_u32, move |emitted| async move {
            tokio::time::sleep_until(start + FRAME_DURATION * emitted.saturating_add(1)).await;
            let due = start.elapsed().as_nanos() / FRAME_DURATION.as_nanos();
            let due = u32::try_from(due).unwrap_or(u32::MAX).max(emitted.saturating_add(1));
            Some((due - emitted, due))
        })
        .boxed()
    })
}

pub struct CallBridgeOptions {
    pub backoff: Backoff,
    pub pause: Pause,
    pub clock: FrameClock,
    /// A espera que desiste de `/conta` no começo da ligação.
    pub account_wait: Pause,
    /// Ligado enquanto uma ligação passa pela ponte (`ZapCallBridge::in_call`): religar o zap a derrubaria.
    pub on_air: Arc<AtomicBool>,
}

impl Default for CallBridgeOptions {
    fn default() -> Self {
        Self {
            backoff: Backoff::default(),
            pause: real_pause(),
            clock: real_time_clock(),
            account_wait: real_pause(),
            on_air: Arc::default(),
        }
    }
}

/// A ponte rodando. Soltar ou [`ZapCallBridge::stop`] encerra a tarefa e a ligação em andamento.
pub struct ZapCallBridge {
    task: Mutex<Option<JoinHandle<()>>>,
    on_air: Arc<AtomicBool>,
}

impl ZapCallBridge {
    /// Liga o WebSocket do zap de `client` e o mantém ligado, entregando cada ligação a `engine`.
    pub fn spawn(client: ZapClient, engine: Arc<dyn VoiceEngine>, options: CallBridgeOptions) -> Self {
        let on_air = Arc::clone(&options.on_air);
        let task = tokio::spawn(run(client, engine, options));
        Self { task: Mutex::new(Some(task)), on_air }
    }

    /// Uma ligação passa pela ponte agora: do texto `chamada` até o fim dela, inclusive pela queda do WebSocket.
    #[must_use]
    pub fn in_call(&self) -> bool {
        self.on_air.load(Ordering::SeqCst)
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
                Session::new(&client, &engine, &options).run(socket).await;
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
    ticks: BoxStream<'static, u32>,
    end: CallEnd,
    engine: Arc<dyn VoiceEngine>,
    /// Quadros do WhatsApp que o motor não leu a tempo.
    heard_dropped: usize,
    /// O `CallBridgeOptions::on_air` da ponte: desliga com a ligação.
    on_air: Arc<AtomicBool>,
}

impl Drop for Active {
    fn drop(&mut self) {
        self.on_air.store(false, Ordering::SeqCst);
        let speech_dropped = self.speech.close();
        self.heard.take();
        // Um aviso por ligação, com o total: por quadro inundaria o log.
        if self.heard_dropped > 0 || speech_dropped > 0 {
            let speech_ms = speech_dropped / usize::try_from(SAMPLE_RATE / 1000).unwrap_or(1);
            tracing::warn!(
                "ligação {}: {} quadros do WhatsApp perdidos com o motor lento e {speech_ms} ms da fala perdidos no teto da fila",
                self.id,
                self.heard_dropped,
            );
        }
        let (engine, id, end) = (&self.engine, self.id.as_str(), self.end);
        if std::panic::catch_unwind(AssertUnwindSafe(|| engine.ended(id, end))).is_err() {
            tracing::error!("ligação {id}: o motor de voz quebrou no fim");
        }
    }
}

/// Uma conexão do WebSocket, até ela cair.
struct Session<'a> {
    client: &'a ZapClient,
    engine: &'a Arc<dyn VoiceEngine>,
    options: &'a CallBridgeOptions,
    active: Option<Active>,
}

impl<'a> Session<'a> {
    fn new(client: &'a ZapClient, engine: &'a Arc<dyn VoiceEngine>, options: &'a CallBridgeOptions) -> Self {
        Self { client, engine, options, active: None }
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
                        Vec::new()
                    }
                    Some(Ok(Message::Binary(bytes))) => {
                        self.on_audio(&bytes);
                        Vec::new()
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(error)) => {
                        tracing::warn!("ponte de áudio do zap interrompida: {error}");
                        break;
                    }
                    Some(Ok(_)) => Vec::new(),
                },
                Some(periods) = tick => self.on_tick(periods),
            };
            if let Err(error) = send_all(&mut socket, outgoing).await {
                tracing::warn!("ponte de áudio do zap: envio falhou: {error}");
                break;
            }
        }
    }

    fn on_tick(&self, periods: u32) -> Vec<Message> {
        let Some(active) = self.active.as_ref() else {
            return Vec::new();
        };
        let tick = active.speech.on_tick(periods);
        let mut messages: Vec<Message> = tick
            .frames
            .iter()
            .map(|frame| Message::Binary(frame.iter().flat_map(|sample| sample.to_le_bytes()).collect::<Vec<u8>>().into()))
            .collect();
        if tick.hang_up {
            messages.push(Message::text(json!({"tipo": "desligar", "id": active.id}).to_string()));
        }
        messages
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
        let mode = mode(self.client, &with, &self.options.account_wait).await;
        let direction = if direction == "saida" { CallDirection::Outgoing } else { CallDirection::Incoming };
        let (heard, heard_rx) = mpsc::channel(HEARD_BUFFER);
        let speech = Speech::new();
        self.active = Some(Active {
            id: id.clone(),
            heard: Some(heard),
            speech: speech.clone(),
            ticks: (self.options.clock)(),
            end: CallEnd::Disconnected,
            engine: Arc::clone(self.engine),
            heard_dropped: 0,
            on_air: Arc::clone(&self.options.on_air),
        });
        self.options.on_air.store(true, Ordering::SeqCst);
        let call = CallStart { id: id.clone(), with, direction, reason: reason.filter(|r| !r.is_empty()), mode };
        let line = CallLine { heard: heard_rx, speech: speech.clone() };
        // O motor que quebra não derruba a ponte: a ligação sem ninguém do lado de cá se desliga.
        if std::panic::catch_unwind(AssertUnwindSafe(|| self.engine.started(call, line))).is_err() {
            tracing::error!("ligação {id}: o motor de voz quebrou no começo; desligando");
            speech.hang_up();
        }
    }

    fn on_audio(&mut self, bytes: &[u8]) {
        let Some(active) = self.active.as_mut() else {
            return;
        };
        let Some(heard) = active.heard.as_ref() else {
            return;
        };
        if !bytes.len().is_multiple_of(2) {
            tracing::debug!("ponte de áudio do zap: bloco de {} bytes descartado", bytes.len());
            return;
        }
        let samples = bytes.as_chunks::<2>().0.iter().map(|pair| i16::from_le_bytes(*pair)).collect();
        if let Err(TrySendError::Full(_)) = heard.try_send(samples) {
            active.heard_dropped += 1;
        }
    }
}

async fn send_all(socket: &mut Socket, messages: Vec<Message>) -> Result<(), tokio_tungstenite::tungstenite::Error> {
    if messages.is_empty() {
        return Ok(());
    }
    for message in messages {
        socket.feed(message).await?;
    }
    socket.flush().await
}

/// Só o dono confirmado por `/conta` ganha o contexto dele; sem a confirmação, modo recado.
async fn mode(client: &ZapClient, with: &str, wait: &Pause) -> CallMode {
    tokio::select! {
        biased;
        account = client.account() => match account {
            Ok(account) if !account.owner.is_empty() && account.owner == with => CallMode::Owner,
            Ok(_) => CallMode::Message,
            Err(error) => {
                tracing::warn!("ligação de {with} em modo recado: /conta ilegível: {error}");
                CallMode::Message
            }
        },
        () = wait(ACCOUNT_TIMEOUT) => {
            tracing::warn!("ligação de {with} em modo recado: /conta sem resposta em {} s", ACCOUNT_TIMEOUT.as_secs());
            CallMode::Message
        }
    }
}
