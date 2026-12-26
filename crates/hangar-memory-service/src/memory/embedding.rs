//! A permissão é local ao projeto. O trabalhador não mantém uma fila com o texto das notas.
mod openrouter;
mod search;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, SecondsFormat, Utc};
use futures_util::{FutureExt, future::BoxFuture};
use hangar_memory::Error;
use hangar_memory::semantic::{self, PROFILE};
use hangar_memory::settings::{self, SemanticGrant};
use hangar_memory::store::{Stamp, Store};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Notify, Semaphore};
use tokio::time::Instant as Clock;

use super::MemoryState;
use openrouter::Failure;
pub(super) use search::{automatic, drafts, local_results, query, results_with_local};

type Answer = Result<Vec<Vec<f32>>, Failure>;
type Version = (String, u64);

struct Sending {
    response: BoxFuture<'static, Answer>,
    version: Version,
}

struct Block {
    error: Failure,
    until: Instant,
    version: Version,
}

#[derive(Clone, PartialEq, Eq)]
struct StatusKey {
    stamp: Stamp,
    generation: u64,
    semantic_revision: u64,
    enabled: bool,
    paused: bool,
    available: bool,
    blocked: Option<Failure>,
    failing: Option<Failing>,
}

/// O disco na última revisão que achou completo o índice de um projeto.
#[derive(Clone)]
struct Reviewed {
    store: Store,
    disk: u64,
    generation: u64,
    nonce: String,
    until: Clock,
}

pub struct Service {
    #[cfg(test)]
    transport: Option<fn(&[&str]) -> Result<Vec<Vec<f32>>, Failure>>,
    wake: Notify,
    queries: Semaphore,
    active_batch: Arc<Mutex<Option<String>>>,
    failures: Mutex<HashMap<String, Block>>,
    status_cache: Mutex<HashMap<String, (StatusKey, Value)>>,
    reviewed: Mutex<HashMap<String, Reviewed>>,
}

impl Default for Service {
    fn default() -> Self {
        Self {
            #[cfg(test)]
            transport: Some(|_| panic!("envio externo inesperado")),
            wake: Notify::new(),
            queries: Semaphore::new(2),
            active_batch: Arc::default(),
            failures: Mutex::default(),
            status_cache: Mutex::default(),
            reviewed: Mutex::default(),
        }
    }
}

impl Service {
    pub(crate) fn changed(&self) {
        self.status_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
        self.wake.notify_one();
    }

    #[cfg(test)]
    pub(crate) fn take_wake(&self) -> bool {
        std::pin::pin!(self.wake.notified()).enable()
    }

    fn start(
        &self,
        credential: ResolvedCredential,
        inputs: Vec<String>,
        timeout: Duration,
    ) -> Sending {
        let version = version(&credential);
        let token = credential.secret;
        #[cfg(test)]
        let mock = self.transport;
        let mut response = async move {
            let inputs = inputs.iter().map(String::as_str).collect::<Vec<_>>();
            #[cfg(test)]
            if let Some(transport) = mock {
                return transport(&inputs);
            }
            openrouter::embed(&token, &inputs, timeout).await
        }
        .boxed();
        // Inicia o POST sob as travas da credencial e da memória. A espera de rede fica fora delas.
        if let Some(answer) = response.as_mut().now_or_never() {
            response = futures_util::future::ready(answer).boxed();
        }
        Sending { response, version }
    }

    fn observed(&self, current: &Version) {
        self.failures
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|_, block| {
                !matches!(block.error, Failure::InvalidKey | Failure::Quota)
                    || &block.version == current
            });
    }

    fn remember(&self, grant: &SemanticGrant, failure: Failure, version: Version) {
        let delay = match failure {
            Failure::InvalidKey => 3600,
            Failure::Quota => 600,
            Failure::Unavailable => 60,
            // A espera do lote sem resposta ou recusado fica na marca em disco.
            Failure::Rejected(_) | Failure::Unconfirmed => return,
        };
        let mut errors = self
            .failures
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        errors.retain(|_, block| block.until > Instant::now());
        errors.insert(
            grant.nonce.clone(),
            Block {
                error: failure,
                version,
                until: Instant::now() + Duration::from_secs(delay),
            },
        );
    }

    fn blocked(&self, grant: &SemanticGrant) -> Option<Failure> {
        self.failures
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&grant.nonce)
            .filter(|block| block.until > Instant::now())
            .map(|block| block.error)
    }
}

const CREDENTIAL: &str = "OpenRouter Memória";

struct ResolvedCredential {
    id: String,
    updated_at: f64,
    secret: zeroize::Zeroizing<String>,
    _vault_lease: Option<Box<dyn std::any::Any + Send + Sync>>,
}

impl From<crate::api_keys::ResolvedSemanticKey> for ResolvedCredential {
    fn from(bound: crate::api_keys::ResolvedSemanticKey) -> Self {
        Self {
            id: bound.id,
            updated_at: bound.updated_at,
            secret: bound.secret,
            _vault_lease: None,
        }
    }
}

// Prioriza a chave OpenRouter vinculada no cadastro central (`Chaves de API`) e mantém leitura
// do Cofre legado como reserva sem copiar segredos do Cofre para texto puro.
async fn key(st: &MemoryState) -> Option<ResolvedCredential> {
    let central = crate::api_keys::with_semantic_key_lock(st, |opt| {
        opt.map(|bound| {
            let cred = ResolvedCredential::from(bound);
            st.embeddings.observed(&version(&cred));
            cred
        })
    });
    if let Some(cred) = central {
        return Some(cred);
    }
    let entry = tokio::time::timeout(Duration::from_secs(1), st.host.vault_entry(CREDENTIAL))
        .await
        .ok()??;
    let valid_token = entry.password.starts_with("sk-or-")
        && entry.password.len() > 10
        && entry.password.bytes().all(|b| b.is_ascii_graphic());
    if !valid_token {
        return None;
    }
    let cred = ResolvedCredential {
        id: entry.id,
        updated_at: entry.updated_at,
        secret: entry.password,
        _vault_lease: Some(entry.lease),
    };
    st.embeddings.observed(&version(&cred));
    Some(cred)
}

fn version(cred: &ResolvedCredential) -> Version {
    (cred.id.clone(), cred.updated_at.to_bits())
}

fn diagnostic(st: &MemoryState) {
    st.diag.report(
        "rust.memory_embedding_unavailable",
        "",
        "memory_embedding_unavailable",
        "busca por texto mantida",
    );
    tracing::debug!("busca por significado temporariamente indisponível");
}

pub(super) async fn available(st: &MemoryState) -> bool {
    key(st).await.is_some()
}

/// Segundos até a próxima tentativa, conforme as falhas seguidas.
const WAITS: [i64; 4] = [5 * 60, 15 * 60, 3600, 6 * 3600];
/// Com menos falhas seguidas que isto o projeto ainda aparece como preparando.
const SUSPENDED_AFTER: u32 = 3;
/// Recusas seguidas antes de a nota sozinha no lote ficar de fora.
const SKIP_AFTER: u32 = 3;
const PROBE: &str = "Hangar";
/// De quanto em quanto o projeto parado é revisto assim mesmo: a referência do Git trocada por fora
/// não muda o carimbo do disco.
const REVIEW_EVERY: Duration = Duration::from_secs(10 * 60);

/// O que a falha do lote de um projeto deixa em disco, para a nova tentativa sobreviver a um
/// reinício. O sucesso apaga.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Marker {
    /// Lotes seguidos sem resposta ou recusados.
    attempts: u32,
    /// Recusas seguidas de `refused_text` sozinho no lote: num lote maior a culpa não é de uma nota.
    refused: u32,
    /// Hash do texto recusado sozinho; outro texto, ou a nota editada, recomeça a contagem.
    refused_text: Option<String>,
    /// Segundos desde 1970.
    retry_at: i64,
    /// Textos no próximo lote; `None` = o lote inteiro.
    limit: Option<usize>,
}

impl Marker {
    fn read(path: &Path) -> Option<Self> {
        let bytes = match std::fs::read(path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
            other => other.unwrap_or_default(),
        };
        // A marca vazia é da versão que suspendia para sempre: vale uma falha e já pode tentar.
        Some(serde_json::from_slice(&bytes).unwrap_or_else(|_| Self {
            attempts: 1,
            ..Self::default()
        }))
    }

    fn write(&self, path: &Path) -> Result<(), Error> {
        let data = serde_json::to_vec(self).map_err(|_| Error::Unavailable)?;
        Ok(hangar_core::fs::atomic_write(path, &data)?)
    }

    /// O lote que vai sair já conta como sem resposta: se o processo cair, a marca está certa.
    fn sending(&self, now: i64) -> Self {
        let attempts = self.attempts.saturating_add(1);
        Self {
            attempts,
            refused: 0,
            refused_text: None,
            retry_at: now + WAITS[(attempts as usize - 1).min(WAITS.len() - 1)],
            limit: self.limit,
        }
    }

    // O teto cobre o relógio que andou para trás depois da marca.
    fn waiting(&self, now: i64) -> bool {
        self.retry_at > now && self.retry_at - now <= WAITS[WAITS.len() - 1]
    }
}

fn marker_path(st: &MemoryState, grant: &SemanticGrant) -> PathBuf {
    st.hangar_dir.join("memory").join(format!(
        "unconfirmed-{}",
        hangar_core::ids::sha256_hex(grant.nonce.as_bytes())
    ))
}

struct Receipt {
    active: Arc<Mutex<Option<String>>>,
    path: PathBuf,
    before: Option<Marker>,
    marker: Marker,
}

impl Receipt {
    // Quem chama segura a trava da memória, então a marca vencida só tem um novo dono.
    fn reserve(st: &MemoryState, grant: &SemanticGrant) -> Result<Self, Error> {
        let mut active = st
            .embeddings
            .active_batch
            .lock()
            .map_err(|_| Error::Unavailable)?;
        if active.is_some() {
            return Err(Error::Conflict);
        }
        let path = marker_path(st, grant);
        let before = Marker::read(&path);
        let now = Utc::now().timestamp();
        if before.as_ref().is_some_and(|marker| marker.waiting(now)) {
            return Err(Error::Conflict);
        }
        let marker = before.clone().unwrap_or_default().sending(now);
        marker.write(&path)?;
        *active = Some(grant.nonce.clone());
        Ok(Self {
            active: st.embeddings.active_batch.clone(),
            path,
            before,
            marker,
        })
    }

    fn finish(self) -> Result<(), Error> {
        settings::remove_if_present(&self.path)
    }

    /// Chave, cota ou provedor fora do ar não contam: a marca volta ao que era.
    fn restore(self) -> Result<(), Error> {
        match &self.before {
            Some(before) => before.write(&self.path),
            None => settings::remove_if_present(&self.path),
        }
    }

    /// Lote recusado: o próximo leva metade dos textos, até a nota ruim ficar sozinha.
    fn refuse(&mut self, batch: &[semantic::Unit]) -> Result<(), Error> {
        if let [alone] = batch {
            let before = self
                .before
                .as_ref()
                .filter(|before| before.refused_text.as_ref() == Some(&alone.hash))
                .map_or(0, |before| before.refused);
            self.marker.refused = before + 1;
            self.marker.refused_text = Some(alone.hash.clone());
        } else {
            self.marker.limit = Some(batch.len() / 2);
            // Um lote menor é outro pedido: não herda a espera longa.
            self.marker.retry_at = Utc::now().timestamp() + WAITS[0];
        }
        self.marker.write(&self.path)
    }
}

impl Drop for Receipt {
    fn drop(&mut self) {
        // Cancelamento ou desligamento deixa a marca no disco, que vence e libera nova tentativa.
        self.active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
    }
}

fn blocked(st: &MemoryState, grant: &SemanticGrant) -> Option<Failure> {
    st.embeddings.blocked(grant)
}

fn waiting(st: &MemoryState, grant: &SemanticGrant) -> bool {
    Marker::read(&marker_path(st, grant))
        .is_some_and(|marker| marker.waiting(Utc::now().timestamp()))
}

/// Falhas seguidas do projeto e quando ele tenta de novo, para o estado mostrado ao dono.
#[derive(Clone, PartialEq, Eq)]
struct Failing {
    failures: u32,
    retry_at: Option<i64>,
}

fn failing(st: &MemoryState, grant: &SemanticGrant) -> Option<Failing> {
    let sending = st
        .embeddings
        .active_batch
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        == Some(&grant.nonce);
    let marker = Marker::read(&marker_path(st, grant))?;
    // O lote em envio já está na conta da marca, mas ainda não falhou.
    let failures = marker.attempts.saturating_sub(u32::from(sending));
    (failures > 0).then(|| Failing {
        failures,
        retry_at: (!sending && marker.waiting(Utc::now().timestamp())).then_some(marker.retry_at),
    })
}

/// O próximo lote, no tamanho que a última recusa deixou.
fn next_plan(st: &MemoryState, store: &Store, grant: &SemanticGrant) -> Result<semantic::Plan, Error> {
    let mut plan = semantic::plan(store)?;
    if let Some(limit) = Marker::read(&marker_path(st, grant)).and_then(|marker| marker.limit) {
        plan.batch.truncate(limit.max(1));
    }
    Ok(plan)
}

fn active_consent(id: &str, grant: &SemanticGrant) -> String {
    hangar_core::ids::sha256_hex(format!("{id}\0{PROFILE}\0{}", grant.nonce).as_bytes())
}

fn permission(st: &MemoryState, project: &str) -> Option<SemanticGrant> {
    let current = settings::read(&st.hangar_dir).ok()?;
    if !current.enabled || settings::paused(&st.hangar_dir.join("memory"), project) {
        return None;
    }
    current
        .semantic_grant(project)
        .filter(|grant| grant.profile == PROFILE && !grant.nonce.is_empty())
}

pub(super) fn enabled_for(st: &MemoryState, project: &str) -> bool {
    permission(st, project).is_some()
}

pub(super) fn status(st: &MemoryState, store: &Store, available: bool) -> Result<Value, Error> {
    let id = store.project_id()?;
    let config = settings::read(&st.hangar_dir)?;
    let grant = config
        .semantic_grant(id)
        .filter(|grant| grant.profile == PROFILE);
    let grant = grant.as_ref();
    let paused = settings::paused(&st.hangar_dir.join("memory"), id);
    let (mut total, mut indexed) = (0, 0);
    let mut retry_at = None;
    let state = match grant {
        Some(_) if paused => "paused",
        Some(_) if !available => "no_key",
        Some(grant) => match semantic::plan(store) {
            Ok(plan) => {
                total = plan.total;
                indexed = plan.indexed;
                // Índice completo não tem lote para falhar: a marca que sobrou não conta.
                let failing = failing(st, grant).filter(|_| !plan.ready);
                retry_at = failing.as_ref().and_then(|failing| failing.retry_at);
                let suspended = failing.is_some_and(|f| f.failures >= SUSPENDED_AFTER);
                match blocked(st, grant) {
                    Some(Failure::InvalidKey) => "invalid_key",
                    Some(Failure::Quota) => "quota",
                    Some(_) => "unavailable",
                    None if plan.ready => "ready",
                    None if suspended => "suspended",
                    None => "indexing",
                }
            }
            Err(_) => "unavailable",
        },
        None if paused => "paused",
        None => "off",
    };
    let consent = grant
        .map(|grant| active_consent(id, grant))
        .unwrap_or_default();
    let mut status = json!({"enabled":grant.is_some(),"available":available,"state":state,
        "total":total,"indexed":indexed,"profile":PROFILE,"consent_id":consent});
    if let Some(at) = retry_at.and_then(|at| DateTime::from_timestamp(at, 0)) {
        status["retry_at"] = json!(at.to_rfc3339_opts(SecondsFormat::Secs, true));
    }
    Ok(status)
}

pub(super) fn attach_status(st: &MemoryState, store: &Store, response: &mut Value, available: bool) {
    // Falha no índice opcional não bloqueia o resultado do FTS ou a pausa.
    let Ok(config) = settings::read(&st.hangar_dir) else {
        return;
    };
    attach_status_with(st, store, response, available, &config, store.status_stamp());
}

/// Como [attach_status], com a configuração e o carimbo que quem chama já leu: a lista de
/// projetos não relê os dois a cada projeto.
pub(super) fn attach_status_with(
    st: &MemoryState,
    store: &Store,
    response: &mut Value,
    available: bool,
    config: &settings::Settings,
    stamp: Stamp,
) {
    let Ok(id) = store.project_id() else {
        return;
    };
    let grant = config
        .semantic_grant(id)
        .filter(|grant| grant.profile == PROFILE);
    let grant = grant.as_ref();
    let key = StatusKey {
        stamp,
        generation: config.generation,
        semantic_revision: config.semantic_revision,
        enabled: grant.is_some(),
        paused: settings::paused(&st.hangar_dir.join("memory"), id),
        available,
        blocked: grant.and_then(|g| blocked(st, g)),
        failing: grant.and_then(|g| failing(st, g)),
    };
    if let Some((cached_key, cached_val)) = st
        .embeddings
        .status_cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(id)
        && cached_key == &key
    {
        response["semantic"] = cached_val.clone();
        return;
    }
    if let Ok(value) = status(st, store, available) {
        st.embeddings
            .status_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(id.to_owned(), (key, value.clone()));
        response["semantic"] = value;
    }
}

/// Projetos e camadas com envio autorizado pela escolha única.
fn granted(st: &MemoryState, config: &settings::Settings) -> Vec<(String, SemanticGrant)> {
    if config.semantic_all.is_none() {
        return Vec::new();
    }
    let Ok(projects) = hangar_memory::project::list_projects(&st.hangar_dir.join("memory")) else {
        return Vec::new();
    };
    projects
        .into_iter()
        .filter_map(|project| {
            let grant = config.semantic_grant(&project.id)?;
            Some((project.id, grant))
        })
        .collect()
}

pub fn spawn(st: Arc<MemoryState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut wait = Duration::ZERO;
        // Entre lotes seguidos, só os projetos que ainda têm o que indexar; um aviso de mudança
        // ou a volta normal conferem todos e só releem os que mudaram.
        let mut busy: Option<HashSet<String>> = None;
        // Os passes rápidos não adiam para sempre um projeto que saiu de um bloqueio vencido.
        let mut full_pass = Instant::now();
        // O defeito local (índice que não abre) não tem marca de espera e volta a cada passe: um aviso basta.
        let mut stuck: HashSet<String> = HashSet::new();
        loop {
            let woken = tokio::select! {
                _ = tokio::time::sleep(wait) => false,
                _ = st.embeddings.wake.notified() => true,
            };
            let only = busy
                .take()
                .filter(|_| !woken && full_pass.elapsed() < Duration::from_secs(30));
            if only.is_none() {
                full_pass = Instant::now();
            }
            wait = Duration::from_secs(30);
            let Ok(config) = settings::read(&st.hangar_dir) else {
                continue;
            };
            if !config.enabled {
                continue;
            }
            if only.is_none()
                && let Err(error) = settings::forget_legacy_grants(&st.hangar_dir)
            {
                tracing::debug!(?error, "Permissões antigas da busca ainda não apagadas");
            }
            let mut next = HashSet::new();
            let projects = granted(&st, &config);
            if only.is_none() {
                st.embeddings
                    .reviewed
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .retain(|id, _| projects.iter().any(|(project, _)| project == id));
            }
            for (id, grant) in projects {
                if only.as_ref().is_some_and(|ids| !ids.contains(&id)) {
                    continue;
                }
                // Um aviso de mudança passa pela espera: apagar a nota ruim pode completar o índice.
                if grant.profile != PROFILE
                    || blocked(&st, &grant) == Some(Failure::Unavailable)
                    || (!woken && waiting(&st, &grant))
                {
                    continue;
                }
                if unchanged(&st, config.generation, &id, &grant).await {
                    continue;
                }
                match advance(&st, config.generation, &id, &grant).await {
                    Ok(more) => {
                        stuck.remove(&id);
                        if more {
                            next.insert(id);
                        }
                    }
                    Err(Error::Disabled | Error::Conflict) => {}
                    Err(error) => {
                        if stuck.insert(id.clone()) {
                            tracing::warn!(code = "memory_embedding_unavailable", project = %id, ?error, "a busca pelo sentido de um projeto não avançou");
                        }
                    }
                }
            }
            if !next.is_empty() {
                wait = Duration::from_millis(50);
                busy = Some(next);
            }
        }
    })
}

fn with_project<T>(
    st: &MemoryState,
    generation: u64,
    id: &str,
    grant: &SemanticGrant,
    action: impl FnOnce(&Store) -> Result<T, Error>,
) -> Result<T, Error> {
    settings::with_enabled(&st.hangar_dir, generation, |root| {
        if id.len() != 64
            || !id.bytes().all(|v| v.is_ascii_hexdigit())
            || grant.profile != PROFILE
            || !same_grant(settings::read(&st.hangar_dir)?.semantic_grant(id), grant)
        {
            return Err(Error::Disabled);
        }
        let private = settings::private_root(root)?;
        let path = hangar_memory::project::project_dir(root, id, None)?;
        if private.is_symlink() || path.is_symlink() || !path.is_dir() {
            return Err(Error::UnknownProject);
        }
        let store = hangar_memory::project::open_store(root, id, None)?;
        action(&store)
    })
}

/// [with_project] fora da thread assíncrona.
async fn in_project<T: Send + 'static>(
    st: &Arc<MemoryState>,
    generation: u64,
    id: &str,
    grant: &SemanticGrant,
    action: impl FnOnce(&MemoryState, &Store, &SemanticGrant) -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    let (state, project, permit) = (st.clone(), id.to_owned(), grant.clone());
    tokio::task::spawn_blocking(move || {
        with_project(&state, generation, &project, &permit, |store| {
            action(&state, store, &permit)
        })
    })
    .await
    .unwrap_or(Err(Error::Unavailable))
}

/// Nada mudou no disco desde que o índice foi achado completo: a volta dispensa as travas e a releitura.
async fn unchanged(st: &MemoryState, generation: u64, id: &str, grant: &SemanticGrant) -> bool {
    let known = st
        .embeddings
        .reviewed
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(id)
        .filter(|seen| {
            seen.generation == generation && seen.nonce == grant.nonce && seen.until > Clock::now()
        })
        .cloned();
    let Some(seen) = known else {
        return false;
    };
    tokio::task::spawn_blocking(move || seen.store.disk_stamp() == Some(seen.disk))
        .await
        .unwrap_or(false)
}

async fn advance(
    st: &Arc<MemoryState>,
    generation: u64,
    id: &str,
    grant: &SemanticGrant,
) -> Result<bool, Error> {
    if matches!(
        blocked(st, grant),
        Some(Failure::InvalidKey | Failure::Quota)
    ) && !available(st).await
    {
        return Err(Error::Disabled);
    }
    if !valid(st, generation, id, grant) {
        return Err(Error::Disabled);
    }
    let (plan, seen) = in_project(st, generation, id, grant, move |st, store, grant| {
        if !valid(st, generation, store.project_id()?, grant) {
            return Err(Error::Disabled);
        }
        // Antes da leitura: uma mudança no meio deixa o carimbo velho, nunca adiantado.
        let seen = store.disk_stamp().map(|disk| Reviewed {
            store: store.clone(),
            disk,
            generation,
            nonce: grant.nonce.clone(),
            until: Clock::now() + REVIEW_EVERY,
        });
        let plan = next_plan(st, store, grant)?;
        // A nota que falhou de passagem volta sem mudar o disco: o projeto segue relido a cada volta.
        let seen = seen.filter(|_| plan.ready && store.has_passing_fault().is_ok_and(|fault| !fault));
        Ok((plan, seen))
    })
    .await?;
    if plan.ready {
        settings::remove_if_present(&marker_path(st, grant))?;
        if let Some(seen) = seen {
            st.embeddings
                .reviewed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(id.to_owned(), seen);
        }
        return Ok(false);
    }
    if plan.batch.is_empty() {
        return Ok(false);
    }
    if waiting(st, grant) {
        return Err(Error::Disabled);
    }
    let credential = key(st).await.ok_or(Error::Disabled)?;
    let (plan, mut receipt, sending) =
        in_project(st, generation, id, grant, move |st, store, grant| {
            admit(st, store, generation, grant, plan, credential)
        })
        .await?;
    let vectors = match sending.response.await {
        Ok(values) => values,
        Err(failure) => {
            st.embeddings.remember(grant, failure, sending.version);
            let sent = plan.batch.len();
            tracing::warn!(
                project = id,
                failure = ?failure,
                attempt = receipt.marker.attempts,
                inputs = sent,
                "lote da busca pelo sentido falhou e será tentado de novo"
            );
            match failure {
                Failure::Rejected(status) => {
                    receipt.refuse(&plan.batch)?;
                    if sent == 1
                        && receipt.marker.refused >= SKIP_AFTER
                        && valid(st, generation, id, grant)
                        && provider_accepts(st).await
                    {
                        skip(st, generation, id, grant, plan, status).await?;
                        receipt.finish()?;
                        return Ok(true);
                    }
                }
                // A marca gravada antes do envio já vale como falha sem resposta.
                Failure::Unconfirmed => {}
                Failure::InvalidKey | Failure::Quota | Failure::Unavailable => receipt.restore()?,
            }
            if failure == Failure::Unavailable {
                diagnostic(st);
            }
            return Err(Error::Unavailable);
        }
    };
    let saved = in_project(st, generation, id, grant, move |_, store, _| {
        semantic::apply(store, &plan, vectors)
    })
    .await;
    if matches!(saved, Ok(()) | Err(Error::Conflict)) {
        receipt.finish()?;
    } else if let Err(error) = &saved {
        tracing::warn!(
            ?error,
            project = id,
            attempt = receipt.marker.attempts,
            "lote da busca pelo sentido não foi gravado e será tentado de novo"
        );
    }
    saved?;
    Ok(true)
}

/// Só a nota leva a culpa se o provedor aceita outro texto: numa pane dele, nenhuma fica de fora.
async fn provider_accepts(st: &MemoryState) -> bool {
    let Some(credential) = key(st).await else {
        return false;
    };
    let sending = st
        .embeddings
        .start(credential, vec![PROBE.into()], Duration::from_secs(35));
    sending.response.await.is_ok()
}

async fn skip(
    st: &Arc<MemoryState>,
    generation: u64,
    id: &str,
    grant: &SemanticGrant,
    plan: semantic::Plan,
    status: u16,
) -> Result<(), Error> {
    let skipped = in_project(st, generation, id, grant, move |_, store, _| {
        semantic::skip(store, &plan.batch[0], status)
    })
    .await;
    match skipped {
        Ok(notes) => {
            for (note, revision) in notes {
                tracing::warn!(
                    project = id,
                    note = %note,
                    revision,
                    status,
                    "nota recusada pelo provedor fica fora da busca pelo sentido até ser editada"
                );
            }
            Ok(())
        }
        // A nota mudou durante o envio: a revisão nova entra no próximo lote.
        Err(Error::Conflict) => Ok(()),
        Err(error) => Err(error),
    }
}

fn admit(
    st: &MemoryState,
    store: &Store,
    generation: u64,
    grant: &SemanticGrant,
    plan: semantic::Plan,
    credential: ResolvedCredential,
) -> Result<(semantic::Plan, Receipt, Sending), Error> {
    if !valid(st, generation, store.project_id()?, grant) {
        return Err(Error::Disabled);
    }
    let current = next_plan(st, store, grant)?;
    if current.ready || current.fingerprint != plan.fingerprint || current.batch != plan.batch {
        return Err(Error::Conflict);
    }
    let inputs = current.batch.into_iter().map(|unit| unit.text).collect();
    if credential._vault_lease.is_some() {
        let receipt = Receipt::reserve(st, grant)?;
        let sending = st
            .embeddings
            .start(credential, inputs, Duration::from_secs(35));
        return Ok((plan, receipt, sending));
    }
    // Valida a chave central vigente e inicia o POST sob a mesma trava de alterações de vínculo.
    crate::api_keys::with_semantic_key_lock(st, |fresh| {
        let fresh_cred = ResolvedCredential::from(fresh.ok_or(Error::Disabled)?);
        st.embeddings.observed(&version(&fresh_cred));
        if !valid(st, generation, store.project_id()?, grant) {
            return Err(Error::Disabled);
        }
        let receipt = Receipt::reserve(st, grant)?;
        let sending = st
            .embeddings
            .start(fresh_cred, inputs, Duration::from_secs(35));
        Ok((plan, receipt, sending))
    })
}

/// A indexação vale enquanto a autorização for a mesma: trocar só o envio do primeiro pedido
/// não descarta o lote em andamento, que já foi cobrado.
fn same_grant(current: Option<SemanticGrant>, grant: &SemanticGrant) -> bool {
    current.is_some_and(|now| now.profile == grant.profile && now.nonce == grant.nonce)
}

fn valid(st: &MemoryState, generation: u64, id: &str, grant: &SemanticGrant) -> bool {
    settings::read(&st.hangar_dir).is_ok_and(|s| {
        s.generation == generation && s.enabled && same_grant(s.semantic_grant(id), grant)
    }) && grant.profile == PROFILE
        && !settings::paused(&st.hangar_dir.join("memory"), id)
        && blocked(st, grant).is_none()
}

#[cfg(test)]
mod tests;
