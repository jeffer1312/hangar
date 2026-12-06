//! Lado que recebe a sessão (B): oferta que reserva o nome, pacote lido em fluxo para o disco, abertura em
//! tarefa própria que desfaz na ordem inversa, estado, `commit`, `abort` e recuperação na subida.
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError};

use axum::body::to_bytes;
use axum::extract::{ConnectInfo, Path as UrlPath, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use futures_util::StreamExt;
use hangar_archive_resume::portable;
use hangar_machine_move::git::{self, Imported};
use hangar_machine_move::manifest::{Conversation, Manifest, Provider, Surface};
use hangar_machine_move::record::{Failure, IncomingPhase, IncomingRecord, RecordError, Store};
use hangar_machine_move::archive;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;

use crate::accounts::environment::AccountEnvironment;
use crate::routes::{AppState, owner_gate};
use crate::session_open::{AgentProvider, OpenCaller, OpenError, SessionOpenRequest};
use crate::session_write::{detail_body, json_response};

/// Cabeçalho com o sha256 que A calculou do pacote.
pub const SHA_HEADER: &str = "x-hangar-sha256";
/// Registro concluído ou desfeito fica este tempo para a consulta de A e o diário.
const KEEP_SECS: f64 = 7.0 * 24.0 * 3600.0;
const CLONE_WAIT: std::time::Duration = std::time::Duration::from_secs(600);

/// Toda leitura e gravação de registro de B passa por aqui: a abertura e as rotas mudam o mesmo arquivo.
static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// O que a oferta decidiu e a abertura usa.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub provider: Provider,
    pub surface: Surface,
    pub engine: Option<String>,
    pub origin: String,
    pub branch: Option<String>,
    /// O repositório que já está aqui; `None` = clonar em `clone_dir`.
    pub repo_root: Option<String>,
    pub clone_dir: Option<String>,
    pub cwd: String,
}

/// A sessão posta pela abertura: o spec (`key`) e, depois do lançador, a vida.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Launch {
    pub key: String,
    pub launched: bool,
    pub life: Option<String>,
}

/// O desfazer, gravado antes de cada efeito.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Undo {
    pub git: Option<Imported>,
    pub conversation: Option<portable::Undo>,
    pub session: Option<Launch>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Received {
    pub sha256: String,
    pub bytes: u64,
}

/// O registro de B: o comum do crate e o que só o servidor sabe.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Incoming {
    // Aninhado, sem `flatten`: com o `arbitrary_precision` do serde_json o número achatado não volta a f64.
    pub record: IncomingRecord,
    pub plan: Plan,
    #[serde(default)]
    pub package: Option<Received>,
    #[serde(default)]
    pub undo: Undo,
    #[serde(default)]
    pub target: Option<Value>,
    /// A mensagem da falha, junto da etapa e do código.
    #[serde(default)]
    pub detail: Option<String>,
    /// A abertura falhou sem saber se a sessão nasceu: fica em `opening`, nunca vira desfeita sozinha.
    #[serde(default)]
    pub uncertain: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OfferBody {
    id: String,
    session: String,
    source: String,
    provider: Provider,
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

fn refuse(status: u16, code: &'static str, msg: impl Into<String>) -> OpenError { OpenError::new(status, code, msg) }

fn reply(result: Result<(StatusCode, Value), OpenError>) -> Response {
    match result {
        Ok((status, body)) => json_response(status, body),
        Err(error) => json_response(StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), error.body()),
    }
}

fn record_error(error: RecordError) -> OpenError {
    let status = if matches!(error, RecordError::BadId) { 422 } else { 500 };
    refuse(status, error.code(), error.to_string())
}

fn unknown(id: &str) -> OpenError { refuse(404, "machine_move_unknown", format!("mudança {id} desconhecida aqui")) }

fn now() -> f64 { crate::accounts::quotas::now() }

fn home_of(st: &AppState) -> PathBuf { st.accounts.env.home.clone() }

fn store(home: &Path) -> Store { Store::incoming(&super::records_dir(home)) }

fn package_dir(home: &Path, id: &str) -> PathBuf { super::cache_dir(home).join(id) }

fn lock() -> std::sync::MutexGuard<'static, ()> { LOCK.lock().unwrap_or_else(PoisonError::into_inner) }

fn load(home: &Path, id: &str) -> Result<Option<Incoming>, OpenError> {
    let _guard = lock();
    store(home).load(id).map_err(record_error)
}

/// Lê, muda e grava sob a trava; a mudança que recusa não grava. `None` = o registro não existe.
fn change<T>(home: &Path, id: &str, f: impl FnOnce(&mut Incoming) -> Result<T, OpenError>) -> Result<Option<T>, OpenError> {
    let _guard = lock();
    let store = store(home);
    let Some(mut record) = store.load::<Incoming>(id).map_err(record_error)? else { return Ok(None) };
    let out = f(&mut record)?;
    store.save(id, &record).map_err(record_error)?;
    Ok(Some(out))
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, OpenError> + Send + 'static) -> Result<T, OpenError> {
    tokio::task::spawn_blocking(f).await.unwrap_or_else(|_| Err(refuse(500, "machine_move_task_failed", "o trabalho em disco não terminou")))
}

fn advance(record: &mut Incoming, next: IncomingPhase) -> Result<(), OpenError> {
    record.record.advance(next, now()).map_err(record_error)
}

/// O que A lê: fase, plano, erro com etapa e o que não voltou, e a sessão aberta.
fn view(record: &Incoming) -> Value {
    let expires = matches!(record.record.phase, IncomingPhase::Offered | IncomingPhase::Received)
        .then(|| record.record.phase_at + hangar_machine_move::record::OFFER_TTL_SECS);
    json!({
        "id": record.record.id, "session": record.record.session, "source": record.record.source,
        "phase": record.record.phase, "phase_at": record.record.phase_at, "expires_at": expires,
        "cwd": record.plan.cwd, "repo": repo_view(&record.plan),
        "error": record.record.error, "detail": record.detail, "target": record.target, "uncertain": record.uncertain,
    })
}

fn repo_view(plan: &Plan) -> Value {
    match &plan.repo_root {
        Some(root) => json!({"root": root}),
        None => json!({"clone_dir": plan.clone_dir}),
    }
}

/// O nome está reservado por uma mudança que chega: oferta ou pacote dentro do prazo, ou abertura em curso.
/// `except`: a mudança que abre agora não esbarra na própria reserva.
pub(crate) fn reserves(home: &Path, name: &str, except: Option<&str>) -> bool {
    let records = match store(home).list::<Incoming>() {
        Ok(records) => records,
        Err(error) => {
            // A abertura de B confere o nome de novo antes de qualquer efeito: travar toda abertura daqui não ajuda.
            tracing::warn!(kind = error.code(), "registros de mudança que chega ilegíveis");
            return false;
        }
    };
    let at = now();
    records.into_iter().filter_map(|record| record.inspect_err(|error| tracing::warn!(kind = error.code(), "registro de mudança que chega ilegível")).ok())
        .any(|r| r.record.session == name && Some(r.record.id.as_str()) != except && match r.record.phase {
            IncomingPhase::Offered | IncomingPhase::Received => !r.record.expired(at),
            IncomingPhase::Opening => true,
            _ => false,
        })
}

/// Tira as ofertas vencidas e os registros antigos já fechados, com o pacote deles.
fn sweep(home: &Path) {
    let _guard = lock();
    let store = store(home);
    let at = now();
    for record in store.list::<Incoming>().unwrap_or_default().into_iter().flatten() {
        let old = matches!(record.record.phase, IncomingPhase::Committed | IncomingPhase::Undone) && at - record.record.phase_at >= KEEP_SECS;
        if record.record.expired(at) || old {
            let id = record.record.id;
            let _ = std::fs::remove_dir_all(package_dir(home, &id));
            if let Err(error) = store.remove(&id) { tracing::warn!(kind = error.code(), "registro de mudança vencido não saiu"); }
        }
    }
}

fn program(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "claude", Provider::Codex => "codex", Provider::Pi => "pi",
        Provider::Omp => "omp", Provider::Kimi => "kimi", Provider::Antigravity => "agy",
    }
}

fn agent(provider: Provider) -> AgentProvider {
    match provider {
        Provider::Claude => AgentProvider::Claude, Provider::Codex => AgentProvider::Codex, Provider::Pi => AgentProvider::Pi,
        Provider::Omp => AgentProvider::Omp, Provider::Kimi => AgentProvider::Kimi, Provider::Antigravity => AgentProvider::Antigravity,
    }
}

/// O mesmo repositório: o id do projeto quando o endereço o dá; senão o endereço igual (remoto local).
fn same_origin(a: &str, b: &str) -> bool {
    use hangar_core::project::ProjectId;
    match (ProjectId::from_origin(a), ProjectId::from_origin(b)) {
        (Some(x), Some(y)) => x == y,
        _ => {
            let bare = |s: &str| s.trim().trim_end_matches('/').trim_end_matches(".git").trim_end_matches('/').to_owned();
            bare(a) == bare(b)
        }
    }
}

/// O nome da pasta que o clone dá ao repositório.
fn repo_folder(origin: &str) -> Option<String> {
    let last = origin.trim().trim_end_matches('/').rsplit(['/', ':', '\\']).next()?;
    Some(last.strip_suffix(".git").unwrap_or(last).to_owned()).filter(|n| !n.is_empty() && n != "." && n != "..")
}

/// O repositório daqui com o mesmo `origin`, ou a pasta onde clonar.
fn find_repo(st: &AppState, origin: &str) -> Result<(Option<String>, Option<String>), OpenError> {
    let unreadable = |_| refuse(500, "machine_move_scan_unavailable", "não consegui ler as pastas varridas desta máquina");
    let roots = crate::worktree_context::roots(st).map_err(unreadable)?;
    let repos = hangar_workspace::worktrees::discover_repositories(&roots).repos;
    let found = repos.iter().find(|root| hangar_workspace::worktrees::origin_url(root).is_some_and(|url| same_origin(&url, origin)));
    if let Some(root) = found { return Ok((Some(root.clone()), None)); }
    let configured = hangar_placement::store::load(&st.accounts.env.home).ok()
        .and_then(|config| config.clone_dirs.get(&st.current_server_id()).cloned());
    // ponytail: sem pasta de clone escolhida, a pasta-mãe do primeiro repositório achado, senão a primeira raiz.
    let fallback = repos.first().and_then(|root| Path::new(root).parent()).map(|p| p.to_string_lossy().into_owned())
        .or_else(|| roots.first().cloned());
    let dir = configured.or(fallback).ok_or_else(|| refuse(409, "machine_move_repo_unavailable", "esta máquina não tem o repositório nem pasta onde cloná-lo"))?;
    Ok((None, Some(crate::worktree_context::expanded(&dir, &st.accounts.env).to_string_lossy().into_owned())))
}

/// A pasta da branch aqui, se ela já está aberta numa worktree do repositório.
fn branch_open_at(root: &Path, branch: &str) -> Option<String> {
    let out = hangar_workspace::process::run(root, &["worktree", "list", "--porcelain", "-z"], std::time::Duration::from_secs(30)).ok()?;
    let wanted = format!("branch refs/heads/{branch}");
    let mut folder = None;
    for field in out.stdout.split('\0') {
        if let Some(path) = field.strip_prefix("worktree ") { folder = Some(path.to_owned()); }
        else if field == wanted { return folder; }
    }
    None
}

/// A pasta nova da sessão: `<worktrees>/<repositório>/<branch>`, a primeira livre.
fn planned_cwd(home: &Path, repo: &str, stem: &str) -> Result<PathBuf, OpenError> {
    let location = hangar_workspace::worktree_settings::WorktreeSettings::load_at(&home.join(".hangar/worktree-settings.json"))
        .and_then(|settings| settings.location_path(home))
        .map_err(|_| refuse(500, "machine_move_worktree_location", "a pasta das worktrees desta máquina está ilegível"))?;
    let base = location.join(repo);
    (1..100).map(|n| if n == 1 { base.join(stem) } else { base.join(format!("{stem}-{n}")) }).find(|path| !path.exists())
        .ok_or_else(|| refuse(409, "machine_move_worktree_location", "não achei pasta livre para a worktree"))
}

fn stem(branch: Option<&str>, session: &str) -> String {
    let stem = crate::list::discover_other::sanitize_session_name(branch.unwrap_or(session));
    if stem.is_empty() { "worktree".into() } else { stem }
}

/// O nome está livre aqui: nenhuma sessão, abertura em curso nem outra mudança que chega com ele.
fn name_free(st: &AppState, name: &str, id: &str) -> Result<(), OpenError> {
    let facts = crate::session_open::facts::LocalFacts::shared(st.accounts.env.clone(), &st.accounts, tokio::runtime::Handle::current()).moving_in(id);
    let taken = crate::session_open::OpenFacts::name_in_use(&facts, name)? || crate::session_open::open::NameClaim::opening(name);
    if taken { return Err(refuse(409, "machine_move_name_taken", format!("já existe uma sessão {name} nesta máquina"))); }
    Ok(())
}

/// Tudo que recusa a oferta, sem efeito: nome, agente, motor, conta, repositório e pasta.
fn plan_offer(st: &AppState, body: &OfferBody) -> Result<Plan, OpenError> {
    let env = &st.accounts.env;
    if crate::list::discover_other::sanitize_session_name(&body.session) != body.session || body.session.is_empty() {
        return Err(refuse(422, "machine_move_invalid_name", "nome de sessão inválido"));
    }
    if body.bytes > git::MAX_PACKAGE_BYTES {
        return Err(refuse(413, "machine_move_package_too_big", "o pacote passa de 100 MiB"));
    }
    name_free(st, &body.session, &body.id)?;
    if crate::cli_probe::resolve_program(program(body.provider), env).is_none() {
        return Err(refuse(409, "machine_move_provider_missing", format!("{} não está instalado nesta máquina", program(body.provider))));
    }
    if let Some(engine) = &body.engine {
        let names = crate::session_open::facts::engine_names(env).map_err(|_| refuse(503, "machine_move_engine_unreadable", "os motores desta máquina estão ilegíveis"))?;
        if !names.contains(engine) { return Err(refuse(409, "machine_move_engine_missing", format!("o motor {engine} não existe nesta máquina"))); }
    }
    if body.provider == Provider::Codex && st.accounts.snapshot(crate::accounts::Provider::Codex).map_or(true, |accounts| accounts.is_empty()) {
        return Err(refuse(409, "machine_move_no_account", "nenhuma conta Codex nesta máquina"));
    }
    let (repo_root, clone_dir) = find_repo(st, &body.origin)?;
    if let (Some(root), Some(branch)) = (&repo_root, &body.branch) && let Some(folder) = branch_open_at(Path::new(root), branch) {
        return Err(refuse(409, git::BRANCH_CHECKED_OUT, format!("a branch {branch} já está aberta em {folder}")).with_params(json!({"path": folder})));
    }
    let folder = match &repo_root {
        Some(root) => Path::new(root).file_name().map(|n| n.to_string_lossy().into_owned()),
        None => repo_folder(&body.origin),
    }.ok_or_else(|| refuse(422, "machine_move_invalid_origin", "origin sem nome de repositório"))?;
    let cwd = planned_cwd(&env.home, &folder, &stem(body.branch.as_deref(), &body.session))?;
    Ok(Plan { provider: body.provider, surface: body.surface, engine: body.engine.clone(), origin: body.origin.clone(),
        branch: body.branch.clone(), repo_root, clone_dir, cwd: cwd.to_string_lossy().into_owned() })
}

/// `POST /api/machine-moves/incoming`: a oferta de A. Com `dry_run` só responde; sem ele grava a reserva.
pub async fn offer(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    let parsed = to_bytes(request.into_body(), 64 * 1024).await.ok().and_then(|raw| serde_json::from_slice::<OfferBody>(&raw).ok());
    let Some(body) = parsed else {
        return json_response(StatusCode::UNPROCESSABLE_ENTITY, detail_body("erro_corpo_invalido", "oferta de mudança inválida", json!({})));
    };
    reply(blocking(move || make_offer(&st, body)).await)
}

fn make_offer(st: &AppState, body: OfferBody) -> Result<(StatusCode, Value), OpenError> {
    let home = home_of(st);
    store(&home).path(&body.id).map_err(record_error)?;
    sweep(&home);
    if !body.dry_run && let Some(existing) = load(&home, &body.id)? {
        if existing.record.session != body.session { return Err(refuse(409, "machine_move_id_conflict", "este id já é de outra mudança")); }
        // A repetida renova a reserva: o prazo conta do último contato de A, que pode esperar o turno por horas.
        let renewed = change(&home, &body.id, |record| {
            if matches!(record.record.phase, IncomingPhase::Offered | IncomingPhase::Received) { record.record.phase_at = now(); }
            Ok(view(record))
        })?;
        return Ok((StatusCode::OK, renewed.unwrap_or_else(|| view(&existing))));
    }
    let plan = plan_offer(st, &body)?;
    let record = Incoming { record: IncomingRecord::new(&body.id, &body.session, &body.source, now()), plan, package: None,
        undo: Undo::default(), target: None, detail: None, uncertain: false };
    if body.dry_run {
        let mut out = view(&record);
        out["phase"] = Value::Null;
        return Ok((StatusCode::OK, out));
    }
    let _guard = lock();
    // Duas ofertas do mesmo nome ao mesmo tempo: a segunda vê a primeira já gravada.
    if reserves(&home, &body.session, None) { return Err(refuse(409, "machine_move_name_taken", format!("o nome {} já está reservado", body.session))); }
    store(&home).save(&body.id, &record).map_err(record_error)?;
    Ok((StatusCode::OK, view(&record)))
}

/// `GET /api/machine-moves/incoming/{id}`.
pub async fn state(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, UrlPath(id): UrlPath<String>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    let home = home_of(&st);
    reply(blocking(move || load(&home, &id)?.map(|record| (StatusCode::OK, view(&record))).ok_or_else(|| unknown(&id))).await)
}

fn sha_header(request: &Request) -> Option<String> {
    let value = request.headers().get(SHA_HEADER)?.to_str().ok()?.trim().to_ascii_lowercase();
    (value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())).then_some(value)
}

/// `PUT /api/machine-moves/incoming/{id}/package`: corpo cru lido em fluxo para o disco, conferido pelo sha256.
pub async fn package(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, UrlPath(id): UrlPath<String>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    if let Some(response) = crate::http_body_limit::precheck(request.headers()) { return response; }
    let Some(expected) = sha_header(&request) else {
        return reply(Err(refuse(422, "machine_move_package_hash_missing", format!("falta o cabeçalho {SHA_HEADER}"))));
    };
    let home = home_of(&st);
    let (h, i) = (home.clone(), id.clone());
    let current = match blocking(move || load(&h, &i)?.ok_or_else(|| unknown(&i))).await {
        Ok(record) => record,
        Err(error) => return reply(Err(error)),
    };
    if current.record.expired(now()) { return reply(Err(refuse(410, "machine_move_offer_expired", "a oferta venceu"))); }
    let same = current.package.as_ref().is_some_and(|p| p.sha256 == expected);
    if !matches!(current.record.phase, IncomingPhase::Offered | IncomingPhase::Received) {
        return reply(if same { Ok((StatusCode::OK, view(&current))) } else {
            Err(refuse(409, "machine_move_package_late", "a mudança já passou do pacote"))
        });
    }
    let dir = package_dir(&home, &id);
    let part = dir.join(format!("package.{}.part", crate::mods::state::random_hex(8)));
    let written = receive(request, &dir, &part).await;
    let (sha256, bytes) = match written {
        Ok(done) => done,
        Err(Some(response)) => { let _ = tokio::fs::remove_file(&part).await; return response; }
        Err(None) => {
            let _ = tokio::fs::remove_file(&part).await;
            return reply(Err(refuse(500, "machine_move_package_io", "não consegui gravar o pacote")));
        }
    };
    if sha256 != expected {
        let _ = tokio::fs::remove_file(&part).await;
        return reply(Err(refuse(422, "machine_move_package_hash_mismatch", "o pacote não confere com o sha256 enviado")));
    }
    reply(blocking(move || {
        let tar = dir.join("package.tar");
        let result = change(&home, &id, |record| {
            if record.package.as_ref().is_some_and(|p| p.sha256 == sha256) && tar.exists() { return Ok(view(record)); }
            if !matches!(record.record.phase, IncomingPhase::Offered | IncomingPhase::Received) {
                return Err(refuse(409, "machine_move_package_late", "a mudança já passou do pacote"));
            }
            std::fs::rename(&part, &tar).map_err(|_| refuse(500, "machine_move_package_io", "não consegui gravar o pacote"))?;
            record.package = Some(Received { sha256, bytes });
            if record.record.phase == IncomingPhase::Offered { advance(record, IncomingPhase::Received)?; }
            Ok(view(record))
        });
        let _ = std::fs::remove_file(&part);
        result?.map(|body| (StatusCode::OK, body)).ok_or_else(|| unknown(&id))
    }).await)
}

/// O corpo para `part`, com o sha256 calculado no caminho. `Err(Some)`: a resposta da recusa (teto).
async fn receive(request: Request, dir: &Path, part: &Path) -> Result<(String, u64), Option<Response>> {
    tokio::fs::create_dir_all(dir).await.map_err(|_| None)?;
    let mut file = tokio::fs::File::create(part).await.map_err(|_| None)?;
    let mut context = ring::digest::Context::new(&ring::digest::SHA256);
    let mut bytes = 0u64;
    let mut stream = request.into_body().into_data_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| crate::http_body_limit::is_limit(&error).then(crate::http_body_limit::rejected))?;
        context.update(&chunk);
        bytes += chunk.len() as u64;
        file.write_all(&chunk).await.map_err(|_| None)?;
    }
    file.sync_all().await.map_err(|_| None)?;
    Ok((context.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect(), bytes))
}

/// `POST …/{id}/open`: 202 e a abertura corre em tarefa própria; repetida, devolve o estado.
pub async fn open(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, UrlPath(id): UrlPath<String>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    let (home, i) = (home_of(&st), id.clone());
    let started = blocking(move || change(&home, &i, |record| {
        match record.record.phase {
            IncomingPhase::Offered => Err(refuse(409, "machine_move_package_missing", "o pacote ainda não chegou")),
            IncomingPhase::Received if record.record.expired(now()) => Err(refuse(410, "machine_move_offer_expired", "a oferta venceu")),
            IncomingPhase::Received => { advance(record, IncomingPhase::Opening)?; Ok((StatusCode::ACCEPTED, view(record), true)) }
            IncomingPhase::Opening => Ok((StatusCode::ACCEPTED, view(record), false)),
            _ => Ok((StatusCode::OK, view(record), false)),
        }
    })?.ok_or_else(|| unknown(&i))).await;
    reply(started.map(|(status, body, start)| {
        // Tarefa própria: A que cai no meio não interrompe a abertura nem o desfazer.
        if start { tokio::spawn(run_open(st.clone(), id.clone())); }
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
            IncomingPhase::Undone => Err(refuse(409, "machine_move_undone", "a mudança foi desfeita aqui")),
            _ => Err(refuse(409, "machine_move_not_opened", "a sessão ainda não abriu aqui")),
        })?.ok_or_else(|| unknown(&id))?;
        // A cópia velha guardada da conversa mora no pacote: só sai depois do commit.
        let _ = std::fs::remove_dir_all(package_dir(&home, &id));
        Ok((StatusCode::OK, body))
    }).await)
}

/// `POST …/{id}/abort`: desfaz antes de abrir; depois de `opened` só se anda para frente.
pub async fn abort(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, UrlPath(id): UrlPath<String>, request: Request) -> Response {
    if let Err(response) = owner_gate(&st, peer, &request).await { return response; }
    let home = home_of(&st);
    reply(blocking(move || {
        let body = change(&home, &id, |record| match record.record.phase {
            IncomingPhase::Undone => Ok(view(record)),
            IncomingPhase::Offered | IncomingPhase::Received => { advance(record, IncomingPhase::Undone)?; Ok(view(record)) }
            IncomingPhase::Opening => Err(refuse(409, "machine_move_opening", "a sessão está abrindo aqui; consulte o estado")),
            IncomingPhase::Opened | IncomingPhase::Committed => Err(refuse(409, "machine_move_already_opened", "a sessão já abriu aqui")),
        })?.ok_or_else(|| unknown(&id))?;
        if body["phase"] == "undone" { let _ = std::fs::remove_dir_all(package_dir(&home, &id)); }
        Ok((StatusCode::OK, body))
    }).await)
}

/// Falha da abertura: a etapa e a recusa.
struct Failed { stage: &'static str, error: OpenError }

fn at(stage: &'static str) -> impl FnOnce(OpenError) -> Failed { move |error| Failed { stage, error } }

/// Grava no registro, sob a trava; o registro que sumiu é erro da etapa.
fn note(home: &Path, id: &str, f: impl FnOnce(&mut Incoming)) -> Result<(), OpenError> {
    change(home, id, |record| { f(record); Ok(()) })?.ok_or_else(|| unknown(id))
}

async fn run_open(st: Arc<AppState>, id: String) {
    let home = home_of(&st);
    let result = open_steps(&st, &home, &id).await;
    let (h, i) = (home.clone(), id.clone());
    let finished = match result {
        Ok(target) => blocking(move || note(&h, &i, |record| {
            if advance(record, IncomingPhase::Opened).is_ok() { record.target = Some(target); }
        })).await,
        Err(Failed { stage, error }) => {
            let uncertain = error.code == Some(crate::session_open::open::UNCERTAIN);
            let not_undone = undo_all(&st, &home, &id, uncertain, false).await;
            let code = error.code.unwrap_or("machine_move_failed");
            let session = load(&home, &id).ok().flatten().map(|r| r.record.session).unwrap_or_default();
            st.diag.report("rust.machine_move_incoming_failed", &session, code, "mudança que chega desfeita");
            blocking(move || note(&h, &i, |record| failed(record, Failure { stage: stage.into(), code: code.into(), not_undone }, error.msg, uncertain))).await
        }
    };
    if let Err(error) = finished { tracing::error!(kind = error.code.unwrap_or("-"), "o fim da mudança que chega não foi gravado"); }
}

/// Extrai o pacote e lê o manifesto, conferindo que é desta mudança e que a conversa veio inteira.
fn unpack(home: &Path, record: &Incoming) -> Result<(PathBuf, Manifest), OpenError> {
    let id = &record.record.id;
    let dir = package_dir(home, id);
    let unpacked = dir.join("unpacked");
    // Sobra de uma tentativa que caiu: a extração exige pasta nova.
    let _ = std::fs::remove_dir_all(&unpacked);
    archive::unpack(&dir.join("package.tar"), &unpacked).map_err(|e| refuse(422, e.code(), e.to_string()))?;
    let raw = std::fs::read(unpacked.join(super::PACKAGE_MANIFEST)).map_err(|_| refuse(422, "machine_move_manifest_invalid", "o pacote não traz o manifesto"))?;
    let manifest = Manifest::parse(&raw).map_err(|e| refuse(422, e.code(), e.to_string()))?;
    if manifest.id != *id || manifest.session.name != record.record.session || manifest.session.provider != record.plan.provider {
        return Err(refuse(422, "machine_move_manifest_mismatch", "o pacote é de outra mudança"));
    }
    if let Conversation::Native { files, .. } = &manifest.conversation {
        for file in files {
            let ok = file.path.starts_with(&format!("{}/", super::PACKAGE_CONVERSATION))
                && archive::sha256_file(&unpacked.join(&file.path)).is_ok_and(|sha| sha == file.sha256);
            if !ok { return Err(refuse(422, "machine_move_conversation_corrupt", format!("{} não confere com o manifesto", file.path))); }
        }
    }
    Ok((unpacked, manifest))
}

/// A raiz das conversas do agente na conta resolvida.
fn conversation_root(env: &AccountEnvironment, spec: &crate::session_open::SessionSpec) -> Result<PathBuf, OpenError> {
    use crate::session_open::Account;
    Ok(match spec.provider {
        AgentProvider::Claude => spec.account.config_dir().map_or_else(|| env.claude_base.clone(), PathBuf::from),
        AgentProvider::Codex => match &spec.account {
            Account::Codex { account_id } => PathBuf::from(crate::session_open::codex::home(&env.base, account_id)?),
            _ => return Err(refuse(500, "machine_move_no_account", "a abertura não escolheu conta Codex")),
        },
        AgentProvider::Pi => env.base.get("PI_CODING_AGENT_SESSION_DIR").filter(|v| !v.is_empty()).map(PathBuf::from)
            .unwrap_or_else(|| env.home.join(".pi").join("agent").join("sessions")),
        AgentProvider::Omp => {
            let profile = match &spec.account { Account::Omp { profile, .. } => Some(profile.as_str()), _ => None };
            hangar_archive_resume::omp_agent_dir(&env.home, &env.base, profile).join("sessions")
        }
        AgentProvider::Kimi => hangar_archive_resume::kimi_home(&env.home, &env.base),
        AgentProvider::Antigravity => return Err(refuse(409, "machine_move_conversation_not_portable", "a conversa do Antigravity só vai por resumo")),
    })
}

async fn open_steps(st: &Arc<AppState>, home: &Path, id: &str) -> Result<Value, Failed> {
    let (h, i) = (home.to_owned(), id.to_owned());
    let record = blocking(move || load(&h, &i)?.ok_or_else(|| unknown(&i))).await.map_err(at("package"))?;
    let name = record.record.session.clone();

    let (h, r) = (home.to_owned(), record.clone());
    let (unpacked, manifest) = blocking(move || unpack(&h, &r)).await.map_err(at("package"))?;

    let root = match record.plan.repo_root.clone() {
        Some(root) => root,
        None => {
            let (origin, dir, diag) = (record.plan.origin.clone(), record.plan.clone_dir.clone().unwrap_or_default(), st.diag.clone());
            let root = blocking(move || {
                let cloned = hangar_placement::clone::clone_into(&origin, Path::new(&dir), CLONE_WAIT);
                if cloned.leftover.is_some() {
                    diag.report("rust.machine_move_clone_leftover", "", "placement_clone_tmp_left", "pasta temporária do clone ficou no disco");
                }
                cloned.result.map_err(|r| OpenError::new(r.status, r.code, r.msg).with_params(r.params))
            }).await.map_err(at("clone"))?;
            let (h, i, saved) = (home.to_owned(), id.to_owned(), root.clone());
            blocking(move || note(&h, &i, |record| record.plan.repo_root = Some(saved))).await.map_err(at("clone"))?;
            root
        }
    };

    let (st2, n, i) = (st.clone(), name.clone(), id.to_owned());
    blocking(move || name_free(&st2, &n, &i)).await.map_err(at("name"))?;

    // A pasta planejada pode ter sido ocupada desde a oferta: a primeira livre ao lado.
    let mut cwd = PathBuf::from(&record.plan.cwd);
    if cwd.exists() {
        let folder = cwd.parent().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let (h, s) = (home.to_owned(), stem(record.plan.branch.as_deref(), &name));
        cwd = blocking(move || planned_cwd(&h, &folder, &s)).await.map_err(at("git"))?;
    }
    let (h, i, git_manifest, bundle, dest, repo) = (home.to_owned(), id.to_owned(), manifest.git.clone(),
        unpacked.join(super::PACKAGE_BUNDLE), cwd.clone(), PathBuf::from(&root));
    blocking(move || {
        // O desfazer vai ao disco antes de cada efeito do import.
        let mut save = |done: &Imported| note(&h, &i, |record| record.undo.git = Some(done.clone()))
            .map_err(|e| git::GitError::new(git::FAILED, e.msg));
        git::import(&repo, &bundle, &git_manifest, &dest, &mut save).map(drop)
            .map_err(|e| OpenError::new(409, e.code, e.detail).with_params(json!({"nao_desfeito": e.not_undone})))
    }).await.map_err(at("git"))?;

    let native = matches!(manifest.conversation, Conversation::Native { .. });
    let cwd_text = cwd.to_string_lossy().into_owned();
    let request = SessionOpenRequest {
        name: Some(name.clone()), cwd: cwd_text.clone(), provider: Some(agent(record.plan.provider).name().into()),
        engine: manifest.session.engine.clone(), model: manifest.session.model.clone(), effort: manifest.session.effort.clone(),
        permission_mode: manifest.session.permission.clone(), headless: Some(manifest.session.surface == Surface::Headless),
        resume_existing: native, ..Default::default()
    };
    let (st2, i) = (st.clone(), id.to_owned());
    let mut resolved = blocking(move || {
        let facts = crate::session_open::facts::LocalFacts::shared(st2.accounts.env.clone(), &st2.accounts, tokio::runtime::Handle::current()).moving_in(&i);
        crate::session_open::resolve_open(&request, &OpenCaller::Owner, &facts)
    }).await.map_err(at("resolve"))?;
    let key = resolved.spec.key.clone();
    let (h, i, k) = (home.to_owned(), id.to_owned(), key.clone());
    blocking(move || note(&h, &i, |record| record.undo.session = Some(Launch { key: k, launched: false, life: None }))).await.map_err(at("resolve"))?;

    let placed = match &manifest.conversation {
        Conversation::Native { files, .. } => {
            let (env, spec, h, i, cw) = (st.accounts.env.clone(), resolved.spec.clone(), home.to_owned(), id.to_owned(), cwd_text.clone());
            let names: Vec<String> = files.iter().filter_map(|f| f.path.strip_prefix(&format!("{}/", super::PACKAGE_CONVERSATION)).map(str::to_owned)).collect();
            let from = unpacked.join(super::PACKAGE_CONVERSATION);
            let placed = blocking(move || {
                let root = conversation_root(&env, &spec)?;
                let placed = portable::place(spec.provider, &from, &names, &root, &cw)?;
                note(&h, &i, |record| record.undo.conversation = Some(placed.undo.clone()))?;
                Ok(placed)
            }).await.map_err(at("conversation"))?;
            Some(placed)
        }
        Conversation::Summary { .. } => None,
    };
    let (resume, fork) = placed.as_ref().map(|placed| how_to_resume(placed, || {
        crate::session_open::open::uuid4(&crate::mods::state::random_hex(16))
    })).unwrap_or_default();
    // A sessão segue o id novo do fork do Pi; nos outros, o da conversa posta.
    let session_id = fork.as_ref().map(|(_, id)| id.clone()).or_else(|| resume.clone());
    resolved.resume = resume;

    let host = crate::session_open::server::ServerHost::new(st.clone()).await;
    let opening = crate::session_open::open::open_session(&host, resolved, &OpenCaller::Owner);
    let opened = match fork {
        Some(fork) => crate::session_open::open::PI_FORK.scope(fork, opening).await,
        None => opening.await,
    }.map_err(at("open"))?;
    let (h, i, life) = (home.to_owned(), id.to_owned(), opened.life.clone());
    blocking(move || note(&h, &i, |record| if let Some(session) = record.undo.session.as_mut() { session.launched = true; session.life = life; })).await.map_err(at("open"))?;

    // A conversa cita a pasta de antes: a nota diz qual vale agora; no resumo ela leva as mensagens.
    let summary = match &manifest.conversation { Conversation::Summary { text } => Some(text.clone()), Conversation::Native { .. } => None };
    if summary.is_some() || manifest.source.cwd != cwd_text {
        let context = summary.map(|text| hangar_conversation_transfer::ImportedContext {
            items: vec![json!({"role": "user", "content": [{"type": "text", "text": text}]})], selected_uuids: Default::default(),
            source_digest: String::new(), max_output_bytes: 0, source_limitations: Vec::new(), omitted_images: 0,
        });
        let envelope = hangar_conversation_transfer::render_machine_move_note(id, &record.record.source, &manifest.source.cwd, &cwd_text, context.as_ref());
        let runtime = st.state.runtime.get().cloned().ok_or_else(|| Failed { stage: "envelope",
            error: refuse(503, "machine_move_runtime_unavailable", "o servidor ainda não abriu as sessões") })?;
        runtime.deliver_machine_move_envelope(&name, agent(record.plan.provider), &opened.key, envelope).await
            .map_err(|e| Failed { stage: "envelope", error: refuse(500, "machine_move_envelope_failed", format!("a nota da mudança não foi gravada: {}", e.code)) })?;
    }

    // A fila que esperava em A entra aqui na mesma ordem.
    for text in manifest.queue.iter().filter_map(|row| row["text"].as_str()) {
        crate::session_write::input::deliver_text(st, &name, text).await
            .map_err(|detail| Failed { stage: "queue", error: refuse(500, "machine_move_queue_failed",
                format!("uma mensagem da fila não entrou: {}", detail["code"].as_str().unwrap_or("-"))) })?;
    }

    Ok(json!({"session": name, "key": opened.key, "cwd": cwd_text, "conversation": if native { "native" } else { "summary" },
        "session_id": session_id}))
}

/// Retomada pelo id da conversa posta, ou (Pi noutra pasta) o fork dela num id novo: `(resume, (arquivo, id))`.
fn how_to_resume(placed: &portable::Placed, new_id: impl FnOnce() -> String) -> (Option<String>, Option<(String, String)>) {
    if placed.fork { (None, Some((placed.transcript.to_string_lossy().into_owned(), new_id()))) } else { (Some(placed.session_id.clone()), None) }
}

/// Desfaz na ordem inversa e devolve o que não voltou. Com a abertura incerta, nada sai debaixo da sessão.
/// Fecha pelo nome só quem esta mudança comprovadamente subiu: com a vida gravada, ou lançada. Na subida, a
/// abertura que caiu no meio pode ter lançado sem gravar.
fn closes_by_name(session: &Launch, phase: IncomingPhase, recovering: bool) -> bool {
    session.launched || (recovering && phase == IncomingPhase::Opening)
}

/// O fim da abertura que falhou. Incerta (a sessão pode ter nascido), fica em `opening`: A nunca a lê como desfeita.
fn failed(record: &mut Incoming, failure: Failure, detail: String, uncertain: bool) {
    if uncertain {
        record.uncertain = true;
    } else if advance(record, IncomingPhase::Undone).is_err() {
        return;
    }
    record.record.error = Some(failure);
    record.detail = Some(detail);
}

async fn undo_all(st: &Arc<AppState>, home: &Path, id: &str, uncertain: bool, recovering: bool) -> Vec<String> {
    let Ok(Some(record)) = load(home, id) else { return vec![format!("registro {id} ilegível: nada foi desfeito")] };
    let name = record.record.session.clone();
    let mut left = Vec::new();
    if let Some(session) = &record.undo.session {
        if uncertain {
            return vec![format!("a sessão {name} pode ter nascido: a pasta e a conversa ficaram")];
        }
        // Na subida a vida gravada pode faltar: vale a de agora, se houver sessão com o nome.
        let life = match (&session.life, &st.share) {
            (Some(life), _) => Some(life.clone()),
            (None, Some(share)) if closes_by_name(session, record.record.phase, recovering) => share.lives.life(&name, true).await,
            _ => None,
        };
        if let Some(life) = life
            && let Err(error) = crate::session_write::bridge::close_opened_local(st, &name, Some(life.as_str())).await
        {
            return vec![format!("a sessão {name} não fechou ({error}): a pasta e a conversa ficaram")];
        }
        let (h, n, k) = (st.accounts.env.home.clone(), name.clone(), session.key.clone());
        let forgotten = blocking(move || {
            crate::session_open::restore::forget(&h, &n);
            crate::session_open::record::remove(&h, &k).map_err(|_| refuse(500, "machine_move_spec_left", "o spec da sessão ficou"))
        }).await;
        if let Err(error) = forgotten { left.push(format!("spec {}: {}", session.key, error.msg)); }
    }
    let (undo, home, id) = (record.undo.clone(), home.to_owned(), id.to_owned());
    let rest = blocking(move || {
        let mut left = undo.conversation.as_ref().map(portable::Undo::run).unwrap_or_default();
        if let Some(imported) = &undo.git && let Err(error) = git::undo(imported) { left.extend(error.not_undone); }
        // O que não voltou fica no registro para a próxima tentativa, e a cópia velha da conversa, no pacote.
        if left.is_empty() {
            let _ = std::fs::remove_dir_all(package_dir(&home, &id));
            note(&home, &id, |record| record.undo = Undo::default())?;
        }
        Ok(left)
    }).await;
    left.extend(rest.unwrap_or_else(|error| vec![error.msg]));
    left
}

/// Subida do servidor, antes do restore: oferta vencida sai, abertura que caiu no meio é desfeita.
/// `opened` nunca se conclui sozinho: espera o `commit` de A.
pub async fn recover(st: &Arc<AppState>) {
    let home = home_of(st);
    let (h, records) = (home.clone(), home.clone());
    let _ = blocking(move || { sweep(&h); Ok(()) }).await;
    let opening = blocking(move || {
        let _guard = lock();
        Ok(store(&records).list::<Incoming>().map_err(record_error)?.into_iter().flatten()
            .filter(|r| r.record.phase == IncomingPhase::Opening && !r.uncertain).map(|r| r.record.id).collect::<Vec<_>>())
    }).await.unwrap_or_default();
    for id in opening {
        let not_undone = undo_all(st, &home, &id, false, true).await;
        let (h, i) = (home.clone(), id.clone());
        let written = blocking(move || note(&h, &i, |record| {
            if advance(record, IncomingPhase::Undone).is_ok() {
                record.record.error = Some(Failure { stage: "recovery".into(), code: "machine_move_interrupted".into(), not_undone });
                record.detail = Some("o servidor reiniciou no meio da abertura".into());
            }
        })).await;
        if let Err(error) = written { tracing::error!(kind = error.code.unwrap_or("-"), "a mudança interrompida não foi gravada como desfeita"); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(id: &str, name: &str, phase: IncomingPhase, at: f64) -> Incoming {
        let mut record = IncomingRecord::new(id, name, "casa", at);
        record.phase = phase;
        Incoming { record, plan: Plan { provider: Provider::Claude, surface: Surface::Terminal, engine: None, origin: "o".into(), branch: None,
            repo_root: None, clone_dir: None, cwd: "/x".into() }, package: None, undo: Undo::default(), target: None, detail: None, uncertain: false }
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

    /// Pi noutra pasta abre pelo fork do arquivo posto, com id novo; os outros retomam o id da conversa.
    #[test]
    fn the_pi_from_another_folder_forks_into_a_new_id() {
        let placed = |fork| portable::Placed { session_id: "old".into(), transcript: PathBuf::from("/s/--a--/t_old.jsonl"), fork,
            undo: portable::Undo::default() };
        assert_eq!(how_to_resume(&placed(true), || "new".into()), (None, Some(("/s/--a--/t_old.jsonl".into(), "new".into()))));
        assert_eq!(how_to_resume(&placed(false), || unreachable!()), (Some("old".into()), None));
    }

    /// Abertura incerta nunca vira desfeita: A leria "undone" e reabriria a sessão que pode ter nascido aqui.
    #[test]
    fn an_uncertain_open_stays_opening_and_says_so() {
        let failure = || Failure { stage: "open".into(), code: crate::session_open::open::UNCERTAIN.into(), not_undone: Vec::new() };
        let mut uncertain = record("m1", "s", IncomingPhase::Opening, 1.0);
        failed(&mut uncertain, failure(), "talvez".into(), true);
        assert_eq!((uncertain.record.phase, uncertain.uncertain), (IncomingPhase::Opening, true));
        assert_eq!(view(&uncertain)["uncertain"], true);
        let mut sure = record("m1", "s", IncomingPhase::Opening, 1.0);
        failed(&mut sure, failure(), "não".into(), false);
        assert_eq!(sure.record.phase, IncomingPhase::Undone);
    }

    /// Fora da subida, só a sessão que esta mudança lançou é fechada pelo nome.
    #[test]
    fn only_a_launched_session_is_closed_by_name_outside_the_startup() {
        let unlaunched = Launch { key: "k".into(), launched: false, life: None };
        assert!(!closes_by_name(&unlaunched, IncomingPhase::Opening, false), "outra sessão pode ter o nome");
        assert!(closes_by_name(&unlaunched, IncomingPhase::Opening, true));
        assert!(closes_by_name(&Launch { launched: true, ..unlaunched }, IncomingPhase::Opening, false));
    }

    #[test]
    fn the_same_repository_by_project_or_by_the_bare_address() {
        assert!(same_origin("git@github.com:a/b.git", "https://github.com/a/b"));
        assert!(same_origin("/srv/git/remote.git", "/srv/git/remote"));
        assert!(!same_origin("/srv/git/remote.git", "/srv/git/outro.git"));
        assert_eq!(repo_folder("https://github.com/a/proj.git").as_deref(), Some("proj"));
        assert_eq!(repo_folder("git@host:a/proj").as_deref(), Some("proj"));
    }
}
