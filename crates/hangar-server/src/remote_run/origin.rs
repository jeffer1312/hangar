//! A máquina que pede: o comando fala com o servidor daqui, que conhece as outras, monta o pacote e repassa a saída.
//! Nada fica em memória: reiniciar este servidor só atrasa a próxima leitura.
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use axum::extract::{ConnectInfo, Path as UrlPath, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use hangar_machine_move::git;
use hangar_machine_move::incoming::blocking;
use hangar_remote_run::carried::secret_file;
use hangar_remote_run::protocol::{Chunk, MAX_PACKAGE_BYTES, Outgoing, Package, RunState};
use serde_json::{Value, json};

use super::{body, io};
use crate::groups::peers::PeerError;
use crate::machine_move::{reply, ssh};
use crate::routes::{AppState, owner_gate};
use crate::session_open::OpenError;

fn there(id: &str, what: &str) -> String { format!("/api/remote-runs/{id}/{what}") }

fn refused(machine: &str, error: PeerError) -> OpenError {
    match error {
        PeerError::Refused { status: 404, detail } if detail.get("code").is_none() => OpenError::new(409, "remote_run_outdated", format!("o Hangar de {machine} ainda não roda comandos das outras")),
        PeerError::Refused { status, detail } => {
            let said = detail.get("msg").and_then(Value::as_str).map_or_else(|| detail.to_string(), str::to_owned);
            OpenError::new(status, "remote_run_refused", format!("{machine}: {said}"))
        }
        PeerError::Unknown => OpenError::new(404, "remote_run_unknown_machine", format!("{machine} não está entre as suas máquinas")),
        other => OpenError::new(502, "remote_run_unreachable", other.text(machine)),
    }
}

async fn call(st: &AppState, machine: &str, method: reqwest::Method, path: &str) -> Result<Value, OpenError> {
    let answer = st.peers.call_status(machine, method, path, None).await.map_err(|error| refused(machine, error))?;
    Ok(answer.1.unwrap_or(Value::Null))
}

/// `POST /api/remote-runs/outgoing`: volta quando a outra máquina já tem o código.
pub async fn start(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    reply(begin(&st, request).await)
}

async fn begin(st: &Arc<AppState>, request: Request) -> Result<(StatusCode, Value), OpenError> {
    let mut wanted: Outgoing = body(request).await?;
    if let Some(name) = &wanted.session && crate::mcp::shared_guard::seen_from_outside(st, name).await {
        return Err(OpenError::new(403, "remote_run_shared", "a sessão é vista por gente de fora, e o código dela não vai a outra máquina"));
    }
    wanted.request.from = st.current_server_id();
    if !wanted.request.valid() { return Err(OpenError::new(422, "remote_run_invalid", "este comando não roda em outra máquina")); }
    st.peers.call_opening(&wanted.machine, reqwest::Method::POST, "/api/remote-runs", Some(&json!(wanted.request))).await
        .map_err(|error| refused(&wanted.machine, error))?;
    let delivered = deliver(st, &wanted).await;
    if delivered.is_err() { let _ = call(st, &wanted.machine, reqwest::Method::POST, &there(&wanted.request.id, "cancel")).await; }
    delivered.map(|()| (StatusCode::CREATED, json!({})))
}

async fn deliver(st: &Arc<AppState>, wanted: &Outgoing) -> Result<(), OpenError> {
    let (machine, id) = (wanted.machine.as_str(), wanted.request.id.clone());
    let have = copy_ready(st, machine, &id).await?;
    let (home, root) = (st.accounts.env.home.clone(), wanted.request.checkout.clone());
    let packed = blocking({
        let id = id.clone();
        move || {
            let folder = hangar_remote_run::base_dir(&home).join("outgoing").join(&id);
            let packed = pack(Path::new(&root), &id, &folder, &have);
            let _ = hangar_core::fs::remove_tree(&folder);
            let _ = git::forget_export(Path::new(&root), &id);
            packed
        }
    }).await;
    let (bundle, package) = packed?;
    let path = format!("{}?package={}", there(&id, "package"), package.to_param().map_err(|error| io(error.into()))?);
    ssh::sender(st, machine).await.send_heavy(machine, reqwest::Method::PUT, &path, Some((bundle, "application/octet-stream")), 64 * 1024).await
        .map(drop).map_err(|error| refused(machine, error))
}

/// Espera a cópia de lá e devolve os commits que ela tem.
async fn copy_ready(st: &AppState, machine: &str, id: &str) -> Result<Vec<String>, OpenError> {
    let mut heard = std::time::Instant::now();
    loop {
        match call(st, machine, reqwest::Method::GET, &there(id, "output?from=0")).await {
            Ok(answer) => {
                heard = std::time::Instant::now();
                let chunk: Chunk = serde_json::from_value(answer).map_err(|error| io(error.into()))?;
                match chunk.status.state {
                    RunState::AwaitingPackage { have } => return Ok(have),
                    RunState::Failed { detail, .. } => return Err(OpenError::new(409, "remote_run_refused", format!("{machine}: {detail}"))),
                    _ => {}
                }
            }
            // Falha de rede curta não desperdiça a cópia que já está sendo feita.
            Err(error) if error.status == 502 && heard.elapsed().as_secs_f64() < hangar_remote_run::EXECUTOR_PATIENCE => {
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            }
            Err(error) => return Err(error),
        }
    }
}

fn pack(root: &Path, id: &str, folder: &Path, have: &[String]) -> Result<(Vec<u8>, Package), OpenError> {
    let failed = |error: git::GitError| OpenError::new(409, error.code, error.detail);
    hangar_remote_run::private_dir(folder).map_err(io)?;
    let leave: Vec<String> = git::untracked(root).map_err(failed)?.into_iter().filter(|path| secret_file(path)).collect();
    let export = git::export_from(root, id, folder, MAX_PACKAGE_BYTES, &leave, have).map_err(failed)?;
    let bundle = std::fs::read(&export.bundle).map_err(io)?;
    let sha256 = hangar_core::ids::sha256_hex(&bundle);
    Ok((bundle, Package { manifest: export.manifest, sha256 }))
}

/// `GET /api/remote-runs/outgoing/{machine}/{id}/output?from=`.
pub async fn output(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, UrlPath((machine, id)): UrlPath<(String, String)>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    let from: u64 = crate::auth::query_param(request.uri().query(), "from").and_then(|from| from.parse().ok()).unwrap_or(0);
    relay(&st, &machine, &id, reqwest::Method::GET, &format!("output?from={from}")).await
}

/// `POST /api/remote-runs/outgoing/{machine}/{id}/cancel`.
pub async fn cancel(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, UrlPath((machine, id)): UrlPath<(String, String)>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    relay(&st, &machine, &id, reqwest::Method::POST, "cancel").await
}

async fn relay(st: &AppState, machine: &str, id: &str, method: reqwest::Method, what: &str) -> Response {
    if !hangar_remote_run::protocol::valid_id(id) { return reply(Err(OpenError::new(422, "remote_run_invalid", "id inválido"))); }
    reply(call(st, machine, method, &there(id, what)).await.map(|answer| (StatusCode::OK, answer)))
}
