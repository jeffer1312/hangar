//! O que a pessoa faz numa apresentação aberta: escolhas gravadas, guardar para depois da sessão e a lista das guardadas.
//! Só o dono: as rotas passam pelo `owner_only`.
use std::io;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{delete, get, post, put};
use serde::Deserialize;
use serde_json::{Value, json};

use super::presentation::{self, STATE_MAX};
use super::store::{KEPT, Store, answered};
use crate::routes::AppState;

#[derive(Deserialize)]
pub(crate) struct Choices { #[serde(default)] state: Option<Value> }

fn refuse(status: StatusCode, code: &str, msg: &str) -> Response { hangar_core::http::detail(status, code, msg, json!({})) }
fn sent(body: Value) -> Response { hangar_core::http::json_response(StatusCode::OK, body) }

fn choices(body: &[u8]) -> Result<Choices, Response> {
    serde_json::from_slice(body).map_err(|_| hangar_core::http::unprocessable_body("o corpo da apresentação não é um JSON válido"))
}
fn gone() -> Response { refuse(StatusCode::NOT_FOUND, "erro_pagina_expirou", "a apresentação não existe mais") }

/// O disco fora da thread do runtime; falha vira 500 com registro.
async fn disk<T: Send + 'static>(st: &AppState, work: impl FnOnce(&Store) -> io::Result<T> + Send + 'static) -> Result<T, Response> {
    let pages = st.pages.clone();
    match tokio::task::spawn_blocking(move || work(&pages)).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => {
            tracing::warn!(code = "presentation_disk_failed", %error, "apresentação não lida ou não gravada");
            Err(refuse(StatusCode::INTERNAL_SERVER_ERROR, "erro_pagina_falhou", "a apresentação não pôde ser lida ou gravada"))
        }
        Err(error) => {
            tracing::error!(panic = error.is_panic(), "disco da apresentação interrompido");
            Err(refuse(StatusCode::INTERNAL_SERVER_ERROR, "erro_pagina_falhou", "a leitura caiu no servidor"))
        }
    }
}

async fn session_key(st: &AppState, name: &str) -> Result<String, Response> {
    match st.info(name).await {
        Ok(Some(info)) => Ok(info.session_key),
        Ok(None) => Err(gone()),
        Err(_) => Err(refuse(StatusCode::SERVICE_UNAVAILABLE, "erro_pagina_sem_info", crate::routes::INFO_REASON)),
    }
}

async fn save_state(st: &AppState, key: String, id: String, body: Choices) -> Result<Response, Response> {
    let state = body.state.unwrap_or_else(|| json!({})).to_string();
    let saved = disk(st, move |pages| pages.set_state(&key, &id, &state)).await?;
    if saved { Ok(sent(json!({"ok": true}))) } else { Err(gone()) }
}

async fn put_state(State(st): State<Arc<AppState>>, Path((name, id)): Path<(String, String)>, body: Bytes) -> Result<Response, Response> {
    let key = session_key(&st, &name).await?;
    let body = choices(&body)?;
    // Respondida, ela fica entre as anteriores sem a pessoa pedir.
    let copy = body.state.as_ref().filter(|state| answered(state)).map(|state| (key.clone(), id.clone(), state.to_string()));
    let sent = save_state(&st, key, id, body).await?;
    // A escolha já está gravada: a cópia que falhou não a recusa, e a próxima escolha tenta de novo.
    if let Some((key, id, state)) = copy { let _ = disk(&st, move |pages| pages.keep(&key, &id, &name, Some(&state))).await; }
    Ok(sent)
}

async fn keep(State(st): State<Arc<AppState>>, Path((name, id)): Path<(String, String)>, body: Bytes) -> Result<Response, Response> {
    let key = session_key(&st, &name).await?;
    let state = choices(&body)?.state.map(|s| s.to_string());
    let copy = disk(&st, move |pages| {
        // Página comum não tem moldura para reabrir dali.
        if pages.meta(&key, &id)?.is_none_or(|m| m.presentation.is_none()) { return Ok(None); }
        pages.keep(&key, &id, &name, state.as_deref())
    }).await?;
    copy.map(|id| sent(json!({"id": id}))).ok_or_else(gone)
}

async fn list(State(st): State<Arc<AppState>>) -> Result<Response, Response> {
    let kept = disk(&st, |pages| pages.kept()).await?;
    Ok(sent(json!(kept.into_iter().map(|(id, m)| json!({"id": id, "title": m.title, "created": m.created,
        "session": m.kept_from.map(|k| k.session).unwrap_or_default()})).collect::<Vec<_>>())))
}

/// A guardada pronta para abrir: o documento com as escolhas e a chave que o app confere nos pedidos dela. Aceita também
/// o id da página publicada: o botão da conversa leva à cópia quando a página dela já sumiu.
async fn open(State(st): State<Arc<AppState>>, Path(id): Path<String>) -> Result<Response, Response> {
    let found = disk(&st, move |pages| {
        let id = if pages.meta(KEPT, &id)?.is_some() { id } else { let Some(copy) = pages.kept_copy(&id)? else { return Ok(None) }; copy };
        let (Some(meta), Some(html)) = (pages.meta(KEPT, &id)?, pages.html(KEPT, &id)?) else { return Ok(None) };
        let state = pages.state(KEPT, &id)?;
        Ok(Some((id, meta, html, state)))
    }).await?;
    let (id, meta, html, state) = found.ok_or_else(gone)?;
    let (title, info) = (meta.title.clone(), meta.presentation.clone());
    Ok(sent(json!({"id": id, "title": title, "presentation": info, "own_theme": meta.own_theme, "html": presentation::served(html, &meta, state)})))
}

async fn put_kept_state(State(st): State<Arc<AppState>>, Path(id): Path<String>, body: Bytes) -> Result<Response, Response> {
    save_state(&st, KEPT.into(), id, choices(&body)?).await
}

async fn forget(State(st): State<Arc<AppState>>, Path(id): Path<String>) -> Result<Response, Response> {
    disk(&st, move |pages| pages.forget(&id)).await?;
    Ok(sent(json!({"ok": true})))
}

pub(crate) fn routes() -> axum::Router<Arc<AppState>> {
    axum::Router::new()
        .route("/api/sessions/{name}/pages/{id}/state", put(put_state))
        .route("/api/sessions/{name}/pages/{id}/keep", post(keep))
        .route("/api/presentations", get(list))
        .route("/api/presentations/{id}", get(open))
        .route("/api/presentations/{id}", delete(forget))
        .route("/api/presentations/{id}/state", put(put_kept_state))
        .layer(DefaultBodyLimit::max(STATE_MAX))
}
