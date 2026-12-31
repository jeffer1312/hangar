//! Catálogo e cache em segundo plano da frota de máquinas do dono (`~/.hangar/fleet-snapshot.json`),
//! perfil da máquina (`GET`/`PUT /api/machine/profile`) e resumo compacto para injeção nos agentes.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::body::to_bytes;
use axum::extract::rejection::PathRejection;
use axum::extract::{ConnectInfo, Path as UrlPath, Request, State};
use axum::http::{Method, StatusCode};
use axum::response::Response;
use futures_util::future::join_all;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use hangar_peer_store::client::RELAY_WRITE_TIMEOUT;
use hangar_placement::profile::{self, MachineCapabilities, MachineProfile, MachineService, normalize_machine_token};
use hangar_placement::store::SaveError;
use hangar_placement::{KnownRepo, MachineFacts};

use crate::groups::peers::{PeerClient, PeerError};
use crate::placement::facts;
use crate::routes::{AppState, owner_gate};
use crate::session_write::{BODY_LIMIT, detail_body, invalid_body, json_response, too_large};

const INITIAL_DELAY: Duration = Duration::from_secs(2);
const REFRESH_EVERY: Duration = Duration::from_secs(120);
const CACHE_TTL_SECS: i64 = 60;
const PEER_TIMEOUT: Duration = Duration::from_secs(3);
const PEER_SESSIONS_TIMEOUT: Duration = Duration::from_millis(2500);
/// O PC que o último retrato deu como fora do ar não segura a resposta dos outros; o que voltou atende dentro disto.
const OFFLINE_SESSIONS_TIMEOUT: Duration = Duration::from_millis(1200);
/// Várias telas abertas dividem a mesma leitura, em vez de cada uma chamar todos os PCs.
const SESSIONS_TTL: Duration = Duration::from_secs(3);
/// O que se repassa a uma sessão de outro PC: lista fechada, nunca um caminho que veio no pedido.
const SESSION_ACTIONS: [(&str, Method); 5] =
    [("input", Method::POST), ("select", Method::POST), ("answer", Method::POST), ("history", Method::GET), ("file", Method::GET)];
/// O que segue da query em cada leitura; o resto fica, porque a credencial de quem pede pode vir ali. O `root` do arquivo fica
/// de fora: por aqui só abre o que a conversa cita.
const HISTORY_QUERY: &[&str] = &["limit", "lite", "before", "work", "work_from", "work_to", "no_reopen"];
const FILE_QUERY: &[&str] = &["path", "w", "download"];
const HISTORY_PAGE: &str = "x-hangar-history-page";
const NOT_JSON: &str = "corpo que não é JSON";
const FILE_REQUEST_HEADERS: [&str; 3] = ["range", "if-range", "if-none-match"];
const FILE_RESPONSE_HEADERS: [&str; 12] = ["content-type", "content-length", "content-range", "content-disposition", "content-security-policy",
    "accept-ranges", "cache-control", "etag", "last-modified", "referrer-policy", "vary", "x-content-type-options"];
/// De onde o dono escreveu: sem eles, a sessão de lá esquece o aparelho dele.
const ORIGIN_HEADERS: [&str; 2] = ["x-hangar-client", "x-hangar-machine"];
const _: () = assert!(RELAY_WRITE_TIMEOUT.as_secs() > crate::routes::WRITE_GATE_WAIT.as_secs());
const MAX_PROFILE_BODY: usize = 32 * 1024;
const MAX_REPOS_SUMMARY: usize = 5;
const MAX_NOTES_SUMMARY_CHARS: usize = 90;

/// Retrato consolidado das máquinas do dono (esta + peers de `peers.json`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FleetSnapshot {
    pub updated_at: i64,
    pub local_id: String,
    pub machines: Vec<FleetMachine>,
}

/// Estado, perfil, carga, repositórios e serviços de uma máquina da frota.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FleetMachine {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_id: Option<String>,
    pub this_machine: bool,
    pub online: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<MachineProfile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mem_total: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mem_available: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_pct: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clone_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repos: Vec<KnownRepo>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub services: Vec<MachineService>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub providers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<MachineCapabilities>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Resultado da resolução de um nome/apelido de máquina.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResolveResult {
    Local,
    Peer(String),
    Ambiguous(Vec<String>),
    NotFound,
}

/// Estado do cache em memória da frota para evitar leituras bloqueantes repetidas quando ainda não há arquivo.
#[derive(Default)]
enum CacheState {
    #[default]
    Unloaded,
    Empty,
    Loaded(FleetSnapshot),
}

/// Serviço em memória + disco da frota de máquinas do dono.
#[derive(Default)]
pub struct Fleet {
    cache: RwLock<CacheState>,
    refresh_lock: tokio::sync::Mutex<()>,
    /// A última resposta de `/api/fleet/sessions`; a trava segura quem pede durante a leitura.
    sessions: tokio::sync::Mutex<Option<(Instant, Vec<u8>)>>,
}

impl Fleet {
    /// Último retrato em memória (ou carregado uma única vez do disco via `spawn_blocking`, sem tocar na rede).
    pub async fn cached(&self, hangar_dir: &Path) -> Option<FleetSnapshot> {
        {
            let guard = self.cache.read().unwrap_or_else(|e| e.into_inner());
            match &*guard {
                CacheState::Loaded(snap) => return Some(snap.clone()),
                CacheState::Empty => return None,
                CacheState::Unloaded => {}
            }
        }
        let dir = hangar_dir.to_path_buf();
        let disk = tokio::task::spawn_blocking(move || load_snapshot(&dir)).await.ok().flatten();
        let mut guard = self.cache.write().unwrap_or_else(|e| e.into_inner());
        if let CacheState::Loaded(snap) = &*guard {
            return Some(snap.clone());
        }
        *guard = match &disk {
            Some(snap) => CacheState::Loaded(snap.clone()),
            None => CacheState::Empty,
        };
        disk
    }

    /// Atualiza imediatamente o perfil da máquina local no cache em memória após um `PUT /api/machine/profile`.
    pub fn update_local_profile(&self, profile: MachineProfile) {
        let mut guard = self.cache.write().unwrap_or_else(|e| e.into_inner());
        if let CacheState::Loaded(snap) = &mut *guard
            && let Some(local) = snap.machines.iter_mut().find(|m| m.this_machine)
        {
            local.profile = (!profile.is_empty()).then_some(profile);
        }
    }

    /// Devolve o retrato recente (cache < 60 s) ou atualiza em paralelo com prazo curto por peer.
    pub async fn snapshot(&self, st: &Arc<AppState>, force_refresh: bool) -> FleetSnapshot {
        if !force_refresh
            && let Some(snap) = self.cached(&st.hangar_dir).await
            && is_fresh(&snap)
        {
            return snap;
        }
        self.refresh_inner(st, force_refresh).await
    }

    /// Atualiza a máquina local e todos os peers ativos em paralelo e persiste `~/.hangar/fleet-snapshot.json`.
    pub async fn refresh(&self, st: &Arc<AppState>) -> FleetSnapshot {
        self.refresh_inner(st, true).await
    }

    async fn refresh_inner(&self, st: &Arc<AppState>, force: bool) -> FleetSnapshot {
        let guard = self.refresh_lock.lock().await;
        let previous = self.cached(&st.hangar_dir).await;
        if !force
            && let Some(snap) = previous.as_ref()
            && is_fresh(snap)
        {
            return snap.clone();
        }
        let snap = collect_snapshot(st, previous.as_ref()).await;
        *self.cache.write().unwrap_or_else(|e| e.into_inner()) = CacheState::Loaded(snap.clone());
        let dir = st.hangar_dir.clone();
        let to_save = snap.clone();
        let _ = tokio::task::spawn_blocking(move || save_snapshot(&dir, &to_save)).await;
        drop(guard);
        // Com o retrato novo no cache (quem está fora do ar e o que cada máquina repassa), fora da trava: a próxima
        // volta não espera o índice dos agentes.
        let st = st.clone();
        tokio::spawn(async move { crate::integrations::agent_index::write(&st).await });
        snap
    }

    /// O corpo de `GET /api/fleet/sessions`: as sessões desta máquina e as de cada peer ativo.
    pub async fn sessions(&self, st: &AppState) -> Vec<u8> {
        let mut last = self.sessions.lock().await;
        if let Some((at, body)) = &*last
            && at.elapsed() < SESSIONS_TTL
        {
            return body.clone();
        }
        let body = json!({"machines": collect_sessions(st).await}).to_string().into_bytes();
        *last = Some((Instant::now(), body.clone()));
        body
    }

    /// Resolve `raw` para a máquina local ou para uma chave ativa do `peers.json` (aceita id, server_id, rótulo, apelido e grafia tolerante).
    pub async fn resolve_machine(&self, st: &Arc<AppState>, raw: &str) -> ResolveResult {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return ResolveResult::NotFound;
        }
        let local_id = st.current_server_id();
        if trimmed.eq_ignore_ascii_case("local") || (!local_id.is_empty() && trimmed == local_id) {
            return ResolveResult::Local;
        }
        let peer_keys = st.peers.addressable().await;
        if peer_keys.contains(trimmed) {
            return ResolveResult::Peer(trimmed.to_owned());
        }
        let cached = self.cached(&st.hangar_dir).await;
        if let Some(snap) = cached.as_ref() {
            let found = resolve_machine_in_active(snap, &local_id, trimmed, &peer_keys);
            if found != ResolveResult::NotFound {
                return found;
            }
            let has_unseen_peer = peer_keys
                .iter()
                .any(|k| !snap.machines.iter().any(|m| !m.this_machine && m.id == *k));
            if is_fresh(snap) && !has_unseen_peer {
                return ResolveResult::NotFound;
            }
        }
        // Cache vazio, expirado ou com peer novo ainda não sondado: atualiza uma vez antes de declarar desconhecida.
        let fresh = self.refresh_inner(st, true).await;
        let fresh_keys = st.peers.addressable().await;
        resolve_machine_in_active(&fresh, &local_id, trimmed, &fresh_keys)
    }
}

fn is_fresh(snap: &FleetSnapshot) -> bool {
    now_secs().saturating_sub(snap.updated_at) < CACHE_TTL_SECS
}

/// Tarefa periódica de atualização da frota na subida do servidor.
pub fn spawn(st: Arc<AppState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        tokio::time::sleep(INITIAL_DELAY).await;
        loop {
            let _ = st.fleet.refresh(&st).await;
            tokio::time::sleep(REFRESH_EVERY).await;
        }
    })
}

/// Caminho do cache em disco: `~/.hangar/fleet-snapshot.json`.
pub fn snapshot_path(hangar_dir: &Path) -> PathBuf {
    hangar_dir.join("fleet-snapshot.json")
}

/// Lê `~/.hangar/fleet-snapshot.json` direto do disco (sem rede; seguro para hooks de SessionStart).
pub fn load_snapshot(hangar_dir: &Path) -> Option<FleetSnapshot> {
    let raw = hangar_core::fs::read_replaced(&snapshot_path(hangar_dir)).ok()?;
    serde_json::from_slice(&raw).ok()
}

fn save_snapshot(hangar_dir: &Path, snap: &FleetSnapshot) -> std::io::Result<()> {
    std::fs::create_dir_all(hangar_dir)?;
    let bytes = serde_json::to_vec_pretty(snap).map_err(std::io::Error::other)?;
    hangar_core::fs::atomic_write(&snapshot_path(hangar_dir), &bytes)
}

/// `GET /api/fleet[?refresh=1]`: só do dono.
pub async fn fleet_route(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &req).await {
        return response;
    }
    let refresh = form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes())
        .any(|(k, v)| k == "refresh" && matches!(v.as_ref(), "1" | "true"));
    let snap = st.fleet.snapshot(&st, refresh).await;
    json_response(StatusCode::OK, json!(snap))
}

/// `GET /api/fleet/sessions`: só do dono. O CORS vai também na recusa: quem lê é uma página de outra origem.
pub async fn sessions_route(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    if let Err(mut refused) = owner_gate(&st, peer, &req).await {
        crate::routes::cors(&headers, refused.headers_mut());
        return refused;
    }
    crate::routes::json_compressed(&headers, st.fleet.sessions(&st).await).await
}

/// `POST /api/fleet/sessions/{machine}/{name}/{input|select|answer}` e `GET .../{history|file}`: só do dono. A resposta é a daquele PC;
/// o CORS vai também na recusa, como na lista.
pub async fn session_route(
    State(st): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    path: Result<UrlPath<(String, String, String)>, PathRejection>,
    req: Request,
) -> Response {
    let headers = req.headers().clone();
    let admitted = owner_gate(&st, peer, &req).await;
    let mut response = match (admitted, path) {
        (Err(refused), _) => refused,
        (Ok(_), Ok(UrlPath((machine, name, action)))) => relay(&st, &machine, &name, &action, req).await,
        (Ok(_), Err(_)) => crate::routes::not_found(&headers),
    };
    crate::routes::cors(&headers, response.headers_mut());
    if headers.contains_key(axum::http::header::ORIGIN) && response.headers().contains_key(HISTORY_PAGE) {
        response.headers_mut().insert(axum::http::header::ACCESS_CONTROL_EXPOSE_HEADERS, axum::http::HeaderValue::from_static("ETag, X-Hangar-History-Page"));
    }
    response
}

async fn relay(st: &AppState, machine: &str, name: &str, action: &str, req: Request) -> Response {
    let headers = req.headers().clone();
    let listed = SESSION_ACTIONS.iter().any(|(known, method)| *known == action && method == req.method());
    // `.` e `..` sobem no caminho mesmo codificados.
    if !listed || matches!(name, "." | "..") { return crate::routes::not_found(&headers); }
    if !other_ids(st).await.iter().any(|id| id == machine) { return machine_unknown(st, machine); }
    let path = format!("/api/sessions/{}/{action}", hangar_core::http::path_segment(name));
    if req.method() == Method::GET {
        let (keys, asked) = if action == "file" { (FILE_QUERY, picked(&headers, &FILE_REQUEST_HEADERS)) } else { (HISTORY_QUERY, Vec::new()) };
        return match st.peers.open(machine, with_query(path, &req, keys), asked).await {
            Ok(file) if action == "file" => file_response(file),
            Ok(page) => history_response(machine, &headers, page).await,
            Err((error, unsent)) => relay_refused(st, machine, action, error, unsent, true),
        };
    }
    if !crate::session_write::input::json_content_type(&headers) { return invalid_body(&headers); }
    let Ok(body) = to_bytes(req.into_body(), BODY_LIMIT).await else { return too_large(&headers) };
    let source = crate::session_write::message_source::declared_source(&headers).map_or("excluded", |source| source.as_str());
    let mut origin = vec![("x-hangar-message-source", source.to_owned())];
    origin.extend(picked(&headers, &ORIGIN_HEADERS));
    match st.peers.relay(machine, reqwest::Method::POST, &path, &origin, Some(body), BODY_LIMIT).await {
        // Página de login de uma rede no meio também responde 200.
        Ok((_, raw)) if !is_json(&raw) => relay_failed(machine, action, NOT_JSON, None, false),
        Ok((status, mut raw)) => {
            let mut response = crate::routes::json_compressed(&headers, std::mem::take(&mut *raw)).await;
            *response.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::OK);
            response
        }
        Err((error, unsent)) => relay_refused(st, machine, action, error, unsent, false),
    }
}

fn is_json(raw: &[u8]) -> bool { serde_json::from_slice::<serde::de::IgnoredAny>(raw).is_ok() }

/// O histórico com o cabeçalho que diz se aquele PC entendeu o corte: um Hangar antigo ignora `before` e devolve a cauda.
async fn history_response(machine: &str, headers: &axum::http::HeaderMap, mut page: reqwest::Response) -> Response {
    let answered = page.headers().get(HISTORY_PAGE).cloned();
    let mut raw = Vec::new();
    loop {
        match page.chunk().await {
            Ok(Some(chunk)) if raw.len() + chunk.len() <= BODY_LIMIT => raw.extend_from_slice(&chunk),
            Ok(Some(_)) => return relay_failed(machine, "history", "histórico acima do limite", None, true),
            Ok(None) => break,
            Err(error) => return relay_failed(machine, "history", &format!("a leitura caiu no meio: {}", error.without_url()), None, true),
        }
    }
    if !is_json(&raw) { return relay_failed(machine, "history", NOT_JSON, None, true); }
    let mut response = crate::routes::json_compressed(headers, raw).await;
    if let Some(value) = answered { response.headers_mut().insert(HISTORY_PAGE, value); }
    response
}

fn picked(headers: &axum::http::HeaderMap, names: &[&'static str]) -> Vec<(&'static str, String)> {
    names.iter().filter_map(|name| Some((*name, headers.get(*name)?.to_str().ok()?.to_owned()))).collect()
}

fn with_query(path: String, req: &Request, keys: &[&str]) -> String {
    let query = form_urlencoded::Serializer::new(String::new())
        .extend_pairs(form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).filter(|(key, _)| keys.contains(&key.as_ref())))
        .finish();
    if query.is_empty() { path } else { format!("{path}?{query}") }
}

/// O arquivo passa sem ser guardado aqui. Página sem política própria roda isolada da origem deste servidor: a do Hangar de lá já
/// se isola num quadro, e a de login de uma rede no meio, não.
fn file_response(file: reqwest::Response) -> Response {
    let mut response = Response::new(axum::body::Body::empty());
    *response.status_mut() = file.status();
    let headers = response.headers_mut();
    for name in FILE_RESPONSE_HEADERS {
        if let Some(value) = file.headers().get(name) { headers.insert(name, value.clone()); }
    }
    // No 304 os cabeçalhos atualizam a cópia do navegador: nada pode entrar além do que veio.
    if file.status() != StatusCode::NOT_MODIFIED {
        let kind = headers.get("content-type").and_then(|kind| kind.to_str().ok()).unwrap_or("text/html").to_ascii_lowercase();
        if !headers.contains_key("content-security-policy") && (kind.starts_with("text/html") || kind.contains("xml")) {
            headers.insert("content-security-policy", axum::http::HeaderValue::from_static("sandbox allow-scripts allow-popups"));
        }
        headers.insert("x-content-type-options", axum::http::HeaderValue::from_static("nosniff"));
    }
    *response.body_mut() = axum::body::Body::from_stream(file.bytes_stream());
    response
}

fn relay_refused(st: &AppState, machine: &str, action: &str, error: PeerError, unsent: bool, read: bool) -> Response {
    let (status, detail) = match error {
        PeerError::Unknown => return machine_unknown(st, machine),
        PeerError::Refused { status, detail } => (status, detail),
        error => return relay_failed(machine, action, &error.text(machine), None, read || unsent),
    };
    let cause = format!("HTTP {status}");
    let body = json!({"detail": detail});
    let code = body["detail"]["code"].as_str();
    // O 401, e o bloqueio por repeti-lo, são da credencial deste PC, e não da página; 3xx não é resposta do Hangar.
    let credential = status == 401 || (status == 429 && code == Some("erro_muitas_tentativas"));
    if unsent || credential || status < 400 { return relay_failed(machine, action, &cause, code, true); }
    if !read && maybe_written(action, status, &body) { return relay_failed(machine, action, &cause, code, false); }
    // Sem código, a página não teria o que mostrar.
    if status >= 500 && code.is_none() { return relay_failed(machine, action, &cause, None, true); }
    json_response(StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY), body)
}

/// A recusa de lá pode ter vindo depois da escrita: no `/input` e no `/select`, a regra "não saiu" dos apps
/// (`isInputRefusal`); no `/answer`, a de quem responde a uma filha.
fn maybe_written(action: &str, status: u16, body: &Value) -> bool {
    let detail = &body["detail"];
    let before_write = status == 503 && (detail.as_str() == Some("server_starting")
        // A autenticação indisponível (`auth::unavailable`) responde sem `code`.
        || detail["error_code"].as_str().is_some_and(|code| code.starts_with("auth_"))
        || detail["code"].as_str().is_some_and(|code| hangar_api::INPUT_REFUSED_BEFORE_WRITE.contains(&code)));
    if before_write { return false; }
    if action == "answer" { return crate::groups::link_return::answer_maybe_sent(status, body); }
    status >= 500 || status == 408 || crate::mcp::tools::unconfirmed(status, body)
}

/// `code`: o de lá, quando veio um. `repeatable`: nada chegou lá, ou era só leitura.
fn relay_failed(machine: &str, action: &str, cause: &str, code: Option<&str>, repeatable: bool) -> Response {
    let params = code.map_or_else(|| json!({}), |code| json!({"code": code}));
    tracing::warn!(code = "fleet_relay_failed", peer = machine, action, repeatable, "pedido a uma sessão de outro PC sem resposta: {cause}");
    let (status, code, msg) = if repeatable {
        (StatusCode::BAD_GATEWAY, "fleet_machine_unreachable", "não foi possível falar com esse PC; nada chegou à sessão")
    } else {
        (StatusCode::GATEWAY_TIMEOUT, "fleet_delivery_uncertain", "esse PC não confirmou, e a resposta pode ter chegado; confira a conversa antes de mandar de novo")
    };
    json_response(status, detail_body(code, msg, params))
}

fn machine_unknown(st: &AppState, machine: &str) -> Response {
    let local_id = st.current_server_id();
    let here = machine == if local_id.is_empty() { "local" } else { local_id.as_str() };
    let msg = if here { "esta é a própria máquina: use /api/sessions" } else { "esse PC não está na lista de máquinas" };
    json_response(StatusCode::NOT_FOUND, detail_body("fleet_machine_unknown", msg, json!({})))
}

/// `GET`/`PUT /api/machine/profile`: lê ou salva `~/.hangar/machine-profile.json` (só do dono).
pub async fn profile_route(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &req).await {
        return response;
    }
    let home = st.accounts.env.home.clone();
    if req.method() != Method::PUT {
        return match tokio::task::spawn_blocking(move || profile::load_profile(&home)).await {
            Ok(Ok(p)) => json_response(StatusCode::OK, json!(p)),
            _ => json_response(
                StatusCode::SERVICE_UNAVAILABLE,
                detail_body("machine_profile_unavailable", "não foi possível ler o perfil desta máquina", json!({})),
            ),
        };
    }
    let parsed = to_bytes(req.into_body(), MAX_PROFILE_BODY)
        .await
        .ok()
        .and_then(|raw| serde_json::from_slice::<MachineProfile>(&raw).ok());
    let Some(incoming) = parsed else {
        return json_response(
            StatusCode::UNPROCESSABLE_ENTITY,
            detail_body("erro_corpo_invalido", "perfil da máquina inválido", json!({})),
        );
    };
    match tokio::task::spawn_blocking(move || profile::save_profile(&home, &incoming)).await {
        Ok(Ok(saved)) => {
            st.fleet.update_local_profile(saved.clone());
            let st_refresh = st.clone();
            tokio::spawn(async move {
                let _ = st_refresh.fleet.refresh(&st_refresh).await;
            });
            json_response(StatusCode::OK, json!(saved))
        }
        Ok(Err(SaveError::Invalid(invalid))) => json_response(
            StatusCode::UNPROCESSABLE_ENTITY,
            detail_body("machine_profile_invalid", "perfil da máquina inválido", json!({"field": invalid.field})),
        ),
        _ => json_response(
            StatusCode::SERVICE_UNAVAILABLE,
            detail_body("machine_profile_unavailable", "não foi possível salvar o perfil desta máquina", json!({})),
        ),
    }
}

/// Filtra a lista de máquinas por termos (AND case-insensitive em id, perfil, SO, repos, serviços, providers e capacidades).
pub fn filter_machines(machines: &[FleetMachine], query: &str) -> Vec<FleetMachine> {
    let terms: Vec<String> = query.split_whitespace().map(str::to_lowercase).filter(|t| !t.is_empty()).collect();
    if terms.is_empty() {
        return machines.to_vec();
    }
    let norm_query = normalize_machine_token(query);
    machines
        .iter()
        .filter(|m| machine_matches(m, &terms, &norm_query))
        .cloned()
        .collect()
}

/// Indica se `cwd` é um nome curto de repositório (ex.: `acme-api` ou `acme/acme-api`), e não um caminho de arquivo.
pub fn is_short_repo_name(cwd: &str) -> bool {
    let trimmed = cwd.trim();
    !trimmed.is_empty()
        && !trimmed.starts_with('/')
        && !trimmed.starts_with('~')
        && !trimmed.starts_with('\\')
        && !trimmed.starts_with('.')
        && !is_windows_drive_path(trimmed)
}

/// Indica se `cwd` parece um caminho absoluto de outro sistema operacional (ex.: `C:\...` no Linux ou `/...` no Windows).
pub fn is_foreign_os_path(cwd: &str) -> bool {
    let trimmed = cwd.trim();
    if cfg!(windows) {
        trimmed.starts_with('/')
    } else {
        is_windows_drive_path(trimmed) || trimmed.starts_with(r"\\")
    }
}

fn is_windows_drive_path(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// Procura em `repos` a raiz do repositório cujo nome curto ou identificador de projeto bate com `name`.
pub fn find_repo_root(repos: &[KnownRepo], name: &str) -> Option<String> {
    let needle = name.trim().to_lowercase();
    if needle.is_empty() {
        return None;
    }
    repos.iter().find_map(|repo| {
        let root_norm = repo.root.replace('\\', "/");
        let leaf = root_norm.trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_lowercase();
        let proj = repo.project.0.to_lowercase();
        let proj_leaf = proj.rsplit('/').next().unwrap_or_default();
        (leaf == needle || proj == needle || proj_leaf == needle || proj.ends_with(&format!("/{needle}")))
            .then(|| repo.root.clone())
    })
}

/// Resolução pura sobre um [`FleetSnapshot`], considerando apenas a máquina local e os peers ainda presentes em `active_peers`.
pub fn resolve_machine_in_active(
    snap: &FleetSnapshot,
    local_id: &str,
    raw: &str,
    active_peers: &HashSet<String>,
) -> ResolveResult {
    let filtered = FleetSnapshot {
        updated_at: snap.updated_at,
        local_id: snap.local_id.clone(),
        machines: snap
            .machines
            .iter()
            .filter(|m| m.this_machine || active_peers.contains(&m.id))
            .cloned()
            .collect(),
    };
    resolve_machine_in(&filtered, local_id, raw)
}

/// Resolução pura sobre um [`FleetSnapshot`].
pub fn resolve_machine_in(snap: &FleetSnapshot, local_id: &str, raw: &str) -> ResolveResult {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return ResolveResult::NotFound;
    }
    if trimmed.eq_ignore_ascii_case("local") || (!local_id.is_empty() && trimmed == local_id) {
        return ResolveResult::Local;
    }
    // 1. Chave exata (`id`).
    if let Some(m) = snap.machines.iter().find(|m| m.id == trimmed) {
        return result_for(m);
    }
    // 2. `server_id` exato.
    if let Some(m) = snap.machines.iter().find(|m| m.server_id.as_deref() == Some(trimmed)) {
        return result_for(m);
    }
    // 3. Rótulo ou apelido exato (case-insensitive).
    let lower = trimmed.to_lowercase();
    let by_label: Vec<&FleetMachine> = snap
        .machines
        .iter()
        .filter(|m| {
            m.id.to_lowercase() == lower
                || m.server_id.as_deref().is_some_and(|s| s.to_lowercase() == lower)
                || m.profile.as_ref().is_some_and(|p| {
                    p.label.as_deref().is_some_and(|l| l.to_lowercase() == lower)
                        || p.aliases.iter().any(|a| a.to_lowercase() == lower)
                })
        })
        .collect();
    if let Some(resolved) = pick_unique(&by_label) {
        return resolved;
    }
    // 4. Token normalizado (`"workstation 2"` == `"workstation-02"`).
    let target_norm = normalize_machine_token(trimmed);
    if target_norm.is_empty() {
        return ResolveResult::NotFound;
    }
    let by_norm: Vec<&FleetMachine> = snap
        .machines
        .iter()
        .filter(|m| normalized_names(m).iter().any(|n| n == &target_norm))
        .collect();
    pick_unique(&by_norm).unwrap_or(ResolveResult::NotFound)
}

/// Resumo compacto da frota (~150–250 tokens) para injeção no `SessionStart` e no `who_am_i`.
/// Retorna `None` quando o usuário tem só esta máquina sem perfil nem `server_id`.
pub fn render_context_summary(snap: &FleetSnapshot) -> Option<String> {
    let local = snap.machines.iter().find(|m| m.this_machine);
    let others: Vec<&FleetMachine> = snap.machines.iter().filter(|m| !m.this_machine).collect();
    let has_local_identity = !snap.local_id.is_empty()
        || local.and_then(|m| m.profile.as_ref()).is_some_and(|p| !p.is_empty());
    if others.is_empty() && !has_local_identity {
        return None;
    }
    let mut lines = Vec::new();
    let local_name = if !snap.local_id.is_empty() {
        snap.local_id.as_str()
    } else {
        local.map_or("local", |m| m.id.as_str())
    };
    let local_os = local.and_then(|m| m.os.as_deref()).unwrap_or(std::env::consts::OS);
    let local_desc = local.and_then(|m| format_profile_brief(m.profile.as_ref()));
    let head = match local_desc {
        Some(desc) => format!("[hangar: frota] Esta máquina: {local_name} ({local_os}) — {desc}"),
        None => format!("[hangar: frota] Esta máquina: {local_name} ({local_os})"),
    };
    lines.push(head);
    if !others.is_empty() {
        lines.push("Outras máquinas do dono:".into());
        for m in &others {
            lines.push(format_peer_line(m));
        }
        lines.push(
            "Antes de perguntar em qual PC um projeto, serviço ou conversa está — ou dizer que algo não existe aqui — consulte as tools MCP `machines` (projetos, pastas, SO e notas de cada PC) e `sessions` (sessões vivas em todos os PCs). Arquivo e pasta de outro PC se leem com `remote_read` e `remote_list`, status e branch do git dele com `remote_status`, e a conversa de outra sessão com `session_read`, sem abrir sessão lá. A leitura remota alcança a home inteira de lá, inclusive o diário do Hangar (`~/.hangar/logs/diario/`): para saber por que algo falhou noutro PC, leia o diário de lá antes de abrir sessão.".into(),
        );
    }
    Some(lines.join("\n"))
}

/// Linha curta de uma máquina para `render_context_summary`.
fn format_peer_line(m: &FleetMachine) -> String {
    let state = if m.online { "online" } else { "offline" };
    let status = match m.os.as_deref() {
        Some(os) => format!("[{state}, {os}]"),
        None => format!("[{state}]"),
    };
    let mut parts = vec![format!("- {} {status}", m.id)];
    if let Some(desc) = format_profile_brief(m.profile.as_ref()) {
        parts.push(format!("({desc})"));
    }
    if !m.repos.is_empty() {
        let mut names: Vec<String> = m.repos.iter().map(repo_short_name).collect();
        names.sort();
        names.dedup();
        let shown: Vec<&str> = names.iter().take(MAX_REPOS_SUMMARY).map(String::as_str).collect();
        let extra = names.len().saturating_sub(MAX_REPOS_SUMMARY);
        let list = if extra > 0 {
            format!("repos: {} (+{extra})", shown.join(", "))
        } else {
            format!("repos: {}", shown.join(", "))
        };
        parts.push(format!("| {list}"));
    }
    if let Some(open) = m.open
        && m.online
    {
        let label = if open == 1 { "1 sessão" } else { "sessões" };
        if open == 1 {
            parts.push(format!("| {label}"));
        } else {
            parts.push(format!("| {open} {label}"));
        }
    }
    parts.join(" ")
}

fn format_profile_brief(profile: Option<&MachineProfile>) -> Option<String> {
    let p = profile?;
    let label = p.label.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let notes = p.notes.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(truncate_notes);
    match (label, notes) {
        (Some(l), Some(n)) => Some(format!("\"{l}\" — {n}")),
        (Some(l), None) => Some(format!("\"{l}\"")),
        (None, Some(n)) => Some(n),
        (None, None) => None,
    }
}

fn truncate_notes(notes: &str) -> String {
    let single_line: String = notes.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = single_line.chars();
    let taken: String = chars.by_ref().take(MAX_NOTES_SUMMARY_CHARS).collect();
    if chars.next().is_some() {
        format!("{taken}…")
    } else {
        taken
    }
}

fn repo_short_name(repo: &KnownRepo) -> String {
    let from_root = repo.root.replace('\\', "/");
    let leaf = from_root.trim_end_matches('/').rsplit('/').next().unwrap_or_default();
    if !leaf.is_empty() {
        return leaf.to_owned();
    }
    repo.project.0.rsplit('/').next().unwrap_or(&repo.project.0).to_owned()
}

fn machine_matches(m: &FleetMachine, terms: &[String], norm_query: &str) -> bool {
    if !norm_query.is_empty() && normalized_names(m).iter().any(|n| n == norm_query) {
        return true;
    }
    let mut haystack = Vec::new();
    haystack.push(m.id.to_lowercase());
    if let Some(sid) = &m.server_id {
        haystack.push(sid.to_lowercase());
    }
    if let Some(os) = &m.os {
        haystack.push(os.to_lowercase());
    }
    if let Some(arch) = &m.arch {
        haystack.push(arch.to_lowercase());
    }
    if let Some(p) = &m.profile {
        if let Some(label) = &p.label {
            haystack.push(label.to_lowercase());
        }
        for alias in &p.aliases {
            haystack.push(alias.to_lowercase());
        }
        if let Some(notes) = &p.notes {
            haystack.push(notes.to_lowercase());
        }
    }
    for repo in &m.repos {
        haystack.push(repo.project.0.to_lowercase());
        haystack.push(repo.root.to_lowercase());
    }
    for svc in &m.services {
        haystack.push(svc.name.to_lowercase());
        haystack.push(svc.cwd.to_lowercase());
        if let Some(port) = svc.port {
            haystack.push(port.to_string());
        }
    }
    for provider in &m.providers {
        haystack.push(provider.to_lowercase());
    }
    if let Some(cap) = &m.capabilities {
        if cap.desktop {
            haystack.push("desktop".into());
        }
        if cap.whatsapp {
            haystack.push("whatsapp".into());
        }
        if cap.vault_owner {
            haystack.push("vault".into());
        }
    }
    let norm_haystack = normalized_names(m);
    terms.iter().all(|term| {
        let term_norm = normalize_machine_token(term);
        haystack.iter().any(|h| h.contains(term))
            || (!term_norm.is_empty() && norm_haystack.iter().any(|n| n.contains(&term_norm)))
    })
}

fn normalized_names(m: &FleetMachine) -> Vec<String> {
    let mut out = Vec::new();
    let mut push = |raw: &str| {
        let n = normalize_machine_token(raw);
        if !n.is_empty() && !out.contains(&n) {
            out.push(n);
        }
    };
    push(&m.id);
    if let Some(sid) = &m.server_id {
        push(sid);
    }
    if let Some(p) = &m.profile {
        if let Some(label) = &p.label {
            push(label);
        }
        for alias in &p.aliases {
            push(alias);
        }
    }
    out
}

fn result_for(m: &FleetMachine) -> ResolveResult {
    if m.this_machine {
        ResolveResult::Local
    } else {
        ResolveResult::Peer(m.id.clone())
    }
}

fn pick_unique(matches: &[&FleetMachine]) -> Option<ResolveResult> {
    match matches {
        [] => None,
        [only] => Some(result_for(only)),
        many => Some(ResolveResult::Ambiguous(many.iter().map(|m| m.id.clone()).collect())),
    }
}

/// As chaves ativas do `peers.json`, sem a desta máquina.
pub(crate) async fn other_ids(st: &AppState) -> Vec<String> {
    let local_id = st.current_server_id();
    let peers = st.peers.clone();
    let keys = tokio::task::spawn_blocking(move || peers.enabled_ids()).await.unwrap_or_default();
    keys.into_iter().filter(|key| local_id.is_empty() || *key != local_id).collect()
}

/// Por que a lista de sessões de um peer não veio.
pub(crate) enum SessionsMiss {
    Failed(PeerError),
    TimedOut(Duration),
    NotAList,
}

impl SessionsMiss {
    pub(crate) fn text(&self, id: &str) -> String {
        match self {
            Self::Failed(error) => error.text(id),
            Self::TimedOut(waited) => format!("{id}: sem resposta em {} ms", waited.as_millis()),
            Self::NotAList => format!("{id}: a resposta não é uma lista de sessões"),
        }
    }
}

/// `GET /api/sessions` de cada peer, em paralelo e com prazo curto, na ordem de `ids`. `known`: o retrato que diz quem está
/// fora do ar.
pub(crate) async fn peer_sessions(peers: &PeerClient, ids: Vec<String>, known: Option<&FleetSnapshot>) -> Vec<(String, Result<Vec<Value>, SessionsMiss>)> {
    let calls = ids.into_iter().map(|id| async move {
        let off = known.is_some_and(|snap| snap.machines.iter().any(|m| m.id == id && !m.online));
        let rows = peer_rows(peers, &id, off).await;
        (id, rows)
    });
    join_all(calls).await
}

async fn peer_rows(peers: &PeerClient, id: &str, off: bool) -> Result<Vec<Value>, SessionsMiss> {
    let wait = if off { OFFLINE_SESSIONS_TIMEOUT } else { PEER_SESSIONS_TIMEOUT };
    let ask = || tokio::time::timeout(wait, peers.call(id, reqwest::Method::GET, "/api/sessions", None));
    let (mut answer, mut waited) = (ask().await, wait);
    // O caminho que não responde gasta o prazo inteiro, e o outro (o Connect) pode atender.
    if answer.is_err() && !off && peers.has_untried_path(id) {
        (answer, waited) = (ask().await, wait * 2);
    }
    match answer {
        Ok(Ok(Some(Value::Array(rows)))) => Ok(rows),
        Ok(Ok(_)) => Err(SessionsMiss::NotAList),
        Ok(Err(error)) => Err(SessionsMiss::Failed(error)),
        Err(_) => Err(SessionsMiss::TimedOut(waited)),
    }
}
/// Um PC em `GET /api/fleet/sessions`. A lista que não veio leva `error`: vazia, ela diria "nenhuma sessão".
#[derive(Serialize)]
struct MachineSessions {
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    this_machine: bool,
    online: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    sessions: Vec<Value>,
}

async fn collect_sessions(st: &AppState) -> Vec<MachineSessions> {
    let local_id = st.current_server_id();
    let (ids, known) = tokio::join!(other_ids(st), st.fleet.cached(&st.hangar_dir));
    let (local, remote) = tokio::join!(crate::list::hub::owner_rows(st), peer_sessions(&st.peers, ids, known.as_ref()));
    let mut names: HashMap<String, String> = known
        .map(|snap| snap.machines.into_iter().filter_map(|m| Some((m.id, m.profile?.label?))).collect())
        .unwrap_or_default();
    let mut entry = |id: String, this_machine: bool, rows: Result<Vec<Value>, String>| {
        let (sessions, error) = match rows {
            Ok(rows) => (rows, None),
            Err(error) => (Vec::new(), Some(error)),
        };
        MachineSessions { name: names.remove(&id), id, this_machine, online: this_machine || error.is_none(), error, sessions }
    };
    let mut machines = vec![entry(if local_id.is_empty() { "local".into() } else { local_id }, true, local)];
    machines.extend(remote.into_iter().map(|(id, rows)| {
        let rows = rows.map_err(|miss| miss.text(&id));
        entry(id, false, rows)
    }));
    machines
}

async fn collect_snapshot(st: &Arc<AppState>, previous: Option<&FleetSnapshot>) -> FleetSnapshot {
    let local_id = st.current_server_id();
    let prev_by_id: HashMap<&str, &FleetMachine> = previous
        .map(|s| s.machines.iter().map(|m| (m.id.as_str(), m)).collect())
        .unwrap_or_default();

    let local_facts = facts::local(st, None, true).await;
    let local_entry = match local_facts {
        Ok(f) => machine_from_facts(
            if local_id.is_empty() { "local".into() } else { local_id.clone() },
            true,
            Some(0),
            f,
        ),
        Err(code) => {
            let id = if local_id.is_empty() { "local".into() } else { local_id.clone() };
            let mut m = prev_by_id.get(id.as_str()).copied().cloned().unwrap_or_default();
            m.id = id;
            m.server_id = (!local_id.is_empty()).then(|| local_id.clone());
            m.this_machine = true;
            m.online = true;
            m.os = Some(std::env::consts::OS.to_owned());
            m.arch = Some(std::env::consts::ARCH.to_owned());
            m.error = Some(code.to_owned());
            m
        }
    };

    let shared_keys = other_ids(st).await;
    let remote_futures = shared_keys
        .iter()
        .cloned()
        .map(|key| {
            let prev = prev_by_id.get(key.as_str()).copied().cloned();
            let st = st.clone();
            async move { probe_peer(&st, key, prev).await }
        });
    // A lista de integrações de cada máquina vem junto com a sonda, sem somar tempo à volta.
    let (probed, shared) = tokio::join!(join_all(remote_futures), crate::integrations::remote::fetch_shared(st, &shared_keys));
    let mut remotes: Vec<FleetMachine> = probed
        .into_iter()
        .filter(|m| local_id.is_empty() || m.server_id.as_deref() != Some(local_id.as_str()))
        .collect();
    remotes.sort_by(|a, b| a.id.cmp(&b.id));

    let mut machines = Vec::with_capacity(1 + remotes.len());
    machines.push(local_entry);
    machines.extend(remotes);
    let seen: Vec<_> = machines.iter().map(crate::integrations::host::Machine::from).collect();
    let (dir, pending) = (st.hangar_dir.clone(), seen.clone());
    let _ = tokio::task::spawn_blocking(move || crate::integrations::remote::record(&dir, &seen, shared)).await;
    // O que espera uma máquina que voltou segue sem segurar a volta da frota.
    tokio::spawn(crate::integrations::sync::deliver_pending(st.clone(), pending));
    FleetSnapshot { updated_at: now_secs(), local_id, machines }
}

async fn probe_peer(st: &Arc<AppState>, key: String, previous: Option<FleetMachine>) -> FleetMachine {
    let start = Instant::now();
    let call = tokio::time::timeout(
        PEER_TIMEOUT,
        st.peers.call(&key, reqwest::Method::GET, "/api/placement/facts", None),
    )
    .await;
    let latency = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
    match call {
        Ok(Ok(Some(value))) => match serde_json::from_value::<MachineFacts>(value) {
            Ok(f) => machine_from_facts(key, false, Some(latency), f),
            Err(error) => offline_machine(key, previous, format!("resposta inválida: {error}")),
        },
        Ok(Ok(None)) => offline_machine(key, previous, "resposta vazia".into()),
        Ok(Err(error)) if error.missing_route() => {
            // Peer numa versão anterior sem `/api/placement/facts`: tenta `/api/peers/identificador`.
            match tokio::time::timeout(
                PEER_TIMEOUT,
                st.peers.call(&key, reqwest::Method::GET, "/api/peers/identificador", None),
            )
            .await
            {
                Ok(Ok(Some(val))) => {
                    let mut m = previous.unwrap_or_default();
                    m.id = key;
                    m.this_machine = false;
                    m.online = true;
                    m.latency_ms = Some(latency);
                    m.server_id = val["id"].as_str().filter(|s| !s.is_empty()).map(str::to_owned).or(m.server_id);
                    m.error = None;
                    m
                }
                Ok(Ok(None)) => offline_machine(key, previous, "resposta vazia".into()),
                Ok(Err(fallback_err)) => {
                    let reason = fallback_err.text(&key);
                    offline_machine(key, previous, reason)
                }
                Err(_) => offline_machine(key, previous, format!("sem resposta em {} s", PEER_TIMEOUT.as_secs())),
            }
        }
        Ok(Err(error)) => {
            let reason = error.text(&key);
            offline_machine(key, previous, reason)
        }
        Err(_) => offline_machine(key, previous, format!("sem resposta em {} s", PEER_TIMEOUT.as_secs())),
    }
}

fn machine_from_facts(id: String, this_machine: bool, latency_ms: Option<u64>, f: MachineFacts) -> FleetMachine {
    let server_id = (!f.server_id.is_empty()).then_some(f.server_id);
    FleetMachine {
        id,
        server_id,
        this_machine,
        online: true,
        latency_ms,
        version: (!f.version.is_empty()).then_some(f.version),
        os: f.os,
        arch: f.arch,
        profile: f.profile.filter(|p| !p.is_empty()),
        mem_total: (f.mem_total > 0).then_some(f.mem_total),
        mem_available: (f.mem_total > 0).then_some(f.mem_available),
        cpu_pct: f.cpu_pct,
        open: f.open,
        working: Some(f.working),
        clone_dir: f.clone_dir,
        repos: f.repos,
        services: f.services,
        providers: f.providers,
        capabilities: f.capabilities,
        error: None,
    }
}

/// Preserva os últimos metadados conhecidos (SO, perfil, repos, serviços) quando o peer fica offline.
fn offline_machine(id: String, previous: Option<FleetMachine>, error: String) -> FleetMachine {
    let mut m = previous.unwrap_or_default();
    m.id = id;
    m.this_machine = false;
    m.online = false;
    m.latency_ms = None;
    m.cpu_pct = None;
    m.open = None;
    m.working = None;
    m.error = Some(error);
    m
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hangar_core::project::ProjectId;

    fn sample_snapshot() -> FleetSnapshot {
        FleetSnapshot {
            updated_at: 1000,
            local_id: "laptop-main".into(),
            machines: vec![
                FleetMachine {
                    id: "laptop-main".into(),
                    server_id: Some("laptop-main".into()),
                    this_machine: true,
                    online: true,
                    os: Some("linux".into()),
                    profile: Some(MachineProfile {
                        label: Some("Notebook principal".into()),
                        aliases: vec!["note".into()],
                        notes: None,
                    }),
                    repos: vec![KnownRepo {
                        project: ProjectId("git:github.com/acme/hangar".into()),
                        root: "/home/user/projects/hangar".into(),
                    }],
                    ..Default::default()
                },
                FleetMachine {
                    id: "workstation-02".into(),
                    server_id: Some("workstation-02".into()),
                    this_machine: false,
                    online: true,
                    os: Some("windows".into()),
                    open: Some(2),
                    working: Some(1),
                    profile: Some(MachineProfile {
                        label: Some("Workstation 2".into()),
                        aliases: vec!["pc trabalho".into()],
                        notes: Some("Windows build server com GPU".into()),
                    }),
                    repos: vec![KnownRepo {
                        project: ProjectId("git:github.com/acme/acme-api".into()),
                        root: r"C:\Projects\acme-api".into(),
                    }],
                    services: vec![MachineService {
                        name: "api-svc".into(),
                        cwd: r"C:\Projects\api-svc".into(),
                        port: Some(8116),
                    }],
                    capabilities: Some(MachineCapabilities { desktop: true, whatsapp: false, vault_owner: false }),
                    ..Default::default()
                },
                FleetMachine {
                    id: "laptop-home".into(),
                    server_id: Some("laptop-home".into()),
                    this_machine: false,
                    online: false,
                    os: Some("windows".into()),
                    ..Default::default()
                },
            ],
        }
    }

    #[test]
    fn resolve_machine_matches_key_alias_label_and_human_spacing() {
        let snap = sample_snapshot();
        assert_eq!(resolve_machine_in(&snap, "laptop-main", "local"), ResolveResult::Local);
        assert_eq!(resolve_machine_in(&snap, "laptop-main", "laptop-main"), ResolveResult::Local);
        assert_eq!(resolve_machine_in(&snap, "laptop-main", "note"), ResolveResult::Local);
        assert_eq!(resolve_machine_in(&snap, "laptop-main", "workstation-02"), ResolveResult::Peer("workstation-02".into()));
        assert_eq!(resolve_machine_in(&snap, "laptop-main", "Workstation 2"), ResolveResult::Peer("workstation-02".into()));
        assert_eq!(resolve_machine_in(&snap, "laptop-main", "workstation 2"), ResolveResult::Peer("workstation-02".into()));
        assert_eq!(resolve_machine_in(&snap, "laptop-main", "pc trabalho"), ResolveResult::Peer("workstation-02".into()));
        assert_eq!(resolve_machine_in(&snap, "laptop-main", "Laptop Home"), ResolveResult::Peer("laptop-home".into()));
        assert_eq!(resolve_machine_in(&snap, "laptop-main", "desconhecido"), ResolveResult::NotFound);
    }

    #[test]
    fn resolve_machine_reports_ambiguity_when_two_machines_share_alias() {
        let mut snap = sample_snapshot();
        snap.machines[2].profile = Some(MachineProfile {
            label: None,
            aliases: vec!["pc trabalho".into()],
            notes: None,
        });
        assert_eq!(
            resolve_machine_in(&snap, "laptop-main", "pc trabalho"),
            ResolveResult::Ambiguous(vec!["workstation-02".into(), "laptop-home".into()])
        );
    }

    #[test]
    fn filter_machines_searches_repos_services_os_and_profile() {
        let snap = sample_snapshot();
        let by_repo = filter_machines(&snap.machines, "acme-api");
        assert_eq!(by_repo.len(), 1);
        assert_eq!(by_repo[0].id, "workstation-02");

        let by_service_port = filter_machines(&snap.machines, "8116");
        assert_eq!(by_service_port.len(), 1);
        assert_eq!(by_service_port[0].id, "workstation-02");

        let by_notes_and_os = filter_machines(&snap.machines, "windows gpu");
        assert_eq!(by_notes_and_os.len(), 1);
        assert_eq!(by_notes_and_os[0].id, "workstation-02");

        let by_human_name = filter_machines(&snap.machines, "workstation 2");
        assert_eq!(by_human_name.len(), 1);
        assert_eq!(by_human_name[0].id, "workstation-02");
    }

    #[test]
    fn render_context_summary_is_compact_and_skips_bare_single_machine() {
        let bare = FleetSnapshot {
            updated_at: 1,
            local_id: String::new(),
            machines: vec![FleetMachine { id: "local".into(), this_machine: true, online: true, ..Default::default() }],
        };
        assert!(render_context_summary(&bare).is_none());

        let text = render_context_summary(&sample_snapshot()).expect("summary");
        assert!(text.contains("Esta máquina: laptop-main (linux)"));
        assert!(text.contains("- workstation-02 [online, windows]"));
        assert!(text.contains("repos: acme-api"));
        assert!(text.contains("| 2 sessões"));
        assert!(text.contains("- laptop-home [offline, windows]"));
        assert!(text.contains("`machines`"));
    }

    #[test]
    fn offline_machine_preserves_last_known_repos_and_profile() {
        let snap = sample_snapshot();
        let prev = snap.machines[1].clone();
        let down = offline_machine("workstation-02".into(), Some(prev.clone()), "timeout".into());
        assert!(!down.online);
        assert_eq!(down.os, prev.os);
        assert_eq!(down.profile, prev.profile);
        assert_eq!(down.repos, prev.repos);
        assert_eq!(down.services, prev.services);
        assert!(down.open.is_none());
        assert_eq!(down.error.as_deref(), Some("timeout"));
    }

    #[test]
    fn resolve_machine_in_active_ignores_removed_peers_and_avoids_false_ambiguity() {
        let mut snap = sample_snapshot();
        snap.machines[2].profile = Some(MachineProfile {
            label: None,
            aliases: vec!["pc trabalho".into()],
            notes: None,
        });
        let only_ws2: HashSet<String> = ["workstation-02".to_owned()].into();
        assert_eq!(
            resolve_machine_in_active(&snap, "laptop-main", "pc trabalho", &only_ws2),
            ResolveResult::Peer("workstation-02".into())
        );
        assert_eq!(
            resolve_machine_in_active(&snap, "laptop-main", "laptop-home", &only_ws2),
            ResolveResult::NotFound
        );
    }

    #[tokio::test]
    async fn update_local_profile_immediately_updates_cached_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let snap = sample_snapshot();
        save_snapshot(dir.path(), &snap).unwrap();
        let fleet = Fleet::default();
        assert!(fleet.cached(dir.path()).await.is_some());
        fleet.update_local_profile(MachineProfile {
            label: Some("Novo rótulo".into()),
            aliases: vec!["dev".into()],
            notes: Some("Atualizado".into()),
        });
        let updated = fleet.cached(dir.path()).await.unwrap();
        let local = updated.machines.iter().find(|m| m.this_machine).unwrap();
        assert_eq!(local.profile.as_ref().and_then(|p| p.label.as_deref()), Some("Novo rótulo"));
        assert_eq!(resolve_machine_in(&updated, "laptop-main", "dev"), ResolveResult::Local);
    }

    #[test]
    fn short_repo_and_foreign_path_helpers_classify_inputs_cleanly() {
        assert!(is_short_repo_name("acme-api"));
        assert!(is_short_repo_name("acme/acme-api"));
        assert!(!is_short_repo_name("/home/user/acme-api"));
        assert!(!is_short_repo_name("~/acme-api"));
        assert!(!is_short_repo_name("./acme-api"));
        assert!(!is_short_repo_name(r"C:\Projects\acme-api"));
        assert!(!is_short_repo_name(r"\\server\share"));
        if !cfg!(windows) {
            assert!(is_foreign_os_path(r"C:\Projects\acme-api"));
            assert!(is_foreign_os_path(r"\\server\share"));
            assert!(!is_foreign_os_path("/home/user/acme-api"));
        }
        let snap = sample_snapshot();
        assert_eq!(find_repo_root(&snap.machines[1].repos, "acme-api").as_deref(), Some(r"C:\Projects\acme-api"));
        assert_eq!(find_repo_root(&snap.machines[1].repos, "acme/acme-api").as_deref(), Some(r"C:\Projects\acme-api"));
        assert_eq!(find_repo_root(&snap.machines[1].repos, "missing"), None);
    }
}
