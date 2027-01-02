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
use hangar_remote_run::protocol::{CHUNK_BYTES, Chunk, FailReason, Offer, Package, Refused, RunRequest, RunState, Status};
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

/// O token do dono também é o dos aparelhos dele: só vale vindo de uma máquina cadastrada aqui.
fn from_a_machine(st: &AppState, wanted: &RunRequest) -> Result<(), OpenError> {
    if wanted.from != st.current_server_id() && st.peers.ids().contains(&wanted.from) { return Ok(()); }
    Err(OpenError::new(403, "remote_run_stranger", "o pedido não veio de uma máquina sua cadastrada aqui"))
}

async fn wanted(request: Request) -> Result<RunRequest, OpenError> {
    let wanted: RunRequest = body(request).await?;
    if wanted.valid() { Ok(wanted) } else { Err(OpenError::new(422, "remote_run_invalid", "este comando não roda em outra máquina")) }
}

/// `POST /api/remote-runs/offer`: se o mesmo pedido seria aceito aqui, e quando. Só lê.
pub async fn offer(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    let wanted = match wanted(request).await { Ok(wanted) => wanted, Err(error) => return reply(Err(error)) };
    reply(blocking(move || {
        from_a_machine(&st, &wanted)?;
        if role::load(&st.accounts.env.home).map_err(io)?.role == Role::Off { return Ok(Offer::refusing(Refused::Off)); }
        look(&st, &wanted)
    }).await.map(|offer| (StatusCode::OK, json!(offer))))
}

#[cfg(target_os = "linux")]
fn look(st: &AppState, wanted: &RunRequest) -> Result<Offer, OpenError> {
    let home = &st.accounts.env.home;
    let next = hangar_remote_run::copies::next(home, wanted, hangar_status::host::free_bytes(home)).map_err(io)?;
    // Procurar o repositório lê todos os desta máquina: com a cópia pronta, ela responde por ele.
    let root = match next.folder.clone() {
        Some(folder) => folder,
        None => match incoming::repo_with_origin(st, &wanted.origin)? { Some(root) => root.into(), None => return Ok(Offer::refusing(Refused::NoRepo)) },
    };
    hangar_remote_run::offer::offer(home, wanted, &root, &next, std::time::SystemTime::now()).map_err(io)
}
#[cfg(not(target_os = "linux"))]
fn look(_: &AppState, _: &RunRequest) -> Result<Offer, OpenError> { Ok(Offer::refusing(Refused::System)) }

async fn accept(st: &Arc<AppState>, request: Request) -> Result<(StatusCode, Value), OpenError> {
    let wanted = wanted(request).await?;
    let st = st.clone();
    blocking(move || {
        from_a_machine(&st, &wanted)?;
        let home = st.accounts.env.home.clone();
        if role::load(&home).map_err(io)?.role == Role::Off {
            return Err(OpenError::new(409, "remote_run_off", "esta máquina não roda comandos das outras"));
        }
        let id = wanted.id.clone();
        let accepted = json!({ "id": id });
        if Run::of(&home, &id).is_some() { return Ok((StatusCode::OK, accepted)); }
        let Some(source) = incoming::repo_with_origin(&st, &wanted.origin)? else {
            return Err(OpenError::new(409, "remote_run_no_repo", "esta máquina não tem o repositório"));
        };
        runs::sweep(&home, std::time::SystemTime::now());
        if let Some(run) = Run::create(&home, &Order { request: wanted, source: source.into() }).map_err(io)? {
            // A recusa é um resultado do trabalho: a origem o lê como lê os outros.
            if let Err(error) = launch(&home, &run, &id) {
                let state = RunState::Failed { reason: FailReason::NoScope, detail: error.to_string() };
                run.set_status(&Status { state, copy: String::new(), installed: Vec::new(), measured: None }).map_err(io)?;
            }
        }
        Ok((StatusCode::CREATED, accepted))
    }).await
}

#[cfg(target_os = "linux")]
fn launch(home: &std::path::Path, run: &Run, id: &str) -> std::io::Result<()> {
    hangar_remote_run::supervise::launch(&std::env::current_exe()?, home, run, id)
}
#[cfg(not(target_os = "linux"))]
fn launch(_: &std::path::Path, _: &Run, _: &str) -> std::io::Result<()> {
    Err(std::io::Error::other("por enquanto só o Linux roda comandos das outras"))
}

/// `PUT /api/remote-runs/{id}/package?package=`: o código da origem, conferido.
pub async fn package(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, UrlPath(id): UrlPath<String>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    let run = match run_of(&st, &id) { Ok(run) => run, Err(error) => return reply(Err(error)) };
    let Some(package) = crate::auth::query_param(request.uri().query(), "package").as_deref().and_then(Package::from_param) else {
        return reply(Err(OpenError::new(422, "remote_run_invalid", "pacote sem descrição")));
    };
    let part = run.dir().join(format!("package.{}.part", hangar_core::ids::random_hex(8)));
    // Durante o envio a origem segue lendo a saída, e é isso que conta como contato.
    match tokio::time::timeout(RECEIVING_LIMIT, incoming::receive_checked(request, run.dir(), &part, &package.sha256)).await {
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
    let run = match run_of(&st, &id) { Ok(run) => run, Err(error) => return reply(Err(error)) };
    if let Err(error) = run.touch() { return reply(Err(io(error))); }
    let until = tokio::time::Instant::now() + LONG_POLL;
    reply(loop {
        let run = run.clone();
        let read = blocking(move || {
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
