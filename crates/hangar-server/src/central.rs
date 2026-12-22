//! Motor sob demanda de widgets da Central (Beta) no servidor Rust:
//! - Cache em memória + disco (`~/.hangar/central-widgets-cache.json`) com TTL por widget;
//! - Nenhuma consulta em segundo plano quando a Central está fechada;
//! - Single-flight por chave via canal `watch` com guarda `Drop` (cancel-safe);
//! - Integração com conectores externos que declaram a capacidade `central_widgets`.
pub mod ci_pipelines;
pub mod docker_ports;
pub mod git_worktrees;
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
    CentralConfigPatch, CentralProfile, CentralShortcut, CentralWidgetsResponse, MAX_SHORTCUTS, WidgetSnapshot,
    WidgetSpan, WidgetStatus,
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
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

/// Callback assíncrono que devolve diretórios recentes de sessões/worktrees para os coletores Git e CI.
/// `None` é descoberta que falhou, diferente de não haver repositório: o coletor não consulta nada e o cache fica.
pub type RepoPathsFn =
    Arc<dyn Fn() -> Pin<Box<dyn Future<Output = Option<Vec<PathBuf>>> + Send>> + Send + Sync>;

const MAX_BODY: usize = 64 * 1024;
const MAX_CACHE_ENTRIES: usize = 64;
const MAX_PROFILES: usize = 12;
const FAILED_ATTEMPT_COOLDOWN_SECS: i64 = 90;
const COLD_CATALOG_WAIT: std::time::Duration = std::time::Duration::from_secs(8);
/// A descoberta fica fora do orçamento dos coletores Git e CI: sem prazo próprio, ela seguraria a resposta.
const REPO_PATHS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
const REPO_DISCOVERY_FAILED: &str = "Não foi possível descobrir os repositórios recentes agora.";
/// `connector:` + id do conector (até 64) + `:` + id do widget (até 64), o contrato do Host.
const MAX_WIDGET_ID_LEN: usize = "connector:".len() + 64 + 1 + 64;
const CONFIG_FILE: &str = "central-widgets.json";
const CACHE_FILE: &str = "central-widgets-cache.json";
const DEFAULT_PROFILE_ID: &str = "default";
const DEFAULT_PROFILE_NAME: &str = "Padrão";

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
    #[serde(default)]
    widget_spans: BTreeMap<String, WidgetSpan>,
    #[serde(default)]
    grid_columns: u8,
    #[serde(default)]
    active_profile_id: String,
    #[serde(default)]
    profiles: Vec<CentralProfile>,
    #[serde(default)]
    native_visibility_migrated: bool,
}

impl CentralConfig {
    /// Garante ao menos um perfil ativo, migrando automaticamente arquivos legados sem `profiles`.
    fn normalize(&mut self) {
        if self.profiles.is_empty() {
            self.profiles.push(CentralProfile {
                id: DEFAULT_PROFILE_ID.to_owned(),
                name: DEFAULT_PROFILE_NAME.to_owned(),
                k8s_selected: self.k8s_selected.clone(),
                trending_since: normalize_since(&self.trending_since).to_owned(),
                widget_order: self.widget_order.clone(),
                hidden_widgets: self.hidden_widgets.clone(),
                widget_spans: sanitize_spans(self.widget_spans.clone()),
                grid_columns: normalize_grid_columns(self.grid_columns),
                shortcuts: Vec::new(),
            });
            self.active_profile_id = DEFAULT_PROFILE_ID.to_owned();
        }
        let mut seen_ids = HashSet::with_capacity(self.profiles.len());
        self.profiles.retain(|p| !p.id.is_empty() && seen_ids.insert(p.id.clone()));
        if self.profiles.is_empty() {
            self.profiles.push(CentralProfile {
                id: DEFAULT_PROFILE_ID.to_owned(),
                name: DEFAULT_PROFILE_NAME.to_owned(),
                trending_since: default_since(),
                ..Default::default()
            });
        }
        for profile in &mut self.profiles {
            profile.trending_since = normalize_since(&profile.trending_since).to_owned();
            profile.grid_columns = normalize_grid_columns(profile.grid_columns);
            profile.widget_spans = sanitize_spans(std::mem::take(&mut profile.widget_spans));
            profile.shortcuts = sanitize_saved_shortcuts(std::mem::take(&mut profile.shortcuts));
        }
        if !self.profiles.iter().any(|p| p.id == self.active_profile_id) {
            self.active_profile_id = self.profiles[0].id.clone();
        }
        self.sync_flat_fields();
    }

    fn active_profile(&self) -> &CentralProfile {
        self.profiles
            .iter()
            .find(|p| p.id == self.active_profile_id)
            .unwrap_or(&self.profiles[0])
    }

    fn active_profile_mut(&mut self) -> &mut CentralProfile {
        let idx = self
            .profiles
            .iter()
            .position(|p| p.id == self.active_profile_id)
            .unwrap_or(0);
        &mut self.profiles[idx]
    }

    /// Espelha o perfil ativo nos campos planos do JSON para compatibilidade retroativa.
    fn sync_flat_fields(&mut self) {
        let active = self.active_profile().clone();
        self.k8s_selected = active.k8s_selected;
        self.trending_since = active.trending_since;
        self.widget_order = active.widget_order;
        self.hidden_widgets = active.hidden_widgets;
        self.widget_spans = active.widget_spans;
        self.grid_columns = active.grid_columns;
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CentralConfigSnapshot {
    pub k8s_selected: Vec<String>,
    pub trending_since: String,
    pub widget_order: Vec<String>,
    pub hidden_widgets: Vec<String>,
    pub widget_spans: BTreeMap<String, WidgetSpan>,
    pub grid_columns: u8,
    pub active_profile_id: String,
    pub profiles: Vec<CentralProfile>,
    pub native_visibility_migrated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigUpdateError {
    Validation(String),
    Storage(String),
}

impl ConfigUpdateError {
    fn status(&self) -> StatusCode {
        match self {
            Self::Validation(_) => StatusCode::BAD_REQUEST,
            Self::Storage(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    fn message(&self) -> &str {
        match self {
            Self::Validation(msg) | Self::Storage(msg) => msg,
        }
    }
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
    repo_paths: Option<RepoPathsFn>,
    config: Mutex<CentralConfig>,
    /// Por que o arquivo de configuração não se leu; enquanto houver motivo, vale o padrão e nada se grava.
    config_error: Mutex<Option<String>>,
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
        Self::new_with_repo_paths(hangar_dir, home_dir, connectors, None)
    }

    pub fn new_with_repo_paths(
        hangar_dir: PathBuf,
        home_dir: PathBuf,
        connectors: Arc<hangar_connectors::Host>,
        repo_paths: Option<RepoPathsFn>,
    ) -> Arc<Self> {
        let (config, config_error) = match load_config(&hangar_dir) {
            Ok(config) => (config, None),
            Err(reason) => {
                let mut config = CentralConfig::default();
                config.normalize();
                (config, Some(reason))
            }
        };
        let disk = load_json::<DiskCache>(&hangar_dir.join(CACHE_FILE)).unwrap_or_default();
        Arc::new(Self {
            hangar_dir,
            home_dir,
            http: reqwest::Client::new(),
            connectors,
            repo_paths,
            config: Mutex::new(config),
            config_error: Mutex::new(config_error),
            cache: Arc::new(Mutex::new(disk.entries)),
            last_failure: Arc::new(Mutex::new(HashMap::new())),
            connector_catalogs: Arc::new(Mutex::new(HashMap::new())),
            catalog_in_flight: Arc::new(Mutex::new(HashSet::new())),
            save_lock: Arc::new(Mutex::new(())),
            in_flight: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    async fn resolve_repo_paths(&self) -> Option<Vec<PathBuf>> {
        let Some(provider) = &self.repo_paths else {
            return Some(Vec::new());
        };
        match tokio::time::timeout(REPO_PATHS_TIMEOUT, provider()).await {
            Ok(Some(dirs)) => Some(dirs),
            Ok(None) => {
                tracing::warn!(code = "central_repo_discovery_failed", "central: descoberta de repositórios falhou");
                None
            }
            Err(_) => {
                tracing::warn!(code = "central_repo_discovery_timeout", "central: descoberta de repositórios expirou");
                None
            }
        }
    }

    /// Relê a configuração que não se leu: uma falha passageira do disco se desfaz sem reiniciar o servidor.
    fn retry_config(&self) -> Option<String> {
        let mut error = self.config_error.lock().unwrap_or_else(|e| e.into_inner());
        if error.is_some() {
            *error = match load_config(&self.hangar_dir) {
                Ok(config) => {
                    *self.config.lock().unwrap_or_else(|e| e.into_inner()) = config;
                    None
                }
                Err(reason) => Some(reason),
            };
        }
        error.clone()
    }

    pub fn config_snapshot(&self) -> CentralConfigSnapshot {
        self.retry_config();
        let cfg = self.config.lock().unwrap_or_else(|e| e.into_inner());
        let active = cfg.active_profile();
        CentralConfigSnapshot {
            k8s_selected: active.k8s_selected.clone(),
            trending_since: normalize_since(&active.trending_since).to_owned(),
            widget_order: active.widget_order.clone(),
            hidden_widgets: active.hidden_widgets.clone(),
            widget_spans: active.widget_spans.clone(),
            grid_columns: active.grid_columns,
            active_profile_id: active.id.clone(),
            profiles: cfg.profiles.clone(),
            native_visibility_migrated: cfg.native_visibility_migrated,
        }
    }

    pub fn update_config(&self, patch: CentralConfigPatch) -> Result<CentralConfigSnapshot, ConfigUpdateError> {
        // Adquire `save_lock` antes de ler e gravar para manter leitura, patch, disco e publicação
        // na mesma ordem entre clientes concorrentes, e só publica após a gravação ter sucesso.
        let _save_guard = self.save_lock.lock().unwrap_or_else(|e| e.into_inner());
        // Gravar o padrão por cima apagaria os perfis e atalhos que ainda estão no arquivo.
        if let Some(reason) = self.retry_config() {
            return Err(ConfigUpdateError::Storage(reason));
        }
        let mut next = self.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
        next.normalize();

        // Se a migração inicial de visibilidade dos widgets nativos chegou junto com a criação de perfil,
        // aplica no perfil atual antes de clonar para o novo perfil, preservando ambos coerentes.
        let mut hidden_already_migrated = false;
        if patch.native_visibility_migrated == Some(true) {
            if !next.native_visibility_migrated && patch.create_profile.is_some()
                && let Some(hidden) = patch.hidden_widgets.clone()
            {
                next.active_profile_mut().hidden_widgets = sanitize_id_list(hidden, 64);
                hidden_already_migrated = true;
            }
            next.native_visibility_migrated = true;
        }

        if let Some(raw_name) = patch.create_profile {
            let name = sanitize_profile_name(&raw_name)
                .ok_or_else(|| ConfigUpdateError::Validation("nome de perfil inválido".to_owned()))?;
            if next.profiles.len() >= MAX_PROFILES {
                return Err(ConfigUpdateError::Validation(format!(
                    "limite de {MAX_PROFILES} perfis atingido"
                )));
            }
            let id = make_profile_id(&name, &next.profiles);
            let mut cloned = next.active_profile().clone();
            cloned.id = id.clone();
            cloned.name = name;
            next.profiles.push(cloned);
            next.active_profile_id = id;
        }
        if let Some(target_id) = patch.active_profile_id {
            if next.profiles.iter().any(|p| p.id == target_id) {
                next.active_profile_id = target_id;
            } else {
                return Err(ConfigUpdateError::Validation("perfil não encontrado".to_owned()));
            }
        }
        if let Some(rename) = patch.rename_profile {
            let name = sanitize_profile_name(&rename.name)
                .ok_or_else(|| ConfigUpdateError::Validation("nome de perfil inválido".to_owned()))?;
            let profile = next
                .profiles
                .iter_mut()
                .find(|p| p.id == rename.id)
                .ok_or_else(|| ConfigUpdateError::Validation("perfil não encontrado".to_owned()))?;
            profile.name = name;
        }
        if let Some(delete_id) = patch.delete_profile {
            if next.profiles.len() <= 1 {
                return Err(ConfigUpdateError::Validation("não é possível excluir o único perfil".to_owned()));
            }
            let before = next.profiles.len();
            next.profiles.retain(|p| p.id != delete_id);
            if next.profiles.len() == before {
                return Err(ConfigUpdateError::Validation("perfil não encontrado".to_owned()));
            }
            if next.active_profile_id == delete_id {
                next.active_profile_id = next.profiles[0].id.clone();
            }
        }

        let active = next.active_profile_mut();
        if patch.reset_layout == Some(true) {
            active.widget_spans.clear();
            active.widget_order.clear();
            active.grid_columns = 0;
        }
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
            active.k8s_selected = clean;
        }
        if let Some(since) = patch.trending_since {
            active.trending_since = normalize_since(&since).to_owned();
        }
        if let Some(order) = patch.widget_order {
            active.widget_order = sanitize_id_list(order, 64);
        }
        if !hidden_already_migrated
            && let Some(hidden) = patch.hidden_widgets
        {
            active.hidden_widgets = sanitize_id_list(hidden, 64);
        }
        if let Some(spans) = patch.widget_spans {
            active.widget_spans = sanitize_spans(spans);
        }
        if let Some(cols) = patch.grid_columns {
            active.grid_columns = normalize_grid_columns(cols);
        }
        let target = match patch.shortcut_profile.as_deref() {
            Some(id) => next
                .profiles
                .iter_mut()
                .find(|p| p.id == id)
                .ok_or_else(|| ConfigUpdateError::Validation("perfil não encontrado".to_owned()))?,
            None => active,
        };
        // Tirar um atalho que já não existe é o estado pedido: dois cliques ou outro aparelho não viram erro.
        if let Some(remove_id) = patch.remove_shortcut {
            target.shortcuts.retain(|s| s.id != remove_id);
        }
        if let Some(raw) = patch.add_shortcut {
            let mut shortcut = sanitize_shortcut(raw)
                .ok_or_else(|| ConfigUpdateError::Validation("atalho inválido".to_owned()))?;
            if !target.shortcuts.iter().any(|s| same_shortcut_choice(s, &shortcut)) {
                if target.shortcuts.len() >= MAX_SHORTCUTS {
                    return Err(ConfigUpdateError::Validation(format!(
                        "limite de {MAX_SHORTCUTS} atalhos atingido"
                    )));
                }
                assign_shortcut_id(&mut shortcut, &target.shortcuts);
                target.shortcuts.push(shortcut);
            }
        }

        next.sync_flat_fields();
        save_json_atomic(&self.hangar_dir.join(CONFIG_FILE), &next)
            .map_err(ConfigUpdateError::Storage)?;
        *self.config.lock().unwrap_or_else(|e| e.into_inner()) = next.clone();
        let active = next.active_profile();
        Ok(CentralConfigSnapshot {
            k8s_selected: active.k8s_selected.clone(),
            trending_since: active.trending_since.clone(),
            widget_order: active.widget_order.clone(),
            hidden_widgets: active.hidden_widgets.clone(),
            widget_spans: active.widget_spans.clone(),
            grid_columns: active.grid_columns,
            active_profile_id: active.id.clone(),
            profiles: next.profiles,
            native_visibility_migrated: next.native_visibility_migrated,
        })
    }

    pub async fn update_config_async(
        self: &Arc<Self>,
        patch: CentralConfigPatch,
    ) -> Result<CentralConfigSnapshot, ConfigUpdateError> {
        let svc = Arc::clone(self);
        tokio::task::spawn_blocking(move || svc.update_config(patch))
            .await
            .map_err(|e| ConfigUpdateError::Storage(format!("falha interna ao salvar configuração: {e}")))?
    }

    /// Devolve os retratos dos widgets pedidos (e eventuais widgets de conectores habilitados),
    /// usando cache dentro do TTL e atualizando sob demanda o que estiver ausente ou expirado.
    pub async fn widgets(
        self: &Arc<Self>,
        requested_ids: Option<&[String]>,
        allow_stale: bool,
    ) -> CentralWidgetsResponse {
        let cfg = self.config_snapshot();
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
                git_worktrees::ID.to_owned(),
                docker_ports::ID.to_owned(),
                ci_pipelines::ID.to_owned(),
            ],
        };

        let mut seen_builtins = HashSet::new();
        let mut handles = Vec::new();
        for id in builtins_raw {
            if is_builtin(&id) && seen_builtins.insert(id.clone()) {
                let svc = Arc::clone(self);
                let sel = cfg.k8s_selected.clone();
                let since = cfg.trending_since.clone();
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
            k8s_selected: cfg.k8s_selected,
            trending_since: cfg.trending_since,
            widget_order: cfg.widget_order,
            hidden_widgets: cfg.hidden_widgets,
            widget_spans: cfg.widget_spans,
            grid_columns: cfg.grid_columns,
            active_profile_id: cfg.active_profile_id,
            profiles: cfg.profiles,
            native_visibility_migrated: cfg.native_visibility_migrated,
            config_error: self.config_error.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        }
    }

    /// Força atualização imediata de um único widget (botão manual de atualizar).
    pub async fn refresh_one(self: &Arc<Self>, id: &str) -> Result<WidgetSnapshot, String> {
        let cfg = self.config_snapshot();
        if is_builtin(id) {
            return self
                .resolve_widget(id, &cfg.k8s_selected, &cfg.trending_since, true, false)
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
                git_worktrees::ID => Some(match self.resolve_repo_paths().await {
                    Some(dirs) => git_worktrees::fetch(dirs).await,
                    None => git_worktrees::error_snapshot(REPO_DISCOVERY_FAILED),
                }),
                docker_ports::ID => Some(docker_ports::fetch().await),
                ci_pipelines::ID => Some(match self.resolve_repo_paths().await {
                    Some(dirs) => ci_pipelines::fetch(dirs).await,
                    None => ci_pipelines::error_snapshot(REPO_DISCOVERY_FAILED),
                }),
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
        let mut found = Vec::new();
        // Descobertas frias disparadas juntas e esperadas sob um prazo só: nenhuma fica sem tempo por causa de outra.
        let mut cold = Vec::new();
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
                // descoberta por um prazo curto, e ela segue em segundo plano se passar dele. Outra
                // leitura já esperando a mesma descoberta (`None`) recebe a lista sem ele.
                if let Some(task) = self.spawn_catalog_refresh(conn_id.clone(), conn_name.clone()) {
                    cold.push((conn_id, task));
                }
                continue;
            } else {
                self.refresh_connector_catalog(&conn_id, &conn_name).await
            };
            found.extend(specs);
        }
        let cold_deadline = tokio::time::Instant::now() + COLD_CATALOG_WAIT;
        for (conn_id, task) in cold {
            match tokio::time::timeout_at(cold_deadline, task).await {
                Ok(Ok(list)) => found.extend(list),
                Ok(Err(_)) => {
                    tracing::debug!(connector = %conn_id, "central descoberta de catálogo do conector caiu");
                }
                Err(_) => {
                    // A descoberta segue sozinha; marcado como conhecido, a próxima leitura não espera de novo.
                    self.connector_catalogs
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .entry(conn_id)
                        .or_default();
                }
            }
        }
        found
            .into_iter()
            .filter(|spec| {
                requested_ids.is_none_or(|filter| {
                    filter.iter().any(|wanted| wanted == &spec.full_id || wanted == "connectors")
                })
            })
            .collect()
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

fn sanitize_spans(spans: BTreeMap<String, WidgetSpan>) -> BTreeMap<String, WidgetSpan> {
    let mut clean = BTreeMap::new();
    for (id, span) in spans {
        let t = id.trim().to_owned();
        if !t.is_empty() && !t.chars().any(char::is_control) && t.len() <= MAX_WIDGET_ID_LEN {
            clean.insert(t, WidgetSpan::new(span.cols.clamp(1, 8), span.rows.clamp(1, 4)));
        }
        if clean.len() >= 64 {
            break;
        }
    }
    clean
}

fn normalize_grid_columns(cols: u8) -> u8 {
    match cols {
        4 | 6 | 8 => cols,
        _ => 0,
    }
}

fn sanitize_profile_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return None;
    }
    let clean: String = trimmed.chars().take(40).collect();
    (!clean.trim().is_empty()).then(|| clean.trim().to_owned())
}

/// Minúsculas ASCII e hífens, até 28 caracteres; vazio quando o nome não tem letra nem número ASCII.
fn slug(name: &str) -> String {
    let mut base = String::new();
    let mut last_dash = false;
    for ch in name.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            base.push(lower);
            last_dash = false;
        } else if !last_dash && !base.is_empty() {
            base.push('-');
            last_dash = true;
        }
        if base.len() >= 28 {
            break;
        }
    }
    base.trim_matches('-').to_owned()
}

fn make_profile_id(name: &str, existing: &[CentralProfile]) -> String {
    let base = slug(name);
    let stem = if base.is_empty() { "perfil" } else { base.as_str() };
    if !existing.iter().any(|p| p.id == stem) {
        return stem.to_owned();
    }
    for n in 2..=99 {
        let candidate = format!("{stem}-{n}");
        if !existing.iter().any(|p| p.id == candidate) {
            return candidate;
        }
    }
    format!("perfil-{}", existing.len() + 1)
}

const MAX_SHORTCUT_PATH: usize = 1024;

/// Texto aparado, sem caractere de controle e dentro do teto; vazio ou longo demais não vale.
fn clean_field(raw: &str, max: usize) -> Option<String> {
    let t = raw.trim();
    (!t.is_empty() && !t.chars().any(char::is_control) && t.chars().count() <= max).then(|| t.to_owned())
}

/// Campo opcional: vazio vira ausente; presente e inválido recusa o atalho inteiro (`None`).
fn optional_field(raw: Option<String>, max: usize) -> Option<Option<String>> {
    match raw {
        None => Some(None),
        Some(value) if value.trim().is_empty() => Some(None),
        Some(value) => clean_field(&value, max).map(Some),
    }
}

fn folder_name(path: &str) -> &str {
    let trimmed = path.trim_end_matches(['/', '\\']);
    trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed)
}

/// Pasta e agente são obrigatórios; o nome vazio vira o nome da pasta.
fn sanitize_shortcut(raw: CentralShortcut) -> Option<CentralShortcut> {
    let cwd = clean_field(&raw.cwd, MAX_SHORTCUT_PATH)?;
    let provider = clean_field(&raw.provider, 32)?;
    let name = sanitize_profile_name(&raw.name)
        .or_else(|| sanitize_profile_name(folder_name(&cwd)))
        .unwrap_or_else(|| cwd.chars().take(40).collect());
    let surface = optional_field(raw.surface, 16)?;
    if surface.as_deref().is_some_and(|s| s != "terminal" && s != "headless") {
        return None;
    }
    Some(CentralShortcut {
        id: raw.id.trim().to_owned(),
        name,
        machine: optional_field(raw.machine, 512)?,
        provider,
        account: optional_field(raw.account, MAX_SHORTCUT_PATH)?,
        model: optional_field(raw.model, 128)?,
        effort: optional_field(raw.effort, 32)?,
        surface,
        cwd,
    })
}

/// O que o atalho escolhe, sem id nem nome: duas pílulas iguais seriam a mesma escolha.
fn same_shortcut_choice(a: &CentralShortcut, b: &CentralShortcut) -> bool {
    a.machine == b.machine
        && a.cwd == b.cwd
        && a.provider == b.provider
        && a.account == b.account
        && a.model == b.model
        && a.effort == b.effort
        && a.surface == b.surface
}

fn valid_shortcut_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 40
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn make_shortcut_id(name: &str, existing: &[CentralShortcut]) -> String {
    let base = slug(name);
    let stem = if base.is_empty() { "atalho" } else { base.as_str() };
    let taken = |id: &str| existing.iter().any(|s| s.id == id);
    if !taken(stem) {
        return stem.to_owned();
    }
    (2..).map(|n| format!("{stem}-{n}")).find(|c| !taken(c)).unwrap_or_default()
}

/// Id inválido ou já usado na lista ganha outro, a partir do nome.
fn assign_shortcut_id(shortcut: &mut CentralShortcut, existing: &[CentralShortcut]) {
    if !valid_shortcut_id(&shortcut.id) || existing.iter().any(|s| s.id == shortcut.id) {
        shortcut.id = make_shortcut_id(&shortcut.name, existing);
    }
}

/// Atalhos lidos do disco: os inválidos saem, ids repetidos ganham outro e o teto vale.
fn sanitize_saved_shortcuts(list: Vec<CentralShortcut>) -> Vec<CentralShortcut> {
    let mut clean: Vec<CentralShortcut> = Vec::new();
    for raw in list {
        let Some(mut shortcut) = sanitize_shortcut(raw) else { continue };
        assign_shortcut_id(&mut shortcut, &clean);
        clean.push(shortcut);
        if clean.len() >= MAX_SHORTCUTS {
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
        github_trending::ID
            | github_activity::ID
            | gitlab_activity::ID
            | kubernetes::ID
            | git_worktrees::ID
            | docker_ports::ID
            | ci_pipelines::ID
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

/// A configuração gravada; sem arquivo, a padrão. `Err` = o arquivo existe e não se leu.
fn load_config(hangar_dir: &Path) -> Result<CentralConfig, String> {
    let path = hangar_dir.join(CONFIG_FILE);
    let read = match hangar_core::fs::read_replaced(&path) {
        Ok(bytes) => serde_json::from_slice::<CentralConfig>(&bytes).map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(CentralConfig::default()),
        Err(e) => Err(e.to_string()),
    };
    let mut config = read.map_err(|reason| {
        if crate::warn_limit::allow(None, "central_config_unreadable") {
            tracing::warn!(code = "central_config_unreadable", %reason, "configuração da Central ilegível; o arquivo fica como está");
        }
        format!("não consegui ler a configuração da Central em {}: {reason}", path.display())
    })?;
    config.normalize();
    Ok(config)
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
            Ok(snap) => json_response(StatusCode::OK, json!(snap)),
            Err(err) => detail(err.status(), "central_config_failed", err.message(), json!({})),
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

        let snap = svc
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
                ..Default::default()
            })
            .unwrap();
        assert_eq!(snap.k8s_selected, vec!["dev ", "prod-cluster"]);
        assert_eq!(snap.trending_since, "weekly");
        assert_eq!(snap.widget_order, vec!["github-trending", "quotas"]);
        assert_eq!(snap.hidden_widgets, vec!["connector:demo:notas"]);

        // Recarrega do disco para confirmar persistência.
        let host2 = hangar_connectors::Host::new(Registry::new(dir.path().join("connectors.json")), HostOptions::default());
        let svc2 = CentralWidgetService::new(dir.path().to_path_buf(), dir.path().to_path_buf(), host2);
        let loaded = svc2.config_snapshot();
        assert_eq!(loaded.k8s_selected, vec!["dev ", "prod-cluster"]);
        assert_eq!(loaded.trending_since, "weekly");
        assert_eq!(loaded.widget_order, vec!["github-trending", "quotas"]);
        assert_eq!(loaded.hidden_widgets, vec!["connector:demo:notas"]);
    }

    #[test]
    fn unreadable_config_is_never_overwritten_and_recovers_without_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CONFIG_FILE);
        std::fs::write(&path, "{quebrado").unwrap();
        let host = hangar_connectors::Host::new(Registry::new(dir.path().join("connectors.json")), HostOptions::default());
        let svc = CentralWidgetService::new(dir.path().to_path_buf(), dir.path().to_path_buf(), host);
        let weekly = || CentralConfigPatch { trending_since: Some("weekly".into()), ..Default::default() };

        assert_eq!(svc.config_snapshot().active_profile_id, "default");
        let error = svc.update_config(weekly()).unwrap_err();
        assert!(matches!(&error, ConfigUpdateError::Storage(reason) if reason.contains(CONFIG_FILE)), "{error:?}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{quebrado");

        std::fs::write(&path, r#"{"active_profile_id":"infra","profiles":[{"id":"infra","name":"Infra"}]}"#).unwrap();
        assert_eq!(svc.config_snapshot().active_profile_id, "infra");
        let saved = svc.update_config(weekly()).unwrap();
        assert_eq!((saved.active_profile_id.as_str(), saved.trending_since.as_str()), ("infra", "weekly"));
    }

    #[test]
    fn profiles_lifecycle_migrates_legacy_and_isolates_bento_spans() {
        let dir = tempfile::tempdir().unwrap();
        // Grava um arquivo legado sem `profiles` para validar migração retroativa.
        std::fs::write(
            dir.path().join(CONFIG_FILE),
            r#"{"k8s_selected":["prod"],"trending_since":"weekly","widget_order":["quotas"],"hidden_widgets":["fleet"]}"#,
        )
        .unwrap();
        let host = hangar_connectors::Host::new(Registry::new(dir.path().join("connectors.json")), HostOptions::default());
        let svc = CentralWidgetService::new(dir.path().to_path_buf(), dir.path().to_path_buf(), host);

        let initial = svc.config_snapshot();
        assert_eq!(initial.active_profile_id, "default");
        assert_eq!(initial.profiles.len(), 1);
        assert_eq!(initial.k8s_selected, vec!["prod"]);
        assert_eq!(initial.hidden_widgets, vec!["fleet"]);
        assert!(!initial.native_visibility_migrated);

        // Cria perfil "Infra" com migração de visibilidade dos nativos: aplica no atual antes de clonar.
        let mut infra_spans = BTreeMap::new();
        infra_spans.insert("kubernetes".into(), WidgetSpan::new(3, 3));
        infra_spans.insert("machine".into(), WidgetSpan::new(9, 7)); // clampado para 8x4
        let infra = svc
            .update_config(CentralConfigPatch {
                create_profile: Some("Infra DevOps".into()),
                widget_spans: Some(infra_spans),
                grid_columns: Some(6),
                hidden_widgets: Some(vec!["fleet".into(), "usage".into()]),
                native_visibility_migrated: Some(true),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(infra.active_profile_id, "infra-devops");
        assert_eq!(infra.profiles.len(), 2);
        assert!(infra.native_visibility_migrated);
        assert_eq!(infra.widget_spans.get("kubernetes"), Some(&WidgetSpan::new(3, 3)));
        assert_eq!(infra.widget_spans.get("machine"), Some(&WidgetSpan::new(8, 4)));
        assert_eq!(infra.grid_columns, 6);
        assert_eq!(infra.hidden_widgets, vec!["fleet", "usage"]);

        // Personaliza hidden_widgets apenas no perfil "infra-devops".
        let infra_custom = svc
            .update_config(CentralConfigPatch {
                hidden_widgets: Some(vec!["github-trending".into()]),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(infra_custom.hidden_widgets, vec!["github-trending"]);

        // Volta para o perfil "default": spans vazios e hidden migrados preservados sem contaminação.
        let back = svc
            .update_config(CentralConfigPatch {
                active_profile_id: Some("default".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(back.active_profile_id, "default");
        assert!(back.widget_spans.is_empty());
        assert_eq!(back.hidden_widgets, vec!["fleet", "usage"]);

        // Renomeia e exclui o perfil "infra-devops"; recusar excluir o último restante.
        let renamed = svc
            .update_config(CentralConfigPatch {
                rename_profile: Some(hangar_api::central::CentralProfileRename {
                    id: "infra-devops".into(),
                    name: "Operação".into(),
                }),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(renamed.profiles[1].name, "Operação");

        let after_del = svc
            .update_config(CentralConfigPatch {
                delete_profile: Some("infra-devops".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(after_del.profiles.len(), 1);
        assert!(
            svc.update_config(CentralConfigPatch {
                delete_profile: Some("default".into()),
                ..Default::default()
            })
            .is_err()
        );
    }

    fn service(dir: &tempfile::TempDir) -> Arc<CentralWidgetService> {
        let host = hangar_connectors::Host::new(Registry::new(dir.path().join("connectors.json")), HostOptions::default());
        CentralWidgetService::new(dir.path().to_path_buf(), dir.path().to_path_buf(), host)
    }

    fn shortcut(cwd: &str) -> CentralShortcut {
        CentralShortcut {
            cwd: cwd.into(),
            provider: "claude".into(),
            machine: Some("http://127.0.0.1:8765".into()),
            account: Some("/home/u/.claude".into()),
            model: Some("opus".into()),
            effort: Some("high".into()),
            surface: Some("headless".into()),
            ..Default::default()
        }
    }

    fn add(svc: &CentralWidgetService, s: CentralShortcut) -> Result<CentralConfigSnapshot, ConfigUpdateError> {
        svc.update_config(CentralConfigPatch { add_shortcut: Some(s), ..Default::default() })
    }

    fn active_shortcuts(snap: &CentralConfigSnapshot) -> Vec<CentralShortcut> {
        snap.profiles.iter().find(|p| p.id == snap.active_profile_id).unwrap().shortcuts.clone()
    }

    #[test]
    fn shortcuts_are_sanitized_added_once_and_removed_from_the_active_profile() {
        let dir = tempfile::tempdir().unwrap();
        let svc = service(&dir);
        let mut raw = shortcut("  /home/u/Projetos/hangar/ ");
        raw.name = "   ".into();
        raw.model = Some("  ".into());
        let snap = add(&svc, raw.clone()).unwrap();
        let saved = active_shortcuts(&snap);
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].id, "hangar");
        assert_eq!(saved[0].name, "hangar");
        assert_eq!(saved[0].cwd, "/home/u/Projetos/hangar/");
        assert_eq!(saved[0].model, None);

        // A mesma escolha de novo não vira segunda pílula, mesmo com outro nome.
        raw.name = "Outro nome".into();
        assert_eq!(active_shortcuts(&add(&svc, raw).unwrap()).len(), 1);

        // O atalho fica gravado no disco e só no perfil ativo.
        let reloaded = service(&dir).config_snapshot();
        assert_eq!(active_shortcuts(&reloaded), saved);
        svc.update_config(CentralConfigPatch { create_profile: Some("Trabalho".into()), ..Default::default() }).unwrap();
        let other = svc
            .update_config(CentralConfigPatch { remove_shortcut: Some("hangar".into()), ..Default::default() })
            .unwrap();
        assert!(active_shortcuts(&other).is_empty());
        let back = svc
            .update_config(CentralConfigPatch { active_profile_id: Some("default".into()), ..Default::default() })
            .unwrap();
        assert_eq!(active_shortcuts(&back), saved);

        // Tirar de novo o que já saiu não é erro.
        svc.update_config(CentralConfigPatch { remove_shortcut: Some("hangar".into()), ..Default::default() }).unwrap();
        assert!(
            svc.update_config(CentralConfigPatch { remove_shortcut: Some("hangar".into()), ..Default::default() })
                .is_ok()
        );
    }

    #[test]
    fn shortcuts_stop_at_twelve_per_profile() {
        let dir = tempfile::tempdir().unwrap();
        let svc = service(&dir);
        for n in 0..MAX_SHORTCUTS {
            add(&svc, shortcut(&format!("/p/projeto-{n}"))).unwrap();
        }
        let refused = add(&svc, shortcut("/p/mais-um"));
        assert!(matches!(refused, Err(ConfigUpdateError::Validation(_))));
        assert_eq!(active_shortcuts(&svc.config_snapshot()).len(), MAX_SHORTCUTS);
        // A escolha que já existe continua aceita no teto: nada muda.
        assert!(add(&svc, shortcut("/p/projeto-0")).is_ok());
    }

    #[test]
    fn shortcut_ids_are_generated_when_missing_invalid_or_taken() {
        let dir = tempfile::tempdir().unwrap();
        let svc = service(&dir);
        let mut first = shortcut("/p/app");
        first.id = "meu-atalho".into();
        let mut bad = shortcut("/q/app");
        bad.id = "Bad Id!".into();
        let mut taken = shortcut("/r/app");
        taken.id = "meu-atalho".into();
        let mut accents = shortcut("/s/çã");
        accents.name = "çã".into();
        for s in [first, bad, taken, accents] {
            add(&svc, s).unwrap();
        }
        let ids: Vec<String> = active_shortcuts(&svc.config_snapshot()).into_iter().map(|s| s.id).collect();
        assert_eq!(ids, ["meu-atalho", "app", "app-2", "atalho"]);
    }

    #[test]
    fn invalid_shortcuts_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let svc = service(&dir);
        let mut no_cwd = shortcut("  ");
        no_cwd.name = "x".into();
        let mut control = shortcut("/p/app");
        // Nas pontas o caractere de controle sai com o espaço; no meio, recusa.
        control.account = Some("/home/u/.cl\u{7}aude".into());
        let mut surface = shortcut("/p/app");
        surface.surface = Some("janela".into());
        let mut no_provider = shortcut("/p/app");
        no_provider.provider = String::new();
        for s in [no_cwd, control, surface, no_provider] {
            assert!(matches!(add(&svc, s), Err(ConfigUpdateError::Validation(_))));
        }
        assert!(active_shortcuts(&svc.config_snapshot()).is_empty());
    }

    #[test]
    fn new_profile_copies_the_active_shortcuts() {
        let dir = tempfile::tempdir().unwrap();
        let svc = service(&dir);
        add(&svc, shortcut("/p/app")).unwrap();
        let created = svc
            .update_config(CentralConfigPatch { create_profile: Some("Infra".into()), ..Default::default() })
            .unwrap();
        assert_eq!(created.active_profile_id, "infra");
        assert_eq!(active_shortcuts(&created).len(), 1);
        assert_eq!(active_shortcuts(&created)[0].cwd, "/p/app");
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
