//! A ponte de áudio da ligação contra um zap falso de WebSocket num socket temporário: o contexto
//! pela pessoa do outro lado, a fala no ritmo do compasso, o fim e o desligar.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse as _, Response};
use axum::routing::get;
use futures_util::StreamExt as _;
use hangar_zap::{
    Backoff, CallBridgeOptions, CallDirection, CallEnd, CallLine, CallMode, CallStart, Endpoint, FRAME_SAMPLES, FrameClock,
    Pause, VoiceEngine, ZapCallBridge, ZapClient, real_time_clock,
};
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc, watch};
use tokio::task::JoinHandle;

use crate::fake::{CEILING, fixture};

/// O dono e um autorizado de `agente-configuracao.json`.
const OWNER: &str = "5511999990002@s.whatsapp.net";
const ALLOWED: &str = "5511999990012@s.whatsapp.net";

/// Como o zap falso responde `/conta`.
#[derive(Debug, Clone, Copy, Default)]
enum AccountReply {
    #[default]
    Fixture,
    Error,
    /// Não responde até o zap falso acabar.
    Hang,
}

#[derive(Clone)]
struct ZapState {
    accepted: mpsc::UnboundedSender<WebSocket>,
    reply: AccountReply,
    release: Arc<Notify>,
}

/// O zap falso: `/conta` e o WebSocket `/agente/chamada`, entregue ao teste.
struct FakeCallZap {
    _dir: tempfile::TempDir,
    socket: std::path::PathBuf,
    connections: mpsc::UnboundedReceiver<WebSocket>,
    release: Arc<Notify>,
    server: JoinHandle<()>,
}

impl FakeCallZap {
    async fn start(reply: AccountReply) -> Self {
        let dir = tempfile::tempdir().expect("pasta temporária");
        let socket = dir.path().join("zap.sock");
        let listener = tokio::net::UnixListener::bind(&socket).expect("socket");
        let (accepted, connections) = mpsc::unbounded_channel();
        let release = Arc::new(Notify::new());
        let state = ZapState { accepted, reply, release: Arc::clone(&release) };
        let router = Router::new().route("/conta", get(account)).route("/agente/chamada", get(upgrade)).with_state(state);
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.expect("zap falso");
        });
        Self { _dir: dir, socket, connections, release, server }
    }

    async fn next_connection(&mut self) -> WebSocket {
        tokio::time::timeout(CEILING, self.connections.recv()).await.expect("conexão a tempo").expect("zap falso vivo")
    }
}

impl Drop for FakeCallZap {
    fn drop(&mut self) {
        self.release.notify_waiters();
        self.server.abort();
    }
}

async fn account(State(state): State<ZapState>) -> Response {
    let failure = (StatusCode::INTERNAL_SERVER_ERROR, [(header::CONTENT_TYPE, "application/json")], r#"{"erro":"falha"}"#);
    match state.reply {
        AccountReply::Fixture => {
            let body = serde_json::to_vec(&fixture("agente-configuracao.json")).expect("JSON");
            ([(header::CONTENT_TYPE, "application/json")], body).into_response()
        }
        AccountReply::Error => failure.into_response(),
        AccountReply::Hang => {
            state.release.notified().await;
            failure.into_response()
        }
    }
}

async fn upgrade(State(state): State<ZapState>, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |socket| async move {
        let _ = state.accepted.send(socket);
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

struct TestEngine {
    seen: mpsc::UnboundedSender<Seen>,
    panic_on_first_start: AtomicBool,
}

impl VoiceEngine for TestEngine {
    fn started(&self, call: CallStart, line: CallLine) {
        assert!(!self.panic_on_first_start.swap(false, Ordering::SeqCst), "motor de teste quebrou no começo");
        let _ = self.seen.send(Seen::Started(call, line));
    }

    fn ended(&self, id: &str, end: CallEnd) {
        let _ = self.seen.send(Seen::Ended(id.to_owned(), end));
    }
}

/// O compasso de uma ligação no teste.
struct Beat {
    periods: mpsc::UnboundedSender<u32>,
    sent: usize,
    /// Quantas vezes a ponte pediu o próximo tique: o pedido n + 1 vem depois de ela tratar o n.
    asked: watch::Receiver<usize>,
}

/// O relógio do teste: cada `tick` passa períodos de 60 ms na ligação mais recente.
#[derive(Clone)]
struct Metronome {
    beats: Arc<Mutex<Vec<Beat>>>,
    created: Arc<watch::Sender<usize>>,
}

impl Metronome {
    fn new() -> Self {
        Self { beats: Arc::default(), created: Arc::new(watch::channel(0).0) }
    }

    fn clock(&self) -> FrameClock {
        let metronome = self.clone();
        Arc::new(move || {
            let (periods, receiver) = mpsc::unbounded_channel();
            let (asking, asked) = watch::channel(0);
            metronome.beats.lock().unwrap().push(Beat { periods, sent: 0, asked });
            metronome.created.send_modify(|n| *n += 1);
            futures_util::stream::unfold((receiver, asking), |(mut receiver, asking)| async move {
                asking.send_modify(|n| *n += 1);
                receiver.recv().await.map(|periods| (periods, (receiver, asking)))
            })
            .boxed()
        })
    }

    /// Espera o compasso da `n`-ésima ligação existir.
    async fn wait_call(&self, n: usize) {
        let mut created = self.created.subscribe();
        tokio::time::timeout(CEILING, created.wait_for(|count| *count >= n)).await.expect("ligação a tempo").expect("relógio vivo");
    }

    /// `periods` períodos passam de uma vez; volta quando a ponte terminou de tratá-los.
    async fn tick(&self, periods: u32) {
        let (mut asked, sent) = {
            let mut beats = self.beats.lock().unwrap();
            let beat = beats.last_mut().expect("compasso de uma ligação");
            beat.periods.send(periods).expect("ligação viva");
            beat.sent += 1;
            (beat.asked.clone(), beat.sent)
        };
        tokio::time::timeout(CEILING, asked.wait_for(|n| *n > sent)).await.expect("tique tratado a tempo").expect("ligação viva");
    }
}

#[derive(Default)]
struct Setup {
    reply: AccountReply,
    account_wait: Option<Pause>,
    panic_on_first_start: bool,
}

struct Bridge {
    zap: FakeCallZap,
    metronome: Metronome,
    seen: mpsc::UnboundedReceiver<Seen>,
    bridge: ZapCallBridge,
}

impl Bridge {
    async fn start() -> Self {
        Self::start_with(Setup::default()).await
    }

    async fn start_with(setup: Setup) -> Self {
        let zap = FakeCallZap::start(setup.reply).await;
        let metronome = Metronome::new();
        let (seen_tx, seen) = mpsc::unbounded_channel();
        let mut options = CallBridgeOptions {
            backoff: Backoff { initial: Duration::from_millis(10), max: Duration::from_millis(50) },
            clock: metronome.clock(),
            ..CallBridgeOptions::default()
        };
        if let Some(wait) = setup.account_wait {
            options.account_wait = wait;
        }
        let client = ZapClient::new(Endpoint::Unix(zap.socket.clone()));
        let engine = TestEngine { seen: seen_tx, panic_on_first_start: AtomicBool::new(setup.panic_on_first_start) };
        let bridge = ZapCallBridge::spawn(client, Arc::new(engine), options);
        Self { zap, metronome, seen, bridge }
    }

    async fn seen(&mut self) -> Seen {
        tokio::time::timeout(CEILING, self.seen.recv()).await.expect("motor a tempo").expect("ponte viva")
    }

    /// A ligação `id` com `with` começa no zap; devolve o que o motor recebeu.
    async fn call(&mut self, ws: &mut WebSocket, id: &str, with: &str, direction: &str, reason: Value) -> (CallStart, CallLine) {
        announce(ws, id, with, direction, reason).await;
        match self.seen().await {
            Seen::Started(call, line) => (call, line),
            other => panic!("esperava o começo: {other:?}"),
        }
    }

    async fn stop(self) {
        self.bridge.stop().await;
    }
}

async fn announce(ws: &mut WebSocket, id: &str, with: &str, direction: &str, reason: Value) {
    let text = json!({"tipo": "chamada", "id": id, "com": with, "direcao": direction, "motivo": reason});
    ws.send(Message::Text(text.to_string().into())).await.expect("texto ao agente");
}

/// A próxima mensagem do agente no zap.
async fn from_agent(ws: &mut WebSocket) -> Message {
    tokio::time::timeout(CEILING, ws.recv()).await.expect("mensagem a tempo").expect("WebSocket aberto").expect("mensagem")
}

/// Os próximos `count` quadros do agente, cada um com 60 ms.
async fn frames(ws: &mut WebSocket, count: usize) -> Vec<Vec<i16>> {
    let mut frames = Vec::new();
    for _ in 0..count {
        match from_agent(ws).await {
            Message::Binary(bytes) => {
                assert_eq!(bytes.len(), 1920, "quadro de 60 ms");
                frames.push(bytes.chunks_exact(2).map(|pair| i16::from_le_bytes([pair[0], pair[1]])).collect());
            }
            other => panic!("esperava áudio: {other:?}"),
        }
    }
    frames
}

/// O número de cada quadro de `numbered_frames`.
async fn frame_numbers(ws: &mut WebSocket, count: usize) -> Vec<i16> {
    frames(ws, count).await.iter().map(|frame| frame[0]).collect()
}

/// O próximo texto do agente, sem quadro antes.
async fn text_from_agent(ws: &mut WebSocket) -> Value {
    match from_agent(ws).await {
        Message::Text(text) => serde_json::from_str(&text).expect("texto em JSON"),
        Message::Binary(frame) => panic!("quadro de {} bytes antes do texto", frame.len()),
        other => panic!("esperava texto: {other:?}"),
    }
}

fn pcm(samples: &[i16]) -> Vec<u8> {
    samples.iter().flat_map(|s| s.to_le_bytes()).collect()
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

/// O zap pode dizer o dono com o aparelho no JID: continua sendo o dono.
#[tokio::test]
async fn ponte_owner_call_from_a_device_jid_opens_the_engine_with_the_owner_context() {
    let mut b = Bridge::start().await;
    let mut ws = b.zap.next_connection().await;

    let (call, _line) = b.call(&mut ws, "C1", "5511999990002:7@s.whatsapp.net", "entrada", Value::Null).await;

    assert_eq!(call.mode, CallMode::Owner);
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
async fn ponte_owner_call_opens_message_mode_when_the_account_fails_or_does_not_answer() {
    let give_up_now: Pause = Arc::new(|_| Box::pin(async {}));
    for (reply, account_wait) in [(AccountReply::Error, None), (AccountReply::Hang, Some(give_up_now))] {
        let mut b = Bridge::start_with(Setup { reply, account_wait, ..Setup::default() }).await;
        let mut ws = b.zap.next_connection().await;

        let (call, _line) = b.call(&mut ws, "C1", OWNER, "entrada", Value::Null).await;

        assert_eq!(call.mode, CallMode::Message, "/conta {reply:?}");
        b.stop().await;
    }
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
async fn ponte_speech_starts_two_frames_ahead_then_leaves_one_per_tick() {
    let mut b = Bridge::start().await;
    let mut ws = b.zap.next_connection().await;
    let (_, line) = b.call(&mut ws, "C1", OWNER, "entrada", Value::Null).await;

    // 600 ms de fala de uma vez: o começo leva dois quadros de folga, depois um por tique.
    line.speech.speak(&numbered_frames(1, 10));
    b.metronome.tick(1).await;
    assert_eq!(frame_numbers(&mut ws, 3).await, [1, 2, 3]);
    for n in 4..=5 {
        b.metronome.tick(1).await;
        assert_eq!(frame_numbers(&mut ws, 1).await, [n]);
    }

    // Nada saiu além do compasso: depois de limpar a fila, o próximo quadro é o novo.
    line.speech.clear();
    line.speech.speak(&[99; FRAME_SAMPLES]);
    b.metronome.tick(1).await;
    assert_eq!(frame_numbers(&mut ws, 1).await, [99]);
    b.stop().await;
}

#[tokio::test]
async fn ponte_late_tick_keeps_the_frame_count_and_never_runs_more_than_five_ahead() {
    let mut b = Bridge::start().await;
    let mut ws = b.zap.next_connection().await;
    let (_, line) = b.call(&mut ws, "C1", OWNER, "entrada", Value::Null).await;
    line.speech.speak(&numbered_frames(1, 30));

    // Um tique que chega 120 ms atrasado repõe os dois quadros que o zap tocou; 600 ms parado,
    // só a folga volta, que o zap guarda no máximo 5.
    let expected: [(u32, &[i16]); 7] =
        [(1, &[1, 2, 3]), (1, &[4]), (3, &[5, 6, 7]), (1, &[8]), (1, &[9]), (10, &[10, 11, 12]), (1, &[13])];
    let (mut elapsed, mut sent) = (0, 0);
    for (periods, numbers) in expected {
        b.metronome.tick(periods).await;
        assert_eq!(frame_numbers(&mut ws, numbers.len()).await, numbers, "depois de {periods} períodos");
        elapsed += i64::from(periods);
        sent += i64::try_from(numbers.len()).unwrap();
        assert!(sent - elapsed <= 5, "{sent} quadros em {elapsed} períodos");
        if elapsed == 7 {
            assert_eq!(sent, 9, "o atraso não perde quadro: os 7 períodos mais a folga");
        }
    }

    line.speech.clear();
    line.speech.speak(&[99; FRAME_SAMPLES]);
    b.metronome.tick(1).await;
    assert_eq!(frame_numbers(&mut ws, 1).await, [99]);
    b.stop().await;
}

#[tokio::test(start_paused = true)]
async fn ponte_real_time_clock_counts_the_periods_of_a_late_tick_and_keeps_the_beat() {
    let start = tokio::time::Instant::now();
    let mut beats = real_time_clock()();
    let mut seen = Vec::new();

    seen.push((beats.next().await, start.elapsed()));
    // 30 ms atrasado: o tique seguinte não se desloca.
    tokio::time::advance(Duration::from_millis(90)).await;
    seen.push((beats.next().await, start.elapsed()));
    seen.push((beats.next().await, start.elapsed()));
    // Parado 150 ms: dois períodos de uma vez.
    tokio::time::advance(Duration::from_millis(150)).await;
    seen.push((beats.next().await, start.elapsed()));
    seen.push((beats.next().await, start.elapsed()));

    let ms = Duration::from_millis;
    assert_eq!(seen, [(Some(1), ms(60)), (Some(1), ms(150)), (Some(1), ms(180)), (Some(2), ms(330)), (Some(1), ms(360))]);
}

#[tokio::test]
async fn ponte_partial_speech_waits_for_the_rest_instead_of_padding_with_silence() {
    let mut b = Bridge::start().await;
    let mut ws = b.zap.next_connection().await;
    let (_, line) = b.call(&mut ws, "C1", OWNER, "entrada", Value::Null).await;
    let speech: Vec<i16> = (1..=2880).collect();

    // O agy fala em pedaços de ~180 ms a cada 3 tiques, e o pedaço não fecha quadro.
    line.speech.speak(&speech[..2832]);
    b.metronome.tick(1).await;
    assert_eq!(frames(&mut ws, 2).await.concat(), speech[..1920]);
    for _ in 0..3 {
        b.metronome.tick(1).await;
    }
    line.speech.speak(&speech[2832..]);
    b.metronome.tick(1).await;

    assert_eq!(frames(&mut ws, 1).await.concat(), speech[1920..], "a sobra esperou o resto, sem silêncio no meio");
    b.stop().await;
}

#[tokio::test]
async fn ponte_speech_tail_is_padded_with_silence_on_finish_or_after_400_ms_without_speech() {
    let mut b = Bridge::start().await;
    let mut ws = b.zap.next_connection().await;
    let (_, line) = b.call(&mut ws, "C1", OWNER, "entrada", Value::Null).await;
    let speech: Vec<i16> = (1..=1000).collect();
    let tail: Vec<i16> = speech[960..].iter().copied().chain(std::iter::repeat_n(0, 920)).collect();

    line.speech.speak(&speech);
    line.speech.finish();
    b.metronome.tick(1).await;
    assert_eq!(frames(&mut ws, 2).await, [speech[..960].to_vec(), tail.clone()], "o fim da fala sai no tique");

    line.speech.speak(&speech);
    b.metronome.tick(1).await;
    assert_eq!(frames(&mut ws, 1).await, [speech[..960].to_vec()]);
    b.metronome.tick(6).await;
    assert_eq!(frames(&mut ws, 1).await, [tail], "sem o fim dito, a sobra sai depois de 420 ms sem fala");
    b.stop().await;
}

#[tokio::test]
async fn ponte_hang_up_waits_for_the_farewell_to_play_out() {
    let mut b = Bridge::start().await;
    let mut ws = b.zap.next_connection().await;
    let (_, line) = b.call(&mut ws, "C1", OWNER, "entrada", Value::Null).await;

    line.speech.speak(&numbered_frames(1, 3));
    line.speech.hang_up();
    b.metronome.tick(1).await;
    assert_eq!(frame_numbers(&mut ws, 3).await, [1, 2, 3]);
    // O zap ainda toca o que guardou: 4 tiques depois, a despedida que continua sai antes do desligar.
    for _ in 0..4 {
        b.metronome.tick(1).await;
    }
    line.speech.speak(&[99; FRAME_SAMPLES]);
    b.metronome.tick(1).await;
    assert_eq!(frame_numbers(&mut ws, 1).await, [99]);

    for _ in 0..5 {
        b.metronome.tick(1).await;
    }
    assert_eq!(text_from_agent(&mut ws).await, json!({"tipo": "desligar", "id": "C1"}));
    b.stop().await;
}

#[tokio::test]
async fn ponte_hang_up_goes_out_after_10_s_even_while_the_engine_keeps_speaking() {
    let mut b = Bridge::start().await;
    let mut ws = b.zap.next_connection().await;
    let (_, line) = b.call(&mut ws, "C1", OWNER, "entrada", Value::Null).await;

    line.speech.speak(&numbered_frames(1, 100));
    line.speech.hang_up();
    b.metronome.tick(166).await;
    assert_eq!(frame_numbers(&mut ws, 3).await, [1, 2, 3]);
    b.metronome.tick(1).await;

    assert_eq!(frame_numbers(&mut ws, 1).await, [4]);
    assert_eq!(text_from_agent(&mut ws).await, json!({"tipo": "desligar", "id": "C1"}));
    b.stop().await;
}

#[tokio::test]
async fn ponte_output_queue_keeps_10_s_of_the_newest_speech_and_clear_drops_it() {
    let mut b = Bridge::start().await;
    let mut ws = b.zap.next_connection().await;
    let (_, line) = b.call(&mut ws, "C1", OWNER, "entrada", Value::Null).await;

    // 171 quadros (10,26 s) de uma vez: o teto de 10 s (167 quadros) só perde os 4 mais antigos.
    line.speech.speak(&numbered_frames(1, 171));
    b.metronome.tick(1).await;
    assert_eq!(frame_numbers(&mut ws, 3).await, [5, 6, 7]);

    line.speech.clear();
    line.speech.speak(&[99; FRAME_SAMPLES]);
    b.metronome.tick(1).await;
    assert_eq!(frame_numbers(&mut ws, 1).await, [99]);
    b.stop().await;
}

#[tokio::test]
async fn ponte_end_from_the_zap_ends_the_engine_with_the_reason() {
    let mut b = Bridge::start().await;
    let mut ws = b.zap.next_connection().await;

    let cases = [("desligou", CallEnd::HungUp), ("queda", CallEnd::Dropped), ("agente", CallEnd::ByEngine)];
    for (n, (reason, expected)) in cases.into_iter().enumerate() {
        let id = format!("C{n}");
        let (_, mut line) = b.call(&mut ws, &id, OWNER, "entrada", Value::Null).await;

        let end = json!({"tipo": "fim", "id": id, "motivo": reason});
        ws.send(Message::Text(end.to_string().into())).await.expect("fim ao agente");

        match b.seen().await {
            Seen::Ended(ended, end) => assert_eq!((ended, end), (id, expected), "motivo {reason}"),
            other => panic!("esperava o fim: {other:?}"),
        }
        let closed = tokio::time::timeout(CEILING, line.heard.recv()).await.expect("fim a tempo");
        assert_eq!(closed, None, "o áudio do WhatsApp fechou");
    }
    b.stop().await;
}

/// A ligação no ar segura a atualização automática do zap (`in_call`), do texto `chamada` até o fim dela.
#[tokio::test]
async fn ponte_call_on_air_is_in_use_until_it_ends() {
    let mut b = Bridge::start().await;
    let mut ws = b.zap.next_connection().await;
    assert!(!b.bridge.in_call(), "sem ligação, nada em uso");

    let (_call, _line) = b.call(&mut ws, "C1", OWNER, "entrada", Value::Null).await;
    assert!(b.bridge.in_call(), "a ligação no ar está em uso");
    let end = json!({"tipo": "fim", "id": "C1", "motivo": "desligou"});
    ws.send(Message::Text(end.to_string().into())).await.expect("fim ao agente");
    match b.seen().await {
        Seen::Ended(id, _) => assert_eq!(id, "C1"),
        other => panic!("esperava o fim: {other:?}"),
    }
    assert!(!b.bridge.in_call(), "a ligação que acabou solta o zap");
    b.stop().await;
}

#[tokio::test]
async fn ponte_new_call_without_the_end_of_the_previous_drops_it() {
    let mut b = Bridge::start().await;
    let mut ws = b.zap.next_connection().await;
    let (_, mut first) = b.call(&mut ws, "C1", OWNER, "entrada", Value::Null).await;

    announce(&mut ws, "C2", ALLOWED, "entrada", Value::Null).await;

    match b.seen().await {
        Seen::Ended(id, end) => assert_eq!((id.as_str(), end), ("C1", CallEnd::Dropped)),
        other => panic!("esperava o fim da primeira: {other:?}"),
    }
    match b.seen().await {
        Seen::Started(call, _) => assert_eq!(call.id, "C2"),
        other => panic!("esperava o começo da segunda: {other:?}"),
    }
    let closed = tokio::time::timeout(CEILING, first.heard.recv()).await.expect("fim a tempo");
    assert_eq!(closed, None, "o áudio da primeira fechou");
    b.stop().await;
}

#[tokio::test]
async fn ponte_engine_panic_on_start_hangs_up_and_keeps_the_bridge() {
    let mut b = Bridge::start_with(Setup { panic_on_first_start: true, ..Setup::default() }).await;
    let mut ws = b.zap.next_connection().await;

    announce(&mut ws, "C1", OWNER, "entrada", Value::Null).await;
    b.metronome.wait_call(1).await;
    for _ in 0..5 {
        b.metronome.tick(1).await;
    }
    assert_eq!(text_from_agent(&mut ws).await, json!({"tipo": "desligar", "id": "C1"}));

    let end = json!({"tipo": "fim", "id": "C1", "motivo": "agente"});
    ws.send(Message::Text(end.to_string().into())).await.expect("fim ao agente");
    match b.seen().await {
        Seen::Ended(id, end) => assert_eq!((id.as_str(), end), ("C1", CallEnd::ByEngine)),
        other => panic!("esperava o fim: {other:?}"),
    }
    let (call, _line) = b.call(&mut ws, "C2", OWNER, "entrada", Value::Null).await;
    assert_eq!(call.id, "C2");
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
