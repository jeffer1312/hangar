//! A máquina que pede: o comando fala com o servidor daqui, que conhece as outras, monta o pacote e repassa a saída.
//! Nada fica em memória: reiniciar este servidor só atrasa a próxima leitura.
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{ConnectInfo, Path as UrlPath, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use futures_util::future::join_all;
use hangar_machine_move::archive::{self, Packed};
use hangar_machine_move::git;
use hangar_machine_move::incoming::blocking;
use hangar_machine_move::intake::{MAX_WHOLE_BYTES, PART_BYTES};
use hangar_machine_move::outgoing::Remote;
use hangar_remote_run::manifest::{self, Content, Files, Seen, Snapshot};
use hangar_remote_run::protocol::{Answer, Chunk, MAX_PACKAGE_BYTES, Offer, Outgoing, Package, Refused, RunRequest, RunState};
use hangar_remote_run::{EXECUTOR_PATIENCE, ORIGIN_PATIENCE, uptime};
use serde_json::{Value, json};

use super::{body, io};
use crate::groups::peers::PeerError;
use crate::machine_move::{outgoing::{send_again, send_parts}, reply, ssh};
use crate::mcp::{identity, shared_guard};
use crate::routes::{AppState, owner_gate};
use crate::session_open::OpenError;

/// Sem contato por este tempo durante o envio, a origem desiste; com o prazo em que o comando morre lá, dá `ORIGIN_PATIENCE`.
const SEND_PATIENCE: f64 = ORIGIN_PATIENCE - EXECUTOR_PATIENCE;
const RETRY: Duration = Duration::from_secs(2);
const LOOK_AGAIN: Duration = Duration::from_millis(200);
/// Quanto cada máquina tem para dizer se roda o comando: ele está parado esperando.
const OFFER_WAIT: Duration = Duration::from_secs(3);

fn there(id: &str, what: &str) -> String { format!("/api/remote-runs/{id}/{what}") }

fn refused(machine: &str, error: PeerError) -> OpenError {
    match error {
        error if error.missing_route() => OpenError::new(409, "remote_run_outdated", format!("o Hangar de {machine} ainda não roda comandos das outras")),
        PeerError::Refused { status, detail } => {
            let said = detail.get("msg").and_then(Value::as_str).map_or_else(|| detail.to_string(), str::to_owned);
            OpenError::new(status, "remote_run_refused", format!("{machine}: {said}"))
        }
        PeerError::Unknown => OpenError::new(404, "remote_run_unknown_machine", format!("{machine} não está entre as suas máquinas")),
        other => OpenError::new(502, "remote_run_unreachable", other.text(machine)),
    }
}

/// A máquina só conhece o pacote do git: ela recusa por inválido o pedido sem `origin`, que aqui já passou pela conferência.
fn only_takes_git(request: &RunRequest, error: &PeerError) -> bool {
    request.origin.is_empty() && matches!(error, PeerError::Refused { status: 422, .. })
}

async fn call(st: &AppState, machine: &str, method: reqwest::Method, path: &str) -> Result<Value, OpenError> {
    let answer = st.peers.call_status(machine, method, path, None).await.map_err(|error| refused(machine, error))?;
    Ok(answer.1.unwrap_or(Value::Null))
}

/// `POST /api/remote-runs/outgoing/offers`: o que cada máquina do dono responde sobre o comando, perguntadas juntas.
pub async fn offers(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    reply(ask(&st, request).await)
}

async fn ask(st: &Arc<AppState>, request: Request) -> Result<(StatusCode, Value), OpenError> {
    unseen(st, request.headers()).await?;
    let mut wanted: RunRequest = body(request).await?;
    wanted.from = st.current_server_id();
    // As variáveis só vão para a máquina escolhida.
    wanted.env.clear();
    if !wanted.valid() { return Err(OpenError::new(422, "remote_run_invalid", "este comando não roda em outra máquina")); }
    let peers = st.peers.clone();
    let machines = blocking(move || Ok(peers.enabled_ids())).await?;
    let question = json!(wanted);
    let answers = join_all(machines.into_iter().filter(|machine| *machine != wanted.from).map(|machine| {
        let (question, wanted) = (&question, &wanted);
        async move {
            let asked = tokio::time::timeout(OFFER_WAIT, st.peers.call(&machine, reqwest::Method::POST, "/api/remote-runs/offer", Some(question))).await;
            let offer = match asked {
                Ok(Err(error)) if only_takes_git(wanted, &error) => Some(Offer::refusing(Refused::Outdated)),
                asked => asked.ok().and_then(Result::ok).flatten().and_then(|offer| serde_json::from_value(offer).ok()),
            };
            Answer { machine, offer }
        }
    })).await;
    Ok((StatusCode::OK, json!(answers)))
}

/// `POST /api/remote-runs/outgoing`: volta quando a outra máquina já tem o código.
pub async fn start(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    reply(begin(&st, request).await)
}

async fn begin(st: &Arc<AppState>, request: Request) -> Result<(StatusCode, Value), OpenError> {
    unseen(st, request.headers()).await?;
    let mut wanted: Outgoing = body(request).await?;
    wanted.request.from = st.current_server_id();
    if !wanted.request.valid() { return Err(OpenError::new(422, "remote_run_invalid", "este comando não roda em outra máquina")); }
    st.peers.call_opening(&wanted.machine, reqwest::Method::POST, "/api/remote-runs", Some(&json!(wanted.request))).await
        .map_err(|error| if only_takes_git(&wanted.request, &error) {
            OpenError::new(409, "remote_run_outdated", format!("{} {}", wanted.machine, Refused::Outdated))
        } else { refused(&wanted.machine, error) })?;
    deliver(st, &wanted).await.map(|left| (StatusCode::CREATED, json!({ "left": left })))
}

/// A sessão que chamou não é vista por gente de fora. A que não se descobre qual é conta como vista; sem identidade
/// nenhuma, é a pessoa no terminal dela.
async fn unseen(st: &Arc<AppState>, headers: &axum::http::HeaderMap) -> Result<(), OpenError> {
    if !identity::presented(headers) { return Ok(()); }
    let local = identity::Local { home: &st.accounts.env.home, mux: &st.list.env().mux };
    let hidden = match identity::resolve(headers, &local, &st.cfg.internal_secret).await {
        Ok((name, _)) => shared_guard::ensure_movable(st, &name).await.is_ok(),
        Err(_) => false,
    };
    if hidden { return Ok(()); }
    Err(OpenError::new(403, "remote_run_shared", "a sessão pode ser vista por gente de fora, e o código dela não vai a outra máquina"))
}

/// Os arquivos novos que ficaram por parecer segredo.
async fn deliver(st: &Arc<AppState>, wanted: &Outgoing) -> Result<Vec<String>, OpenError> {
    let (machine, id) = (wanted.machine.as_str(), wanted.request.id.clone());
    // O trabalho já acabou lá: quem pediu lê o motivo na saída, como o de qualquer outro.
    let ready = wait_state(st, machine, &id, |state| match state {
        RunState::AwaitingPackage { have } => Some(Some(have)),
        RunState::AwaitingList => Some(None),
        _ => None,
    }).await;
    let have = match ready {
        Ok(Some(have)) => have,
        Ok(None) => return Ok(Vec::new()),
        Err(error) => { let _ = call(st, machine, reqwest::Method::POST, &there(&id, "cancel")).await; return Err(error); }
    };
    let sent = tokio::select! {
        sent = async { match have { Some(have) => send(st, wanted, have).await, None => send_files(st, wanted).await } } => sent,
        () = keep_alive(st, machine, &id) => Err(OpenError::new(502, "remote_run_unreachable", format!("{machine} parou de responder durante o envio"))),
    };
    if sent.is_ok() { return sent; }
    // Ele acabou no meio do envio, e a recusa do que chegou depois não diz por quê.
    if over(st, machine, &id).await { return Ok(Vec::new()); }
    stop_there(st, machine, &id).await;
    sent
}

async fn over(st: &AppState, machine: &str, id: &str) -> bool {
    let answer = call(st, machine, reqwest::Method::GET, &there(id, "output?from=0")).await.ok();
    answer.and_then(|answer| serde_json::from_value::<Chunk>(answer).ok()).is_some_and(|chunk| chunk.status.state.finished())
}

/// O pacote pode ter chegado e o comando ter começado: só devolve com o cancelamento respondido ou com o prazo em que ele
/// morre lá sozinho.
async fn stop_there(st: &AppState, machine: &str, id: &str) {
    let since = uptime();
    while call(st, machine, reqwest::Method::POST, &there(id, "cancel")).await.is_err_and(|error| error.status >= 500) {
        if uptime() - since > EXECUTOR_PATIENCE { return; }
        tokio::time::sleep(RETRY).await;
    }
}

/// Montar o pacote numa máquina ocupada pode passar do prazo de contato de lá. Termina quando ela para de responder.
async fn keep_alive(st: &AppState, machine: &str, id: &str) {
    let mut heard = uptime();
    while uptime() - heard <= SEND_PATIENCE {
        tokio::time::sleep(Duration::from_secs(15)).await;
        if call(st, machine, reqwest::Method::GET, &there(id, "output?from=0")).await.is_ok() { heard = uptime(); }
    }
}

async fn send(st: &Arc<AppState>, wanted: &Outgoing, have: Vec<String>) -> Result<Vec<String>, OpenError> {
    let (machine, id) = (wanted.machine.as_str(), wanted.request.id.clone());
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
    let (bundle, package, left) = packed?;
    let path = format!("{}?package={}", there(&id, "package"), package.to_param().map_err(|error| io(error.into()))?);
    send_again(&ssh::sender(st, machine).await, machine, reqwest::Method::PUT, &path, &bundle, "application/octet-stream").await.map(|()| left).map_err(|error| unsent(machine, error))
}

fn unsent(machine: &str, error: Remote) -> OpenError {
    match error {
        Remote::Refused { status, detail, .. } => OpenError::new(status, "remote_run_refused", format!("{machine}: {detail}")),
        Remote::Unreachable(text) => OpenError::new(502, "remote_run_unreachable", text),
    }
}

/// O código por lista de arquivos: vai a lista, a máquina diz o que falta, e só isso viaja.
async fn send_files(st: &Arc<AppState>, wanted: &Outgoing) -> Result<Vec<String>, OpenError> {
    let (machine, id) = (wanted.machine.as_str(), wanted.request.id.as_str());
    let (home, root) = (st.accounts.env.home.clone(), PathBuf::from(&wanted.request.checkout));
    let (Snapshot { files, left }, list) = blocking({
        let (home, root) = (home.clone(), root.clone());
        move || listed(&home, &root)
    }).await?;
    let peers = ssh::sender(st, machine).await;
    let path = format!("{}?sha256={}", there(id, "list"), hangar_core::ids::sha256_hex(&list));
    send_again(&peers, machine, reqwest::Method::PUT, &path, &list, "application/json").await.map_err(|error| unsent(machine, error))?;
    // Nada a mandar: ela já segue para a fila.
    let missing = wait_state(st, machine, id, |state| match state {
        RunState::AwaitingFiles { missing } => Some(missing),
        RunState::Waiting | RunState::Running => Some(Vec::new()),
        _ => None,
    }).await?.unwrap_or_default();
    if missing.is_empty() { return Ok(left); }
    let folder = Folder(hangar_remote_run::base_dir(&home).join("outgoing").join(id));
    let (folder, packed) = blocking(move || pack_files(&root, &folder.0, &files, &missing).map(|packed| (folder, packed))).await?;
    send_parts(&peers, machine, &there(id, "files"), &folder.tar(), &packed, PART_BYTES, |_| ()).await.map_err(|error| unsent(machine, error))?;
    Ok(left)
}

/// A pasta de um envio sai do disco com ele, mesmo interrompido.
struct Folder(PathBuf);

impl Folder {
    fn tar(&self) -> PathBuf { tar_in(&self.0) }
}

impl Drop for Folder { fn drop(&mut self) { let _ = hangar_core::fs::remove_tree(&self.0); } }

fn tar_in(folder: &Path) -> PathBuf { folder.join("files.tar.zst") }

/// O que o checkout tem agora, e a lista como viaja.
fn listed(home: &Path, root: &Path) -> Result<(Snapshot, Vec<u8>), OpenError> {
    let now = std::time::SystemTime::now();
    let note = manifest::seen_path(home, root);
    let mut seen = Seen::load(&note);
    let snapshot = manifest::snapshot(root, &mut seen, now, secret_file).map_err(failed)?;
    // Sem eles, a próxima vez só relê tudo.
    if let Err(error) = seen.save(&note) { tracing::warn!(%error, "os resumos dos arquivos do projeto não foram guardados"); }
    hangar_remote_run::sweep_origin(home, now);
    let list = serde_json::to_vec(&snapshot.files).map_err(|error| io(error.into()))?;
    if list.len() as u64 > PART_BYTES { return Err(OpenError::new(409, "remote_run_files", "a lista de arquivos do projeto é grande demais")); }
    Ok((snapshot, list))
}

fn pack_files(root: &Path, folder: &Path, files: &Files, missing: &[u32]) -> Result<Packed, OpenError> {
    hangar_remote_run::private_dir(folder).map_err(io)?;
    // O destino de um link já foi na lista.
    let wanted: Vec<(String, PathBuf)> = manifest::at(files, missing).into_iter().filter(|(_, _, content)| !matches!(content, Content::Link(_)))
        .map(|(at, path, _)| (at.to_string(), root.join(path))).collect();
    let bytes: u64 = wanted.iter().filter_map(|(_, path)| std::fs::symlink_metadata(path).ok()).map(|meta| meta.len()).sum();
    if bytes > MAX_WHOLE_BYTES { return Err(OpenError::new(409, "remote_run_too_big", "o código passa do que a outra máquina recebe")); }
    let entries: Vec<(&str, &Path)> = wanted.iter().map(|(name, path)| (name.as_str(), path.as_path())).collect();
    archive::pack_compressed(&tar_in(folder), &entries).map_err(|error| OpenError::new(409, "remote_run_files", format!("o código não foi lido para o envio: {error}")))
}

/// Espera o trabalho chegar a um estado que `ready` reconheça. `None`: ele acabou antes disso.
async fn wait_state<T>(st: &AppState, machine: &str, id: &str, ready: impl Fn(RunState) -> Option<T>) -> Result<Option<T>, OpenError> {
    let mut heard = std::time::Instant::now();
    loop {
        match call(st, machine, reqwest::Method::GET, &there(id, "output?from=0")).await {
            Ok(answer) => {
                heard = std::time::Instant::now();
                let chunk: Chunk = serde_json::from_value(answer).map_err(|error| io(error.into()))?;
                let (finished, awaits) = (chunk.status.state.finished(), chunk.status.state.awaits());
                if finished { return Ok(None); }
                if let Some(found) = ready(chunk.status.state) { return Ok(Some(found)); }
                // Ela ainda não viu o que chegou, e responde a este estado na hora.
                if awaits { tokio::time::sleep(LOOK_AGAIN).await; }
            }
            // Falha de rede curta não desperdiça a cópia que já está sendo feita.
            Err(error) if error.status == 502 && heard.elapsed().as_secs_f64() < EXECUTOR_PATIENCE => {
                tokio::time::sleep(RETRY).await;
            }
            Err(error) => return Err(error),
        }
    }
}

/// Arquivo novo que não sai desta máquina, mesmo fora do `.gitignore`. Código não é segredo por causa da pasta.
pub(super) fn secret_file(path: &str) -> bool {
    ![".rs", "example", "sample", "template"].iter().any(|end| path.ends_with(end)) && crate::remote_fs::sensitive_path(Path::new(path))
}

fn failed(error: git::GitError) -> OpenError { OpenError::new(409, error.code, error.detail) }

fn readable(paths: &[String]) -> Result<(), OpenError> { paths.iter().try_for_each(|path| manifest::exact_name(path)).map_err(failed) }

fn pack(root: &Path, id: &str, folder: &Path, have: &[String]) -> Result<(Vec<u8>, Package, Vec<String>), OpenError> {
    hangar_remote_run::private_dir(folder).map_err(io)?;
    let mut leave = git::untracked(root).map_err(failed)?;
    readable(&leave)?;
    leave.retain(|path| secret_file(path));
    let (export, sent) = git::export_from(root, id, folder, MAX_PACKAGE_BYTES, &leave, have).map_err(failed)?;
    readable(&sent.added)?;
    if let Some(path) = sent.added.iter().find(|path| secret_file(path)) {
        return Err(OpenError::new(409, "remote_run_secret", format!("{path} é novo, parece ter senha e já está no stage")));
    }
    let bundle = std::fs::read(&export.bundle).map_err(io)?;
    let sha256 = hangar_core::ids::sha256_hex(&bundle);
    Ok((bundle, Package { manifest: export.manifest, sha256, disk: sent.disk }, leave))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_machine_that_only_takes_the_git_package_is_told_apart() {
        let request = |origin: &str| RunRequest {
            id: "a".repeat(32), from: "nb".into(), origin: origin.into(), checkout: "/h/b".into(), argv: vec!["cargo".into(), "test".into()],
            cwd_rel: String::new(), env: Vec::new(), toolchain: String::new(), max_wait_secs: None, channel: None, project: Some("/h/b".into()),
        };
        let error = |status: u16| PeerError::Refused { status, detail: json!({"code": "remote_run_invalid"}) };
        assert!(only_takes_git(&request(""), &error(422)));
        assert!(!only_takes_git(&request("https://example.com/a/b"), &error(422)) && !only_takes_git(&request(""), &error(409)));
    }

    #[test]
    fn what_was_packed_leaves_the_disk_with_the_sending() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.rs"), "a").unwrap();
        let file = Content::File(hangar_core::ids::sha256_hex(b"a"));
        let files = Files::from([("a.rs".into(), file.clone()), ("gone.rs".into(), file), ("link".into(), Content::Link("a.rs".into()))]);
        let folder = Folder(dir.path().join("out"));
        let packed = pack_files(dir.path(), &folder.0, &files, &[0, 2]).unwrap();
        assert_eq!(std::fs::metadata(folder.tar()).unwrap().len(), packed.bytes);
        assert_eq!(pack_files(dir.path(), &folder.0, &files, &[1]).unwrap_err().code, Some("remote_run_files"));
        drop(folder);
        assert!(!dir.path().join("out").exists());
    }

    #[test]
    fn a_new_file_whose_name_is_not_read_exactly_stops_the_package() {
        assert!(readable(&["a b/ç.rs".into(), ".env".into()]).is_ok());
        for name in ["cert\n.pem", "a\u{FFFD}.key"] { assert_eq!(readable(&[name.into()]).unwrap_err().code, Some("remote_run_name")); }
    }

    #[test]
    fn a_new_file_with_credentials_stays() {
        for path in [".env", "api/.env.local", "certs/Site.PEM", "a.key", ".npmrc", "x/.kube/config", ".config/gh/hosts.yml"] { assert!(secret_file(path), "{path}"); }
        for path in [".env.example", "src/env.rs", "src/token.rs", "tests/keyrings/main.rs", "Cargo.toml"] { assert!(!secret_file(path), "{path}"); }
    }
}
