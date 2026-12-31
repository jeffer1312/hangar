//! Resgate do bilhete e aparelhos do dono. Falha aqui é resposta com código, nunca repasse ao Python.
use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::to_bytes;
use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{delete, get, post};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::ConnectError;
use super::account_devices;
use super::config::valid_label;
use super::devices::{Poll, Refusal, Status, Store};
use super::gate::DeviceCaller;
use super::peers::{self, PeerLinker};
use super::preview::LINK_PARAM;
use super::state::{LinkRequest, Linked};
use super::supervisor::{Linking, ReachCheck};
use hangar_api::status::{ConnectStage, ConnectStep};
use crate::machine_peers::store::valid_id;
use crate::routes::{AppState, cors, on_connect_port, owner_gate};
use crate::session_write::json_response;
use crate::share::owner_routes::Reach;
use crate::share_reach::{Failure, check_answer_until};
use crate::voice::routes::preflight;

const BODY_LIMIT: usize = 16 * 1024;

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/connect", get(connect_state).delete(forget).options(preflight))
        .route("/api/connect/link", post(link).options(preflight))
        .route("/api/connect/retry", post(retry).options(preflight))
        .route("/api/connect/redeem", post(redeem).options(preflight))
        .route("/api/connect/redeem/status", post(status).options(preflight))
        .route("/api/connect/devices", get(list).options(preflight))
        .route("/api/connect/devices/self", post(enroll).options(preflight))
        .route("/api/connect/devices/{id}", delete(remove).options(preflight))
        .route("/api/connect/devices/{id}/approve", post(approve).options(preflight))
        .route("/api/connect/account-devices", get(account_devices_list).options(preflight))
        .route("/api/connect/account-devices/self", post(account_device_self).options(preflight))
        .route("/api/connect/account-devices/{id}", delete(account_device_revoke).options(preflight))
        .route("/api/connect/account-devices/{id}/approve", post(account_device_approve).options(preflight))
        .route("/api/connect/account-devices/{id}/deny", post(account_device_deny).options(preflight))
        .route("/api/connect/account-settings", get(account_settings).put(account_settings_save).options(preflight))
        .route("/api/connect/account-google", post(google_link_start).delete(google_unlink).options(preflight))
        .route("/api/connect/account-google/finish", post(google_link_finish).options(preflight))
        .route("/api/connect/email", get(account_email).options(preflight))
        .route("/api/connect/preview", get(preview_state).post(open_preview).delete(close_preview).options(preflight))
        .route("/api/connect/peers", get(peer_links).options(preflight))
        .route("/api/connect/machines", get(account_list).options(preflight))
        .route("/api/connect/machines/{id}", delete(account_machine_remove).options(preflight))
        .route("/api/connect/machines/{id}/ticket", post(app_ticket).options(preflight))
        .route("/api/connect/peers/{id}/link", post(link_peer).options(preflight))
}

fn with_cors(headers: &HeaderMap, mut response: Response) -> Response {
    cors(headers, response.headers_mut());
    response
}

fn reply(headers: &HeaderMap, status: StatusCode, body: Value) -> Response {
    with_cors(headers, json_response(status, body))
}

fn error(headers: &HeaderMap, status: StatusCode, code: &str, msg: &str) -> Response {
    reply(headers, status, json!({"detail": {"code": code, "params": {}, "msg": msg}}))
}

fn refused(headers: &HeaderMap, refusal: Refusal) -> Response {
    match refusal {
        Refusal::NotLinked => error(headers, StatusCode::CONFLICT, "connect_not_linked", "esta máquina não está ligada ao Connect"),
        Refusal::Ticket => error(headers, StatusCode::UNAUTHORIZED, "connect_ticket_refused", "bilhete recusado"),
        Refusal::TooManyPending => error(headers, StatusCode::TOO_MANY_REQUESTS, "connect_too_many_pending", "muitos aparelhos esperando aprovação"),
        Refusal::Credential => error(headers, StatusCode::UNAUTHORIZED, "connect_device_refused", "aparelho ou segredo recusado"),
        Refusal::Unknown => error(headers, StatusCode::NOT_FOUND, "connect_device_unknown", "aparelho desconhecido"),
        Refusal::NotYours => error(headers, StatusCode::FORBIDDEN, "connect_device_not_yours", "só a senha do dono revoga um aparelho que este não aprovou"),
        Refusal::InstallId => error(headers, StatusCode::UNPROCESSABLE_ENTITY, "connect_install_id_invalid", "identificador do aparelho inválido"),
        Refusal::Io(cause) => {
            tracing::warn!(code = "connect_store_failed", "os aparelhos do Connect não foram gravados: {cause}");
            error(headers, StatusCode::SERVICE_UNAVAILABLE, "connect_store_failed", "os aparelhos do Connect não foram gravados")
        }
    }
}

async fn parse<T: DeserializeOwned>(req: Request) -> Result<T, Response> {
    let headers = req.headers().clone();
    let invalid = || error(&headers, StatusCode::BAD_REQUEST, "connect_body_invalid", "corpo inválido");
    let bytes = to_bytes(req.into_body(), BODY_LIMIT).await.map_err(|_| invalid())?;
    serde_json::from_slice(&bytes).map_err(|_| invalid())
}

/// A loja grava com fsync: fora do executor assíncrono.
pub(crate) async fn blocking<T: Send + 'static>(st: &AppState, op: impl FnOnce(&Store) -> Result<T, Refusal> + Send + 'static) -> Result<T, Refusal> {
    let store = st.connect_devices.clone();
    tokio::task::spawn_blocking(move || op(&*store)).await.unwrap_or_else(|cause| Err(Refusal::Io(io::Error::other(cause))))
}

// `device_name` do corpo fica de fora de propósito: quem aparece na aprovação é o nome assinado no bilhete.
#[derive(Deserialize)]
struct RedeemBody { ticket: String, signature: String, secret: String, #[serde(default)] install_id: Option<String> }

async fn redeem(State(st): State<Arc<AppState>>, req: Request) -> Response {
    let headers = req.headers().clone();
    let body: RedeemBody = match parse(req).await { Ok(body) => body, Err(response) => return response };
    let redeemed = blocking(&st, move |store| store.redeem_from(&body.ticket, &body.signature, &body.secret, body.install_id.as_deref())).await;
    match redeemed {
        // Bilhete que a conta liberou já nasce aprovado: quem resgata não espera cartão.
        Ok((device_id, status)) => reply(&headers, StatusCode::ACCEPTED,
            json!({"device_id": device_id, "status": if status == Status::Approved { "approved" } else { "pending" }})),
        Err(refusal) => refused(&headers, refusal),
    }
}

#[derive(Deserialize)]
struct StatusBody { device_id: String, secret: String }

async fn status(State(st): State<Arc<AppState>>, req: Request) -> Response {
    let headers = req.headers().clone();
    let body: StatusBody = match parse(req).await { Ok(body) => body, Err(response) => return response };
    let body = match blocking(&st, move |store| store.status(&body.device_id, &body.secret)).await {
        Ok(Poll::Pending) => json!({"status": "pending"}),
        Ok(Poll::Denied) => json!({"status": "denied"}),
        Ok(Poll::Approved(Some(token))) => json!({"status": "approved", "token": token}),
        Ok(Poll::Approved(None)) => json!({"status": "approved"}),
        Err(refusal) => return refused(&headers, refusal),
    };
    reply(&headers, StatusCode::OK, body)
}

/// `peer`: a entrada do `peers.json` para a qual esta máquina emitiu a credencial. É o que separa as
/// credenciais dadas a outros computadores dos apps. `peers_checked` diz que o `peers.json` foi lido: sem ele,
/// a falta de `peer` não prova que a credencial é de um app.
async fn list(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    if let Err(response) = owner_gate(&st, peer, &req).await {
        return with_cors(&headers, response);
    }
    // O peers.json é lido do disco: fora do executor assíncrono, como a loja.
    let state = st.clone();
    let (issued, devices) = match blocking(&st, move |store| Ok((issued_to_peers(&state), store.list()))).await {
        Ok(read) => read,
        Err(refusal) => return refused(&headers, refusal),
    };
    let rows: Vec<Value> = devices.into_iter().map(|row| {
        let peer = issued.as_ref().and_then(|issued| issued.get(&row.device_id).cloned());
        let mut value = json!(row);
        value["peers_checked"] = json!(issued.is_some());
        if let Some(peer) = peer {
            value["peer"] = json!(peer);
        }
        value
    }).collect();
    reply(&headers, StatusCode::OK, json!(rows))
}

/// `connect_return_device` de cada entrada → id dela. Sem `peers.json` legível, `None`: a lista sai assim
/// mesmo, porque os aparelhos não dependem dele.
fn issued_to_peers(st: &Arc<AppState>) -> Option<HashMap<String, String>> {
    let read = crate::machine_peers::Service::from_state(st).and_then(|service| service.store.read());
    let book = match read {
        Ok(book) => book,
        Err(failure) => {
            tracing::warn!(code = failure.code, "aparelhos do Connect listados sem as máquinas: {}", failure.msg);
            return None;
        }
    };
    Some((&book).into_iter()
        .filter_map(|(key, entry)| Some((entry["connect_return_device"].as_str()?.to_owned(), key.clone())))
        .collect())
}

async fn approve(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(id): Path<String>, req: Request) -> Response {
    let headers = req.headers().clone();
    if let Err(response) = owner_gate(&st, peer, &req).await {
        return with_cors(&headers, response);
    }
    let by = req.extensions().get::<DeviceCaller>().map(|device| device.id.clone());
    match blocking(&st, move |store| store.approve(&id, by.as_deref())).await {
        Ok(()) => reply(&headers, StatusCode::OK, json!({"ok": true})),
        Err(refusal) => refused(&headers, refusal),
    }
}

async fn remove(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(id): Path<String>, req: Request) -> Response {
    let headers = req.headers().clone();
    if let Err(response) = owner_gate(&st, peer, &req).await {
        return with_cors(&headers, response);
    }
    let by = req.extensions().get::<DeviceCaller>().map(|device| device.id.clone());
    match blocking(&st, move |store| by.map_or_else(|| store.remove(&id), |by| store.remove_by(&id, &by))).await {
        Ok(()) => reply(&headers, StatusCode::OK, json!({"ok": true})),
        Err(refusal) => refused(&headers, refusal),
    }
}

#[derive(Deserialize)]
struct EnrollBody { device_name: String, #[serde(default)] install_id: Option<String> }

/// Só a senha do dono, de fora da entrada do Connect. Aparelho não passa: quem for revogado sairia
/// com outra credencial, ou com a máquina ligada a outro serviço.
pub(crate) fn owner_secret_refusal(req: &Request) -> Option<Response> {
    if on_connect_port(req) {
        return Some(error(req.headers(), StatusCode::UNAUTHORIZED, "erro_nao_autorizado", "unauthorized"));
    }
    req.extensions().get::<DeviceCaller>()
        .map(|_| error(req.headers(), StatusCode::FORBIDDEN, "connect_owner_secret_refused", "rota só do dono"))
}

/// Sem aprovação porque quem pede apresentou a senha.
async fn enroll(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    if let Some(response) = owner_secret_refusal(&req) {
        return response;
    }
    if let Err(response) = owner_gate(&st, peer, &req).await {
        return with_cors(&headers, response);
    }
    let body: EnrollBody = match parse(req).await { Ok(body) => body, Err(response) => return response };
    match blocking(&st, move |store| store.enroll_install(&body.device_name, body.install_id.as_deref())).await {
        Ok((device_id, token)) => reply(&headers, StatusCode::OK, json!({"device_id": device_id, "token": token})),
        Err(refusal) => refused(&headers, refusal),
    }
}

async fn connect_state(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    if let Err(response) = owner_gate(&st, peer, &req).await {
        return with_cors(&headers, response);
    }
    let mut body = json!(st.connect_supervisor.status());
    // O app só liga sem senha onde `POST /api/connect/link` aceita a sessão: servidor antigo recusa o corpo inteiro.
    body["link_session"] = json!(true);
    if body["host"].is_null() && let Some(previous) = st.connect_supervisor.previous_name().await { body["previous"] = json!(previous); }
    reply(&headers, StatusCode::OK, body)
}

fn finished(headers: &HeaderMap, outcome: Result<Result<super::supervisor::Status, ConnectError>, tokio::task::JoinError>) -> Response {
    match outcome {
        Ok(Ok(status)) => reply(headers, StatusCode::OK, json!(status)),
        Ok(Err(failure)) => error(headers, failure.status, failure.code, &failure.msg),
        Err(interrupted) => {
            tracing::error!(code = "connect_start_failed", "a operação do Connect foi interrompida: {interrupted}");
            error(headers, StatusCode::INTERNAL_SERVER_ERROR, "connect_start_failed", "a operação do Connect foi interrompida")
        }
    }
}

/// O porteiro recusa quem chega sem credencial: o 401 de fora prova que a internet chega a este servidor pelo Connect.
pub fn outside_check() -> ReachCheck {
    // Sonda e intervalo da rota de alcance; o prazo vem de quem chama.
    let Reach { probe, every, .. } = Reach::production();
    let probe = Arc::new(probe);
    Arc::new(move |host, deadline| {
        let probe = probe.clone();
        Box::pin(async move {
            check_answer_until(&probe, &host, 401, every, deadline).await
                .map_err(|(Failure::Dns { detail } | Failure::Funnel { detail })| detail)
        })
    })
}

/// A subida segue sem quem pediu: o progresso vai pelo `stage`, e a falha também fica em `error`.
fn spawn_finish(st: &Arc<AppState>, linking: Linking) {
    let (supervisor, announcer) = (st.connect_supervisor.clone(), st.clone());
    finish_then_announce(st, async move { supervisor.finish_link(linking).await }, move || announce_when_ready(&announcer));
}

/// `watch_ready` toma a vez do aviso antes da subida: o `ready` dela pode sair antes de `finish_link` voltar, e o
/// observador da subida do servidor, que ainda espera o primeiro, avisaria junto. Em tarefa própria: o pânico da
/// subida vira falha dela, senão o Connect ficaria "subindo" no passo em que parou.
fn finish_then_announce(st: &Arc<AppState>, finishing: impl Future<Output = Result<(), ConnectError>> + Send + 'static,
    watch_ready: impl FnOnce() -> tokio::task::JoinHandle<()>) {
    let state = st.clone();
    let announce = watch_ready();
    tokio::spawn(async move {
        match tokio::spawn(finishing).await {
            // Connect ligado agora: as máquinas já salvas ganham o caminho por ele.
            Ok(Ok(())) => crate::machine_peers::connect_route::spawn(&state, None),
            // A causa já está em `status().error` e no passo `failed`.
            Ok(Err(_)) => announce.abort(),
            Err(interrupted) => {
                announce.abort();
                tracing::error!(code = "connect_start_failed", "a subida do Connect foi interrompida: {interrupted}");
                state.connect_supervisor.start_interrupted(&interrupted.to_string());
            }
        }
    });
}

/// A publicação (convite, prévia, webhooks) que religa o Connect parado é uma subida como a da ligação: o mesmo aviso às
/// máquinas quando ela chega a `ready`.
pub(crate) fn spawn_announce_publish_starts(st: &Arc<AppState>) -> tokio::task::JoinHandle<()> {
    let (mut starts, state) = (st.connect_supervisor.publish_starts(), st.clone());
    tokio::spawn(async move {
        while starts.changed().await.is_ok() {
            announce_when_ready(&state);
        }
    })
}

/// A ligação gravada volta na subida do servidor por `resume`, que não passa por `spawn_finish` nem por
/// `publish_starts`: o mesmo aviso às máquinas quando ela chega a `ready`. Sem ligação gravada, espera à toa.
pub(crate) fn spawn_announce_resumed(st: &Arc<AppState>) -> tokio::task::JoinHandle<()> {
    announce_on_ready(st, true)
}

/// Só a ligação mais recente avisa: a espera de uma anterior que não chegou a `ready` desiste quando outra começa.
static ANNOUNCE_TURN: AtomicU64 = AtomicU64::new(0);

/// Conferido de fora (`ready`), as máquinas do `peers.json` são avisadas uma vez; parado ou desligado antes, nada.
fn announce_when_ready(st: &Arc<AppState>) -> tokio::task::JoinHandle<()> {
    announce_on_ready(st, false)
}

fn announce_on_ready(st: &Arc<AppState>, boot: bool) -> tokio::task::JoinHandle<()> {
    let state = st.clone();
    watch_ready(&ANNOUNCE_TURN, st.connect_supervisor.stages(), boot, move || {
        crate::machine_peers::connect_route::announce_linked(&state);
        crate::machine_peers::connect_auto_link::spawn(&state, None);
    })
}

/// A vez é tomada aqui, antes da espera: quem a tomou antes desiste no próximo passo.
fn watch_ready(turns: &'static AtomicU64, mut stages: tokio::sync::watch::Receiver<Option<ConnectStage>>, boot: bool,
    announce: impl FnOnce() + Send + 'static) -> tokio::task::JoinHandle<()> {
    let turn = turns.fetch_add(1, Ordering::SeqCst) + 1;
    tokio::spawn(async move {
        let current = || turns.load(Ordering::SeqCst) == turn;
        if reaches_ready(&mut stages, current, boot).await && current() { announce(); }
    })
}

/// `boot`: o passo vazio é o de antes do `resume` e a espera segue; fora da subida, vazio é o Connect parado.
async fn reaches_ready(stages: &mut tokio::sync::watch::Receiver<Option<ConnectStage>>, current: impl Fn() -> bool, boot: bool) -> bool {
    stages.wait_for(|stage| !current() || stage.as_ref().map_or(!boot, |stage| stage.step == ConnectStep::Ready)).await
        .is_ok_and(|stage| stage.as_ref().is_some_and(|stage| stage.step == ConnectStep::Ready))
}

/// Responde quando a conta e o registro passam. Em tarefa própria: o serviço troca a chave ao registrar, e cliente
/// que desiste no meio a perderia.
async fn link(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    if let Some(response) = owner_secret_refusal(&req) {
        return response;
    }
    if let Err(response) = owner_gate(&st, peer, &req).await {
        return with_cors(&headers, response);
    }
    let body: LinkRequest = match parse(req).await { Ok(body) => body, Err(response) => return response };
    let (supervisor, state, started) = (st.connect_supervisor.clone(), st.clone(), Instant::now());
    let epoch = link_epoch(&st);
    let outcome = tokio::spawn(async move {
        let linking = supervisor.begin_link(body).await;
        match linking {
            Ok(linking) => {
                // Lido antes de soltar a subida: ela corre junto e já poderia estar noutro passo.
                let accepted = supervisor.status();
                spawn_finish(&state, linking);
                tokio::spawn(count_link_end(state, epoch, started));
                Ok(accepted)
            }
            Err(error) => {
                // Só conta a falha na conta: a recusa de antes dela não chega a passo nenhum e deixa o da ligação em curso.
                let at_account = supervisor.reached().filter(|step| matches!(step, ConnectStep::SigningIn | ConnectStep::Registering));
                if let Some(step) = at_account { count_link(&state, epoch, step, started.elapsed()); }
                Err(error)
            }
        }
    }).await;
    finished(&headers, outcome)
}

/// "Tentar de novo": sobe outra vez com a ligação gravada, sem a conta e sem apagar chave nem certificado.
async fn retry(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    if let Some(response) = owner_secret_refusal(&req) {
        return response;
    }
    if let Err(response) = owner_gate(&st, peer, &req).await {
        return with_cors(&headers, response);
    }
    let (supervisor, state) = (st.connect_supervisor.clone(), st.clone());
    let outcome = tokio::spawn(async move {
        let linking = supervisor.begin_retry().await?;
        // Lido antes de soltar a subida, como em `link`.
        let accepted = supervisor.status();
        spawn_finish(&state, linking);
        Ok(accepted)
    }).await;
    finished(&headers, outcome)
}

/// `connect_link` no primeiro fim da ligação: pronta, ou o passo em que falhou. Desligada no meio não conta.
async fn count_link_end(st: Arc<AppState>, epoch: Option<u64>, started: Instant) {
    if let Some(step) = st.connect_supervisor.link_end().await { count_link(&st, epoch, step, started.elapsed()); }
}

/// O aceite em vigor quando a ligação começa; nada com a coleta desligada.
fn link_epoch(st: &AppState) -> Option<u64> {
    st.counting().map(|telemetry| telemetry.consent_epoch())
}

/// Só no aceite em que a ligação começou: o tempo de antes do aceite, ou de antes de um aceite novo, não entra.
fn count_link(st: &AppState, epoch: Option<u64>, step: ConnectStep, took: Duration) {
    use hangar_telemetry::events::{CONNECT_LINK_STEPS, Code, Dims, Event};
    if let (Some(epoch), Some(telemetry)) = (epoch, st.counting()) {
        telemetry.duration_in(epoch, Event::ConnectLink, Dims::new().with("step", Code::known(step.as_str(), CONNECT_LINK_STEPS)), took);
    }
}

#[derive(Deserialize)]
struct PreviewBody { port: u16 }

fn preview_port_refused(headers: &HeaderMap) -> Response {
    error(headers, StatusCode::UNPROCESSABLE_ENTITY, "connect_preview_port_refused", "essa porta é do próprio Hangar")
}

/// Aparelho vale como dono: a prévia não dá acesso a mais nada e acaba com um `DELETE`.
async fn open_preview(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    if let Err(response) = owner_gate(&st, peer, &req).await {
        return with_cors(&headers, response);
    }
    let body: PreviewBody = match parse(req).await { Ok(body) => body, Err(response) => return response };
    if st.connect_previews.refused(body.port) {
        return preview_port_refused(&headers);
    }
    if hangar_core::net::answers_not_http(body.port).await {
        return error(&headers, StatusCode::UNPROCESSABLE_ENTITY, hangar_core::net::PORT_NOT_HTTP, "essa porta não responde como página");
    }
    // Tarefa própria: quem vem pelo Connect perde a conexão na troca dos filhos, e o pedido cancelado os deixaria parados.
    let supervisor = st.connect_supervisor.clone();
    let (host, unconfirmed) = match tokio::spawn(async move { supervisor.publish_preview().await }).await {
        Ok(Ok(published)) => published,
        Ok(Err(failure)) => return error(&headers, failure.status, failure.code, &failure.msg),
        Err(interrupted) => {
            tracing::error!(code = "connect_start_failed", "a publicação da prévia foi interrompida: {interrupted}");
            return error(&headers, StatusCode::INTERNAL_SERVER_ERROR, "connect_start_failed", "a operação do Connect foi interrompida");
        }
    };
    // O site recém-nascido ainda espera DNS e certificado. O 401 é a resposta do listener a quem não tem o link.
    if unconfirmed {
        let reach = &st.connect_preview_reach;
        if let Err(failure) = check_answer_until(&reach.probe, &host, 401, reach.every, reach.deadline).await {
            let (Failure::Dns { detail } | Failure::Funnel { detail }) = failure;
            return error(&headers, StatusCode::CONFLICT, "connect_preview_reach_failed", &format!("o site da prévia não abriu de fora: {detail}"));
        }
        st.connect_supervisor.preview_answered();
    }
    match st.connect_previews.open(body.port, &host) {
        Some(link) => reply(&headers, StatusCode::OK, json!({"url": format!("https://{host}/?{LINK_PARAM}={link}")})),
        None => preview_port_refused(&headers),
    }
}

/// Prévia esquecida precisa aparecer: o link some da tela, e ela segue aberta até o prazo.
async fn preview_state(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    if let Err(response) = owner_gate(&st, peer, &req).await {
        return with_cors(&headers, response);
    }
    reply(&headers, StatusCode::OK, json!({"preview": st.connect_previews.state()}))
}

async fn close_preview(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    if let Err(response) = owner_gate(&st, peer, &req).await {
        return with_cors(&headers, response);
    }
    st.connect_previews.close();
    reply(&headers, StatusCode::OK, json!({"ok": true}))
}

/// O andamento de cada ligação com outra máquina da conta: é o que a tela acompanha enquanto o cartão espera.
async fn peer_links(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    if let Err(response) = owner_gate(&st, peer, &req).await {
        return with_cors(&headers, response);
    }
    reply(&headers, StatusCode::OK, json!(st.connect_supervisor.peer_links().list()))
}

/// As outras máquinas da conta, marcando as que já estão no `peers.json` desta (pelo endereço, pelo
/// caminho do Connect somado a outro endereço ou pelo nome).
async fn account_list(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    if let Err(response) = owner_gate(&st, peer, &req).await {
        return with_cors(&headers, response);
    }
    let linked = match st.connect_supervisor.read_linked().await {
        Ok(Some(linked)) => linked,
        Ok(None) => return error(&headers, StatusCode::CONFLICT, "connect_not_linked", "esta máquina não está ligada ao Connect"),
        Err(failure) => return error(&headers, failure.status, failure.code, &failure.msg),
    };
    let (own, machines): (Vec<_>, Vec<_>) = match peers::all_machines(&linked).await {
        Ok(machines) => machines.into_iter().partition(|m| m.machine_id == linked.machine_id),
        Err(failure) => return error(&headers, failure.status, failure.code, &failure.msg),
    };
    let own_city = own.first().and_then(|m| m.city.clone());
    crate::machine_peers::connect_route::spawn(&st, Some(machines.clone()));
    crate::machine_peers::connect_auto_link::spawn(&st, Some(machines.clone()));
    let store = match crate::machine_peers::Service::from_state(&st) {
        Ok(service) => service.store,
        Err(failure) => return error(&headers, StatusCode::SERVICE_UNAVAILABLE, failure.code, &failure.msg),
    };
    // Ilegível não é "nenhuma adicionada": a tela mostra o erro e oferece tentar de novo.
    let book = match store.read() {
        Ok(book) => book,
        Err(failure) => return error(&headers, StatusCode::INTERNAL_SERVER_ERROR, "peers_unreadable", &failure.msg),
    };
    let rows: Vec<Value> = machines.into_iter().map(|machine| {
        let address = format!("https://{}", machine.host);
        let added = (&book).into_iter().any(|(key, entry)| *key == machine.machine_id
            || ["base_url", "connect_url"].iter().any(|field| entry[*field].as_str().is_some_and(|url| url.trim_end_matches('/') == address)));
        json!({"machine_id": machine.machine_id, "name": machine.name, "host": machine.host, "online": machine.online, "added": added,
            "last_seen": machine.last_seen, "city": machine.city})
    }).collect();
    reply(&headers, StatusCode::OK, json!({"this": {"machine_id": linked.machine_id, "host": linked.host, "city": own_city}, "machines": rows}))
}

#[derive(Deserialize)]
struct AppTicketBody { device_name: String, verifier: String }

/// O bilhete para o app que pede entrar em outra máquina da conta com credencial própria, sem abrir a conta nele.
async fn app_ticket(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(id): Path<String>, req: Request) -> Response {
    let headers = req.headers().clone();
    let linked = match account_gate(&st, peer, &req).await { Ok(linked) => linked, Err(response) => return response };
    if !valid_label(&id) || id == linked.machine_id {
        return error(&headers, StatusCode::BAD_REQUEST, "connect_peer_invalid", "máquina inválida");
    }
    let body: AppTicketBody = match parse(req).await { Ok(body) => body, Err(response) => return response };
    if body.device_name.trim().is_empty() || body.verifier.len() != 64 || !body.verifier.bytes().all(|b| b.is_ascii_hexdigit()) {
        return error(&headers, StatusCode::BAD_REQUEST, "connect_body_invalid", "corpo inválido");
    }
    match peers::issue_ticket(&linked, &id, &body.device_name, &body.verifier).await {
        Ok(issued) => reply(&headers, StatusCode::OK, json!(issued)),
        Err(failure) => failed(&headers, failure),
    }
}

/// `renews`: a chave e o token da entrada que a ligação refaz sozinha; tirada ou trocada pelo dono no caminho, ela fica como ele deixou.
/// `auto`: ninguém pediu a ligação, e a máquina que o dono tirou não volta por ela.
pub(crate) async fn peer_linker(st: &AppState, linked: Linked, store: crate::machine_peers::store::Store, renews: Option<(String, String)>, auto: bool) -> PeerLinker {
    let former = st.connect_supervisor.previous_name().await.and_then(|previous| peers::FormerName::of(&linked, &previous));
    PeerLinker { linked, devices: st.connect_devices.clone(), server_id: st.current_server_id(), links: st.connect_supervisor.peer_links().clone(), former, auto,
        save: Arc::new(move |entry: &Value| {
            if let Some((id, token)) = &renews && (entry["id"] != id.as_str() || store.tolerant().get(id).is_none_or(|kept| kept["token"] != token.as_str())) {
                return Err(ConnectError::new(StatusCode::CONFLICT, "connect_peer_entry_changed", format!("a entrada de '{id}' mudou durante a ligação")));
            }
            let mut asked = entry.clone();
            asked["auto"] = json!(auto);
            store.put_from(&asked, entry["connect_return_device"].as_str()).map(|_| ()).map_err(|failure| {
                ConnectError::new(StatusCode::from_u16(failure.status).unwrap_or(StatusCode::SERVICE_UNAVAILABLE), failure.code, failure.msg)
            })
        }), cancel: None, rollback: None, on_ambiguous_handover: None }
}

/// Volta na hora com 202. O aparelho do dono também liga: a credencial emitida aqui vai direto à outra
/// máquina da conta, nunca a ele, e por isso não cai com ele. `{"auto": true}`: o app liga sem ninguém pedir.
async fn link_peer(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(id): Path<String>, req: Request) -> Response {
    let headers = req.headers().clone();
    let linked = match account_gate(&st, peer, &req).await { Ok(linked) => linked, Err(response) => return response };
    let server_id = st.current_server_id();
    if server_id.is_empty() {
        return error(&headers, StatusCode::CONFLICT, "connect_peer_no_identity", "esta máquina não tem identificador");
    }
    // Antes do bilhete: recusa depois do cartão gastaria a aprovação do dono à toa.
    if !valid_label(&id) || valid_id(&json!(id)).is_err() || id == linked.machine_id || id == server_id {
        return error(&headers, StatusCode::BAD_REQUEST, "connect_peer_invalid", "máquina inválida");
    }
    let store = match crate::machine_peers::Service::from_state(&st) {
        Ok(service) => service.store,
        Err(failure) => return error(&headers, StatusCode::SERVICE_UNAVAILABLE, failure.code, &failure.msg),
    };
    let expected = peers::expected_host(&linked, &id).map(|host| format!("https://{host}"));
    let auto = parse::<Value>(req).await.is_ok_and(|body| body["auto"] == true);
    let book = store.tolerant();
    if book.get(&id).and_then(|entry| entry["base_url"].as_str()).is_some_and(|known| Some(known) != expected.as_deref()) {
        return error(&headers, StatusCode::CONFLICT, "peers_other_address", "essa máquina já está em outro endereço");
    }
    let known = book.contains_key(&id);
    drop(book);
    if auto && !known && store.kept_out(&id, expected.as_deref()) {
        return error(&headers, StatusCode::CONFLICT, "peers_removed", "essa máquina foi tirada daqui; adicione de novo para ligar");
    }
    let Some(_manual_guard) = crate::machine_peers::connect_auto_link::acquire_manual(&store.path, &id).await else {
        return error(&headers, StatusCode::CONFLICT, "connect_peer_linking", "esta ligação já está em curso");
    };
    if !peer_linker(&st, linked, store, None, auto).await.start(id.clone()) {
        return error(&headers, StatusCode::CONFLICT, "connect_peer_linking", "esta ligação já está em curso");
    }
    reply(&headers, StatusCode::ACCEPTED, json!({"machine_id": id, "stage": "requesting"}))
}

async fn forget(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    if let Some(response) = owner_secret_refusal(&req) {
        return response;
    }
    if let Err(response) = owner_gate(&st, peer, &req).await {
        return with_cors(&headers, response);
    }
    st.connect_previews.close();
    st.webhooks.set_hook_host(None);
    let (supervisor, state) = (st.connect_supervisor.clone(), st.clone());
    let outcome = tokio::spawn(async move {
        let _addresses = crate::scheduled_tasks::webhook::leave(&state).await;
        supervisor.forget().await?;
        Ok(supervisor.status())
    })
    .await;
    finished(&headers, outcome)
}

/// Dono ou aparelho aprovado aqui, numa máquina ligada: as rotas da conta falam com a chave dela.
/// Não segura o pedido entre as esperas: o corpo dele não pode atravessar threads por referência.
fn account_gate(st: &Arc<AppState>, peer: SocketAddr, req: &Request) -> impl std::future::Future<Output = Result<Linked, Response>> + Send + use<> {
    let admitted = owner_gate(st, peer, req);
    let (st, headers) = (st.clone(), req.headers().clone());
    async move {
        admitted.await.map_err(|response| with_cors(&headers, response))?;
        match st.connect_supervisor.read_linked().await {
            Ok(Some(linked)) => Ok(linked),
            Ok(None) => Err(error(&headers, StatusCode::CONFLICT, "connect_not_linked", "esta máquina não está ligada ao Connect")),
            Err(failure) => Err(failed(&headers, failure)),
        }
    }
}

fn failed(headers: &HeaderMap, failure: ConnectError) -> Response {
    error(headers, failure.status, failure.code, &failure.msg)
}

async fn account_devices_list(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    let linked = match account_gate(&st, peer, &req).await { Ok(linked) => linked, Err(response) => return response };
    let started_gen = st.connect_supervisor.account_refusal_gen();
    match account_devices::list(&linked).await {
        Ok(rows) => {
            // Máquina recém-liberada: destrava os aparelhos da conta na hora, sem esperar os 60 s do laço periódico.
            st.connect_supervisor.note_account_devices(&rows, started_gen).await;
            reply(&headers, StatusCode::OK, json!(rows))
        }
        Err(failure) => failed(&headers, failure.into()),
    }
}

async fn account_email(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    let linked = match account_gate(&st, peer, &req).await { Ok(linked) => linked, Err(response) => return response };
    match account_devices::email(&linked).await {
        Ok(email) => reply(&headers, StatusCode::OK, json!(email)),
        Err(failure) => failed(&headers, failure.into()),
    }
}

async fn account_device_approve(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(id): Path<String>, req: Request) -> Response {
    let headers = req.headers().clone();
    let linked = match account_gate(&st, peer, &req).await { Ok(linked) => linked, Err(response) => return response };
    match account_devices::approve(&linked, &id).await {
        Ok(()) => reply(&headers, StatusCode::OK, json!({"ok": true})),
        Err(failure) => failed(&headers, failure.into()),
    }
}

async fn account_settings(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    let linked = match account_gate(&st, peer, &req).await { Ok(linked) => linked, Err(response) => return response };
    match account_devices::settings(&linked).await {
        Ok(settings) => reply(&headers, StatusCode::OK, json!(settings)),
        Err(failure) => failed(&headers, failure.into()),
    }
}

#[derive(Deserialize)]
struct AccountSettingsBody { require_approval: bool }

async fn account_settings_save(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    let linked = match account_gate(&st, peer, &req).await { Ok(linked) => linked, Err(response) => return response };
    let body: AccountSettingsBody = match parse(req).await { Ok(body) => body, Err(response) => return response };
    match account_devices::set_require_approval(&linked, body.require_approval).await {
        Ok(settings) => reply(&headers, StatusCode::OK, json!(settings)),
        Err(failure) => failed(&headers, failure.into()),
    }
}

#[derive(Deserialize)]
struct GoogleLinkStart { challenge: String, redirect: String }

/// O navegador, o retorno e o segredo ficam em quem pede; aqui só entra a chave desta máquina.
async fn google_link_start(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    let linked = match account_gate(&st, peer, &req).await { Ok(linked) => linked, Err(response) => return response };
    let body: GoogleLinkStart = match parse(req).await { Ok(body) => body, Err(response) => return response };
    match account_devices::start_google_link(&linked, &body.challenge, &body.redirect).await {
        Ok(url) => reply(&headers, StatusCode::OK, json!({"url": url})),
        Err(failure) => failed(&headers, failure.into()),
    }
}

#[derive(Deserialize)]
struct GoogleLinkFinish { code: String, verifier: String }

async fn google_link_finish(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    let linked = match account_gate(&st, peer, &req).await { Ok(linked) => linked, Err(response) => return response };
    let body: GoogleLinkFinish = match parse(req).await { Ok(body) => body, Err(response) => return response };
    match account_devices::finish_google_link(&linked, &body.code, &body.verifier).await {
        Ok(answer) => reply(&headers, StatusCode::OK, json!(answer)),
        Err(failure) => failed(&headers, failure.into()),
    }
}

async fn google_unlink(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    let linked = match account_gate(&st, peer, &req).await { Ok(linked) => linked, Err(response) => return response };
    match account_devices::unlink_google(&linked).await {
        Ok(settings) => reply(&headers, StatusCode::OK, json!(settings)),
        Err(failure) => failed(&headers, failure.into()),
    }
}

/// A resposta não diz quem mais saiu: a conta é relida para os aparelhos locais deles caírem já. Falhou, a leitura
/// periódica os tira.
async fn account_device_deny(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(id): Path<String>, req: Request) -> Response {
    let headers = req.headers().clone();
    let linked = match account_gate(&st, peer, &req).await { Ok(linked) => linked, Err(response) => return response };
    match account_devices::deny(&linked, &id).await {
        Ok(()) => {
            if account_devices::apply_revocations(&linked, &st.connect_devices).await.is_err() {
                tracing::warn!(code = "connect_deny_local_pending", "recusa aceita; os aparelhos locais saem na próxima leitura da conta");
            }
            reply(&headers, StatusCode::OK, json!({"ok": true}))
        }
        Err(failure) => failed(&headers, failure.into()),
    }
}

/// Os aparelhos locais desse aparelho da conta saem do disco antes da resposta: a leitura periódica só confirmaria.
async fn account_device_revoke(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(id): Path<String>, req: Request) -> Response {
    let headers = req.headers().clone();
    let linked = match account_gate(&st, peer, &req).await { Ok(linked) => linked, Err(response) => return response };
    if let Err(failure) = account_devices::revoke(&linked, &id).await {
        return failed(&headers, failure.into());
    }
    match blocking(&st, move |store| store.revoke_account_devices(&[id])).await {
        Ok(()) => reply(&headers, StatusCode::OK, json!({"ok": true})),
        Err(refusal) => refused(&headers, refusal),
    }
}

async fn account_machine_remove(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(id): Path<String>, req: Request) -> Response {
    let headers = req.headers().clone();
    let linked = match account_gate(&st, peer, &req).await { Ok(linked) => linked, Err(response) => return response };
    if id == linked.machine_id {
        return error(&headers, StatusCode::CONFLICT, "connect_machine_remove_self", "esta máquina não se apaga da conta por aqui");
    }
    if let Err(failure) = account_devices::remove_machine(&linked, &id).await {
        return failed(&headers, failure.into());
    }
    let address = peers::expected_host(&linked, &id).map(|host| format!("https://{host}"));
    match remove_machine_peers(&st, id.clone(), address).await {
        Ok(removed) => reply(&headers, StatusCode::OK, json!({"ok": true, "peers_removed": removed})),
        Err(cause) => {
            tracing::warn!(code = "connect_machine_peer_left", machine = %id, "{cause}");
            error(&headers, StatusCode::INTERNAL_SERVER_ERROR, "connect_machine_peer_left",
                "a máquina saiu da conta, mas continua na lista de máquinas deste app")
        }
    }
}

/// Tira do `peers.json` toda entrada que a lista da conta mostra como "neste app" para a máquina, pelo mesmo
/// caminho do `DELETE /api/peers/{id}`: remover da conta tira de todos os lugares.
async fn remove_machine_peers(st: &Arc<AppState>, id: String, address: Option<String>) -> Result<Vec<String>, String> {
    let service = crate::machine_peers::Service::from_state(st).map_err(|failure| format!("{}: {}", failure.code, failure.msg))?;
    tokio::task::spawn_blocking(move || {
        let book = service.store.read().map_err(|failure| format!("{}: {}", failure.code, failure.msg))?;
        let found = added_entries(&book, &id, address.as_deref());
        drop(book);
        let mut removed = Vec::new();
        for peer in found {
            match service.remove_peer_entry(&peer, false) {
                Ok(_) => removed.push(peer),
                // Outro pedido a tirou no meio: ela já não está na lista.
                Err(failure) if failure.code == "peers_desconhecido" => {}
                Err(failure) => return Err(format!("{}: {}", failure.code, failure.msg)),
            }
        }
        Ok(removed)
    }).await.map_err(|cause| cause.to_string())?
}

/// A mesma regra do `added` de `account_list`: pela chave ou pelo endereço do Connect, principal ou extra.
fn added_entries(book: &crate::machine_peers::store::Book, id: &str, address: Option<&str>) -> Vec<String> {
    book.iter().filter(|(key, entry)| key.as_str() == id || address.is_some_and(|address| ["base_url", "connect_url"].iter()
        .any(|field| entry[*field].as_str().is_some_and(|url| url.trim_end_matches('/') == address))))
        .map(|(key, _)| key.clone()).collect()
}

#[derive(Deserialize)]
struct VouchBody { device_id: String, device_secret: String }

/// Migração: o aparelho aprovado aqui pede à conta que o libere, com o segredo do registro dele na conta.
/// Só ele mesmo: a senha do dono não fala por um aparelho, e a máquina nunca guarda esse segredo.
async fn account_device_self(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    let linked = match account_gate(&st, peer, &req).await { Ok(linked) => linked, Err(response) => return response };
    let Some(caller) = req.extensions().get::<DeviceCaller>().map(|device| device.id.clone()) else {
        return error(&headers, StatusCode::FORBIDDEN, "connect_account_device_self_only", "só o próprio aparelho, com a credencial dele nesta máquina");
    };
    let body: VouchBody = match parse(req).await { Ok(body) => body, Err(response) => return response };
    if let Err(failure) = account_devices::vouch(&linked, &body.device_id, &body.device_secret).await {
        return failed(&headers, failure.into());
    }
    // Ligado ao aparelho da conta: revogá-lo lá tira também a credencial antiga daqui.
    let account_device = body.device_id;
    let bound = account_device.clone();
    match blocking(&st, move |store| store.bind_account_device(&caller, &bound)).await {
        Ok(()) => reply(&headers, StatusCode::OK, json!({"account_device": account_device, "status": "approved"})),
        Err(refusal) => refused(&headers, refusal),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry_hooks::{counted, test_state};
    use hangar_telemetry::events::Event;

    /// `connect_link` conta só no aceite em que a ligação começou: começada com a coleta desligada, ou antes de
    /// revogar e aceitar de novo, o tempo dela não entra na coleta nova.
    #[test]
    fn link_time_counts_only_in_the_consent_it_started_in() {
        let home = tempfile::tempdir().unwrap();
        let st = test_state(home.path(), false);
        let telemetry = st.telemetry.clone().unwrap();
        let count = |epoch| count_link(&st, epoch, ConnectStep::Ready, Duration::from_secs(40));

        let before_consent = link_epoch(&st);
        telemetry.set_consent(true).unwrap();
        count(before_consent);
        assert!(counted(&telemetry, Event::ConnectLink, "step").is_empty(), "começou com a coleta desligada");

        let before_new_consent = link_epoch(&st);
        telemetry.set_consent(false).unwrap();
        telemetry.set_consent(true).unwrap();
        count(before_new_consent);
        assert!(counted(&telemetry, Event::ConnectLink, "step").is_empty(), "começou antes do aceite novo");

        count(link_epoch(&st));
        assert_eq!(counted(&telemetry, Event::ConnectLink, "step"), vec![("ready".to_owned(), 1)]);
    }

    /// Na subida, o passo vazio é o de antes do `resume`: a espera do aviso passa por ele e pela falha passageira até
    /// `ready`. Fora da subida, vazio é o Connect parado, e outra ligação no meio tira a vez.
    #[tokio::test]
    async fn the_boot_announce_waits_past_the_empty_stage_until_ready() {
        use futures_util::FutureExt as _;
        let (stage, mut stages) = tokio::sync::watch::channel(None);
        let mut boot = Box::pin(reaches_ready(&mut stages, || true, true));
        assert!((&mut boot).now_or_never().is_none(), "o passo vazio da subida não é parada");
        stage.send_replace(Some(ConnectStage::at(ConnectStep::DownloadingCaddy)));
        assert!((&mut boot).now_or_never().is_none());
        stage.send_replace(Some(ConnectStage::failed("connect_certificate_timeout")));
        assert!((&mut boot).now_or_never().is_none(), "a falha passageira não encerra a espera");
        stage.send_replace(Some(ConnectStage::at(ConnectStep::Ready)));
        assert_eq!(boot.now_or_never(), Some(true));

        let (_stage, mut stopped) = tokio::sync::watch::channel(None);
        assert_eq!(reaches_ready(&mut stopped, || true, false).now_or_never(), Some(false), "fora da subida, vazio é parado");
        let (_stage, mut replaced) = tokio::sync::watch::channel(None);
        assert_eq!(reaches_ready(&mut replaced, || false, true).now_or_never(), Some(false), "outra ligação tirou a vez");
    }

    /// Só deste teste: a vez dos avisos do servidor muda com outros testes em paralelo.
    static TEST_TURNS: AtomicU64 = AtomicU64::new(0);

    /// Servidor sem o Connect gravado, com a casa e a pasta do Connect no diretório do teste.
    fn unlinked_state(home: &std::path::Path) -> Arc<AppState> {
        let mut app = AppState::new(crate::config::Config { listen: "127.0.0.1:0".parse().unwrap(), internal_secret: "s".into(),
            auth_token: "dono".into(), log_path: None, trusted: crate::auth::TrustedHosts::parse("127.0.0.1") });
        let home_text = home.to_string_lossy().into_owned();
        app.accounts = crate::accounts::AccountService::new(crate::accounts::environment::AccountEnvironment::from_map(
            [("HOME".into(), home_text.clone()), ("USERPROFILE".into(), home_text)].into()));
        let connect_dir = home.join("connect");
        let devices = Arc::new(Store::new(connect_dir.clone(), None));
        app.connect_supervisor = Arc::new(super::super::supervisor::Supervisor::new(connect_dir, home.join("logs"), devices, 0));
        Arc::new(app)
    }

    /// O servidor subiu sem ligação e a primeira chega a `ready` antes de `finish_link` voltar: o observador da subida
    /// do servidor, que esperava o primeiro `ready`, não avisa as máquinas junto com o da ligação.
    #[tokio::test(start_paused = true)]
    async fn a_link_ready_before_it_returns_is_announced_once() {
        let home = tempfile::tempdir().unwrap();
        let st = unlinked_state(home.path());
        let (stage, stages) = tokio::sync::watch::channel(None);
        let stage = Arc::new(stage);
        let (announced, mut announces) = tokio::sync::mpsc::unbounded_channel();
        let announcer = |who: &'static str| { let announced = announced.clone(); move || { let _ = announced.send(who); } };
        let boot = watch_ready(&TEST_TURNS, stages.clone(), true, announcer("subida"));
        stage.send_replace(Some(ConnectStage::at(ConnectStep::DownloadingCaddy)));
        let finishing = {
            let stage = stage.clone();
            async move {
                stage.send_replace(Some(ConnectStage::at(ConnectStep::Ready)));
                // O observador da subida lê o `ready` antes de a ligação voltar.
                let _ = boot.await;
                Ok(())
            }
        };
        let link = announcer("ligação");
        finish_then_announce(&st, finishing, move || watch_ready(&TEST_TURNS, stages, false, link));
        // Relógio parado: o sono só termina com todas as tarefas paradas.
        tokio::time::sleep(Duration::from_secs(1)).await;
        let got: Vec<_> = std::iter::from_fn(|| announces.try_recv().ok()).collect();
        assert_eq!(got, vec!["ligação"], "o mesmo `ready` foi avisado às máquinas mais de uma vez");
    }
}
