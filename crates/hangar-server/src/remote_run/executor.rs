//! A máquina que roda: só o dono, e só para outra máquina dele que a pessoa autorizou aqui. O servidor grava e lê a
//! pasta do trabalho; quem roda é o supervisor, fora dele.
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use axum::extract::{ConnectInfo, Path as UrlPath, Request, State};
use axum::http::{Method, StatusCode};
use axum::response::Response;
use hangar_api::status::{DirSize, HostBlock};
use hangar_machine_move::{archive, git};
use hangar_machine_move::incoming::blocking;
use hangar_machine_move::intake::{MAX_WHOLE_BYTES, PART_BYTES};
use hangar_remote_run::{copies, output, packages};
use hangar_remote_run::protocol::{CHUNK_BYTES, Chunk, FailReason, Offer, Package, Refused, RunRequest, RunState, Sent, Status};
use hangar_remote_run::role::{self, Config, Role};
use hangar_remote_run::runs::{self, Order, Run};
use hangar_status::host::HostReader;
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

/// `GET`/`PUT /api/remote-runs/config`: o que esta máquina faz pelas outras, o que roda agora e a folga dela.
pub async fn config(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    let chosen = if request.method() == Method::PUT {
        match body::<Config>(request).await { Ok(config) => Some(config), Err(error) => return reply(Err(error)) }
    } else { None };
    let home = st.accounts.env.home.clone();
    reply(blocking(move || {
        if let Some(config) = chosen { role::save(&home, config).map_err(io)?; }
        let server = std::env::current_exe().map_err(io)?;
        let now = SystemTime::now();
        let seen = runs::activity(&home, now).map_err(io)?;
        // Quem não ajuda só diz o motivo: medir no Windows custa uma espera.
        let host = if cfg!(target_os = "linux") { host(&home) } else { None };
        Ok((StatusCode::OK, json!({
            "role": role::load(&home).map_err(io)?.role,
            "supported": cfg!(target_os = "linux"),
            "os": std::env::consts::OS,
            "now": now.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs_f64(),
            "packages_ready": packages_ready(),
            "packages_command": format!("sudo {} remote-run-allow-packages", server.display()),
            "running": seen.running,
            "last_at": seen.last_at,
            "disk_free": host.as_ref().map(|host| host.disk_home.total.saturating_sub(host.disk_home.used)),
            "disk_needed": copies::DISK_TO_START,
            "cpu_pct": host.as_ref().and_then(|host| host.cpu_pct),
            "mem_total": host.as_ref().map_or(0, |host| host.mem_total),
            "mem_available": host.as_ref().map_or(0, |host| host.mem_available),
        })))
    }).await)
}

/// A máquina agora. O uso da CPU é o de entre duas leituras: a carga média continuaria alta minutos depois do comando.
fn host(home: &Path) -> Option<HostBlock> {
    static LAST: Mutex<Option<(HostReader, Instant, Option<HostBlock>)>> = Mutex::new(None);
    /// Dois aparelhos com a tela aberta: entre leituras coladas não há uso a medir.
    const FRESH: Duration = Duration::from_secs(1);
    const NONE: DirSize = DirSize { bytes: None, computing: false };
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, at, block)) = last.as_ref() && at.elapsed() < FRESH { return block.clone(); }
    let mut reader = last.take().map(|(reader, ..)| reader).unwrap_or_default();
    let block = reader.read_at(home, &std::env::temp_dir(), NONE, NONE);
    *last = Some((reader, Instant::now(), block.clone()));
    block
}

/// Só o "já liberou" fica guardado: cada conferência abre um `sudo`, e quem acabou de liberar vê na hora.
fn packages_ready() -> bool {
    static SEEN: Mutex<Option<Instant>> = Mutex::new(None);
    let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    if seen.is_some_and(|at| at.elapsed() < Duration::from_secs(60)) { return true; }
    let ready = packages::ready();
    *seen = ready.then(Instant::now);
    ready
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

/// `POST /api/remote-runs/offer`: se o mesmo pedido seria aceito aqui, e quando. Nada fica reservado.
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
    let by_files = match code_of(home, wanted, || search(st, wanted))? {
        Code::Repo(_) => false,
        Code::Files => true,
        Code::Missing => return Ok(Offer::refusing(Refused::NoRepo)),
    };
    let next = copies::next(home, wanted, by_files, hangar_status::host::free_bytes(home)).map_err(io)?;
    hangar_remote_run::offer::offer(home, wanted, &next, std::time::SystemTime::now()).map_err(io)
}
#[cfg(not(target_os = "linux"))]
fn look(_: &AppState, _: &RunRequest) -> Result<Offer, OpenError> { Ok(Offer::refusing(Refused::System)) }

/// De onde o código do pedido sai.
#[derive(Debug, PartialEq, Eq)]
enum Code {
    /// Do repositório que esta máquina tem, mais o pacote da origem.
    Repo(PathBuf),
    /// Da origem, por lista de arquivos.
    Files,
    Missing,
}

/// A oferta e o trabalho perguntam aqui, para a cópia prometida ser a usada. `search` lê todos os repositórios desta máquina, e por
/// isso fica para quando nenhuma cópia pronta responde.
fn code_of(home: &Path, wanted: &RunRequest, search: impl FnOnce() -> Result<Option<PathBuf>, OpenError>) -> Result<Code, OpenError> {
    let listed = wanted.project.is_some();
    if wanted.origin.is_empty() { return Ok(if listed { Code::Files } else { Code::Missing }); }
    let same = |repo: &PathBuf| git::origin_url(repo).is_ok_and(|url| hangar_placement::clone::same_repo(&url, &wanted.origin));
    if let Some(repo) = copies::source_of(home, wanted).filter(same) { return Ok(Code::Repo(repo)); }
    if listed && copies::ready_by_files(home, wanted) { return Ok(Code::Files); }
    Ok(match search()? {
        Some(repo) => Code::Repo(repo),
        None if listed => Code::Files,
        None => Code::Missing,
    })
}

fn search(st: &AppState, wanted: &RunRequest) -> Result<Option<PathBuf>, OpenError> {
    Ok(incoming::repo_with_origin(st, &wanted.origin)?.map(PathBuf::from))
}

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
        let source = match code_of(&home, &wanted, || search(&st, &wanted))? {
            Code::Repo(repo) => Some(repo),
            Code::Files => None,
            Code::Missing => return Err(OpenError::new(409, "remote_run_no_repo", "esta máquina não tem o repositório")),
        };
        runs::sweep(&home, std::time::SystemTime::now());
        if let Some(run) = Run::create(&home, &Order { request: wanted, source }).map_err(io)? {
            // A recusa é um resultado do trabalho: a origem o lê como lê os outros.
            if let Err(error) = launch(&home, &run, &id) {
                let state = RunState::Failed { reason: FailReason::NoScope, detail: error.to_string() };
                run.set_status(&Status { state, copy: String::new(), installed: Vec::new(), measured: None, wrote: None }).map_err(io)?;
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
    let part = match received(request, run.dir(), &package.sha256).await { Ok(part) => part, Err(response) => return response };
    reply(blocking(move || run.receive(&part, &package).map(|()| (StatusCode::OK, json!({}))).map_err(io)).await)
}

/// O corpo num arquivo novo de `dir`, conferido pelo resumo.
async fn received(request: Request, dir: &Path, sha256: &str) -> Result<PathBuf, Response> {
    let part = dir.join(format!("{}.part", hangar_core::ids::random_hex(8)));
    // Durante o envio a origem segue lendo a saída, e é isso que conta como contato.
    match tokio::time::timeout(RECEIVING_LIMIT, incoming::receive_checked(request, dir, &part, sha256)).await {
        Ok(received) => received.map(|_| part),
        Err(_) => {
            let _ = std::fs::remove_file(&part);
            Err(reply(Err(OpenError::new(408, "remote_run_package_late", "o pacote demorou demais"))))
        }
    }
}

/// O `received` de um pedido que cabe numa parte e diz o próprio resumo no endereço.
async fn received_part(request: Request, dir: &Path) -> Result<PathBuf, Response> {
    let (request, sha256) = incoming::one_part(request)?;
    received(request, dir, &sha256).await
}

/// O trabalho ainda quer o que chega. Acabado, ele já apagou as partes, e uma nova ficaria no disco sem ninguém para usá-la.
fn still_wanted(run: &Run) -> Result<(), OpenError> {
    if !run.status().map_err(io)?.state.finished() { return Ok(()); }
    let _ = hangar_core::fs::remove_tree(&run.parts());
    Err(OpenError::new(409, "remote_run_over", "o comando já acabou nesta máquina"))
}

/// `PUT /api/remote-runs/{id}/list?sha256=`: os arquivos do projeto, com o resumo de cada um.
pub async fn list(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, UrlPath(id): UrlPath<String>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    let run = match run_of(&st, &id) { Ok(run) => run, Err(error) => return reply(Err(error)) };
    let part = match received_part(request, run.dir()).await { Ok(part) => part, Err(response) => return response };
    reply(blocking(move || {
        if let Err(over) = still_wanted(&run) { let _ = std::fs::remove_file(part); return Err(over); }
        run.receive_list(&part).map(|()| (StatusCode::OK, json!({}))).map_err(io)
    }).await)
}

/// `PUT /api/remote-runs/{id}/files/{part}?sha256=`: um pedaço do pacote com os arquivos que faltam. Repetido, troca o anterior.
pub async fn files_part(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, UrlPath((id, part)): UrlPath<(String, u32)>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    let run = match run_of(&st, &id) { Ok(run) => run, Err(error) => return reply(Err(error)) };
    if u64::from(part) >= MAX_WHOLE_BYTES / PART_BYTES { return reply(Err(OpenError::new(413, "remote_run_too_big", "o código passa do que esta máquina recebe"))); }
    let dir = run.parts();
    let arrived = match received_part(request, &dir).await { Ok(arrived) => arrived, Err(response) => return response };
    reply(blocking(move || {
        still_wanted(&run)?;
        std::fs::rename(arrived, archive::part_path(&dir, part)).map(|()| (StatusCode::OK, json!({}))).map_err(io)
    }).await)
}

/// `POST /api/remote-runs/{id}/files`: todas as partes chegaram.
pub async fn files(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, UrlPath(id): UrlPath<String>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    let run = match run_of(&st, &id) { Ok(run) => run, Err(error) => return reply(Err(error)) };
    let sent: Sent = match body(request).await { Ok(sent) => sent, Err(error) => return reply(Err(error)) };
    reply(blocking(move || {
        // Repetido, as partes já podem ter saído do disco.
        if run.sent().map_err(io)?.is_none() {
            still_wanted(&run)?;
            if !archive::parts_arrived(&run.parts(), sent.parts, sent.bytes) { return Err(OpenError::new(409, "remote_run_files_missing", "faltam partes do código")); }
            run.receive_files(&sent).map_err(io)?;
        }
        Ok((StatusCode::OK, json!({})))
    }).await)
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
            let settled = !raw.is_empty() || status.state.finished() || status.state.awaits();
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

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn a_ready_copy_says_where_the_code_comes_from_while_it_can() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let request = |project: bool| RunRequest {
            id: "a".repeat(32), from: "nb".into(), origin: "https://example.com/a/b".into(), checkout: "/h/b".into(), argv: vec!["cargo".into(), "test".into()],
            cwd_rel: String::new(), env: Vec::new(), toolchain: String::new(), max_wait_secs: None, channel: None, project: project.then(|| "https://example.com/a/b".into()),
        };
        let found = PathBuf::from("/h/found");
        let code = |project: bool, here: Option<&PathBuf>| code_of(home, &request(project), || Ok(here.cloned())).unwrap();
        assert_eq!((code(false, None), code(true, None), code(true, Some(&found))), (Code::Missing, Code::Files, Code::Repo(found.clone())));
        let listed = RunRequest { origin: String::new(), ..request(true) };
        assert_eq!(code_of(home, &listed, || panic!("não há o que procurar")).unwrap(), Code::Files);

        let copy = |by_files: bool| {
            let copy = copies::take(home, &request(true), by_files, || None).unwrap().unwrap();
            std::fs::create_dir_all(&copy.folder).unwrap();
            copy
        };
        drop(copy(true));
        assert_eq!(code(true, Some(&found)), Code::Files, "o repositório chegou depois, e a cópia pronta ainda serve");
        assert_eq!(code(false, Some(&found)), Code::Repo(found.clone()));

        let repo = home.join("repo");
        std::fs::create_dir(&repo).unwrap();
        for args in [&["init", "-q"][..], &["remote", "add", "origin", "https://example.com/a/b.git"]] {
            let out = std::process::Command::new("git").arg("-C").arg(&repo).args(args).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        }
        copy(false).set_source(&repo).unwrap();
        assert_eq!(code(true, None), Code::Repo(repo.clone()));
        std::fs::remove_dir_all(&repo).unwrap();
        assert_eq!((code(true, None), code(false, None)), (Code::Files, Code::Missing), "a cópia não serve sem o repositório dela");
    }
}
