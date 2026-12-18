//! Esquecer projetos da memória em todas as máquinas do dono. O dono pede numa máquina; a lista vai
//! às outras pelo laço da sincronização, e cada máquina que a recebe repassa e limpa o que é dela.
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use axum::{
    extract::{Request, State},
    http::StatusCode,
    response::Response,
};
use hangar_core::http::json_response;
use hangar_memory::{Error, forget, settings};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{AppState, denied, failure, replication};

pub(super) const OWNER: &str = "/api/memory/forget";
pub(super) const PEER: &str = "/api/memory/forget/peer";

/// O Sonho ainda pode guardar projetos esquecidos: começa ligado para a primeira volta depois de
/// subir conferir, e volta a ligar a cada id novo ou quando a rodada adiou a limpeza.
static DREAM_PENDING: AtomicBool = AtomicBool::new(true);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnerInput {
    projects: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct List {
    ids: Vec<String>,
}

pub(super) async fn owner_route(State(st): State<Arc<AppState>>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    if !replication::owner_device(&st, &parts) {
        return denied();
    }
    let input = match replication::parse::<OwnerInput>(Request::from_parts(parts, body)).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    answer(learn(&st, input.projects).await)
}

pub(super) async fn peer_route(State(st): State<Arc<AppState>>, req: Request) -> Response {
    let list = match replication::parse::<List>(req).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    answer(learn(&st, list.ids).await)
}

fn answer(result: Result<(), Error>) -> Response {
    match result {
        Ok(()) => json_response(StatusCode::OK, json!({"ok": true})),
        Err(error) => failure(error),
    }
}

/// Junta os ids à lista, limpa o que já dá e acorda o laço para entregar às outras máquinas.
pub(super) async fn learn(st: &Arc<AppState>, ids: Vec<String>) -> Result<(), Error> {
    let root = st.hangar_dir.join("memory");
    tokio::task::spawn_blocking(move || forget::add(&root, &ids))
        .await
        .map_err(|_| Error::Unavailable)??;
    DREAM_PENDING.store(true, Ordering::Relaxed);
    if let Err(error) = sweep(st).await {
        tracing::debug!(?error, "Limpeza de projeto esquecido adiada");
    }
    st.memory_sync.wake.notify_one();
    Ok(())
}

/// Limpa nesta máquina o que os projetos esquecidos ainda deixaram. Com a memória desligada, a lista
/// fica guardada e a limpeza espera ela ligar.
pub(super) async fn sweep(st: &Arc<AppState>) -> Result<(), Error> {
    let state = settings::read(&st.hangar_dir)?;
    let root = st.hangar_dir.join("memory");
    // Lista vazia é o caso de toda máquina: sem ela, a volta não pega a trava da sincronização.
    if !state.enabled || forget::read(&root)?.ids.is_empty() {
        return Ok(());
    }
    if replication::forget(st, state.generation).await? > 0 {
        DREAM_PENDING.store(true, Ordering::Relaxed);
    }
    if !DREAM_PENDING.swap(false, Ordering::Relaxed) {
        return Ok(());
    }
    let app = st.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        let ids: Vec<String> = forget::read(&root)
            .map_err(|_| "memory_unavailable".to_owned())?
            .ids
            .into_iter()
            .collect();
        crate::dream::forget::forget_projects(&app, &ids)
    })
    .await
    .map_err(|_| Error::Unavailable)?;
    if !matches!(outcome, Ok(true)) {
        DREAM_PENDING.store(true, Ordering::Relaxed);
        if let Err(code) = outcome {
            tracing::warn!(code = "dream_forget_failed", detail = %code, "O Sonho ainda guarda projeto esquecido");
        }
    }
    Ok(())
}

/// Entrega a lista às máquinas da frota que confirmaram menos ids do que ela tem.
pub(super) async fn push(st: &AppState) -> Result<(), Error> {
    let (_, peers) = replication::fleet(st);
    let root = st.hangar_dir.join("memory");
    let list = forget::read(&root)?;
    let total = list.ids.len();
    if total == 0 {
        return Ok(());
    }
    let body = List {
        ids: list.ids.into_iter().collect(),
    };
    let mut delivered = Vec::new();
    for peer in peers {
        if list.pushed.get(&peer).is_some_and(|sent| *sent >= total) {
            continue;
        }
        if replication::call::<serde_json::Value>(st, &peer, PEER, &body)
            .await
            .is_ok()
        {
            delivered.push(peer);
        }
    }
    if !delivered.is_empty() {
        forget::update(&root, |list| {
            for peer in delivered {
                let sent = list.pushed.entry(peer).or_default();
                *sent = (*sent).max(total);
            }
        })?;
    }
    Ok(())
}
