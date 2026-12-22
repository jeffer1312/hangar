//! Rotas nativas do loop e do `then`, com autorização da sessão e formulários originais.
use super::store::{self, is_active, status, Loop, Store};
use super::tick;
use axum::body::to_bytes;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::future::BoxFuture;
use hangar_api::session::SessionRow;
use percent_encoding::percent_decode_str;
use serde_json::{json, Map, Value};
use std::net::SocketAddr;
use std::sync::Arc;

use crate::routes::AppState;
use crate::session_write::detail_body;
use crate::session_write::message_source::{MessageContext, declared_source};

const ROUTES: &[(&str,&str)] = &[
    ("/api/sessions/{name}/then","PUT"),("/api/sessions/{name}/then","DELETE"),
    ("/api/sessions/{name}/loop","POST"),("/api/sessions/{name}/loop","GET"),("/api/sessions/{name}/loop","DELETE"),
    ("/api/sessions/{name}/loop/refine","POST"),("/api/sessions/{name}/loop/resolve","POST"),
];
pub fn owns_path(raw:&str)->bool {
    let family=|tail:&str|tail=="loop" || tail.starts_with("loop/") || tail=="then" || tail.starts_with("then/");
    let path=percent_decode_str(raw).decode_utf8_lossy();
    if path.strip_prefix("/api/sessions/").and_then(|rest|rest.split_once('/')).is_some_and(|(_,tail)|family(tail)){return true;}
    // Uma barra escapada no nome invalida a rota, mas o 404 dessa família continua no Rust.
    let mut parts=raw.splitn(5,'/');
    let Some("")=parts.next() else{return false;};
    let (Some(api),Some(sessions),Some(_name),Some(tail))=(parts.next(),parts.next(),parts.next(),parts.next()) else{return false;};
    percent_decode_str(api).decode_utf8_lossy()=="api" && percent_decode_str(sessions).decode_utf8_lossy()=="sessions" && family(&percent_decode_str(tail).decode_utf8_lossy())
}

fn schema_name(op:Op)->Option<&'static str> {
    match op {Op::ThenSet=>Some("ThenLinkBody"),Op::Create=>Some("LoopCreate"),Op::Refine=>Some("LoopRefine"),Op::Resolve=>Some("LoopResolve"),_=>None}
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op { ThenSet, ThenClear, Create, Get, Stop, Refine, Resolve }

/// A rota pelo caminho (segmento do nome escapado) e o método.
pub fn op(method: &Method, path: &str) -> Option<(String, Op)> {
    let decoded=percent_decode_str(path).decode_utf8_lossy();
    let rest = decoded.strip_prefix("/api/sessions/")?;
    let (seg, tail) = rest.split_once('/')?;
    if seg.is_empty() { return None; }
    let op = match (method.as_str(), tail) {
        ("PUT", "then") => Op::ThenSet,
        ("DELETE", "then") => Op::ThenClear,
        ("POST", "loop") => Op::Create,
        ("GET", "loop") => Op::Get,
        ("DELETE", "loop") => Op::Stop,
        ("POST", "loop/refine") => Op::Refine,
        ("POST", "loop/resolve") => Op::Resolve,
        _ => return None,
    };
    Some((seg.to_owned(), op))
}

pub(crate) fn matches(method: &Method, path: &str) -> bool { op(method, path).is_some() }

/// O que as rotas pedem ao servidor; o teste troca tudo (inclusive o aviso no celular).
pub trait Backend: Send + Sync {
    fn store(&self) -> Store;
    fn now(&self) -> f64;
    fn automations(&self) -> Result<bool, &'static str>;
    /// A linha da sessão; `Err` é a resposta da lista indisponível.
    fn row<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Option<SessionRow>, (StatusCode, Value)>>;
    fn current_row<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Option<SessionRow>, Reply>>;
    fn exists<'a>(&'a self, name: &'a str) -> BoxFuture<'a, bool>;
    /// Branch da worktree onde o agente da sessão trabalha.
    fn branch(&self, row: &SessionRow) -> Option<String>;
    /// Na fila da sessão, esperando a vez; o id da entrada ou `(código, mensagem)`.
    fn append<'a>(&'a self, name: &'a str, text: &'a str) -> BoxFuture<'a, Result<String, (String, String)>>;
    /// O re-prompt não responde ao pedido que a sessão fez ao dono.
    fn note_reprompt<'a>(&'a self, _name: &'a str, _text: &'a str) -> BoxFuture<'a, ()> { Box::pin(async {}) }
    fn drain<'a>(&'a self, name: &'a str) -> BoxFuture<'a, ()>;
    fn notify(&self, name: &str, status: &str, reason: &str);
    fn refine<'a>(&'a self, goal: &'a str, check_cmd: Option<&'a str>) -> BoxFuture<'a, Result<String, String>>;
}

/// O tique visto pelas rotas: só o relógio, o aviso e a entrega do re-prompt.
struct RouteEnv<'a> { b: &'a dyn Backend, name: &'a str, reprompt: Option<(&'a AppState, MessageContext, bool)> }

impl tick::Env for RouteEnv<'_> {
    fn now(&self) -> f64 { self.b.now() }
    fn automations(&self) -> Result<bool, &'static str> { self.b.automations() }
    fn branch(&self) -> Option<String> { None }
    fn entry_delivered(&self, _id: Option<String>) -> BoxFuture<'_, Option<bool>> { Box::pin(async { None }) }
    fn run_check(&self, _cmd: String) -> BoxFuture<'_, (i64, String)> { Box::pin(async { (super::check::UNRUNNABLE, String::new()) }) }
    fn last_assistant(&self) -> BoxFuture<'_, Option<String>> { Box::pin(async { None }) }
    fn enqueue(&self, text: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            self.b.note_reprompt(self.name, &text).await;
            self.b.append(self.name, &text).await.map_err(|(code, _)| code)?;
            if let Some((st, message, terminal)) = self.reprompt {
                message.accepted(st, "claude", terminal, false);
            }
            self.b.drain(self.name).await;
            Ok(())
        })
    }
    fn notify(&self, status: &str, reason: &str) { self.b.notify(self.name, status, reason); }
}

type Reply = (StatusCode, Value);

fn refused(status: StatusCode, code: &str, msg: &str, params: Value) -> Reply { (status, detail_body(code, msg, params)) }

fn unprocessable(msg: &str) -> Reply {
    (StatusCode::UNPROCESSABLE_ENTITY, json!({"detail": [{"type": "value_error", "loc": ["body"], "msg": msg, "input": null}]}))
}

fn config_failed(code: &'static str) -> Reply {
    refused(StatusCode::SERVICE_UNAVAILABLE, code, "a configuração das automações está inválida", json!({}))
}

fn unwritable(e: std::io::Error) -> Reply {
    if let Some(error) = e.get_ref().and_then(|error| error.downcast_ref::<super::ConfigFailure>()) {
        return config_failed(error.0);
    }
    tracing::error!(code = "loop_store_unwritable", kind = ?e.kind(), "loop: sidecar não gravou");
    refused(StatusCode::INTERNAL_SERVER_ERROR, "loop_store_unwritable", "o estado do loop não pôde ser gravado", json!({}))
}

/// Corpo estrito (`_StrictBody`): objeto JSON só com as chaves conhecidas.
fn object(bytes: &[u8], allowed: &[&str]) -> Result<Map<String, Value>, Reply> {
    let schema=match allowed {
        ["target","text"]=>"ThenLinkBody",
        ["goal","check_cmd","max_iters","require_branch"]=>"LoopCreate",
        ["goal","check_cmd"]=>"LoopRefine",
        ["accept"]=>"LoopResolve",
        _=>unreachable!("formulário de loop conhecido"),
    };
    let parsed=crate::orchestration::body::parse(bytes)?;
    let normalized=crate::login_guests::schema::validate(schema,&parsed);
    crate::orchestration::codec::discard(parsed);
    match normalized {
        Ok(Value::Object(m))=>Ok(m),
        Ok(value)=>{crate::orchestration::codec::discard(value);unreachable!("schema retorna objeto")},
        Err(failure)=>{
            if crate::orchestration::codec::contains_surrogate(&failure.body) || crate::orchestration::codec::contains_nonfinite(&failure.body) {
                crate::orchestration::codec::discard(failure.body);
                Err((StatusCode::INTERNAL_SERVER_ERROR,Value::String("Internal Server Error".into())))
            } else {Err((StatusCode::from_u16(failure.status).unwrap(),failure.body))}
        }
    }
}

fn text(m: &Map<String, Value>, key: &str, max: Option<usize>) -> Result<String, Reply> {
    let s = m.get(key).and_then(Value::as_str).ok_or_else(|| unprocessable(&format!("{key}: Input should be a valid string")))?;
    let n = s.chars().count();
    if n < 1 { return Err(unprocessable(&format!("{key}: String should have at least 1 character"))); }
    if max.is_some_and(|max| n > max) { return Err(unprocessable(&format!("{key}: String should have at most {} characters", max.unwrap()))); }
    Ok(s.to_owned())
}

fn optional_text(m: &Map<String, Value>, key: &str) -> Result<Option<String>, Reply> {
    match m.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        _ => Err(unprocessable(&format!("{key}: Input should be a valid string"))),
    }
}

fn boolean(m: &Map<String, Value>, key: &str, default: Option<bool>) -> Result<bool, Reply> {
    match (m.get(key), default) {
        (None, Some(d)) => Ok(d),
        (Some(Value::Bool(b)), _) => Ok(*b),
        _ => Err(unprocessable(&format!("{key}: Input should be a valid boolean"))),
    }
}

fn public_loop(mut d: Option<Loop>) -> Option<Loop> {
    if let Some(d) = &mut d { d.remove("owner_initiated"); }
    d
}

fn loop_reply(d: Option<Loop>) -> Reply { (StatusCode::OK, json!({"loop": public_loop(d)})) }

/// Uma rota já autorizada e com a trava de transferência (menos o `GET`).
pub async fn handle(b: &dyn Backend, name: &str, op: Op, body: &[u8]) -> Reply {
    handle_request(b, name, op, body, None).await
}

async fn handle_request(b: &dyn Backend, name: &str, op: Op, body: &[u8], owner: Option<&AppState>) -> Reply {
    match op {
        Op::Get => get(b, name).await,
        Op::ThenClear => match b.store().clear_chain(name) {
            Ok(()) => (StatusCode::OK, json!({"ok": true})),
            Err(e) => unwritable(e),
        },
        Op::ThenSet => then_set(b, name, body).await.unwrap_or_else(|r| r),
        Op::Create => create(b, name, body, owner).await.unwrap_or_else(|r| r),
        Op::Stop => stop(b, name).await.unwrap_or_else(|r| r),
        Op::Resolve => resolve(b, name, body, owner).await.unwrap_or_else(|r| r),
        Op::Refine => refine(b, body).await.unwrap_or_else(|r| r),
    }
}

async fn get(b: &dyn Backend, name: &str) -> Reply {
    let row = match b.row(name).await { Ok(row) => row, Err(r) => return r };
    let suggestions = match row.and_then(|r| r.cwd).filter(|c| !c.is_empty()) {
        Some(cwd) => tokio::task::spawn_blocking(move || suggest_checks(std::path::Path::new(&cwd))).await.unwrap_or_default(),
        None => Vec::new(),
    };
    (StatusCode::OK, json!({"loop": public_loop(b.store().get(name)), "suggestions": suggestions}))
}

async fn then_set(b: &dyn Backend, name: &str, body: &[u8]) -> Result<Reply, Reply> {
    let m = object(body, &["target", "text"])?;
    let (target, text) = (text(&m, "target", None)?, text(&m, "text", None)?);
    if target == name {
        return Err(refused(StatusCode::BAD_REQUEST, "erro_encadeamento_proprio", "sessao nao pode encadear pra si mesma", json!({})));
    }
    if !b.exists(&target).await {
        return Err(refused(StatusCode::NOT_FOUND, "erro_sessao_inexistente", "sessao alvo nao encontrada", json!({})));
    }
    b.store().set_chain(name, &target, &text).map_err(unwritable)?;
    Ok((StatusCode::OK, json!({"ok": true})))
}

async fn create(b: &dyn Backend, name: &str, body: &[u8], owner: Option<&AppState>) -> Result<Reply, Reply> {
    let m = object(body, &["goal", "check_cmd", "max_iters", "require_branch"])?;
    let goal = text(&m, "goal", None)?;
    let check_cmd = optional_text(&m, "check_cmd")?;
    let max_iters = match m.get("max_iters") {
        None => 10,
        Some(v) => v.as_i64().ok_or_else(|| unprocessable("max_iters: Input should be a valid integer"))?,
    };
    if !(1..=100).contains(&max_iters) { return Err(unprocessable("max_iters: Input should be between 1 and 100")); }
    let require_branch = boolean(&m, "require_branch", Some(true))?;
    let Some(row) = b.current_row(name).await? else {
        return Err(refused(StatusCode::NOT_FOUND, "erro_sessao_inexistente", "sessão não encontrada", json!({})));
    };
    // Sem fim de turno o tique nunca dispara: o loop ficaria rodando mudo.
    if row.provider != "claude" {
        return Err(refused(StatusCode::CONFLICT, "erro_loop_provider_invalido", "loop runner só suporta sessões claude", json!({})));
    }
    if !b.automations().map_err(config_failed)? {
        return Err(refused(StatusCode::CONFLICT, "erro_automacoes_desligadas", "automações desligadas (kill-switch)", json!({})));
    }
    let store = b.store();
    {
        let _one = store::lock(name).await;
        if store.get(name).is_some_and(|d| is_active(&d)) {
            return Err(refused(StatusCode::CONFLICT, "erro_loop_ja_ativo", "já existe um loop ativo nesta sessão", json!({})));
        }
        if let Some(br) = b.branch(&row).filter(|b| b == "main" || b == "master") && require_branch {
            return Err(refused(StatusCode::CONFLICT, "erro_loop_branch_invalida",
                &format!("sessão está na branch {br} — crie uma branch ou desligue 'exigir branch'"), json!({"br": br})));
        }
        let mut d = store::new_loop(&goal, check_cmd.as_deref(), max_iters, require_branch, b.now());
        let entry = b.append(name, &goal).await.map_err(|(code, msg)| refused(StatusCode::SERVICE_UNAVAILABLE, &code, &msg, json!({})))?;
        if let Some(st) = owner {
            MessageContext::current().accepted(st, &row.provider, !row.headless, false);
            d.insert("owner_initiated".into(), true.into());
        }
        d.insert("goal_entry_id".into(), json!(entry));
        store.set(name, &d).map_err(unwritable)?;
    }
    b.drain(name).await;
    Ok(loop_reply(store.get(name)))
}

async fn stop(b: &dyn Backend, name: &str) -> Result<Reply, Reply> {
    let store = b.store();
    let _one = store::lock(name).await;
    if store.get(name).is_none() {
        return Err(refused(StatusCode::NOT_FOUND, "erro_loop_inexistente", "nenhum loop nesta sessão", json!({})));
    }
    let d = tick::end(&store, name, "stopped", "parado pelo usuário", &RouteEnv { b, name, reprompt: None }).map_err(unwritable)?;
    Ok(loop_reply(d))
}

async fn resolve(b: &dyn Backend, name: &str, body: &[u8], owner: Option<&AppState>) -> Result<Reply, Reply> {
    let m = object(body, &["accept"])?;
    let accept = boolean(&m, "accept", None)?;
    let (store, mut env) = (b.store(), RouteEnv { b, name, reprompt: None });
    let _one = store::lock(name).await;
    let Some(mut d) = store.get(name).filter(|d| status(d) == "done_claimed") else {
        return Err(refused(StatusCode::CONFLICT, "erro_loop_estado_errado", "loop não está aguardando confirmação", json!({})));
    };
    if accept { return Ok(loop_reply(tick::end(&store, name, "done", "confirmado pronto", &env).map_err(unwritable)?)); }
    let row = b.current_row(name).await?;
    if row.as_ref().is_some_and(|r| r.provider != "claude") {
        return Err(refused(StatusCode::CONFLICT, "erro_loop_provider_invalido", "loop runner só suporta sessões claude", json!({})));
    }
    if owner.is_none() { d.remove("owner_initiated"); }
    d.insert("status".into(), json!("running"));
    store.set(name, &d).map_err(unwritable)?;
    let max = store::int(&d, "max_iters");
    if store::int(&d, "iter") + 1 > max {
        return Ok(loop_reply(tick::end(&store, name, "exhausted", &format!("esgotou {max} iterações"), &env).map_err(unwritable)?));
    }
    let Some(row) = row.filter(|r| r.jsonl.is_some()) else {
        tick::end(&store, name, "failed", "sessão morta", &env).map_err(unwritable)?;
        return Ok(loop_reply(store.get(name)));
    };
    env.reprompt = owner.map(|st| (st, super::reprompt_message(st, &d), !row.headless));
    let after = tick::reprompt(&store, name, d, "conclusão rejeitada pelo usuário", None, &env).await.map_err(unwritable)?;
    Ok(loop_reply(after))
}

async fn refine(b: &dyn Backend, body: &[u8]) -> Result<Reply, Reply> {
    let m = object(body, &["goal", "check_cmd"])?;
    let goal = text(&m, "goal", Some(super::refine::GOAL_MAX))?;
    let check_cmd = optional_text(&m, "check_cmd")?;
    if !b.automations().map_err(config_failed)? {
        return Err(refused(StatusCode::CONFLICT, "erro_automacoes_desligadas", "automações desligadas (kill-switch)", json!({})));
    }
    match b.refine(&goal, check_cmd.as_deref()).await {
        Ok(goal) => Ok((StatusCode::OK, json!({"goal": goal}))),
        Err(msg) => {
            // `msg` leva a saída do `claude -p`: fora do relatório.
            tracing::warn!(code = "loop_refine_failed", output = %msg, "loop/refine falhou");
            Err((StatusCode::BAD_GATEWAY, json!({"detail": msg})))
        }
    }
}

/// Comandos de conferência que o projeto já tem, um argv cada (sem `&&`: não há shell).
pub fn suggest_checks(cwd: &std::path::Path) -> Vec<String> {
    let mut out = Vec::new();
    let package = cwd.join("package.json");
    if package.is_file() {
        let Ok(Ok(v)) = std::fs::read(&package).map(|raw| serde_json::from_slice::<Value>(&raw)) else { return out };
        match v.get("scripts") {
            Some(Value::Object(scripts)) => out.extend(["check", "test", "lint"].iter().filter(|s| scripts.contains_key(**s)).map(|s| format!("npm run {s}"))),
            // `in` do Python numa lista procura o item.
            Some(Value::Array(items)) => out.extend(["check", "test", "lint"].iter().filter(|s| items.iter().any(|i| i == **s)).map(|s| format!("npm run {s}"))),
            Some(Value::String(text)) => out.extend(["check", "test", "lint"].iter().filter(|s| text.contains(**s)).map(|s| format!("npm run {s}"))),
            _ => {}
        }
    }
    if cwd.join("pyproject.toml").is_file() || cwd.join("pytest.ini").is_file() { out.push("uv run pytest -x -q".into()); }
    if cwd.join("Cargo.toml").is_file() { out.push("cargo test".into()); }
    if cwd.join("go.mod").is_file() { out.push("go test ./...".into()); }
    out.truncate(4);
    out
}

/// O servidor de verdade.
pub struct Live<'a> { pub st: Arc<AppState>, pass: Option<&'a crate::runtime::ingress::IngressPass>, guest: bool }

impl Backend for Live<'_> {
    fn store(&self) -> Store { super::store(&self.st) }
    fn now(&self) -> f64 { crate::nav_requests::now() }
    fn automations(&self) -> Result<bool, &'static str> { super::automations(&self.st) }
    fn row<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Option<SessionRow>, Reply>> {
        Box::pin(async move {
            match tokio::time::timeout(crate::locate::LOCATE_TIMEOUT, self.st.list.find_row(name)).await {
                Ok(Ok(row)) => Ok(row),
                Ok(Err(e)) => Err(refused(StatusCode::SERVICE_UNAVAILABLE, e.code, e.detail, json!({}))),
                Err(_) => Err(refused(StatusCode::SERVICE_UNAVAILABLE, "locate_timeout", "a lista de sessões não respondeu a tempo", json!({}))),
            }
        })
    }
    fn current_row<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Option<SessionRow>, Reply>> {
        Box::pin(async move {
            match tokio::time::timeout(crate::locate::LOCATE_TIMEOUT, super::fresh_row(&self.st, name)).await {
                Ok(Ok(row)) => Ok(row),
                Ok(Err(e)) => Err(refused(StatusCode::SERVICE_UNAVAILABLE, e.code, e.detail, json!({}))),
                Err(_) => Err(refused(StatusCode::SERVICE_UNAVAILABLE, "locate_timeout", "a lista de sessões não respondeu a tempo", json!({}))),
            }
        })
    }
    fn exists<'a>(&'a self, name: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async move {
            let home = self.st.list.env().dirs.as_ref().map(|d| d.home.clone()).or_else(std::env::home_dir).unwrap_or_default();
            crate::mcp::identity::exists(&crate::mcp::identity::Local { home: &home, mux: &self.st.list.env().mux }, name).await
        })
    }
    fn branch(&self, row: &SessionRow) -> Option<String> { super::branch(row) }
    fn note_reprompt<'a>(&'a self, name: &'a str, text: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(crate::owner_ask::guest_wrote(&self.st, name, Some(text), crate::state::monitor::wall_now()))
    }
    fn append<'a>(&'a self, name: &'a str, text: &'a str) -> BoxFuture<'a, Result<String, (String, String)>> {
        Box::pin(async move {
            if self.guest { crate::owner_ask::guest_wrote(&self.st, name, Some(text), crate::state::monitor::wall_now()).await; }
            let result = match self.pass {
                Some(pass) => super::append_entered(&self.st, name, text, pass).await,
                None => super::append(&self.st, name, text).await,
            };
            result.map_err(|e| (e.code, e.message))
        })
    }
    fn drain<'a>(&'a self, name: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if let Some(pass) = self.pass {
                if let Some(runtime) = self.st.state.runtime.get() && let Err(error) = runtime.drain_entered(name, pass).await {
                    tracing::warn!(session = name, code = %error.code, "loop: drain falhou; a entrada fica na fila");
                }
            } else { super::drain(&self.st, name).await; }
        })
    }
    fn notify(&self, name: &str, status: &str, reason: &str) { super::notify(&self.st, name, status, reason); }
    fn refine<'a>(&'a self, goal: &'a str, check_cmd: Option<&'a str>) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            let bridge = crate::accounts::http::bridge(&self.st).ok();
            let cli = crate::claude_p::Cli { accounts: self.st.accounts.clone(), bridge };
            super::refine::refine(goal, check_cmd, &cli).await
        })
    }
}

fn http_response(status:StatusCode, body:Value)->Response {
    if status==StatusCode::INTERNAL_SERVER_ERROR && body.as_str()==Some("Internal Server Error") {
        crate::orchestration::codec::discard(body);
        return crate::http_cors::internal_error();
    }
    let persistence_error=status==StatusCode::INTERNAL_SERVER_ERROR && body["detail"]["code"]=="loop_store_unwritable";
    let mut response=crate::http_cors::json_guarded(status,body);
    // A falha de disco saía pelo middleware externo do Python, sem cabeçalhos CORS.
    if persistence_error {response.extensions_mut().insert(crate::http_cors::UnhandledServerError);}
    response
}
fn parsing_failed()->Response {
    http_response(StatusCode::BAD_REQUEST,json!({"detail":"There was an error parsing the body"}))
}

/// O porteiro já delimitou o convidado; o handler mantém a autorização sem elevar sua identidade.
pub async fn route(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    if let Some(response)=crate::http_cors::preflight(req.method(),req.headers()){return response;}
    let headers=req.headers().clone();let method=req.method().clone();
    let mut response=admit(&st,peer,req).await;
    crate::http_cors::apply(&headers,&mut response);
    crate::http_route_response::suppress_head(&method,&mut response);
    response
}
// A CLI antiga também usa o token do dono em sessões de convidados.
fn loop_owner(source: Option<hangar_telemetry::events::MessageSource>, private: impl FnOnce() -> bool) -> bool {
    match source {
        None => false,
        Some(hangar_telemetry::events::MessageSource::Unknown) => private(),
        Some(_) => true,
    }
}

async fn admit(st:&Arc<AppState>,peer:SocketAddr,mut req:Request)->Response {
    if let Some(response)=crate::http_body_limit::precheck(req.headers()){return response;}
    let decoded=percent_decode_str(req.uri().path()).decode_utf8_lossy();
    let decision=crate::http_contract::resolve(ROUTES,req.method().as_str(),&decoded);
    let (_,https)=st.cfg.trusted.resolve(peer.ip(),req.headers());
    if let Some(response)=crate::http_route_response::response(&decision,req.method(),req.uri(),req.headers(),https,&st.cfg.listen.to_string()){return response;}
    let Some((name,operation))=op(req.method(),req.uri().path()) else{return http_response(StatusCode::NOT_FOUND,json!({"detail":"Not Found"}));};
    let epoch = crate::telemetry_hooks::message_epoch(st.counting());
    // FastAPI lê a sintaxe JSON antes das dependências; o schema vem depois delas.
    if schema_name(operation).is_some() && crate::http_body_input::is_json(req.headers()) {
        let (parts,body)=req.into_parts();
        let bytes=match to_bytes(body,crate::http_body_limit::MAX_BYTES).await {Ok(bytes)=>bytes,Err(_)=>return parsing_failed()};
        match crate::orchestration::body::parse(&bytes) {
            Ok(value)=>crate::orchestration::codec::discard(value),
            Err((status,body))=>return http_response(status,body),
        }
        req=Request::from_parts(parts,axum::body::Body::from(bytes));
    }
    let (_,caller)=match crate::routes::who(st,peer,&req).await {Ok(value)=>value,Err(error)=>return crate::auth::unavailable(error)};
    let owner = matches!(operation, Op::Create | Op::Resolve)
        && matches!(&caller, Some(crate::share::caller::Caller::Owner))
        && crate::telemetry_hooks::eligible_request(&req)
        && loop_owner(declared_source(req.headers()), || crate::telemetry_hooks::terminal::owner_in(st, &name));
    match caller {
        Some(caller) if caller.can(&name,req.method())=>{},
        Some(_)=>return StatusCode::FORBIDDEN.into_response(),
        None=>if let Err(response)=crate::routes::owner_gate(st,peer,&req).await{return response;},
    }
    MessageContext::request(st, &req, owner).since(epoch).scope(serve(st, req, owner)).await
}
async fn serve(st: &Arc<AppState>, req: Request, owner: bool) -> Response {
    let Some((name, operation)) = op(req.method(), req.uri().path()) else {
        return http_response(StatusCode::NOT_FOUND, json!({"detail": "Not Found"}));
    };
    let guest = crate::telemetry_routes::guest(&req);
    let pass = if operation == Op::Get { None } else {
        match crate::plans::routes::enter(st, &name).await { Ok(p) => p, Err(r) => return r }
    };
    let schema=schema_name(operation);
    let json_body=crate::http_body_input::is_json(req.headers());
    let bytes=if schema.is_some() {
        match to_bytes(req.into_body(),crate::http_body_limit::MAX_BYTES).await {Ok(bytes)=>bytes,Err(_)=>return parsing_failed()}
    } else {axum::body::Bytes::new()};
    if let Some(schema)=schema && !json_body && !bytes.is_empty() {
        let Ok(text)=std::str::from_utf8(&bytes) else{return http_response(StatusCode::INTERNAL_SERVER_ERROR,Value::String("Internal Server Error".into()));};
        let error=crate::login_guests::schema::validate(schema,&Value::String(text.into())).unwrap_err();
        return http_response(StatusCode::from_u16(error.status).unwrap(),error.body);
    }
    let (status, body) = handle_request(&Live { st: st.clone(), pass: pass.as_ref(), guest }, &name, operation, &bytes, owner.then_some(st.as_ref())).await;
    http_response(status, body)
}

#[cfg(test)]
mod tests;
