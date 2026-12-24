//! Duas rotas de máquina a máquina. Nenhuma aceita a credencial de uma sessão compartilhada.
use std::sync::Arc;

use axum::{
    Router,
    body::to_bytes,
    extract::{Request as HttpRequest, State},
    http::{StatusCode, header},
    response::Response as HttpResponse,
    routing::post,
};
use hangar_core::http::json_response;
use hangar_memory::{
    Error, settings,
    team::{self, Context, Request, Response, Role},
};
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use super::super::{agent_headers, denied, failure};
use super::{
    MemoryState,
    local::valid_id,
    slug,
    transport::{self, Directory, Exchange},
};

static INBOUND: Semaphore = Semaphore::const_new(12);

pub fn public_path(path: &str) -> bool {
    matches!(path, transport::EXCHANGE | transport::PROOF)
}

pub fn guest_router(st: Arc<MemoryState>) -> Router {
    Router::new()
        .route(transport::EXCHANGE, post(handle))
        .route(transport::PROOF, post(handle))
        .with_state(st)
}

async fn handle(State(st): State<Arc<MemoryState>>, req: HttpRequest) -> HttpResponse {
    let headers = req.headers();
    if req.uri().query().is_some()
        || agent_headers::presented(headers)
        || [header::AUTHORIZATION, header::COOKIE, header::ORIGIN]
            .iter()
            .any(|key| headers.contains_key(key))
    {
        return denied();
    }
    let path = req.uri().path().to_owned();
    let limit = if path == transport::PROOF {
        transport::PROOF_LIMIT
    } else {
        transport::LIMIT
    };
    let Ok(bytes) = to_bytes(req.into_body(), limit).await else {
        return failure(Error::Invalid);
    };
    let Ok(input) = serde_json::from_slice(&bytes) else {
        return failure(Error::Invalid);
    };
    match dispatch(&st, &path, input).await {
        Ok(value) => json_response(StatusCode::OK, value),
        Err(Error::UnknownProject | Error::Disabled | Error::ScopeChanged) => denied(),
        Err(error) => failure(error),
    }
}

pub(super) async fn dispatch(st: &MemoryState, path: &str, input: Value) -> Result<Value, Error> {
    let setting = settings::read(&st.hangar_dir)?;
    if !setting.enabled {
        return Err(Error::Disabled);
    }
    if path == transport::PROOF {
        return transport::proof(st, input).await;
    }
    let _permit = INBOUND.try_acquire().map_err(|_| Error::Unavailable)?;
    let exchange: Exchange = serde_json::from_value(input).map_err(|_| Error::Invalid)?;
    if path != transport::EXCHANGE
        || !slug(&exchange.org)
        || !valid_id(&exchange.project)
        || !transport::valid_address(&exchange.origin, &exchange.account)
        || !st
            .hangar_dir
            .join("memory/projects")
            .join(&exchange.project)
            .join("decisions.sqlite3")
            .is_file()
    {
        return Err(Error::UnknownProject);
    }
    let request: Request =
        serde_json::from_value(exchange.request.clone()).map_err(|_| Error::Invalid)?;
    if matches!(request, Request::Grant { .. }) {
        return Err(Error::UnknownProject);
    }
    let admission = st.team_locks.acquire(&exchange.project).await?;
    let directory = transport::directory(st, &exchange.org).await?;
    if directory.address != exchange.destination {
        return Err(Error::UnknownProject);
    }
    let project = exchange.project.clone();
    let actor = exchange.account.clone();
    let epoch = setting.generation;
    access(
        st,
        epoch,
        directory.clone(),
        admission,
        project.clone(),
        actor.clone(),
        None,
    )
    .await?;
    transport::verify(st, &directory, &exchange).await?;
    // A associação pode ter sido retirada durante o desafio.
    let admission = st.team_locks.acquire(&exchange.project).await?;
    let current = transport::directory(st, &exchange.org).await?;
    if current.address != directory.address || current.account != directory.account {
        return Err(Error::ScopeChanged);
    }
    exchange.check(&current)?;
    let result = access(st, epoch, current, admission, project, actor, Some(request))
        .await?
        .ok_or(Error::Unavailable)?;
    let value = json!(result);
    if serde_json::to_vec(&value)
        .map_err(|_| Error::Unavailable)?
        .len()
        > transport::LIMIT
    {
        return Err(Error::Unavailable);
    }
    Ok(value)
}

async fn access(
    st: &MemoryState,
    epoch: u64,
    directory: Directory,
    admission: tokio::sync::OwnedMutexGuard<()>,
    project: String,
    actor: String,
    request: Option<Request>,
) -> Result<Option<Response>, Error> {
    let dir = st.hangar_dir.clone();
    tokio::task::spawn_blocking(move || {
        let _admission = admission;
        settings::with_enabled(&dir, epoch, |root| {
            let host = Context {
                root,
                project: &project,
                org: &directory.org,
                account: &directory.account,
                members: &directory.members,
                memberships: &directory.memberships,
                local: true,
            };
            if team::authorize(&host)? != Role::Admin {
                return Err(Error::UnknownProject);
            }
            let member = Context {
                account: &actor,
                local: false,
                ..host
            };
            match request {
                Some(operation) => team::execute(&member, operation).map(Some),
                None => team::authorize(&member).map(|_| None),
            }
        })
    })
    .await
    .map_err(|_| Error::Unavailable)?
}
