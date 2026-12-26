//! Rotas HTTP do cadastro central de chaves de API. Montadas apenas sob `owner_only` (nunca na 8766)
//! e recusando chamadas vindas de sessões/MCP.

use std::sync::Arc;

use axum::{Extension, Router};
use axum::body::to_bytes;
use axum::extract::{Path, Request, State};
use axum::http::{Method, StatusCode};
use axum::response::Response;
use axum::routing::{get, patch, put};
use hangar_core::http::json_response;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{CreateRequest, Error, Feature, Provider, UpdateRequest, check};
use hangar_core::agent_headers;
use crate::host::MemoryState;

const BODY_LIMIT: usize = 32 * 1024;

pub fn matches(method: &Method, path: &str) -> bool {
    if path == "/api/api-keys" {
        return matches!(*method, Method::GET | Method::POST);
    }
    if let Some(rest) = path.strip_prefix("/api/api-keys/bindings/") {
        return *method == Method::PUT && !rest.is_empty() && !rest.contains('/');
    }
    if let Some(id) = path.strip_prefix("/api/api-keys/") {
        return matches!(*method, Method::PATCH | Method::DELETE)
            && !id.is_empty()
            && !id.contains('/');
    }
    false
}

/// Onde conferir as chaves; `None` = no endereço de cada provedor.
#[derive(Clone)]
struct CheckAddress(Option<String>);

pub fn router(st: Arc<MemoryState>) -> Router {
    router_checking_at(st, None)
}

pub fn router_checking_at(st: Arc<MemoryState>, address: Option<String>) -> Router {
    Router::new()
        .route("/api/api-keys", get(list).post(create))
        .route("/api/api-keys/{id}", patch(update).delete(delete))
        .route("/api/api-keys/bindings/{feature}", put(bind))
        .layer(Extension(CheckAddress(address)))
        .with_state(st)
}

fn denied() -> Response {
    json_response(
        StatusCode::FORBIDDEN,
        json!({"code": "owner_only", "detail": "apenas o dono acessa as chaves de API"}),
    )
}

fn fail(err: Error) -> Response {
    let (status, code, message) = match err {
        Error::Invalid(code, msg) => (StatusCode::UNPROCESSABLE_ENTITY, code, msg),
        Error::NotFound => (StatusCode::NOT_FOUND, "api_key_not_found", "chave não encontrada".into()),
        Error::Incompatible => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "api_key_incompatible",
            "provedor incompatível com este recurso".into(),
        ),
        Error::Rejected => (StatusCode::BAD_REQUEST, "api_key_rejected", "o provedor recusou esta chave".into()),
        Error::Io(msg) => (StatusCode::INTERNAL_SERVER_ERROR, "api_keys_io", msg),
    };
    json_response(status, json!({"code": code, "detail": message}))
}

async fn read_json<T: for<'de> Deserialize<'de>>(req: Request) -> Result<T, Response> {
    let Ok(bytes) = to_bytes(req.into_body(), BODY_LIMIT).await else {
        return Err(json_response(
            StatusCode::UNPROCESSABLE_ENTITY,
            json!({"code": "erro_corpo_invalido", "detail": "corpo inválido"}),
        ));
    };
    serde_json::from_slice(&bytes).map_err(|_| {
        json_response(
            StatusCode::UNPROCESSABLE_ENTITY,
            json!({"code": "erro_corpo_invalido", "detail": "corpo inválido"}),
        )
    })
}

async fn list(State(st): State<Arc<MemoryState>>, req: Request) -> Response {
    if agent_headers::presented(req.headers()) {
        return denied();
    }
    match tokio::task::spawn_blocking(move || super::snapshot(&st)).await {
        Ok(Ok(data)) => json_response(StatusCode::OK, data),
        Ok(Err(err)) => fail(err),
        Err(_) => fail(Error::Io("tarefa interrompida".into())),
    }
}

async fn create(
    State(st): State<Arc<MemoryState>>,
    Extension(address): Extension<CheckAddress>,
    req: Request,
) -> Response {
    if agent_headers::presented(req.headers()) {
        return denied();
    }
    let payload: CreateRequest = match read_json(req).await {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let secret = payload.secret.trim();
    if super::valid_secret(secret)
        && let Err(err) = check::check(payload.provider, secret, address.0.as_deref()).await
    {
        return fail(err);
    }
    match tokio::task::spawn_blocking(move || super::create(&st, payload)).await {
        Ok(Ok((created_id, mut data))) => {
            if let Some(obj) = data.as_object_mut() {
                obj.insert("created_id".into(), Value::String(created_id));
            }
            json_response(StatusCode::CREATED, data)
        }
        Ok(Err(err)) => fail(err),
        Err(_) => fail(Error::Io("tarefa interrompida".into())),
    }
}

async fn update(
    State(st): State<Arc<MemoryState>>,
    Extension(address): Extension<CheckAddress>,
    Path(id): Path<String>,
    req: Request,
) -> Response {
    if agent_headers::presented(req.headers()) {
        return denied();
    }
    let payload: UpdateRequest = match read_json(req).await {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    match changed_secret(st.clone(), id.clone(), payload.secret.clone()).await {
        Ok(Some((provider, secret))) => {
            if let Err(err) = check::check(provider, &secret, address.0.as_deref()).await {
                return fail(err);
            }
        }
        Ok(None) => {}
        Err(err) => return fail(err),
    }
    match tokio::task::spawn_blocking(move || super::update(&st, &id, payload)).await {
        Ok(Ok(data)) => json_response(StatusCode::OK, data),
        Ok(Err(err)) => fail(err),
        Err(_) => fail(Error::Io("tarefa interrompida".into())),
    }
}

async fn changed_secret(st: Arc<MemoryState>, id: String, secret: Option<String>) -> Result<Option<(Provider, String)>, Error> {
    tokio::task::spawn_blocking(move || super::changed_secret(&st, &id, secret.as_deref()))
        .await
        .unwrap_or_else(|_| Err(Error::Io("tarefa interrompida".into())))
}

async fn delete(
    State(st): State<Arc<MemoryState>>,
    Path(id): Path<String>,
    req: Request,
) -> Response {
    if agent_headers::presented(req.headers()) {
        return denied();
    }
    match tokio::task::spawn_blocking(move || super::delete(&st, &id)).await {
        Ok(Ok(data)) => json_response(StatusCode::OK, data),
        Ok(Err(err)) => fail(err),
        Err(_) => fail(Error::Io("tarefa interrompida".into())),
    }
}

#[derive(Deserialize)]
struct BindRequest {
    #[serde(default)]
    key_id: Option<String>,
}

async fn bind(
    State(st): State<Arc<MemoryState>>,
    Path(feature_raw): Path<String>,
    req: Request,
) -> Response {
    if agent_headers::presented(req.headers()) {
        return denied();
    }
    let Some(feature) = Feature::parse(&feature_raw) else {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({"code": "api_key_feature_not_found", "detail": "recurso desconhecido"}),
        );
    };
    let payload: BindRequest = match read_json(req).await {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    match tokio::task::spawn_blocking(move || super::bind(&st, feature, payload.key_id.as_deref())).await {
        Ok(Ok(data)) => json_response(StatusCode::OK, data),
        Ok(Err(err)) => fail(err),
        Err(_) => fail(Error::Io("tarefa interrompida".into())),
    }
}
