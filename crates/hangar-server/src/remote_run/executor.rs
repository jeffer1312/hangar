//! A máquina que roda: só o dono, e só para outra máquina dele que a pessoa autorizou aqui. O servidor grava e lê a
//! pasta do trabalho; quem roda é o supervisor, fora dele.
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{ConnectInfo, Path as UrlPath, Request, State};
use axum::http::{Method, StatusCode};
use axum::response::Response;
use hangar_machine_move::incoming::blocking;
use hangar_remote_run::output;
use hangar_remote_run::packages;
use hangar_remote_run::protocol::{CHUNK_BYTES, Chunk, Package, RunRequest, RunState};
use hangar_remote_run::role::{self, Config, Role};
use hangar_remote_run::runs::{self, Order, Run};
use serde_json::{Value, json};

use super::{body, io};
use crate::machine_move::{incoming, reply};
use crate::routes::{AppState, owner_gate};
use crate::session_open::OpenError;

/// Abaixo dos 8 s que a outra máquina espera por uma resposta.
const LONG_POLL: Duration = Duration::from_secs(4);
const LOOK_AGAIN: Duration = Duration::from_millis(200);
/// O envio pode passar do prazo de contato; enquanto ele anda, a origem está viva.
const RECEIVING_BEAT: Duration = Duration::from_secs(15);
const RECEIVING_LIMIT: Duration = Duration::from_secs(600);

fn unknown() -> OpenError { OpenError::new(404, "remote_run_unknown", "esta máquina não conhece o comando") }

fn run_of(st: &AppState, id: &str) -> Result<Run, OpenError> { Run::of(&st.accounts.env.home, id).ok_or_else(unknown) }

/// `GET`/`PUT /api/remote-runs/config`: o que esta máquina faz pelas outras.
pub async fn config(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    let chosen = if request.method() == Method::PUT {
        match body::<Config>(request).await { Ok(config) => Some(config), Err(error) => return reply(Err(error)) }
    } else { None };
    let home = st.accounts.env.home.clone();
    reply(blocking(move || {
        if let Some(config) = chosen { role::save(&home, config).map_err(io)?; }
        let server = std::env::current_exe().map_err(io)?;
        Ok((StatusCode::OK, json!({
            "role": role::load(&home).map_err(io)?.role,
            "supported": cfg!(target_os = "linux"),
            "packages_ready": packages::ready(),
            "packages_command": format!("sudo {} remote-run-allow-packages", server.display()),
        })))
    }).await)
}

/// `POST /api/remote-runs`: aceita o comando e abre quem o roda. Repetido, é o mesmo trabalho.
pub async fn start(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    reply(accept(&st, request).await)
}

async fn accept(st: &Arc<AppState>, request: Request) -> Result<(StatusCode, Value), OpenError> {
    let wanted: RunRequest = body(request).await?;
    if !wanted.valid() { return Err(OpenError::new(422, "remote_run_invalid", "este comando não roda em outra máquina")); }
    // O token do dono também é o dos aparelhos dele: só vale vindo de uma máquina cadastrada aqui.
    if wanted.from == st.current_server_id() || !crate::mcp::shared_guard::own_peer_ids(st).await.contains(&wanted.from) {
        return Err(OpenError::new(403, "remote_run_stranger", "o pedido não veio de uma máquina sua cadastrada aqui"));
    }
    let st = st.clone();
    blocking(move || {
        let home = st.accounts.env.home.clone();
        if role::load(&home).map_err(io)?.role == Role::Off {
            return Err(OpenError::new(409, "remote_run_off", "esta máquina não roda comandos das outras"));
        }
        let id = wanted.id.clone();
        let accepted = json!({ "id": id });
        if Run::of(&home, &id).is_some() { return Ok((StatusCode::OK, accepted)); }
        let (Some(source), _) = incoming::find_repo(&st, &wanted.origin)? else {
            return Err(OpenError::new(409, "remote_run_no_repo", "esta máquina não tem o repositório"));
        };
        runs::sweep(&home, std::time::SystemTime::now());
        if let Some(run) = Run::create(&home, &Order { request: wanted, source: source.into() }).map_err(io)? { launch(&home, &run, &id)?; }
        Ok((StatusCode::CREATED, accepted))
    }).await
}

#[cfg(target_os = "linux")]
fn launch(home: &std::path::Path, run: &Run, id: &str) -> Result<(), OpenError> {
    let server = std::env::current_exe().map_err(io)?;
    hangar_remote_run::supervise::launch(&server, home, run, id).map_err(|error| {
        let _ = hangar_core::fs::remove_tree(run.dir());
        OpenError::new(409, "remote_run_no_scope", error.to_string())
    })
}
#[cfg(not(target_os = "linux"))]
fn launch(_: &std::path::Path, run: &Run, _: &str) -> Result<(), OpenError> {
    let _ = hangar_core::fs::remove_tree(run.dir());
    Err(OpenError::new(409, "remote_run_no_scope", "por enquanto só o Linux roda comandos das outras"))
}

/// `PUT /api/remote-runs/{id}/package?package=`: o código da origem, conferido.
pub async fn package(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, UrlPath(id): UrlPath<String>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    let run = match run_of(&st, &id) { Ok(run) => run, Err(error) => return reply(Err(error)) };
    let Some(package) = crate::auth::query_param(request.uri().query(), "package").as_deref().and_then(Package::from_param) else {
        return reply(Err(OpenError::new(422, "remote_run_invalid", "pacote sem descrição")));
    };
    let part = run.dir().join(format!("package.{}.part", hangar_core::ids::random_hex(8)));
    let beat = async {
        let mut every = tokio::time::interval(RECEIVING_BEAT);
        loop {
            every.tick().await;
            let _ = run.touch();
        }
    };
    let received = tokio::select! {
        received = tokio::time::timeout(RECEIVING_LIMIT, incoming::receive_checked(request, run.dir(), &part, &package.sha256)) => received,
        () = beat => return reply(Err(unknown())),
    };
    match received {
        Ok(Ok(_)) => {}
        Ok(Err(response)) => return response,
        Err(_) => {
            let _ = std::fs::remove_file(&part);
            return reply(Err(OpenError::new(408, "remote_run_package_late", "o pacote demorou demais")));
        }
    }
    reply(blocking(move || run.receive(&part, &package).map(|()| (StatusCode::OK, json!({}))).map_err(io)).await)
}

/// `GET /api/remote-runs/{id}/output?from=`: espera um pouco por novidade. Cada leitura é o sinal de vida da origem.
pub async fn output(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, UrlPath(id): UrlPath<String>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    let from = crate::auth::query_param(request.uri().query(), "from").and_then(|from| from.parse().ok()).unwrap_or(0);
    let until = tokio::time::Instant::now() + LONG_POLL;
    reply(loop {
        let (st, id) = (st.clone(), id.clone());
        let read = blocking(move || {
            let run = run_of(&st, &id)?;
            run.touch().map_err(io)?;
            // O estado antes da saída: terminado, o que se lê depois já está completo.
            let status = run.status().map_err(io)?;
            let (raw, next) = output::read(&run.output(), from, CHUNK_BYTES).map_err(io)?;
            let settled = !raw.is_empty() || status.state.finished() || matches!(status.state, RunState::AwaitingPackage { .. });
            Ok((Chunk::new(status, next, &raw), settled))
        }).await;
        match read {
            Ok((chunk, settled)) if settled || tokio::time::Instant::now() >= until => break Ok((StatusCode::OK, json!(chunk))),
            Ok(_) => tokio::time::sleep(LOOK_AGAIN).await,
            Err(error) => break Err(error),
        }
    })
}

/// `POST /api/remote-runs/{id}/cancel`.
pub async fn cancel(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, UrlPath(id): UrlPath<String>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    reply(blocking(move || run_of(&st, &id)?.cancel().map(|()| (StatusCode::OK, json!({}))).map_err(io)).await)
}
