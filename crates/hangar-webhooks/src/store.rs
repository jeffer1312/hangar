//! Armazenamento das pontes de webhook (`~/.hangar/webhooks.json` com permissão `0600`),
//! buffer circular em memória (50 requisições por ponte), rate limit e transmissão SSE.
use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::http::StatusCode;
use hangar_core::credentials;
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;
use tokio::sync::broadcast;

use crate::ip::parse_ip_rule;
use crate::model::{
    CAPTURE_BODY_LIMIT, CapturedRequest, CreateWebhook, DEFAULT_MAX_BODY_BYTES, MAX_BRIDGES,
    RING_CAPACITY, UpdateWebhook, WEBHOOK_PORT, WebhookError, WebhookRecord, WebhookScope,
    WebhookView, normalize_allowed_ips, normalize_methods, normalize_name, normalize_session_name,
    normalize_target_path, validate_max_body, validate_rate_limit,
};
use crate::proxy::{ForwardOutcome, forward_to_local, strip_hangar_headers};

const DEFAULT_MAIN_PORT: u16 = 8765;
const GUEST_PORT: u16 = 8766;
const CONNECT_PORT: u16 = 8768;
const PREVIEW_PORT: u16 = 8769;
const CLIPROXY_PORT: u16 = 8317;
const CADDY_HTTP_PORT: u16 = 18080;
const CADDY_HTTPS_PORT: u16 = 18443;
const BROADCAST_CAPACITY: usize = 64;
const RATE_WINDOW: Duration = Duration::from_secs(60);
/// Teto do corpo cru guardado em memória para reenvio fiel (igual ao limite padrão da ponte: 1 MiB).
const REPLAY_RAW_LIMIT: usize = DEFAULT_MAX_BODY_BYTES;

#[derive(Serialize, Deserialize)]
struct PersistedFile {
    version: u32,
    webhooks: Vec<WebhookRecord>,
}

struct StoredRequest {
    view: CapturedRequest,
    /// Corpo cru completo guardado para reenvio fiel; `None` quando o original excedeu `REPLAY_RAW_LIMIT`.
    raw_body: Option<Vec<u8>>,
}

struct BridgeRuntime {
    record: WebhookRecord,
    requests: VecDeque<StoredRequest>,
    next_seq: u64,
    total_requests: u64,
    last_status: Option<u16>,
    last_request_at_ms: Option<u64>,
    rate_hits: VecDeque<Instant>,
    events: broadcast::Sender<CapturedRequest>,
}

impl BridgeRuntime {
    fn new(record: WebhookRecord) -> Self {
        Self {
            record,
            requests: VecDeque::with_capacity(RING_CAPACITY),
            next_seq: 1,
            total_requests: 0,
            last_status: None,
            last_request_at_ms: None,
            rate_hits: VecDeque::new(),
            events: broadcast::channel(BROADCAST_CAPACITY).0,
        }
    }

    fn view(&self, hook_host: Option<&str>) -> WebhookView {
        let url = hook_host.map(|host| format!("https://{host}/{}", self.record.token));
        WebhookView {
            id: self.record.id.clone(),
            token: self.record.token.clone(),
            name: self.record.name.clone(),
            port: self.record.port,
            target_path: self.record.target_path.clone(),
            scope: self.record.scope,
            session_name: self.record.session_name.clone(),
            paused: self.record.paused,
            allowed_methods: self.record.allowed_methods.clone(),
            rate_limit_per_min: self.record.rate_limit_per_min,
            max_body_bytes: self.record.max_body_bytes,
            allowed_ips: self.record.allowed_ips.clone(),
            url,
            request_count: self.total_requests,
            last_status: self.last_status,
            last_request_at_ms: self.last_request_at_ms,
            created_at: self.record.created_at,
            updated_at: self.record.updated_at,
        }
    }

    fn push_request(&mut self, mut captured: CapturedRequest, raw_body: Option<Vec<u8>>) -> CapturedRequest {
        let seq = self.next_seq;
        self.next_seq += 1;
        captured.id = format!("req_{seq:04}");
        self.total_requests += 1;
        self.last_status = captured.status;
        self.last_request_at_ms = Some(captured.received_at_ms);
        if self.requests.len() >= RING_CAPACITY {
            self.requests.pop_back();
        }
        self.requests.push_front(StoredRequest { view: captured.clone(), raw_body });
        let _ = self.events.send(captured.clone());
        captured
    }

    fn check_rate_limit(&mut self, now: Instant) -> bool {
        let Some(limit) = self.record.rate_limit_per_min else {
            return true;
        };
        while let Some(&front) = self.rate_hits.front() {
            if now.duration_since(front) >= RATE_WINDOW {
                self.rate_hits.pop_front();
            } else {
                break;
            }
        }
        if self.rate_hits.len() >= limit as usize {
            return false;
        }
        self.rate_hits.push_back(now);
        true
    }
}

struct Inner {
    order: Vec<String>,
    bridges: HashMap<String, BridgeRuntime>,
    hook_host: Option<String>,
    /// Quando o arquivo `webhooks.json` existia mas falhou ao ler na abertura, bloqueia gravações
    /// para não sobrescrever pontes existentes com um estado vazio.
    store_unreadable: Option<String>,
    /// Geração monotônica incrementada a cada fechamento de sessão para coordenar criação assíncrona.
    session_close_gen: HashMap<String, u64>,
}

/// Gerenciador de pontes de webhook (estado persistido + ring buffer em memória + listener `8770`).
pub struct Webhooks {
    file: Option<PathBuf>,
    reserved: Mutex<HashSet<u16>>,
    inner: Mutex<Inner>,
}

impl Default for Webhooks {
    fn default() -> Self {
        Self::in_memory()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn new_id() -> String {
    let raw = credentials::token();
    let short: String = raw.chars().take(12).collect();
    format!("whid_{short}")
}

fn new_token() -> String {
    format!("wh_{}", credentials::token())
}

fn default_reserved_ports() -> HashSet<u16> {
    [
        DEFAULT_MAIN_PORT,
        GUEST_PORT,
        CONNECT_PORT,
        PREVIEW_PORT,
        WEBHOOK_PORT,
        CLIPROXY_PORT,
        CADDY_HTTP_PORT,
        CADDY_HTTPS_PORT,
    ]
    .into_iter()
    .collect()
}

fn write_persisted(path: &Path, records: &[WebhookRecord]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let payload = PersistedFile { version: 1, webhooks: records.to_vec() };
    let bytes = serde_json::to_vec_pretty(&payload).map_err(io::Error::other)?;
    hangar_core::fs::atomic_write(path, &bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(windows)]
    {
        let _ = hangar_core::private_acl::restrict_path(path, "");
    }
    Ok(())
}

fn read_persisted(path: &Path) -> Result<Vec<WebhookRecord>, String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => {
            tracing::warn!(code = "webhooks_store_unreadable", kind = ?err.kind(), "não consegui ler webhooks.json");
            return Err(format!("não consegui ler webhooks.json: {err}"));
        }
    };
    match serde_json::from_slice::<PersistedFile>(&bytes) {
        Ok(parsed) => Ok(parsed
            .webhooks
            .into_iter()
            .filter(|rec| rec.scope == WebhookScope::Machine && !rec.id.is_empty() && !rec.token.is_empty())
            .collect()),
        Err(err) => {
            tracing::warn!(code = "webhooks_store_unreadable", "conteúdo inválido em webhooks.json");
            Err(format!("conteúdo inválido em webhooks.json: {err}"))
        }
    }
}

impl Webhooks {
    /// Instância somente em memória (útil para testes).
    pub fn in_memory() -> Self {
        Self {
            file: None,
            reserved: Mutex::new(default_reserved_ports()),
            inner: Mutex::new(Inner {
                order: Vec::new(),
                bridges: HashMap::new(),
                hook_host: None,
                store_unreadable: None,
                session_close_gen: HashMap::new(),
            }),
        }
    }

    /// Carrega pontes fixas da máquina a partir de `file` (ex.: `~/.hangar/webhooks.json`).
    pub fn open(file: PathBuf) -> Self {
        let (records, store_unreadable) = match read_persisted(&file) {
            Ok(records) => (records, None),
            Err(reason) => (Vec::new(), Some(reason)),
        };
        let mut order = Vec::with_capacity(records.len());
        let mut bridges = HashMap::with_capacity(records.len());
        for record in records {
            order.push(record.id.clone());
            bridges.insert(record.id.clone(), BridgeRuntime::new(record));
        }
        Self {
            file: Some(file),
            reserved: Mutex::new(default_reserved_ports()),
            inner: Mutex::new(Inner {
                order,
                bridges,
                hook_host: None,
                store_unreadable,
                session_close_gen: HashMap::new(),
            }),
        }
    }

    /// Registra portas dinâmicas deste servidor (ex.: porta principal customizada ou porta do plugin).
    pub fn reserve(&self, ports: impl IntoIterator<Item = u16>) {
        lock(&self.reserved).extend(ports);
    }

    pub fn refused_port(&self, port: u16) -> bool {
        port == 0 || lock(&self.reserved).contains(&port)
    }

    /// Atualiza o host público `--hook` ativo (ou `None` quando o Connect é desligado).
    pub fn set_hook_host(&self, host: Option<String>) {
        lock(&self.inner).hook_host = host;
    }

    pub fn hook_host(&self) -> Option<String> {
        lock(&self.inner).hook_host.clone()
    }

    fn persist_locked(&self, inner: &Inner) -> Result<(), WebhookError> {
        let Some(path) = &self.file else {
            return Ok(());
        };
        if let Some(reason) = &inner.store_unreadable {
            return Err(WebhookError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "erro_webhook_armazenamento",
                format!("o arquivo de webhooks não pôde ser lido na inicialização e foi protegido contra sobrescrita ({reason})"),
            ));
        }
        let machine_records: Vec<WebhookRecord> = inner
            .order
            .iter()
            .filter_map(|id| inner.bridges.get(id))
            .filter(|rt| rt.record.scope == WebhookScope::Machine)
            .map(|rt| rt.record.clone())
            .collect();
        write_persisted(path, &machine_records).map_err(|cause| {
            tracing::warn!(code = "webhooks_store_write_failed", "não consegui gravar webhooks.json: {cause}");
            WebhookError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "erro_webhook_salvar",
                "não consegui salvar as pontes de webhook",
            )
        })
    }

    pub fn list(&self) -> Vec<WebhookView> {
        let inner = lock(&self.inner);
        let host = inner.hook_host.as_deref();
        inner
            .order
            .iter()
            .filter_map(|id| inner.bridges.get(id))
            .map(|rt| rt.view(host))
            .collect()
    }

    pub fn get(&self, id: &str) -> Option<WebhookView> {
        let inner = lock(&self.inner);
        let host = inner.hook_host.as_deref();
        inner.bridges.get(id).map(|rt| rt.view(host))
    }

    /// Valida os campos de criação sem gravar nem publicar o host `--hook` no Connect.
    pub fn validate_create(&self, input: &CreateWebhook) -> Result<(), WebhookError> {
        if self.refused_port(input.port) {
            return Err(WebhookError::invalid(
                "erro_webhook_porta_reservada",
                "essa porta é reservada pelo próprio Hangar",
            ));
        }
        let _ = normalize_name(&input.name)?;
        let _ = normalize_target_path(&input.target_path)?;
        let _ = normalize_session_name(input.scope, input.session_name.as_deref())?;
        let _ = normalize_methods(&input.allowed_methods)?;
        let _ = validate_rate_limit(input.rate_limit_per_min)?;
        let _ = validate_max_body(input.max_body_bytes.unwrap_or(DEFAULT_MAX_BODY_BYTES))?;
        let _ = normalize_allowed_ips(&input.allowed_ips)?;
        let inner = lock(&self.inner);
        if input.scope == WebhookScope::Machine
            && let Some(reason) = &inner.store_unreadable
        {
            return Err(WebhookError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "erro_webhook_armazenamento",
                format!("o arquivo de webhooks não pôde ser lido na inicialização e foi protegido contra sobrescrita ({reason})"),
            ));
        }
        if inner.bridges.len() >= MAX_BRIDGES {
            return Err(WebhookError::new(
                StatusCode::CONFLICT,
                "erro_webhook_limite_pontes",
                format!("limite de {MAX_BRIDGES} pontes de webhook atingido"),
            ));
        }
        Ok(())
    }

    /// Geração atual de fechamento da sessão; permite detectar se a sessão encerrou durante uma operação assíncrona.
    pub fn session_close_generation(&self, session_name: &str) -> u64 {
        lock(&self.inner).session_close_gen.get(session_name).copied().unwrap_or(0)
    }

    pub fn create(&self, input: CreateWebhook) -> Result<WebhookView, WebhookError> {
        self.create_checked(input, None)
    }

    /// Cria uma ponte conferindo atomicamente se a sessão (em `scope="session"`) não fechou desde `expected_session_gen`.
    pub fn create_checked(&self, input: CreateWebhook, expected_session_gen: Option<u64>) -> Result<WebhookView, WebhookError> {
        if self.refused_port(input.port) {
            return Err(WebhookError::invalid(
                "erro_webhook_porta_reservada",
                "essa porta é reservada pelo próprio Hangar",
            ));
        }
        let name = normalize_name(&input.name)?;
        let target_path = normalize_target_path(&input.target_path)?;
        let session_name = normalize_session_name(input.scope, input.session_name.as_deref())?;
        let allowed_methods = normalize_methods(&input.allowed_methods)?;
        let rate_limit_per_min = validate_rate_limit(input.rate_limit_per_min)?;
        let max_body_bytes = validate_max_body(input.max_body_bytes.unwrap_or(DEFAULT_MAX_BODY_BYTES))?;
        let allowed_ips = normalize_allowed_ips(&input.allowed_ips)?;
        let now = now_secs();
        let record = WebhookRecord {
            id: new_id(),
            token: new_token(),
            name,
            port: input.port,
            target_path,
            scope: input.scope,
            session_name,
            paused: false,
            allowed_methods,
            rate_limit_per_min,
            max_body_bytes,
            allowed_ips,
            created_at: now,
            updated_at: now,
        };
        let mut inner = lock(&self.inner);
        if record.scope == WebhookScope::Session
            && let (Some(expected), Some(sess)) = (expected_session_gen, record.session_name.as_deref())
            && inner.session_close_gen.get(sess).copied().unwrap_or(0) != expected
        {
            return Err(WebhookError::new(
                StatusCode::CONFLICT,
                "erro_webhook_sessao_encerrada",
                "a sessão foi encerrada antes de a ponte de webhook ser criada",
            ));
        }
        if inner.bridges.len() >= MAX_BRIDGES {
            return Err(WebhookError::new(
                StatusCode::CONFLICT,
                "erro_webhook_limite_pontes",
                format!("limite de {MAX_BRIDGES} pontes de webhook atingido"),
            ));
        }
        let id = record.id.clone();
        let persist = record.scope == WebhookScope::Machine;
        inner.order.push(id.clone());
        inner.bridges.insert(id.clone(), BridgeRuntime::new(record));
        if persist && let Err(err) = self.persist_locked(&inner) {
            inner.bridges.remove(&id);
            inner.order.retain(|item| item != &id);
            return Err(err);
        }
        let host = inner.hook_host.as_deref();
        Ok(inner.bridges[&id].view(host))
    }

    pub fn update(&self, id: &str, patch: UpdateWebhook) -> Result<WebhookView, WebhookError> {
        if let Some(port) = patch.port
            && self.refused_port(port)
        {
            return Err(WebhookError::invalid(
                "erro_webhook_porta_reservada",
                "essa porta é reservada pelo próprio Hangar",
            ));
        }
        let name = patch.name.as_deref().map(normalize_name).transpose()?;
        let target_path = patch.target_path.as_deref().map(normalize_target_path).transpose()?;
        let allowed_methods = patch.allowed_methods.as_deref().map(normalize_methods).transpose()?;
        let rate_limit_per_min = patch.rate_limit_per_min.map(validate_rate_limit).transpose()?;
        let max_body_bytes = patch.max_body_bytes.map(validate_max_body).transpose()?;
        let allowed_ips = patch.allowed_ips.as_deref().map(normalize_allowed_ips).transpose()?;

        let mut inner = lock(&self.inner);
        let Some(rt) = inner.bridges.get_mut(id) else {
            return Err(WebhookError::not_found("erro_webhook_nao_encontrado", "webhook não encontrado"));
        };
        let backup = rt.record.clone();
        if let Some(name) = name {
            rt.record.name = name;
        }
        if let Some(port) = patch.port {
            rt.record.port = port;
        }
        if let Some(target_path) = target_path {
            rt.record.target_path = target_path;
        }
        if let Some(paused) = patch.paused {
            rt.record.paused = paused;
        }
        if let Some(allowed_methods) = allowed_methods {
            rt.record.allowed_methods = allowed_methods;
        }
        if let Some(rate_limit_per_min) = rate_limit_per_min {
            rt.record.rate_limit_per_min = rate_limit_per_min;
        }
        if let Some(max_body_bytes) = max_body_bytes {
            rt.record.max_body_bytes = max_body_bytes;
        }
        if let Some(allowed_ips) = allowed_ips {
            rt.record.allowed_ips = allowed_ips;
        }
        rt.record.updated_at = now_secs();
        let persist = rt.record.scope == WebhookScope::Machine;
        if persist && let Err(err) = self.persist_locked(&inner) {
            if let Some(rt) = inner.bridges.get_mut(id) {
                rt.record = backup;
            }
            return Err(err);
        }
        let host = inner.hook_host.as_deref();
        Ok(inner.bridges[id].view(host))
    }

    pub fn set_paused(&self, id: &str, paused: bool) -> Result<WebhookView, WebhookError> {
        self.update(id, UpdateWebhook { paused: Some(paused), ..UpdateWebhook::default() })
    }

    /// Troca o token da URL em tempo imediato, invalidando a URL antiga sem derrubar o inspetor.
    pub fn rotate(&self, id: &str) -> Result<WebhookView, WebhookError> {
        let mut inner = lock(&self.inner);
        let Some(rt) = inner.bridges.get_mut(id) else {
            return Err(WebhookError::not_found("erro_webhook_nao_encontrado", "webhook não encontrado"));
        };
        let backup = rt.record.clone();
        rt.record.token = new_token();
        rt.record.updated_at = now_secs();
        let persist = rt.record.scope == WebhookScope::Machine;
        if persist && let Err(err) = self.persist_locked(&inner) {
            if let Some(rt) = inner.bridges.get_mut(id) {
                rt.record = backup;
            }
            return Err(err);
        }
        let host = inner.hook_host.as_deref();
        Ok(inner.bridges[id].view(host))
    }

    pub fn delete(&self, id: &str) -> Result<(), WebhookError> {
        let mut inner = lock(&self.inner);
        let Some(removed) = inner.bridges.remove(id) else {
            return Err(WebhookError::not_found("erro_webhook_nao_encontrado", "webhook não encontrado"));
        };
        let pos = inner.order.iter().position(|item| item == id);
        if let Some(idx) = pos {
            inner.order.remove(idx);
        }
        if removed.record.scope == WebhookScope::Machine
            && let Err(err) = self.persist_locked(&inner)
        {
            inner.bridges.insert(id.to_owned(), removed);
            if let Some(idx) = pos {
                inner.order.insert(idx, id.to_owned());
            }
            return Err(err);
        }
        Ok(())
    }

    /// Remove todas as pontes ligadas a uma sessão que acabou de fechar e avança a geração de fechamento.
    pub fn remove_for_session(&self, session_name: &str) -> usize {
        let mut inner = lock(&self.inner);
        let entry = inner.session_close_gen.entry(session_name.to_owned()).or_insert(0);
        *entry = entry.wrapping_add(1);
        let to_remove: Vec<String> = inner
            .bridges
            .values()
            .filter(|rt| rt.record.scope == WebhookScope::Session && rt.record.session_name.as_deref() == Some(session_name))
            .map(|rt| rt.record.id.clone())
            .collect();
        for id in &to_remove {
            inner.bridges.remove(id);
        }
        if !to_remove.is_empty() {
            inner.order.retain(|id| !to_remove.contains(id));
        }
        to_remove.len()
    }

    pub fn requests(&self, id: &str, limit: Option<usize>) -> Result<Vec<CapturedRequest>, WebhookError> {
        let inner = lock(&self.inner);
        let Some(rt) = inner.bridges.get(id) else {
            return Err(WebhookError::not_found("erro_webhook_nao_encontrado", "webhook não encontrado"));
        };
        let cap = limit.unwrap_or(RING_CAPACITY).min(RING_CAPACITY);
        Ok(rt.requests.iter().take(cap).map(|entry| entry.view.clone()).collect())
    }

    pub fn clear_requests(&self, id: &str) -> Result<(), WebhookError> {
        let mut inner = lock(&self.inner);
        let Some(rt) = inner.bridges.get_mut(id) else {
            return Err(WebhookError::not_found("erro_webhook_nao_encontrado", "webhook não encontrado"));
        };
        rt.requests.clear();
        Ok(())
    }

    pub fn subscribe(&self, id: &str) -> Result<broadcast::Receiver<CapturedRequest>, WebhookError> {
        let inner = lock(&self.inner);
        let Some(rt) = inner.bridges.get(id) else {
            return Err(WebhookError::not_found("erro_webhook_nao_encontrado", "webhook não encontrado"));
        };
        Ok(rt.events.subscribe())
    }

    /// Reenvia uma requisição capturada exatamente com método, cabeçalhos e corpo cru originais
    /// para `127.0.0.1:<porta atual>`, registrando uma nova entrada marcada como `is_replay: true`.
    pub async fn replay(&self, webhook_id: &str, request_id: &str) -> Result<CapturedRequest, WebhookError> {
        let (port, target_path, orig_view, raw_body) = {
            let inner = lock(&self.inner);
            let Some(rt) = inner.bridges.get(webhook_id) else {
                return Err(WebhookError::not_found("erro_webhook_nao_encontrado", "webhook não encontrado"));
            };
            let Some(entry) = rt.requests.iter().find(|r| r.view.id == request_id) else {
                return Err(WebhookError::not_found("erro_webhook_requisicao_nao_encontrada", "requisição não encontrada no inspetor"));
            };
            let Some(raw) = entry.raw_body.clone() else {
                return Err(WebhookError::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "erro_webhook_corpo_truncado",
                    "o corpo original excedeu o limite guardado em memória e não pode ser reenviado sem alterar a assinatura",
                ));
            };
            (rt.record.port, rt.record.target_path.clone(), entry.view.clone(), raw)
        };

        if self.refused_port(port) {
            return Err(WebhookError::invalid("erro_webhook_porta_reservada", "essa porta é reservada pelo próprio Hangar"));
        }

        let mut header_map = axum::http::HeaderMap::new();
        for (name, value) in &orig_view.request_headers {
            if let (Ok(hname), Ok(hval)) = (
                axum::http::header::HeaderName::from_bytes(name.as_bytes()),
                axum::http::HeaderValue::from_str(value),
            ) {
                header_map.append(hname, hval);
            }
        }
        strip_hangar_headers(&mut header_map);

        let method = axum::http::Method::from_bytes(orig_view.method.as_bytes()).map_err(|_| {
            WebhookError::invalid("erro_webhook_metodo_invalido", "método HTTP inválido para reenvio")
        })?;
        let started = Instant::now();
        let received_at_ms = now_ms();
        let outcome = forward_to_local(
            port,
            &target_path,
            &orig_view.subpath,
            orig_view.query.as_deref(),
            method,
            &header_map,
            raw_body.clone(),
        )
        .await;
        let duration_ms = started.elapsed().as_millis() as u64;
        let target_url = build_target_url(port, &target_path, &orig_view.subpath, orig_view.query.as_deref());
        let captured = build_captured(
            webhook_id,
            received_at_ms,
            &orig_view.method,
            &orig_view.subpath,
            orig_view.query.clone(),
            target_url,
            orig_view.source_ip.clone(),
            duration_ms,
            true,
            Some(orig_view.id.clone()),
            orig_view.request_headers,
            &raw_body,
            orig_view.request_body_truncated,
            orig_view.request_size,
            outcome,
        );
        Ok(self.record_capture(webhook_id, captured, raw_body))
    }

    pub(crate) fn match_token(&self, token: &str) -> Option<MatchedBridge> {
        let mut inner = lock(&self.inner);
        let mut matched_id: Option<String> = None;
        for (id, rt) in &inner.bridges {
            let eq: bool = rt.record.token.as_bytes().ct_eq(token.as_bytes()).into();
            if eq {
                matched_id = Some(id.clone());
            }
        }
        let id = matched_id?;
        let rt = inner.bridges.get_mut(&id)?;
        let allowed_ips = rt.record.allowed_ips.iter().filter_map(|raw| parse_ip_rule(raw)).collect();
        Some(MatchedBridge {
            id,
            port: rt.record.port,
            target_path: rt.record.target_path.clone(),
            paused: rt.record.paused,
            allowed_methods: rt.record.allowed_methods.clone(),
            max_body_bytes: rt.record.max_body_bytes,
            allowed_ips,
        })
    }

    pub(crate) fn check_rate(&self, webhook_id: &str) -> bool {
        let mut inner = lock(&self.inner);
        inner.bridges.get_mut(webhook_id).is_some_and(|rt| rt.check_rate_limit(Instant::now()))
    }

    pub(crate) fn record_capture(
        &self,
        webhook_id: &str,
        captured: CapturedRequest,
        raw_body: Vec<u8>,
    ) -> CapturedRequest {
        let mut inner = lock(&self.inner);
        let stored_raw = if raw_body.len() > REPLAY_RAW_LIMIT { None } else { Some(raw_body) };
        if let Some(rt) = inner.bridges.get_mut(webhook_id) {
            rt.push_request(captured, stored_raw)
        } else {
            captured
        }
    }
}

pub(crate) struct MatchedBridge {
    pub id: String,
    pub port: u16,
    pub target_path: String,
    pub paused: bool,
    pub allowed_methods: Vec<String>,
    pub max_body_bytes: usize,
    pub allowed_ips: Vec<crate::ip::IpRule>,
}

pub(crate) fn build_target_url(port: u16, target_path: &str, subpath: &str, query: Option<&str>) -> String {
    let joined = join_local_path(target_path, subpath);
    match query {
        Some(q) if !q.is_empty() => format!("http://127.0.0.1:{port}{joined}?{q}"),
        _ => format!("http://127.0.0.1:{port}{joined}"),
    }
}

pub(crate) fn join_local_path(target_path: &str, subpath: &str) -> String {
    let prefix = target_path.trim_end_matches('/');
    let suffix = if subpath.is_empty() || subpath == "/" {
        ""
    } else if subpath.starts_with('/') {
        subpath
    } else {
        return if prefix.is_empty() { format!("/{subpath}") } else { format!("{prefix}/{subpath}") };
    };
    let joined = format!("{prefix}{suffix}");
    if joined.is_empty() { "/".to_owned() } else { joined }
}

pub(crate) fn decode_body_preview(raw: &[u8]) -> (String, bool, bool) {
    let truncated = raw.len() > CAPTURE_BODY_LIMIT;
    let slice = if truncated { &raw[..CAPTURE_BODY_LIMIT] } else { raw };
    if slice.is_empty() {
        return (String::new(), false, truncated);
    }
    match std::str::from_utf8(slice) {
        Ok(text) if !text.bytes().any(|b| b == 0) => (text.to_owned(), false, truncated),
        _ => {
            use base64::Engine;
            (base64::engine::general_purpose::STANDARD.encode(slice), true, truncated)
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_captured(
    webhook_id: &str,
    received_at_ms: u64,
    method: &str,
    subpath: &str,
    query: Option<String>,
    target_url: String,
    source_ip: Option<String>,
    duration_ms: u64,
    is_replay: bool,
    replay_of: Option<String>,
    request_headers: Vec<(String, String)>,
    request_raw: &[u8],
    force_req_truncated: bool,
    request_size: usize,
    outcome: ForwardOutcome,
) -> CapturedRequest {
    let (request_body, request_body_is_binary, req_trunc) = decode_body_preview(request_raw);
    let (status, error, response_headers, response_body, response_body_is_binary, response_body_truncated, response_size) =
        match outcome {
            ForwardOutcome::Response { status, headers, body } => {
                let size = body.len();
                let (preview, is_bin, trunc) = decode_body_preview(&body);
                (Some(status.as_u16()), None, headers, preview, is_bin, trunc, size)
            }
            ForwardOutcome::BadGateway(msg) => (Some(StatusCode::BAD_GATEWAY.as_u16()), Some(msg), Vec::new(), String::new(), false, false, 0),
            ForwardOutcome::GatewayTimeout(msg) => (Some(StatusCode::GATEWAY_TIMEOUT.as_u16()), Some(msg), Vec::new(), String::new(), false, false, 0),
        };
    CapturedRequest {
        id: String::new(),
        webhook_id: webhook_id.to_owned(),
        received_at_ms,
        method: method.to_owned(),
        subpath: subpath.to_owned(),
        query,
        target_url,
        source_ip,
        status,
        error,
        duration_ms,
        is_replay,
        replay_of,
        request_headers,
        request_body,
        request_body_is_binary,
        request_body_truncated: force_req_truncated || req_trunc,
        request_size,
        response_headers,
        response_body,
        response_body_is_binary,
        response_body_truncated,
        response_size,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ip::parse_ip_rule;
    use std::net::IpAddr;

    #[test]
    fn ipv4_mapped_cidr_converts_prefix() {
        let rule = parse_ip_rule("::ffff:192.0.2.1/128").expect("deve aceitar IPv4 mapeado /128");
        assert!(rule.matches("192.0.2.1".parse::<IpAddr>().unwrap()));
        assert!(!rule.matches("192.0.2.2".parse::<IpAddr>().unwrap()));
        let net = parse_ip_rule("::ffff:192.0.2.0/120").expect("deve aceitar /120 como /24");
        assert!(net.matches("192.0.2.99".parse::<IpAddr>().unwrap()));
        assert!(parse_ip_rule("::ffff:192.0.2.1/64").is_none());
    }

    #[test]
    fn update_rate_limit_distinguishes_absent_null_and_value() {
        let store = Webhooks::in_memory();
        let created = store
            .create(CreateWebhook {
                name: "Limite".to_owned(),
                port: 3456,
                target_path: String::new(),
                scope: WebhookScope::Machine,
                session_name: None,
                allowed_methods: Vec::new(),
                rate_limit_per_min: Some(10),
                max_body_bytes: None,
                allowed_ips: Vec::new(),
            })
            .unwrap();
        assert_eq!(created.rate_limit_per_min, Some(10));

        // Campo ausente mantém o limite
        let absent: UpdateWebhook = serde_json::from_str(r#"{"name":"Limite 2"}"#).unwrap();
        let kept = store.update(&created.id, absent).unwrap();
        assert_eq!(kept.rate_limit_per_min, Some(10));

        // Campo null remove o limite
        let clear: UpdateWebhook = serde_json::from_str(r#"{"rate_limit_per_min":null}"#).unwrap();
        let cleared = store.update(&created.id, clear).unwrap();
        assert_eq!(cleared.rate_limit_per_min, None);

        // Valor numérico define o novo limite
        let set: UpdateWebhook = serde_json::from_str(r#"{"rate_limit_per_min":25}"#).unwrap();
        let updated = store.update(&created.id, set).unwrap();
        assert_eq!(updated.rate_limit_per_min, Some(25));
    }

    #[test]
    fn unreadable_store_blocks_writes_without_overwriting() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("webhooks.json");
        std::fs::write(&path, b"{corrompido").unwrap();
        let store = Webhooks::open(path.clone());
        let input = CreateWebhook {
            name: "Nova".to_owned(),
            port: 3457,
            target_path: String::new(),
            scope: WebhookScope::Machine,
            session_name: None,
            allowed_methods: Vec::new(),
            rate_limit_per_min: None,
            max_body_bytes: None,
            allowed_ips: Vec::new(),
        };
        assert_eq!(store.validate_create(&input).unwrap_err().code, "erro_webhook_armazenamento");
        let err = store.create(input).unwrap_err();
        assert_eq!(err.code, "erro_webhook_armazenamento");
        assert_eq!(std::fs::read(&path).unwrap(), b"{corrompido");
    }

    #[test]
    fn session_create_refuses_when_session_closed_mid_flight() {
        let store = Webhooks::in_memory();
        let close_gen = store.session_close_generation("sess-a");
        store.remove_for_session("sess-a");
        let err = store
            .create_checked(
                CreateWebhook {
                    name: "Sessão".to_owned(),
                    port: 3458,
                    target_path: String::new(),
                    scope: WebhookScope::Session,
                    session_name: Some("sess-a".to_owned()),
                    allowed_methods: Vec::new(),
                    rate_limit_per_min: None,
                    max_body_bytes: None,
                    allowed_ips: Vec::new(),
                },
                Some(close_gen),
            )
            .unwrap_err();
        assert_eq!(err.code, "erro_webhook_sessao_encerrada");
    }

    #[tokio::test]
    async fn replay_refuses_truncated_raw_body() {
        let store = Webhooks::in_memory();
        let created = store
            .create(CreateWebhook {
                name: "Grande".to_owned(),
                port: 3459,
                target_path: String::new(),
                scope: WebhookScope::Machine,
                session_name: None,
                allowed_methods: Vec::new(),
                rate_limit_per_min: None,
                max_body_bytes: Some(2 * 1024 * 1024),
                allowed_ips: Vec::new(),
            })
            .unwrap();
        let oversized = vec![b'x'; REPLAY_RAW_LIMIT + 1];
        let captured = build_captured(
            &created.id,
            1_700_000_000_000,
            "POST",
            "/big",
            None,
            "http://127.0.0.1:3459/big".to_owned(),
            None,
            5,
            false,
            None,
            Vec::new(),
            &oversized,
            false,
            oversized.len(),
            ForwardOutcome::BadGateway("fechada".to_owned()),
        );
        let saved = store.record_capture(&created.id, captured, oversized);
        let err = store.replay(&created.id, &saved.id).await.unwrap_err();
        assert_eq!(err.code, "erro_webhook_corpo_truncado");
    }
}
