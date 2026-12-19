//! O envio do pedido só registra a tentativa. O hook do turno recolhe o resultado se já estiver pronto.
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::http::HeaderMap;
use hangar_core::ids::sha256_hex;
use hangar_memory::recall::{self, Hit, Prompt};
use hangar_memory::settings::{self, SemanticGrant};
use hangar_memory::{Error, access, privacy};
use serde_json::{Value, json};

use super::{AppState, Scope, embedding, identity, scope, usage};

const WINDOW: Duration = Duration::from_secs(45);
const MAX_ACTIVE: usize = 256;

#[derive(Default)]
pub(crate) struct Service {
    #[cfg(test)]
    pub(in crate::memory) completed: tokio::sync::Notify,
    active: Mutex<HashMap<String, Arc<Attempt>>>,
    opened: Mutex<HashMap<String, Vec<(String, u64)>>>,
}

pub(super) struct Attempt {
    turn: String,
    digest: String,
    generation: u64,
    semantic_revision: u64,
    started: Instant,
    phase: Mutex<Phase>,
    cancelled: tokio::sync::Notify,
}

enum Phase {
    Pending,
    Ready(Box<Ready>),
    Collecting,
    NoMatch,
    Closed,
}

struct Ready {
    scope: Scope,
    hits: Vec<Hit>,
    remote: Option<SemanticGrant>,
    resumed: u64,
}

impl Attempt {
    fn live(&self) -> bool {
        self.started.elapsed() < WINDOW
    }
    fn close(&self) {
        *self
            .phase
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Phase::Closed;
        self.cancelled.notify_one();
    }
    pub(super) async fn until_closed<T>(
        &self,
        request: impl std::future::Future<Output = T>,
    ) -> Option<T> {
        tokio::select! {
            biased;
            _=self.cancelled.notified()=>None,
            result=request=>Some(result),
        }
    }
    fn pending(&self) -> bool {
        self.live()
            && self
                .phase
                .lock()
                .is_ok_and(|phase| matches!(*phase, Phase::Pending))
    }

    // Leva a decisão de cancelar até o início efetivo do envio ao provedor.
    pub(super) fn admit<T>(&self, action: impl FnOnce() -> T) -> Option<T> {
        let guard = self.phase.lock().ok()?;
        (self.live() && matches!(*guard, Phase::Pending)).then(action)
    }
}

fn opening_key(scope: &Scope) -> String {
    sha256_hex(
        format!(
            "{}\0{}\0{}\0{}",
            scope.project,
            scope.generation,
            scope.key.as_deref().unwrap_or_default(),
            scope.sid.as_deref().unwrap_or_default()
        )
        .as_bytes(),
    )
}

pub(super) fn record_opening(
    st: &AppState,
    scope: &Scope,
    shown: Vec<(String, u64)>,
) -> Result<(), Error> {
    // Só Claude e Codex recebem a abertura pelo hook e o recall do primeiro pedido.
    if matches!(scope.provider.as_str(), "claude" | "codex") && !shown.is_empty() {
        let mut opened = st.recall.opened.lock().map_err(|_| Error::Unavailable)?;
        if opened.len() >= MAX_ACTIVE
            && let Some(key) = opened.keys().next().cloned()
        {
            opened.remove(&key);
        }
        opened.insert(opening_key(scope), shown);
    }
    Ok(())
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Result<&'a str, Error> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .filter(|s| !s.is_empty() && s.len() <= 160 && !s.contains('\0'))
        .ok_or(Error::UnknownProject)
}

fn slot(headers: &HeaderMap, turn: &str) -> Result<String, Error> {
    if turn.is_empty()
        || turn.len() > 128
        || !turn
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(Error::Invalid);
    }
    let key = header(headers, "x-hangar-key")?;
    let sid = privacy::conversation_id(header(headers, "x-hangar-conversation")?);
    Ok(sha256_hex(format!("{key}\0{sid}").as_bytes()))
}

pub(super) async fn start(
    st: Arc<AppState>,
    headers: &HeaderMap,
    turn: String,
    text: String,
) -> Result<Value, Error> {
    let id = slot(headers, &turn)?;
    let config = settings::read(&st.hangar_dir)?;
    if !config.enabled {
        return Err(Error::Disabled);
    }
    let prompt = recall::useful(&text);
    let digest = sha256_hex(text.as_bytes());
    let attempt = {
        let mut active = st.recall.active.lock().map_err(|_| Error::Unavailable)?;
        active.retain(|_, v| v.live());
        if let Some(old) = active.get(&id) {
            if old.turn == turn && old.digest == digest {
                return Ok(json!({"accepted":true}));
            }
            old.close();
            return Ok(json!({"accepted":false}));
        }
        if active.len() >= MAX_ACTIVE || prompt.is_none() {
            return Ok(json!({"accepted":false}));
        }
        let value = Arc::new(Attempt {
            turn,
            digest,
            generation: config.generation,
            semantic_revision: config.semantic_revision,
            started: Instant::now(),
            phase: Mutex::new(Phase::Pending),
            cancelled: tokio::sync::Notify::new(),
        });
        active.insert(id, value.clone());
        value
    };
    // A busca é assíncrona, mas o aceite deve identificar o projeto antes de liberar o hook.
    let current = match authorize(&st, headers).await {
        Ok(current) => current,
        Err(e) => {
            attempt.close();
            return Err(e);
        }
    };
    if !attempt.pending() || current.generation != attempt.generation {
        return Ok(json!({"accepted":false}));
    }
    tokio::spawn(async move {
        let found = search(&st, current, &attempt, prompt.unwrap()).await;
        // Vazia só depois de uma busca que rodou; tentativa cancelada ou vencida não conta.
        let empty = found.as_ref().ok().filter(|r| r.hits.is_empty()).map(|r| r.scope.clone());
        let Ok(mut phase) = attempt.phase.lock() else {
            return;
        };
        let mut searched_empty = None;
        if matches!(*phase, Phase::Pending) {
            searched_empty = empty.filter(|_| attempt.live());
            *phase = match found {
                Ok(result) if attempt.live() && !result.hits.is_empty() => {
                    Phase::Ready(Box::new(result))
                }
                _ => Phase::NoMatch,
            };
        }
        drop(phase);
        if let Some(scope) = searched_empty {
            usage::spawn(&st, usage::recall_empty(&scope));
        }
        #[cfg(test)]
        st.recall.completed.notify_one();
    });
    Ok(json!({"accepted":true}))
}

pub(super) fn stop(st: &AppState, headers: &HeaderMap, turn: &str) -> Result<Value, Error> {
    let id = slot(headers, turn)?;
    let active = st.recall.active.lock().map_err(|_| Error::Unavailable)?;
    if let Some(attempt) = active.get(&id).filter(|a| a.turn == turn) {
        attempt.close();
    }
    Ok(json!({"accepted":true}))
}

async fn authorize(st: &AppState, headers: &HeaderMap) -> Result<Scope, Error> {
    let env = st.list.env();
    let local = identity::Local {
        home: &env.dirs.as_ref().ok_or(Error::UnknownProject)?.home,
        mux: &env.mux,
    };
    let (name, origin) = identity::resolve(headers, &local, &st.cfg.internal_secret)
        .await
        .map_err(|_| Error::UnknownProject)?;
    if origin != identity::Origin::Key {
        return Err(Error::UnknownProject);
    }
    let current = scope(st, &name).await?;
    let sid = privacy::conversation_id(header(headers, "x-hangar-conversation")?);
    if current.key.as_deref() != Some(header(headers, "x-hangar-key")?)
        || current.sid.as_deref().map(privacy::conversation_id) != Some(sid)
        || !matches!(current.provider.as_str(), "claude" | "codex" | "pi" | "omp")
    {
        return Err(Error::UnknownProject);
    }
    Ok(current)
}

fn checked<T>(
    st: &AppState,
    current: &Scope,
    action: impl FnOnce(&hangar_memory::store::Store, u64) -> Result<T, Error>,
) -> Result<T, Error> {
    let dir = &st.hangar_dir;
    access::in_project(dir, current.generation, &current.cwd, |store| {
        let resumed = settings::resume_since(&dir.join("memory"), &current.project);
        if store.project_id()? != current.project
            || resumed == u64::MAX
            || privacy::excluded(dir, current.identity())
            || crate::machine_move::guard::blocks(&st.accounts.env.home, &current.name)
        {
            return Err(Error::UnknownProject);
        }
        action(store, resumed)
    })
}

async fn search(
    st: &Arc<AppState>,
    current: Scope,
    attempt: &Arc<Attempt>,
    prompt: Prompt,
) -> Result<Ready, Error> {
    if current.generation != attempt.generation || !attempt.pending() {
        return Err(Error::Disabled);
    }
    let state = st.clone();
    let source = current.clone();
    let work = attempt.clone();
    let (hits, resumed, prompt, grant) = tokio::task::spawn_blocking(move || {
        checked(&state, &source, |store, resumed| {
            let sid = privacy::conversation_id(source.sid.as_deref().ok_or(Error::UnknownProject)?);
            let markers = state.hangar_dir.join("memory/first-prompt");
            if markers.is_symlink() {
                return Err(Error::Unavailable);
            }
            let name = sha256_hex(format!("{}\0{sid}", source.provider).as_bytes());
            std::fs::create_dir_all(&markers)?;
            // Não guardar o pedido, nem cobrar uma segunda vez ao retomar ou reiniciar.
            std::fs::File::create_new(markers.join(name))?;
            if !work.pending() {
                return Err(Error::Disabled);
            }
            let hits =
                recall::select_layers(store, &state.hangar_dir.join("memory"), &prompt, None)?;
            let snapshot = settings::read(&state.hangar_dir)?;
            let grant = snapshot
                .semantic_grant(&source.project)
                .filter(|g| g.first_prompt && snapshot.semantic_revision == work.semantic_revision);
            Ok((hits, resumed, prompt, grant))
        })
    })
    .await
    .map_err(|_| Error::Unavailable)??;
    let mut result = Ready {
        scope: current,
        hits,
        resumed,
        remote: None,
    };
    if result.hits.is_empty()
        && let Some(grant) = grant
        && let Some(query) = prompt.remote_query()
        && attempt.pending()
        && let Some(vector) =
            embedding::automatic(st, &result.scope, query, &grant, attempt.clone()).await
    {
        let state = st.clone();
        let source = result.scope.clone();
        result.hits = tokio::task::spawn_blocking(move || {
            checked(&state, &source, |store, now| {
                if now != resumed {
                    return Err(Error::Disabled);
                }
                recall::select_layers(
                    store,
                    &state.hangar_dir.join("memory"),
                    &prompt,
                    Some(&vector),
                )
            })
        })
        .await
        .map_err(|_| Error::Unavailable)??;
        result.remote = Some(grant);
    }
    Ok(result)
}

pub(super) async fn take(
    st: Arc<AppState>,
    headers: &HeaderMap,
    turn: &str,
) -> Result<Value, Error> {
    let id = slot(headers, turn)?;
    let empty = || json!({"context":"","pending":false,"finished_without_match":true});
    let attempt = st
        .recall
        .active
        .lock()
        .map_err(|_| Error::Unavailable)?
        .get(&id)
        .cloned();
    let Some(attempt) = attempt.filter(|a| a.turn == turn && a.live()) else {
        return Ok(empty());
    };
    let ready = {
        let mut phase = attempt.phase.lock().map_err(|_| Error::Unavailable)?;
        if matches!(*phase, Phase::Closed) {
            // Outra ferramenta pode estar entregando a resposta e ainda precisar do marcador.
            return Ok(json!({"context":"","pending":false}));
        }
        if matches!(*phase, Phase::Pending | Phase::Collecting) {
            return Ok(json!({"context":"","pending":true}));
        }
        if !matches!(*phase, Phase::Ready(_)) {
            return Ok(empty());
        }
        let Phase::Ready(ready) = std::mem::replace(&mut *phase, Phase::Collecting) else {
            unreachable!()
        };
        ready
    };
    let _finish = Collection(attempt.clone());
    let current = match authorize(&st, headers).await {
        Ok(scope) => scope,
        Err(error) => {
            *attempt.phase.lock().map_err(|_| Error::Unavailable)? = Phase::NoMatch;
            return Err(error);
        }
    };
    if current != ready.scope {
        attempt.close();
        return Ok(empty());
    }
    let recorder = st.clone();
    let (response, delivered) = tokio::task::spawn_blocking(move || {
        checked(&st, &current, |store, resumed| {
            if resumed != ready.resumed
                || ready.remote.is_some()
                    && settings::read(&st.hangar_dir)?
                        .semantic_grant(&current.project)
                        .as_ref()
                        != ready.remote.as_ref()
            {
                return Ok((empty(), None));
            }
            let shown = st
                .recall
                .opened
                .lock()
                .map_err(|_| Error::Unavailable)?
                .get(&opening_key(&current))
                .cloned()
                .unwrap_or_default();
            let (context, read) = recall::render_layers_read(
                store,
                &st.hangar_dir.join("memory"),
                &ready.hits,
                &current.provider,
                &shown,
            )?;
            let mut phase = attempt.phase.lock().map_err(|_| Error::Unavailable)?;
            if !matches!(*phase, Phase::Collecting) || !attempt.live() || context.is_empty() {
                return Ok((empty(), None));
            }
            privacy::disclose(&st.hangar_dir, current.identity())?;
            *phase = Phase::Closed;
            let hits: Vec<String> = ready.hits.iter().map(|hit| hit.id.clone()).collect();
            let event = usage::recall_delivered(&current, &hits, read);
            Ok((json!({"context":context,"pending":false}), Some(event)))
        })
    })
    .await
    .map_err(|_| Error::Unavailable)??;
    if let Some(event) = delivered {
        usage::spawn(&recorder, event);
    }
    Ok(response)
}

// Toda saída sem entrega, inclusive o abandono do HTTP, encerra a coleta.
struct Collection(Arc<Attempt>);

impl Drop for Collection {
    fn drop(&mut self) {
        let mut phase = self
            .0
            .phase
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if matches!(*phase, Phase::Collecting) {
            *phase = Phase::NoMatch;
        }
    }
}

#[cfg(test)]
pub(super) fn ready(st: &AppState) -> bool {
    st.recall
        .active
        .lock()
        .unwrap()
        .values()
        .any(|a| matches!(*a.phase.lock().unwrap(), Phase::Ready(_)))
}

#[cfg(test)]
pub(super) fn openings(st: &AppState) -> usize {
    st.recall.opened.lock().unwrap().len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn memory_first_prompt_stop_drops_a_pending_provider_request() {
        use futures_util::FutureExt;
        let attempt = Attempt {
            turn: "turn".into(),
            digest: "digest".into(),
            generation: 1,
            semantic_revision: 2,
            started: Instant::now(),
            phase: Mutex::new(Phase::Pending),
            cancelled: tokio::sync::Notify::new(),
        };
        let (reply, waiting) = tokio::sync::oneshot::channel::<()>();
        let mut in_flight = Box::pin(attempt.until_closed(waiting));
        assert!(in_flight.as_mut().now_or_never().is_none());
        attempt.close();
        assert!(in_flight.await.is_none());
        assert!(reply.send(()).is_err());
        assert!(attempt.admit(|| ()).is_none());
    }
}
