//! O porteiro autoriza antes do disco; identidade e raízes vêm das fontes locais.
use crate::routes::AppState;
use axum::{body::{Body, Bytes, to_bytes}, extract::Request, http::{HeaderMap, Method, StatusCode, header}, response::{IntoResponse, Response}};
use hangar_workspace::{Operation, WorkspaceError};
use serde_json::{Value, json};
use std::{collections::HashMap, net::SocketAddr, path::Path, sync::Arc};
const MAX_BODY: usize = 4 * 1024 * 1024;
const CONTEXT: &str = "workspace_context";

fn response(value: Value, status: u16) -> Response {
    (
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        [(header::CONTENT_TYPE, "application/json")],
        value.to_string(),
    )
        .into_response()
}
fn failure(e: WorkspaceError, route: &str) -> Response {
    let detail = if let Some(code) = &e.code {
        let msg = if matches!(route, "/api/fs/read" | "/api/fs/list" | "/api/fs/status") {
            e.detail
                .as_str()
                .unwrap_or("Não deu para acessar esse arquivo ou pasta.")
        } else if route.contains("search") || route.contains("resolver") {
            "Não deu para completar a busca."
        } else {
            "Não deu para acessar esse arquivo ou pasta."
        };
        json!({"code":code,"params":{"msg":msg},"msg":msg})
    } else if route.ends_with("path-diff") {
        let msg = "Não deu para montar o diff.";
        json!({"code":"erro_git_diff","params":{"msg":msg},"msg":msg})
    } else {
        e.detail
    };
    response(json!({"detail":detail}), e.status)
}
/// Vaga cheia recusa na hora em vez de enfileirar atrás de um fetch lento. Escrita só volta como
/// `unavailable` antes de rodar; depois, nunca se repete.
type Ingress = Arc<crate::runtime::ingress::IngressPass>;

async fn execute(st: &Arc<AppState>, op: Operation, ingress: Option<&Ingress>) -> hangar_workspace::Result<Value> {
    let mutation = op.is_mutation();
    let slots = if matches!(op, Operation::HeadInfo { .. } | Operation::BranchOf { .. }) {
        &st.workspace_meta_slots
    } else if mutation {
        &st.workspace_slots
    } else {
        &st.workspace_read_slots
    };
    let permit = slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| hangar_workspace::busy())?;
    let ingress = ingress.cloned();
    match tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let _ingress = ingress;
        hangar_workspace::execute(op)
    })
    .await
    {
        // Um comando anterior da mesma escrita pode já ter mudado o disco.
        Ok(Err(e)) if mutation && hangar_workspace::is_unavailable(&e) => {
            Err(hangar_workspace::error(500, e.detail.as_str().unwrap_or("git falhou")))
        }
        Ok(result) => result,
        Err(_) if mutation => Err(hangar_workspace::error(
            503,
            "Não foi possível confirmar o resultado. Confira o estado antes de repetir.",
        )),
        Err(_) => Err(hangar_workspace::unavailable("pânico na leitura")),
    }
}
async fn resolve_root_file(st: &AppState, cwd: &str, path: &str) -> hangar_workspace::Result<hangar_workspace::files::OpenedRootFile> {
    let permit = st.workspace_read_slots.clone().try_acquire_owned().map_err(|_| hangar_workspace::busy())?;
    let (cwd, path) = (cwd.to_owned(), path.to_owned());
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        hangar_workspace::files::open_root_file(Path::new(&cwd), &path)
    }).await.map_err(|_| hangar_workspace::unavailable("pânico na leitura"))?
}

pub fn matches(_method: &Method, path: &str) -> bool {
    crate::workspace_http::owns(path)
}
/// Leituras que dependem da conversa da sessão: durante a transferência ela está trocando.
fn transfer_guarded_read(method: &Method, tail: &str) -> bool {
    method == Method::POST && matches!(tail, "files/resolver" | "file/page" | "git/diff" | "git/path-diff")
}
/// `Err(None)`: sessão inexistente. `Err(Some(motivo))`: leitura indisponível. Com `transfer`, a
/// transferência é conferida pelas mesmas linhas, antes de procurar a sessão: no meio da troca ela
/// pode nem estar na descoberta, e a resposta é ocupado, não inexistente.
async fn context(st: &Arc<AppState>, name: Option<&str>, transfer: bool) -> Result<Value, Option<&'static str>> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| Some("relogio"))?.as_secs_f64();
    let found = st.list.discover(Some(now)).await.map_err(|_| Some("sessoes"))?;
    if transfer && let Some(name) = name
        && crate::list::transfer_check::transfer_active(st.list.env(), name, found.to_vec()).await.map_err(|_| Some("transferencia"))? {
        return Ok(json!({"transfer_busy": true}));
    }
    let source = st.clone();
    let name = name.map(str::to_owned);
    tokio::task::spawn_blocking(move || {
        let home = &source.list.env().dirs.as_ref().ok_or(Some("sessoes"))?.home;
        let (orq, failed) = crate::list::local_facts::orq_rows(home, now);
        if let Some(why) = failed {
            source.diag.report_with("rust.list_orq_unavailable", "", "list_orq_unavailable",
                "orquestração ilegível; fica a última linha boa", json!({"detalhe":why}));
            return Err(Some("orquestracoes"));
        }
        let rows: Vec<_> = found.iter().chain(orq.iter()).collect();
        // Só `/api/fs/*` (sem sessão) lê as raízes; sem `runtime-config.json`, ler a configuração espera a troca no Windows.
        let roots = if name.is_none() { json!(crate::worktree_context::roots(&source).map_err(Some)?) } else { Value::Null };
        let mut citation_session = Value::Null;
        let session = match name {
            Some(name) => {
                let row = rows.iter().find(|row| row.name == name
                    && row.cwd.as_deref().is_some_and(|cwd| !cwd.is_empty())).ok_or(None)?;
                citation_session = json!(row);
                json!({"name":row.name,"cwd":row.cwd,"jsonl":row.jsonl,"lifecycle_id":row.lifecycle_id,
                    "git_cwd":row.git_cwd.as_deref().filter(|cwd| !cwd.is_empty()).or(row.cwd.as_deref())})
            }
            None => Value::Null,
        };
        let sessions: Vec<Value> = rows.iter()
            .filter(|row| row.cwd.as_deref().is_some_and(|cwd| !cwd.is_empty()))
            .map(|row| json!({"name":row.name,"cwd":row.cwd})).collect();
        Ok(json!({"roots":roots,"sessions":sessions,"session":session,"citation_session":citation_session}))
    }).await.map_err(|_| Some("leitura"))?
}
/// O convidado com login só tem a pasta dele; a troca de branch conta só as sessões que ele vê.
async fn guest_context(st: &Arc<AppState>, guest: crate::login_guests::store::Guest, git: bool) -> Result<Value, Option<&'static str>> {
    let rows = if git { st.list.discover(None).await.map_err(|_| Some("sessoes"))?.to_vec() } else { Vec::new() };
    let service = st.login_guests.clone();
    tokio::task::spawn_blocking(move || {
        let (sessions, hidden) = visible_sessions(&service.store, &guest, &rows).ok_or(Some("convidados"))?;
        Ok(json!({"roots":[guest.root],"sessions":sessions,"hidden":hidden,"guest":true}))
    }).await.map_err(|_| Some("leitura"))?
}
/// As sessões que o convidado vê e as pastas das que ele não vê (só contadas, nunca mostradas).
/// `None`: cadastro de convidados sem leitura boa, que não pode virar "vê as do dono".
fn visible_sessions(store: &crate::login_guests::store::Store, guest: &crate::login_guests::store::Guest,
    rows: &[hangar_api::session::SessionRow]) -> Option<(Vec<Value>, Vec<Value>)> {
    store.snapshot(true)?;
    let (seen, hidden): (Vec<_>, Vec<_>) = rows.iter()
        .filter(|row| row.cwd.as_deref().is_some_and(|cwd| !cwd.is_empty()))
        .partition(|row| store.visible(Some(guest), &row.name, row.lifecycle_id.as_deref()));
    Some((seen.iter().map(|row| json!({"name":row.name,"cwd":row.cwd})).collect(), hidden.iter().map(|row| json!(row.cwd)).collect()))
}
/// Pasta sem Git só pede as raízes: sem descoberta de sessões nem orquestrações.
async fn roots_context(st: &Arc<AppState>) -> Result<Value, Option<&'static str>> {
    let source = st.clone();
    tokio::task::spawn_blocking(move || {
        let roots = crate::worktree_context::roots(&source).map_err(Some)?;
        Ok(json!({"roots":roots,"sessions":[],"session":null,"citation_session":null}))
    }).await.map_err(|_| Some("leitura"))?
}
async fn citation_rows(st: &Arc<AppState>, ctx: &Value, ingress: Option<&Ingress>) -> hangar_workspace::Result<Option<Vec<String>>> {
    let row: hangar_api::session::SessionRow = serde_json::from_value(ctx["citation_session"].clone())
        .map_err(|_| hangar_workspace::unavailable("sessão indisponível"))?;
    if row.provider != "codex" { return Ok(None); }
    let dirs = st.list.env().dirs.clone().ok_or_else(|| hangar_workspace::unavailable("sessão indisponível"))?;
    let permit = st.workspace_read_slots.clone().try_acquire_owned().map_err(|_| hangar_workspace::busy())?;
    let ingress = ingress.cloned();
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let _ingress = ingress;
        let invalid = || WorkspaceError { status:409, code:None, detail:json!({
            "code":"session_transfer_history_invalid","params":{},"msg":"histórico da transferência indisponível"}) };
        let id = crate::list::local_transfers::session_transfer_id(&dirs.home, &row).map_err(|_| invalid())?;
        let mut row = row;
        row.transfer_id = id;
        crate::speech::history::transfer_history::citation_rows(&row, &dirs.home).map_err(|_| invalid())
    }).await.map_err(|_| hangar_workspace::unavailable("pânico na leitura"))?
}

/// A pergunta ainda aberta como linha de transcript: o Claude Code com terminal só grava a chamada do AskUserQuestion
/// depois da resposta, e o app mostra antes a imagem que ela cita.
async fn pending_question_rows(ctx: &Value) -> Option<Vec<String>> {
    let jsonl = std::path::PathBuf::from(ctx["session"]["jsonl"].as_str()?);
    let pending = tokio::task::spawn_blocking(move || crate::state::ask::read_pending(&jsonl)).await.ok()?.ok()??;
    Some(vec![serde_json::to_string(&pending).ok()?])
}

async fn transfer_blocked(st: &Arc<AppState>, name: &str) -> Result<bool, &'static str> {
    let rows = st.list.discover(None).await.map_err(|_| "sessoes")?;
    let dirs = st.list.env().dirs.clone().ok_or("sessoes")?;
    let name = name.to_owned();
    tokio::task::spawn_blocking(move || {
        // O registro ilegível de outra sessão não impede esta; o desta recusa, porque a troca pode estar em curso.
        let transfers = crate::list::local_transfers::transfers(&rows, &dirs).map_err(|_| "transferencia")?;
        if transfers.unreadable(&name) { return Err("transferencia"); }
        Ok(transfers.frozen.contains(&name))
    }).await.map_err(|_| "leitura")?
}

fn busy() -> Response { response(crate::session_write::busy_body(), 409) }

fn bool_param(value: Option<&String>, default: bool) -> Option<bool> {
    match value.map(|s| s.to_lowercase()).as_deref() {
        None => Some(default),
        Some("1" | "true" | "on" | "yes") => Some(true),
        Some("0" | "false" | "off" | "no") => Some(false),
        _ => None,
    }
}
/// Pasta do git da sessão: a worktree onde o agente trabalha, ou o cwd.
fn git_cwd(ctx: &Value) -> Option<&str> {
    ctx["session"]["git_cwd"].as_str()
}

fn operation(name: &str, args: Value) -> Option<Operation> {
    serde_json::from_value(json!({"op":name,"args":args})).ok()
}
/// Sessões que o convidado não vê sob o repositório: só a quantidade sai dele.
fn hidden(ctx: &Value, top: Option<&str>) -> usize {
    let Some(top) = top else { return 0 };
    let root = hangar_workspace::real(Path::new(top));
    ctx["hidden"].as_array().into_iter().flatten().filter_map(Value::as_str)
        .filter(|cwd| hangar_workspace::real(Path::new(cwd)).starts_with(&root)).count()
}
fn sessions(ctx: &Value, top: Option<&str>) -> Vec<String> {
    let Some(top) = top else { return Vec::new() };
    let root = hangar_workspace::real(Path::new(top));
    let mut names = ctx["sessions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| {
            let cwd = s["cwd"].as_str()?;
            (hangar_workspace::real(Path::new(cwd)).starts_with(&root))
                .then(|| s["name"].as_str().unwrap_or("").to_owned())
        })
        .collect::<Vec<_>>();
    names.sort();
    names
}

/// Git/arquivos que não rodou responde 503 com o código; o Python nunca atende no lugar.
fn refuse(st: &AppState, session: &str, route: &str, code: &'static str, motivo: &str) -> Response {
    let (event, msg, reason) = match code {
        hangar_workspace::BUSY => (
            "rust.workspace_busy",
            "Git ocupado, tente em instantes.".to_owned(),
            "vagas cheias",
        ),
        CONTEXT => (
            "rust.workspace_failed",
            format!("Git/arquivos indisponível: sem os dados da sessão ({motivo})."),
            "contexto da sessão indisponível",
        ),
        _ => (
            "rust.workspace_failed",
            format!("Git/arquivos indisponível: {motivo}"),
            // O diário só leva frase fixa; a categoria separa causas no limite por minuto.
            if motivo.starts_with("git não") {
                "git não iniciou"
            } else if motivo.starts_with("pânico") {
                "pânico na leitura"
            } else {
                "comando sem proteção da árvore"
            },
        ),
    };
    if crate::warn_limit::allow(Some(session), &format!("{code}:{motivo}")) {
        // O motivo vem do próprio Rust (prazo, git ausente), nunca do stderr do git.
        tracing::warn!(session = %session, route = %route, code, motivo = %motivo, "Git/arquivos recusado");
    }
    st.diag.report(event, session, code, reason);
    let mut resp = response(
        json!({"ok":false,"error_code":code,"message":msg,
            "detail":{"code":code,"params":{"motivo":motivo},"msg":msg}}),
        503,
    );
    if code == hangar_workspace::BUSY {
        resp.headers_mut()
            .insert(header::RETRY_AFTER, header::HeaderValue::from_static("2"));
    }
    resp
}

/// `POST /api/fs/roots`: a pasta entra no `scan_roots` e volta como a aba que a lista vai mostrar.
async fn add_root(st: &Arc<AppState>, session: &str, tail: &str, method: &Method, raw: &Value) -> Response {
    use crate::worktree_context::RootRefusal;
    let payload = match crate::workspace_http::payload(tail, method, raw) {
        Ok(value) => crate::orchestration::codec::ValueGuard(value), Err(response) => return response,
    };
    let typed = payload["path"].as_str().unwrap_or_default().to_owned();
    let source = st.clone();
    let refused = |status, code: &str, msg: &str| response(json!({"detail":{"code":code,"params":{},"msg":msg}}), status);
    match tokio::task::spawn_blocking(move || crate::worktree_context::add_root(&source, &typed)).await {
        Ok(Ok(path)) => match hangar_workspace::files::roots(&[path]) {
            Ok(mut list) => response(list[0].take(), 200),
            Err(_) => refuse(st, session, tail, CONTEXT, "leitura"),
        },
        Ok(Err(RootRefusal::Comma)) => refused(400, "erro_raiz_virgula", "o caminho não pode ter vírgula"),
        Ok(Err(RootRefusal::Missing)) => refused(404, "erro_raiz_inexistente", "a pasta não existe nesta máquina"),
        Ok(Err(RootRefusal::Listed)) => refused(409, "erro_raiz_ja_listada", "a pasta já está na lista"),
        Ok(Err(RootRefusal::Config(reason))) => refuse(st, session, tail, CONTEXT, reason),
        Err(_) => refuse(st, session, tail, CONTEXT, "leitura"),
    }
}

/// `DELETE /api/fs/roots?entry=&path=`: a pasta sai do `scan_roots`; no disco nada muda.
async fn remove_root(st: &Arc<AppState>, session: &str, tail: &str, method: &Method, query: Option<&str>) -> Response {
    let mut params = match crate::workspace_http::query(tail, method, query) { Ok(params) => params, Err(response) => return response };
    let (entry, shown) = (params.remove("entry").unwrap_or_default(), params.remove("path"));
    let source = st.clone();
    match tokio::task::spawn_blocking(move || crate::worktree_context::remove_root(&source, &entry, shown.as_deref())).await {
        Ok(Ok(())) => response(json!({"ok":true}), 200),
        Ok(Err(reason)) => refuse(st, session, tail, CONTEXT, reason),
        Err(_) => refuse(st, session, tail, CONTEXT, "gravacao"),
    }
}

/// `GET /api/fs/project-folders`: o que a página "Pastas de projetos" mostra.
async fn project_folders(st: &Arc<AppState>, session: &str, tail: &str) -> Response {
    let source = st.clone();
    match tokio::task::spawn_blocking(move || crate::worktree_context::project_folders(&source)).await {
        Ok(Ok(folders)) => response(json!(folders), 200),
        Ok(Err(reason)) => refuse(st, session, tail, CONTEXT, reason),
        Err(_) => refuse(st, session, tail, CONTEXT, "leitura"),
    }
}

pub(crate) fn login_fs_path(req: &Request) -> Option<String> {
    if req.method() != Method::GET
        || req.extensions().get::<crate::login_guests::gate::Login>().is_none()
    {
        return None;
    }
    let path = percent_encoding::percent_decode_str(req.uri().path()).decode_utf8_lossy();
    matches!(path.as_ref(), "/api/fs/roots" | "/api/fs/scan" | "/api/fs/branches")
        .then(|| path.into_owned())
}

pub async fn public(st: Arc<AppState>, peer: SocketAddr, req: Request) -> Response {
    let headers = req.headers().clone();
    let method = req.method().clone();
    let mut response = public_inner(st, peer, req).await;
    crate::routes::cors(&headers, response.headers_mut());
    crate::http_route_response::suppress_head(&method, &mut response);
    response
}

async fn public_inner(st: Arc<AppState>, peer: SocketAddr, req: Request) -> Response {
    let forward = crate::routes::forward_for(&st, peer, &req);
    let path = crate::workspace_http::decoded(req.uri().path());
    let decision = crate::http_contract::resolve(crate::workspace_http::ROUTES, req.method().as_str(), &path);
    if let Some(response) = crate::http_route_response::response(&decision, req.method(), req.uri(), req.headers(), forward.https, "") {
        return response;
    }
    let login_fs = login_fs_path(&req);
    let (name, tail) = crate::workspace_http::name_tail(req.uri().path());
    // Pasta sem sessão (`/api/fs/*`) vai ao diário sem nome.
    let session = name.clone().unwrap_or_default();
    let (parts, body) = req.into_parts();
    let bytes = if login_fs.is_some() {
        // Estas consultas não têm parâmetro Body no FastAPI: o conteúdo não participa da validação.
        Bytes::new()
    } else {
        match to_bytes(body, MAX_BODY).await {
            Ok(b) => b,
            Err(_) => return response(json!({"detail":"request body too large"}), 413),
        }
    };
    let raw = match crate::workspace_http::frame(&tail, &parts.method, &parts.headers, &bytes) {
        Ok(value) => crate::orchestration::codec::ValueGuard(value), Err(response) => return response,
    };
    let auth_request = Request::from_parts(parts, Body::empty());
    let (_, caller) = match crate::routes::who(&st, peer, &auth_request).await {
        Ok(value) => value, Err(error) => return crate::auth::unavailable(error),
    };
    let login = auth_request.extensions().get::<crate::login_guests::gate::Login>().is_some();
    let share = caller.as_ref().and_then(crate::share::caller::Caller::grant).zip(name.as_ref())
        .is_some_and(|(grant,name)|grant.sessions.get(name) == Some(&crate::share::store::Kind::Share));
    let owner = matches!(caller, Some(crate::share::caller::Caller::Owner));
    // A rota grava uma página da conversa, e página só o dono lê.
    if !owner && tail == "file/page" {
        return match crate::routes::owner_gate(&st, peer, &auth_request).await {
            Err(response) => response,
            Ok(_) => response(json!({"detail":{"code":"file_page_owner_only","params":{},"msg":"só o dono abre arquivo como página"}}), 403),
        };
    }
    // Leitura remota de arquivos/pastas/status entre peers do dono: nunca convidado nem par externo.
    if !owner && matches!(tail.as_str(), "/api/fs/read" | "/api/fs/list" | "/api/fs/status") {
        return match crate::routes::owner_gate(&st, peer, &auth_request).await {
            Err(response) => response,
            Ok(_) => response(json!({"detail":{"code":"erro_so_dono","params":{},"msg":"só o dono pode usar a leitura remota"}}), 403),
        };
    }
    if !owner && !login && !share {
        return match crate::routes::owner_gate(&st, peer, &auth_request).await {
            Err(response) => response,
            Ok(_) => response(json!({"detail":{"code":"erro_fora_do_convite","params":{},"msg":"fora da sessao compartilhada"}}), 403),
        };
    }
    // Mudar a lista grava a configuração da máquina, e a página dela mostra a home: só o dono.
    let folders_page = tail == "/api/fs/project-folders";
    if name.is_none() && (folders_page || tail == "/api/fs/roots" && matches!(*auth_request.method(), Method::POST | Method::DELETE)) {
        if !owner {
            return match crate::routes::owner_gate(&st, peer, &auth_request).await {
                Err(response) => response,
                Ok(_) => response(json!({"detail":{"code":"erro_so_dono","params":{},"msg":"só o dono muda as pastas de projetos"}}), 403),
            };
        }
        if folders_page { return project_folders(&st, &session, &tail).await; }
        return match *auth_request.method() {
            Method::DELETE => remove_root(&st, &session, &tail, auth_request.method(), auth_request.uri().query()).await,
            _ => add_root(&st, &session, &tail, auth_request.method(), &raw).await,
        };
    }
    let (parts, _) = auth_request.into_parts();
    let guest = parts.extensions.get::<crate::login_guests::gate::Login>()
        .filter(|_| name.is_none()).map(|login| login.guest.clone());
    let resolved = if let Some(guest) = guest {
        guest_context(&st, guest, tail.starts_with("/api/fs/git")).await
    } else if matches!(tail.as_str(), "/api/fs/read" | "/api/fs/list" | "/api/fs/status") {
        Ok(json!({}))
    } else if name.is_none() && matches!(tail.as_str(), "/api/fs/roots" | "/api/fs/scan" | "/api/fs/mkdir") {
        roots_context(&st).await
    } else { context(&st, name.as_deref(), transfer_guarded_read(&parts.method, &tail)).await };
    let mut ctx = match resolved {
        Ok(ctx) => ctx,
        Err(None) => return response(json!({"detail":{"code":"erro_sessao_inexistente","params":{},"msg":"sessao nao encontrada"}}), 404),
        Err(Some(reason)) => return refuse(&st, &session, &tail, CONTEXT, reason),
    };
    if ctx["transfer_busy"] == true { return busy(); }
    let mutation = parts.method == Method::POST && (tail == "file/text"
        || map_operation(&tail, &parts.method, &HashMap::new(), &raw, &ctx).is_none_or(|op| op.is_mutation()));
    let ingress = if mutation && name.is_some() {
        let name = name.as_deref().unwrap();
        match transfer_blocked(&st, name).await {
            Ok(true) => return busy(), Ok(false) => {}, Err(reason) => return refuse(&st, &session, &tail, CONTEXT, reason),
        }
        let Some(runtime) = st.state.runtime.get() else { return refuse(&st, &session, &tail, CONTEXT, "ingresso"); };
        let pass = match runtime.ingress().enter(name, st.write_gate_wait).await {
            Ok(pass) => Arc::new(pass), Err(_) => return busy(),
        };
        let current = match context(&st, Some(name), false).await {
            Ok(value) => value, Err(None) => return busy(), Err(Some(reason)) => return refuse(&st, &session, &tail, CONTEXT, reason),
        };
        if current["session"] != ctx["session"] { return busy(); }
        match transfer_blocked(&st, name).await {
            Ok(true) => return busy(), Ok(false) => {}, Err(reason) => return refuse(&st, &session, &tail, CONTEXT, reason),
        }
        ctx = current;
        Some(pass)
    } else { None };
    let payload = match crate::workspace_http::payload(&tail, &parts.method, &raw) {
        Ok(value) => crate::orchestration::codec::ValueGuard(value), Err(response) => return response,
    };
    let params = match crate::workspace_http::query(&tail, &parts.method, parts.uri.query()) {
        Ok(value) => value, Err(response) => return response,
    };
    match run(&st, parts, &tail, ctx, &payload, params, ingress.as_ref()).await {
        Ok(response) => response,
        Err(e) if hangar_workspace::is_unavailable(&e) => {
            let code = if e.code.as_deref() == Some(hangar_workspace::BUSY) {
                hangar_workspace::BUSY
            } else {
                hangar_workspace::UNAVAILABLE
            };
            refuse(&st, &session, &tail, code, e.detail.as_str().unwrap_or(""))
        }
        Err(e) => {
            // Prazo do git (rede pendurada, repositório enorme) estoura igual no Python.
            if e.status >= 500 && e.status != 504 {
                if crate::warn_limit::allow(Some(&session), "workspace_error") {
                    // Sem o detalhe: o stderr do git pode citar caminhos e nomes do usuário.
                    tracing::warn!(session = %session, route = %tail, status = e.status,
                        code = "workspace_error", "Git/arquivos no Rust falhou");
                }
                // Inclui a escrita cujo git não iniciou: vira 500 porque um comando anterior pode ter rodado.
                st.diag.report("rust.workspace_failed", &session, "workspace_error", "Git/arquivos falhou");
            }
            failure(e, &tail)
        }
    }
}

async fn run(
    st: &Arc<AppState>,
    parts: axum::http::request::Parts,
    tail: &str,
    ctx: Value,
    payload: &Value,
    params: HashMap<String, String>,
    ingress: Option<&Ingress>,
) -> hangar_workspace::Result<Response> {
    let method = parts.method.clone();
    if matches!(tail, "/api/fs/read" | "/api/fs/list" | "/api/fs/status") {
        let result = crate::remote_fs::handle(st, tail, &params).await?;
        return Ok(response(result, 200));
    }
    if tail == "file" && bool_param(params.get("root"), false) == Some(true) {
        let Some(path) = params.get("path") else {
            return Err(hangar_workspace::file_error(400, "erro_arq_caminho_invalido", "caminho ausente"));
        };
        let width = match crate::thumbnail::parse_width(params.get("w")) {
            Ok(width) => width,
            Err(response) => return Ok(response),
        };
        let cwd = ctx["session"]["cwd"].as_str().ok_or_else(|| hangar_workspace::unavailable("raiz indisponível"))?;
        let opened = resolve_root_file(st, cwd, path).await?;
        return Ok(crate::thumbnail::serve(tokio::fs::File::from_std(opened.file), &opened.path, &parts.headers,
            bool_param(params.get("download"), false).unwrap_or(false), None, width).await);
    }
    let mut rows = if matches!(tail, "file" | "file/text" | "file/page" | "files/resolver") {
        citation_rows(st, &ctx, ingress).await?
    } else { None };
    let Some(mut op) = map_operation(tail, &method, &params, &payload, &ctx) else {
        return Err(hangar_workspace::error(422, "operação de workspace inválida"));
    };
    if let Operation::ResolveCited { rows: selected, .. } = &mut op { *selected = rows.take(); }
    if tail == "file/page" {
        let target = execute(st, op, ingress).await?;
        let name = ctx["session"]["name"].as_str().unwrap_or("");
        let resolved_for = ctx["session"]["jsonl"].as_str();
        return Ok(crate::pages::routes::publish_file(st, name, target.as_str().unwrap_or("").into(), resolved_for).await);
    }
    if tail == "file" {
        let width = match crate::thumbnail::parse_width(params.get("w")) {
            Ok(w) => w,
            Err(r) => return Ok(r),
        };
        let path = match execute(st, op, ingress).await {
            Err(e) if e.detail["code"] == "erro_arquivo_nao_citado" => {
                let Some(rows) = pending_question_rows(&ctx).await else { return Err(e) };
                let Some(Operation::ResolveCited { cwd, jsonl, path, write, .. }) = map_operation(tail, &method, &params, &payload, &ctx)
                    else { return Err(e) };
                execute(st, Operation::ResolveCited { cwd, jsonl, path, write, rows: Some(rows) }, ingress).await?
            }
            other => other?,
        };
        return Ok(serve_file(
            Path::new(path.as_str().unwrap_or("")),
            &parts.headers,
            bool_param(params.get("download"), false).unwrap_or(false),
            width,
        )
        .await);
    }
    let mut result = if tail == "files/resolver" {
        let cwd = ctx["session"]["cwd"].as_str().unwrap_or("").to_owned();
        let jsonl = ctx["session"]["jsonl"].as_str().map(str::to_owned);
        let paths = payload["caminhos"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let permit = st
            .workspace_read_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| hangar_workspace::busy())?;
        let ingress = ingress.cloned();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let _ingress = ingress;
            resolve_many(&cwd, jsonl.as_deref(), rows.as_deref(), &paths)
        })
        .await
        .unwrap_or_else(|_| Err(hangar_workspace::unavailable("pânico na leitura")))?
    } else if tail == "file/text" {
        let path = execute(st, op, ingress).await?;
        let path = path.as_str().unwrap_or("");
        let args = if method == Method::POST {
            json!({"alvo":path,"path":payload["path"],"texto":payload["text"],"digest_lido":payload["digest"]})
        } else {
            let Some(large) = bool_param(params.get("large"), false) else {
                return Err(hangar_workspace::error(422, "operação de workspace inválida"));
            };
            json!({"alvo":path,"path":params.get("path"),"large":large})
        };
        let Some(next) = operation(
            if method == Method::POST {
                "write_at"
            } else {
                "read_at"
            },
            args,
        ) else {
            return Err(hangar_workspace::error(422, "operação de workspace inválida"));
        };
        execute(st, next, ingress).await?
    } else if tail.starts_with("/api/fs/")
        && matches!(
            tail,
            "/api/fs/branches"
                | "/api/fs/git"
                | "/api/fs/git/fetch"
                | "/api/fs/git/pull"
                | "/api/fs/git/switch"
                | "/api/fs/git/branch"
        )
    {
        folder_operation(st, op, tail, &ctx, &payload, &params, ingress).await?
    } else {
        execute(st, op, ingress).await?
    };
    // O convidado segue na ordem da data: o uso contaria a ele em que pastas o dono trabalha.
    if tail == "/api/fs/scan" && ctx["guest"] != true && let Some(mut entries) = result["entries"].as_array_mut().map(std::mem::take) {
        let index = st.search.clone();
        result["entries"] = tokio::task::spawn_blocking(move || {
            hangar_search::folder_usage::sort_by_usage(&index, &mut entries);
            Value::Array(entries)
        }).await.map_err(|_| hangar_workspace::unavailable("pânico na leitura"))?;
    }
    if tail == "git/files" {
        let cwd = git_cwd(&ctx).unwrap_or("");
        let sequencer = execute(st, Operation::SequencerState { cwd: cwd.into() }, ingress).await?;
        result = json!({"files":result,"sequencer":sequencer});
    }
    if tail == "git/log" {
        if params.get("q").is_none_or(|q| q.is_empty()) {
            result = hangar_workspace::git::lanes(result.as_array().cloned().unwrap_or_default());
        }
        let summary = execute(
            st,
            Operation::GitSummary {
                cwd: git_cwd(&ctx).map(str::to_owned),
            },
            ingress,
        )
        .await
        .unwrap_or(Value::Null);
        result = json!({"commits":result,"ahead":summary["ahead"],"behind":summary["behind"]});
    }
    Ok(response(result, 200))
}

fn map_operation(
    tail: &str,
    method: &Method,
    q: &HashMap<String, String>,
    body: &Value,
    ctx: &Value,
) -> Option<Operation> {
    let mut a = if *method == Method::POST {
        body.as_object()?.clone()
    } else {
        serde_json::Map::new()
    };
    if tail.starts_with("/api/fs/") {
        a.insert("roots".into(), ctx["roots"].clone());
        if *method == Method::GET {
            if let Some(root) = q.get("root") {
                a.insert("root".into(), json!(root));
            }
            if let Some(path) = q.get("path") {
                a.insert("path".into(), json!(path));
            }
        }
        return match tail {
            "/api/fs/roots" => operation("list_roots", json!({"roots":ctx["roots"]})),
            "/api/fs/scan" => operation("scan_dir", json!(a)),
            "/api/fs/mkdir" => operation("make_dir", json!(a)),
            _ => operation(
                "scan_dir",
                json!({"root":a.get("root")?,"path":a.get("path"),"roots":ctx["roots"]}),
            ),
        };
    }
    let cwd = ctx["session"]["cwd"].as_str()?;
    // Os repositórios alterados: a worktree do agente primeiro, o cwd e os que o transcript escreveu.
    if tail == "git/repos" {
        return operation("altered_repos", json!({"dirs":[git_cwd(ctx)?, cwd],"jsonl":ctx["session"]["jsonl"]}));
    }
    // O git segue o agente até a worktree; arquivos e citações continuam na pasta de abertura.
    let git = tail == "branches" || tail == "checkout" || tail == "git" || tail.starts_with("git/");
    a.insert("cwd".into(), json!(if git { git_cwd(ctx)? } else { cwd }));
    let op = match tail {
        "branches" => "list_branches",
        "checkout" => "switch_branch",
        "git" => "git_action",
        "git/files" => "changed_files",
        "git/last-message" => "last_commit_message",
        "git/log" => {
            let n = q
                .get("n")
                .map(|s| s.parse::<i64>())
                .transpose()
                .ok()?
                .unwrap_or(50)
                .clamp(1, 2000);
            a.insert("n".into(), json!(n));
            a.insert("grep".into(), json!(q.get("q")));
            "git_log"
        }
        "git/diff" => "file_diff",
        "git/path-diff" => {
            a.entry("escopo").or_insert(json!("branch"));
            "path_diff"
        }
        "git/discard" => "discard_file",
        "git/commit" => {
            if a.get("message")?.as_str()?.is_empty() {
                return None;
            }
            "commit"
        }
        "git/push" => "push",
        "git/branch" => "create_branch_at",
        "files/list" => {
            a.insert("path".into(), json!(q.get("path")));
            a.insert(
                "so_modificados".into(),
                json!(bool_param(q.get("so_modificados"), true)?),
            );
            "list_dir"
        }
        "files/read" => {
            a.insert("path".into(), json!(q.get("path")?));
            a.insert("large".into(), json!(bool_param(q.get("large"), false)?));
            "read_file"
        }
        "files/write" => {
            let text = a.remove("text")?;
            a.insert("texto".into(), text);
            let digest = a.remove("digest").unwrap_or(Value::Null);
            a.insert("digest_lido".into(), digest);
            "write_file"
        }
        "files/search" => {
            a.insert("q".into(), json!(q.get("q")?));
            a.insert(
                "mode".into(),
                json!(q.get("mode").map(String::as_str).unwrap_or("names")),
            );
            "search"
        }
        "files/resolver" => "resolver",
        "files/rename" => "rename_path",
        "files/trash" => "trash_path",
        "files/create" => "create_path",
        "file" | "file/text" | "file/page" => {
            if tail == "file" {
                bool_param(q.get("download"), false)?;
            }
            let path = if *method == Method::POST {
                body.get("path")?.as_str()?
            } else {
                q.get("path")?
            };
            // `file/page` só lê o arquivo: a autorização é a mesma da leitura do `/file`.
            let write = *method == Method::POST && tail == "file/text";
            return operation(
                "resolve_cited",
                json!({"cwd":cwd,"jsonl":ctx["session"]["jsonl"].as_str()?,"path":path,"write":write}),
            );
        }
        _ if tail.starts_with("git/commit/") && tail.ends_with("/diff-full") => {
            a.insert("sha".into(), json!(tail.split('/').nth(2)?));
            "commit_diff"
        }
        _ => return None,
    };
    operation(op, json!(a))
}

/// Pasta fora de repositório; worktree quebrada é repositório com defeito (409).
fn without_git(detail: &str) -> bool {
    detail.strip_prefix("fatal: ").unwrap_or(detail).starts_with("not a git repository (or any")
}

async fn folder_operation(
    st: &Arc<AppState>,
    guard: Operation,
    tail: &str,
    ctx: &Value,
    body: &Value,
    q: &HashMap<String, String>,
    ingress: Option<&Ingress>,
) -> hangar_workspace::Result<Value> {
    // Como o api.py: recusa da pasta sai como erro_criacao_sessao; em /api/fs/branches, também a
    // do git. O código de reserva continua no campo `code` e não é afetado.
    let session_error = |e: hangar_workspace::WorkspaceError| hangar_workspace::WorkspaceError {
        detail: json!({"code":"erro_criacao_sessao","params":{},"msg":e.detail}),
        ..e
    };
    execute(st, guard, ingress).await.map_err(session_error)?;
    let root = if tail == "/api/fs/branches" || tail == "/api/fs/git" {
        q.get("root").map(String::as_str)
    } else {
        body["root"].as_str()
    }
    .unwrap_or("");
    let path = body["path"]
        .as_str()
        .or_else(|| q.get("path").map(String::as_str))
        .filter(|path| !path.is_empty())
        .unwrap_or(root);
    let cwd = hangar_workspace::real(Path::new(path))
        .to_string_lossy()
        .into_owned();
    if tail == "/api/fs/branches" {
        let mut info = execute(st, Operation::ListBranches { cwd: cwd.clone() }, ingress)
            .await
            .map_err(|e| {
                // Pasta sem Git não é falha: os apps leem 404 como "sem Git", e o 409 ia como erro às falhas recentes.
                let missing = e.status == 409 && e.detail.as_str().is_some_and(without_git);
                let e = session_error(e);
                if missing { hangar_workspace::WorkspaceError { status: 404, ..e } } else { e }
            })?;
        // Onde a worktree nova vai nascer, para a tela de criação mostrar; fora da operação, que o Python também atende.
        let (root, home) = (root.to_owned(), st.origins_home.clone());
        let parent = tokio::task::spawn_blocking(move || {
            hangar_workspace::git::worktree_parent_shown(Path::new(&cwd), Path::new(&root), &home)
        })
        .await
        .ok()
        .flatten();
        info["worktree_parent"] = json!(parent);
        return Ok(info);
    }
    let status = execute(st, Operation::FolderStatus { cwd: cwd.clone() }, ingress).await?;
    let mut affected = sessions(ctx, status["toplevel"].as_str());
    let others = hidden(ctx, status["toplevel"].as_str());
    // A troca conta também as que o convidado não vê, sem nome nem pasta delas.
    if others > 0 { affected.push(format!("{others} outra(s) sessão(ões)")); }
    let guest = ctx["guest"] == true;
    if (tail != "/api/fs/git" || guest)
        && let Some(top) = status["toplevel"].as_str()
        && !hangar_workspace::real(Path::new(top))
            .starts_with(hangar_workspace::real(Path::new(root)))
    {
        // O convidado não lê o estado do repositório acima da pasta dele.
        if tail == "/api/fs/git" { return Ok(json!({"repo": false})); }
        return Err(hangar_workspace::error(
            400,
            "repositório fora da raiz autorizada",
        ));
    }
    let op = match tail {
        "/api/fs/git" => None,
        "/api/fs/git/fetch" => Some(Operation::FolderFetch { cwd }),
        "/api/fs/git/pull" => Some(Operation::FolderPull { cwd }),
        "/api/fs/git/switch" => Some(Operation::FolderSwitch {
            cwd,
            branch: body["branch"]
                .as_str()
                .ok_or_else(|| hangar_workspace::error(422, "branch required"))?
                .into(),
            sessions: affected,
            confirm_sessions: body["confirm_sessions"].as_bool().unwrap_or(false),
        }),
        "/api/fs/git/branch" => Some(Operation::FolderCreateBranch {
            cwd,
            name: body["name"]
                .as_str()
                .ok_or_else(|| hangar_workspace::error(422, "name required"))?
                .into(),
            base: body["base"].as_str().map(str::to_owned),
            checkout: body["checkout"].as_bool().unwrap_or(false),
            sessions: affected,
            confirm_sessions: body["confirm_sessions"].as_bool().unwrap_or(false),
        }),
        _ => None,
    };
    let mut result = if let Some(op) = op {
        execute(st, op, ingress).await?
    } else {
        status
    };
    if result["repo"] == true {
        result["sessions"] = json!(sessions(ctx, result["toplevel"].as_str()));
        if guest { result["other_sessions"] = json!(hidden(ctx, result["toplevel"].as_str())); }
    }
    Ok(result)
}
fn resolve_many(
    cwd: &str,
    jsonl: Option<&str>,
    rows: Option<&[String]>,
    paths: &[String],
) -> hangar_workspace::Result<Value> {
    use hangar_workspace::citations::Transcript;
    let source = rows.map(Transcript::Rows).or_else(|| jsonl.map(|p| Transcript::File(Path::new(p))));
    // O caminho que está direto na pasta de quem o citou por último não precisa do que veio antes na conversa.
    let direct = |base: &str, path: &str| {
        hangar_workspace::files::resolver(Path::new(base), &[path.to_owned()], false).is_ok_and(|found| found["ok"].get(path).is_some())
    };
    // As menções saem da mesma leitura, para o caminho que as pastas podem não resolver.
    let mut mentioned: Vec<String> = Vec::new();
    for path in paths {
        if !mentioned.contains(path) && !direct(cwd, path) {
            mentioned.push(path.clone());
        }
    }
    let (cited, mentions) = source.map_or_else(
        || (json!({}), Vec::new()),
        |source| hangar_workspace::citations::trace(source, paths, &mentioned, &|path, base| base.is_some_and(|base| direct(base, path))),
    );
    // Primeiro o que as pastas da sessão resolvem, por caminho: as pastas e o achado.
    let mut local = Vec::with_capacity(paths.len());
    for path in paths {
        let mut bases = cited[path]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if !bases.iter().any(|b| b == cwd) {
            bases.push(cwd.into());
        }
        let mut hit = None;
        'bases: for suffix in [false, true] {
            for base in &bases {
                let result = hangar_workspace::files::resolver(
                    Path::new(base),
                    std::slice::from_ref(path),
                    suffix,
                )?;
                if let Some(mut target) = result["ok"].get(path).cloned() {
                    if hangar_workspace::real(Path::new(base))
                        != hangar_workspace::real(Path::new(cwd))
                    {
                        target["relativo"] = Value::Null;
                    }
                    hit = Some(target);
                    break 'bases;
                }
            }
        }
        local.push((bases, hit));
    }
    // Só 30 procuras fora das pastas cabem no pedido.
    let mut found = serde_json::Map::new();
    let mut outside = 0;
    for (path, (bases, hit)) in paths.iter().zip(local) {
        if let Some(target) = hit {
            found.insert(path.clone(), hangar_workspace::files::with_stat(target));
        } else if !found.contains_key(path) && cited.get(path).is_some() && outside < 30 {
            outside += 1;
            if let Some(at) = mentioned.iter().position(|p| p == path)
                && let Some(mentioned) = mentions.get(at)
                && let Some(p) = hangar_workspace::citations::locate(mentioned, Path::new(cwd), path, &bases, true)
            {
                found.insert(
                    path.clone(),
                    hangar_workspace::files::with_stat(json!({"relativo":null,"real":p.to_string_lossy()})),
                );
            }
        }
    }
    Ok(
        json!({"faltam":paths.iter().filter(|p|!found.contains_key(*p)).collect::<Vec<_>>(),"ok":found}),
    )
}

pub(crate) use hangar_http_file::{html_escape, serve_open_file};
async fn serve_file(path: &Path, headers: &HeaderMap, download: bool, width: Option<u32>) -> Response {
    let file = match tokio::fs::File::open(path).await {
        Ok(f) => f,
        Err(_) => return response(json!({"detail":"file not found"}), 404),
    };
    crate::thumbnail::serve(file, path, headers, download, None, width).await
}


#[cfg(test)]
mod tests {
    use super::*;

    /// Cadastro ilegível sem leitura boa anterior não vira "o convidado vê as do dono".
    #[test]
    fn an_unreadable_guest_file_makes_no_session_visible() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("guests.json");
        std::fs::write(&path, "{quebrado").unwrap();
        let store = crate::login_guests::store::Store::new(path);
        let guest = crate::login_guests::store::Guest { id: "ana".into(), name: "Ana".into(), root: dir.path().into(),
            sees_owner: true, owner_sees: true, asks_approval: false };
        let row: hangar_api::session::SessionRow = serde_json::from_value(json!({"name": "s0", "provider": "claude",
            "state": "idle", "cwd": "/x", "last_activity": 0.0})).unwrap();
        assert!(visible_sessions(&store, &guest, &[row]).is_none());
    }

    #[test]
    fn git_follows_the_agent_worktree_and_files_stay_in_the_opening_folder() {
        let ctx = json!({"session":{"name":"s","cwd":"/repo","jsonl":"/repo/s.jsonl","git_cwd":"/repo-x"}});
        let q = HashMap::new();
        let op = |tail: &str| format!("{:?}", map_operation(tail, &Method::GET, &q, &json!({}), &ctx).unwrap());
        assert!(op("git/files").contains("\"/repo-x\""));
        assert!(op("git/repos").contains("dirs: [\"/repo-x\", \"/repo\"], jsonl: Some(\"/repo/s.jsonl\")"), "{}", op("git/repos"));
        assert!(op("branches").contains("\"/repo-x\""));
        assert!(op("files/list").contains("cwd: \"/repo\""));
    }

    #[test]
    fn without_git_is_only_a_folder_outside_any_repository() {
        assert!(without_git("fatal: not a git repository (or any of the parent directories): .git"));
        assert!(without_git("fatal: not a git repository (or any parent up to mount point /)\nStopping at filesystem boundary"));
        // Worktree quebrada é repositório com defeito: continua 409.
        assert!(!without_git("fatal: not a git repository: /repo/.git/worktrees/x"));
        assert!(!without_git("fatal: gitfile does not point to a valid repository: /repo-x/.git"));
        assert!(!without_git("fatal: not a git repository: /tmp/not a git repository (or any/.git"));
    }

    #[test]
    fn file_page_resolves_the_citation_only_for_reading() {
        let ctx = json!({"session":{"name":"s","cwd":"/repo","jsonl":"/repo/s.jsonl","git_cwd":"/repo"}});
        let q = HashMap::new();
        let page = map_operation("file/page", &Method::POST, &q, &json!({"path":"mock.html"}), &ctx).unwrap();
        assert!(matches!(&page, Operation::ResolveCited { write: false, path, .. } if path == "mock.html"), "{page:?}");
        let text = map_operation("file/text", &Method::POST, &q, &json!({"path":"a.txt","text":"x"}), &ctx).unwrap();
        assert!(matches!(text, Operation::ResolveCited { write: true, .. }), "a escrita do editor continua pedindo escrita");
        assert!(transfer_guarded_read(&Method::POST, "file/page"), "lê a conversa: espera a transferência");
    }
}
