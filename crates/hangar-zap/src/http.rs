//! Rotas `/api/zap*`, só do dono: estado, instalar com aceite de risco, criar a conta de agente, parear, desconectar,
//! atualizar, pausar e religar, remover, a lista de quem pode falar com o número e os contatos e grupos para escolher.
//! Convidado leva 403 antes de qualquer leitura, e a porta do convidado não monta este roteador.
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::Router;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::Response;
use chrono::{DateTime, SecondsFormat, Utc};
use futures_util::future::BoxFuture;
use hangar_core::edge::Edge;
use hangar_core::guest::Caller;
use hangar_core::http::{detail, json_response};
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::client::{ZapClient, ZapError};
use crate::install::{self, Context, Installer, Mode, Step};
use crate::types::{AgentAccount as Allowed, Contact};
use crate::voice::CallMode;

const MAX_BODY: usize = 64 * 1024;
const OWNER_ONLY: (&str, &str) = ("zap_owner_only", "só o dono usa o WhatsApp do agente");
const UNCONFIRMED_LOGOUT: &str = "a sessão daqui saiu; confira no celular se o aparelho saiu da lista";
/// O estado não espera um zap travado.
const OVERVIEW_TIMEOUT: Duration = Duration::from_secs(3);
/// A tarefa da passada do relógio: as telas reagem só a `update`, que é a do dono.
const AUTO_UPDATE_KIND: &str = "auto_update";

/// Diz se o Assistente é desta máquina: só nela o número de agente é instalado, criado e atendido.
pub type AssistantHere = Arc<dyn Fn() -> BoxFuture<'static, bool> + Send + Sync>;

/// Algo em andamento no zap que religar derrubaria (pedido do Assistente, ligação): a atualização automática espera.
pub type InUse = Arc<dyn Fn() -> bool + Send + Sync>;

/// A voz que atende a ligação no ar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveVoice {
    Gemini,
    Codex,
}

/// A ligação do número de agente no ar, que o motor de voz do servidor anuncia para a tela (`call` do `GET /api/zap`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveCall {
    pub id: String,
    /// O JID de quem está do outro lado.
    pub contact: String,
    /// O nome pela agenda do zap; vazio até a busca achar, e a tela mostra o número.
    pub name: String,
    pub started_at: DateTime<Utc>,
    pub voice: LiveVoice,
    pub mode: CallMode,
}

/// O zap de uma máquina: instalação, conta de agente e o cliente do socket dela.
pub struct ZapManager {
    ctx: Context,
    installer: Installer,
    assistant_here: AssistantHere,
    in_use: Mutex<Vec<InUse>>,
    /// Pausar, religar e remover acordam quem segue o zap (o ouvinte do Assistente) sem esperar a próxima conferência.
    changed: Notify,
    /// O último texto do QR e o desenho dele: o estado relido com o mesmo QR não o desenha de novo.
    qr: Mutex<Option<(String, Option<String>)>>,
    call: Mutex<Option<LiveCall>>,
}

struct Http {
    edge: Edge,
    zap: Arc<ZapManager>,
}

impl ZapManager {
    pub fn new(home: &Path, assistant_here: AssistantHere) -> Arc<Self> {
        Self::with_context(Context::new(home), assistant_here)
    }

    pub fn with_context(ctx: Context, assistant_here: AssistantHere) -> Arc<Self> {
        Arc::new(Self { ctx, installer: Installer::default(), assistant_here, in_use: Mutex::default(), changed: Notify::new(), qr: Mutex::default(),
            call: Mutex::default() })
    }

    pub fn context(&self) -> &Context {
        &self.ctx
    }

    /// A conta de agente instalada nesta máquina, com o programa no disco.
    pub fn local_agent(&self) -> Option<install::LocalAgent> {
        install::current(&self.ctx.paths)?;
        install::local_agent(&self.ctx.paths.data)
    }

    /// O Assistente roda nesta máquina.
    pub async fn assistant_here(&self) -> bool {
        (self.assistant_here)().await
    }

    /// A conta que o ouvinte do Assistente atende: instalada, sem pausa e nesta máquina, que é a do Assistente.
    pub async fn serves_assistant(&self) -> Option<install::LocalAgent> {
        if install::paused(&self.ctx.paths) {
            return None;
        }
        let agent = self.local_agent()?;
        (self.assistant_here)().await.then_some(agent)
    }

    /// Mais um sinal de "em uso" para a atualização automática.
    pub fn add_in_use(&self, hook: InUse) {
        self.in_use.lock().unwrap_or_else(PoisonError::into_inner).push(hook);
    }

    /// A ligação `call` entrou no ar; a anterior, se o fim dela não chegou, sai.
    pub fn call_started(&self, call: LiveCall) {
        *self.call.lock().unwrap_or_else(PoisonError::into_inner) = Some(call);
    }

    /// O nome de quem está na ligação `id`, achado depois do anúncio.
    pub fn call_named(&self, id: &str, name: String) {
        if let Some(call) = self.call.lock().unwrap_or_else(PoisonError::into_inner).as_mut().filter(|call| call.id == id) {
            call.name = name;
        }
    }

    /// A ligação `id` acabou; a que já a substituiu fica.
    pub fn call_ended(&self, id: &str) {
        self.call.lock().unwrap_or_else(PoisonError::into_inner).take_if(|call| call.id == id);
    }

    #[must_use]
    pub fn live_call(&self) -> Option<LiveCall> {
        self.call.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Termina no próximo pausar, religar ou remover (ou já, se um aconteceu desde a última espera).
    pub async fn changed(&self) {
        self.changed.notified().await;
    }

    /// A atualização do relógio: a procura corre fora da vez; só a troca a reserva. `None`: zap não instalado,
    /// ou outra tarefa com a vez.
    pub async fn auto_update(&self) -> Option<install::AutoUpdate> {
        let (old, latest) = install::auto_latest(&self.ctx).await?;
        let latest = match latest {
            Ok(latest) => latest,
            Err(failure) => return Some(install::AutoUpdate { from: old.tag.clone(), to: old.tag, result: Err(failure) }),
        };
        let reservation = self.installer.reserve(AUTO_UPDATE_KIND, Step::Download).ok()?;
        let (sent, got) = tokio::sync::oneshot::channel();
        let (ctx, to) = (self.ctx.clone(), latest.tag.clone());
        let hooks = self.in_use.lock().unwrap_or_else(PoisonError::into_inner).clone();
        reservation.start(move |progress| async move {
            let in_use = move || hooks.iter().any(|hook| hook());
            let result = install::update_to(&ctx, Mode::Auto, &latest, &in_use, &*progress).await;
            let _ = sent.send(result.clone());
            result
        }).await;
        let result = got.await.unwrap_or_else(|_| Err(install::Failure::new("zap_job_crashed", "a atualização automática parou no meio")));
        Some(install::AutoUpdate { from: old.tag, to, result })
    }

    fn qr_svg(&self, text: &str) -> Option<String> {
        let mut cached = self.qr.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((last, svg)) = cached.as_ref() && last == text {
            return svg.clone();
        }
        let svg = hangar_core::qr::svg(text);
        *cached = Some((text.to_owned(), svg.clone()));
        svg
    }

    fn client(&self) -> Option<ZapClient> {
        self.local_agent().map(|account| ZapClient::new(account.endpoint))
    }
}

/// As rotas do dono. A porta do convidado não monta este roteador.
pub fn router<S: Clone + Send + Sync + 'static>(edge: Edge, zap: Arc<ZapManager>) -> Router<S> {
    Router::new()
        .route("/api/zap", axum::routing::any(public))
        .route("/api/zap/{*rest}", axum::routing::any(public))
        .with_state(Arc::new(Http { edge, zap }))
}

async fn public(
    State(state): State<Arc<Http>>,
    peer: Result<ConnectInfo<SocketAddr>, axum::extract::rejection::ExtensionRejection>,
    request: Request,
) -> Response {
    if let Some(response) = hangar_core::http_cors::preflight(request.method(), request.headers()) {
        return response;
    }
    let mut origin = HeaderMap::new();
    if let Some(value) = request.headers().get(header::ORIGIN) {
        origin.insert(header::ORIGIN, value.clone());
    }
    let mut response = reply(&state, peer.ok().map(|peer| peer.0), request).await;
    hangar_core::http_cors::apply(&origin, &mut response);
    response
}

async fn reply(state: &Http, peer: Option<SocketAddr>, request: Request) -> Response {
    // Convidado (convite, par ou login) nunca chega ao zap, nem com o porteiro deixando passar.
    if hangar_core::edge::on_guest_port(&request) || matches!(hangar_core::guest::caller(&request), Some(Caller::Guest(_))) {
        return refused(StatusCode::FORBIDDEN, OWNER_ONLY.0, OWNER_ONLY.1);
    }
    let socket = peer.unwrap_or_else(|| "0.0.0.0:0".parse().expect("endereço estático válido"));
    if let Err(response) = state.edge.owner_only(socket, &request, OWNER_ONLY).await {
        return response;
    }
    let path = hangar_core::http::uvicorn_path(request.uri().path());
    let route = path.trim_end_matches('/').strip_prefix("/api/zap").unwrap_or_default().to_owned();
    let method = request.method().clone();
    let zap = &state.zap;
    match (method, route.as_str()) {
        (Method::GET, "") => overview(zap).await,
        (Method::POST, "/install") => match body(request).await {
            Ok(body) => start_install(zap, &body).await,
            Err(response) => response,
        },
        (Method::POST, "/account") => match body(request).await {
            Ok(body) => start_account(zap, &body).await,
            Err(response) => response,
        },
        (Method::POST, "/update") => start_update(zap),
        (Method::POST, "/pair") => match body(request).await {
            Ok(body) => pair(zap, &body).await,
            Err(response) => response,
        },
        (Method::POST, "/disconnect") => disconnect(zap).await,
        (Method::POST, "/pause") => pause(zap).await,
        (Method::POST, "/resume") => resume(zap).await,
        (Method::POST, "/uninstall") => uninstall(zap).await,
        (Method::POST, "/call/hangup") => match body(request).await {
            Ok(body) => hang_up(zap, &body).await,
            Err(response) => response,
        },
        (Method::GET, "/allowed") => match zap.client() {
            Some(client) => answer(client.account().await.map(allowed_json)),
            None => no_account(),
        },
        (Method::PUT, "/allowed") => match body(request).await {
            Ok(body) => save_allowed(zap, &body).await,
            Err(response) => response,
        },
        (Method::GET, "/chats") => match zap.client() {
            Some(client) => answer(client.contacts(&query_value(&request, "q")).await.map(chats_json)),
            None => no_account(),
        },
        _ => refused(StatusCode::NOT_FOUND, "zap_not_found", "rota do zap desconhecida"),
    }
}

/// `GET /api/zap`: plataforma, instalação, aceite, conta, serviço, pausa, onde está o Assistente, conexão, número,
/// pareamento, tarefa, versão e a ligação no ar (`call`). `reachable`, só com a conta: o zap respondeu ao `/status`; `false`
/// com o serviço `running` é o zap que aceita a conexão e não responde.
async fn overview(zap: &ZapManager) -> Response {
    let paths = &zap.ctx.paths;
    let current = install::current(paths);
    let account = current.as_ref().and(install::local_agent(&paths.data));
    let unsupported = zap.ctx.unsupported();
    let mut state = json!({
        "supported": unsupported.is_none(), "unsupported_reason": unsupported.map(install::Unsupported::code),
        "installed": current.is_some(), "accepted_at": install::accepted_at(paths),
        "paused": install::paused(paths), "assistant_elsewhere": !(zap.assistant_here)().await,
        "installed_tag": current.as_ref().map(|c| c.tag.as_str()),
        "version": current.as_ref().map(|c| c.tag.trim_start_matches('v')),
        "account": account.as_ref().map(|a| a.name.as_str()),
        "service": if current.is_some() { "stopped" } else { "absent" },
        "reachable": null, "connected": false, "number": null, "pairing": null,
        "job": zap.installer.job(),
        "update": available_update(current.as_ref(), install::read_update_check(paths)),
        "call": zap.live_call().as_ref().map(call_json),
    });
    if let Some(account) = account {
        let client = ZapClient::new(account.endpoint).with_timeout(OVERVIEW_TIMEOUT);
        match client.status().await {
            Ok(status) => {
                state["service"] = json!("running");
                state["reachable"] = json!(true);
                state["connected"] = json!(status.connected);
                state["number"] = json!(phone_of(&status.jid));
                match client.connection().await {
                    Ok(connection) => if let Some(pairing) = connection.pairing {
                        let qr_svg = (!pairing.qr.is_empty()).then(|| zap.qr_svg(&pairing.qr)).flatten();
                        state["pairing"] = json!({
                            "qr_svg": qr_svg, "qr_expired": pairing.qr_expired,
                            "code": pairing.code.map(|c| json!({"code": c.code, "phone": c.phone, "valid_until": c.valid_until})),
                            "confirmed": pairing.confirmed, "disconnected": pairing.disconnected, "error": pairing.error,
                        });
                    },
                    Err(error) => tracing::debug!(%error, "zap: /conexao falhou; a visão geral sai sem o pareamento"),
                }
            }
            Err(error) => {
                tracing::debug!(%error, "zap: /status falhou na visão geral");
                state["reachable"] = json!(false);
                // Quem aceita a conexão está de pé: só não responde. Ninguém no endereço é o serviço parado.
                if !matches!(error, ZapError::Unavailable { .. }) {
                    state["service"] = json!("running");
                }
            }
        }
    }
    json_response(StatusCode::OK, state)
}

/// `{id, contact, name, started_at, voice, mode}` da ligação no ar.
fn call_json(call: &LiveCall) -> Value {
    json!({
        "id": call.id, "contact": call.contact, "name": call.name, "started_at": call.started_at.to_rfc3339_opts(SecondsFormat::Secs, true),
        "voice": match call.voice { LiveVoice::Gemini => "gemini", LiveVoice::Codex => "codex" },
        "mode": match call.mode { CallMode::Owner => "owner", CallMode::Message => "message" },
    })
}

/// O número de um JID de telefone, sem o aparelho; vazio sem sessão.
fn phone_of(jid: &str) -> Option<String> {
    let user = jid.split('@').next()?.split(':').next()?;
    (!user.is_empty() && user.bytes().all(|b| b.is_ascii_digit())).then(|| user.to_owned())
}

fn available_update(current: Option<&install::Installed>, check: Option<install::UpdateCheck>) -> Value {
    match (current, check) {
        (Some(current), Some(check)) if crate::release::newer(&check.latest, &current.tag) => json!({"latest": check.latest, "checked_at": check.checked_at}),
        _ => Value::Null,
    }
}

async fn start_install(zap: &ZapManager, body: &Value) -> Response {
    if body["accept"] != true {
        return refused(StatusCode::BAD_REQUEST, "zap_accept_required", "ligar o WhatsApp do agente exige aceitar o aviso de risco");
    }
    if !zap.ctx.supported() {
        return refused(StatusCode::CONFLICT, "zap_unsupported", "o zap não tem pacote para esta máquina");
    }
    if !(zap.assistant_here)().await {
        return elsewhere();
    }
    // A vez é guardada antes de gravar: um 409 não registra aceite, e o aceite gravado sempre começa a tarefa.
    let Ok(reservation) = zap.installer.reserve("install", Step::Download) else { return busy() };
    if let Err(failure) = install::accept(&zap.ctx.paths) {
        tracing::warn!(code = failure.code, detail = %failure.detail, "zap: aceite não gravado");
        return refused(StatusCode::INTERNAL_SERVER_ERROR, failure.code, "não consegui gravar o aceite");
    }
    let ctx = zap.ctx.clone();
    drop(reservation.start(move |progress| async move { install::install(&ctx, &*progress).await }));
    started(zap)
}

/// `POST /api/zap/account {"owner"}`: cria a conta de agente com esse dono e liga o serviço dela.
async fn start_account(zap: &ZapManager, body: &Value) -> Response {
    let Some(owner) = body["owner"].as_str().map(str::trim).filter(|o| !o.is_empty()).map(str::to_owned) else {
        return refused(StatusCode::BAD_REQUEST, "zap_bad_request", "owner é o número do dono");
    };
    if crate::types::lacks_country_code(&owner) {
        return refused(StatusCode::BAD_REQUEST, "zap_owner_country_code", "o número do dono vai com o código do país, como +55 64 99999-1234");
    }
    if install::current(&zap.ctx.paths).is_none() {
        return not_installed();
    }
    if !(zap.assistant_here)().await {
        return elsewhere();
    }
    let Ok(reservation) = zap.installer.reserve("account", Step::Account) else { return busy() };
    let ctx = zap.ctx.clone();
    drop(reservation.start(move |progress| async move { install::create_account(&ctx, &owner, &*progress).await }));
    started(zap)
}

fn start_update(zap: &ZapManager) -> Response {
    if install::current(&zap.ctx.paths).is_none() {
        return not_installed();
    }
    if install::paused(&zap.ctx.paths) {
        return refused(StatusCode::CONFLICT, "zap_paused", "o zap está pausado; religue antes de atualizar");
    }
    let Ok(reservation) = zap.installer.reserve("update", Step::Download) else { return busy() };
    let ctx = zap.ctx.clone();
    drop(reservation.start(move |progress| async move { install::update(&ctx, Mode::Manual, &*progress).await }));
    started(zap)
}

/// `POST /api/zap/pair`: `{"method":"qr"}` (o QR chega no estado) ou `{"method":"code","phone"}`.
async fn pair(zap: &ZapManager, body: &Value) -> Response {
    let Some(client) = zap.client() else { return no_account() };
    match (body["method"].as_str(), body["phone"].as_str()) {
        (Some("qr"), _) => answer(client.request_pairing_qr().await.map(|()| json!({}))),
        (Some("code"), Some(phone)) if !phone.trim().is_empty() => answer(client.request_pairing_code(phone.trim()).await
            .map(|c| json!({"code": c.code, "phone": c.phone, "valid_until": c.valid_until}))),
        _ => refused(StatusCode::BAD_REQUEST, "zap_bad_request", "method é \"qr\" ou \"code\" com phone"),
    }
}

/// `POST /api/zap/disconnect`: logout no WhatsApp. Sem a confirmação dele a sessão daqui saiu do mesmo jeito, então
/// a resposta é de sucesso com o aviso, e a tela volta ao pareamento. A recusa do zap não mudou nada: 409 com a frase dele.
async fn disconnect(zap: &ZapManager) -> Response {
    let Some(client) = zap.client() else { return no_account() };
    match client.disconnect().await {
        Ok(None) => json_response(StatusCode::OK, json!({"ok": true, "confirmed": true})),
        Ok(Some(reason)) => {
            tracing::warn!(%reason, "zap: o WhatsApp não confirmou o logout");
            json_response(StatusCode::OK, json!({"ok": true, "confirmed": false, "warning": UNCONFIRMED_LOGOUT}))
        }
        Err(ZapError::Status { status: 409, message }) => refused(StatusCode::CONFLICT, "zap_disconnect_refused", &message),
        Err(error) => answer(Err(error)),
    }
}

/// `POST /api/zap/pause`: para o zap e mantém a sessão do WhatsApp; só o religar o sobe de novo.
async fn pause(zap: &ZapManager) -> Response {
    if let Some(response) = without_agent(zap) {
        return response;
    }
    let Ok(_guard) = zap.installer.inline() else { return busy() };
    let paused = install::pause(&zap.ctx).await;
    zap.changed.notify_one();
    ok_or_refused(paused, "pausa falhou", "não consegui pausar o zap")
}

/// `POST /api/zap/resume`: religa o zap pausado e responde quando o socket dele atende.
async fn resume(zap: &ZapManager) -> Response {
    if let Some(response) = without_agent(zap) {
        return response;
    }
    let Ok(_guard) = zap.installer.inline() else { return busy() };
    let resumed = install::resume(&zap.ctx, &|_| {}).await;
    zap.changed.notify_one();
    ok_or_refused(resumed, "religar falhou", "não consegui religar o zap")
}

/// O 409 de quem pausa ou religa sem o zap instalado ou sem a conta de agente.
fn without_agent(zap: &ZapManager) -> Option<Response> {
    if install::current(&zap.ctx.paths).is_none() {
        return Some(not_installed());
    }
    zap.local_agent().is_none().then(no_account)
}

/// Tira o serviço e o programa; os dados do zap (a sessão do WhatsApp inclusive) e o aceite ficam.
async fn uninstall(zap: &ZapManager) -> Response {
    let Ok(_guard) = zap.installer.inline() else { return busy() };
    let removed = install::uninstall(&zap.ctx).await;
    zap.changed.notify_one();
    if removed.is_ok() {
        zap.installer.forget();
    }
    ok_or_refused(removed, "remoção falhou", "não consegui remover o zap")
}

/// `POST /api/zap/call/hangup {"id"}`: desliga a ligação `id` pelo `/chamadas/desligar` do zap, que avisa o fim pela ponte
/// de áudio. O zap desliga a que estiver no ar: com outra no lugar da que a tela mostrava, sem ligação, ou com a que acabou
/// no caminho (409 do zap), é 409 `zap_no_call`.
async fn hang_up(zap: &ZapManager, body: &Value) -> Response {
    let shown = body.get("id").and_then(Value::as_str);
    if zap.live_call().is_none_or(|call| shown != Some(call.id.as_str())) {
        return no_call();
    }
    let Some(client) = zap.client() else { return no_account() };
    match client.hang_up().await {
        Ok(()) => json_response(StatusCode::OK, json!({"ok": true})),
        Err(ZapError::Status { status: 409, .. }) => no_call(),
        Err(error) => answer(Err(error)),
    }
}

/// O `{"ok":true}` da operação do zap que deu certo, ou o 500 com o código da falha.
fn ok_or_refused(done: Result<(), install::Failure>, log: &str, msg: &str) -> Response {
    match done {
        Ok(()) => json_response(StatusCode::OK, json!({"ok": true})),
        Err(failure) => {
            tracing::warn!(code = failure.code, detail = %failure.detail, "zap: {log}");
            refused(StatusCode::INTERNAL_SERVER_ERROR, failure.code, msg)
        }
    }
}

/// `PUT /api/zap/allowed {"owner","allowed","groups"}`: grava no `/conta` do zap, que já decide pela lista nova.
async fn save_allowed(zap: &ZapManager, body: &Value) -> Response {
    let Some(client) = zap.client() else { return no_account() };
    let texts = |key: &str| -> Option<Vec<String>> {
        match &body[key] {
            Value::Null => Some(Vec::new()),
            Value::Array(items) => items.iter().map(|i| i.as_str().map(str::to_owned)).collect(),
            _ => None,
        }
    };
    let (Some(owner), Some(allowed), Some(groups)) = (body["owner"].as_str(), texts("allowed"), texts("groups")) else {
        return refused(StatusCode::BAD_REQUEST, "zap_bad_request", "owner é texto; allowed e groups são listas de texto");
    };
    let wanted = Allowed { owner: owner.to_owned(), allowed, groups };
    answer(client.save_account(&wanted).await.map(allowed_json))
}

/// `GET /api/zap/chats?q=`: `{"chats": [{jid, name, number, group, participants?}]}`, só o que pode entrar na lista, sem
/// repetir conversa, na ordem do zap. `participants` só no grupo de tamanho conhecido: sem ele, a tela não mostra número.
fn chats_json(contacts: Vec<Contact>) -> Value {
    let mut seen = std::collections::HashSet::new();
    let chats: Vec<Value> = contacts
        .iter()
        .filter_map(|contact| {
            let (jid, group) = contact.chat()?;
            let number = if group { String::new() } else { jid.trim_end_matches("@s.whatsapp.net").to_owned() };
            seen.insert(jid.clone()).then(|| {
                let mut chat = json!({"jid": jid, "name": contact.name.trim(), "number": number, "group": group});
                if group && contact.participants > 0 {
                    chat["participants"] = json!(contact.participants);
                }
                chat
            })
        })
        .collect();
    json!({"chats": chats})
}

/// O valor de `name` na query do pedido; ausente é vazio.
fn query_value(request: &Request, name: &str) -> String {
    let query = request.uri().query().unwrap_or_default();
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| percent_encoding::percent_decode_str(&value.replace('+', " ")).decode_utf8_lossy().into_owned())
        .unwrap_or_default()
}

fn allowed_json(account: Allowed) -> Value {
    json!({"owner": account.owner, "allowed": account.allowed, "groups": account.groups})
}

/// O que o zap respondeu, no formato da casa: recusa dele (400) com a frase dele; fora do ar é 409.
fn answer(result: Result<Value, ZapError>) -> Response {
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err(ZapError::Unavailable { .. }) => refused(StatusCode::CONFLICT, "zap_off", "o zap do agente não está rodando"),
        Err(ZapError::Status { status, message }) if (400..500).contains(&status) => refused(StatusCode::BAD_REQUEST, "zap_refused", &message),
        Err(error) => {
            tracing::warn!(%error, "zap: pedido ao zap falhou");
            refused(StatusCode::BAD_GATEWAY, "zap_unreachable", "o zap do agente não respondeu")
        }
    }
}

fn started(zap: &ZapManager) -> Response {
    json_response(StatusCode::ACCEPTED, json!({"job": zap.installer.job()}))
}

fn elsewhere() -> Response {
    refused(StatusCode::CONFLICT, "zap_assistant_elsewhere", "o Assistente não roda nesta máquina")
}

fn not_installed() -> Response {
    refused(StatusCode::CONFLICT, "zap_not_installed", "o zap não está instalado")
}

fn no_account() -> Response {
    refused(StatusCode::CONFLICT, "zap_no_account", "a conta de agente do zap ainda não foi criada")
}

fn no_call() -> Response {
    refused(StatusCode::CONFLICT, "zap_no_call", "nenhuma ligação do número de agente em andamento")
}

fn busy() -> Response {
    refused(StatusCode::CONFLICT, "zap_busy", "outra instalação ou remoção do zap está em curso")
}

fn refused(status: StatusCode, code: &str, msg: &str) -> Response {
    detail(status, code, msg, json!({}))
}

/// Corpo JSON de objeto; vazio vale `{}`.
async fn body(request: Request) -> Result<Value, Response> {
    let raw = axum::body::to_bytes(request.into_body(), MAX_BODY).await
        .map_err(|_| refused(StatusCode::PAYLOAD_TOO_LARGE, "zap_bad_request", "corpo do pedido grande demais"))?;
    if raw.iter().all(u8::is_ascii_whitespace) {
        return Ok(json!({}));
    }
    match serde_json::from_slice::<Value>(&raw) {
        Ok(value @ Value::Object(_)) => Ok(value),
        _ => Err(refused(StatusCode::BAD_REQUEST, "zap_bad_request", "corpo do pedido deve ser um objeto JSON")),
    }
}

#[cfg(test)]
mod tests;
