//! A permissão é local ao projeto. O trabalhador não mantém uma fila com o texto das notas.
mod openrouter;
mod search;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hangar_memory::Error;
use hangar_memory::semantic::{self, PROFILE};
use hangar_memory::settings::{self, SemanticGrant};
use hangar_memory::store::Store;
use serde_json::{Value, json};
use tokio::sync::{Notify, Semaphore};
use zeroize::Zeroizing;

use crate::vault;

use super::AppState;
use openrouter::Failure;
pub(super) use search::{query, results};

pub(crate) struct Service {
    #[cfg(test)]
    transport: Option<fn(&[&str]) -> Result<Vec<Vec<f32>>, Failure>>,
    wake: Notify,
    queries: Semaphore,
    active_batch: Arc<Mutex<Option<String>>>,
    failures: Mutex<HashMap<String, (Failure, Option<Instant>)>>,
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
        }
    }
}

impl Service {
    pub(super) fn changed(&self) {
        self.wake.notify_one();
    }

    async fn embed(
        &self,
        key: &str,
        inputs: &[&str],
        timeout: Duration,
    ) -> Result<Vec<Vec<f32>>, Failure> {
        #[cfg(test)]
        if let Some(transport) = self.transport {
            return transport(inputs);
        }
        openrouter::embed(key, inputs, timeout).await
    }

    fn remember(&self, grant: &SemanticGrant, failure: Failure) {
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
        errors.retain(|_, (_, until)| until.is_none_or(|deadline| deadline > Instant::now()));
        errors.insert(
            grant.nonce.clone(),
            (
                failure,
                delay.map(|seconds| Instant::now() + Duration::from_secs(seconds)),
            ),
        );
    }

    fn blocked(&self, grant: &SemanticGrant) -> Option<Failure> {
        self.failures
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&grant.nonce)
            .filter(|(_, until)| until.is_none_or(|deadline| deadline > Instant::now()))
            .map(|(e, _)| *e)
    }
}

const CREDENTIAL: &str = "OpenRouter Memória";

// O ambiente geral é herdado por sessões. A chave dedicada fica no cofre deste servidor.
async fn key(st: &AppState) -> Option<Zeroizing<String>> {
    if !matches!(
        vault::config::placement(&st.hangar_dir),
        Ok(vault::config::Placement::Owner)
    ) {
        return None;
    }
    let entry = tokio::time::timeout(
        Duration::from_secs(1),
        st.vault.by_name(&st.hangar_dir, CREDENTIAL),
    )
    .await
    .ok()?
    .ok()?;
    let token = entry.password;
    (matches!(entry.policy, vault::Policy::Free)
        && token.starts_with("sk-or-")
        && token.len() > 10
        && token.bytes().all(|b| b.is_ascii_graphic()))
    .then_some(token)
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
        std::fs::File::create_new(&path)?.sync_all()?;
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
        .semantic_projects
        .get(project)
        .filter(|grant| grant.profile == PROFILE && !grant.nonce.is_empty())
        .cloned()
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
        .semantic_projects
        .get(id)
        .filter(|grant| grant.profile == PROFILE);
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
                Some(Failure::Unavailable | Failure::Rejected | Failure::Unconfirmed) => {
                    "unavailable"
                }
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
        "total":total,"indexed":indexed,"profile":PROFILE,"consent_id":consent,
        "estimated_usd":tokens as f64 * openrouter::PRICE_PER_MILLION/1_000_000.0,
        "cost_per_million_usd":openrouter::PRICE_PER_MILLION}),
    )
}

pub(super) fn attach_status(st: &AppState, store: &Store, response: &mut Value, available: bool) {
    // Falha no índice opcional não bloqueia o resultado do FTS ou a pausa.
    if let Ok(value) = status(st, store, false, available) {
        response["semantic"] = value;
    }
}

pub(super) fn configure(
    st: &AppState,
    store: &Store,
    enabled: bool,
    consent_id: &str,
    available: bool,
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
        let grant = config.semantic_projects.get(id).ok_or(Error::Conflict)?;
        if grant.profile != PROFILE || active_consent(id, grant) != consent_id {
            return Err(Error::Conflict);
        }
    }
    settings::set_semantic(&st.hangar_dir, id, enabled)?;
    if !enabled {
        // A revogação já foi publicada. Mesmo sem o SQLite não existe pedido a retomar.
        let _ = semantic::clear_pending(store);
    }
    st.embeddings.changed();
    Ok(json!({"semantic":status(st, store, false,available)?}))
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
            for (id, grant) in config.semantic_projects {
                if grant.profile != PROFILE || blocked(&st, &grant).is_some() {
                    continue;
                }
                if matches!(advance(&st, config.generation, &id, &grant).await, Ok(true)) {
                    wait = Duration::from_secs(1);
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
            || permission(st, id).as_ref() != Some(grant)
        {
            return Err(Error::Disabled);
        }
        let private = root.join("private");
        let path = private.join(id);
        if private.is_symlink() || path.is_symlink() || !path.is_dir() {
            return Err(Error::UnknownProject);
        }
        action(&Store::new(&path))
    })
}

async fn advance(
    st: &Arc<AppState>,
    generation: u64,
    id: &str,
    grant: &SemanticGrant,
) -> Result<bool, Error> {
    if !valid(st, generation, id, grant) {
        return Err(Error::Disabled);
    }
    // A consulta ao Cofre pode esperar. Só depois dela ler o conteúdo a enviar.
    let key = key(st).await.ok_or(Error::Disabled)?;
    let state = st.clone();
    let project = id.to_owned();
    let permit = grant.clone();
    let prepared = tokio::task::spawn_blocking(move || {
        with_project(&state, generation, &project, &permit, |store| {
            let plan = semantic::plan(store)?;
            if plan.ready || plan.batch.is_empty() {
                return Ok(None);
            }
            Ok(Some((plan, Receipt::reserve(&state, &permit)?)))
        })
    })
    .await
    .map_err(|_| Error::Unavailable)??;
    let Some((plan, receipt)) = prepared else {
        return Ok(false);
    };
    let inputs: Vec<_> = plan.batch.iter().map(|u| u.text.as_str()).collect();
    if !valid(st, generation, id, grant) {
        receipt.finish()?;
        return Err(Error::Disabled);
    }
    let vectors = match st
        .embeddings
        .embed(&key, &inputs, Duration::from_secs(35))
        .await
    {
        Ok(values) => values,
        Err(failure) => {
            st.embeddings.remember(grant, failure);
            if !matches!(failure, Failure::Unconfirmed | Failure::Rejected) {
                receipt.finish()?;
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

fn valid(st: &AppState, generation: u64, id: &str, grant: &SemanticGrant) -> bool {
    settings::read(&st.hangar_dir).is_ok_and(|s| {
        s.generation == generation && s.enabled && s.semantic_projects.get(id) == Some(grant)
    }) && grant.profile == PROFILE
        && !settings::paused(&st.hangar_dir.join("memory"), id)
        && blocked(st, grant).is_none()
}

#[cfg(test)]
mod tests;
