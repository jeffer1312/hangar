//! Motor sob demanda de widgets da Central (Beta) no servidor Rust (#835, #837, #838, #839):
//! - Cache em memória + disco (`~/.hangar/central-widgets-cache.json`) com TTL por widget;
//! - Nenhuma consulta em segundo plano quando a Central está fechada;
//! - Single-flight por chave via canal `watch` com guarda `Drop` (cancel-safe);
//! - Integração com conectores externos que declaram a capacidade `central_widgets`.
pub mod github_activity;
pub mod github_trending;
pub mod gitlab_activity;
pub mod kubernetes;

use axum::Router;
use axum::body::to_bytes;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{Method, StatusCode};
use axum::response::Response;
use chrono::Utc;
use hangar_api::central::{
    CentralConfigPatch, CentralWidgetsResponse, WidgetSnapshot, WidgetStatus,
};
use hangar_connectors::central_widgets::CAPABILITY as WIDGETS_CAP;
use hangar_core::edge::Edge;
use hangar_core::http::{detail, json_response};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

const MAX_BODY: usize = 64 * 1024;
const MAX_CACHE_ENTRIES: usize = 64;
const CONFIG_FILE: &str = "central-widgets.json";
const CACHE_FILE: &str = "central-widgets-cache.json";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct CentralConfig {
    #[serde(default)]
    k8s_selected: Vec<String>,
    #[serde(default = "default_since")]
    trending_since: String,
    #[serde(default)]
    widget_order: Vec<String>,
}

fn default_since() -> String {
    "daily".to_owned()
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct DiskCache {
    #[serde(default)]
    entries: BTreeMap<String, WidgetSnapshot>,
}

type FlightReceiver = watch::Receiver<Option<Option<WidgetSnapshot>>>;
type FlightMap = Arc<Mutex<HashMap<String, FlightReceiver>>>;

struct InFlightGuard {
    map: FlightMap,
    key: String,
    tx: Option<watch::Sender<Option<Option<WidgetSnapshot>>>>,
}

impl InFlightGuard {
    fn finish(mut self, result: Option<WidgetSnapshot>) {
        {
            let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
            map.remove(&self.key);
        }
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Some(result));
        }
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if self.tx.is_some() {
            let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
            map.remove(&self.key);
            // Ao sair sem `finish`, `tx` é descartado e os seguidores recebem erro no `watch`
            // para retomar como novo líder sem travar.
        }
    }
}

pub struct CentralWidgetService {
    hangar_dir: PathBuf,
    home_dir: PathBuf,
    http: reqwest::Client,
    connectors: Arc<hangar_connectors::Host>,
    config: Mutex<CentralConfig>,
    cache: Arc<Mutex<BTreeMap<String, WidgetSnapshot>>>,
    save_lock: Arc<Mutex<()>>,
    in_flight: FlightMap,
}

impl CentralWidgetService {
    pub fn new(hangar_dir: PathBuf, home_dir: PathBuf, connectors: Arc<hangar_connectors::Host>) -> Arc<Self> {
        let config = load_json::<CentralConfig>(&hangar_dir.join(CONFIG_FILE)).unwrap_or_default();
        let disk = load_json::<DiskCache>(&hangar_dir.join(CACHE_FILE)).unwrap_or_default();
        Arc::new(Self {
            hangar_dir,
            home_dir,
            http: reqwest::Client::new(),
            connectors,
            config: Mutex::new(config),
            cache: Arc::new(Mutex::new(disk.entries)),
            save_lock: Arc::new(Mutex::new(())),
            in_flight: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub fn config_snapshot(&self) -> (Vec<String>, String, Vec<String>) {
        let cfg = self.config.lock().unwrap_or_else(|e| e.into_inner());
        (
            cfg.k8s_selected.clone(),
            normalize_since(&cfg.trending_since).to_owned(),
            cfg.widget_order.clone(),
        )
    }

    pub fn update_config(&self, patch: CentralConfigPatch) -> Result<(Vec<String>, String, Vec<String>), String> {
        let cloned = {
            let mut cfg = self.config.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(selected) = patch.k8s_selected {
                let mut clean = Vec::new();
                for ctx in selected {
                    let t = ctx.trim().to_owned();
                    if valid_k8s_context_name(&t) && !clean.contains(&t) {
                        clean.push(t);
                    }
                    if clean.len() >= 4 {
                        break;
                    }
                }
                cfg.k8s_selected = clean;
            }
            if let Some(since) = patch.trending_since {
                cfg.trending_since = normalize_since(&since).to_owned();
            }
            if let Some(order) = patch.widget_order {
                let mut clean = Vec::new();
                for item in order {
                    let t = item.trim().to_owned();
                    if !t.is_empty()
                        && !t.chars().any(char::is_control)
                        && t.len() <= 128
                        && !clean.contains(&t)
                    {
                        clean.push(t);
                    }
                    if clean.len() >= 32 {
                        break;
                    }
                }
                cfg.widget_order = clean;
            }
            cfg.clone()
        };
        let _guard = self.save_lock.lock().unwrap_or_else(|e| e.into_inner());
        save_json_atomic(&self.hangar_dir.join(CONFIG_FILE), &cloned)?;
        Ok((cloned.k8s_selected, cloned.trending_since, cloned.widget_order))
    }

    pub async fn update_config_async(
        self: &Arc<Self>,
        patch: CentralConfigPatch,
    ) -> Result<(Vec<String>, String, Vec<String>), String> {
        let svc = Arc::clone(self);
        tokio::task::spawn_blocking(move || svc.update_config(patch))
            .await
            .map_err(|e| format!("falha interna ao salvar configuração: {e}"))?
    }

    /// Devolve os retratos dos widgets pedidos (e eventuais widgets de conectores habilitados),
    /// usando cache dentro do TTL e atualizando sob demanda o que estiver ausente ou expirado.
    pub async fn widgets(
        self: &Arc<Self>,
        requested_ids: Option<&[String]>,
        allow_stale: bool,
    ) -> CentralWidgetsResponse {
        let (k8s_selected, trending_since, widget_order) = self.config_snapshot();
        let home = self.home_dir.clone();
        let k8s_contexts = tokio::task::spawn_blocking(move || kubernetes::discover_contexts(&home))
            .await
            .unwrap_or_default();

        let builtins_raw: Vec<String> = match requested_ids {
            Some(ids) => ids.to_vec(),
            None => vec![
                github_trending::ID.to_owned(),
                github_activity::ID.to_owned(),
                gitlab_activity::ID.to_owned(),
                kubernetes::ID.to_owned(),
            ],
        };

        let mut seen_builtins = HashSet::new();
        let mut handles = Vec::new();
        for id in builtins_raw {
            if is_builtin(&id) && seen_builtins.insert(id.clone()) {
                let svc = Arc::clone(self);
                let sel = k8s_selected.clone();
                let since = trending_since.clone();
                handles.push(tokio::spawn(async move {
                    svc.resolve_widget(&id, &sel, &since, false, allow_stale).await
                }));
            }
        }

        // Descobre também widgets de conectores externos habilitados (só se o filtro permitir).
        let connector_widgets = self.discover_connector_widgets(requested_ids).await;
        for cw in connector_widgets {
            let svc = Arc::clone(self);
            handles.push(tokio::spawn(async move {
                svc.resolve_connector_widget(cw, false, allow_stale).await
            }));
        }

        let mut widgets = Vec::with_capacity(handles.len());
        for handle in handles {
            if let Ok(Some(snap)) = handle.await {
                widgets.push(snap);
            }
        }

        CentralWidgetsResponse {
            widgets,
            k8s_contexts,
            k8s_selected,
            trending_since,
            widget_order,
        }
    }

    /// Força atualização imediata de um único widget (botão manual de atualizar).
    pub async fn refresh_one(self: &Arc<Self>, id: &str) -> Result<WidgetSnapshot, String> {
        let (k8s_selected, trending_since, _) = self.config_snapshot();
        if is_builtin(id) {
            return self
                .resolve_widget(id, &k8s_selected, &trending_since, true, false)
                .await
                .ok_or_else(|| format!("widget desconhecido: {id}"));
        }
        if let Some((conn_id, widget_id)) = parse_connector_widget_id(id) {
            if !hangar_connectors::manifest::valid_id(conn_id)
                || !hangar_connectors::manifest::valid_id(widget_id)
            {
                return Err(format!("identificador de widget inválido: {id}"));
            }
            let wanted = [id.to_owned()];
            let found = self
                .discover_connector_widgets(Some(&wanted))
                .await
                .into_iter()
                .find(|cw| cw.full_id == id)
                .ok_or_else(|| format!("widget de conector não encontrado ou desabilitado: {id}"))?;
            return self
                .resolve_connector_widget(found, true, false)
                .await
                .ok_or_else(|| format!("widget de conector indisponível: {id}"));
        }
        Err(format!("widget desconhecido: {id}"))
    }

    async fn resolve_widget(
        self: &Arc<Self>,
        id: &str,
        k8s_selected: &[String],
        trending_since: &str,
        force: bool,
        allow_stale: bool,
    ) -> Option<WidgetSnapshot> {
        let key = cache_key(id, k8s_selected, trending_since);
        let now = Utc::now().timestamp();

        if !force {
            if let Some(cached) = self.read_cache(&key) {
                let age = now.saturating_sub(cached.fetched_at.unwrap_or(0)).max(0) as u64;
                if age < cached.ttl_secs {
                    return Some(cached);
                }
                if allow_stale {
                    let mut stale = cached;
                    stale.stale = true;
                    let svc = Arc::clone(self);
                    let id_owned = id.to_owned();
                    let sel = k8s_selected.to_vec();
                    let since = trending_since.to_owned();
                    tokio::spawn(async move {
                        let _ = svc.fetch_and_store(&id_owned, &sel, &since).await;
                    });
                    return Some(stale);
                }
            }
        }

        self.fetch_and_store(id, k8s_selected, trending_since).await
    }

    async fn run_single_flight<F, Fut>(&self, key: &str, run: F) -> Option<WidgetSnapshot>
    where
        F: Fn() -> Fut,
        Fut: Future<Output = Option<WidgetSnapshot>>,
    {
        loop {
            let existing = {
                let mut map = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(rx) = map.get(key) {
                    Ok(rx.clone())
                } else {
                    let (tx, rx) = watch::channel(None);
                    map.insert(key.to_owned(), rx);
                    Err(InFlightGuard {
                        map: Arc::clone(&self.in_flight),
                        key: key.to_owned(),
                        tx: Some(tx),
                    })
                }
            };

            match existing {
                Ok(mut rx) => {
                    if let Ok(val) = rx.wait_for(|v| v.is_some()).await {
                        return val.clone().flatten();
                    }
                    // Líder cancelado antes de concluir: tenta assumir a próxima execução.
                }
                Err(guard) => {
                    let snap = run().await;
                    if let Some(ref s) = snap {
                        self.write_cache(key.to_owned(), s.clone());
                    }
                    guard.finish(snap.clone());
                    return snap;
                }
            }
        }
    }

    async fn fetch_and_store(
        &self,
        id: &str,
        k8s_selected: &[String],
        trending_since: &str,
    ) -> Option<WidgetSnapshot> {
        let key = cache_key(id, k8s_selected, trending_since);
        self.run_single_flight(&key, || async {
            match id {
                github_trending::ID => Some(github_trending::fetch(&self.http, trending_since).await),
                github_activity::ID => Some(github_activity::fetch().await),
                gitlab_activity::ID => Some(gitlab_activity::fetch().await),
                kubernetes::ID => Some(kubernetes::fetch(k8s_selected).await),
                _ => None,
            }
        })
        .await
    }

    async fn discover_connector_widgets(&self, requested_ids: Option<&[String]>) -> Vec<ConnectorWidgetRef> {
        let Ok(list) = self.connectors.list() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for status in list {
            if !status.entry.enabled || !status.entry.manifest.capabilities.contains_key(WIDGETS_CAP) {
                continue;
            }
            let conn_id = status.entry.manifest.id.clone();
            if let Some(filter) = requested_ids {
                let prefix = format!("connector:{conn_id}:");
                if !filter.iter().any(|wanted| wanted == "connectors" || wanted.starts_with(&prefix)) {
                    continue;
                }
            }
            let conn_name = status.entry.manifest.name.clone();
            let Ok(specs) = self.connectors.list_central_widgets(&conn_id).await else {
                continue;
            };
            for spec in specs {
                let full_id = format!("connector:{conn_id}:{}", spec.id);
                if let Some(filter) = requested_ids
                    && !filter.iter().any(|wanted| wanted == &full_id || wanted == "connectors")
                {
                    continue;
                }
                out.push(ConnectorWidgetRef {
                    full_id,
                    connector_id: conn_id.clone(),
                    connector_name: conn_name.clone(),
                    widget_id: spec.id,
                    title: spec.title,
                    ttl_secs: spec.ttl_secs,
                });
            }
        }
        out
    }

    async fn resolve_connector_widget(
        self: &Arc<Self>,
        spec: ConnectorWidgetRef,
        force: bool,
        allow_stale: bool,
    ) -> Option<WidgetSnapshot> {
        let key = spec.full_id.clone();
        let now = Utc::now().timestamp();
        if !force {
            if let Some(cached) = self.read_cache(&key) {
                let age = now.saturating_sub(cached.fetched_at.unwrap_or(0)).max(0) as u64;
                if age < cached.ttl_secs {
                    return Some(cached);
                }
                if allow_stale {
                    let mut stale = cached;
                    stale.stale = true;
                    let svc = Arc::clone(self);
                    let spec_clone = spec.clone();
                    tokio::spawn(async move {
                        let _ = svc.fetch_connector_and_store(spec_clone).await;
                    });
                    return Some(stale);
                }
            }
        }
        self.fetch_connector_and_store(spec).await
    }

    async fn fetch_connector_and_store(&self, spec: ConnectorWidgetRef) -> Option<WidgetSnapshot> {
        let key = spec.full_id.clone();
        self.run_single_flight(&key, || {
            let spec = spec.clone();
            async move {
                let now = Utc::now().timestamp();
                let snap = match self
                    .connectors
                    .get_central_widget(&spec.connector_id, &spec.widget_id)
                    .await
                {
                    Ok(reply) => WidgetSnapshot {
                        id: spec.full_id.clone(),
                        title: spec.title,
                        source: spec.connector_name,
                        plugin: true,
                        status: reply.status,
                        message: reply.message,
                        fetched_at: Some(now),
                        ttl_secs: spec.ttl_secs,
                        stale: false,
                        blocks: reply.blocks,
                    },
                    Err(err) => WidgetSnapshot {
                        id: spec.full_id.clone(),
                        title: spec.title,
                        source: spec.connector_name,
                        plugin: true,
                        status: WidgetStatus::Error,
                        message: Some(err.to_string()),
                        fetched_at: Some(now),
                        ttl_secs: 60,
                        stale: false,
                        blocks: Vec::new(),
                    },
                };
                Some(snap)
            }
        })
        .await
    }

    fn read_cache(&self, key: &str) -> Option<WidgetSnapshot> {
        self.cache.lock().unwrap_or_else(|e| e.into_inner()).get(key).cloned()
    }

    fn write_cache(&self, key: String, snap: WidgetSnapshot) {
        {
            let mut map = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            map.insert(key, snap);
            prune_cache(&mut map);
        }
        let cache = Arc::clone(&self.cache);
        let save_lock = Arc::clone(&self.save_lock);
        let path = self.hangar_dir.join(CACHE_FILE);
        // Serializa a persistência em thread de I/O lendo sempre o estado mais recente do cache
        // para impedir sobrescrita fora de ordem e corrida de arquivo temporário.
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn_blocking(move || {
                let _guard = save_lock.lock().unwrap_or_else(|e| e.into_inner());
                let disk = {
                    let map = cache.lock().unwrap_or_else(|e| e.into_inner());
                    DiskCache { entries: map.clone() }
                };
                let _ = save_json_atomic(&path, &disk);
            });
        } else {
            let _guard = save_lock.lock().unwrap_or_else(|e| e.into_inner());
            let disk = {
                let map = cache.lock().unwrap_or_else(|e| e.into_inner());
                DiskCache { entries: map.clone() }
            };
            let _ = save_json_atomic(&path, &disk);
        }
    }
}

fn prune_cache(map: &mut BTreeMap<String, WidgetSnapshot>) {
    while map.len() > MAX_CACHE_ENTRIES {
        let oldest = map
            .iter()
            .min_by_key(|(_, snap)| snap.fetched_at.unwrap_or(0))
            .map(|(k, _)| k.clone());
        match oldest {
            Some(k) => {
                map.remove(&k);
            }
            None => break,
        }
    }
}

#[derive(Clone)]
struct ConnectorWidgetRef {
    full_id: String,
    connector_id: String,
    connector_name: String,
    widget_id: String,
    title: String,
    ttl_secs: u64,
}

fn is_builtin(id: &str) -> bool {
    matches!(
        id,
        github_trending::ID | github_activity::ID | gitlab_activity::ID | kubernetes::ID
    )
}

fn parse_connector_widget_id(id: &str) -> Option<(&str, &str)> {
    let rest = id.strip_prefix("connector:")?;
    rest.split_once(':')
}

fn valid_k8s_context_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 160
        && !name.starts_with('-')
        && !name.chars().any(char::is_control)
}

fn normalize_since(raw: &str) -> &'static str {
    if raw == "weekly" { "weekly" } else { "daily" }
}

fn cache_key(id: &str, k8s_selected: &[String], trending_since: &str) -> String {
    match id {
        github_trending::ID => format!("{id}:{}", normalize_since(trending_since)),
        kubernetes::ID => format!(
            "{id}:{}",
            serde_json::to_string(k8s_selected).unwrap_or_default()
        ),
        _ => id.to_owned(),
    }
}

fn load_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn save_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| format!("falha ao criar pasta: {e}"))?;
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| format!("falha ao serializar: {e}"))?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)
        .map_err(|e| format!("falha ao criar arquivo temporário: {e}"))?;
    tmp.write_all(&bytes)
        .and_then(|()| tmp.flush())
        .map_err(|e| format!("falha ao gravar arquivo temporário: {e}"))?;
    tmp.persist(path)
        .map_err(|e| format!("falha ao substituir arquivo: {}", e.error))?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Rotas HTTP exclusivas do dono (`/api/central/*`)

pub fn owns_path(path: &str) -> bool {
    path == "/api/central/widgets"
        || path == "/api/central/config"
        || path.starts_with("/api/central/widgets/")
}

struct Http {
    edge: Edge,
    service: Arc<CentralWidgetService>,
}

pub fn router<S: Clone + Send + Sync + 'static>(edge: Edge, service: Arc<CentralWidgetService>) -> Router<S> {
    Router::new()
        .route("/api/central/widgets", axum::routing::any(public))
        .route("/api/central/widgets/{id}/refresh", axum::routing::any(public))
        .route("/api/central/config", axum::routing::any(public))
        .with_state(Arc::new(Http { edge, service }))
}

async fn public(
    State(state): State<Arc<Http>>,
    peer: Result<ConnectInfo<SocketAddr>, axum::extract::rejection::ExtensionRejection>,
    request: Request,
) -> Response {
    if let Some(response) = hangar_core::http_cors::preflight(request.method(), request.headers()) {
        return response;
    }
    let headers = request.headers().clone();
    let mut response = reply(&state, peer.ok().map(|p| p.0), request).await;
    hangar_core::http_cors::apply(&headers, &mut response);
    response
}

async fn reply(state: &Http, peer: Option<SocketAddr>, request: Request) -> Response {
    let socket = peer.unwrap_or_else(|| "0.0.0.0:0".parse().expect("endereço estático válido"));
    if let Err(response) = state
        .edge
        .owner_only(socket, &request, ("central_owner_only", "só o dono consulta widgets da Central"))
        .await
    {
        return response;
    }

    let path = request.uri().path().to_owned();
    let query = request.uri().query().unwrap_or("").to_owned();
    let method = request.method().clone();

    if method == Method::GET && path == "/api/central/widgets" {
        let mut ids: Option<Vec<String>> = None;
        let mut allow_stale = true;
        for (k, v) in form_urlencoded::parse(query.as_bytes()) {
            if k == "ids" {
                let list: Vec<String> = v
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect();
                ids = Some(list);
            } else if k == "sync" && (v == "1" || v == "true") {
                allow_stale = false;
            }
        }
        let body = state.service.widgets(ids.as_deref(), allow_stale).await;
        return json_response(StatusCode::OK, json!(body));
    }

    if method == Method::POST
        && let Some(raw_id) = path
            .strip_prefix("/api/central/widgets/")
            .and_then(|rest| rest.strip_suffix("/refresh"))
    {
        let id = percent_encoding::percent_decode_str(raw_id).decode_utf8_lossy().into_owned();
        return match state.service.refresh_one(&id).await {
            Ok(snap) => json_response(StatusCode::OK, json!(snap)),
            Err(err) => detail(StatusCode::BAD_REQUEST, "central_widget_invalid", &err, json!({})),
        };
    }

    if method == Method::PUT && path == "/api/central/config" {
        let bytes = match to_bytes(request.into_body(), MAX_BODY).await {
            Ok(b) => b,
            Err(_) => return detail(StatusCode::BAD_REQUEST, "invalid_body", "corpo acima do limite", json!({})),
        };
        let patch: CentralConfigPatch = match serde_json::from_slice(&bytes) {
            Ok(p) => p,
            Err(e) => return detail(StatusCode::BAD_REQUEST, "invalid_body", &format!("JSON inválido: {e}"), json!({})),
        };
        return match state.service.update_config_async(patch).await {
            Ok((k8s_selected, trending_since, widget_order)) => json_response(
                StatusCode::OK,
                json!({
                    "k8s_selected": k8s_selected,
                    "trending_since": trending_since,
                    "widget_order": widget_order
                }),
            ),
            Err(err) => detail(StatusCode::INTERNAL_SERVER_ERROR, "central_config_failed", &err, json!({})),
        };
    }

    detail(StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed", "método não suportado", json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hangar_connectors::{HostOptions, registry::Registry};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn config_persists_k8s_selection_and_trending_since() {
        let dir = tempfile::tempdir().unwrap();
        let host = hangar_connectors::Host::new(Registry::new(dir.path().join("connectors.json")), HostOptions::default());
        let svc = CentralWidgetService::new(dir.path().to_path_buf(), dir.path().to_path_buf(), host);

        let (sel, since, order) = svc
            .update_config(CentralConfigPatch {
                k8s_selected: Some(vec![
                    "dev-cluster".into(),
                    "-invalido".into(),
                    "com\nquebra".into(),
                    "prod-cluster".into(),
                    "dev-cluster".into(),
                ]),
                trending_since: Some("weekly".into()),
                widget_order: Some(vec!["github-trending".into(), "quotas".into()]),
            })
            .unwrap();
        assert_eq!(sel, vec!["dev-cluster", "prod-cluster"]);
        assert_eq!(since, "weekly");
        assert_eq!(order, vec!["github-trending", "quotas"]);

        // Recarrega do disco para confirmar persistência.
        let host2 = hangar_connectors::Host::new(Registry::new(dir.path().join("connectors.json")), HostOptions::default());
        let svc2 = CentralWidgetService::new(dir.path().to_path_buf(), dir.path().to_path_buf(), host2);
        assert_eq!(
            svc2.config_snapshot(),
            (vec!["dev-cluster".into(), "prod-cluster".into()], "weekly".into(), vec!["github-trending".into(), "quotas".into()])
        );
    }

    #[test]
    fn cache_key_separates_trending_period_and_k8s_contexts() {
        assert_ne!(cache_key("github-trending", &[], "daily"), cache_key("github-trending", &[], "weekly"));
        assert_ne!(
            cache_key("kubernetes", &["a,b".into()], "daily"),
            cache_key("kubernetes", &["a".into(), "b".into()], "daily")
        );
        assert!(owns_path("/api/central/widgets"));
        assert!(owns_path("/api/central/widgets/github-trending/refresh"));
        assert!(owns_path("/api/central/config"));
    }

    #[tokio::test]
    async fn single_flight_recovers_when_leader_is_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let host = hangar_connectors::Host::new(Registry::new(dir.path().join("connectors.json")), HostOptions::default());
        let svc = CentralWidgetService::new(dir.path().to_path_buf(), dir.path().to_path_buf(), host);

        let calls = Arc::new(AtomicUsize::new(0));
        let started = Arc::new(tokio::sync::Notify::new());

        let svc1 = Arc::clone(&svc);
        let calls1 = Arc::clone(&calls);
        let started1 = Arc::clone(&started);
        let leader = tokio::spawn(async move {
            svc1.run_single_flight("k", || {
                let calls = Arc::clone(&calls1);
                let started = Arc::clone(&started1);
                async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    started.notify_one();
                    std::future::pending::<()>().await;
                    None
                }
            })
            .await
        });

        started.notified().await;
        leader.abort();
        let _ = leader.await;

        let res = svc
            .run_single_flight("k", || {
                let calls = Arc::clone(&calls);
                async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Some(WidgetSnapshot {
                        id: "k".into(),
                        title: "ok".into(),
                        source: "test".into(),
                        plugin: false,
                        status: WidgetStatus::Ready,
                        message: None,
                        fetched_at: Some(1_700_000_000),
                        ttl_secs: 60,
                        stale: false,
                        blocks: Vec::new(),
                    })
                }
            })
            .await;

        assert!(res.is_some());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }
}
