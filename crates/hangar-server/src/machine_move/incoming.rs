//! Lado que recebe a sessão (B), no servidor: a oferta (o plano com os fatos desta máquina), o pacote lido em
//! fluxo para o disco, as rotas de estado, `open`, `commit` e `abort`, e o `Receiver` que a abertura do crate
//! (`hangar_machine_move::incoming`) usa para abrir, fechar e entregar aqui.
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::to_bytes;
use axum::extract::{ConnectInfo, Path as UrlPath, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use futures_util::StreamExt;
use futures_util::future::BoxFuture;
use hangar_machine_move::archive;
use hangar_machine_move::git;
use hangar_machine_move::incoming::*;
use hangar_machine_move::intake::{Intake, MAX_WHOLE_BYTES, PART_BYTES};
pub use hangar_machine_move::incoming::{Incoming, Launch, Plan, Received, Undo, reserves};
use hangar_machine_move::record::{IncomingPhase, IncomingRecord};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;

use super::{now, record_error, reply};
use crate::accounts::environment::AccountEnvironment;
use crate::routes::{AppState, owner_gate};
use crate::session_open::{AgentProvider, OpenCaller, OpenError, Resolved, SessionOpenRequest, SessionSpec, Surface};
use crate::session_write::{detail_body, json_response};

/// Cabeçalho com o sha256 que A calculou do pacote.
pub const SHA_HEADER: &str = "x-hangar-sha256";
const CLONE_WAIT: std::time::Duration = std::time::Duration::from_secs(600);

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OfferBody {
    id: String,
    session: String,
    source: String,
    provider: AgentProvider,
    surface: Surface,
    #[serde(default)]
    engine: Option<String>,
    origin: String,
    #[serde(default)]
    branch: Option<String>,
    #[serde(default)]
    bytes: u64,
    #[serde(default)]
    dry_run: bool,
}

fn home_of(st: &AppState) -> PathBuf { st.accounts.env.home.clone() }

/// Quantos `origin` se leem ao mesmo tempo na procura do repositório.
const ORIGIN_READS: usize = 8;

/// O primeiro de `repos` (na ordem) cujo `origin` é `origin`, lidos em paralelo.
fn first_with_origin<'a>(repos: &'a [String], origin: &str) -> Option<&'a String> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (next, best) = (AtomicUsize::new(0), AtomicUsize::new(usize::MAX));
    std::thread::scope(|scope| {
        for _ in 0..ORIGIN_READS.min(repos.len()) {
            scope.spawn(|| loop {
                let at = next.fetch_add(1, Ordering::Relaxed);
                // Um anterior já achou: os seguintes não mudam a resposta.
                if at >= repos.len() || at > best.load(Ordering::Relaxed) { return; }
                if git::origin_url(Path::new(&repos[at])).is_ok_and(|url| hangar_placement::clone::same_repo(&url, origin)) {
                    best.fetch_min(at, Ordering::Relaxed);
                }
            });
        }
    });
    repos.get(best.into_inner())
}

/// As pastas varridas desta máquina e os repositórios delas.
fn scanned(st: &AppState) -> Result<(Vec<String>, Vec<String>), OpenError> {
    let unreadable = |_| OpenError::new(500, "machine_move_scan_unavailable", "não consegui ler as pastas varridas desta máquina");
    let roots = crate::worktree_context::roots(st).map_err(unreadable)?;
    let repos = hangar_workspace::worktrees::discover_repositories(&roots).repos;
    Ok((roots, repos))
}

/// O repositório daqui com o mesmo `origin`.
pub(crate) fn repo_with_origin(st: &AppState, origin: &str) -> Result<Option<String>, OpenError> {
    Ok(first_with_origin(&scanned(st)?.1, origin).cloned())
}

/// O repositório daqui com o mesmo `origin`, ou a pasta onde clonar.
fn find_repo(st: &AppState, origin: &str) -> Result<(Option<String>, Option<String>), OpenError> {
    let (roots, repos) = scanned(st)?;
    if let Some(root) = first_with_origin(&repos, origin) { return Ok((Some(root.clone()), None)); }
    let configured = hangar_placement::store::load(&st.accounts.env.home).ok()
        .and_then(|config| config.clone_dirs.get(&st.current_server_id()).cloned());
    // ponytail: sem pasta de clone escolhida, a pasta-mãe do primeiro repositório achado, senão a primeira raiz.
    let fallback = repos.first().and_then(|root| Path::new(root).parent()).map(|p| p.to_string_lossy().into_owned())
        .or_else(|| roots.first().cloned());
    let dir = configured.or(fallback).ok_or_else(|| OpenError::new(409, "machine_move_repo_unavailable", "esta máquina não tem o repositório nem pasta onde cloná-lo"))?;
    Ok((None, Some(crate::worktree_context::expanded(&dir, &st.accounts.env).to_string_lossy().into_owned())))
}

/// O nome está livre aqui: nenhuma sessão, abertura em curso nem outra mudança que chega com ele.
fn name_free(st: &AppState, name: &str, id: &str) -> Result<(), OpenError> {
    let facts = crate::session_open::facts::LocalFacts::shared(st.accounts.env.clone(), &st.accounts, tokio::runtime::Handle::current()).moving_in(id);
    let taken = crate::session_open::OpenFacts::name_in_use(&facts, name)? || crate::session_open::open::NameClaim::opening(name);
    if taken { return Err(OpenError::new(409, "machine_move_name_taken", format!("já existe uma sessão {name} nesta máquina"))); }
    Ok(())
}

/// A branch já está aberta aqui: só passa quando é a pasta que a outra sessão da mesma pasta trouxe. Sem `state`, A ainda
/// não mediu a dela, e a oferta repetida antes de parar confere.
fn joinable(records: &[Incoming], source: &str, state: Option<&str>, branch: &str, folder: &str) -> Result<String, OpenError> {
    folders_from(records, source).find(|known| Path::new(&known.cwd) == Path::new(folder) && state.is_none_or(|state| state == known.state))
        .map(|known| known.cwd.clone())
        .ok_or_else(|| OpenError::new(409, git::BRANCH_CHECKED_OUT, format!("a branch {branch} já está aberta em {folder}")).with_params(json!({"path": folder})))
}

/// A pasta que a outra sessão da mesma pasta já trouxe, ou aquela onde `branch` está aberta neste repositório, se esta mudança pode
/// entrar nela.
fn shared_folder(records: &[Incoming], source: &str, state: Option<&str>, root: Option<&str>, branch: Option<&str>) -> Result<Option<String>, OpenError> {
    // Pelo estado primeiro: com HEAD solto não há branch para procurar.
    if let Some(known) = state.and_then(|state| joined_folder(records, source, state, branch)) { return Ok(Some(known.cwd.clone())); }
    // Lista que não se lê não recusa aqui: o import confere de novo antes de criar a worktree.
    let (Some(root), Some(branch)) = (root, branch) else { return Ok(None) };
    let Ok(Some(folder)) = git::checked_out_at(Path::new(root), branch) else { return Ok(None) };
    joinable(records, source, state, branch, &folder).map(Some)
}

/// Tudo que recusa a oferta, sem efeito: nome, agente, motor, conta, repositório e pasta.
fn plan_offer(st: &AppState, body: &OfferBody, records: &[Incoming], state: Option<&str>) -> Result<Plan, OpenError> {
    let env = &st.accounts.env;
    if crate::list::discover_other::sanitize_session_name(&body.session) != body.session || body.session.is_empty() {
        return Err(OpenError::new(422, "machine_move_invalid_name", "nome de sessão inválido"));
    }
    if body.bytes > MAX_WHOLE_BYTES {
        return Err(OpenError::new(413, "machine_move_package_too_big", "as mudanças passam do que esta máquina recebe"));
    }
    name_free(st, &body.session, &body.id)?;
    let program = crate::harness_setup::commands::program(body.provider.name());
    if crate::cli_probe::resolve_program(program, env).is_none() {
        return Err(OpenError::new(409, "machine_move_provider_missing", format!("{program} não está instalado nesta máquina")));
    }
    if let Some(engine) = &body.engine {
        let names = crate::session_open::facts::engine_names(env).map_err(|_| OpenError::new(503, "machine_move_engine_unreadable", "os motores desta máquina estão ilegíveis"))?;
        if !names.contains(engine) { return Err(OpenError::new(409, "machine_move_engine_missing", format!("o motor {engine} não existe nesta máquina"))); }
    }
    if body.provider == AgentProvider::Codex && st.accounts.snapshot(crate::accounts::Provider::Codex).map_or(true, |accounts| accounts.is_empty()) {
        return Err(OpenError::new(409, "machine_move_no_account", "nenhuma conta Codex nesta máquina"));
    }
    let (repo_root, clone_dir) = find_repo(st, &body.origin)?;
    let shared = shared_folder(records, &body.source, state, repo_root.as_deref(), body.branch.as_deref())?;
    let folder = match &repo_root {
        Some(root) => Path::new(root).file_name().map(|n| n.to_string_lossy().into_owned()),
        None => hangar_placement::clone::folder_name(&body.origin),
    }.ok_or_else(|| OpenError::new(422, "machine_move_invalid_origin", "origin sem nome de repositório"))?;
    let cwd = match shared {
        Some(cwd) => PathBuf::from(cwd),
        None => planned_cwd(&env.home, &folder, &stem(body.branch.as_deref(), &body.session))?,
    };
    Ok(Plan { provider: body.provider, surface: body.surface, engine: body.engine.clone(), origin: body.origin.clone(),
        branch: body.branch.clone(), repo_root, clone_dir, cwd: cwd.to_string_lossy().into_owned() })
}

/// `POST /api/machine-moves/incoming`: a oferta de A. Com `dry_run` só responde; sem ele grava a reserva.
pub async fn offer(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    let state = crate::auth::query_param(request.uri().query(), "state").as_deref().and_then(sha_of);
    let parsed = to_bytes(request.into_body(), 64 * 1024).await.ok().and_then(|raw| serde_json::from_slice::<OfferBody>(&raw).ok());
    let Some(body) = parsed else {
        return json_response(StatusCode::UNPROCESSABLE_ENTITY, detail_body("erro_corpo_invalido", "oferta de mudança inválida", json!({})));
    };
    reply(blocking(move || make_offer(&st, body, state.as_deref())).await)
}

/// A oferta aceita: o estado, o que esta máquina recebe (`package`), que A lê antes de montar o pacote, e se a sessão entra na
/// pasta que outra já trouxe (`joined`).
fn offered(home: &Path, record: &Incoming, records: &[Incoming]) -> Value {
    let mut out = view(record);
    out["joined"] = json!(folders_from(records, &record.record.source).any(|folder| folder.cwd == record.plan.cwd));
    out["package"] = json!(Intake::here(hangar_status::host::free_bytes(home)));
    out
}

fn make_offer(st: &AppState, body: OfferBody, state: Option<&str>) -> Result<(StatusCode, Value), OpenError> {
    let home = home_of(st);
    let store = store(&home);
    store.path(&body.id).map_err(record_error)?;
    // A pasta é lida uma vez, e a trava segue até a gravação: duas ofertas do mesmo nome não passam juntas.
    // ponytail: a oferta de verdade segura a trava durante o plano (varredura dos repositórios); a prévia, não.
    let guard = lock();
    let (records, aged) = sweep(&home);
    for (session, _) in &aged {
        st.diag.report("rust.machine_move_commit_assumed", session, "machine_move_commit_assumed", "mudança aberta sem a confirmação da origem há uma semana: dada por concluída");
    }
    let new = |plan| Incoming { record: IncomingRecord::new(&body.id, &body.session, &body.source, now()), plan, package: None,
        undo: Undo::default(), target: None, detail: None, uncertain: false, folder: None };
    if body.dry_run {
        drop(guard);
        let mut out = offered(&home, &new(plan_offer(st, &body, &records, state)?), &records);
        out["phase"] = Value::Null;
        return Ok((StatusCode::OK, out));
    }
    if let Some(mut existing) = store.load::<Incoming>(&body.id).map_err(record_error)? {
        if existing.record.session != body.session { return Err(OpenError::new(409, "machine_move_id_conflict", "este id já é de outra mudança")); }
        // A repetida renova a reserva: o prazo conta do último contato de A, que pode esperar o turno por horas.
        if matches!(existing.record.phase, IncomingPhase::Offered | IncomingPhase::Received) {
            existing.record.phase_at = now();
            // A outra sessão da pasta pode ter clonado o repositório desde a oferta.
            if existing.plan.repo_root.is_none() && let Ok((Some(root), _)) = find_repo(st, &body.origin) {
                (existing.plan.repo_root, existing.plan.clone_dir) = (Some(root), None);
            }
            // A pasta planejada ocupada desde a oferta: a primeira livre ao lado, que A confere antes de parar.
            let cwd = PathBuf::from(&existing.plan.cwd);
            let shared = shared_folder(&records, &body.source, state, existing.plan.repo_root.as_deref(), existing.plan.branch.as_deref())?;
            if let Some(shared) = shared {
                existing.plan.cwd = shared;
            } else if cwd.exists() {
                let folder = cwd.parent().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let planned = planned_cwd(&home, &folder, &stem(existing.plan.branch.as_deref(), &existing.record.session))?;
                existing.plan.cwd = planned.to_string_lossy().into_owned();
            }
            store.save(&body.id, &existing).map_err(record_error)?;
        }
        return Ok((StatusCode::OK, offered(&home, &existing, &records)));
    }
    let record = new(plan_offer(st, &body, &records, state)?);
    if reserving(&records, &body.session, None, now()) {
        return Err(OpenError::new(409, "machine_move_name_taken", format!("o nome {} já está reservado", body.session)));
    }
    store.save(&body.id, &record).map_err(record_error)?;
    Ok((StatusCode::OK, offered(&home, &record, &records)))
}

/// `GET /api/machine-moves/incoming/{id}`.
pub async fn state(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, UrlPath(id): UrlPath<String>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    let home = home_of(&st);
    reply(blocking(move || load(&home, &id)?.map(|record| (StatusCode::OK, view(&record))).ok_or_else(|| unknown(&id))).await)
}

fn sha_header(request: &Request) -> Option<String> { sha_of(request.headers().get(SHA_HEADER)?.to_str().ok()?) }

fn sha_of(raw: &str) -> Option<String> {
    let value = raw.trim().to_ascii_lowercase();
    (value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())).then_some(value)
}

/// O que chega mora numa pasta que só o dono da máquina lê.
fn closed_cache(home: &Path) -> Result<(), OpenError> {
    hangar_machine_move::private_cache(home).map(drop).map_err(|_| OpenError::new(500, "machine_move_package_io", "não consegui criar a pasta do pacote"))
}

/// A mudança ainda recebe o pacote. `false`: já passou dele com este mesmo sha256, e o pedido é repetição.
fn receiving(record: &Incoming, sha256: Option<&str>) -> Result<bool, OpenError> {
    if record.record.expired(now()) { return Err(OpenError::new(410, "machine_move_offer_expired", "a oferta venceu")); }
    if matches!(record.record.phase, IncomingPhase::Offered | IncomingPhase::Received) { return Ok(true); }
    if sha256.is_some() && record.package.as_ref().map(|p| p.sha256.as_str()) == sha256 { return Ok(false); }
    Err(OpenError::new(409, "machine_move_package_late", "a mudança já passou do pacote"))
}

/// `PUT /api/machine-moves/incoming/{id}/package`: corpo cru lido em fluxo para o disco, conferido pelo sha256.
pub async fn package(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, UrlPath(id): UrlPath<String>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    if let Some(response) = crate::http_body_limit::precheck(request.headers()) { return response; }
    let Some(expected) = sha_header(&request) else {
        return reply(Err(OpenError::new(422, "machine_move_package_hash_missing", format!("falta o cabeçalho {SHA_HEADER}"))));
    };
    let home = home_of(&st);
    let (h, i) = (home.clone(), id.clone());
    let current = match blocking(move || { closed_cache(&h)?; load(&h, &i)?.ok_or_else(|| unknown(&i)) }).await {
        Ok(record) => record,
        Err(error) => return reply(Err(error)),
    };
    match receiving(&current, Some(&expected)) {
        Ok(true) => {}
        Ok(false) => return reply(Ok((StatusCode::OK, view(&current)))),
        Err(error) => return reply(Err(error)),
    }
    let dir = package_dir(&home, &id);
    let part = dir.join(format!("package.{}.part", hangar_core::ids::random_hex(8)));
    let bytes = match receive_checked(request, &dir, &part, &expected).await { Ok(bytes) => bytes, Err(response) => return response };
    reply(blocking(move || {
        let tar = dir.join("package.tar");
        let result = change(&home, &id, |record| {
            if record.package.as_ref().is_some_and(|p| p.sha256 == expected) && tar.exists() { return Ok(view(record)); }
            receiving(record, None)?;
            std::fs::rename(&part, &tar).map_err(|_| OpenError::new(500, "machine_move_package_io", "não consegui gravar o pacote"))?;
            record.package = Some(Received { sha256: expected, bytes, parts: None });
            if record.record.phase == IncomingPhase::Offered { advance(record, IncomingPhase::Received)?; }
            Ok(view(record))
        });
        let _ = std::fs::remove_file(&part);
        result?.map(|body| (StatusCode::OK, body)).ok_or_else(|| unknown(&id))
    }).await)
}

/// `PUT …/{id}/package/{part}?sha256=`: um pedaço do pacote compactado, conferido e guardado; repetido, troca o anterior.
pub async fn package_part(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, UrlPath((id, part)): UrlPath<(String, u32)>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    let (request, expected) = match one_part(request) { Ok(part) => part, Err(response) => return response };
    if u64::from(part) >= MAX_WHOLE_BYTES / PART_BYTES {
        return reply(Err(OpenError::new(413, "machine_move_package_too_big", "o pacote passa do que esta máquina recebe")));
    }
    let home = home_of(&st);
    let (h, i) = (home.clone(), id.clone());
    // O registro lido primeiro: só um id que existe vira pasta.
    let checked = blocking(move || { closed_cache(&h)?; receiving(&load(&h, &i)?.ok_or_else(|| unknown(&i))?, None) }).await;
    if let Err(error) = checked { return reply(Err(error)); }
    let dir = parts_dir(&home, &id);
    let arriving = dir.join(format!("{part:05}.{}.part", hangar_core::ids::random_hex(8)));
    if let Err(response) = receive_checked(request, &dir, &arriving, &expected).await { return response; }
    reply(blocking(move || {
        let result = change(&home, &id, |record| {
            receiving(record, None)?;
            std::fs::rename(&arriving, archive::part_path(&dir, part)).map_err(|_| OpenError::new(500, "machine_move_package_io", "não consegui gravar o pacote"))?;
            // Cada parte renova a reserva: em rede lenta o envio passa do prazo dela.
            record.record.phase_at = now();
            Ok(view(record))
        });
        let _ = std::fs::remove_file(&arriving);
        result?.map(|body| (StatusCode::OK, body)).ok_or_else(|| unknown(&id))
    }).await)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SealBody { sha256: String, bytes: u64, parts: u32 }

/// `POST …/{id}/package`: todas as partes chegaram.
pub async fn seal(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, UrlPath(id): UrlPath<String>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    let parsed = to_bytes(request.into_body(), 4096).await.ok().and_then(|raw| serde_json::from_slice::<SealBody>(&raw).ok());
    let Some((body, sha256)) = parsed.and_then(|body| sha_of(&body.sha256).map(|sha256| (body, sha256))) else {
        return json_response(StatusCode::UNPROCESSABLE_ENTITY, detail_body("erro_corpo_invalido", "fim do pacote inválido", json!({})));
    };
    let home = home_of(&st);
    reply(blocking(move || change(&home, &id, |record| {
        if !receiving(record, Some(&sha256))? { return Ok((StatusCode::OK, view(record))); }
        let dir = parts_dir(&home, &id);
        if !archive::parts_arrived(&dir, body.parts, body.bytes) {
            return Err(OpenError::new(409, "machine_move_package_missing", "faltam partes do pacote"));
        }
        record.package = Some(Received { sha256, bytes: body.bytes, parts: Some(body.parts) });
        if record.record.phase == IncomingPhase::Offered { advance(record, IncomingPhase::Received)?; }
        Ok((StatusCode::OK, view(record)))
    })?.ok_or_else(|| unknown(&id))).await)
}

/// O pedido que traz uma parte: o corpo para em `PART_BYTES`, e o endereço diz o sha256 dele.
pub(crate) fn one_part(request: Request) -> Result<(Request, String), Response> {
    if let Some(response) = crate::http_body_limit::precheck_with_limit(request.headers(), PART_BYTES as usize) { return Err(response); }
    let Some(sha256) = crate::auth::query_param(request.uri().query(), "sha256").as_deref().and_then(sha_of) else {
        return Err(reply(Err(OpenError::new(422, "machine_move_package_hash_missing", "falta o sha256 da parte"))));
    };
    // Sem tamanho declarado, só o corpo diz que passou.
    Ok((request.map(|body| axum::body::Body::new(http_body_util::Limited::new(body, PART_BYTES as usize))), sha256))
}

/// O corpo em `temp`, conferido pelo sha256; a recusa apaga o arquivo.
pub(crate) async fn receive_checked(request: Request, dir: &Path, temp: &Path, expected: &str) -> Result<u64, Response> {
    let refused = match receive(request, dir, temp).await {
        Ok((sha256, bytes)) if sha256 == expected => return Ok(bytes),
        Ok(_) => reply(Err(OpenError::new(422, "machine_move_package_hash_mismatch", "o que chegou não confere com o sha256 enviado"))),
        Err(Some(response)) => response,
        Err(None) => reply(Err(OpenError::new(500, "machine_move_package_io", "não consegui gravar o pacote"))),
    };
    let _ = tokio::fs::remove_file(temp).await;
    Err(refused)
}

/// O corpo para `part`, com o sha256 calculado no caminho. `Err(Some)`: a resposta da recusa (teto).
async fn receive(request: Request, dir: &Path, part: &Path) -> Result<(String, u64), Option<Response>> {
    tokio::fs::create_dir_all(dir).await.map_err(|_| None)?;
    let mut file = tokio::fs::File::create(part).await.map_err(|_| None)?;
    let mut hash = archive::Sha256::new();
    let mut bytes = 0u64;
    let mut stream = request.into_body().into_data_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| crate::http_body_limit::is_limit(&error).then(crate::http_body_limit::rejected))?;
        hash.update(&chunk);
        bytes += chunk.len() as u64;
        file.write_all(&chunk).await.map_err(|_| None)?;
    }
    file.sync_all().await.map_err(|_| None)?;
    Ok((hash.hex(), bytes))
}

/// `POST …/{id}/open`: 202 e a abertura corre em tarefa própria; repetida, devolve o estado.
pub async fn open(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, UrlPath(id): UrlPath<String>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    let (home, i) = (home_of(&st), id.clone());
    let started = blocking(move || change(&home, &i, |record| {
        match record.record.phase {
            IncomingPhase::Offered => Err(OpenError::new(409, "machine_move_package_missing", "o pacote ainda não chegou")),
            IncomingPhase::Received if record.record.expired(now()) => Err(OpenError::new(410, "machine_move_offer_expired", "a oferta venceu")),
            IncomingPhase::Received => { advance(record, IncomingPhase::Opening)?; Ok((StatusCode::ACCEPTED, view(record), true)) }
            IncomingPhase::Opening => Ok((StatusCode::ACCEPTED, view(record), false)),
            _ => Ok((StatusCode::OK, view(record), false)),
        }
    })?.ok_or_else(|| unknown(&i))).await;
    reply(started.map(|(status, body, start)| {
        // Tarefa própria: A que cai no meio não interrompe a abertura nem o desfazer.
        if start { tokio::spawn(run_open(Arc::new(ServerReceiver(st.clone())), id.clone())); }
        (status, body)
    }))
}

/// `POST …/{id}/commit`: A fechou a origem; o desfazer sai.
pub async fn commit(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, UrlPath(id): UrlPath<String>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    let home = home_of(&st);
    reply(blocking(move || {
        let body = change(&home, &id, |record| match record.record.phase {
            IncomingPhase::Committed => Ok(view(record)),
            IncomingPhase::Opened => {
                advance(record, IncomingPhase::Committed)?;
                record.undo = Undo::default();
                Ok(view(record))
            }
            IncomingPhase::Undone => Err(OpenError::new(409, "machine_move_undone", "a mudança foi desfeita aqui")),
            _ => Err(OpenError::new(409, "machine_move_not_opened", "a sessão ainda não abriu aqui")),
        })?.ok_or_else(|| unknown(&id))?;
        // A cópia velha guardada da conversa mora no pacote: só sai depois do commit.
        let _ = std::fs::remove_dir_all(package_dir(&home, &id));
        Ok((StatusCode::OK, body))
    }).await)
}

/// `POST …/{id}/abort`: desfaz antes de abrir; depois de `opened` só se anda para frente.
pub async fn abort(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, UrlPath(id): UrlPath<String>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    // `force`: A voltou sem a confirmação daqui; a abertura incerta solta o nome e deixa tudo como estava.
    let raw = to_bytes(request.into_body(), 4096).await.unwrap_or_default();
    let force = serde_json::from_slice::<Value>(&raw).ok().and_then(|body| body["force"].as_bool()).unwrap_or(false);
    let home = home_of(&st);
    reply(blocking(move || {
        let mut kept = false;
        let body = change(&home, &id, |record| match record.record.phase {
            IncomingPhase::Undone => Ok(view(record)),
            IncomingPhase::Offered | IncomingPhase::Received => { advance(record, IncomingPhase::Undone)?; Ok(view(record)) }
            IncomingPhase::Opening if force && record.uncertain => {
                advance(record, IncomingPhase::Undone)?;
                let left = "a pasta, a conversa e a sessão que pode ter nascido aqui ficaram como estavam".to_owned();
                record.record.error = Some(hangar_machine_move::record::Failure { stage: "opening".into(), code: "machine_move_back_forced".into(), not_undone: vec![left] });
                record.detail = Some("a outra máquina voltou com a sessão sem a confirmação daqui; confira se ficou uma cópia aqui".into());
                record.uncertain = false;
                kept = true;
                Ok(view(record))
            }
            IncomingPhase::Opening => Err(OpenError::new(409, "machine_move_opening", "a sessão está abrindo aqui; consulte o estado")),
            IncomingPhase::Opened | IncomingPhase::Committed => Err(OpenError::new(409, "machine_move_already_opened", "a sessão já abriu aqui")),
        })?.ok_or_else(|| unknown(&id))?;
        // A cópia velha da conversa mora no pacote: com a abertura incerta, ela fica.
        if body["phase"] == "undone" && !kept { let _ = std::fs::remove_dir_all(package_dir(&home, &id)); }
        Ok((StatusCode::OK, body))
    }).await)
}


/// A abertura do crate, com as sessões, a conta e o diário daqui.
struct ServerReceiver(Arc<AppState>);

impl Receiver for ServerReceiver {
    fn home(&self) -> PathBuf { home_of(&self.0) }

    fn name_free(&self, name: &str, id: &str) -> Result<(), OpenError> { name_free(&self.0, name, id) }

    fn clone_repo(&self, origin: &str, dir: &Path) -> Result<String, OpenError> {
        let cloned = hangar_placement::clone::clone_into(origin, dir, CLONE_WAIT);
        if cloned.leftover.is_some() {
            self.0.diag.report("rust.machine_move_clone_leftover", "", "placement_clone_tmp_left", "pasta temporária do clone ficou no disco");
        }
        if cloned.result.is_ok() { hangar_workspace::worktrees::discovery_changed(); }
        cloned.result.map_err(|r| OpenError::new(r.status, r.code, r.msg).with_params(r.params))
    }

    fn resolve(&self, request: &SessionOpenRequest, id: &str) -> Result<Resolved, OpenError> {
        let st = &self.0;
        let facts = crate::session_open::facts::LocalFacts::shared(st.accounts.env.clone(), &st.accounts, tokio::runtime::Handle::current()).moving_in(id);
        crate::session_open::resolve_open(request, &OpenCaller::Owner, &facts)
    }

    fn conversation_root(&self, spec: &SessionSpec) -> Result<PathBuf, OpenError> { conversation_root(&self.0.accounts.env, spec) }

    fn forget_session(&self, name: &str, key: &str) -> Result<(), OpenError> {
        let home = home_of(&self.0);
        crate::session_open::restore::forget(&home, name);
        crate::session_open::remove_record(&home, key).map_err(|_| OpenError::new(500, "machine_move_spec_left", "o spec da sessão ficou"))
    }

    fn new_conversation_id(&self) -> String { crate::session_open::open::uuid4(&hangar_core::ids::random_hex(16)) }

    fn keep_from_guests(&self, name: &str, key: &str, conversation: Option<&str>) -> Result<(), OpenError> {
        let identity = hangar_memory::privacy::Identity { name, life: "", key: Some(key), sid: conversation };
        hangar_memory::privacy::mark_disclosed(&self.0.hangar_dir, identity)
            .map_err(|_| OpenError::new(500, "machine_move_privacy_failed", "a marca de privacidade da conversa não foi gravada"))
    }

    fn open(&self, resolved: Resolved) -> BoxFuture<'_, Result<(String, Option<String>), OpenError>> {
        Box::pin(async move {
            let host = crate::session_open::server::ServerHost::new(self.0.clone()).await;
            crate::session_open::open::open_session(&host, resolved, &OpenCaller::Owner).await.map(|opened| (opened.key, opened.life))
        })
    }

    fn uncertain(&self, error: &OpenError) -> bool { error.code == Some(crate::session_open::open::UNCERTAIN) }

    fn deliver_note<'a>(&'a self, name: &'a str, provider: AgentProvider, key: &'a str, note: String) -> BoxFuture<'a, Result<(), OpenError>> {
        Box::pin(async move {
            let runtime = self.0.state.runtime.get().cloned()
                .ok_or_else(|| OpenError::new(503, "machine_move_runtime_unavailable", "o servidor ainda não abriu as sessões"))?;
            runtime.deliver_machine_move_envelope(name, provider, key, note).await.map(drop)
                .map_err(|e| OpenError::new(500, "machine_move_envelope_failed", format!("a nota da mudança não foi gravada: {}", e.code)))
        })
    }

    fn deliver_text<'a>(&'a self, name: &'a str, text: &'a str) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            // A fila do pacote já contou na máquina de origem.
            crate::session_write::message_source::MessageContext::default()
                .scope(crate::session_write::input::deliver_text(&self.0, name, text)).await.map(drop)
                .map_err(|detail| detail["code"].as_str().unwrap_or("-").to_owned())
        })
    }

    fn life<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Option<Option<String>>> {
        Box::pin(async move {
            match &self.0.share { Some(share) => Some(share.lives.life(name, true).await), None => None }
        })
    }

    fn close_life<'a>(&'a self, name: &'a str, life: &'a str) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(crate::session_write::bridge::close_opened_local(&self.0, name, Some(life)))
    }

    fn close_name<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move { crate::session_write::bridge::close_session(&self.0, name, true, None).await.map(drop).map_err(|error| error.code) })
    }

    fn report(&self, event: &'static str, session: &str, code: &str, reason: &'static str) { self.0.diag.report(event, session, code, reason); }
}

/// A raiz das conversas do agente na conta resolvida.
fn conversation_root(env: &AccountEnvironment, spec: &crate::session_open::SessionSpec) -> Result<PathBuf, OpenError> {
    use crate::session_open::Account;
    Ok(match spec.provider {
        AgentProvider::Claude => spec.account.config_dir().map_or_else(|| env.claude_base.clone(), PathBuf::from),
        AgentProvider::Codex => match &spec.account {
            Account::Codex { account_id } => PathBuf::from(crate::session_open::codex::home(&env.base, account_id)?),
            _ => return Err(OpenError::new(500, "machine_move_no_account", "a abertura não escolheu conta Codex")),
        },
        AgentProvider::Pi | AgentProvider::Omp => {
            let profile = match &spec.account { Account::Omp { profile, .. } => Some(profile.as_str()), _ => None };
            hangar_archive_resume::sessions_root(&env.home, &env.base, spec.provider, profile)
        }
        AgentProvider::Kimi => hangar_archive_resume::kimi_home(&env.home, &env.base),
        AgentProvider::Antigravity => return Err(OpenError::new(409, "machine_move_conversation_not_portable", "a conversa do Antigravity só vai por resumo")),
        AgentProvider::OpenCode => return Err(OpenError::new(409, "machine_move_conversation_not_portable", "a conversa do OpenCode não vai para outra máquina")),
    })
}

/// Subida do servidor, antes do restore: oferta vencida sai, abertura que caiu no meio é desfeita.
pub async fn recover(st: &Arc<AppState>) { hangar_machine_move::incoming::recover(Arc::new(ServerReceiver(st.clone()))).await }

#[cfg(test)]
mod tests {
    use super::*;

    fn record(id: &str, name: &str, phase: IncomingPhase, at: f64) -> Incoming {
        let mut record = IncomingRecord::new(id, name, "casa", at);
        record.phase = phase;
        Incoming { record, plan: Plan { provider: AgentProvider::Claude, surface: Surface::Terminal, engine: None, origin: "o".into(), branch: None,
            repo_root: None, clone_dir: None, cwd: "/x".into() }, package: None, undo: Undo::default(), target: None, detail: None, uncertain: false, folder: None }
    }

    /// A segunda sessão da mesma pasta entra na que a primeira trouxe; outra pasta, outra origem ou outro estado, não.
    #[test]
    fn the_second_session_of_a_folder_joins_the_one_the_first_brought() {
        let here = tempfile::Builder::new().prefix("t6-").tempdir().unwrap();
        let cwd = here.path().to_string_lossy().into_owned();
        let mut first = record("m1", "s", IncomingPhase::Committed, 1.0);
        first.folder = Some(Folder { cwd: cwd.clone(), state: "a".into() });
        let join = |records: &[Incoming], source: &str, state: Option<&str>, folder: &str| joinable(records, source, state, "feat", folder).map_err(|error| error.code);
        let records = [first.clone()];
        assert_eq!(join(&records, "casa", Some("a"), &cwd), Ok(cwd.clone()));
        assert_eq!(join(&records, "casa", None, &cwd), Ok(cwd.clone()), "a pasta de lá ainda não foi medida");
        let refused = Err(Some(git::BRANCH_CHECKED_OUT));
        assert_eq!(join(&records, "casa", Some("b"), &cwd), refused);
        assert_eq!(join(&records, "outra", Some("a"), &cwd), refused);
        assert_eq!(join(&records, "casa", Some("a"), "/outra/pasta"), refused);
        let detached = |state| shared_folder(&records, "casa", Some(state), None, None).ok().flatten();
        assert_eq!((detached("a"), detached("b")), (Some(cwd.clone()), None), "com HEAD solto, só o estado diz que é a mesma");
        assert_eq!(shared_folder(&records, "casa", Some("a"), None, Some("feat")).ok().flatten(), None, "a que ficou sem a branch não a recebe de volta");
        first.record.phase = IncomingPhase::Undone;
        assert_eq!(join(&[first], "casa", Some("a"), &cwd), refused, "a desfeita não deixou pasta");
    }

    /// A abertura comum consulta os registros que chegam: a reserva viva ocupa o nome, menos para a própria mudança.
    #[test]
    fn an_incoming_move_reserves_the_name_for_the_open() {
        let home = tempfile::Builder::new().prefix("t6-").tempdir().unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let env = AccountEnvironment::from_map([("HOME".to_owned(), home.path().to_string_lossy().into_owned())].into());
        let facts = || crate::session_open::facts::LocalFacts::new(env.clone(), runtime.handle().clone())
            .with_terminal(crate::list::mux::Mux::with_program(home.path().join("sem-tmux"), std::time::Duration::from_secs(2)),
                std::sync::Arc::new(crate::list::procs::SystemProcs::default()));
        use crate::session_open::OpenFacts;
        assert!(!facts().name_in_use("s").unwrap());
        store(home.path()).save("m1", &record("m1", "s", IncomingPhase::Offered, now())).unwrap();
        assert!(facts().name_in_use("s").unwrap(), "a oferta viva reserva");
        assert!(!facts().moving_in("m1").name_in_use("s").unwrap(), "a própria mudança abre");
        store(home.path()).save("m1", &record("m1", "s", IncomingPhase::Offered, 1.0)).unwrap();
        assert!(!facts().name_in_use("s").unwrap(), "a oferta vencida não reserva");
        store(home.path()).save("m1", &record("m1", "s", IncomingPhase::Opening, 1.0)).unwrap();
        assert!(facts().name_in_use("s").unwrap(), "a abertura em curso reserva sem prazo");
        store(home.path()).save("m1", &record("m1", "s", IncomingPhase::Undone, now())).unwrap();
        assert!(!facts().name_in_use("s").unwrap());
    }
}
