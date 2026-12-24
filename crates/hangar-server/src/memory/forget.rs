//! Esquecer projetos da memória em todas as máquinas do dono. O dono pede numa máquina; a lista vai
//! às outras pelo laço da sincronização, e cada máquina que a recebe repassa e limpa o que é dela.
use std::sync::Arc;

use axum::{
    extract::{Request, State},
    http::StatusCode,
    response::Response,
};
use hangar_core::http::json_response;
use hangar_memory::{Error, forget, settings};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{MemoryState, denied, failure, replication};

pub(super) const OWNER: &str = "/api/memory/forget";
pub(super) const PEER: &str = "/api/memory/forget/peer";
// Cada id ocupa 67 bytes no corpo: o lote fica bem abaixo do limite de um pedido entre máquinas.
const BATCH: usize = 4096;

/// Corpo das duas rotas: os ids que o dono esqueceu.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct List {
    ids: Vec<String>,
}

pub(super) async fn owner_route(State(st): State<Arc<MemoryState>>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    if !replication::owner_device(&st, &parts) {
        return denied();
    }
    receive(&st, Request::from_parts(parts, body)).await
}

pub(super) async fn peer_route(State(st): State<Arc<MemoryState>>, req: Request) -> Response {
    receive(&st, req).await
}

async fn receive(st: &Arc<MemoryState>, req: Request) -> Response {
    let list = match replication::parse::<List>(req).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    match learn(st, list.ids).await {
        Ok(()) => json_response(StatusCode::OK, json!({"ok": true})),
        Err(error) => failure(error),
    }
}

/// Junta os ids à lista e acorda o laço, que limpa esta máquina e entrega às outras.
pub(super) async fn learn(st: &Arc<MemoryState>, ids: Vec<String>) -> Result<(), Error> {
    let root = st.hangar_dir.join("memory");
    tokio::task::spawn_blocking(move || forget::add(&root, &ids))
        .await
        .map_err(|_| Error::Unavailable)??;
    st.memory_sync.wake.notify_one();
    Ok(())
}

/// Limpa nesta máquina o que os projetos esquecidos ainda deixaram, inclusive no Sonho. Só varre
/// quando a lista cresceu desde a última limpeza completa ou quando ela falhou.
pub(super) async fn sweep(st: &Arc<MemoryState>, generation: u64) -> Result<(), Error> {
    let root = st.hangar_dir.join("memory");
    let (ids, private) = tokio::task::spawn_blocking(move || {
        Ok::<_, Error>((forget::read(&root)?.ids.into_iter().collect::<Vec<String>>(), settings::private_root(&root)?))
    })
    .await
    .map_err(|_| Error::Unavailable)??;
    let mark = (ids.len(), private);
    let clean = &st.memory_sync.forgotten_clean;
    if ids.is_empty() || clean.lock().unwrap_or_else(|e| e.into_inner()).as_ref() == Some(&mark) {
        return Ok(());
    }
    let failed = replication::forget(st, generation).await?;
    let app = st.clone();
    let dream = tokio::task::spawn_blocking(move || crate::dream::forget::forget_projects(&app, &ids))
        .await
        .map_err(|_| Error::Unavailable)?;
    if let Err(code) = &dream {
        tracing::warn!(code = "dream_forget_failed", detail = %code, "O Sonho ainda guarda projeto esquecido");
    }
    // Rodada do Sonho em andamento (`Ok(false)`) ou falha: a próxima volta tenta de novo.
    if failed == 0 && dream == Ok(true) {
        *clean.lock().unwrap_or_else(|e| e.into_inner()) = Some(mark);
    }
    Ok(())
}

/// Entrega a lista às máquinas da frota que confirmaram menos ids do que ela tem.
pub(super) async fn push(st: &MemoryState) -> Result<(), Error> {
    let (_, peers) = replication::fleet(st);
    let root = st.hangar_dir.join("memory");
    let list = forget::read(&root)?;
    let total = list.ids.len();
    if total == 0 {
        return Ok(());
    }
    let ids: Vec<String> = list.ids.into_iter().collect();
    let mut delivered = Vec::new();
    'peers: for peer in peers {
        if list.pushed.get(&peer).is_some_and(|sent| *sent >= total) {
            continue;
        }
        // A máquina só conta como entregue quando aceitou todos os lotes.
        for chunk in ids.chunks(BATCH) {
            let body = List { ids: chunk.to_vec() };
            if let Err(error) = replication::call::<serde_json::Value>(st, &peer, PEER, &body).await {
                // Máquina fora do ar ou na versão antiga: tenta de novo na próxima volta.
                tracing::debug!(%peer, ?error, "Projetos esquecidos ainda não entregues a esta máquina");
                continue 'peers;
            }
        }
        delivered.push(peer);
    }
    if !delivered.is_empty() {
        tokio::task::spawn_blocking(move || {
            forget::update(&root, |list| {
                for peer in delivered {
                    let sent = list.pushed.entry(peer).or_default();
                    *sent = (*sent).max(total);
                }
            })
        })
        .await
        .map_err(|_| Error::Unavailable)??;
    }
    Ok(())
}
