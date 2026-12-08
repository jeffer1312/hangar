//! Motor sob demanda de widgets da Central (Beta) no servidor Rust:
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
const FAILED_ATTEMPT_COOLDOWN_SECS: i64 = 90;
const COLD_CATALOG_WAIT: std::time::Duration = std::time::Duration::from_secs(8);
/// `connector:` + id do conector (até 64) + `:` + id do widget (até 64), o contrato do Host.
const MAX_WIDGET_ID_LEN: usize = "connector:".len() + 64 + 1 + 64;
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
    #[serde(default)]
    hidden_widgets: Vec<String>,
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
            // para assumir a próxima tentativa sem travar.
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
    /// Última tentativa que falhou, com o retrato dela: sem retrato bom em cache, é ele que vale no intervalo.
    last_failure: Arc<Mutex<HashMap<String, (i64, WidgetSnapshot)>>>,
    connector_catalogs: Arc<Mutex<HashMap<String, Vec<ConnectorWidgetRef>>>>,
    catalog_in_flight: Arc<Mutex<HashSet<String>>>,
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
            last_failure: Arc::new(Mutex::new(HashMap::new())),
            connector_catalogs: Arc::new(Mutex::new(HashMap::new())),
            catalog_in_flight: Arc::new(Mutex::new(HashSet::new())),
            save_lock: Arc::new(Mutex::new(())),
            in_flight: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub fn config_snapshot(&self) -> (Vec<String>, String, Vec<String>, Vec<String>) {
        let cfg = self.config.lock().unwrap_or_else(|e| e.into_inner());
        (
            cfg.k8s_selected.clone(),
            normalize_since(&cfg.trending_since).to_owned(),
            cfg.widget_order.clone(),
            cfg.hidden_widgets.clone(),
        )
    }

    pub fn update_config(
        &self,
        patch: CentralConfigPatch,
    ) -> Result<(Vec<String>, String, Vec<String>, Vec<String>), String> {
        // Adquire `save_lock` antes de ler e gravar para manter leitura, patch, disco e publicação
        // na mesma ordem entre clientes concorrentes, e só publica após a gravação ter sucesso.
        let _save_guard = self.save_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = self.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(selected) = patch.k8s_selected {
            let mut clean = Vec::new();
            for ctx in selected {
                if kubernetes::valid_context_name(&ctx) && !clean.contains(&ctx) {
                    clean.push(ctx);
                }
                if clean.len() >= 4 {
                    break;
                }
            }
            next.k8s_selected = clean;
        }
        if let Some(since) = patch.trending_since {
            next.trending_since = normalize_since(&since).to_owned();
        }
        if let Some(order) = patch.widget_order {
            next.widget_order = sanitize_id_list(order, 32);
        }
        if let Some(hidden) = patch.hidden_widgets {
            next.hidden_widgets = sanitize_id_list(hidden, 64);
        }
        save_json_atomic(&self.hangar_dir.join(CONFIG_FILE), &next)?;
        *self.config.lock().unwrap_or_else(|e| e.into_inner()) = next.clone();
        Ok((
            next.k8s_selected,
            next.trending_since,
            next.widget_order,
            next.hidden_widgets,
        ))
    }

    pub async fn update_config_async(
        self: &Arc<Self>,
        patch: CentralConfigPatch,
    ) -> Result<(Vec<String>, String, Vec<String>, Vec<String>), String> {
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
        let (k8s_selected, trending_since, widget_order, hidden_widgets) = self.config_snapshot();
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

        // Em modo `allow_stale`, entrega retratos de conectores pelo catálogo local/cache sem travar o GET.
        let connector_widgets = self.discover_connector_widgets(requested_ids, allow_stale).await;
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
            hidden_widgets,
        }
    }

    /// Força atualização imediata de um único widget (botão manual de atualizar).
    pub async fn refresh_one(self: &Arc<Self>, id: &str) -> Result<WidgetSnapshot, String> {
        let (k8s_selected, trending_since, _, _) = self.config_snapshot();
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
                .discover_connector_widgets(Some(&wanted), false)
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
                if self.in_retry_cooldown(&key, now) {
                    // Vencido e no intervalo após falha: `stale` faz o cliente voltar logo, não só no fim do TTL.
                    let mut stale = cached;
                    stale.stale = true;
                    return Some(stale);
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
            } else if let Some(failed) = self.failure_in_cooldown(&key, now) {
                return Some(failed);
            }
        }

        let snap = self.fetch_and_store(id, k8s_selected, trending_since).await;
        if force { snap } else { snap.map(without_refresh_error) }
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
                    let raw = run().await;
                    let effective = self.commit_attempt(key, raw, Utc::now().timestamp());
                    guard.finish(effective.clone());
                    return effective;
                }
            }
        }
    }

    /// Separa o resultado da tentativa do último snapshot `Ready`: em falha ou indisponibilidade
    /// transitória, preserva o último `Ready` em memória e disco sem avançar seu `fetched_at`.
    /// Com o último `Ready` preservado, `refresh_error` avisa que esta tentativa falhou: o cliente mostra
    /// a falha só quando foi um pedido manual.
    fn commit_attempt(&self, key: &str, attempt: Option<WidgetSnapshot>, now: i64) -> Option<WidgetSnapshot> {
        let snap = attempt?;
        if snap.status == WidgetStatus::Loading {
            // Carregando não é resultado: não entra no cache com o TTL do catálogo, e `stale` faz o cliente voltar logo.
            let mut out = match self.read_cache(key) {
                Some(existing) if existing.status == WidgetStatus::Ready => existing,
                _ => snap,
            };
            out.stale = true;
            return Some(out);
        }
        let is_transient_failure = snap.status == WidgetStatus::Error
            || (snap.status == WidgetStatus::Unavailable && snap.ttl_secs <= 90);
        if is_transient_failure {
            {
                let mut failures = self.last_failure.lock().unwrap_or_else(|e| e.into_inner());
                // Cada seleção de contextos é uma chave: as vencidas saem para o mapa não crescer.
                failures.retain(|_, (ts, _)| now.saturating_sub(*ts) < FAILED_ATTEMPT_COOLDOWN_SECS);
                failures.insert(key.to_owned(), (now, snap.clone()));
            }
            if let Some(mut existing) = self.read_cache(key)
                && existing.status == WidgetStatus::Ready
            {
                existing.refresh_error = Some(snap.message.unwrap_or_default());
                // Vencido e a nova tentativa falhou: `stale` faz o cliente voltar logo (o cache não muda).
                let age = now.saturating_sub(existing.fetched_at.unwrap_or(0)).max(0) as u64;
                if age >= existing.ttl_secs {
                    existing.stale = true;
                }
                return Some(existing);
            }
            return Some(snap);
        }

        self.last_failure
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(key);
        self.write_cache(key.to_owned(), snap.clone());
        Some(snap)
    }

    fn in_retry_cooldown(&self, key: &str, now: i64) -> bool {
        self.last_failure
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(key)
            .is_some_and(|(ts, _)| now.saturating_sub(*ts) < FAILED_ATTEMPT_COOLDOWN_SECS)
    }

    fn failure_in_cooldown(&self, key: &str, now: i64) -> Option<WidgetSnapshot> {
        self.last_failure
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(key)
            .filter(|(ts, _)| now.saturating_sub(*ts) < FAILED_ATTEMPT_COOLDOWN_SECS)
            .map(|(_, snap)| snap.clone())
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

    async fn discover_connector_widgets(
        self: &Arc<Self>,
        requested_ids: Option<&[String]>,
        allow_stale: bool,
    ) -> Vec<ConnectorWidgetRef> {
        let Ok(list) = self.connectors.list() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        // Um prazo só para todos os conectores frios: a espera não soma por conector.
        let cold_deadline = tokio::time::Instant::now() + COLD_CATALOG_WAIT;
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
            let specs = if allow_stale && self.catalog_known(&conn_id) {
                let cached = self.cached_connector_catalog(&conn_id, &conn_name);
                let _ = self.spawn_catalog_refresh(conn_id.clone(), conn_name.clone());
                cached
            } else if allow_stale {
                // Sem catálogo conhecido o widget só apareceria na próxima rodada do cliente: espera a
                // descoberta por um prazo curto, e ela segue em segundo plano se passar dele.
                match self.spawn_catalog_refresh(conn_id.clone(), conn_name.clone()) {
                    Some(task) => match tokio::time::timeout_at(cold_deadline, task).await {
                        Ok(Ok(list)) => list,
                        Ok(Err(_)) => {
                            tracing::debug!(connector = %conn_id, "central descoberta de catálogo do conector caiu");
                            Vec::new()
                        }
                        Err(_) => {
                            // A descoberta segue sozinha; marcado como conhecido, a próxima leitura não espera de novo.
                            self.connector_catalogs
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .entry(conn_id.clone())
                                .or_default();
                            Vec::new()
                        }
                    },
                    // Outra leitura já espera esta descoberta.
                    None => Vec::new(),
                }
            } else {
                self.refresh_connector_catalog(&conn_id, &conn_name).await
            };
            for spec in specs {
                if let Some(filter) = requested_ids
                    && !filter.iter().any(|wanted| wanted == &spec.full_id || wanted == "connectors")
                {
                    continue;
                }
                out.push(spec);
            }
        }
        out
    }

    /// Catálogo já lido nesta vida do servidor ou com retratos no cache em disco.
    fn catalog_known(&self, conn_id: &str) -> bool {
        if self
            .connector_catalogs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(conn_id)
        {
            return true;
        }
        let prefix = format!("connector:{conn_id}:");
        self.cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .any(|snap| snap.plugin && snap.id.starts_with(&prefix))
    }

    fn cached_connector_catalog(&self, conn_id: &str, conn_name: &str) -> Vec<ConnectorWidgetRef> {
        if let Some(list) = self
            .connector_catalogs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(conn_id)
            .cloned()
        {
            return list;
        }
        // Fallback no arranque frio: reconstrói entradas conhecidas a partir do cache em disco.
        let prefix = format!("connector:{conn_id}:");
        self.cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter(|snap| snap.plugin && snap.id.starts_with(&prefix))
            .filter_map(|snap| {
                let widget_id = snap.id.strip_prefix(&prefix)?;
                Some(ConnectorWidgetRef {
                    full_id: snap.id.clone(),
                    connector_id: conn_id.to_owned(),
                    connector_name: conn_name.to_owned(),
                    widget_id: widget_id.to_owned(),
                    title: snap.title.clone(),
                    ttl_secs: snap.ttl_secs.clamp(15, 86_400),
                })
            })
            .collect()
    }

    /// Uma descoberta por conector: `None` quando já há outra em andamento.
    fn spawn_catalog_refresh(
        self: &Arc<Self>,
        conn_id: String,
        conn_name: String,
    ) -> Option<tokio::task::JoinHandle<Vec<ConnectorWidgetRef>>> {
        {
            let mut active = self.catalog_in_flight.lock().unwrap_or_else(|e| e.into_inner());
            if !active.insert(conn_id.clone()) {
                return None;
            }
        }
        let svc = Arc::clone(self);
        Some(tokio::spawn(async move {
            let list = svc.refresh_connector_catalog(&conn_id, &conn_name).await;
            svc.catalog_in_flight
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&conn_id);
            list
        }))
    }

    async fn refresh_connector_catalog(&self, conn_id: &str, conn_name: &str) -> Vec<ConnectorWidgetRef> {
        match self.connectors.list_central_widgets(conn_id).await {
            Ok(specs) => {
                let list: Vec<ConnectorWidgetRef> = specs
                    .into_iter()
                    .map(|spec| ConnectorWidgetRef {
                        full_id: format!("connector:{conn_id}:{}", spec.id),
                        connector_id: conn_id.to_owned(),
                        connector_name: conn_name.to_owned(),
                        widget_id: spec.id,
                        title: spec.title,
                        ttl_secs: spec.ttl_secs,
                    })
                    .collect();
                self.connector_catalogs
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(conn_id.to_owned(), list.clone());
                list
            }
            Err(_) => {
                tracing::debug!(connector = conn_id, "central listagem de catálogo do conector falhou");
                let fallback = self.cached_connector_catalog(conn_id, conn_name);
                // Marca como conhecido: conector quebrado não pode prender toda leitura na espera da descoberta.
                self.connector_catalogs
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .entry(conn_id.to_owned())
                    .or_insert_with(|| fallback.clone());
                fallback
            }
        }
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
                if self.in_retry_cooldown(&key, now) {
                    // Vencido e no intervalo após falha: `stale` faz o cliente voltar logo, não só no fim do TTL.
                    let mut stale = cached;
                    stale.stale = true;
                    return Some(stale);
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
            } else if let Some(failed) = self.failure_in_cooldown(&key, now) {
                return Some(failed);
            }
        }
        let snap = self.fetch_connector_and_store(spec).await;
        if force { snap } else { snap.map(without_refresh_error) }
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
                        refresh_error: None,
                        blocks: reply.blocks,
                    },
                    Err(_) => {
                        tracing::warn!(
                            connector = spec.connector_id,
                            widget = spec.widget_id,
                            "central consulta de widget externo falhou"
                        );
                        WidgetSnapshot {
                            id: spec.full_id.clone(),
                            title: spec.title,
                            source: spec.connector_name,
                            plugin: true,
                            status: WidgetStatus::Error,
                            message: Some("Não foi possível consultar o conector externo agora.".to_owned()),
                            fetched_at: Some(now),
                            ttl_secs: 60,
                            stale: false,
                            refresh_error: None,
                            blocks: Vec::new(),
                        }
                    }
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

fn sanitize_id_list(items: Vec<String>, limit: usize) -> Vec<String> {
    let mut clean = Vec::new();
    for item in items {
        let t = item.trim().to_owned();
        if !t.is_empty() && !t.chars().any(char::is_control) && t.len() <= MAX_WIDGET_ID_LEN && !clean.contains(&t) {
            clean.push(t);
        }
        if clean.len() >= limit {
            break;
        }
    }
    clean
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

/// A falha de uma tentativa só vai a quem pediu o refresh manual; a leitura automática que esperou
/// pela mesma busca recebe só o dado preservado.
fn without_refresh_error(mut snap: WidgetSnapshot) -> WidgetSnapshot {
    snap.refresh_error = None;
    snap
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
            Ok((k8s_selected, trending_since, widget_order, hidden_widgets)) => json_response(
                StatusCode::OK,
                json!({
                    "k8s_selected": k8s_selected,
                    "trending_since": trending_since,
                    "widget_order": widget_order,
                    "hidden_widgets": hidden_widgets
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
    use hangar_api::central::{MeterRow, WidgetBlock, WidgetTone};
    use hangar_connectors::{HostOptions, registry::Registry};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn config_persists_exact_k8s_names_and_hidden_widgets() {
        let dir = tempfile::tempdir().unwrap();
        let host = hangar_connectors::Host::new(Registry::new(dir.path().join("connectors.json")), HostOptions::default());
        let svc = CentralWidgetService::new(dir.path().to_path_buf(), dir.path().to_path_buf(), host);

        let (sel, since, order, hidden) = svc
            .update_config(CentralConfigPatch {
                k8s_selected: Some(vec![
                    "dev ".into(),
                    "-invalido".into(),
                    "com\nquebra".into(),
                    "prod-cluster".into(),
                    "dev ".into(),
                ]),
                trending_since: Some("weekly".into()),
                widget_order: Some(vec!["github-trending".into(), "quotas".into()]),
                hidden_widgets: Some(vec!["connector:demo:notas".into()]),
            })
            .unwrap();
        assert_eq!(sel, vec!["dev ", "prod-cluster"]);
        assert_eq!(since, "weekly");
        assert_eq!(order, vec!["github-trending", "quotas"]);
        assert_eq!(hidden, vec!["connector:demo:notas"]);

        // Recarrega do disco para confirmar persistência.
        let host2 = hangar_connectors::Host::new(Registry::new(dir.path().join("connectors.json")), HostOptions::default());
        let svc2 = CentralWidgetService::new(dir.path().to_path_buf(), dir.path().to_path_buf(), host2);
        assert_eq!(
            svc2.config_snapshot(),
            (
                vec!["dev ".into(), "prod-cluster".into()],
                "weekly".into(),
                vec!["github-trending".into(), "quotas".into()],
                vec!["connector:demo:notas".into()]
            )
        );
    }

    #[test]
    fn disk_cache_round_trips_decimals_and_preserves_last_ready_on_error() {
        let dir = tempfile::tempdir().unwrap();
        let host = hangar_connectors::Host::new(Registry::new(dir.path().join("connectors.json")), HostOptions::default());
        let svc = CentralWidgetService::new(dir.path().to_path_buf(), dir.path().to_path_buf(), host);

        let ready = WidgetSnapshot {
            id: "github-activity".into(),
            title: "GitHub · Atividade".into(),
            source: "github".into(),
            plugin: false,
            status: WidgetStatus::Ready,
            message: None,
            fetched_at: Some(1_700_000_000),
            ttl_secs: 240,
            stale: false,
            refresh_error: None,
            blocks: vec![
                WidgetBlock::MetricSpark {
                    value: "3 commits".into(),
                    secondary: Some("@dev".into()),
                    series: vec![1.0, 2.0, 0.0],
                    footer: vec!["últimos 7 dias".into()],
                },
                WidgetBlock::Meters {
                    items: vec![MeterRow {
                        label: "CPU".into(),
                        value: "42%".into(),
                        pct: Some(42.5),
                        detail: None,
                        tone: WidgetTone::Accent,
                    }],
                },
            ],
        };
        let committed = svc.commit_attempt("github-activity", Some(ready.clone()), 1_700_000_000).unwrap();
        assert_eq!(committed.status, WidgetStatus::Ready);

        // Nova tentativa falha não pode apagar o retrato válido nem avançar o fetched_at.
        let failed = WidgetSnapshot {
            id: "github-activity".into(),
            title: "GitHub · Atividade".into(),
            source: "github".into(),
            plugin: false,
            status: WidgetStatus::Error,
            message: Some("Falha temporária".into()),
            fetched_at: Some(1_700_000_500),
            ttl_secs: 90,
            stale: false,
            refresh_error: None,
            blocks: Vec::new(),
        };
        let after_error = svc.commit_attempt("github-activity", Some(failed), 1_700_000_500).unwrap();
        assert_eq!(after_error.status, WidgetStatus::Ready);
        assert_eq!(after_error.fetched_at, Some(1_700_000_000));
        assert_eq!(after_error.refresh_error.as_deref(), Some("Falha temporária"));

        // Recarrega do disco sob arbitrary_precision para garantir que decimais sobrevivem.
        let host2 = hangar_connectors::Host::new(Registry::new(dir.path().join("connectors.json")), HostOptions::default());
        let svc2 = CentralWidgetService::new(dir.path().to_path_buf(), dir.path().to_path_buf(), host2);
        let reloaded = svc2.read_cache("github-activity").expect("cache em disco deve recarregar");
        assert_eq!(reloaded, ready);
    }

    #[test]
    fn failure_without_ready_cache_holds_the_cooldown() {
        let dir = tempfile::tempdir().unwrap();
        let host = hangar_connectors::Host::new(Registry::new(dir.path().join("connectors.json")), HostOptions::default());
        let svc = CentralWidgetService::new(dir.path().to_path_buf(), dir.path().to_path_buf(), host);

        let failed = WidgetSnapshot {
            id: "kubernetes".into(),
            title: "Kubernetes".into(),
            source: "k8s".into(),
            plugin: false,
            status: WidgetStatus::Unavailable,
            message: Some("0 de 1 contextos acessíveis.".into()),
            fetched_at: Some(1_700_000_000),
            ttl_secs: 45,
            stale: false,
            refresh_error: None,
            blocks: Vec::new(),
        };
        let at = 1_700_000_000;
        assert_eq!(svc.commit_attempt("kubernetes", Some(failed.clone()), at), Some(failed.clone()));
        assert!(svc.read_cache("kubernetes").is_none());
        // Sem retrato bom, o próximo GET dentro do intervalo devolve a falha em vez de tentar de novo.
        assert_eq!(svc.failure_in_cooldown("kubernetes", at + FAILED_ATTEMPT_COOLDOWN_SECS - 1), Some(failed));
        assert!(svc.failure_in_cooldown("kubernetes", at + FAILED_ATTEMPT_COOLDOWN_SECS).is_none());
    }

    fn snapshot(id: &str, status: WidgetStatus, fetched_at: i64, ttl_secs: u64) -> WidgetSnapshot {
        WidgetSnapshot {
            id: id.into(),
            title: "t".into(),
            source: "s".into(),
            plugin: true,
            status,
            message: None,
            fetched_at: Some(fetched_at),
            ttl_secs,
            stale: false,
            refresh_error: None,
            blocks: Vec::new(),
        }
    }

    #[test]
    fn loading_reply_never_replaces_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        let host = hangar_connectors::Host::new(Registry::new(dir.path().join("connectors.json")), HostOptions::default());
        let svc = CentralWidgetService::new(dir.path().to_path_buf(), dir.path().to_path_buf(), host);
        let at = 1_700_000_000;

        // Sem retrato anterior: devolve o Loading marcado para nova consulta logo, sem gravar.
        let first = svc.commit_attempt("connector:a:w", Some(snapshot("connector:a:w", WidgetStatus::Loading, at, 300)), at).unwrap();
        assert_eq!(first.status, WidgetStatus::Loading);
        assert!(first.stale);
        assert!(svc.read_cache("connector:a:w").is_none());

        // Com retrato pronto: ele continua valendo.
        let ready = snapshot("connector:a:w", WidgetStatus::Ready, at, 300);
        svc.commit_attempt("connector:a:w", Some(ready.clone()), at);
        let later = svc.commit_attempt("connector:a:w", Some(snapshot("connector:a:w", WidgetStatus::Loading, at + 400, 300)), at + 400).unwrap();
        assert_eq!(later.status, WidgetStatus::Ready);
        assert_eq!(later.fetched_at, Some(at));
        assert!(later.stale);
        assert_eq!(svc.read_cache("connector:a:w"), Some(ready));
    }

    #[test]
    fn expired_failures_are_pruned_when_a_new_one_is_recorded() {
        let dir = tempfile::tempdir().unwrap();
        let host = hangar_connectors::Host::new(Registry::new(dir.path().join("connectors.json")), HostOptions::default());
        let svc = CentralWidgetService::new(dir.path().to_path_buf(), dir.path().to_path_buf(), host);
        let at = 1_700_000_000;
        svc.commit_attempt("kubernetes:[\"a\"]", Some(snapshot("kubernetes", WidgetStatus::Error, at, 60)), at);
        svc.commit_attempt("kubernetes:[\"b\"]", Some(snapshot("kubernetes", WidgetStatus::Error, at + 10, 60)), at + 10);
        svc.commit_attempt(
            "kubernetes:[\"c\"]",
            Some(snapshot("kubernetes", WidgetStatus::Error, at + FAILED_ATTEMPT_COOLDOWN_SECS, 60)),
            at + FAILED_ATTEMPT_COOLDOWN_SECS,
        );
        let failures = svc.last_failure.lock().unwrap();
        assert!(!failures.contains_key("kubernetes:[\"a\"]"));
        assert!(failures.contains_key("kubernetes:[\"b\"]"));
        assert!(failures.contains_key("kubernetes:[\"c\"]"));
    }

    #[test]
    fn preferences_keep_the_longest_connector_widget_id() {
        let longest = format!("connector:{}:{}", "a".repeat(64), "b".repeat(64));
        assert_eq!(longest.len(), MAX_WIDGET_ID_LEN);
        assert_eq!(sanitize_id_list(vec![longest.clone(), longest.clone()], 8), vec![longest.clone()]);
        assert!(sanitize_id_list(vec![format!("{longest}x")], 8).is_empty());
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
                        refresh_error: None,
                        blocks: Vec::new(),
                    })
                }
            })
            .await;

        assert!(res.is_some());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }
}
