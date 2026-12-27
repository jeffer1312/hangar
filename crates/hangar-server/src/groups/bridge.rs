//! Rota de grupo chamada por dentro do servidor como se viesse do dono (`route`, a filha ligada).
use std::net::SocketAddr;
use std::sync::Arc;

use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{Method, header};
use serde_json::{Value, json};

use super::exit::segment;
use super::local::JoinRefusal;
use super::routes::Bridged;
use super::service::{GroupError, PromoteError};
use crate::routes::AppState;

const MAX_REPLY: usize = 4 << 20;

pub(crate) struct Failed {
    pub(crate) code: String,
    pub(crate) detail: String,
}

fn fail(code: &str, detail: impl Into<String>) -> Failed {
    Failed {
        code: code.to_owned(),
        detail: detail.into(),
    }
}

/// O código que o app já traduz para cada recusa do plano; disco é `groups_store_failed`.
pub(crate) fn group_failed(e: GroupError) -> &'static str {
    match e {
        GroupError::Refused(JoinRefusal::Mix) => "erro_pareamento_mistura_cross",
        GroupError::Refused(JoinRefusal::OrqOutside) => super::routes::ORQ_OUTSIDE_CODE,
        GroupError::Refused(JoinRefusal::TaskConflict { .. }) => "erro_pareamento_tarefa_existente",
        GroupError::Refused(JoinRefusal::Orq) => super::routes::ORQ_ARBITER_CODE,
        GroupError::Refused(JoinRefusal::LinkTaken { .. }) => "erro_link_ja_tem_pai",
        GroupError::Refused(JoinRefusal::LinkCycle { .. }) => "erro_link_ciclo",
        GroupError::Orq(PromoteError::Conflict(_) | PromoteError::ConflictWithRemaining { .. }) => "erro_orq_arquivo_mudou",
        GroupError::Orq(PromoteError::IdentityUnavailable(_)) => "erro_orq_promocao_sem_identidade",
        GroupError::Orq(PromoteError::Unavailable(_)) => "erro_grupo_indisponivel",
        GroupError::Store(_) => "groups_store_failed",
    }
}

/// `{status, body}` da rota `pair`, chamada como se viesse do dono.
pub(crate) async fn route(st: Arc<AppState>, name: &str, body: Value) -> Result<Value, Failed> {
    let mut req = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/sessions/{}/pair", segment(name)))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .map_err(|_| fail("groups_bridge_invalid_request", "nome"))?;
    req.extensions_mut().insert(Bridged);
    let resp = Box::pin(super::routes::pair(State(st), ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 0))), req)).await;
    let status = resp.status().as_u16();
    let bytes = to_bytes(resp.into_body(), MAX_REPLY)
        .await
        .map_err(|_| fail("groups_bridge_reply", "corpo da rota"))?;
    let body = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
    Ok(json!({"status": status, "body": body}))
}
