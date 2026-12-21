//! Dublê do `zap serve` de uma conta de agente num socket Unix temporário, com as respostas das
//! fixtures do `zap-api` e as regras da fila que o Hangar depende: pendências por `depois` em
//! páginas de 100, `assumir` tira da fila e a resposta em grupo exige `X-Zap-Seq` e `X-Zap-Gateway`.

use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::Response;
use futures_util::Stream;
use futures_util::stream::{self, StreamExt as _};
use serde_json::Value;
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinHandle;

/// Teto de qualquer espera do teste: só estoura se o código travar.
pub const CEILING: Duration = Duration::from_secs(10);

const PAGE: usize = 100;

pub fn fixture(name: &str) -> Value {
    let text = match name {
        "agente-pendentes.json" => include_str!("../fixtures/agente-pendentes.json"),
        "agente-pendentes-grupo.json" => include_str!("../fixtures/agente-pendentes-grupo.json"),
        "agente-ok.json" => include_str!("../fixtures/agente-ok.json"),
        "agente-enviar.json" => include_str!("../fixtures/agente-enviar.json"),
        "agente-configuracao.json" => include_str!("../fixtures/agente-configuracao.json"),
        "agente-erro-conflito.json" => include_str!("../fixtures/agente-erro-conflito.json"),
        "agente-erro-destino.json" => include_str!("../fixtures/agente-erro-destino.json"),
        "sock-status.json" => include_str!("../fixtures/sock-status.json"),
        "api-perfil.json" => include_str!("../fixtures/api-perfil.json"),
        "api-estado.json" => include_str!("../fixtures/api-estado.json"),
        "sse-mensagem.json" => include_str!("../fixtures/sse-mensagem.json"),
        "sock-automacao.json" => include_str!("../fixtures/sock-automacao.json"),
        "sock-contatos.json" => include_str!("../fixtures/sock-contatos.json"),
        other => panic!("fixture desconhecida: {other}"),
    };
    serde_json::from_str(text).expect("fixture em JSON")
}

/// O fluxo SSE real da fixture, sem as linhas de comentário do arquivo.
pub fn sse_flow() -> String {
    include_str!("../fixtures/sse-fluxo.txt").lines().filter(|l| !l.starts_with('#')).map(|l| format!("{l}\n")).collect()
}

/// O pedido de `agente-pendentes.json` com outro `seq`.
pub fn request_entry(seq: i64) -> Value {
    let mut entry = fixture("agente-pendentes.json")[0].clone();
    entry["seq"] = Value::from(seq);
    entry
}

/// O pedido `seq` que o `/agente/iniciar` de outro gateway deixou incerto, como o zap grava a ocorrência.
pub fn restart_uncertain(seq: i64) -> Value {
    serde_json::json!({
        "origem": "Pedido",
        "identidade": seq.to_string(),
        "destino": "5511999990012@s.whatsapp.net",
        "descricao": "Hermes, confira a agenda fictícia.",
        "erro": "O agente reiniciou durante o processamento; confira o resultado antes de repetir.",
        "em": 1796656700,
        "estado": "incerto"
    })
}

/// Um pedido recebido pelo dublê.
#[derive(Debug, Clone)]
pub struct Call {
    pub method: Method,
    pub path: String,
    pub query: String,
    pub headers: HeaderMap,
    pub body: Value,
}

#[derive(Default)]
struct Shared {
    pending: Mutex<Vec<Value>>,
    calls: Mutex<Vec<Call>>,
    changed: Notify,
    sse: Mutex<Option<mpsc::UnboundedSender<Bytes>>>,
    not_agent: AtomicBool,
    automation: Mutex<Option<Value>>,
    logout: Mutex<Option<(StatusCode, Value)>>,
    /// Com ele, cada conexão SSE manda também `: ping` nesse intervalo, como o zap quieto.
    ping_every: Mutex<Option<Duration>>,
    pings: Arc<Pings>,
}

/// Os `: ping` mandados, em todas as conexões.
#[derive(Default)]
struct Pings {
    sent: AtomicUsize,
    changed: Notify,
}

pub struct FakeZap {
    _dir: tempfile::TempDir,
    pub socket: PathBuf,
    shared: Arc<Shared>,
    server: JoinHandle<()>,
}

impl FakeZap {
    pub async fn start() -> Self {
        let dir = tempfile::tempdir().expect("pasta temporária");
        let socket = dir.path().join("zap.sock");
        let listener = tokio::net::UnixListener::bind(&socket).expect("socket");
        let shared = Arc::new(Shared::default());
        let router = Router::new().fallback(handle).with_state(Arc::clone(&shared));
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.expect("dublê do zap");
        });
        Self { _dir: dir, socket, shared, server }
    }

    pub fn set_pending(&self, entries: Vec<Value>) {
        *self.shared.pending.lock().unwrap() = entries;
    }

    /// A conta deixa (ou volta a) ser de agente: sem a ponte, o zap não tem as rotas da fila.
    pub fn set_agent_account(&self, agent: bool) {
        self.shared.not_agent.store(!agent, Ordering::SeqCst);
    }

    /// O corpo de `GET /automacao` numa conta de agente; sem ele, o da fixture.
    pub fn set_automation(&self, body: Value) {
        *self.shared.automation.lock().unwrap() = Some(body);
    }

    /// A resposta de `POST /api/desconectar`; sem ela, o logout confirmado (`{"ok": true}`).
    pub fn set_logout(&self, status: u16, body: Value) {
        *self.shared.logout.lock().unwrap() = Some((StatusCode::from_u16(status).expect("status"), body));
    }

    pub fn add_pending(&self, entry: Value) {
        let mut pending = self.shared.pending.lock().unwrap();
        pending.push(entry);
        pending.sort_by_key(|e| e["seq"].as_i64());
    }

    pub fn calls(&self) -> Vec<Call> {
        self.shared.calls.lock().unwrap().clone()
    }

    pub fn calls_to(&self, path: &str) -> Vec<Call> {
        self.calls().into_iter().filter(|c| c.path == path).collect()
    }

    /// Espera até `done` valer sobre os pedidos recebidos, com o teto do teste.
    pub async fn wait_until(&self, what: &str, done: impl Fn(&[Call]) -> bool) {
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
        tokio::time::timeout(CEILING, wait).await.unwrap_or_else(|_| panic!("esperando {what}: {:#?}", self.calls()));
    }

    /// Espera a `n`-ésima conexão com `/eventos`.
    pub async fn wait_sse_connections(&self, n: usize) {
        self.wait_until("conexão SSE", |calls| calls.iter().filter(|c| c.path == "/eventos").count() >= n).await;
    }

    /// Manda bytes crus na conexão SSE aberta.
    pub fn push_sse(&self, bytes: impl Into<Bytes>) {
        let sse = self.shared.sse.lock().unwrap();
        sse.as_ref().expect("conexão SSE aberta").send(bytes.into()).expect("conexão SSE viva");
    }

    /// Fecha a conexão SSE aberta, como o zap que reinicia. Com `ping_every`, só os eventos param.
    pub fn close_sse(&self) {
        self.shared.sse.lock().unwrap().take();
    }

    /// A conexão SSE aberta daqui em diante manda `: ping` a cada `every`, no relógio do tokio.
    pub fn ping_every(&self, every: Duration) {
        *self.shared.ping_every.lock().unwrap() = Some(every);
    }

    /// Espera o `n`-ésimo `: ping`, com `ceiling` no relógio do tokio: com ele parado, os pings andam o relógio.
    pub async fn wait_pings(&self, n: usize, ceiling: Duration) {
        let pings = &self.shared.pings;
        let wait = async {
            loop {
                let changed = pings.changed.notified();
                tokio::pin!(changed);
                changed.as_mut().enable();
                if pings.sent.load(Ordering::SeqCst) >= n {
                    return;
                }
                changed.await;
            }
        };
        tokio::time::timeout(ceiling, wait).await.unwrap_or_else(|_| panic!("{} de {n} pings", pings.sent.load(Ordering::SeqCst)));
    }
}

impl Drop for FakeZap {
    fn drop(&mut self) {
        self.server.abort();
    }
}

async fn handle(State(shared): State<Arc<Shared>>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let bytes = axum::body::to_bytes(body, 1 << 20).await.expect("corpo");
    let call = Call {
        method: parts.method.clone(),
        path: parts.uri.path().to_owned(),
        query: parts.uri.query().unwrap_or_default().to_owned(),
        headers: parts.headers.clone(),
        body: if bytes.is_empty() { Value::Null } else { serde_json::from_slice(&bytes).expect("corpo JSON") },
    };
    let response = respond(&shared, &call);
    shared.calls.lock().unwrap().push(call);
    shared.changed.notify_waiters();
    response
}

fn respond(shared: &Shared, call: &Call) -> Response {
    let agent_route = call.path.starts_with("/agente/") || call.path == "/conta";
    if agent_route && shared.not_agent.load(Ordering::SeqCst) {
        return Response::builder().status(StatusCode::NOT_FOUND).body(Body::from("404 page not found")).expect("resposta");
    }
    match (call.method.as_str(), call.path.as_str()) {
        ("GET", "/eventos") => sse(shared),
        ("GET", "/status") => json(StatusCode::OK, fixture("sock-status.json")),
        ("GET", "/api/perfil") => json(StatusCode::OK, fixture("api-perfil.json")),
        ("GET", "/api/estado") => json(StatusCode::OK, fixture("api-estado.json")),
        ("GET", "/conta") => json(StatusCode::OK, fixture("agente-configuracao.json")),
        ("GET", "/contatos") => json(StatusCode::OK, fixture("sock-contatos.json")),
        ("POST", "/conta") => json(StatusCode::OK, call.body.clone()),
        ("POST", "/api/pareamento/qr") => json(StatusCode::OK, fixture("agente-ok.json")),
        ("POST", "/api/desconectar") => {
            let (status, body) = shared.logout.lock().unwrap().clone().unwrap_or_else(|| (StatusCode::OK, fixture("agente-ok.json")));
            json(status, body)
        }
        ("POST", "/api/pareamento/codigo") => {
            let phone = call.body["telefone"].clone();
            json(StatusCode::OK, serde_json::json!({"codigo": "ABCD-EFGH", "telefone": phone, "validoAte": 1796656900}))
        }
        ("POST", "/agente/iniciar" | "/agente/concluir") => json(StatusCode::OK, fixture("agente-ok.json")),
        ("GET", "/agente/pendentes") => pending(shared, call),
        ("GET", "/automacao") => {
            let mut body = shared.automation.lock().unwrap().clone().unwrap_or_else(|| fixture("sock-automacao.json"));
            // Fora da conta de agente, o zap manda só a configuração.
            if shared.not_agent.load(Ordering::SeqCst) {
                body["estado"] = Value::Null;
            }
            json(StatusCode::OK, body)
        }
        ("POST", "/agente/assumir") => {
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
        ("POST", "/agente/enviar") => {
            let to = call.body["para"].as_str().unwrap_or_default();
            let scoped = ["x-zap-seq", "x-zap-gateway"].iter().all(|h| call.headers.get(*h).is_some_and(|v| !v.is_empty()));
            if to.ends_with("@g.us") && !scoped {
                json(StatusCode::FORBIDDEN, fixture("agente-erro-destino.json"))
            } else {
                json(StatusCode::OK, fixture("agente-enviar.json"))
            }
        }
        _ => json(StatusCode::NOT_FOUND, serde_json::json!({"erro": "rota desconhecida"})),
    }
}

fn pending(shared: &Shared, call: &Call) -> Response {
    let after = form_value(&call.query, "depois").map_or(0, |v| v.parse::<i64>().expect("depois numérico"));
    let page: Vec<Value> = shared
        .pending
        .lock()
        .unwrap()
        .iter()
        .filter(|e| e["seq"].as_i64().unwrap_or_default() > after)
        .take(PAGE)
        .cloned()
        .collect();
    json(StatusCode::OK, Value::Array(page))
}

fn form_value(query: &str, name: &str) -> Option<String> {
    query.split('&').filter_map(|pair| pair.split_once('=')).find(|(k, _)| *k == name).map(|(_, v)| v.to_owned())
}

fn sse(shared: &Shared) -> Response {
    let (send, mut receive) = mpsc::unbounded_channel::<Bytes>();
    *shared.sse.lock().unwrap() = Some(send);
    let first = stream::once(async { Ok::<_, Infallible>(Bytes::from_static(b": conectado\n\n")) });
    let rest = stream::poll_fn(move |cx| receive.poll_recv(cx).map(|b| b.map(Ok::<_, Infallible>)));
    let ping_every = *shared.ping_every.lock().unwrap();
    let body = match ping_every {
        Some(every) => Body::from_stream(first.chain(stream::select(rest, pings(Arc::clone(&shared.pings), every)))),
        None => Body::from_stream(first.chain(rest)),
    };
    Response::builder()
        .header(header::CONTENT_TYPE, "text/event-stream")
        .header(header::CACHE_CONTROL, "no-store")
        .body(body)
        .expect("resposta SSE")
}

/// `: ping` a cada `every`, a partir de `every` depois da conexão, contado em `pings` quando sai. O primeiro tique do
/// `interval` vem na hora e é pulado.
fn pings(pings: Arc<Pings>, every: Duration) -> impl Stream<Item = Result<Bytes, Infallible>> + Send + 'static {
    let mut ticks = tokio::time::interval(every);
    let mut primed = false;
    stream::poll_fn(move |cx| loop {
        std::task::ready!(ticks.poll_tick(cx));
        if std::mem::replace(&mut primed, true) {
            pings.sent.fetch_add(1, Ordering::SeqCst);
            pings.changed.notify_waiters();
            return std::task::Poll::Ready(Some(Ok::<_, Infallible>(Bytes::from_static(b": ping\n\n"))));
        }
    })
}

fn json(status: StatusCode, body: Value) -> Response {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(serde_json::to_vec(&body).expect("JSON")))
        .expect("resposta")
}
