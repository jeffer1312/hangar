//! A ponte de áudio da ligação contra um zap falso de WebSocket num socket temporário: o contexto
//! pela pessoa do outro lado, a fala no ritmo do compasso, o fim e o desligar.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::header;
use axum::response::{IntoResponse as _, Response};
use axum::routing::get;
use futures_util::StreamExt as _;
use hangar_zap::{
    Backoff, CallBridgeOptions, CallDirection, CallEnd, CallLine, CallMode, CallStart, Endpoint, FRAME_SAMPLES, FrameClock,
    MAX_QUEUED_FRAMES, VoiceEngine, ZapCallBridge, ZapClient,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::fake::{CEILING, fixture};

/// O dono e um autorizado de `agente-configuracao.json`.
const OWNER: &str = "5511999990002@s.whatsapp.net";
const ALLOWED: &str = "5511999990012@s.whatsapp.net";

/// O zap falso: `/conta` da fixture e o WebSocket `/agente/chamada`, entregue ao teste.
struct FakeCallZap {
    _dir: tempfile::TempDir,
    socket: std::path::PathBuf,
    connections: mpsc::UnboundedReceiver<WebSocket>,
    server: JoinHandle<()>,
}

impl FakeCallZap {
    async fn start() -> Self {
        let dir = tempfile::tempdir().expect("pasta temporária");
        let socket = dir.path().join("zap.sock");
        let listener = tokio::net::UnixListener::bind(&socket).expect("socket");
        let (accepted, connections) = mpsc::unbounded_channel();
        let router = Router::new()
            .route("/conta", get(account))
            .route("/agente/chamada", get(upgrade))
            .with_state(accepted);
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.expect("zap falso");
        });
        Self { _dir: dir, socket, connections, server }
    }

    async fn next_connection(&mut self) -> WebSocket {
        tokio::time::timeout(CEILING, self.connections.recv()).await.expect("conexão a tempo").expect("zap falso vivo")
    }
}

impl Drop for FakeCallZap {
    fn drop(&mut self) {
        self.server.abort();
    }
}

async fn account() -> Response {
    let body = serde_json::to_vec(&fixture("agente-configuracao.json")).expect("JSON");
    ([(header::CONTENT_TYPE, "application/json")], body).into_response()
}

async fn upgrade(State(accepted): State<mpsc::UnboundedSender<WebSocket>>, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |socket| async move {
        let _ = accepted.send(socket);
    })
}

/// O que o motor de teste viu.
enum Seen {
    Started(CallStart, CallLine),
    Ended(String, CallEnd),
}

impl std::fmt::Debug for Seen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Started(call, _) => write!(f, "Started({call:?})"),
            Self::Ended(id, end) => write!(f, "Ended({id}, {end:?})"),
        }
    }
}

struct TestEngine(mpsc::UnboundedSender<Seen>);

impl VoiceEngine for TestEngine {
    fn started(&self, call: CallStart, line: CallLine) {
        let _ = self.0.send(Seen::Started(call, line));
    }

    fn ended(&self, id: &str, end: CallEnd) {
        let _ = self.0.send(Seen::Ended(id.to_owned(), end));
    }
}

/// O compasso do teste: cada `tick` libera um quadro da ligação mais recente.
#[derive(Clone, Default)]
struct Metronome(Arc<Mutex<Vec<mpsc::UnboundedSender<()>>>>);

impl Metronome {
    fn clock(&self) -> FrameClock {
        let calls = Arc::clone(&self.0);
        Arc::new(move || {
            let (tick, ticks) = mpsc::unbounded_channel();
            calls.lock().unwrap().push(tick);
            futures_util::stream::unfold(ticks, |mut ticks| async move { ticks.recv().await.map(|()| ((), ticks)) }).boxed()
        })
    }

    fn tick(&self) {
        self.0.lock().unwrap().last().expect("compasso de uma ligação").send(()).expect("ligação viva");
    }
}

struct Bridge {
    zap: FakeCallZap,
    metronome: Metronome,
    seen: mpsc::UnboundedReceiver<Seen>,
    bridge: ZapCallBridge,
}

impl Bridge {
    async fn start() -> Self {
        let zap = FakeCallZap::start().await;
        let metronome = Metronome::default();
        let (seen_tx, seen) = mpsc::unbounded_channel();
        let options = CallBridgeOptions {
            backoff: Backoff { initial: Duration::from_millis(10), max: Duration::from_millis(50) },
            clock: metronome.clock(),
            ..CallBridgeOptions::default()
        };
        let client = ZapClient::new(Endpoint::Unix(zap.socket.clone()));
        let bridge = ZapCallBridge::spawn(client, Arc::new(TestEngine(seen_tx)), options);
        Self { zap, metronome, seen, bridge }
    }

    async fn seen(&mut self) -> Seen {
        tokio::time::timeout(CEILING, self.seen.recv()).await.expect("motor a tempo").expect("ponte viva")
    }

    /// A ligação `id` com `with` começa no zap; devolve o que o motor recebeu.
    async fn call(&mut self, ws: &mut WebSocket, id: &str, with: &str, direction: &str, reason: Value) -> (CallStart, CallLine) {
        let text = json!({"tipo": "chamada", "id": id, "com": with, "direcao": direction, "motivo": reason});
        ws.send(Message::Text(text.to_string().into())).await.expect("texto ao agente");
        match self.seen().await {
            Seen::Started(call, line) => (call, line),
            other => panic!("esperava o começo: {other:?}"),
        }
    }

    async fn stop(self) {
        self.bridge.stop().await;
    }
}

/// A próxima mensagem do agente no zap.
async fn from_agent(ws: &mut WebSocket) -> Message {
    tokio::time::timeout(CEILING, ws.recv()).await.expect("mensagem a tempo").expect("WebSocket aberto").expect("mensagem")
}

fn pcm(samples: &[i16]) -> Vec<u8> {
    samples.iter().flat_map(|s| s.to_le_bytes()).collect()
}

fn first_sample(bytes: &[u8]) -> i16 {
    i16::from_le_bytes([bytes[0], bytes[1]])
}

/// `count` quadros, o n-ésimo com todas as amostras valendo `start + n`.
fn numbered_frames(start: i16, count: i16) -> Vec<i16> {
    (start..start + count).flat_map(|n| std::iter::repeat_n(n, FRAME_SAMPLES)).collect()
}

#[tokio::test]
async fn ponte_owner_call_opens_the_engine_with_the_owner_context_and_hears_whatsapp() {
    let mut b = Bridge::start().await;
    let mut ws = b.zap.next_connection().await;

    let (call, mut line) = b.call(&mut ws, "C1", OWNER, "entrada", Value::Null).await;

    assert_eq!(
        call,
        CallStart { id: "C1".into(), with: OWNER.into(), direction: CallDirection::Incoming, reason: None, mode: CallMode::Owner }
    );
    ws.send(Message::Binary(pcm(&[7; 960]).into())).await.expect("áudio ao agente");
    let heard = tokio::time::timeout(CEILING, line.heard.recv()).await.expect("áudio a tempo").expect("ligação viva");
    assert_eq!(heard, vec![7; 960]);
    b.stop().await;
}

#[tokio::test]
async fn ponte_call_from_someone_else_on_the_list_opens_message_mode() {
    let mut b = Bridge::start().await;
    let mut ws = b.zap.next_connection().await;

    let (call, _line) = b.call(&mut ws, "C2", ALLOWED, "entrada", Value::Null).await;

    assert_eq!((call.with.as_str(), call.mode), (ALLOWED, CallMode::Message));
    b.stop().await;
}

#[tokio::test]
async fn ponte_outgoing_call_carries_the_reason() {
    let mut b = Bridge::start().await;
    let mut ws = b.zap.next_connection().await;

    let (call, _line) = b.call(&mut ws, "C3", OWNER, "saida", json!("pendência urgente")).await;

    assert_eq!((call.direction, call.reason.as_deref()), (CallDirection::Outgoing, Some("pendência urgente")));
    b.stop().await;
}

#[tokio::test]
async fn ponte_speech_leaves_one_frame_per_tick_and_hang_up_names_the_call() {
    let mut b = Bridge::start().await;
    let mut ws = b.zap.next_connection().await;
    let (_, line) = b.call(&mut ws, "C1", OWNER, "entrada", Value::Null).await;

    // 600 ms de fala de uma vez: saem só os quadros que o compasso liberou.
    line.speech.speak(&numbered_frames(1, 10));
    for n in 1..=3 {
        b.metronome.tick();
        let Message::Binary(frame) = from_agent(&mut ws).await else { panic!("esperava áudio") };
        assert_eq!((frame.len(), first_sample(&frame)), (1920, n));
    }
    line.speech.hang_up();

    // O texto vem depois de tudo que já saiu: nenhum quadro além dos três.
    let text = match from_agent(&mut ws).await {
        Message::Text(text) => text,
        Message::Binary(frame) => panic!("quadro de {} bytes além do compasso", frame.len()),
        other => panic!("esperava o desligar: {other:?}"),
    };
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), json!({"tipo": "desligar", "id": "C1"}));
    b.stop().await;
}

#[tokio::test]
async fn ponte_output_queue_keeps_the_newest_frames_and_clear_drops_them() {
    let mut b = Bridge::start().await;
    let mut ws = b.zap.next_connection().await;
    let (_, line) = b.call(&mut ws, "C1", OWNER, "entrada", Value::Null).await;

    let queued = i16::try_from(MAX_QUEUED_FRAMES).unwrap();
    line.speech.speak(&numbered_frames(1, queued + 4));
    b.metronome.tick();
    let Message::Binary(frame) = from_agent(&mut ws).await else { panic!("esperava áudio") };
    assert_eq!(first_sample(&frame), 5, "os quatro mais antigos se perdem");

    line.speech.clear();
    line.speech.speak(&[99; FRAME_SAMPLES]);
    b.metronome.tick();
    let Message::Binary(frame) = from_agent(&mut ws).await else { panic!("esperava áudio") };
    assert_eq!(first_sample(&frame), 99);
    b.stop().await;
}

#[tokio::test]
async fn ponte_end_from_the_zap_ends_the_engine() {
    let mut b = Bridge::start().await;
    let mut ws = b.zap.next_connection().await;
    let (_, mut line) = b.call(&mut ws, "C1", OWNER, "entrada", Value::Null).await;

    let end = json!({"tipo": "fim", "id": "C1", "motivo": "desligou"});
    ws.send(Message::Text(end.to_string().into())).await.expect("fim ao agente");

    match b.seen().await {
        Seen::Ended(id, end) => assert_eq!((id.as_str(), end), ("C1", CallEnd::HungUp)),
        other => panic!("esperava o fim: {other:?}"),
    }
    let closed = tokio::time::timeout(CEILING, line.heard.recv()).await.expect("fim a tempo");
    assert_eq!(closed, None, "o áudio do WhatsApp fechou");
    b.stop().await;
}

#[tokio::test]
async fn ponte_dropped_websocket_ends_the_call_and_reconnects() {
    let mut b = Bridge::start().await;
    let mut ws = b.zap.next_connection().await;
    b.call(&mut ws, "C1", OWNER, "entrada", Value::Null).await;

    drop(ws);

    match b.seen().await {
        Seen::Ended(id, end) => assert_eq!((id.as_str(), end), ("C1", CallEnd::Disconnected)),
        other => panic!("esperava o fim: {other:?}"),
    }
    let mut again = b.zap.next_connection().await;
    let (call, _line) = b.call(&mut again, "C2", ALLOWED, "entrada", Value::Null).await;
    assert_eq!(call.id, "C2");
    b.stop().await;
}
