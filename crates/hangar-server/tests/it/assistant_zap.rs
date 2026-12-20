//! O WhatsApp do agente ligado ao despachante, com o zap falso num socket temporário: a fila cheia não perde
//! pedido, a terceira rodada que falha conclui com falha e avisa o dono, a interrompida e a que já respondeu não
//! contam como falha, o assumir que falha entrega de novo, o Assistente desligado responde com a chave do pedido, a
//! rodada sabe quem é o dono, o grupo e o tipo, o pedido novo que reaproveita o `seq` começa do zero e não herda o
//! desfecho do velho, e o incerto que o iniciar deixou é avisado ao dono uma vez.
#![cfg(unix)]

use std::collections::BTreeSet;
use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::Response;
use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use futures_util::stream::{self, StreamExt as _};
use hangar_api::assistant::{AgentMessage, Round, RoundOrigin, RoundStatus, RoundTrigger, Settings};
use hangar_assistant::{DispatchHandle, Dispatcher, Error, Host, HostFuture, MESSAGES_MAX, RoundOutcome, Store};
use hangar_server::assistant::zap::{
    FAILED_ROUND_RETRY, INBOX_RETRY, OwnerNotice, ROUND_FAILURES_MAX, TEXT_MAX, WithZap, ZapBridge,
};
use hangar_zap::{Backoff, Endpoint, ListenerOptions, Pause, ZapClient};
use serde_json::Value;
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
    /// Quantos `GET /automacao` seguidos respondem 503.
    failing_states: AtomicUsize,
    /// Quantos `/agente/assumir` seguidos respondem 503.
    failing_claims: AtomicUsize,
    starts: AtomicUsize,
    /// As ocorrências de `GET /automacao` desde antes do primeiro `/agente/iniciar`.
    occurrences: Mutex<Vec<Value>>,
    /// As que o primeiro `/agente/iniciar` acrescenta.
    occurrences_after_start: Mutex<Vec<Value>>,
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
        "/agente/concluir" => json(StatusCode::OK, fixture("agente-ok.json")),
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
            let before = pending.len();
            pending.retain(|e| e["seq"].as_i64() != seq);
            if pending.len() < before {
                json(StatusCode::OK, fixture("agente-ok.json"))
            } else {
                json(StatusCode::CONFLICT, fixture("agente-erro-conflito.json"))
            }
        }
        "/agente/enviar" => {
            let scoped = ["x-zap-seq", "x-zap-gateway"].iter().all(|h| headers.get(*h).is_some_and(|v| !v.is_empty()));
            assert!(scoped, "a resposta ao pedido prova a posse dele");
            if fail_once(&shared.failing_sends) {
                json(StatusCode::SERVICE_UNAVAILABLE, serde_json::json!({"erro": "WhatsApp fora do ar"}))
            } else {
                json(StatusCode::OK, fixture("agente-enviar.json"))
            }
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

fn ids(messages: &[AgentMessage]) -> Vec<(i64, String)> {
    messages.iter().map(|m| (m.seq, m.id.clone())).collect()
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

