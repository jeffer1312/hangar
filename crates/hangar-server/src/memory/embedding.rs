//! A permissão é local ao projeto. O trabalhador não mantém uma fila com o texto das notas.
mod openrouter;
mod search;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::{FutureExt, future::BoxFuture};
use hangar_memory::Error;
use hangar_memory::semantic::{self, PROFILE};
use hangar_memory::settings::{self, SemanticGrant};
use hangar_memory::store::Store;
use serde_json::{Value, json};
use tokio::sync::{Notify, Semaphore};

use crate::vault;

use super::AppState;
use openrouter::Failure;
pub(super) use search::{automatic, local_results, query, results_with_local};

type Answer = Result<Vec<Vec<f32>>, Failure>;
type Version = (String, u64);

struct Sending {
    response: BoxFuture<'static, Answer>,
    version: Version,
}

struct Block {
    error: Failure,
    until: Option<Instant>,
    version: Version,
}

type FileStamp = (Option<(u64, u128)>, Option<(u64, u128)>);

#[derive(Clone, PartialEq, Eq)]
struct StatusKey {
    stamp: FileStamp,
    generation: u64,
    semantic_revision: u64,
    enabled: bool,
    paused: bool,
    available: bool,
    blocked: Option<Failure>,
}

pub(crate) struct Service {
    #[cfg(test)]
    transport: Option<fn(&[&str]) -> Result<Vec<Vec<f32>>, Failure>>,
    wake: Notify,
    queries: Semaphore,
    active_batch: Arc<Mutex<Option<String>>>,
    failures: Mutex<HashMap<String, Block>>,
    status_cache: Mutex<HashMap<String, (StatusKey, Value)>>,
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
            Failure::InvalidKey => Some(3600),
            Failure::Quota => Some(600),
            Failure::Unavailable => Some(60),
            Failure::Rejected | Failure::Unconfirmed => None,
        };
        let mut errors = self
            .failures
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        errors.retain(|_, block| block.until.is_none_or(|until| until > Instant::now()));
        errors.insert(
            grant.nonce.clone(),
            Block {
                error: failure,
                version,
                until: delay.map(|seconds| Instant::now() + Duration::from_secs(seconds)),
            },
        );
    }

    fn blocked(&self, grant: &SemanticGrant) -> Option<Failure> {
        self.failures
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&grant.nonce)
            .filter(|block| block.until.is_none_or(|deadline| deadline > Instant::now()))
            .map(|block| block.error)
    }
}

const CREDENTIAL: &str = "OpenRouter Memória";

struct ResolvedCredential {
    id: String,
    updated_at: f64,
    secret: zeroize::Zeroizing<String>,
    _vault_lease: Option<vault::LockedEntry>,
}

// Prioriza a chave OpenRouter vinculada no cadastro central (`Chaves de API`) e mantém leitura
// do Cofre legado como reserva sem copiar segredos do Cofre para texto puro.
async fn key(st: &AppState) -> Option<ResolvedCredential> {
    let central = crate::api_keys::with_semantic_key_lock(st, |opt| {
        opt.map(|bound| {
            let cred = ResolvedCredential {
                id: bound.id,
                updated_at: bound.updated_at,
                secret: bound.secret,
                _vault_lease: None,
            };
            st.embeddings.observed(&version(&cred));
            cred
        })
    });
    if let Some(cred) = central {
        return Some(cred);
    }
    if !matches!(
        vault::config::placement(&st.hangar_dir),
        Ok(vault::config::Placement::Owner)
    ) {
        return None;
    }
    let entry = tokio::time::timeout(
        Duration::from_secs(1),
        st.vault.locked_entry(&st.hangar_dir, CREDENTIAL),
    )
    .await
    .ok()?
    .ok()?;
    let valid_token = matches!(entry.entry.policy, vault::Policy::Free)
        && entry.entry.password.starts_with("sk-or-")
        && entry.entry.password.len() > 10
        && entry.entry.password.bytes().all(|b| b.is_ascii_graphic());
    if !valid_token {
        return None;
    }
    let cred = ResolvedCredential {
        id: entry.entry.id.clone(),
        updated_at: entry.entry.updated_at,
        secret: entry.entry.password.clone(),
        _vault_lease: Some(entry),
    };
    st.embeddings.observed(&version(&cred));
    Some(cred)
}

fn version(cred: &ResolvedCredential) -> Version {
    (cred.id.clone(), cred.updated_at.to_bits())
}

fn diagnostic(st: &AppState) {
    st.diag.report(
        "rust.memory_embedding_unavailable",
        "",
        "memory_embedding_unavailable",
        "busca por texto mantida",
    );
    tracing::debug!("busca por significado temporariamente indisponível");
}

pub(super) async fn available(st: &AppState) -> bool {
    key(st).await.is_some()
}

// Um lote sem recibo pode ter sido cobrado. A suspensão acompanha a autorização até nova escolha.
fn suspended(st: &AppState, grant: &SemanticGrant) -> std::path::PathBuf {
    st.hangar_dir.join("memory").join(format!(
        "unconfirmed-{}",
        hangar_core::ids::sha256_hex(grant.nonce.as_bytes())
    ))
}

struct Receipt {
    active: Arc<Mutex<Option<String>>>,
    path: std::path::PathBuf,
}

impl Receipt {
    fn reserve(st: &AppState, grant: &SemanticGrant) -> Result<Self, Error> {
        let mut active = st
            .embeddings
            .active_batch
            .lock()
            .map_err(|_| Error::Unavailable)?;
        if active.is_some() {
            return Err(Error::Conflict);
        }
        let path = suspended(st, grant);
        let file = std::fs::File::create_new(&path)?;
        if let Err(error) = file.sync_all() {
            drop(file);
            let _ = std::fs::remove_file(&path);
            return Err(error.into());
        }
        *active = Some(grant.nonce.clone());
        Ok(Self {
            active: st.embeddings.active_batch.clone(),
            path,
        })
    }

    fn finish(self) -> Result<(), Error> {
        Ok(std::fs::remove_file(&self.path)?)
    }
}

impl Drop for Receipt {
    fn drop(&mut self) {
        // Cancelamento ou desligamento deixa a marca no disco para impedir nova cobrança.
        self.active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
    }
}

fn blocked(st: &AppState, grant: &SemanticGrant) -> Option<Failure> {
    st.embeddings.blocked(grant).or_else(|| {
        let active = st
            .embeddings
            .active_batch
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (active.as_ref() != Some(&grant.nonce) && suspended(st, grant).try_exists().unwrap_or(true))
            .then_some(Failure::Unconfirmed)
    })
}

fn active_consent(id: &str, grant: &SemanticGrant) -> String {
    hangar_core::ids::sha256_hex(format!("{id}\0{PROFILE}\0{}", grant.nonce).as_bytes())
}

fn permission(st: &AppState, project: &str) -> Option<SemanticGrant> {
    let current = settings::read(&st.hangar_dir).ok()?;
    if !current.enabled || settings::paused(&st.hangar_dir.join("memory"), project) {
        return None;
    }
    current
        .semantic_grant(project)
        .filter(|grant| grant.profile == PROFILE && !grant.nonce.is_empty())
}

pub(super) fn enabled_for(st: &AppState, project: &str) -> bool {
    permission(st, project).is_some()
}

pub(super) fn status(
    st: &AppState,
    store: &Store,
    preview: bool,
    available: bool,
) -> Result<Value, Error> {
    let id = store.project_id()?;
    let config = settings::read(&st.hangar_dir)?;
    let grant = config
        .semantic_grant(id)
        .filter(|grant| grant.profile == PROFILE);
    let grant = grant.as_ref();
    let enabled = grant.is_some();
    let paused = settings::paused(&st.hangar_dir.join("memory"), id);
    let (mut total, mut indexed, mut bytes) = (0, 0, 0);
    let mut fingerprint = String::new();
    let state = if let Some(grant) = grant {
        if paused {
            "paused"
        } else if !available {
            "no_key"
        } else if let Ok(plan) = semantic::plan(store) {
            total = plan.total;
            indexed = plan.indexed;
            bytes = plan.pending_bytes;
            match blocked(st, grant) {
                Some(Failure::InvalidKey) => "invalid_key",
                Some(Failure::Quota) => "quota",
                Some(Failure::Unavailable) => "unavailable",
                Some(Failure::Rejected | Failure::Unconfirmed) => "suspended",
                None if plan.ready => "ready",
                None => "indexing",
            }
        } else {
            "unavailable"
        }
    } else if paused {
        "paused"
    } else if !available || !preview {
        "off"
    } else {
        (total, bytes, fingerprint) = semantic::estimate(store)?;
        "off"
    };
    let consent = if let Some(grant) = grant {
        active_consent(id, grant)
    } else if fingerprint.is_empty() {
        String::new()
    } else {
        hangar_core::ids::sha256_hex(
            format!(
                "{id}\0{PROFILE}\0{}\0{}\0{fingerprint}\0{}",
                config.generation,
                config.semantic_revision,
                openrouter::PRICE_PER_MILLION
            )
            .as_bytes(),
        )
    };
    // O orçamento usa um token por byte UTF-8 e reserva para delimitadores por unidade.
    let tokens = bytes.saturating_add(total.saturating_sub(indexed).saturating_mul(8));
    Ok(
        json!({"enabled":enabled,"available":available,"state":state,
        "first_prompt_supported":true,"first_prompt":grant.is_some_and(|g|g.first_prompt),
        "total":total,"indexed":indexed,"profile":PROFILE,"consent_id":consent,
        "estimated_usd":tokens as f64 * openrouter::PRICE_PER_MILLION/1_000_000.0,
        "cost_per_million_usd":openrouter::PRICE_PER_MILLION}),
    )
}

pub(super) fn attach_status(st: &AppState, store: &Store, response: &mut Value, available: bool) {
    // Falha no índice opcional não bloqueia o resultado do FTS ou a pausa.
    let Ok(id) = store.project_id() else {
        return;
    };
    let Ok(config) = settings::read(&st.hangar_dir) else {
        return;
    };
    let grant = config
        .semantic_grant(id)
        .filter(|grant| grant.profile == PROFILE);
    let grant = grant.as_ref();
    let key = StatusKey {
        stamp: store.status_stamp(),
        generation: config.generation,
        semantic_revision: config.semantic_revision,
        enabled: grant.is_some(),
        paused: settings::paused(&st.hangar_dir.join("memory"), id),
        available,
        blocked: grant.and_then(|g| blocked(st, g)),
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
    if let Ok(value) = status(st, store, false, available) {
        st.embeddings
            .status_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(id.to_owned(), (key, value.clone()));
        response["semantic"] = value;
    }
}

pub(super) fn configure(
    st: &AppState,
    store: &Store,
    enabled: bool,
    consent_id: &str,
    available: bool,
    first_prompt: bool,
) -> Result<Value, Error> {
    let id = store.project_id()?;
    if enabled && !available {
        return Err(Error::Invalid);
    }
    if enabled {
        let current = status(st, store, true, available)?;
        if consent_id.is_empty()
            || current["consent_id"] != consent_id
            || current["enabled"] == true
        {
            return Err(Error::Conflict);
        }
    } else {
        let config = settings::read(&st.hangar_dir)?;
        let grant = config.semantic_grant(id).ok_or(Error::Conflict)?;
        if grant.profile != PROFILE || active_consent(id, &grant) != consent_id {
            return Err(Error::Conflict);
        }
    }
    // A escolha vale para todos os projetos e camadas desta máquina.
    settings::set_semantic_all(&st.hangar_dir, enabled, first_prompt)?;
    if !enabled {
        // A revogação já foi publicada. Mesmo sem o SQLite não existe pedido a retomar.
        let _ = semantic::clear_pending(store);
    }
    st.embeddings.changed();
    Ok(json!({"semantic":status(st, store, false,available)?}))
}

/// Projetos e camadas com envio autorizado: os da escolha única e os autorizados um a um.
fn granted(st: &AppState, config: &settings::Settings) -> Vec<(String, SemanticGrant)> {
    let mut ids: Vec<String> = config.semantic_projects.keys().cloned().collect();
    if config.semantic_all.is_some()
        && let Ok(projects) = hangar_memory::project::list_projects(&st.hangar_dir.join("memory"))
    {
        ids.extend(projects.into_iter().map(|project| project.id));
    }
    ids.sort();
    ids.dedup();
    ids.into_iter()
        .filter_map(|id| config.semantic_grant(&id).map(|grant| (id, grant)))
        .collect()
}

pub(crate) fn spawn(st: Arc<AppState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut wait = Duration::ZERO;
        loop {
            tokio::select! {
                _ = tokio::time::sleep(wait) => (),
                _ = st.embeddings.wake.notified() => (),
            }
            wait = Duration::from_secs(30);
            let Ok(config) = settings::read(&st.hangar_dir) else {
                continue;
            };
            if !config.enabled {
                continue;
            }
            for (id, grant) in granted(&st, &config) {
                if grant.profile != PROFILE
                    || matches!(
                        blocked(&st, &grant),
                        Some(failure) if !matches!(failure, Failure::InvalidKey | Failure::Quota)
                    )
                {
                    continue;
                }
                if matches!(advance(&st, config.generation, &id, &grant).await, Ok(true)) {
                    wait = Duration::from_millis(50);
                }
            }
        }
    })
}

fn with_project<T>(
    st: &AppState,
    generation: u64,
    id: &str,
    grant: &SemanticGrant,
    action: impl FnOnce(&Store) -> Result<T, Error>,
) -> Result<T, Error> {
    settings::with_enabled(&st.hangar_dir, generation, |root| {
        if id.len() != 64
            || !id.bytes().all(|v| v.is_ascii_hexdigit())
            || grant.profile != PROFILE
            || settings::read(&st.hangar_dir)?.semantic_grant(id).as_ref() != Some(grant)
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

async fn advance(
    st: &Arc<AppState>,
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
    let state = st.clone();
    let project = id.to_owned();
    let permit = grant.clone();
    let plan = tokio::task::spawn_blocking(move || {
        with_project(&state, generation, &project, &permit, |store| {
            if !valid(&state, generation, &project, &permit) {
                return Err(Error::Disabled);
            }
            semantic::plan(store)
        })
    })
    .await
    .map_err(|_| Error::Unavailable)??;
    if plan.ready || plan.batch.is_empty() {
        return Ok(false);
    }
    let credential = key(st).await.ok_or(Error::Disabled)?;
    let state = st.clone();
    let project = id.to_owned();
    let permit = grant.clone();
    let (plan, receipt, sending) = tokio::task::spawn_blocking(move || {
        with_project(&state, generation, &project, &permit, |store| {
            admit(&state, store, generation, &permit, plan, credential)
        })
    })
    .await
    .map_err(|_| Error::Unavailable)??;
    let vectors = match sending.response.await {
        Ok(values) => values,
        Err(failure) => {
            st.embeddings.remember(grant, failure, sending.version);
            if !matches!(failure, Failure::Unconfirmed | Failure::Rejected) {
                receipt.finish()?;
            }
            if failure == Failure::Unavailable {
                diagnostic(st);
            }
            return Err(Error::Unavailable);
        }
    };
    let state = st.clone();
    let project = id.to_owned();
    let permit = grant.clone();
    let saved = tokio::task::spawn_blocking(move || {
        with_project(&state, generation, &project, &permit, |store| {
            semantic::apply(store, &plan, vectors)
        })
    })
    .await
    .unwrap_or(Err(Error::Unavailable));
    if matches!(saved, Ok(()) | Err(Error::Conflict)) {
        receipt.finish()?;
    }
    saved?;
    Ok(true)
}

fn admit(
    st: &AppState,
    store: &Store,
    generation: u64,
    grant: &SemanticGrant,
    plan: semantic::Plan,
    credential: ResolvedCredential,
) -> Result<(semantic::Plan, Receipt, Sending), Error> {
    if !valid(st, generation, store.project_id()?, grant) {
        return Err(Error::Disabled);
    }
    let current = semantic::plan(store)?;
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
        let bound = fresh.ok_or(Error::Disabled)?;
        let fresh_cred = ResolvedCredential {
            id: bound.id,
            updated_at: bound.updated_at,
            secret: bound.secret,
            _vault_lease: None,
        };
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

fn valid(st: &AppState, generation: u64, id: &str, grant: &SemanticGrant) -> bool {
    settings::read(&st.hangar_dir).is_ok_and(|s| {
        s.generation == generation && s.enabled && s.semantic_grant(id).as_ref() == Some(grant)
    }) && grant.profile == PROFILE
        && !settings::paused(&st.hangar_dir.join("memory"), id)
        && blocked(st, grant).is_none()
}

#[cfg(test)]
mod tests;
