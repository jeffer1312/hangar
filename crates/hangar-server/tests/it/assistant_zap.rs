//! O WhatsApp do agente ligado ao despachante, com o zap falso num socket temporário: a fila cheia não perde
//! pedido, a terceira rodada que falha conclui com falha e avisa o dono, a interrompida e a que já respondeu não
//! contam como falha, o assumir que falha entrega de novo, o Assistente desligado responde com a chave do pedido, a
//! rodada sabe quem é o dono, o grupo e o tipo, o pedido novo que reaproveita o `seq` começa do zero e não herda o
//! desfecho do velho, e o incerto que o iniciar deixou é avisado ao dono uma vez. A resposta "1 <código>" do dono, na
//! conversa direta, decide o cartão sem rodada; a resposta da rodada repete a chave na nova tentativa e não repete o 502
//! nem o 400 (a recusa, que conclui com falha), e o incerto que o próprio Hangar concluiu não volta como aviso de reinício;
//! a resposta a quem não é o dono depois de a rodada ler dado do dono vira cartão que pede a decisão ao dono; o aviso da
//! rodada vai pelo WhatsApp só com a opção ligada. O concluir que achou o zap fora se repete no iniciar seguinte, e o
//! cartão de grupo aprovado depois de um reinício não sai.
#![cfg(unix)]

use std::collections::{BTreeSet, HashMap};
use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::Response;
use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use futures_util::future::BoxFuture;
use futures_util::stream::{self, StreamExt as _};
use hangar_api::assistant::{AgentMessage, EngineProvider, EngineSlot, Round, RoundOrigin, RoundStatus, RoundTrigger, Settings, WatchMode};
use hangar_assistant::zap::Decision;
use hangar_assistant::{DispatchHandle, Dispatcher, Error, Host, HostFuture, MESSAGES_MAX, RoundOutcome, Store};
use hangar_server::assistant::round::{Attempt, Executor, Machine, run_round_from};
use hangar_server::assistant::zap::{
    AgentLedger, ApprovalDesk, FAILED_ROUND_RETRY, INBOX_RETRY, OwnerAsks, OwnerNotice, PendingAsk, QUIET_RECHECK, ROUND_FAILURES_MAX, ReplyFailure,
    TEXT_MAX, WithZap, ZapBridge, forward_post, typing_delay, AROUND_REPLY_TIMEOUT,
};
use hangar_server::claude_p::Output;
use hangar_server::assistant::engine::Failure;
use hangar_server::routes::AppState;
use hangar_zap::{Backoff, ChatMessage, Endpoint, ListenerOptions, Pause, ZapClient};
use serde_json::{Value, json};
use tokio::sync::{Notify, Semaphore, mpsc};
use tokio::task::JoinHandle;

/// Teto de qualquer espera do teste: só estoura se o código travar.
const CEILING: Duration = Duration::from_secs(10);
const OWNER: &str = "5511999990002@s.whatsapp.net";
const OTHER: &str = "5511999990012@s.whatsapp.net";

fn fixture(name: &str) -> Value {
    let text = match name {
        "agente-pendentes.json" => include_str!("../../../hangar-zap/tests/fixtures/agente-pendentes.json"),
        "agente-pendentes-grupo.json" => include_str!("../../../hangar-zap/tests/fixtures/agente-pendentes-grupo.json"),
        "agente-ok.json" => include_str!("../../../hangar-zap/tests/fixtures/agente-ok.json"),
        "agente-enviar.json" => include_str!("../../../hangar-zap/tests/fixtures/agente-enviar.json"),
        "agente-configuracao.json" => include_str!("../../../hangar-zap/tests/fixtures/agente-configuracao.json"),
        "agente-erro-conflito.json" => include_str!("../../../hangar-zap/tests/fixtures/agente-erro-conflito.json"),
        "agente-erro-destino.json" => include_str!("../../../hangar-zap/tests/fixtures/agente-erro-destino.json"),
        "sse-mensagem.json" => include_str!("../../../hangar-zap/tests/fixtures/sse-mensagem.json"),
        other => panic!("fixture desconhecida: {other}"),
    };
    serde_json::from_str(text).expect("fixture em JSON")
}

/// O pedido direto da fixture (de `OTHER`, que não é o dono) com outro `seq`.
fn direct(seq: i64) -> Value {
    let mut entry = fixture("agente-pendentes.json")[0].clone();
    entry["seq"] = Value::from(seq);
    entry
}

#[derive(Debug, Clone)]
struct Call {
    path: String,
    body: Value,
}

#[derive(Default)]
struct Shared {
    pending: Mutex<Vec<Value>>,
    calls: Mutex<Vec<Call>>,
    changed: Notify,
    sse: Mutex<Option<mpsc::UnboundedSender<Bytes>>>,
    /// Quantos `/agente/enviar` seguidos respondem 503 antes do primeiro que passa.
    failing_sends: AtomicUsize,
    /// Quantos `/agente/enviar` seguidos respondem 502: a mensagem pode ter saído.
    uncertain_sends: AtomicUsize,
    /// Quantos `/agente/enviar` seguidos respondem 400: o WhatsApp recusou e nada saiu.
    rejected_sends: AtomicUsize,
    /// Os pedidos assumidos, para o concluir incerto virar ocorrência do `/automacao` como no zap.
    claimed: Mutex<HashMap<i64, Value>>,
    /// Quantos `/agente/assumir` seguidos assumem o pedido e respondem 503, como a resposta que se perdeu no prazo.
    lost_claims: AtomicUsize,
    /// Quantos `GET /automacao` seguidos respondem 503.
    failing_states: AtomicUsize,
    /// Quantos `/agente/concluir` seguidos respondem 503, como o zap fora do ar.
    failing_finishes: AtomicUsize,
    /// Quantos `/agente/assumir` seguidos respondem 503.
    failing_claims: AtomicUsize,
    starts: AtomicUsize,
    /// As ocorrências de `GET /automacao` desde antes do primeiro `/agente/iniciar`.
    occurrences: Mutex<Vec<Value>>,
    /// As que o primeiro `/agente/iniciar` acrescenta.
    occurrences_after_start: Mutex<Vec<Value>>,
    /// A lida e o "digitando…" (`/api/conversas/…`) ficam sem resposta.
    silent_chats: AtomicBool,
}

/// O `zap serve` de uma conta de agente: as fixtures do `zap-api` e as regras da fila que a ponte usa.
struct FakeZap {
    _dir: tempfile::TempDir,
    socket: PathBuf,
    shared: Arc<Shared>,
    server: JoinHandle<()>,
}

impl FakeZap {
    async fn start(pending: Vec<Value>) -> Self {
        let dir = tempfile::tempdir().expect("pasta temporária");
        let socket = dir.path().join("zap.sock");
        let listener = tokio::net::UnixListener::bind(&socket).expect("socket");
        let shared = Arc::new(Shared::default());
        *shared.pending.lock().unwrap() = pending;
        let router = Router::new().fallback(handle).with_state(Arc::clone(&shared));
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.expect("dublê do zap");
        });
        Self { _dir: dir, socket, shared, server }
    }

    fn client(&self) -> ZapClient {
        ZapClient::new(Endpoint::Unix(self.socket.clone()))
    }

    fn calls_to(&self, path: &str) -> Vec<Call> {
        self.shared.calls.lock().unwrap().iter().filter(|c| c.path == path).cloned().collect()
    }

    async fn wait_until(&self, what: &str, done: impl Fn(&[Call]) -> bool) {
        let wait = async {
            loop {
                let changed = self.shared.changed.notified();
                tokio::pin!(changed);
                changed.as_mut().enable();
                if done(&self.shared.calls.lock().unwrap()) {
                    return;
                }
                changed.await;
            }
        };
        let calls = || self.shared.calls.lock().unwrap().iter().map(|c| format!("{} {}", c.path, c.body)).collect::<Vec<_>>();
        tokio::time::timeout(CEILING, wait).await.unwrap_or_else(|_| panic!("esperando {what}: {:#?}", calls()));
    }
}

impl Drop for FakeZap {
    fn drop(&mut self) {
        self.server.abort();
    }
}

/// O pedido `seq` que o iniciar de um gateway novo marcou como incerto, como o zap grava a ocorrência.
fn restart_uncertain(seq: i64, text: &str) -> Value {
    serde_json::json!({
        "origem": "Pedido",
        "identidade": seq.to_string(),
        "destino": OTHER,
        "descricao": text,
        "erro": "O agente reiniciou durante o processamento; confira o resultado antes de repetir.",
        "em": 1_796_656_600 + seq,
        "estado": "incerto"
    })
}

/// Os `seq` concluídos com `estado`.
fn finished(calls: &[Call], estado: &str) -> BTreeSet<i64> {
    calls.iter().filter(|c| c.path == "/agente/concluir" && c.body["estado"] == estado).filter_map(|c| c.body["seq"].as_i64()).collect()
}

async fn handle(State(shared): State<Arc<Shared>>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let bytes = axum::body::to_bytes(body, 1 << 20).await.expect("corpo");
    let call = Call {
        path: parts.uri.path().to_owned(),
        body: if bytes.is_empty() { Value::Null } else { serde_json::from_slice(&bytes).expect("corpo JSON") },
    };
    if shared.silent_chats.load(Ordering::SeqCst) && call.path.starts_with("/api/conversas/") {
        shared.calls.lock().unwrap().push(call);
        shared.changed.notify_waiters();
        return std::future::pending().await;
    }
    let response = respond(&shared, &call, parts.uri.query().unwrap_or_default(), &parts.headers);
    shared.calls.lock().unwrap().push(call);
    shared.changed.notify_waiters();
    response
}

fn respond(shared: &Shared, call: &Call, query: &str, headers: &HeaderMap) -> Response {
    match call.path.as_str() {
        "/eventos" => sse(shared),
        "/conta" => json(StatusCode::OK, fixture("agente-configuracao.json")),
        "/agente/iniciar" => {
            shared.starts.fetch_add(1, Ordering::SeqCst);
            json(StatusCode::OK, fixture("agente-ok.json"))
        }
        "/agente/concluir" if fail_once(&shared.failing_finishes) => json(StatusCode::SERVICE_UNAVAILABLE, serde_json::json!({"erro": "zap fora do ar"})),
        "/agente/concluir" => {
            // O zap mostra o concluído como incerto entre as ocorrências, igual ao que o iniciar de outro gateway marca.
            if call.body["estado"] == "incerto"
                && let Some(seq) = call.body["seq"].as_i64()
                && let Some(entry) = shared.claimed.lock().unwrap().get(&seq).cloned()
            {
                shared.occurrences.lock().unwrap().push(serde_json::json!({"origem": "Pedido", "identidade": seq.to_string(),
                    "destino": entry["conversa"], "descricao": entry["texto"], "erro": call.body["erro"], "em": entry["em"], "estado": "incerto"}));
            }
            json(StatusCode::OK, fixture("agente-ok.json"))
        }
        "/automacao" if fail_once(&shared.failing_states) => json(StatusCode::SERVICE_UNAVAILABLE, serde_json::json!({"erro": "zap subindo"})),
        "/automacao" => {
            let mut occurrences = shared.occurrences.lock().unwrap().clone();
            if shared.starts.load(Ordering::SeqCst) > 0 {
                occurrences.extend(shared.occurrences_after_start.lock().unwrap().iter().cloned());
            }
            json(StatusCode::OK, serde_json::json!({"config": {}, "estado": {"ocorrencias": occurrences}}))
        }
        "/agente/pendentes" => {
            let after = query.split('&').filter_map(|p| p.split_once('=')).find(|(k, _)| *k == "depois").map_or(0, |(_, v)| v.parse().unwrap());
            let page: Vec<Value> =
                shared.pending.lock().unwrap().iter().filter(|e| e["seq"].as_i64().unwrap() > after).take(100).cloned().collect();
            json(StatusCode::OK, Value::Array(page))
        }
        "/agente/assumir" if fail_once(&shared.failing_claims) => json(StatusCode::SERVICE_UNAVAILABLE, serde_json::json!({"erro": "zap ocupado"})),
        "/agente/assumir" => {
            let seq = call.body["seq"].as_i64();
            let mut pending = shared.pending.lock().unwrap();
            let Some(at) = pending.iter().position(|e| e["seq"].as_i64() == seq) else {
                return json(StatusCode::CONFLICT, fixture("agente-erro-conflito.json"));
            };
            let entry = pending.remove(at);
            shared.claimed.lock().unwrap().insert(entry["seq"].as_i64().unwrap(), entry);
            if fail_once(&shared.lost_claims) {
                json(StatusCode::SERVICE_UNAVAILABLE, serde_json::json!({"erro": "prazo"}))
            } else {
                json(StatusCode::OK, fixture("agente-ok.json"))
            }
        }
        "/agente/enviar" => {
            // No grupo, a resposta só sai provando a posse do pedido; na conversa direta de quem está na lista, sem ela.
            let scoped = ["x-zap-seq", "x-zap-gateway"].iter().all(|h| headers.get(*h).is_some_and(|v| !v.is_empty()));
            if call.body["para"].as_str().is_some_and(|to| to.ends_with("@g.us")) && !scoped {
                json(StatusCode::FORBIDDEN, fixture("agente-erro-destino.json"))
            } else if fail_once(&shared.rejected_sends) {
                json(StatusCode::BAD_REQUEST, serde_json::json!({"erro": "o WhatsApp recusou a mensagem"}))
            } else if fail_once(&shared.uncertain_sends) {
                json(StatusCode::BAD_GATEWAY, serde_json::json!({"erro": "o envio ficou sem confirmação do WhatsApp"}))
            } else if fail_once(&shared.failing_sends) {
                json(StatusCode::SERVICE_UNAVAILABLE, serde_json::json!({"erro": "WhatsApp fora do ar"}))
            } else {
                json(StatusCode::OK, fixture("agente-enviar.json"))
            }
        }
        path if path.starts_with("/api/conversas/") && (path.ends_with("/lida") || path.ends_with("/digitando")) => {
            json(StatusCode::OK, fixture("agente-ok.json"))
        }
        _ => json(StatusCode::NOT_FOUND, serde_json::json!({"erro": "rota desconhecida"})),
    }
}

/// Gasta uma das falhas que restam em `counter`.
fn fail_once(counter: &AtomicUsize) -> bool {
    counter.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1)).is_ok()
}

fn sse(shared: &Shared) -> Response {
    let (send, mut receive) = mpsc::unbounded_channel::<Bytes>();
    *shared.sse.lock().unwrap() = Some(send);
    let first = stream::once(async { Ok::<_, Infallible>(Bytes::from_static(b": conectado\n\n")) });
    let rest = stream::poll_fn(move |cx| receive.poll_recv(cx).map(|b| b.map(Ok::<_, Infallible>)));
    Response::builder().header(header::CONTENT_TYPE, "text/event-stream").body(Body::from_stream(first.chain(rest))).expect("SSE")
}

fn json(status: StatusCode, body: Value) -> Response {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(serde_json::to_vec(&body).expect("JSON")))
        .expect("resposta")
}

/// Cada rodada grava o lote e termina com `status` (`stopped`: interrompida); com `gate`, só termina com uma licença
/// dele; com `answers`, responde cada mensagem antes de terminar.
struct FakeHost {
    store: Arc<Store>,
    now: DateTime<Utc>,
    status: RoundStatus,
    stopped: bool,
    gate: Option<Arc<Semaphore>>,
    answers: Option<Arc<ZapBridge>>,
    rounds: mpsc::UnboundedSender<Vec<AgentMessage>>,
}

impl Host for FakeHost {
    fn now(&self) -> DateTime<Utc> {
        self.now
    }

    fn timezone(&self) -> Tz {
        Tz::UTC
    }

    fn run_round(&self, trigger: RoundTrigger, since: Option<DateTime<Utc>>, origin: Option<RoundOrigin>) -> HostFuture<'_, Result<Round, Error>> {
        Box::pin(async move {
            let round = self.store.start_round_from(trigger, since, origin, self.now)?;
            if let Some(RoundOrigin::Whatsapp { messages }) = &round.origin {
                let _ = self.rounds.send(messages.clone());
                if let Some(bridge) = &self.answers {
                    messages.iter().for_each(|m| bridge.concluded(m.seq, &m.id));
                }
            }
            if let Some(gate) = &self.gate {
                gate.acquire().await.expect("teste vivo").forget();
            }
            let outcome = RoundOutcome { stopped: self.stopped, ..RoundOutcome::default() };
            self.store.finish_round_with(&round.id, self.status, None, Vec::new(), outcome, self.now)
        })
    }

    fn refuse_messages(&self, _messages: Vec<AgentMessage>) {}
}

struct Notices(mpsc::UnboundedSender<String>);

impl OwnerNotice for Notices {
    fn notify(&self, text: String) {
        let _ = self.0.send(text);
    }
}

/// A espera do teste: conta cada pedido de espera e só solta quando `release` libera.
fn gated_pause() -> (Pause, mpsc::UnboundedReceiver<Duration>, Arc<Semaphore>) {
    let (waits, waited) = mpsc::unbounded_channel();
    let release = Arc::new(Semaphore::new(0));
    let gate = release.clone();
    let pause: Pause = Arc::new(move |wait| {
        let (waits, gate) = (waits.clone(), gate.clone());
        Box::pin(async move {
            let _ = waits.send(wait);
            gate.acquire().await.expect("teste vivo").forget();
        })
    });
    (pause, waited, release)
}

struct Setup {
    _dir: tempfile::TempDir,
    bridge: Arc<ZapBridge>,
    handle: DispatchHandle,
    dispatcher: Option<Dispatcher>,
    rounds: mpsc::UnboundedReceiver<Vec<AgentMessage>>,
    notices: mpsc::UnboundedReceiver<String>,
}

fn setup(settings: Settings, status: RoundStatus, pause: Pause) -> Setup {
    setup_with(settings, status, pause, |_, _| {})
}

/// `setup` com o `FakeHost` ajustado por `tune`, que recebe também a ponte.
fn setup_with(settings: Settings, status: RoundStatus, pause: Pause, tune: impl FnOnce(&mut FakeHost, &Arc<ZapBridge>)) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(&dir.path().join("assistant.sqlite3")).unwrap());
    let now = DateTime::parse_from_rfc3339("2026-12-15T09:00:00-03:00").unwrap().with_timezone(&Utc);
    store.save_settings(settings, now).unwrap();
    let (sent, rounds) = mpsc::unbounded_channel();
    let (notify, notices) = mpsc::unbounded_channel();
    let bridge = ZapBridge::new(Arc::new(Notices(notify)), pause);
    let mut inner = FakeHost { store: store.clone(), now, status, stopped: false, gate: None, answers: None, rounds: sent };
    tune(&mut inner, &bridge);
    let host = Arc::new(WithZap { inner, bridge: bridge.clone() });
    let (handle, dispatcher) = Dispatcher::new(store, host);
    Setup { _dir: dir, bridge, handle, dispatcher: Some(dispatcher), rounds, notices }
}

fn on() -> Settings {
    Settings { enabled: true, beta: true, ..Settings::default() }
}

fn options() -> ListenerOptions {
    ListenerOptions { backoff: Backoff { initial: Duration::from_millis(10), max: Duration::from_millis(50) }, ..ListenerOptions::default() }
}

impl Setup {
    async fn connect(&self, fake: &FakeZap) {
        self.bridge.connect(fake.client(), "gw-teste".to_owned(), self.handle.clone(), options()).await;
    }

    fn run(&mut self) -> JoinHandle<()> {
        tokio::spawn(self.dispatcher.take().expect("despachante").run())
    }

    async fn next_round(&mut self) -> Vec<AgentMessage> {
        tokio::time::timeout(CEILING, self.rounds.recv()).await.expect("rodada a tempo").expect("despachante vivo")
    }

    async fn stop(self, dispatcher: JoinHandle<()>) {
        self.bridge.disconnect().await;
        dispatcher.abort();
        let _ = dispatcher.await;
    }
}

#[tokio::test]
async fn zap_request_that_finds_the_inbox_full_comes_back_later_and_is_answered() {
    let last = i64::try_from(MESSAGES_MAX).unwrap() + 1;
    let fake = FakeZap::start((1..=last).map(direct).collect()).await;
    let (pause, mut waited, release) = gated_pause();
    let mut s = setup(on(), RoundStatus::Done, pause);
    s.connect(&fake).await;

    // Sem o despachante drenando, a fila enche e o último pedido fica de fora.
    let wait = tokio::time::timeout(CEILING, waited.recv()).await.expect("espera pela fila").unwrap();
    assert_eq!(wait, INBOX_RETRY);
    let dispatcher = s.run();
    release.add_permits(1000);

    let mut seen = BTreeSet::new();
    while !seen.contains(&last) {
        seen.extend(s.next_round().await.iter().map(|m| m.seq));
    }
    assert_eq!(seen, (1..=last).collect::<BTreeSet<_>>());
    // Cada rodada conclui o lote numa tarefa própria: a segunda pode terminar antes da primeira.
    let all = (1..=last).collect::<BTreeSet<_>>();
    fake.wait_until("todos concluídos", |calls| finished(calls, "concluida") == all).await;
    assert_eq!(finished(&fake.calls_to("/agente/concluir"), "concluida"), all, "rodada sem resposta conclui o pedido");
    s.stop(dispatcher).await;
}

#[tokio::test]
async fn zap_third_failed_round_finishes_the_request_as_failed_and_tells_the_owner() {
    let fake = FakeZap::start(vec![direct(18)]).await;
    let (pause, mut waited, release) = gated_pause();
    release.add_permits(1000);
    let mut s = setup(on(), RoundStatus::Failed, pause);
    s.connect(&fake).await;
    let dispatcher = s.run();

    for _ in 0..2 {
        assert_eq!(s.next_round().await.iter().map(|m| m.seq).collect::<Vec<_>>(), [18]);
        assert_eq!(tokio::time::timeout(CEILING, waited.recv()).await.expect("espera da nova tentativa"), Some(FAILED_ROUND_RETRY));
        assert!(finished(&fake.calls_to("/agente/concluir"), "falha").is_empty(), "antes da terceira o pedido segue pendente");
    }
    assert_eq!(s.next_round().await.iter().map(|m| m.seq).collect::<Vec<_>>(), [18]);

    fake.wait_until("a conclusão com falha", |calls| finished(calls, "falha").contains(&18)).await;
    assert_eq!(fake.calls_to("/agente/assumir").iter().filter(|c| c.body["seq"] == 18).count(), 1);
    let notice = tokio::time::timeout(CEILING, s.notices.recv()).await.expect("aviso ao dono").unwrap();
    assert!(notice.contains(OTHER), "o aviso diz quem mandou: {notice}");
    s.stop(dispatcher).await;
}

#[tokio::test]
async fn zap_new_request_on_a_reused_seq_does_not_inherit_the_failures_of_the_old_one() {
    let fake = FakeZap::start(vec![direct(18)]).await;
    let (pause, mut waited, release) = gated_pause();
    let mut s = setup(on(), RoundStatus::Failed, pause);
    s.connect(&fake).await;
    let dispatcher = s.run();

    for round in 1..=3 {
        assert_eq!(s.next_round().await.iter().map(|m| m.seq).collect::<Vec<_>>(), [18]);
        let wait = tokio::time::timeout(CEILING, waited.recv()).await.unwrap_or_else(|_| panic!("rodada {round} sem nova tentativa"));
        assert_eq!(wait, Some(FAILED_ROUND_RETRY));
        if round == 2 {
            // A conversa limpa leva o pedido H1, e a mensagem seguinte herda o seq 18.
            let mut reused = direct(18);
            reused["id"] = Value::from("H9");
            *fake.shared.pending.lock().unwrap() = vec![reused];
        }
        if round < 3 {
            release.add_permits(1);
        }
    }
    assert!(finished(&fake.calls_to("/agente/concluir"), "falha").is_empty(), "a primeira falha do pedido novo não o conclui");
    assert!(s.notices.try_recv().is_err());
    s.stop(dispatcher).await;
}

#[tokio::test]
async fn zap_request_a_restart_left_uncertain_is_told_to_the_owner_once() {
    let fake = FakeZap::start(Vec::new()).await;
    // O incerto antigo já estava lá antes do iniciar desta vida; a falha não é incerto.
    let failed = serde_json::json!({"origem": "Pedido", "identidade": "19", "destino": OTHER, "descricao": "pedido que falhou", "erro": "erro fictício", "em": 1_796_656_619, "estado": "falha"});
    *fake.shared.occurrences.lock().unwrap() = vec![restart_uncertain(5, "pedido antigo"), failed];
    *fake.shared.occurrences_after_start.lock().unwrap() = vec![restart_uncertain(18, "pedido que ficou no meio")];
    let (pause, _waited, release) = gated_pause();
    release.add_permits(1000);
    let mut s = setup(on(), RoundStatus::Done, pause);
    s.connect(&fake).await;
    let dispatcher = s.run();

    let notice = tokio::time::timeout(CEILING, s.notices.recv()).await.expect("aviso ao dono").unwrap();
    assert!(notice.contains(OTHER) && notice.contains("pedido que ficou no meio"), "{notice}");

    // Cada reconexão faz outro iniciar e outra leitura, e a leitura seguinte só começa depois de a anterior avisar.
    for reads in [3, 4] {
        fake.shared.sse.lock().unwrap().take();
        fake.wait_until("outra leitura do estado", |calls| calls.iter().filter(|c| c.path == "/automacao").count() >= reads).await;
    }
    assert!(s.notices.try_recv().is_err(), "o mesmo incerto não é avisado de novo");
    s.stop(dispatcher).await;
}

#[tokio::test]
async fn zap_assistant_off_answers_with_the_key_of_the_request_and_finishes_it() {
    let fake = FakeZap::start(vec![direct(18)]).await;
    // O primeiro envio cai: o seguinte repete a mesma chave, e o zap não manda duas vezes.
    fake.shared.failing_sends.store(1, Ordering::SeqCst);
    let (pause, _waited, release) = gated_pause();
    release.add_permits(1000);
    let mut s = setup(Settings { enabled: false, beta: true, ..Settings::default() }, RoundStatus::Done, pause);
    s.connect(&fake).await;
    let dispatcher = s.run();

    fake.wait_until("a conclusão", |calls| finished(calls, "concluida").contains(&18)).await;
    let sends = fake.calls_to("/agente/enviar");
    assert_eq!(sends.len(), 2, "{sends:?}");
    for send in &sends {
        assert_eq!(send.body["chave"], "hangar-off-18-H1", "o seq sozinho volta num pedido novo");
        assert_eq!(send.body["para"], OTHER);
        assert!(!send.body["texto"].as_str().unwrap().is_empty());
    }
    assert!(s.rounds.try_recv().is_err(), "desligado não roda rodada");
    s.stop(dispatcher).await;
}

#[tokio::test]
async fn zap_round_marks_the_owner_the_group_and_the_kind_and_caps_long_text() {
    let mut long = direct(18);
    long["texto"] = Value::from("é".repeat(TEXT_MAX + 1000));
    let group = fixture("agente-pendentes-grupo.json");
    let mut audio = direct(23);
    audio["tipo"] = Value::from("audio");
    audio["texto"] = Value::from("");
    let fake = FakeZap::start(vec![long, group[0].clone(), group[1].clone(), audio]).await;
    let (pause, _waited, release) = gated_pause();
    release.add_permits(1000);
    let mut s = setup(on(), RoundStatus::Done, pause);
    s.connect(&fake).await;
    let dispatcher = s.run();

    let mut messages = Vec::new();
    while messages.len() < 4 {
        messages.extend(s.next_round().await);
    }
    messages.sort_by_key(|m| m.seq);
    let owners: Vec<(i64, &str, bool, bool, Option<&str>)> =
        messages.iter().map(|m| (m.seq, m.contact.as_str(), m.owner, m.group, m.kind.as_deref())).collect();
    // A menção do dono no grupo é do dono, mas pública: a marca de grupo vai junto.
    assert_eq!(owners, [(18, OTHER, false, false, None), (21, OWNER, true, true, None), (22, OWNER, true, false, None),
        (23, OTHER, false, false, Some("audio"))]);
    let text = &messages[0].text;
    assert_eq!(text.chars().count(), TEXT_MAX);
    assert!(text.ends_with("[\u{2026}]") && text.starts_with("éé"), "cortado em limite de caractere");
    s.stop(dispatcher).await;
}

/// O zap ainda subindo não responde ao primeiro estado da fila: a leitura se repete antes do ouvinte, e o incerto que
/// já estava lá não vira aviso de novo.
#[tokio::test]
async fn zap_uncertain_already_there_is_not_told_when_the_first_state_read_fails() {
    let fake = FakeZap::start(Vec::new()).await;
    fake.shared.failing_states.store(1, Ordering::SeqCst);
    *fake.shared.occurrences.lock().unwrap() = vec![restart_uncertain(5, "pedido antigo")];
    let (pause, _waited, release) = gated_pause();
    release.add_permits(1000);
    let mut s = setup(on(), RoundStatus::Done, pause);
    s.connect(&fake).await;
    let dispatcher = s.run();

    // A que falhou, a que deu certo antes de iniciar e a do aviso depois do iniciar; a da reconexão só começa depois
    // de a anterior avisar.
    fake.wait_until("a leitura depois do iniciar", |calls| calls.iter().filter(|c| c.path == "/automacao").count() >= 3).await;
    fake.shared.sse.lock().unwrap().take();
    fake.wait_until("a leitura da reconexão", |calls| calls.iter().filter(|c| c.path == "/automacao").count() >= 4).await;
    assert!(s.notices.try_recv().is_err(), "o incerto antigo não é avisado de novo");
    s.stop(dispatcher).await;
}

/// A rodada terminou sem responder e o assumir falhou no zap (não por 409): o pedido volta e outra rodada o conclui.
#[tokio::test]
async fn zap_done_round_whose_claim_fails_delivers_the_request_again() {
    let fake = FakeZap::start(vec![direct(18)]).await;
    // As três tentativas do primeiro assumir caem.
    fake.shared.failing_claims.store(3, Ordering::SeqCst);
    let (pause, mut waited, release) = gated_pause();
    release.add_permits(1000);
    let mut s = setup(on(), RoundStatus::Done, pause);
    s.connect(&fake).await;
    let dispatcher = s.run();

    assert_eq!(s.next_round().await.iter().map(|m| m.seq).collect::<Vec<_>>(), [18]);
    let mut waits = Vec::new();
    while !waits.contains(&INBOX_RETRY) {
        waits.push(tokio::time::timeout(CEILING, waited.recv()).await.expect("espera da nova entrega").unwrap());
    }
    assert_eq!(s.next_round().await.iter().map(|m| m.seq).collect::<Vec<_>>(), [18], "entregue de novo");
    fake.wait_until("a conclusão", |calls| finished(calls, "concluida").contains(&18)).await;
    s.stop(dispatcher).await;
}

/// A rodada respondeu o pedido e falhou depois: ele conta como atendido, sem nova tentativa nem aviso.
#[tokio::test]
async fn zap_round_that_failed_after_answering_settles_the_request() {
    let fake = FakeZap::start(vec![direct(18)]).await;
    let (pause, mut waited, release) = gated_pause();
    release.add_permits(1000);
    let mut s = setup_with(on(), RoundStatus::Failed, pause, |host, bridge| host.answers = Some(bridge.clone()));
    s.connect(&fake).await;
    let dispatcher = s.run();

    assert_eq!(s.next_round().await.iter().map(|m| m.seq).collect::<Vec<_>>(), [18]);
    settled(&s.bridge).await;
    assert!(waited.try_recv().is_err(), "sem nova tentativa");
    assert!(s.notices.try_recv().is_err(), "sem aviso de falha");
    assert!(finished(&fake.calls_to("/agente/concluir"), "falha").is_empty());
    s.stop(dispatcher).await;
}

/// A rodada interrompida (o Assistente desligado no meio) entrega o pedido de novo sem contar falha: nem a terceira
/// conclui com falha.
#[tokio::test]
async fn zap_stopped_round_delivers_again_without_counting_a_failure() {
    let fake = FakeZap::start(vec![direct(18)]).await;
    let (pause, mut waited, release) = gated_pause();
    release.add_permits(1000);
    let mut s = setup_with(on(), RoundStatus::Failed, pause, |host, _| host.stopped = true);
    s.connect(&fake).await;
    let dispatcher = s.run();

    for round in 1..=ROUND_FAILURES_MAX + 1 {
        assert_eq!(s.next_round().await.iter().map(|m| m.seq).collect::<Vec<_>>(), [18], "rodada {round}");
        let wait = tokio::time::timeout(CEILING, waited.recv()).await.unwrap_or_else(|_| panic!("rodada {round} sem nova entrega"));
        assert_eq!(wait, Some(INBOX_RETRY), "rodada {round}: entrega de novo sem a espera da falha");
    }
    assert!(finished(&fake.calls_to("/agente/concluir"), "falha").is_empty(), "interrompida não é falha");
    assert!(s.notices.try_recv().is_err());
    s.stop(dispatcher).await;
}

/// Com o 18 (H1) na rodada em curso, o zap dá o 18 a um pedido novo (H9): o fim da rodada do H1 não conclui o H9, que
/// volta e tem a rodada dele.
#[tokio::test]
async fn zap_new_request_on_a_seq_in_the_round_gets_its_own_round() {
    let fake = FakeZap::start(vec![direct(18)]).await;
    let (pause, mut waited, release) = gated_pause();
    let gate = Arc::new(Semaphore::new(0));
    let round_gate = gate.clone();
    let mut s = setup_with(on(), RoundStatus::Done, pause, move |host, _| host.gate = Some(round_gate));
    s.connect(&fake).await;
    let dispatcher = s.run();

    assert_eq!(ids(&s.next_round().await), [(18, "H1".to_owned())]);
    assert!(s.bridge.in_use(), "pedido na rodada segura a atualização do zap");
    let mut reused = direct(18);
    reused["id"] = Value::from("H9");
    *fake.shared.pending.lock().unwrap() = vec![reused];
    fake.shared.sse.lock().unwrap().as_ref().expect("eventos abertos").send(Bytes::from_static(b"event: mensagem\ndata: {}\n\n")).unwrap();
    let wait = tokio::time::timeout(CEILING, waited.recv()).await.expect("o pedido novo volta depois");
    assert_eq!(wait, Some(INBOX_RETRY));
    gate.add_permits(1000);
    release.add_permits(1000);

    assert_eq!(ids(&s.next_round().await), [(18, "H9".to_owned())], "o pedido novo tem a rodada dele");
    fake.wait_until("a conclusão do pedido novo", |calls| finished(calls, "concluida").contains(&18)).await;
    assert_eq!(fake.calls_to("/agente/assumir").iter().filter(|c| c.body["seq"] == 18).count(), 1, "o fim do H1 não assumiu o H9");
    s.stop(dispatcher).await;
}

/// O zap caiu no concluir do fim da rodada: o pedido assumido não fica preso, o próximo iniciar repete o concluir, e até
/// lá ele segura a atualização do zap.
#[tokio::test]
async fn zap_finish_that_found_the_zap_down_is_repeated_on_the_next_start() {
    let fake = FakeZap::start(vec![direct(18)]).await;
    // As três tentativas do concluir caem.
    fake.shared.failing_finishes.store(3, Ordering::SeqCst);
    let (pause, _waited, release) = gated_pause();
    release.add_permits(1000);
    let mut s = setup(on(), RoundStatus::Done, pause);
    s.connect(&fake).await;
    // A leitura da subida e a do primeiro iniciar: o concluir guardado só pode sair no iniciar seguinte.
    fake.wait_until("a leitura do primeiro iniciar", |calls| calls.iter().filter(|c| c.path == "/automacao").count() >= 2).await;
    let dispatcher = s.run();

    assert_eq!(s.next_round().await.iter().map(|m| m.seq).collect::<Vec<_>>(), [18]);
    let finishes = |calls: &[Call]| calls.iter().filter(|c| c.path == "/agente/concluir").count();
    fake.wait_until("as três tentativas do concluir", |calls| finishes(calls) >= 3).await;
    until("o concluir guardado segurar a atualização", || s.bridge.in_use()).await;
    fake.shared.sse.lock().unwrap().take();
    fake.wait_until("o concluir repetido no iniciar", |calls| finishes(calls) == 4).await;
    settled(&s.bridge).await;
    let last = fake.calls_to("/agente/concluir").pop().unwrap();
    assert_eq!((last.body["seq"].as_i64(), last.body["estado"].as_str()), (Some(18), Some("concluida")));
    s.stop(dispatcher).await;
}

fn ids(messages: &[AgentMessage]) -> Vec<(i64, String)> {
    messages.iter().map(|m| (m.seq, m.id.clone())).collect()
}

/// Espera `done` valer.
async fn until(what: &str, done: impl Fn() -> bool) {
    let wait = async {
        while !done() {
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(CEILING, wait).await.unwrap_or_else(|_| panic!("esperando {what}"));
}

/// Espera a ponte ficar sem pedido à espera de desfecho.
async fn settled(bridge: &ZapBridge) {
    let wait = async {
        while bridge.in_use() {
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(CEILING, wait).await.expect("pedido ainda à espera de desfecho");
}


fn other_message(seq: i64, id: &str) -> AgentMessage {
    AgentMessage { seq, id: id.into(), contact: OTHER.into(), text: "Hermes, resuma o dia.".into(), owner: false, group: false, kind: None, watch: None }
}

/// O pedido direto do dono (`agente-pendentes-grupo.json`, seq 22) com outro `seq`, `id` e texto.
fn owner_direct(seq: i64, id: &str, text: &str) -> Value {
    let mut entry = fixture("agente-pendentes-grupo.json")[1].clone();
    entry["seq"] = Value::from(seq);
    entry["id"] = Value::from(id);
    entry["texto"] = Value::from(text);
    entry
}

/// Espera o pedido chegar à ponte.
async fn delivered(bridge: &ZapBridge, seq: i64, id: &str) {
    let wait = async {
        while bridge.request(seq, id).is_none() {
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(CEILING, wait).await.expect("pedido entregue a tempo");
}

/// Espera a ponte ligar ao zap.
async fn live(bridge: &ZapBridge) {
    let wait = async {
        while !bridge.is_live() {
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(CEILING, wait).await.expect("zap ligado a tempo");
}

/// O cartão pelo código: guarda cada decisão e responde com o id do cartão.
struct FakeDesk {
    cards: HashMap<String, String>,
    decided: Mutex<Vec<(String, Decision)>>,
}

impl ApprovalDesk for FakeDesk {
    fn open_card<'a>(&'a self, code: &'a str) -> HostFuture<'a, Option<String>> {
        Box::pin(async move { self.cards.get(code).cloned() })
    }

    fn decide<'a>(&'a self, card: &'a str, decision: Decision) -> HostFuture<'a, String> {
        Box::pin(async move {
            self.decided.lock().unwrap().push((card.to_owned(), decision));
            format!("decidido {card}")
        })
    }
}

/// Só "1 <código>" ou "2 <código>" do dono, na conversa direta dele, decide sem rodada. A mesma resposta de quem não é o
/// dono, a do dono num grupo, o "1" sem código e o código que nenhum cartão aberto tem vão para a rodada.
#[tokio::test]
async fn zap_owner_code_reply_in_the_direct_chat_decides_the_card_without_a_round() {
    let mut other = direct(30);
    other["id"] = Value::from("H30");
    other["texto"] = Value::from("1 A2");
    let mut group = fixture("agente-pendentes-grupo.json")[0].clone();
    group["seq"] = Value::from(31);
    group["id"] = Value::from("HG31");
    group["texto"] = Value::from("1 A2");
    let pending = vec![owner_direct(22, "HD1", "1 A2"), other, group, owner_direct(32, "HD32", "1"), owner_direct(33, "HD33", "1 C2"),
        owner_direct(34, "HD34", "2 b2")];
    let fake = FakeZap::start(pending).await;
    let (pause, _waited, release) = gated_pause();
    release.add_permits(1000);
    let mut s = setup(on(), RoundStatus::Done, pause);
    let desk = Arc::new(FakeDesk {
        cards: HashMap::from([("A2".to_owned(), "c1".to_owned()), ("B2".to_owned(), "c2".to_owned())]),
        decided: Mutex::default(),
    });
    s.bridge.set_desk(desk.clone());
    s.connect(&fake).await;
    let dispatcher = s.run();

    let to_round = BTreeSet::from([30, 31, 32, 33]);
    let mut seen = BTreeSet::new();
    while !seen.is_superset(&to_round) {
        seen.extend(s.next_round().await.iter().map(|m| m.seq));
    }
    fake.wait_until("as duas decisões concluídas", |calls| finished(calls, "concluida").is_superset(&BTreeSet::from([22, 34]))).await;
    assert_eq!(seen, to_round, "a resposta com código não vira rodada");
    let mut decided = desk.decided.lock().unwrap().clone();
    decided.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(decided, [("c1".to_owned(), Decision::Approve), ("c2".to_owned(), Decision::Dismiss)]);
    let answers: Vec<Call> = fake.calls_to("/agente/enviar").into_iter().filter(|c| c.body["chave"] == "hangar-decide-22-HD1").collect();
    assert_eq!(answers.len(), 1, "{answers:?}");
    assert_eq!((&answers[0].body["para"], &answers[0].body["texto"]), (&Value::from(OWNER), &Value::from("decidido c1")));
    s.stop(dispatcher).await;
}

/// O envio da resposta caiu (503) e saiu na nova tentativa com a mesma chave; o pedido conclui uma vez.
#[tokio::test]
async fn zap_reply_sent_again_after_a_dropped_send_keeps_the_key() {
    let fake = FakeZap::start(vec![direct(18)]).await;
    fake.shared.failing_sends.store(1, Ordering::SeqCst);
    let (pause, _waited, release) = gated_pause();
    release.add_permits(1000);
    let s = setup(on(), RoundStatus::Done, pause);
    s.connect(&fake).await;
    delivered(&s.bridge, 18, "H1").await;

    let sent = s.bridge.reply("r1", &other_message(18, "H1"), "Já te respondo.").await;
    assert!(sent.is_ok(), "{sent:?}");
    let sends = fake.calls_to("/agente/enviar");
    assert_eq!(sends.len(), 2, "{sends:?}");
    assert!(sends.iter().all(|c| c.body["chave"] == "hangar-r1-18-H1" && c.body["para"] == OTHER), "{sends:?}");
    assert_eq!(finished(&fake.calls_to("/agente/concluir"), "concluida"), BTreeSet::from([18]));
    s.bridge.disconnect().await;
}

/// Antes de a resposta sair, a conversa fica lida e com "digitando…" pelo tempo de escrever o texto; só depois da espera ela
/// sai, uma vez.
#[tokio::test]
async fn zap_reply_marks_the_chat_read_and_types_before_sending() {
    let fake = FakeZap::start(vec![direct(18)]).await;
    let (pause, mut waited, release) = gated_pause();
    let s = setup(on(), RoundStatus::Done, pause);
    s.connect(&fake).await;
    delivered(&s.bridge, 18, "H1").await;

    let text = "Já te respondo.";
    let bridge = s.bridge.clone();
    let reply = tokio::spawn(async move { bridge.reply("r1", &other_message(18, "H1"), text).await });
    let wait = tokio::time::timeout(CEILING, waited.recv()).await.expect("espera do digitando").expect("ponte viva");
    assert_eq!(wait, typing_delay(text));
    let chat = format!("/api/conversas/{}", OTHER.replace('@', "%40"));
    let seen: Vec<String> = fake.shared.calls.lock().unwrap().iter()
        .filter(|c| c.path.starts_with("/api/conversas/") || c.path == "/agente/enviar")
        .map(|c| c.path.clone())
        .collect();
    assert_eq!(seen, [format!("{chat}/lida"), format!("{chat}/digitando")], "nada sai antes da espera");
    assert!(fake.calls_to("/agente/assumir").is_empty(), "o pedido só se assume depois da espera");
    assert_eq!(fake.calls_to(&format!("{chat}/digitando"))[0].body, json!({"sim": true}));

    release.add_permits(1000);
    let sent = tokio::time::timeout(CEILING, reply).await.expect("resposta a tempo").expect("tarefa da resposta");
    assert!(sent.is_ok(), "{sent:?}");
    let sends = fake.calls_to("/agente/enviar");
    assert_eq!(sends.len(), 1, "{sends:?}");
    assert_eq!((&sends[0].body["para"], &sends[0].body["texto"]), (&Value::from(OTHER), &Value::from(text)));
    s.bridge.disconnect().await;
}

/// O zap que não responde à lida nem ao "digitando…" não segura a resposta: cada ação desiste no prazo curto dela, e não
/// no do envio, e a resposta sai depois da espera de escrever.
#[tokio::test(start_paused = true)]
async fn zap_reply_goes_out_when_the_read_and_the_typing_do_not_answer() {
    let fake = FakeZap::start(vec![direct(18)]).await;
    fake.shared.silent_chats.store(true, Ordering::SeqCst);
    let (pause, mut waited, release) = gated_pause();
    let s = setup(on(), RoundStatus::Done, pause);
    s.connect(&fake).await;
    delivered(&s.bridge, 18, "H1").await;

    let text = "Já te respondo.";
    let bridge = s.bridge.clone();
    let asked = tokio::time::Instant::now();
    let reply = tokio::spawn(async move { bridge.reply("r1", &other_message(18, "H1"), text).await });
    let wait = tokio::time::timeout(CEILING, waited.recv()).await.expect("a espera do digitando, antes do prazo do envio").expect("ponte viva");
    assert_eq!(wait, typing_delay(text));
    assert!(asked.elapsed() >= 2 * AROUND_REPLY_TIMEOUT, "a lida e o digitando esperaram o prazo deles: {:?}", asked.elapsed());
    let chat = format!("/api/conversas/{}", OTHER.replace('@', "%40"));
    assert_eq!((fake.calls_to(&format!("{chat}/lida")).len(), fake.calls_to(&format!("{chat}/digitando")).len()), (1, 1));

    release.add_permits(1000);
    let sent = tokio::time::timeout(CEILING, reply).await.expect("resposta a tempo").expect("tarefa da resposta");
    assert!(sent.is_ok(), "{sent:?}");
    assert_eq!(fake.calls_to("/agente/enviar").len(), 1);
    s.bridge.disconnect().await;
}

/// O zap respondeu 502 ao envio, que ele dá também quando a mensagem pode ter saído: ela não sai de novo (nem com outra
/// chave), o pedido conclui como incerto e o dono é avisado para conferir na conversa.
#[tokio::test]
async fn zap_reply_with_a_502_may_have_left_is_not_sent_again_and_tells_the_owner_to_check() {
    let fake = FakeZap::start(vec![direct(18)]).await;
    fake.shared.uncertain_sends.store(1, Ordering::SeqCst);
    let (pause, _waited, release) = gated_pause();
    release.add_permits(1000);
    let mut s = setup(on(), RoundStatus::Done, pause);
    s.connect(&fake).await;
    delivered(&s.bridge, 18, "H1").await;

    let sent = s.bridge.reply("r1", &other_message(18, "H1"), "Já te respondo.").await;
    assert!(matches!(sent, Err(ReplyFailure::Uncertain(_))), "o 502 não prova que nada saiu: {sent:?}");
    assert_eq!(fake.calls_to("/agente/enviar").len(), 1, "o que pode ter saído não sai de novo");
    let finishes = fake.calls_to("/agente/concluir");
    assert_eq!(finished(&finishes, "incerto"), BTreeSet::from([18]));
    assert!(finished(&finishes, "falha").is_empty(), "{finishes:?}");
    let notice = tokio::time::timeout(CEILING, s.notices.recv()).await.expect("aviso ao dono").unwrap();
    assert!(notice.contains(OTHER) && notice.contains("pode ter saído") && notice.contains("confira na conversa"), "{notice}");
    s.bridge.disconnect().await;
}

/// O zap respondeu 400 ao envio: o WhatsApp recusou e nada saiu. A resposta não sai de novo (o zap já gravou a chave como
/// falha), o pedido conclui com falha, não incerto, e o aviso ao dono diz que ela não saiu.
#[tokio::test]
async fn zap_reply_refused_with_a_400_finishes_as_failed_and_tells_the_owner_it_did_not_leave() {
    let fake = FakeZap::start(vec![direct(18)]).await;
    fake.shared.rejected_sends.store(1, Ordering::SeqCst);
    let (pause, _waited, release) = gated_pause();
    release.add_permits(1000);
    let mut s = setup(on(), RoundStatus::Done, pause);
    s.connect(&fake).await;
    delivered(&s.bridge, 18, "H1").await;

    let sent = s.bridge.reply("r1", &other_message(18, "H1"), "Já te respondo.").await;
    assert!(matches!(sent, Err(ReplyFailure::Refused(_))), "o 400 diz que nada saiu: {sent:?}");
    assert_eq!(fake.calls_to("/agente/enviar").len(), 1, "a recusa não sai de novo com a mesma chave");
    let finishes = fake.calls_to("/agente/concluir");
    assert_eq!(finished(&finishes, "falha"), BTreeSet::from([18]));
    assert!(finished(&finishes, "incerto").is_empty(), "{finishes:?}");
    let notice = tokio::time::timeout(CEILING, s.notices.recv()).await.expect("aviso ao dono").unwrap();
    assert!(notice.contains(OTHER) && notice.contains("não saiu") && !notice.contains("pode ter saído"), "{notice}");
    s.bridge.disconnect().await;
}

/// A resposta que não saiu depois do "digitando…" o desliga: a conversa não fica com ele ligado.
#[tokio::test]
async fn zap_reply_that_does_not_leave_turns_the_typing_off() {
    let fake = FakeZap::start(vec![direct(18)]).await;
    fake.shared.rejected_sends.store(1, Ordering::SeqCst);
    let (pause, _waited, release) = gated_pause();
    release.add_permits(1000);
    let s = setup(on(), RoundStatus::Done, pause);
    s.connect(&fake).await;
    delivered(&s.bridge, 18, "H1").await;

    let sent = s.bridge.reply("r1", &other_message(18, "H1"), "Já te respondo.").await;
    assert!(sent.is_err(), "{sent:?}");
    let typing = format!("/api/conversas/{}/digitando", OTHER.replace('@', "%40"));
    let bodies: Vec<Value> = fake.calls_to(&typing).into_iter().map(|c| c.body).collect();
    assert_eq!(bodies, [json!({"sim": true}), json!({"sim": false})], "liga antes do envio e desliga depois da falha");
    s.bridge.disconnect().await;
}

/// O pedido que o próprio Hangar concluiu como incerto (a resposta com 502) aparece no `/automacao` igual ao que o
/// reinício deixou: o aviso da resposta já disse ao dono para conferir, e a reconexão não avisa de novo com a causa errada.
#[tokio::test]
async fn zap_request_the_hangar_finished_as_uncertain_is_not_told_again_on_reconnect() {
    let fake = FakeZap::start(vec![direct(18)]).await;
    fake.shared.uncertain_sends.store(1, Ordering::SeqCst);
    let (pause, _waited, release) = gated_pause();
    release.add_permits(1000);
    let mut s = setup(on(), RoundStatus::Done, pause);
    s.connect(&fake).await;
    delivered(&s.bridge, 18, "H1").await;
    // A leitura da subida e a do primeiro iniciar: a próxima é a da reconexão.
    fake.wait_until("a leitura do primeiro iniciar", |calls| calls.iter().filter(|c| c.path == "/automacao").count() >= 2).await;

    let sent = s.bridge.reply("r1", &other_message(18, "H1"), "Já te respondo.").await;
    assert!(matches!(sent, Err(ReplyFailure::Uncertain(_))), "{sent:?}");
    let notice = tokio::time::timeout(CEILING, s.notices.recv()).await.expect("aviso da resposta").unwrap();
    assert!(notice.contains("pode ter saído"), "{notice}");
    assert_eq!(fake.shared.occurrences.lock().unwrap().len(), 1, "o zap mostra o incerto do concluir");

    // A leitura seguinte só começa depois de a anterior avisar.
    for reads in [3, 4] {
        fake.shared.sse.lock().unwrap().take();
        fake.wait_until("outra leitura do estado", |calls| calls.iter().filter(|c| c.path == "/automacao").count() >= reads).await;
    }
    assert!(s.notices.try_recv().is_err(), "o incerto que o Hangar fechou não vira aviso de reinício");
    s.bridge.disconnect().await;
}

/// O servidor com as rotas e o `/mcp/assistant/`, numa pasta temporária.
async fn served_state() -> (tempfile::TempDir, Arc<AppState>, SocketAddr, JoinHandle<()>) {
    let dir = crate::physical_tempdir();
    let root = dir.path().to_path_buf();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let mut cfg = crate::fake::config("127.0.0.1");
    cfg.listen = addr;
    let mut state = AppState::new(cfg);
    state.hangar_dir = root.clone();
    state.accounts = crate::dictation_timing::isolated_accounts(&root);
    state.integrations = Arc::new(hangar_server::integrations::IntegrationsService::with_key_store(
        &root,
        Arc::new(hangar_integrations::MemoryKeyStore::new()),
    ));
    // O WhatsApp pessoal da cena, não o da pasta de quem roda o teste.
    assert!(state.whatsapp.set(hangar_whatsapp::WhatsApp::new(&root)).is_ok());
    let state = Arc::new(state);
    let app = hangar_server::routes::router(state.clone()).into_make_service_with_connect_info::<SocketAddr>();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (dir, state, addr, server)
}

/// Um cliente MCP da rodada, com o token dela no `Authorization`.
struct RoundMcp {
    addr: SocketAddr,
    token: String,
    session: Option<String>,
    next: u64,
}

impl RoundMcp {
    fn post(&self, body: &Value) -> reqwest::RequestBuilder {
        let mut req = crate::fake::client().post(format!("http://{}/mcp/assistant/", self.addr)).bearer_auth(&self.token)
            .header("accept", "application/json, text/event-stream").header("content-type", "application/json")
            .header("mcp-protocol-version", "2025-06-18");
        if let Some(session) = &self.session {
            req = req.header("mcp-session-id", session);
        }
        req.body(body.to_string())
    }

    async fn open(addr: SocketAddr, token: &str) -> Self {
        let mut round = Self { addr, token: token.to_owned(), session: None, next: 0 };
        let initialize = json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": "2025-06-18",
            "capabilities": {}, "clientInfo": {"name": "assistant-round", "version": "0"}}});
        let init = round.post(&initialize).send().await.unwrap();
        assert_eq!(init.status(), 200, "a rodada aberta conecta");
        round.session = init.headers().get("mcp-session-id").map(|v| v.to_str().unwrap().to_owned());
        let ready = round.post(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).send().await.unwrap();
        assert_eq!(ready.status(), 202);
        round
    }

    async fn request(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        let body = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let text = self.post(&body).send().await.unwrap().text().await.unwrap();
        let answer = text.lines().filter_map(|l| l.strip_prefix("data:"))
            .filter_map(|d| serde_json::from_str::<Value>(d.trim()).ok())
            .chain(serde_json::from_str::<Value>(&text).ok())
            .find(|m| m["id"] == id)
            .unwrap_or_else(|| panic!("sem resposta de {method}: {text}"));
        answer["result"].clone()
    }

    async fn call(&mut self, tool: &str, arguments: Value) -> Value {
        self.request("tools/call", json!({"name": tool, "arguments": arguments})).await
    }

    async fn tools(&mut self) -> Vec<String> {
        let listed = self.request("tools/list", json!({})).await;
        listed["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_owned()).collect()
    }
}

/// D6: a resposta a quem não é o dono sai direto enquanto a rodada não leu dado do dono; depois de ler o diário dele, vira
/// cartão, nada sai para a pessoa e o dono recebe pelo número de agente o pedido de decisão com o código do cartão.
#[tokio::test(flavor = "multi_thread")]
async fn zap_reply_to_someone_else_after_reading_owner_data_becomes_a_card_that_asks_the_owner() {
    let mut second = direct(19);
    second["id"] = Value::from("H19");
    let fake = FakeZap::start(vec![direct(18), second]).await;
    let (pause, _waited, release) = gated_pause();
    release.add_permits(1000);
    let s = setup(on(), RoundStatus::Done, pause);
    s.connect(&fake).await;
    delivered(&s.bridge, 18, "H1").await;
    delivered(&s.bridge, 19, "H19").await;
    let (_dir, state, addr, server) = served_state().await;
    state.assistant.set_zap(&s.bridge);
    let token = state.assistant.begin_round("rz", RoundTrigger::Manual);
    state.assistant.attach_whatsapp("rz", vec![other_message(18, "H1"), other_message(19, "H19")]);
    let mut round = RoundMcp::open(addr, &token).await;
    assert!(round.tools().await.iter().any(|t| t == "zap_reply"), "com o zap ligado a rodada responde por ele");

    let sent = round.call("zap_reply", json!({"seq": 18, "text": "Oi, já vejo."})).await;
    assert_eq!(sent["structuredContent"]["sent"], true, "{sent}");
    assert_eq!(fake.calls_to("/agente/enviar").iter().filter(|c| c.body["chave"] == "hangar-rz-18-H1").count(), 1);

    round.call("assistant_journal_search", json!({})).await;
    let carded = round.call("zap_reply", json!({"seq": 19, "text": "Sua reunião é às 15h."})).await;
    let card = carded["structuredContent"]["card_id"].as_str().unwrap_or_else(|| panic!("virou cartão: {carded}")).to_owned();
    let ask_key = format!("hangar-ask-{card}");
    fake.wait_until("o pedido de decisão ao dono", |calls| calls.iter().any(|c| c.path == "/agente/enviar" && c.body["chave"] == ask_key.as_str())).await;
    let sends = fake.calls_to("/agente/enviar");
    let ask = sends.iter().find(|c| c.body["chave"] == ask_key.as_str()).unwrap();
    let text = ask.body["texto"].as_str().unwrap();
    assert_eq!(ask.body["para"], OWNER);
    assert!(text.contains("Sua reunião é às 15h.") && text.contains("1 A2") && text.contains("2 A2"), "{text}");
    assert!(!sends.iter().any(|c| c.body["para"] == OTHER && c.body["texto"] == "Sua reunião é às 15h."), "nada sai sem o dono aprovar");
    assert!(state.assistant.end_round("rz").is_some());
    server.abort();
    s.bridge.disconnect().await;
}

/// Mensagem de quem não é o dono não faz o telefone do dono tocar: na rodada dela, o `zap_call_owner` e a pendência urgente
/// são recusados; na rodada só do dono, os dois passam dessa trava.
#[tokio::test(flavor = "multi_thread")]
async fn zap_third_party_round_cannot_ring_the_owner_nor_mark_a_pending_urgent() {
    let fake = FakeZap::start(Vec::new()).await;
    let (pause, _waited, release) = gated_pause();
    release.add_permits(1000);
    let s = setup(on(), RoundStatus::Done, pause);
    s.connect(&fake).await;
    live(&s.bridge).await;
    let (_dir, state, addr, server) = served_state().await;
    state.assistant.set_zap(&s.bridge);
    let urgent = json!({"key": "hangar:servidor", "kind": "hangar", "source": "hangar", "title": "Servidor fora do ar",
        "why": "parou há 10 min", "at": "2026-12-15T12:00:00Z", "urgent": true});
    let owner = AgentMessage { owner: true, contact: OWNER.into(), ..other_message(22, "HD1") };

    for (round_id, message, refused) in [("rt", other_message(18, "H1"), true), ("rd", owner, false)] {
        let token = state.assistant.begin_round(round_id, RoundTrigger::Manual);
        state.assistant.attach_whatsapp(round_id, vec![message]);
        let mut round = RoundMcp::open(addr, &token).await;
        let tracked = round.call("assistant_pending_track", urgent.clone()).await;
        let call = round.call("zap_call_owner", json!({"pending_id": "nao-existe", "reason": "o servidor caiu"})).await;
        if refused {
            assert!(tracked.to_string().contains("assistant_pending_urgent_third_party"), "{tracked}");
            assert!(call.to_string().contains("zap_call_owner_third_party"), "{call}");
        } else {
            assert_ne!(tracked["isError"], true, "a rodada do dono marca urgente: {tracked}");
            assert!(!call.to_string().contains("zap_call_owner_third_party"), "{call}");
        }
        assert!(state.assistant.end_round(round_id).is_some());
    }
    server.abort();
    s.bridge.disconnect().await;
}

/// O aviso da rodada (`assistant_post` com `notify`) vai ao dono pelo número de agente só com a opção ligada, com a chave
/// da mensagem.
#[tokio::test(flavor = "multi_thread")]
async fn zap_post_with_notify_goes_to_the_owner_only_with_the_option_on() {
    let fake = FakeZap::start(Vec::new()).await;
    let (pause, _waited, release) = gated_pause();
    release.add_permits(1000);
    let s = setup(on(), RoundStatus::Done, pause);
    s.connect(&fake).await;
    live(&s.bridge).await;
    let (_dir, state, _addr, server) = served_state().await;
    state.assistant.set_zap(&s.bridge);

    forward_post(&state, "m1", "PR aprovado").await.unwrap();
    assert!(fake.calls_to("/agente/enviar").is_empty(), "a opção começa desligada");
    let now = DateTime::parse_from_rfc3339("2026-12-15T09:00:00-03:00").unwrap().with_timezone(&Utc);
    state.assistant.store(&state.hangar_dir).unwrap().save_settings(Settings { whatsapp_notify: true, ..on() }, now).unwrap();
    forward_post(&state, "m2", "PR aprovado").await.unwrap();
    let sends = fake.calls_to("/agente/enviar");
    assert_eq!(sends.len(), 1, "{sends:?}");
    assert_eq!((&sends[0].body["chave"], &sends[0].body["para"], &sends[0].body["texto"]),
        (&Value::from("hangar-post-m2"), &Value::from(OWNER), &Value::from("PR aprovado")));
    server.abort();
    s.bridge.disconnect().await;
}

/// O primeiro assumir chegou ao zap e a resposta se perdeu (503): o 409 da nova tentativa é o mesmo gateway que já o tem, e
/// a resposta sai e conclui uma vez.
#[tokio::test]
async fn zap_claim_whose_answer_was_lost_counts_as_claimed_on_the_retry() {
    let fake = FakeZap::start(vec![direct(18)]).await;
    fake.shared.lost_claims.store(1, Ordering::SeqCst);
    let (pause, _waited, release) = gated_pause();
    release.add_permits(1000);
    let s = setup(on(), RoundStatus::Done, pause);
    s.connect(&fake).await;
    delivered(&s.bridge, 18, "H1").await;

    let sent = s.bridge.reply("r1", &other_message(18, "H1"), "Já te respondo.").await;
    assert!(sent.is_ok(), "{sent:?}");
    assert_eq!(fake.calls_to("/agente/assumir").len(), 2, "uma nova tentativa");
    assert_eq!(fake.calls_to("/agente/enviar").len(), 1);
    assert_eq!(finished(&fake.calls_to("/agente/concluir"), "concluida"), BTreeSet::from([18]));
    s.bridge.disconnect().await;
}

/// Os pedidos de decisão no lugar do banco, com o horário de silêncio das 22:00 às 07:00 no relógio do teste.
struct FakeAsks {
    clock: Arc<Mutex<DateTime<Utc>>>,
    open: Mutex<Vec<PendingAsk>>,
    asked: Mutex<Vec<String>>,
    marked: Notify,
}

impl OwnerAsks for FakeAsks {
    fn quiet(&self) -> HostFuture<'_, bool> {
        let hour = chrono::Timelike::hour(&*self.clock.lock().unwrap());
        Box::pin(async move { !(7..22).contains(&hour) })
    }

    fn unasked(&self) -> HostFuture<'_, Vec<PendingAsk>> {
        let asked = self.asked.lock().unwrap().clone();
        let open: Vec<PendingAsk> = self.open.lock().unwrap().iter().filter(|ask| !asked.contains(&ask.card)).cloned().collect();
        Box::pin(async move { open })
    }

    fn mark_asked<'a>(&'a self, card: &'a str) -> HostFuture<'a, ()> {
        self.asked.lock().unwrap().push(card.to_owned());
        self.marked.notify_waiters();
        Box::pin(async {})
    }
}

impl FakeAsks {
    async fn wait_asked(&self, cards: &[&str]) {
        let wait = async {
            loop {
                let marked = self.marked.notified();
                tokio::pin!(marked);
                marked.as_mut().enable();
                if *self.asked.lock().unwrap() == cards {
                    return;
                }
                marked.await;
            }
        };
        tokio::time::timeout(CEILING, wait).await.unwrap_or_else(|_| panic!("avisados {:?}", self.asked.lock().unwrap()));
    }
}

fn ask(card: &str, code: &str) -> PendingAsk {
    PendingAsk { card: card.into(), code: code.into(), preview: format!("Responder ao pedido do cartão {card}") }
}

/// A espera do teste que anda o relógio do teste: cada pedido de espera é contado, soma no relógio e só solta com `release`.
fn clock_pause(clock: Arc<Mutex<DateTime<Utc>>>) -> (Pause, mpsc::UnboundedReceiver<Duration>, Arc<Semaphore>) {
    let (waits, waited) = mpsc::unbounded_channel();
    let release = Arc::new(Semaphore::new(0));
    let gate = release.clone();
    let pause: Pause = Arc::new(move |wait| {
        let (waits, gate, clock) = (waits.clone(), gate.clone(), clock.clone());
        Box::pin(async move {
            let _ = waits.send(wait);
            gate.acquire().await.expect("teste vivo").forget();
            *clock.lock().unwrap() += chrono::Duration::from_std(wait).unwrap();
        })
    });
    (pause, waited, release)
}

/// No horário de silêncio o pedido de decisão espera e sai quando ele acaba, só para o cartão que continua aberto; a ligação
/// seguinte ao zap (a subida do servidor) manda o que ainda não foi avisado, e o avisado não sai de novo.
#[tokio::test]
async fn zap_approval_ask_waits_for_the_quiet_hours_and_survives_a_reconnect() {
    let fake = FakeZap::start(Vec::new()).await;
    let clock = Arc::new(Mutex::new(DateTime::parse_from_rfc3339("2026-12-15T06:58:00Z").unwrap().with_timezone(&Utc)));
    let asks = Arc::new(FakeAsks { clock: clock.clone(), open: Mutex::new(vec![ask("c1", "A2"), ask("c2", "B2")]), asked: Mutex::default(),
        marked: Notify::new() });
    let (pause, mut waited, release) = clock_pause(clock);
    let s = setup(on(), RoundStatus::Done, pause);
    s.bridge.set_asks(asks.clone());
    s.connect(&fake).await;

    let wait = tokio::time::timeout(CEILING, waited.recv()).await.expect("o silêncio segura o pedido");
    assert_eq!(wait, Some(QUIET_RECHECK));
    assert!(fake.calls_to("/agente/enviar").is_empty(), "nada sai no silêncio");
    // O dono decidiu o c2 pelo app enquanto o silêncio segurava o pedido.
    asks.open.lock().unwrap().retain(|ask| ask.card != "c2");
    release.add_permits(1000);
    asks.wait_asked(&["c1"]).await;
    let sends = fake.calls_to("/agente/enviar");
    assert_eq!(sends.len(), 1, "{sends:?}");
    assert_eq!((&sends[0].body["chave"], &sends[0].body["para"]), (&Value::from("hangar-ask-c1"), &Value::from(OWNER)));
    assert!(sends[0].body["texto"].as_str().unwrap().contains("1 A2"), "{sends:?}");

    s.bridge.disconnect().await;
    asks.open.lock().unwrap().push(ask("c3", "C2"));
    s.connect(&fake).await;
    asks.wait_asked(&["c1", "c3"]).await;
    let keys: Vec<Value> = fake.calls_to("/agente/enviar").iter().map(|c| c.body["chave"].clone()).collect();
    assert_eq!(keys, [Value::from("hangar-ask-c1"), Value::from("hangar-ask-c3")], "o avisado não sai de novo");
    s.bridge.disconnect().await;
}

/// O pedido de decisão que o WhatsApp recusou (400) conta como avisado: a mesma chave não sairia de novo, e a próxima
/// ligação ao zap não o tenta outra vez; o dono decide pelo app.
#[tokio::test]
async fn zap_approval_ask_refused_with_a_400_counts_as_asked() {
    let fake = FakeZap::start(Vec::new()).await;
    fake.shared.rejected_sends.store(1, Ordering::SeqCst);
    let clock = Arc::new(Mutex::new(DateTime::parse_from_rfc3339("2026-12-15T12:00:00Z").unwrap().with_timezone(&Utc)));
    let asks = Arc::new(FakeAsks { clock: clock.clone(), open: Mutex::new(vec![ask("c1", "A2")]), asked: Mutex::default(), marked: Notify::new() });
    let (pause, _waited, release) = clock_pause(clock);
    release.add_permits(1000);
    let s = setup(on(), RoundStatus::Done, pause);
    s.bridge.set_asks(asks.clone());
    s.connect(&fake).await;

    asks.wait_asked(&["c1"]).await;
    let keys: Vec<Value> = fake.calls_to("/agente/enviar").iter().map(|c| c.body["chave"].clone()).collect();
    assert_eq!(keys, [Value::from("hangar-ask-c1")], "a recusa saiu uma vez só");
    s.bridge.disconnect().await;
}

/// Motor que, como o `agy` e o `codex exec`, chama o `zap_reply` antes de qualquer linha chegar ao servidor.
struct Replier {
    addr: SocketAddr,
    provider: EngineProvider,
    answer: Mutex<Option<Value>>,
}

impl Executor for Replier {
    fn run<'a>(&'a self, attempt: Attempt<'a>) -> BoxFuture<'a, Result<Output, Failure>> {
        Box::pin(async move {
            assert_eq!(attempt.engine.provider, self.provider);
            let mut round = RoundMcp::open(self.addr, attempt.mcp.token).await;
            let answer = round.call("zap_reply", json!({"seq": 18, "text": "Sua reunião é às 15h."})).await;
            *self.answer.lock().unwrap() = Some(answer);
            Ok(Output { code: 0, stdout: String::new(), stderr: String::new() })
        })
    }

    fn quotas(&self, _fresh: bool) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn machine(&self) -> BoxFuture<'_, Machine> {
        Box::pin(async { Machine::default() })
    }
}

/// A rodada de terceiro só responde direto no motor que roda sem as instruções globais do dono: o Claude
/// (`--setting-sources ""`) responde; no Codex (o `AGENTS.md` do `CODEX_HOME`) e no Antigravity (a pasta interna e o
/// `~/.gemini`) a rodada nasce como tendo lido dado do dono, e a resposta vira cartão mesmo sem leitura pelo MCP.
#[tokio::test(flavor = "multi_thread")]
async fn zap_third_party_round_replies_directly_only_on_an_engine_without_the_owner_instructions() {
    for (provider, carded) in [(EngineProvider::Claude, false), (EngineProvider::Codex, true), (EngineProvider::Antigravity, true)] {
        let fake = FakeZap::start(vec![direct(18)]).await;
        let (pause, _waited, release) = gated_pause();
        release.add_permits(1000);
        let s = setup(on(), RoundStatus::Done, pause);
        s.connect(&fake).await;
        delivered(&s.bridge, 18, "H1").await;
        let (_dir, state, addr, server) = served_state().await;
        state.assistant.set_zap(&s.bridge);
        let now = DateTime::parse_from_rfc3339("2026-12-15T09:00:00-03:00").unwrap().with_timezone(&Utc);
        let engine = Settings { engines: vec![EngineSlot { provider, account: None, model: String::new() }], ..on() };
        state.assistant.store(&state.hangar_dir).unwrap().save_settings(engine, now).unwrap();
        let executor = Replier { addr, provider, answer: Mutex::default() };

        let origin = RoundOrigin::Whatsapp { messages: vec![other_message(18, "H1")] };
        run_round_from(&state, &executor, RoundTrigger::Manual, None, Some(origin), now).await.unwrap();
        let answer = executor.answer.lock().unwrap().clone().expect("o motor chamou o zap_reply");
        let to_other = fake.calls_to("/agente/enviar").into_iter().filter(|c| c.body["para"] == OTHER).count();
        if carded {
            assert!(answer["structuredContent"]["card_id"].is_string(), "{provider:?} virou cartão: {answer}");
            assert_eq!(to_other, 0, "{provider:?}: nada sai para a pessoa sem o dono aprovar");
        } else {
            assert_eq!(answer["structuredContent"]["sent"], true, "{provider:?} responde direto: {answer}");
            assert_eq!(to_other, 1, "{provider:?}");
        }
        server.abort();
        s.bridge.disconnect().await;
    }
}


/// Quem escreveu ao número de agente sem estar na lista.
const STRANGER: &str = "5511999990077@s.whatsapp.net";

/// O banco do Assistente da ponte: guarda o que ela conta e pergunta, e devolve os modos dados.
#[derive(Default)]
struct FakeLedger {
    asks: Mutex<Option<mpsc::UnboundedSender<String>>>,
    counted: Mutex<Vec<(i64, String)>>,
    watched: HashMap<String, WatchMode>,
}

impl AgentLedger for FakeLedger {
    fn count_request(&self, seq: i64, id: &str) {
        self.counted.lock().unwrap().push((seq, id.to_owned()));
    }

    fn watch_mode<'a>(&'a self, chat: &'a str) -> HostFuture<'a, Option<WatchMode>> {
        Box::pin(async move { self.watched.get(chat).copied() })
    }

    fn ask_newcomer<'a>(&'a self, message: &'a ChatMessage) -> HostFuture<'a, ()> {
        Box::pin(async move {
            if let Some(asks) = self.asks.lock().unwrap().as_ref() {
                let _ = asks.send(message.chat.clone());
            }
        })
    }
}

/// A ponte já ouve os eventos do zap.
async fn wait_live(bridge: &ZapBridge, fake: &FakeZap) {
    fake.wait_until("a conexão dos eventos", |calls| calls.iter().any(|c| c.path == "/eventos")).await;
    tokio::time::timeout(CEILING, async {
        while !bridge.is_live() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("ponte ligada");
}

/// O evento `mensagem` da fixture do zap na conversa `chat`, com `change` aplicado.
fn message_event(chat: &str, change: impl FnOnce(&mut Value)) -> Bytes {
    let mut message = fixture("sse-mensagem.json");
    message["conversa"] = json!(chat);
    message["remetente"] = json!(chat);
    message["autor"] = json!("Fulano");
    message["deMim"] = json!(false);
    message["estado"] = json!("");
    message.as_object_mut().unwrap().remove("reacoes");
    change(&mut message);
    Bytes::from(format!("event: mensagem\ndata: {message}\n\n"))
}

#[tokio::test]
async fn zap_newcomer_text_asks_the_owner_and_edits_reactions_own_and_known_do_not() {
    let fake = FakeZap::start(Vec::new()).await;
    let (pause, _waited, release) = gated_pause();
    release.add_permits(1000);
    let s = setup(on(), RoundStatus::Done, pause);
    let (asked, mut asks) = mpsc::unbounded_channel();
    let ledger = Arc::new(FakeLedger { asks: Mutex::new(Some(asked)), ..FakeLedger::default() });
    s.bridge.set_ledger(ledger);
    s.connect(&fake).await;
    wait_live(&s.bridge, &fake).await;

    let sse = fake.shared.sse.lock().unwrap().clone().expect("eventos abertos");
    let ignored = [
        message_event(STRANGER, |m| m["deMim"] = json!(true)),
        message_event(STRANGER, |m| m["editada"] = json!(true)),
        message_event(STRANGER, |m| m["reacoes"] = json!([{"remetente": STRANGER, "emoji": "👍", "em": 1}])),
        message_event(STRANGER, |m| m["votos"] = json!([{"votante": STRANGER, "opcoes": ["a"], "em": 1}])),
        message_event(OTHER, |_| {}),
        message_event(OWNER, |_| {}),
        message_event("120363000000000099@g.us", |_| {}),
    ];
    for event in ignored {
        sse.send(event).unwrap();
    }
    sse.send(message_event(STRANGER, |_| {})).unwrap();
    // Os eventos são atendidos em ordem: a primeira pergunta é a do texto novo, e nenhum dos de antes perguntou.
    let first = tokio::time::timeout(CEILING, asks.recv()).await.expect("pergunta a tempo").unwrap();
    assert_eq!(first, STRANGER);
    assert!(asks.try_recv().is_err(), "só o texto novo de quem não está na lista pergunta");
    s.bridge.disconnect().await;
}

#[tokio::test]
async fn zap_request_counts_once_and_carries_the_watch_mode_of_its_chat() {
    let fake = FakeZap::start(vec![direct(18)]).await;
    let (pause, _waited, release) = gated_pause();
    release.add_permits(1000);
    let mut s = setup(on(), RoundStatus::Done, pause);
    let ledger = Arc::new(FakeLedger { watched: HashMap::from([(OTHER.to_owned(), WatchMode::Draft)]), ..FakeLedger::default() });
    s.bridge.set_ledger(ledger.clone());
    s.connect(&fake).await;
    let dispatcher = s.run();

    let round = s.next_round().await;
    assert_eq!(round.iter().map(|m| (m.seq, m.watch)).collect::<Vec<_>>(), [(18, Some(WatchMode::Draft))]);
    assert_eq!(*ledger.counted.lock().unwrap(), [(18, "H1".to_owned())]);
    s.stop(dispatcher).await;
}

#[tokio::test]
async fn zap_allowing_a_newcomer_adds_only_that_person_to_the_list() {
    let fake = FakeZap::start(Vec::new()).await;
    let (pause, _waited, release) = gated_pause();
    release.add_permits(1000);
    let s = setup(on(), RoundStatus::Done, pause);
    s.connect(&fake).await;
    wait_live(&s.bridge, &fake).await;

    s.bridge.allow_contact(STRANGER).await.expect("lista gravada");
    let saved: Vec<Value> = fake.calls_to("/conta").into_iter().map(|c| c.body).filter(|body| !body.is_null()).collect();
    let before = fixture("agente-configuracao.json");
    let mut allowed = before["autorizados"].as_array().unwrap().clone();
    allowed.push(json!(STRANGER));
    assert_eq!(saved, [json!({"dono": before["dono"], "autorizados": allowed, "grupos": before["grupos"]})], "só quem pediu entra");

    s.bridge.allow_contact(OTHER).await.expect("já estava");
    assert_eq!(fake.calls_to("/conta").iter().filter(|c| !c.body.is_null()).count(), 1, "quem já está não regrava a lista");
    assert!(s.bridge.allow_contact("120363000000000077@g.us").await.is_err(), "grupo não entra pelo aceite");
    s.bridge.disconnect().await;
}

/// O pedido de grupo do dono (`agente-pendentes-grupo.json`, seq 21) com outro `seq` e `id`.
fn group_request(seq: i64, id: &str) -> Value {
    let mut entry = fixture("agente-pendentes-grupo.json")[0].clone();
    entry["seq"] = Value::from(seq);
    entry["id"] = Value::from(id);
    entry
}

fn group_message(seq: i64, id: &str) -> AgentMessage {
    AgentMessage { seq, id: id.into(), contact: OWNER.into(), text: "@Hermes resuma a mesa fictícia.".into(), owner: true, group: true, kind: None,
        watch: None }
}

/// O zap com os pedidos de grupo entregues, o servidor de teste com a ponte e a rodada `rg` aberta com eles, que já leu
/// dado do dono: a resposta a eles vira cartão.
struct GroupRound {
    fake: FakeZap,
    s: Setup,
    _dir: tempfile::TempDir,
    state: Arc<AppState>,
    server: JoinHandle<()>,
    round: RoundMcp,
}

async fn group_round(requests: &[(i64, &str)]) -> GroupRound {
    let fake = FakeZap::start(requests.iter().map(|(seq, id)| group_request(*seq, id)).collect()).await;
    let (pause, _waited, release) = gated_pause();
    release.add_permits(1000);
    let s = setup(on(), RoundStatus::Done, pause);
    s.connect(&fake).await;
    for (seq, id) in requests {
        delivered(&s.bridge, *seq, id).await;
    }
    let (dir, state, addr, server) = served_state().await;
    state.assistant.set_zap(&s.bridge);
    let token = state.assistant.begin_round("rg", RoundTrigger::Manual);
    state.assistant.attach_whatsapp("rg", requests.iter().map(|(seq, id)| group_message(*seq, id)).collect());
    let mut round = RoundMcp::open(addr, &token).await;
    round.call("assistant_journal_search", json!({})).await;
    GroupRound { fake, s, _dir: dir, state, server, round }
}

impl GroupRound {
    async fn close(self) {
        assert!(self.state.assistant.end_round("rg").is_some());
        self.server.abort();
        self.s.bridge.disconnect().await;
    }
}

/// O id do cartão em que a resposta virou.
fn card_of(reply: &Value) -> String {
    reply["structuredContent"]["card_id"].as_str().unwrap_or_else(|| panic!("virou cartão: {reply}")).to_owned()
}

/// O pedido de grupo seguro pelo cartão da resposta é solto quando o cartão fecha por qualquer caminho, não só pelo
/// descartar dele: no descarte em lote e no vencimento, o pedido conclui no zap com o motivo.
#[tokio::test(flavor = "multi_thread")]
async fn zap_group_request_held_by_a_card_is_released_when_the_card_closes_any_way() {
    let mut g = group_round(&[(21, "HG1"), (23, "HG3")]).await;
    let dismissed = card_of(&g.round.call("zap_reply", json!({"seq": 21, "text": "A mesa fecha às 18h."})).await);
    card_of(&g.round.call("zap_reply", json!({"seq": 23, "text": "A mesa abre às 9h."})).await);
    assert!(g.fake.calls_to("/agente/concluir").is_empty(), "o cartão aberto segura os pedidos");
    let store = g.state.assistant.store(&g.state.hangar_dir).unwrap();

    // Datas fixas dos dois lados do prazo do cartão: antes dele o descarte vale; depois, o cartão vence.
    let before = DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z").unwrap().with_timezone(&Utc);
    let after = DateTime::parse_from_rfc3339("2100-01-01T00:00:00Z").unwrap().with_timezone(&Utc);
    store.dismiss_cards_batch(&[dismissed], None, None, before).unwrap();
    g.state.assistant.mark_changed();
    g.fake.wait_until("o pedido do cartão descartado em lote", |calls| finished(calls, "concluida").contains(&21)).await;
    store.expire_due_cards(after).unwrap();
    g.state.assistant.mark_changed();
    g.fake.wait_until("o pedido do cartão vencido", |calls| finished(calls, "concluida").contains(&23)).await;
    let expired = g.fake.calls_to("/agente/concluir").into_iter().find(|c| c.body["seq"] == 23).unwrap();
    assert!(expired.body["erro"].as_str().is_some_and(|why| why.contains("venceu")), "{:?}", expired.body);
    g.close().await;
}

/// A resposta de grupo que vira cartão e não cabe nele volta ao modelo com o limite, sem segurar nem concluir o pedido,
/// que segue aberto: a mais curta vira cartão.
#[tokio::test(flavor = "multi_thread")]
async fn zap_group_reply_too_long_for_the_card_goes_back_to_the_model_and_keeps_the_request() {
    let mut g = group_round(&[(21, "HG1")]).await;
    let refused = g.round.call("zap_reply", json!({"seq": 21, "text": "A mesa fictícia ".repeat(200)})).await;
    assert_eq!(refused["isError"], true, "{refused}");
    assert!(refused.to_string().contains("zap_reply_card_too_long"), "{refused}");
    assert!(g.fake.calls_to("/agente/assumir").is_empty(), "o pedido não foi seguro");
    assert!(g.fake.calls_to("/agente/concluir").is_empty(), "o pedido segue aberto para a nova tentativa");

    card_of(&g.round.call("zap_reply", json!({"seq": 21, "text": "A mesa fecha às 18h."})).await);
    assert_eq!(g.fake.calls_to("/agente/assumir").iter().filter(|c| c.body["seq"] == 21).count(), 1, "a mais curta segura o pedido");
    g.close().await;
}

/// O grupo dos pedidos de `agente-pendentes-grupo.json`.
const GROUP: &str = "120363000000000077@g.us";

/// Com o zap desligado, a resposta de grupo aprovada não sai e o pedido solto pelo cartão fechado não conclui na hora: os
/// dois concluem no próximo iniciar (o aprovado com falha), e até lá seguram a atualização do zap.
#[tokio::test]
async fn zap_group_requests_closed_with_the_zap_off_finish_on_the_next_start() {
    let fake = FakeZap::start(vec![group_request(21, "HG1"), group_request(23, "HG3")]).await;
    let (pause, _waited, release) = gated_pause();
    release.add_permits(1000);
    let s = setup(on(), RoundStatus::Done, pause);
    s.connect(&fake).await;
    for (seq, id) in [(21, "HG1"), (23, "HG3")] {
        delivered(&s.bridge, seq, id).await;
        s.bridge.hold(&group_message(seq, id)).await.expect("pedido seguro");
    }
    s.bridge.disconnect().await;

    let approved = json!({"seq": 21, "id": "HG1", "chat": GROUP, "text": "A mesa fecha às 18h.", "group": true});
    let sent = s.bridge.send_approved("c1", &approved).await;
    assert!(matches!(sent, Err(ReplyFailure::NotSent(_))), "{sent:?}");
    s.bridge.release(23, "o dono recusou a resposta").await;
    assert!(fake.calls_to("/agente/concluir").is_empty(), "com o zap fora nada conclui");
    assert!(s.bridge.in_use(), "o desfecho guardado segura a atualização do zap");

    s.connect(&fake).await;
    fake.wait_until("os dois concluídos", |calls| finished(calls, "falha").contains(&21) && finished(calls, "concluida").contains(&23)).await;
    settled(&s.bridge).await;
    assert!(fake.calls_to("/agente/enviar").is_empty(), "a aprovada não saiu");
    s.bridge.disconnect().await;
}

/// O servidor reiniciou com o cartão da resposta de grupo aberto: o pedido seguro vivia na memória da vida anterior, e o
/// iniciar desta o deixou incerto no zap. Aprovar não manda nada (sairia sem a posse do pedido, e o 409 viraria "pode ter
/// saído"): o cartão fecha dizendo que não saiu.
#[tokio::test]
async fn zap_group_reply_approved_after_a_restart_does_not_leave_and_says_it_did_not() {
    let fake = FakeZap::start(Vec::new()).await;
    let (pause, _waited, release) = gated_pause();
    release.add_permits(1000);
    let s = setup(on(), RoundStatus::Done, pause);
    s.connect(&fake).await;
    live(&s.bridge).await;

    let approved = json!({"seq": 21, "id": "HG1", "chat": GROUP, "text": "A mesa fecha às 18h.", "group": true});
    let sent = s.bridge.send_approved("c1", &approved).await;
    let Err(ReplyFailure::NotSent(reason)) = &sent else { panic!("não saiu, sem dúvida: {sent:?}") };
    assert!(reason.contains("não saiu") && !reason.contains("pode ter saído"), "{reason}");
    assert!(fake.calls_to("/agente/enviar").is_empty(), "nada sai sem a posse do pedido");
    assert!(fake.calls_to("/agente/concluir").is_empty(), "o pedido não é desta vida");
    s.bridge.disconnect().await;
}
