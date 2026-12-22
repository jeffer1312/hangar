//! Rota `GET`/`PUT /api/coordination/beta` para o interruptor Beta "Nova coordenação".
//! Lê e grava `~/.hangar/coordination-beta.json` via `hangar-delegation::coord_beta`, sem tocar no
//! `session-options.json` (mantém compatibilidade de rollback com servidores antigos).
use crate::{
    routes::{AppState, gate},
    session_write::{detail_body, json_response},
};
use axum::{
    body::to_bytes,
    extract::{ConnectInfo, Request, State},
    http::{Method, StatusCode},
    response::Response,
};
use serde::Deserialize;
use serde_json::json;
use std::{
    net::SocketAddr,
    sync::{Arc, atomic::Ordering},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Save {
    enabled: bool,
}

/// Estado efetivo em memória do Beta "Nova coordenação" nesta máquina (`false` por padrão).
pub(crate) fn enabled(st: &AppState) -> bool {
    st.coordination_beta.load(Ordering::Relaxed)
}

pub(crate) fn set_enabled(st: &AppState, value: bool) {
    st.coordination_beta.store(value, Ordering::Relaxed);
}

fn guest_reads(request: &Request) -> bool {
    request.method() == Method::GET && crate::login_guests::gate::login(request).is_some()
}

fn failure(status: StatusCode, code: &str, message: &str) -> Response {
    json_response(status, detail_body(code, message, json!({})))
}

/// `GET`/`PUT /api/coordination/beta`: gravar é só do dono; convidado com login lê.
pub async fn handle(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
) -> Response {
    let is_owner = match gate(&state, peer, &request).await {
        Ok((_, owner)) => owner,
        Err(error) => return crate::auth::unavailable(error),
    };
    if !is_owner && !guest_reads(&request) {
        return crate::session_write::not_owner(&state, peer, request).await;
    }
    let save = if request.method() == Method::PUT {
        match to_bytes(request.into_body(), 4 * 1024)
            .await
            .ok()
            .and_then(|raw| serde_json::from_slice::<Save>(&raw).ok())
        {
            Some(save) => Some(save.enabled),
            None => {
                return failure(
                    StatusCode::BAD_REQUEST,
                    "coordination_beta_invalid",
                    "opção da Nova coordenação inválida",
                );
            }
        }
    } else {
        None
    };
    let home = state.accounts.env.home.clone();
    let result = tokio::task::spawn_blocking(move || match save {
        Some(value) => hangar_delegation::coord_beta::write(&home, value),
        None => hangar_delegation::coord_beta::read(&home)
            .map(|cfg| cfg.unwrap_or_default()),
    })
    .await;
    match result {
        Ok(Ok(config)) => {
            set_enabled(&state, config.enabled);
            json_response(StatusCode::OK, json!(config))
        }
        Ok(Err(error)) => {
            tracing::warn!(code = "coordination_beta_unavailable", %error, "falha ao ler/gravar coordination-beta.json");
            failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "coordination_beta_unavailable",
                "não foi possível ler ou guardar a opção da Nova coordenação",
            )
        }
        Err(error) => {
            tracing::warn!(code = "coordination_beta_join_failed", %error, "tarefa de coordination-beta interrompida");
            failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "coordination_beta_unavailable",
                "não foi possível ler ou guardar a opção da Nova coordenação",
            )
        }
    }
}
