// crates/hangar-server/src/subagents.rs
//! `GET /api/sessions/{name}/subagents[/{agent_id}]`: os subagentes da conversa que o Rust escolheu
//! para a sessão (a da lista, ou a que o hub confirmou), nunca "o transcript mais novo do cwd".
//! Portado de backend/app/subagents.py, com o mesmo JSON nos três layouts:
//!   Claude `<transcript sem .jsonl>/subagents/agent-<id>.jsonl` (+ `.meta.json`),
//!   Kimi   `<sessão>/agents/<id>/wire.jsonl` ao lado do `agents/main/wire.jsonl`,
//!   Pi     `<transcript sem .jsonl>/<taskId>/run-<n>/session.jsonl` (só o run mais alto).
//!   OpenCode o formato do Claude, gravado por `runtime/opencode_link/children.rs`,
//!   Codex  rollouts da mesma conta com `parent_thread_id` igual à conversa principal.
pub use hangar_runtime::subagents::{codex, lives, read};
use lives::{headless_lives, merge_lives};
use read::*;

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{ConnectInfo, Path as UrlPath, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use hangar_api::session::SessionRow;
use serde_json::{Map, Value, json};

use crate::interactions::InteractionBinding;
use crate::plugin::{AgentLife, AgentSend, AgentState};
use crate::routes::{AppState, cors, gate, maybe_gzip_async, pass, route_failed};
use crate::side::Binding;

const LOOKUP_TIMEOUT: Duration = Duration::from_secs(10);

// ── rotas ─────────────────────────────────────────────────────────────────────

pub async fn public(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (fwd, owner) = match gate(&st, peer, &req).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    let target = target_of(req.uri().path()).filter(|(name, _)| owner || crate::login_guests::gate::sees(&req, name));
    let Some(target) = target else { return pass(&st, req, &fwd).await };
    serve(&st, target, req.uri().query(), req.headers()).await
}

/// `(sessão, subagente)` de `/api/sessions/{name}/subagents[/{id}]`, já decodificado.
fn target_of(path: &str) -> Option<(String, Option<String>)> {
    let decoded = percent_encoding::percent_decode_str(path).decode_utf8().ok()?;
    let (name, tail) = decoded.strip_prefix("/api/sessions/")?.split_once('/')?;
    if name.is_empty() {
        return None;
    }
    match tail.strip_prefix("subagents") {
        Some("") => Some((name.to_owned(), None)),
        Some(rest) => rest.strip_prefix('/').filter(|id| !id.is_empty() && !id.contains('/')).map(|id| (name.to_owned(), Some(id.to_owned()))),
        None => None,
    }
}

fn reply(status: StatusCode, body: Value, req: &HeaderMap) -> Response {
    let mut resp = (status, [(header::CONTENT_TYPE, "application/json")], body.to_string()).into_response();
    cors(req, resp.headers_mut());
    resp
}

/// Pedida de novo a cada poucos segundos: sai comprimida para quem aceita, como a lista e o histórico.
async fn shown_reply(body: Value, req: &HeaderMap) -> Response {
    let mut resp = Response::new(Body::empty());
    resp.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    let body = maybe_gzip_async(req, resp.headers_mut(), body.to_string().into_bytes()).await;
    *resp.body_mut() = Body::from(body);
    cors(req, resp.headers_mut());
    resp
}

fn refusal(status: StatusCode, code: &str, msg: &str, req: &HeaderMap) -> Response {
    reply(status, json!({"detail": {"code": code, "params": {}, "msg": msg}}), req)
}

/// Ponte viva, mas o plugin carregado na abertura da sessão não declara `agent_message`.
const OLD_PLUGIN: &str = "erro_subagente_mensagem_plugin_antigo";
const NO_PLUGIN: &str = "erro_subagente_mensagem_sem_plugin";
/// O vínculo ou a memória do plugin não puderam ser lidos: o estado é desconhecido, não "sem sinal".
const STATE_UNAVAILABLE: &str = "erro_subagente_estado_indisponivel";
const STALE_BINDING: &str = "erro_subagente_mensagem_vinculo_desatualizado";
const CODEX_MESSAGE_UNAVAILABLE: &str = "erro_subagente_mensagem_codex_indisponivel";
const MESSAGE_BODY_MAX: usize = 64 * 1024;

/// O vínculo do plugin desta sessão, só se ele for da mesma conversa listada; `Ok(None)` = vínculo de outra conversa.
/// Erro = o vínculo não pôde ser lido (o código de quem falhou).
async fn plugin_binding(st: &AppState, name: &str, jsonl: &Path) -> Result<Option<InteractionBinding>, String> {
    let registry = st.state.runtime.get().ok_or_else(|| "runtime_unavailable".to_owned())?;
    let binding = registry.interaction_binding_readonly(name).await.map_err(|e| e.code)?;
    Ok((jsonl.file_stem().is_some_and(|stem| stem.to_string_lossy() == binding.conversation)).then_some(binding))
}

/// Um aviso por sessão e código, não um a cada consulta da lista.
fn warn_once(name: &str, code: &str) {
    static SEEN: LazyLock<std::sync::Mutex<std::collections::HashSet<(String, String)>>> = LazyLock::new(Default::default);
    // ponytail: conjunto sem teto; cresce com sessões × códigos distintos, poucos por processo.
    if SEEN.lock().is_ok_and(|mut seen| seen.insert((name.to_owned(), code.to_owned()))) {
        tracing::warn!(session = %name, code, "estado dos subagentes indisponível");
    }
}

/// O que a sessão diz sobre mandar texto a subagentes, antes de olhar o plugin. Claude sem terminal também carrega o
/// plugin (`--plugin-dir` em todo modo) e o `$.session.send` retoma o subagente no `claude -p`. O OpenCode recebe pela
/// própria API.
fn message_blocked(provider: &str) -> Option<&'static str> {
    (!matches!(provider, "claude" | "opencode")).then_some(NO_PLUGIN)
}

/// Por que o plugin desta conversa não entrega a subagentes: sem ponte viva, ou plugin antigo sem o modo.
fn plugin_block(st: &AppState, binding: &InteractionBinding) -> Option<&'static str> {
    if !st.plugin.alive(binding, std::time::Instant::now()).unwrap_or(false) { return Some(NO_PLUGIN); }
    if !st.plugin.can_message_agents(binding, std::time::Instant::now()) { return Some(OLD_PLUGIN); }
    None
}

/// `state`, `endedAt`, `canMessage` e `messageBlocked` de um item. No Claude com terminal o estado é o
/// sinal do plugin (null sem sinal); Kimi e Pi dizem sozinhos que acabaram (`finished`).
fn decorate(a: &mut Map<String, Value>, life: Option<&AgentLife>, blocked: Option<&str>, problem: Option<&str>) {
    let instant = |t: Option<&str>| t.and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok());
    let file_state = a.get("state").and_then(Value::as_str);
    let file_ended = instant(a.get("endedAt").and_then(Value::as_str));
    let file_end_wins = |life: &AgentLife| {
        if life.state != AgentState::Running { return false; }
        let times = file_ended.zip(instant(life.since.as_deref()));
        match file_state {
            Some("failed") => times.is_some_and(|(ended, since)| ended > since),
            Some("finished") => times.is_none_or(|(ended, since)| ended >= since),
            _ => false,
        }
    };
    let (state, ended) = match (life, a.get("finished").and_then(Value::as_bool)) {
        (Some(life), _) if file_end_wins(life) =>
            (json!(file_state), a.get("endedAt").cloned().unwrap_or(Value::Null)),
        (Some(life), _) => (json!(life.state), json!(life.ended_at)),
        (None, Some(true)) => (
            if file_state == Some("failed") { json!("failed") } else { json!("finished") },
            a.get("endedAt").filter(|v| v.as_str().is_some_and(|t| !t.is_empty()))
                .or_else(|| a.get("updatedAt").filter(|v| v.as_str().is_some_and(|t| !t.is_empty())))
                .cloned().unwrap_or(Value::Null),
        ),
        (None, Some(false)) => (json!("running"), Value::Null),
        (None, None) => (a.get("state").cloned().unwrap_or(Value::Null), a.get("endedAt").cloned().unwrap_or(Value::Null)),
    };
    a.insert("state".into(), state);
    a.insert("endedAt".into(), ended);
    a.insert("canMessage".into(), json!(blocked.is_none()));
    a.insert("messageBlocked".into(), json!(blocked));
    if let Some(problem) = problem { a.insert("problema".into(), json!(problem)); }
}

/// Subagentes em processo do pai morrem quando a sessão morre ou reinicia em outra vida: não podem seguir
/// como `running` nem sem estado.
fn finalize_orphaned_state(
    a: &mut Map<String, Value>,
    provider: &str,
    parent_dead: bool,
    claude_birth: Option<f64>,
    life: Option<&AgentLife>,
) {
    if matches!(a.get("state").and_then(Value::as_str), Some("finished" | "failed")) { return; }
    let from_prior_life = provider == "claude"
        && claude_birth.is_some_and(|born| num(a, "mtime") > 0.0 && num(a, "mtime") < born - 2.0)
        && !matches!(life.map(|l| l.state), Some(AgentState::Running));
    if !parent_dead && !from_prior_life { return; }
    a.insert("state".into(), json!("failed"));
    if a.get("endedAt").is_none_or(|v| v.is_null() || v.as_str().is_some_and(str::is_empty)) {
        let fallback = a.get("updatedAt").filter(|v| v.as_str().is_some_and(|t| !t.is_empty())).cloned()
            .unwrap_or_else(|| {
                let mt = num(a, "mtime");
                if mt > 0.0 { json!(ms_iso(Some(&json!(mt * 1000.0)))) } else { Value::Null }
            });
        a.insert("endedAt".into(), fallback);
    }
}

/// O fim que o arquivo do agente mostrou por cima de um Running do plugin (`.meta.json` de agente lançado por script, que
/// não avisa o fim): estado e instante em ms, para gravar no plugin. A lista conta pela memória e não relê arquivo.
/// Lido logo depois do `decorate`: o fim deduzido por `finalize_orphaned_state` não é prova e não vai ao plugin.
fn file_end(id: &str, life: Option<&AgentLife>, shown: &Map<String, Value>) -> Option<(String, AgentState, i64)> {
    if life.is_none_or(|life| life.state != AgentState::Running) { return None; }
    let state = match shown.get("state").and_then(Value::as_str)? {
        "finished" => AgentState::Finished,
        "failed" => AgentState::Failed,
        _ => return None,
    };
    // Sem o instante não grava: "agora" passaria por cima de uma retomada que o plugin acabou de registrar.
    let at = shown.get("endedAt").and_then(Value::as_str).and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())?;
    Some((id.to_owned(), state, at.timestamp_millis()))
}

/// As filhas na vista do ator do OpenCode; `None` enquanto ele ainda não sabe quem são. Quem fica fora do mapa não roda.
#[derive(Default)]
struct OpenCodeFamily(Option<Map<String, Value>>);

impl OpenCodeFamily {
    fn of(view: &Value) -> Self {
        // Parada, e não abrindo, a conversa não tem ninguém rodando.
        let stopped = view["ready"] != true && view["iniciando"] != true;
        Self(view["subagents"].as_object().cloned().or_else(|| stopped.then(Map::new)))
    }

    /// O OpenCode é quem sabe: rodando, o fim que o arquivo mostra é o de uma resposta anterior.
    fn prepare(&self, a: &mut Map<String, Value>) {
        let Some(child) = a.get("agentId").and_then(Value::as_str).and_then(|id| self.0.as_ref()?.get(id)) else { return };
        if child["state"] == "running" { for key in ["state", "endedAt", "finished"] { a.remove(key); } }
        if child["behind"] == true { a.insert("ilegivel".into(), json!(true)); }
    }
}

async fn serve(st: &AppState, (name, agent): (String, Option<String>), query: Option<&str>, headers: &HeaderMap) -> Response {
    // `events: int = 0` do FastAPI: texto é 422; negativo pede a lista vazia.
    let events = match crate::auth::query_param(query, "events") {
        None => 0,
        Some(v) => match v.parse::<i64>() {
            Ok(n) => n,
            Err(_) => return reply(StatusCode::UNPROCESSABLE_ENTITY, json!({"detail": [{"loc": ["query", "events"], "msg": "events must be an integer"}]}), headers),
        },
    };
    let started = std::time::Instant::now();
    let row = match tokio::time::timeout(LOOKUP_TIMEOUT, row_of(st, &name)).await.unwrap_or(Err("locate_timeout")) {
        Ok(Some(row)) => row,
        Ok(None) => return refusal(StatusCode::NOT_FOUND, "erro_sessao_inexistente", "session or transcript not found", headers),
        Err(code) => {
            // Quem não respondeu (lista, fatos, prazo) e em quanto tempo: o código só diz que caiu.
            st.diag.report_with("rust.subagents_failed", &name, code, crate::routes::INFO_REASON,
                json!({"etapa": "lista_da_sessao", "ms": started.elapsed().as_millis() as u64, "prazo_ms": LOOKUP_TIMEOUT.as_millis() as u64}));
            return route_failed(st, headers, "rust.subagents_failed", &name, code, crate::routes::INFO_REASON);
        }
    };
    let Some((provider, jsonl)) = conversation(&row, st.side.hubs.bound(&name)) else {
        return refusal(StatusCode::CONFLICT, "erro_subagentes_conversa_desconhecida",
            "the session's conversation is not known yet; subagents of another conversation are not shown", headers);
    };
    let mut blocked = message_blocked(&provider);
    let mut lives = HashMap::new();
    let mut codex_status = Value::Null;
    let mut codex_detail = None;
    let mut problem = None;
    // Quem o plugin diz rodando: o fim que só o arquivo mostra volta à memória dele, de onde a lista conta.
    let mut plugin_running = None;
    if provider == "claude" {
        match plugin_binding(st, &name, &jsonl).await {
            Ok(Some(b)) => match st.plugin.agent_lives(&b) {
                Ok(l) => {
                    lives = l;
                    blocked = plugin_block(st, &b);
                    let ids: HashSet<String> = lives.iter().filter(|(_, life)| life.state == AgentState::Running).map(|(id, _)| id.clone()).collect();
                    plugin_running = Some((b, ids));
                }
                // A memória respondeu: o plugin não registrou esta conversa. É ausência lida, não falha.
                Err(e) if e.0 == "erro_interacao_desatualizada" => blocked = Some(NO_PLUGIN),
                Err(e) => problem = Some(e.0.to_owned()),
            },
            Ok(None) => blocked = Some(NO_PLUGIN),
            Err(code) => problem = Some(code),
        }
        if let Some(code) = &problem {
            warn_once(&name, code);
            blocked = Some(STATE_UNAVAILABLE);
        }
    }
    let mut resumed_at = HashMap::new();
    let mut claude_birth = None;
    let parent_dead = row.state == "dead";
    let mut opencode = OpenCodeFamily::default();
    // Claude sem terminal: o stream-json do runtime diz o ciclo de vida e vence o sinal do plugin.
    if provider == "claude" && let Some(runtime) = st.state.runtime.get() {
        claude_birth = runtime.claude_process_birth(&name).await;
        match runtime.claude_subagents(&name).await {
            Some(Ok(map)) => resumed_at = merge_lives(&mut lives, &map),
            Some(Err(e)) => { warn_once(&name, "runtime_subagents_unavailable"); tracing::debug!(session = %name, ?e, "subagentes do runtime"); problem = Some("runtime_subagents_unavailable".into()); }
            None => {}
        }
    }
    if provider == "opencode" && let Some(runtime) = st.state.runtime.get() {
        match runtime.opencode_view(&name).await {
            Some(Ok(view)) => {
                lives = headless_lives(&view["subagents"]);
                opencode = OpenCodeFamily::of(&view);
            }
            Some(Err(error)) => {
                warn_once(&name, "runtime_subagents_unavailable");
                tracing::debug!(session = %name, ?error, "subagentes do OpenCode");
                problem = Some("runtime_subagents_unavailable".into());
            }
            None => opencode = OpenCodeFamily(Some(Map::new())),
        }
    }
    if provider == "codex" {
        blocked = Some(CODEX_MESSAGE_UNAVAILABLE);
        let parent = match codex::parent_thread(&jsonl) {
            Ok(Some(parent)) => parent,
            // Sessão nova antes da primeira mensagem: ainda não há subagente nenhum.
            Ok(None) if agent.is_none() => return reply(StatusCode::OK, json!([]), headers),
            Ok(None) => return refusal(StatusCode::NOT_FOUND, "erro_subagente_inexistente", "subagent not found", headers),
            Err(code) => return route_failed(st, headers, "rust.subagents_failed", &name, code, "a conversa Codex não pôde ser lida"),
        };
        if let Some(id) = &agent {
            let (path, id) = (jsonl.clone(), id.clone());
            codex_detail = match tokio::task::spawn_blocking(move || codex::get_checked(&path, &id, events)).await {
                Ok(Ok(found)) => found,
                Ok(Err(code)) => return route_failed(st, headers, "rust.subagents_failed", &name, code, "a família do subagente Codex não pôde ser lida"),
                Err(error) => {
                    tracing::warn!(session = %name, panic = error.is_panic(), "leitura do subagente Codex caiu");
                    return route_failed(st, headers, "rust.subagents_failed", &name, "subagents_panic", "a leitura dos subagentes caiu no servidor");
                }
            };
        }
        if let Some(runtime) = st.state.runtime.get() {
            match runtime.codex_subagents(&name, &parent).await {
                Some(Ok(map)) => { lives.extend(headless_lives(&map)); codex_status = map; }
                Some(Err(error)) => {
                    warn_once(&name, "runtime_subagents_unavailable");
                    tracing::debug!(session = %name, ?error, "subagentes Codex do runtime");
                    problem = Some("runtime_subagents_unavailable".into());
                }
                None => {}
            }
            if let Some(id) = &agent {
                // Só consulta o filho depois de conferir a família no histórico desta conta.
                if codex_detail.is_some() {
                    match runtime.codex_subagent_status(&name, &parent, id).await {
                        Some(Ok(status)) => {
                            let map = Value::Object(Map::from_iter([(id.clone(), status)]));
                            lives.extend(headless_lives(&map));
                            if !codex_status.is_object() { codex_status = json!({}); }
                            codex_status[id] = map[id].clone();
                        }
                        Some(Err(error)) => { tracing::debug!(session = %name, ?error, "leitura do subagente Codex"); }
                        None => {}
                    }
                }
            }
        }
    }
    let problem = problem.map(|_| STATE_UNAVAILABLE);
    let watched = plugin_running.as_ref().map(|(_, ids)| ids.clone()).unwrap_or_default();
    let done = tokio::task::spawn_blocking(move || {
        let mut ended = Vec::new();
        let mut fill = |mut a: Map<String, Value>| {
            opencode.prepare(&mut a);
            let id = a.get("agentId").and_then(Value::as_str);
            let life = id.and_then(|id| lives.get(id));
            // Um horário antigo do plugin não pode transformar um Running do runtime em falha.
            let resumed = if a.get("state").and_then(Value::as_str) == Some("finished") {
                life.zip(id.and_then(|id| resumed_at.get(id)))
                    .map(|(life, since)| AgentLife { since: Some(since.clone()), ..life.clone() })
            } else { None };
            decorate(&mut a, resumed.as_ref().or(life), blocked, problem);
            if let Some(end) = a.get("agentId").and_then(Value::as_str).filter(|id| watched.contains(*id)).and_then(|id| file_end(id, life, &a)) {
                ended.push(end);
            }
            let gone = parent_dead || (opencode.0.is_some() && life.is_none());
            finalize_orphaned_state(&mut a, &provider, gone, claude_birth, resumed.as_ref().or(life));
            if provider == "codex" {
                let status = a.get("agentId").and_then(Value::as_str).map(|id| &codex_status[id]);
                let can_message = status.is_some_and(|status| status["can_message"] == true);
                a.insert("canMessage".into(), json!(can_message));
                a.insert("messageBlocked".into(), if can_message { Value::Null } else {
                    status.and_then(|status| status.get("message_blocked")).filter(|v| v.is_string()).cloned().unwrap_or_else(|| json!(CODEX_MESSAGE_UNAVAILABLE))
                });
            }
            a
        };
        let shown = match agent {
            None => if provider == "codex" { codex::list_checked(&jsonl).map_err(Some) } else { Ok(list_subagents(&provider, &jsonl)) }
                .map(|rows| json!(rows.into_iter().map(&mut fill).collect::<Vec<_>>())),
            Some(id) => {
                let found = if provider == "codex" { codex_detail } else { get_subagent(&provider, &jsonl, &id, events) };
                found.map(|a| Value::Object(fill(a))).ok_or(None)
            }
        };
        (shown, ended)
    })
    .await;
    let done = done.map(|(shown, ended)| {
        if let Some((binding, _)) = &plugin_running {
            for (id, state, at_ms) in ended {
                match st.plugin.record_agent(binding, &id, state, Some(at_ms), false) {
                    Ok(()) => {}
                    // A conversa trocou de vínculo entre a leitura e a gravação: nada a gravar.
                    Err(error) if error.0 == "erro_interacao_desatualizada" =>
                        tracing::debug!(session = %name, agent = %id, code = error.0, "fim do subagente lido do arquivo não gravado no plugin"),
                    Err(error) => if crate::warn_limit::allow(Some(&name), error.0) {
                        tracing::warn!(session = %name, agent = %id, code = error.0, "fim do subagente lido do arquivo não gravado no plugin");
                    }
                }
            }
        }
        shown
    });
    match done {
        Ok(Ok(v)) => shown_reply(v, headers).await,
        Ok(Err(None)) => refusal(StatusCode::NOT_FOUND, "erro_subagente_inexistente", "subagent not found", headers),
        Ok(Err(Some(code))) => route_failed(st, headers, "rust.subagents_failed", &name, code, "os arquivos dos subagentes Codex não puderam ser lidos"),
        Err(e) => {
            tracing::warn!(session = %name, panic = e.is_panic(), "subagentes no Rust caiu");
            route_failed(st, headers, "rust.subagents_failed", &name, "subagents_panic", "a leitura dos subagentes caiu no servidor")
        }
    }
}

/// `POST /api/sessions/{name}/subagents/{agent_id}/message` `{"text"}`: o plugin do Claude roda o
/// `SendMessage` direto (fila do agente vivo, ou retomada do parado), sem passar pelo modelo pai. O OpenCode
/// recebe o texto na conversa do próprio subagente.
pub async fn message(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>,
    UrlPath((name, agent_id)): UrlPath<(String, String)>, req: Request) -> Response {
    let (fwd, owner) = match gate(&st, peer, &req).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    if !owner && !crate::login_guests::gate::sees(&req, &name) { return pass(&st, req, &fwd).await; }
    let headers = req.headers().clone();
    let invalid = || refusal(StatusCode::UNPROCESSABLE_ENTITY, "erro_corpo_invalido", "body must be {\"text\": non-empty string without control characters}", &headers);
    let Ok(bytes) = axum::body::to_bytes(req.into_body(), MESSAGE_BODY_MAX).await else { return invalid() };
    let Some(text) = serde_json::from_slice::<Value>(&bytes).ok().and_then(|v| v.get("text").and_then(Value::as_str).map(str::to_owned))
        .filter(|t| valid_text(t)) else { return invalid() };
    let started = std::time::Instant::now();
    let row = match tokio::time::timeout(LOOKUP_TIMEOUT, row_of(&st, &name)).await.unwrap_or(Err("locate_timeout")) {
        Ok(Some(row)) => row,
        Ok(None) => return refusal(StatusCode::NOT_FOUND, "erro_sessao_inexistente", "session or transcript not found", &headers),
        Err(code) => {
            st.diag.report_with("rust.subagents_failed", &name, code, crate::routes::INFO_REASON,
                json!({"etapa": "lista_da_sessao_mensagem", "ms": started.elapsed().as_millis() as u64, "prazo_ms": LOOKUP_TIMEOUT.as_millis() as u64}));
            return route_failed(&st, &headers, "rust.subagents_failed", &name, code, crate::routes::INFO_REASON);
        }
    };
    if row.provider != "codex" && let Some(code) = message_blocked(&row.provider) {
        return refusal(StatusCode::CONFLICT, code, "this session cannot message its subagents", &headers);
    }
    let Some((provider, jsonl)) = conversation(&row, st.side.hubs.bound(&name)) else {
        return refusal(StatusCode::CONFLICT, "erro_subagentes_conversa_desconhecida", "the session's conversation is not known yet", &headers);
    };
    if provider == "opencode" {
        let Some(runtime) = st.state.runtime.get() else {
            return refusal(StatusCode::SERVICE_UNAVAILABLE, STATE_UNAVAILABLE, "o runtime do OpenCode não está disponível", &headers);
        };
        // Quem diz se o subagente é desta conversa é o OpenCode, não o arquivo.
        return match runtime.tell_opencode_subagent(&name, &agent_id, &text).await {
            Ok(()) => sent_reply(&AgentSend::Delivered, &headers),
            Err(error) => opencode_refusal(&error, &headers),
        };
    }
    let exists = { let (provider, jsonl, id) = (provider.clone(), jsonl.clone(), agent_id.clone());
        tokio::task::spawn_blocking(move || if provider == "codex" { codex::get_checked(&jsonl, &id, 0).map(|v| v.is_some()) }
            else { Ok(get_subagent(&provider, &jsonl, &id, 0).is_some()) }).await };
    match exists {
        Ok(Ok(true)) => {}
        Ok(Ok(false)) => return refusal(StatusCode::CONFLICT, "erro_subagente_inexistente", "subagent not found in this conversation", &headers),
        Ok(Err(code)) => return route_failed(&st, &headers, "rust.subagents_failed", &name, code, "a família do subagente Codex não pôde ser lida"),
        Err(e) => {
            tracing::warn!(session = %name, panic = e.is_panic(), "leitura do subagente caiu antes da mensagem");
            return route_failed(&st, &headers, "rust.subagents_failed", &name, "subagents_panic", "a leitura dos subagentes caiu no servidor");
        }
    }
    if provider == "codex" {
        let Some(parent) = codex::parent_thread(&jsonl).ok().flatten() else {
            return refusal(StatusCode::CONFLICT, STALE_BINDING, "a conversa Codex não pôde ser conferida", &headers);
        };
        let Some(runtime) = st.state.runtime.get() else {
            return refusal(StatusCode::SERVICE_UNAVAILABLE, CODEX_MESSAGE_UNAVAILABLE, "o runtime Codex não está disponível", &headers);
        };
        return match runtime.codex_subagent_message(&name, &parent, &agent_id, &text).await {
            Some(Ok(body)) => reply(StatusCode::OK, body, &headers),
            Some(Err(error)) => {
                refusal(message_status(&error.code), &error.code, &error.message, &headers)
            }
            None => refusal(StatusCode::SERVICE_UNAVAILABLE, CODEX_MESSAGE_UNAVAILABLE, "o runtime Codex não está disponível", &headers),
        };
    }
    let binding = match plugin_binding(&st, &name, &jsonl).await {
        Ok(Some(binding)) => binding,
        Ok(None) => return refusal(StatusCode::CONFLICT, NO_PLUGIN, "no live plugin bridge for this session", &headers),
        Err(code) => {
            warn_once(&name, &code);
            return route_failed(&st, &headers, "rust.subagents_failed", &name, STATE_UNAVAILABLE, "o vínculo do plugin desta sessão não pôde ser lido");
        }
    };
    if plugin_block(&st, &binding) == Some(OLD_PLUGIN) {
        return refusal(StatusCode::CONFLICT, OLD_PLUGIN, "the session's plugin predates agent messages; reopen the session", &headers);
    }
    match st.plugin.send_agent(&binding, &agent_id, &text).await {
        Ok(sent) => sent_reply(&sent, &headers),
        // A conversa do plugin trocou entre o vínculo e o envio.
        Err(error) if error.0 == "erro_interacao_desatualizada" => refusal(StatusCode::CONFLICT, STALE_BINDING, error.0, &headers),
        Err(error) => {
            warn_once(&name, error.0);
            route_failed(&st, &headers, "rust.subagents_failed", &name, STATE_UNAVAILABLE, "a memória do plugin não pôde ser lida")
        }
    }
}

/// Texto não vazio; quebra de linha e tab passam, o resto dos controles não.
fn valid_text(text: &str) -> bool {
    !text.trim().is_empty() && !text.chars().any(|c| c.is_control() && c != '\n' && c != '\t')
}

/// Recusa do runtime a uma mensagem.
fn message_status(code: &str) -> StatusCode {
    match code {
        "erro_subagente_mensagem_sem_resposta" => StatusCode::GATEWAY_TIMEOUT,
        code if code.starts_with("erro_subagente") => StatusCode::CONFLICT,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    }
}

fn opencode_refusal(error: &crate::runtime::protocol::RuntimeError, headers: &HeaderMap) -> Response {
    reply(message_status(&error.code), json!({"detail": {"code": error.code, "params": {"reason": error.message}, "msg": error.message, "reason": error.message}}), headers)
}

fn sent_reply(sent: &AgentSend, headers: &HeaderMap) -> Response {
    match sent {
        AgentSend::Delivered => reply(StatusCode::OK, json!({"delivered": true}), headers),
        AgentSend::Refused(reason) => reply(StatusCode::CONFLICT, json!({"detail": {"code": "erro_subagente_mensagem_recusada",
            "params": {"reason": reason}, "msg": "Claude Code refused the message", "reason": reason}}), headers),
        AgentSend::NoPlugin => refusal(StatusCode::CONFLICT, NO_PLUGIN, "no live plugin bridge for this session", headers),
        AgentSend::NoAnswer => refusal(StatusCode::GATEWAY_TIMEOUT, "erro_subagente_mensagem_sem_resposta", "the plugin did not confirm the delivery", headers),
    }
}

/// A linha da sessão na lista do Rust (a mesma busca do `locate::ListLocate`).
async fn row_of(st: &AppState, name: &str) -> Result<Option<SessionRow>, &'static str> {
    let p = st.list.snapshot().await.map_err(|e| e.code)?;
    if let Some(row) = p.rows.iter().find(|r| r.name == name) {
        return Ok(Some(row.clone()));
    }
    let p = st.list.refresh().await.map_err(|e| e.code)?;
    match p.rows.iter().find(|r| r.name == name) {
        Some(row) => Ok(Some(row.clone())),
        None if p.facts.unknown => Err("list_facts_unknown"),
        None => Ok(None),
    }
}

/// A conversa da sessão: só a que a descoberta marcou como dela (`tracked`); o chute "mais novo do
/// cwd" pode ser de outra conversa e listaria os subagentes dela. Com o chat ao vivo aberto vale o
/// transcript que o hub confirmou, como no `/history`.
pub(crate) fn conversation(row: &SessionRow, bound: Option<Binding>) -> Option<(String, PathBuf)> {
    let jsonl = row.jsonl.as_deref().filter(|j| row.tracked && !j.is_empty())?;
    let fresh = Binding::from_info(&crate::locate::info_of(row, Path::new("")));
    let jsonl = match bound.filter(|b| fresh.as_ref().is_some_and(|f| !b.changes_at_once(f))) {
        Some(b) => b.jsonl,
        None => PathBuf::from(jsonl),
    };
    Some((row.provider.clone(), jsonl))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Conversa real do `agy` (pai com um subagente), com a pasta `brain` da fixture do leitor.
    #[test]
    fn antigravity_subagents_come_from_the_conversation_folder() {
        const PARENT: &str = "d4260961-71cd-4a60-9ae1-410cae6b046d";
        const SUB: &str = "d5194f5d-0b70-49c7-9c27-566b54db74d5";
        let brain = Path::new(env!("CARGO_MANIFEST_DIR")).join("../hangar-transcript/tests/fixtures/agy-subagent");
        let jsonl = brain.join(PARENT).join(".system_generated/logs/transcript_full.jsonl");
        let list = list_subagents("antigravity", &jsonl);
        assert_eq!(list.len(), 1);
        let agent = &list[0];
        assert_eq!((agent["agentId"].as_str(), agent["agentType"].as_str(), agent["nickname"].as_str()), (Some(SUB), Some("self"), Some("Directory Lister")));
        assert!(agent["prompt"].as_str().is_some_and(|p| p.starts_with("Liste os arquivos")), "{:?}", agent["prompt"]);
        assert_eq!(agent["toolCalls"], 3);
        assert_eq!(agent["state"], "finished", "o turno real termina em PLANNER_RESPONSE DONE sem pendências");
        assert_eq!(agent["endedAt"], "2026-11-25T12:22:16Z");
        let detail = get_subagent("antigravity", &jsonl, SUB, 40).unwrap();
        assert!(detail["events"].as_array().is_some_and(|events| !events.is_empty()));
        assert!(get_subagent("antigravity", &jsonl, "../x", 40).is_none());
    }

    /// Subagente do `agy` que terminou em erro ou foi encerrado não manda relatório: o estado vem do que o agy gravou.
    #[test]
    fn an_antigravity_subagent_that_errored_or_was_killed_is_not_running() {
        const PARENT: &str = "d4260961-71cd-4a60-9ae1-410cae6b046d";
        const ERRORED: &str = "5837ea9c-4418-4a9b-84da-33407ae57b6f";
        const KILLED: &str = "e7addc04-83fa-4acc-802c-54538338ad72";
        let root = tempfile::tempdir().unwrap();
        let brain = root.path();
        let parent = brain.join(PARENT).join(".system_generated");
        let jsonl = parent.join("logs/transcript_full.jsonl");
        write(&jsonl, &[json!({"step_index": 0, "type": "USER_INPUT", "content": "oi"})]);
        for (id, state) in [(ERRORED, "SUBAGENT_STATE_ALIVE"), (KILLED, "SUBAGENT_STATE_KILLED")] {
            std::fs::create_dir_all(parent.join("subagents")).unwrap();
            std::fs::write(parent.join("subagents").join(format!("{id}.json")),
                json!({"conversationId": id, "subagentDescriptor": {"typeName": "pm-implementador", "role": "Implementador"}, "state": state}).to_string()).unwrap();
            let last = if id == ERRORED { json!({"step_index": 1, "type": "ERROR_MESSAGE", "content": ""}) }
                else { json!({"step_index": 1, "type": "PLANNER_RESPONSE", "content": "fazendo"}) };
            write(&brain.join(id).join(".system_generated/logs/transcript_full.jsonl"),
                &[json!({"step_index": 0, "type": "USER_INPUT", "content": "faça"}), last]);
        }
        let list = list_subagents("antigravity", &jsonl);
        let state = |id: &str| list.iter().find(|a| a["agentId"] == id).map(|a| (a["state"].clone(), a["endedAt"].is_string())).unwrap();
        assert_eq!(state(ERRORED), (json!("failed"), true));
        assert_eq!(state(KILLED), (json!("finished"), true));
    }

    /// Subagente que morreu por cota não grava erro no próprio transcript: só o principal recebe o aviso do sistema.
    #[test]
    fn an_antigravity_subagent_the_system_reports_as_failed_is_failed() {
        const PARENT: &str = "d4260961-71cd-4a60-9ae1-410cae6b046d";
        const DIED: &str = "946a2776-fe24-464a-8939-c17ab34556ab";
        let root = tempfile::tempdir().unwrap();
        let parent = root.path().join(PARENT).join(".system_generated");
        let jsonl = parent.join("logs/transcript_full.jsonl");
        let notice = format!("<SYSTEM_MESSAGE>\n[Message] timestamp=2026-11-26T14:07:22Z sender=system priority=MESSAGE_PRIORITY_HIGH content=The subagent Desktop Native Implementer C (self) with id \"{DIED}\" encountered an error and has either stopped or failed to start execution: RESOURCE_EXHAUSTED (code 429): Individual quota reached.\n</SYSTEM_MESSAGE>");
        write(&jsonl, &[json!({"step_index": 0, "type": "USER_INPUT", "content": "oi"}),
            json!({"step_index": 1, "type": "SYSTEM_MESSAGE", "created_at": "2026-11-26T14:07:22Z", "content": notice})]);
        std::fs::create_dir_all(parent.join("subagents")).unwrap();
        std::fs::write(parent.join("subagents").join(format!("{DIED}.json")),
            json!({"conversationId": DIED, "subagentDescriptor": {"typeName": "self", "role": "Desktop Native Implementer C"}, "state": "SUBAGENT_STATE_ALIVE"}).to_string()).unwrap();
        write(&root.path().join(DIED).join(".system_generated/logs/transcript_full.jsonl"),
            &[json!({"step_index": 0, "type": "USER_INPUT", "content": "faça"}), json!({"step_index": 1, "type": "GENERIC", "content": "Made 1 replacement"})]);
        let sub_jsonl = root.path().join(DIED).join(".system_generated/logs/transcript_full.jsonl");
        let at = |t: &str| std::fs::File::options().write(true).open(&sub_jsonl).unwrap()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(chrono::DateTime::parse_from_rfc3339(t).unwrap().timestamp() as u64)).unwrap();
        at("2026-11-26T14:07:20Z");
        let list = list_subagents("antigravity", &jsonl);
        assert_eq!(list[0]["state"], "failed");
        assert_eq!(get_subagent("antigravity", &jsonl, DIED, 40).unwrap()["state"], "failed");
        // Revivido por uma mensagem nova do principal: voltou a escrever depois do aviso.
        at("2026-11-26T14:30:00Z");
        assert!(list_subagents("antigravity", &jsonl)[0].get("state").is_none_or(|state| state != "failed"));
    }

    fn write(p: &Path, lines: &[Value]) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
    }

    fn claude_agent(dir: &Path, conv: &str, id: &str, prompt: &str) {
        write(&dir.join(conv).join("subagents").join(format!("agent-{id}.jsonl")), &[
            json!({"type": "user", "timestamp": "2026-10-13T10:00:00Z", "message": {"content": prompt}}),
            json!({"type": "assistant", "timestamp": "2026-10-13T10:00:05Z", "message": {"content": [
                {"type": "tool_use", "name": "Bash", "input": {"command": "ls"}},
                {"type": "tool_use", "name": "Read", "input": {"file_path": "/a"}},
                {"type": "tool_use", "name": "Bash", "input": {"command": "pwd"}},
                {"type": "text", "text": " feito "}]}}),
        ]);
    }

    fn row(v: Value) -> SessionRow {
        serde_json::from_value(v).unwrap()
    }

    /// A conversa da sessão vale; o transcript mais novo do cwd (de outra conversa) não entra, e o
    /// chute sem vínculo não mostra nada de ninguém.
    #[test]
    fn lists_only_the_sessions_own_conversation_never_the_newest_in_cwd() {
        let dir = tempfile::tempdir().unwrap();
        let own = dir.path().join("own.jsonl");
        let foreign = dir.path().join("foreign.jsonl");
        write(&own, &[json!({"type": "user"})]);
        claude_agent(dir.path(), "own", "mine", "meu");
        write(&foreign, &[json!({"type": "user"})]);
        claude_agent(dir.path(), "foreign", "theirs", "deles");
        let newer = own.metadata().unwrap().modified().unwrap() + Duration::from_secs(60);
        std::fs::File::options().write(true).open(&foreign).unwrap().set_modified(newer).unwrap();

        let tracked = row(json!({"name": "s", "provider": "claude", "jsonl": own, "tracked": true}));
        let (provider, jsonl) = conversation(&tracked, None).unwrap();
        let ids: Vec<_> = list_subagents(&provider, &jsonl).iter().map(|a| a["agentId"].clone()).collect();
        assert_eq!(ids, [json!("mine")]);

        let guessed = row(json!({"name": "s", "provider": "claude", "jsonl": foreign, "tracked": false}));
        assert!(conversation(&guessed, None).is_none(), "chute do cwd não decide a conversa");
        let fresh = row(json!({"name": "s", "provider": "claude", "tracked": true}));
        assert!(conversation(&fresh, None).is_none());
    }

    #[test]
    fn list_rereads_a_subagent_only_after_its_file_changes() {
        let dir = tempfile::tempdir().unwrap();
        let own = dir.path().join("c.jsonl");
        claude_agent(dir.path(), "c", "a1", "faz X");
        assert_eq!(list_subagents("claude", &own)[0]["toolCalls"], 3);
        let f = dir.path().join("c/subagents/agent-a1.jsonl");
        let mut file = std::fs::OpenOptions::new().append(true).open(&f).unwrap();
        std::io::Write::write_all(&mut file, format!("{}\n", json!({"type": "assistant", "message": {"content": [
            {"type": "tool_use", "name": "Grep", "input": {"pattern": "y"}}]}})).as_bytes()).unwrap();
        drop(file);
        assert_eq!(list_subagents("claude", &own)[0]["toolCalls"], 4);
        assert_eq!(list_subagents("claude", &own)[0]["recent"].as_array().unwrap().last().unwrap()["name"], "Grep");
    }

    /// Agente interrompido não manda aviso ao pai: o fim fica só no arquivo dele, na marca de interrupção.
    #[test]
    fn claude_agent_ending_on_an_interruption_is_reported_ended_until_it_answers_again() {
        let dir = tempfile::tempdir().unwrap();
        let own = dir.path().join("c.jsonl");
        claude_agent(dir.path(), "c", "a1", "faz X");
        let f = dir.path().join("c/subagents/agent-a1.jsonl");
        let append = |line: Value| {
            let mut file = std::fs::OpenOptions::new().append(true).open(&f).unwrap();
            std::io::Write::write_all(&mut file, format!("{line}\n").as_bytes()).unwrap();
        };
        append(json!({"type": "user", "timestamp": "2026-10-13T10:01:00Z", "message": {"content": [
            {"type": "text", "text": "[Request interrupted by user for tool use]"}]}}));
        let mut a = list_subagents("claude", &own).remove(0);
        decorate(&mut a, None, None, None);
        assert_eq!((a["state"].clone(), a["endedAt"].clone()), (json!("failed"), json!("2026-10-13T10:01:00Z")));

        // O plugin marcou `running` no lançamento e nenhum aviso de fim veio: a interrupção mais nova vence.
        let running = |since: &str| AgentLife { state: AgentState::Running, ended_at: None, since: Some(since.into()) };
        let mut a = list_subagents("claude", &own).remove(0);
        decorate(&mut a, Some(&running("2026-10-13T10:00:30.000Z")), None, None);
        assert_eq!((a["state"].clone(), a["endedAt"].clone()), (json!("failed"), json!("2026-10-13T10:01:00Z")));
        // Retomado pelo SendMessage depois da interrupção e ainda sem resposta: segue rodando.
        let mut a = list_subagents("claude", &own).remove(0);
        decorate(&mut a, Some(&running("2026-10-13T10:01:30.000Z")), None, None);
        assert_eq!((a["state"].clone(), a["endedAt"].clone()), (json!("running"), Value::Null));

        append(json!({"type": "assistant", "timestamp": "2026-10-13T10:02:00Z", "message": {"content": [{"type": "text", "text": "retomei"}]}}));
        let mut a = list_subagents("claude", &own).remove(0);
        decorate(&mut a, None, None, None);
        assert_eq!(a["state"], Value::Null);
    }

    /// O fim que só o arquivo mostra volta ao plugin, de onde a lista conta; o que segue rodando ou não era Running, não.
    #[test]
    fn the_end_only_the_file_shows_goes_back_to_the_plugin() {
        let running = AgentLife { state: AgentState::Running, ended_at: None, since: Some("2027-01-15T08:00:00.000Z".into()) };
        let shown = |state: &str, ended: Value| json!({"state": state, "endedAt": ended}).as_object().unwrap().clone();
        assert_eq!(file_end("a1", Some(&running), &shown("finished", json!("2027-01-15T08:00:01.000Z"))),
            Some(("a1".to_owned(), AgentState::Finished, 1_800_000_001_000)));
        assert_eq!(file_end("a1", Some(&running), &shown("failed", json!("2027-01-15T08:00:02.000Z"))),
            Some(("a1".to_owned(), AgentState::Failed, 1_800_000_002_000)));
        // Sem o instante o "agora" apagaria uma retomada gravada no meio.
        assert_eq!(file_end("a1", Some(&running), &shown("failed", Value::Null)), None);
        assert_eq!(file_end("a1", Some(&running), &shown("running", Value::Null)), None);
        let finished = AgentLife { state: AgentState::Finished, ended_at: Some("2027-01-15T08:00:01.000Z".into()), since: None };
        assert_eq!(file_end("a1", Some(&finished), &shown("finished", json!("2027-01-15T08:00:01.000Z"))), None);
        assert_eq!(file_end("a1", None, &shown("finished", json!("2027-01-15T08:00:01.000Z"))), None);
    }

    /// A falha deduzida do pai morto aparece na lista, mas não é fim lido do arquivo: lida na ordem do `serve`, não vai ao plugin.
    #[test]
    fn an_inferred_end_does_not_go_back_to_the_plugin() {
        let running = AgentLife { state: AgentState::Running, ended_at: None, since: Some("2027-01-15T08:00:00.000Z".into()) };
        let mut a = json!({"agentId": "a1", "state": null, "updatedAt": "2027-01-15T08:05:00.000Z", "mtime": 1_800_000_300.0})
            .as_object().unwrap().clone();
        decorate(&mut a, Some(&running), None, None);
        assert_eq!(file_end("a1", Some(&running), &a), None);
        finalize_orphaned_state(&mut a, "claude", true, None, Some(&running));
        assert_eq!(a["state"], "failed", "a lista mostra a falha deduzida");
    }

    /// O Claude Code regrava o `.meta.json` com `finished` no fim de cada execução; agente lançado de dentro de
    /// script nunca manda o fim ao plugin nem ao runtime, e o `running` deles ficava para sempre.
    #[test]
    fn claude_agent_finished_in_its_meta_is_reported_ended_until_it_writes_again() {
        use std::time::{Duration, UNIX_EPOCH};
        let dir = tempfile::tempdir().unwrap();
        let own = dir.path().join("c.jsonl");
        claude_agent(dir.path(), "c", "a1", "faz X");
        let f = dir.path().join("c/subagents/agent-a1.jsonl");
        let meta = f.with_extension("meta.json");
        std::fs::write(&meta, r#"{"agentType":"Explore","finished":true}"#).unwrap();
        let at = |p: &Path, t| std::fs::File::options().write(true).open(p).unwrap().set_modified(t).unwrap();
        let done = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        at(&meta, done);
        at(&f, done + Duration::from_millis(50));
        let running = AgentLife { state: AgentState::Running, ended_at: None, since: None };
        let mut a = list_subagents("claude", &own).remove(0);
        decorate(&mut a, Some(&running), None, None);
        assert_eq!((a["state"].clone(), a["endedAt"].clone()), (json!("finished"), json!("2027-01-15T08:00:00.000Z")));

        let resumed = AgentLife {
            state: AgentState::Running,
            ended_at: None,
            since: Some("2027-01-15T08:00:00.100Z".into()),
        };
        let mut a = list_subagents("claude", &own).remove(0);
        decorate(&mut a, Some(&resumed), None, None);
        assert_eq!((a["state"].clone(), a["endedAt"].clone()), (json!("running"), Value::Null));

        at(&meta, done + Duration::from_secs(1));
        let mut a = list_subagents("claude", &own).remove(0);
        decorate(&mut a, Some(&resumed), None, None);
        assert_eq!((a["state"].clone(), a["endedAt"].clone()), (json!("finished"), json!("2027-01-15T08:00:01.000Z")));

        // Uma escrita bem depois do fim indica retomada mesmo sem sinal do plugin.
        at(&f, done + Duration::from_secs(60));
        let mut a = list_subagents("claude", &own).remove(0);
        decorate(&mut a, Some(&running), None, None);
        assert_eq!(a["state"], "running");
    }

    /// O modelo que respondeu, não o apelido do Agent do pai: num motor "opus" vira o modelo do motor.
    #[test]
    fn claude_item_carries_the_model_that_answered() {
        let dir = tempfile::tempdir().unwrap();
        let own = dir.path().join("c.jsonl");
        write(&dir.path().join("c/subagents/agent-a1.jsonl"), &[
            json!({"type": "user", "message": {"content": "faz X"}}),
            json!({"type": "assistant", "message": {"model": "gpt-6.1-sol", "content": [{"type": "text", "text": "ok"}]}}),
            json!({"type": "assistant", "isApiErrorMessage": true, "message": {"model": "<synthetic>", "content": [{"type": "text", "text": "529"}]}}),
        ]);
        assert_eq!(list_subagents("claude", &own)[0]["model"], "gpt-6.1-sol");
        claude_agent(dir.path(), "c", "a2", "sem resposta com modelo");
        let a2 = list_subagents("claude", &own).into_iter().find(|a| a["agentId"] == "a2").unwrap();
        assert!(!a2.contains_key("model"));
    }

    #[test]
    fn waiting_for_a_script_is_not_a_call_of_the_subagent() {
        let dir = tempfile::tempdir().unwrap();
        let own = dir.path().join("c.jsonl");
        let call = |name: &str, input: Value| json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": name, "name": name, "input": input}]}});
        write(&dir.path().join("c/subagents/agent-a1.jsonl"), &[
            json!({"type": "user", "message": {"content": "faz X"}}),
            call("REPL", json!({"description": "Lê os testes"})),
            call("Poll", json!({})),
        ]);
        let a = &list_subagents("claude", &own)[0];
        assert_eq!((a["toolCalls"].clone(), a["recent"].clone()), (json!(1), json!([{"name": "REPL", "target": "Lê os testes"}])));
    }

    #[test]
    fn response_shape_matches_the_python_per_provider() {
        let dir = tempfile::tempdir().unwrap();
        let own = dir.path().join("c.jsonl");
        claude_agent(dir.path(), "c", "a1", "<teammate-message from=\"lead\">\nfaz X\n</teammate-message>");
        std::fs::write(dir.path().join("c/subagents/agent-a1.meta.json"), r#"{"agentType":"Explore","description":"Mapear a tela"}"#).unwrap();
        let a = &list_subagents("claude", &own)[0];
        let keys: Vec<_> = a.keys().map(String::as_str).collect();
        assert_eq!(keys.len(), 12);
        for k in ["agentId", "agentType", "description", "prompt", "startedAt", "updatedAt", "mtime", "toolCalls", "tools", "recent", "lastText", "failed"] {
            assert!(keys.contains(&k), "{k}");
        }
        assert_eq!((a["agentType"].clone(), a["description"].clone(), a["prompt"].clone(), a["toolCalls"].clone(), a["lastText"].clone(), a["failed"].clone()),
                   (json!("Explore"), json!("Mapear a tela"), json!("faz X"), json!(3), json!("feito"), json!(false)));
        assert_eq!(a["tools"], json!([{"name": "Bash", "count": 2}, {"name": "Read", "count": 1}]));
        assert_eq!(a["recent"][1], json!({"name": "Read", "target": "/a"}));
        assert_eq!((a["startedAt"].clone(), a["updatedAt"].clone()), (json!("2026-10-13T10:00:00Z"), json!("2026-10-13T10:00:05Z")));
        let d = get_subagent("claude", &own, "a1", 200).unwrap();
        assert_eq!(d["events"].as_array().unwrap().len(), 5, "{:?}", d["events"]);
        assert!(get_subagent("claude", &own, "../x", 0).is_none() && get_subagent("claude", &own, "nada", 0).is_none());

        // Kimi: pasta por subagente ao lado de agents/main, `finished` do turn.ended.
        let wire = dir.path().join("k/agents/main/wire.jsonl");
        write(&wire, &[]);
        write(&dir.path().join("k/agents/agent-0/wire.jsonl"), &[
            json!({"type": "profile.bind", "profileName": "coder", "time": 1_760_000_000_123_i64}),
            json!({"type": "turn.prompt", "input": [{"type": "text", "text": "<git-context>x</git-context> olha"}]}),
            json!({"type": "context.append_loop_event", "event": {"type": "tool.call", "name": "Grep", "args": {"pattern": "p"}, "toolCallId": "t1", "uuid": "u1"}}),
            json!({"type": "context.append_loop_event", "event": {"type": "tool.result", "toolCallId": "t1", "result": {"output": "ok"}}}),
            json!({"type": "turn.ended", "time": 1_760_000_001_000_i64}),
        ]);
        let k = &list_subagents("kimi", &wire);
        assert_eq!(k.len(), 1, "main não é subagente");
        let k = &k[0];
        assert_eq!((k["agentId"].clone(), k["agentType"].clone(), k["prompt"].clone(), k["finished"].clone()),
                   (json!("agent-0"), json!("coder"), json!("olha"), json!(true)));
        assert_eq!((k["startedAt"].clone(), k["updatedAt"].clone()), (json!("2025-10-09T08:53:20.123000+00:00"), json!("2025-10-09T08:53:21+00:00")));
        assert!(!k.contains_key("failed"));
        let ev = get_subagent("kimi", &wire, "agent-0", 10).unwrap()["events"].clone();
        assert_eq!((ev[0]["kind"].clone(), ev[1]["id"].clone()), (json!("tool_use"), json!("res:t1")));
        assert!(get_subagent("kimi", &wire, "main", 0).is_none() && get_subagent("kimi", &wire, "..", 0).is_none());

        // Pi: só o run mais alto, `finished` do stopReason da última mensagem.
        let pi = dir.path().join("p.jsonl");
        write(&pi, &[]);
        write(&dir.path().join("p/task1/run-1/session.jsonl"), &[json!({"type": "message", "message": {"role": "user", "content": [{"type": "text", "text": "velho"}]}})]);
        write(&dir.path().join("p/task1/run-2/session.jsonl"), &[
            json!({"type": "session_info", "name": "subagent-scout-0199a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b-0"}),
            json!({"type": "message", "id": "m1", "message": {"role": "user", "content": [{"type": "text", "text": "novo"}]}}),
            json!({"type": "message", "id": "m2", "message": {"role": "assistant", "stopReason": "stop", "content": [
                {"type": "toolCall", "name": "bash", "arguments": {"command": "ls"}, "id": "c1"}, {"type": "text", "text": "\u{1b}[38;2;1;1;1mfim\u{1b}[0m"}]}}),
        ]);
        let p = &list_subagents("pi", &pi)[0];
        assert_eq!((p["agentId"].clone(), p["agentType"].clone(), p["prompt"].clone(), p["finished"].clone(), p["recent"][0]["target"].clone()),
                   (json!("task1"), json!("scout"), json!("novo"), json!(true), json!("ls")));
        let ev = get_subagent("pi", &pi, "task1", 10).unwrap()["events"].clone();
        assert_eq!((ev[2]["id"].clone(), ev[2]["text"].clone()), (json!("m2:1"), json!("fim")));
    }

    #[test]
    fn items_carry_lifecycle_and_message_capability() {
        use crate::plugin::AgentState;
        let item = |extra: Value| { let mut m = unreadable("a", 0.0); m.insert("updatedAt".into(), json!("2026-10-13T10:00:05Z"));
            if let Value::Object(e) = extra { m.extend(e); } m };
        let pick = |a: &Map<String, Value>| json!([a["state"], a["endedAt"], a["canMessage"], a["messageBlocked"]]);

        let mut a = item(json!({}));
        decorate(&mut a, None, message_blocked("claude"), None);
        assert_eq!(pick(&a), json!([null, null, true, null]), "Claude com terminal sem sinal ainda");
        let life = AgentLife { state: AgentState::Finished, ended_at: Some("2026-10-13T10:00:09.000Z".into()), since: None };
        decorate(&mut a, Some(&life), Some(NO_PLUGIN), None);
        assert_eq!(pick(&a), json!(["finished", "2026-10-13T10:00:09.000Z", false, NO_PLUGIN]));
        let mut a = item(json!({}));
        decorate(&mut a, Some(&AgentLife { state: AgentState::Running, ended_at: None, since: None }), None, None);
        assert_eq!(pick(&a), json!(["running", null, true, null]));

        let mut h = item(json!({"failed": true}));
        decorate(&mut h, None, Some(OLD_PLUGIN), None);
        assert_eq!(pick(&h), json!([null, null, false, OLD_PLUGIN]), "plugin sem o modo agent_message");

        let mut k = item(json!({"finished": true}));
        decorate(&mut k, None, message_blocked("kimi"), None);
        assert_eq!(pick(&k), json!(["finished", "2026-10-13T10:00:05Z", false, NO_PLUGIN]));
        let mut p = item(json!({"finished": false}));
        decorate(&mut p, None, message_blocked("pi"), None);
        assert_eq!(pick(&p), json!(["running", null, false, NO_PLUGIN]));

        let mut u = item(json!({}));
        decorate(&mut u, None, Some(STATE_UNAVAILABLE), Some(STATE_UNAVAILABLE));
        assert_eq!((pick(&u), &u["problema"]), (json!([null, null, false, STATE_UNAVAILABLE]), &json!(STATE_UNAVAILABLE)), "falha de leitura aparece, estado fica nulo");
    }

    #[test]
    fn opencode_subagents_follow_the_actor_and_not_the_file() {
        use hangar_opencode::mirror::Mirror;
        let dir = tempfile::tempdir().unwrap();
        let jsonl = dir.path().join("ses_root.jsonl");
        let copy = |id: &str| {
            let path = dir.path().join(format!("ses_root/subagents/agent-{id}.jsonl"));
            Mirror::open(&path, id, Path::new("/w")).unwrap().append(&[
                json!({"id": "msg_u", "type": "user", "time": {"created": 1_000}, "text": "You are a subagent spawned by another session.\nleia"}),
                json!({"id": "msg_a", "type": "assistant", "time": {"created": 2_000, "completed": 3_000}, "finish": "stop",
                    "model": {"providerID": "fake", "id": "roteiro"}, "content": [{"type": "text", "text": "achei"}]}),
            ], 7).unwrap();
            std::fs::write(path.with_extension("meta.json"), r#"{"agentType":"explore","description":"Ler"}"#).unwrap();
        };
        for id in ["ses_again", "ses_stopped", "ses_gone"] { copy(id); }
        // A primeira leitura desta ainda não deu certo.
        Mirror::open(&claude_agent_file(&jsonl, "ses_new"), "ses_new", Path::new("/w")).unwrap().create().unwrap();
        assert!(get_subagent("opencode", &jsonl, "ses_new", 10).is_some());
        let detail = get_subagent("opencode", &jsonl, "ses_again", 10).unwrap();
        assert_eq!((&detail["agentType"], &detail["prompt"], &detail["lastText"]), (&json!("explore"), &json!("leia"), &json!("achei")));
        assert!(detail["events"].as_array().unwrap().iter().any(|event| event["text"] == "achei"));

        let view = json!({"ready": true, "subagents": {"ses_again": {"state": "running", "start_time": 2_500, "end_time": null, "behind": false},
            "ses_stopped": {"state": "stopped", "start_time": 1, "end_time": 4_000, "behind": true},
            "ses_new": {"state": "running", "start_time": 5_000, "end_time": null, "behind": true}}});
        let (family, lives) = (OpenCodeFamily::of(&view), headless_lives(&view["subagents"]));
        let shown: HashMap<String, Map<String, Value>> = list_subagents("opencode", &jsonl).into_iter().map(|mut a| {
            family.prepare(&mut a);
            let id = a["agentId"].as_str().unwrap().to_owned();
            let life = lives.get(&id);
            decorate(&mut a, life, message_blocked("opencode"), None);
            finalize_orphaned_state(&mut a, "opencode", family.0.is_some() && life.is_none(), None, life);
            (id, a)
        }).collect();
        assert_eq!(shown["ses_again"]["state"], "running", "o fim do arquivo é o da resposta anterior");
        assert_eq!(shown["ses_again"]["canMessage"], true);
        assert_eq!((&shown["ses_stopped"]["state"], &shown["ses_stopped"]["ilegivel"]), (&json!("failed"), &json!(true)));
        assert_eq!((&shown["ses_new"]["state"], &shown["ses_new"]["ilegivel"]), (&json!("running"), &json!(true)), "sem nenhuma leitura, não some da lista");
        assert!(!shown.contains_key("ses_root"));
        assert_eq!(shown["ses_gone"]["state"], "finished");
    }

    #[test]
    fn an_opencode_subagent_unknown_to_the_actor_is_not_running() {
        let settled = |view: Value| OpenCodeFamily::of(&view).0.is_some();
        assert!(settled(json!({"ready": true, "subagents": {}})), "o ator sabe quem são");
        assert!(settled(json!({"ready": false, "iniciando": false, "subagents": null})), "serviço parado");
        assert!(!settled(json!({"ready": false, "iniciando": true, "subagents": null})), "abrindo: ainda não se sabe");
        assert!(!settled(json!({"ready": true, "subagents": null})), "pronta, mas a lista das filhas ainda não veio");
    }

    #[test]
    fn message_text_and_replies_follow_the_contract() {
        assert!(valid_text("oi\n\tsegue") && !valid_text("  \n") && !valid_text("a\u{1b}[31m") && !valid_text("a\rb"));
        let h = HeaderMap::new();
        let body = |r: Response| async move {
            let status = r.status().as_u16();
            let v: Value = serde_json::from_slice(&axum::body::to_bytes(r.into_body(), 4096).await.unwrap()).unwrap();
            (status, v)
        };
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        rt.block_on(async {
            assert_eq!(body(sent_reply(&AgentSend::Delivered, &h)).await, (200, json!({"delivered": true})));
            let (s, v) = body(sent_reply(&AgentSend::Refused("this session has no SendMessage tool".into()), &h)).await;
            assert_eq!((s, v["detail"]["code"].clone(), v["detail"]["params"]["reason"].clone()),
                (409, json!("erro_subagente_mensagem_recusada"), json!("this session has no SendMessage tool")));
            let (s, v) = body(sent_reply(&AgentSend::NoPlugin, &h)).await;
            assert_eq!((s, v["detail"]["code"].clone()), (409, json!(NO_PLUGIN)));
            let (s, v) = body(sent_reply(&AgentSend::NoAnswer, &h)).await;
            assert_eq!((s, v["detail"]["code"].clone()), (504, json!("erro_subagente_mensagem_sem_resposta")));
        });
    }

    #[tokio::test]
    async fn the_shown_subagents_are_compressed_only_for_who_accepts() {
        use std::io::Read;
        let agents: Vec<Value> = (0..40).map(|i| json!({"agentId": format!("a{i}"), "prompt": "faça a tarefa ".repeat(20)})).collect();
        let shown = Value::Array(agents);
        let plain = shown_reply(shown.clone(), &HeaderMap::new()).await;
        assert_eq!((plain.status(), &plain.headers()[header::CONTENT_TYPE]), (StatusCode::OK, &HeaderValue::from_static("application/json")));
        assert!(!plain.headers().contains_key(header::CONTENT_ENCODING), "cliente antigo recebe como antes");
        let raw = axum::body::to_bytes(plain.into_body(), usize::MAX).await.unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&raw).unwrap(), shown);

        let asks = HeaderMap::from_iter([(header::ACCEPT_ENCODING, HeaderValue::from_static("gzip")), (header::ORIGIN, HeaderValue::from_static("http://outra"))]);
        let packed = shown_reply(shown.clone(), &asks).await;
        assert_eq!(packed.headers()[header::CONTENT_ENCODING], "gzip");
        assert_eq!(packed.headers()[header::CONTENT_TYPE], "application/json");
        assert_eq!(packed.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
        let body = axum::body::to_bytes(packed.into_body(), usize::MAX).await.unwrap();
        assert!(body.len() < raw.len());
        let mut unpacked = Vec::new();
        flate2::read::GzDecoder::new(body.as_ref()).read_to_end(&mut unpacked).unwrap();
        assert_eq!(unpacked, raw);
    }

    #[test]
    fn route_paths_parse_only_the_subagent_routes() {
        assert_eq!(target_of("/api/sessions/a%20b/subagents"), Some(("a b".into(), None)));
        assert_eq!(target_of("/api/sessions/a/subagents/x1"), Some(("a".into(), Some("x1".into()))));
        assert_eq!(target_of("/api/sessions/a/subagentsX"), None);
        assert_eq!(target_of("/api/sessions/a/subagents/x/y"), None);
    }

    #[test]
    fn agy_kimi_and_pi_caches_hit_on_unchanged_stamp_and_invalidate_on_change() {
        const PARENT: &str = "11111111-1111-4111-8111-111111111111";
        const SUB: &str = "22222222-2222-4222-8222-222222222222";
        let root = tempfile::tempdir().unwrap();
        let brain = root.path();

        // Antigravity: `agy_died` e `read_agent_agy` usam cache por (mtime, len) e refletem `killed`/`descriptor`.
        let parent_dir = brain.join(PARENT).join(".system_generated");
        let parent_jsonl = parent_dir.join("logs/transcript_full.jsonl");
        let sub_jsonl = brain.join(SUB).join(".system_generated/logs/transcript_full.jsonl");
        let desc_path = parent_dir.join("subagents").join(format!("{SUB}.json"));
        write(&parent_jsonl, &[json!({"step_index": 0, "type": "USER_INPUT", "content": "oi"})]);
        std::fs::create_dir_all(desc_path.parent().unwrap()).unwrap();
        std::fs::write(&desc_path, json!({"conversationId": SUB, "subagentDescriptor": {"typeName": "self", "role": "RoleA"}, "state": "SUBAGENT_STATE_ALIVE"}).to_string()).unwrap();
        write(&sub_jsonl, &[
            json!({"step_index": 0, "type": "USER_INPUT", "content": "faça"}),
            json!({"step_index": 1, "type": "PLANNER_RESPONSE", "content": "passo 1"}),
        ]);

        let first = list_subagents("antigravity", &parent_jsonl);
        assert_eq!((first[0]["nickname"].as_str(), first[0]["lastText"].as_str(), first[0].get("state")), (Some("RoleA"), Some("passo 1"), None));
        assert!(AGY_PARENT_SIGNALS.lock().unwrap().peek(&parent_jsonl).is_some());
        assert!(AGY_AGENTS.lock().unwrap().peek(&(sub_jsonl.clone(), LIST_TAIL)).is_some());

        // Mudar `<id>.json` (role + KILLED) sem tocar no transcript deve refletir imediatamente usando o cache.
        std::fs::write(&desc_path, json!({"conversationId": SUB, "subagentDescriptor": {"typeName": "research", "role": "RoleB"}, "state": "SUBAGENT_STATE_KILLED"}).to_string()).unwrap();
        let updated_meta = list_subagents("antigravity", &parent_jsonl);
        assert_eq!(
            (updated_meta[0]["agentType"].as_str(), updated_meta[0]["nickname"].as_str(), updated_meta[0]["state"].as_str()),
            (Some("research"), Some("RoleB"), Some("finished")),
        );

        // Crescer o transcript do subagente invalida o cache e traz o novo texto.
        let mut f = std::fs::OpenOptions::new().append(true).open(&sub_jsonl).unwrap();
        std::io::Write::write_all(&mut f, format!("{}\n", json!({"step_index": 2, "type": "PLANNER_RESPONSE", "content": "passo 2"})).as_bytes()).unwrap();
        drop(f);
        let after_append = list_subagents("antigravity", &parent_jsonl);
        assert_eq!(after_append[0]["lastText"], "passo 2");

        // Crescer o transcript do pai com aviso de erro invalida `AGY_DIED`.
        std::fs::write(&desc_path, json!({"conversationId": SUB, "subagentDescriptor": {"typeName": "research", "role": "RoleB"}, "state": "SUBAGENT_STATE_ALIVE"}).to_string()).unwrap();
        let notice = format!("<SYSTEM_MESSAGE>\n[Message] timestamp=2026-11-26T14:07:22Z sender=system priority=MESSAGE_PRIORITY_HIGH content=The subagent X (self) with id \"{SUB}\" encountered an error and has either stopped or failed to start execution: RESOURCE_EXHAUSTED\n</SYSTEM_MESSAGE>");
        let mut pf = std::fs::OpenOptions::new().append(true).open(&parent_jsonl).unwrap();
        std::io::Write::write_all(&mut pf, format!("{}\n", json!({"step_index": 1, "type": "SYSTEM_MESSAGE", "created_at": "2026-11-26T14:07:22Z", "content": notice})).as_bytes()).unwrap();
        drop(pf);
        std::fs::File::options().write(true).open(&sub_jsonl).unwrap()
            .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(chrono::DateTime::parse_from_rfc3339("2026-11-26T14:07:20Z").unwrap().timestamp() as u64)).unwrap();
        assert_eq!(list_subagents("antigravity", &parent_jsonl)[0]["state"], "failed");
        assert!(AGY_PARENT_SIGNALS.lock().unwrap().peek(&parent_jsonl).is_some_and(|(_, signals)| signals.died.contains_key(SUB)));

        // Kimi: popula cache e invalida ao anexar `turn.ended`.
        let wire = brain.join("k/agents/main/wire.jsonl");
        let sub_wire = brain.join("k/agents/agent-0/wire.jsonl");
        write(&wire, &[]);
        write(&sub_wire, &[json!({"type": "turn.prompt", "input": [{"type": "text", "text": "trabalha"}]})]);
        assert_eq!(list_subagents("kimi", &wire)[0]["finished"], false);
        let kimi_stamp = file_stamp(&sub_wire).unwrap();
        // Sobrescreve o conteúdo com mesmo tamanho e mtime: prova que a leitura veio do cache sem reabrir.
        std::fs::write(&sub_wire, vec![b' '; kimi_stamp.1 as usize]).unwrap();
        std::fs::File::options().write(true).open(&sub_wire).unwrap().set_modified(kimi_stamp.0).unwrap();
        assert_eq!(list_subagents("kimi", &wire)[0]["prompt"], "trabalha");
        write(&sub_wire, &[
            json!({"type": "turn.prompt", "input": [{"type": "text", "text": "trabalha"}]}),
            json!({"type": "turn.ended", "time": 1_760_000_001_000_i64}),
        ]);
        assert_eq!(list_subagents("kimi", &wire)[0]["finished"], true);

        // Pi: popula cache e invalida ao anexar resposta final.
        let pi = brain.join("p.jsonl");
        let pi_sub = brain.join("p/task1/run-1/session.jsonl");
        write(&pi, &[]);
        write(&pi_sub, &[json!({"type": "message", "message": {"role": "user", "content": [{"type": "text", "text": "faz"}]}})]);
        assert_eq!(list_subagents("pi", &pi)[0]["finished"], false);
        let pi_stamp = file_stamp(&pi_sub).unwrap();
        std::fs::write(&pi_sub, vec![b' '; pi_stamp.1 as usize]).unwrap();
        std::fs::File::options().write(true).open(&pi_sub).unwrap().set_modified(pi_stamp.0).unwrap();
        assert_eq!(list_subagents("pi", &pi)[0]["prompt"], "faz");
        write(&pi_sub, &[
            json!({"type": "message", "message": {"role": "user", "content": [{"type": "text", "text": "faz"}]}}),
            json!({"type": "message", "message": {"role": "assistant", "stopReason": "stop", "content": [{"type": "text", "text": "ok"}]}}),
        ]);
        let pi_after = list_subagents("pi", &pi);
        assert_eq!((pi_after[0]["finished"].clone(), pi_after[0]["lastText"].clone()), (json!(true), json!("ok")));
    }

    #[test]
    fn antigravity_normal_completion_force_cancel_revival_running_and_statusline() {
        const PARENT: &str = "33333333-3333-4333-8333-333333333333";
        const DONE_ID: &str = "44444444-4444-4444-8444-444444444444";
        const RUNNING_ID: &str = "55555555-5555-4555-8555-555555555555";
        const CANCEL_ID: &str = "66666666-6666-4666-8666-666666666666";
        const BG_WAIT_ID: &str = "77777777-7777-4777-8777-777777777777";
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("antigravity-cli");
        let brain = data.join("brain");
        let parent_dir = brain.join(PARENT).join(".system_generated");
        let parent_jsonl = parent_dir.join("logs/transcript_full.jsonl");
        write(&parent_jsonl, &[json!({"step_index": 0, "type": "USER_INPUT", "content": "oi"})]);
        let add_sub = |id: &str, role: &str, lines: &[Value]| {
            std::fs::create_dir_all(parent_dir.join("subagents")).unwrap();
            std::fs::write(parent_dir.join("subagents").join(format!("{id}.json")),
                json!({"conversationId": id, "subagentDescriptor": {"typeName": "self", "role": role}, "state": "SUBAGENT_STATE_ALIVE"}).to_string()).unwrap();
            let p = brain.join(id).join(".system_generated/logs/transcript_full.jsonl");
            write(&p, lines);
            p
        };
        // 1. Conclusão normal: PLANNER_RESPONSE DONE sem tool_calls.
        add_sub(DONE_ID, "DoneRole", &[
            json!({"step_index": 0, "type": "SYSTEM_MESSAGE", "status": "DONE", "created_at": "2026-12-10T10:00:00Z",
                "content": format!("<SYSTEM_MESSAGE>\n[Message] timestamp=2026-12-10T10:00:00Z sender={PARENT} priority=MESSAGE_PRIORITY_HIGH content=faça\n</SYSTEM_MESSAGE>")}),
            json!({"step_index": 1, "type": "PLANNER_RESPONSE", "status": "DONE", "created_at": "2026-12-10T10:01:00Z", "content": "concluído"}),
        ]);
        // 2. Realmente em execução: chamada de ferramenta ainda sem resposta.
        let running_jsonl = add_sub(RUNNING_ID, "SharedRole", &[
            json!({"step_index": 0, "type": "USER_INPUT", "status": "DONE", "content": "trabalha"}),
            json!({"step_index": 1, "type": "PLANNER_RESPONSE", "status": "DONE", "tool_calls": [{"name": "run_command", "args": {"CommandLine": "cargo test"}}]}),
        ]);
        // 3. Esperando tarefa de fundo própria: PLANNER_RESPONSE DONE mas com tarefa aberta.
        add_sub(BG_WAIT_ID, "BgRole", &[
            json!({"step_index": 0, "type": "PLANNER_RESPONSE", "status": "DONE", "tool_calls": [{"name": "run_command", "args": {"CommandLine": "sleep 30"}}]}),
            json!({"step_index": 1, "type": "GENERIC", "status": "DONE", "content": "Tool is running as a background task with task id: x/task-1\nTask Description: sleep 30"}),
            json!({"step_index": 2, "type": "PLANNER_RESPONSE", "status": "DONE", "created_at": "2026-12-10T10:01:05Z", "content": "aguardando"}),
        ]);
        // 4. Passo ainda RUNNING (será interrompido por force cancellation).
        let cancel_jsonl = add_sub(CANCEL_ID, "SharedRole", &[
            json!({"step_index": 0, "type": "USER_INPUT", "status": "DONE", "content": "roda"}),
            json!({"step_index": 1, "type": "RUN_COMMAND", "status": "RUNNING", "content": ""}),
        ]);
        let set_mtime = |path: &Path, ts: &str| {
            let secs = chrono::DateTime::parse_from_rfc3339(ts).unwrap().timestamp() as u64;
            std::fs::File::options().write(true).open(path).unwrap()
                .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(secs)).unwrap();
        };
        set_mtime(&running_jsonl, "2026-12-10T10:02:00Z");
        set_mtime(&cancel_jsonl, "2026-12-10T10:02:00Z");

        let by_id = |list: &[Map<String, Value>], id: &str| list.iter().find(|a| a["agentId"] == id).unwrap().clone();
        let initial = list_subagents("antigravity", &parent_jsonl);
        assert_eq!(by_id(&initial, DONE_ID)["state"], "finished");
        assert_eq!(by_id(&initial, DONE_ID)["endedAt"], "2026-12-10T10:01:00Z");
        assert!(by_id(&initial, RUNNING_ID).get("state").is_none(), "subagente com tool pendente segue rodando");
        assert!(by_id(&initial, BG_WAIT_ID).get("state").is_none(), "subagente aguardando tarefa de fundo segue rodando");
        assert!(by_id(&initial, CANCEL_ID).get("state").is_none(), "subagente em RUNNING segue rodando antes do cancelamento");

        // Statusline ambígua (mesmo role com um running): não marca nenhum como encerrado.
        hangar_antigravity::status::record(&json!({
            "conversation_id": PARENT,
            "agent_state": "working",
            "subagents": [
                {"name": "self", "role": "SharedRole", "status": "running"},
                {"name": "self", "role": "SharedRole", "status": "completed"}
            ]
        }), &data).unwrap();
        let status_path = hangar_antigravity::status::path(&data, PARENT).unwrap();
        set_mtime(&status_path, "2026-12-10T10:02:30Z");
        assert!(by_id(&list_subagents("antigravity", &parent_jsonl), RUNNING_ID).get("state").is_none());

        // Cancelamento forçado no pai fecha até quem estava em RUNNING e ALIVE no JSON.
        write(&parent_jsonl, &[
            json!({"step_index": 0, "type": "USER_INPUT", "content": "oi"}),
            json!({"step_index": 1, "type": "SYSTEM_MESSAGE", "status": "DONE", "created_at": "2026-12-10T10:02:02Z",
                "content": "<SYSTEM_MESSAGE>\nAll your subagents and background tasks have been stopped due to user force cancellation.\n</SYSTEM_MESSAGE>"}),
        ]);
        let after_cancel = list_subagents("antigravity", &parent_jsonl);
        assert_eq!(by_id(&after_cancel, CANCEL_ID)["state"], "finished");
        assert!(by_id(&after_cancel, CANCEL_ID)["endedAt"].as_str().is_some_and(|s| s.starts_with("2026-12-10T10:02:02")));
        assert_eq!(get_subagent("antigravity", &parent_jsonl, CANCEL_ID, 20).unwrap()["state"], "finished");

        // Revivificação após cancelamento: nova mensagem gravada depois volta para rodando.
        write(&cancel_jsonl, &[
            json!({"step_index": 0, "type": "USER_INPUT", "status": "DONE", "content": "roda"}),
            json!({"step_index": 1, "type": "RUN_COMMAND", "status": "RUNNING", "content": ""}),
            json!({"step_index": 2, "type": "SYSTEM_MESSAGE", "status": "DONE", "created_at": "2026-12-10T10:05:00Z",
                "content": format!("<SYSTEM_MESSAGE>\n[Message] timestamp=2026-12-10T10:05:00Z sender={PARENT} priority=MESSAGE_PRIORITY_HIGH content=continua\n</SYSTEM_MESSAGE>")}),
        ]);
        set_mtime(&cancel_jsonl, "2026-12-10T10:05:00Z");
        let after_revive = list_subagents("antigravity", &parent_jsonl);
        assert!(by_id(&after_revive, CANCEL_ID).get("state").is_none(), "subagente revivido após cancelamento volta a rodar");
    }

    #[test]
    fn claude_kimi_pi_and_orphaned_states_do_not_stick_running() {
        let dir = tempfile::tempdir().unwrap();
        let own = dir.path().join("c.jsonl");

        // Claude: resposta final com stop_reason=end_turn sem .meta.json finished=true encerra; esperando Bash de fundo não.
        write(&dir.path().join("c/subagents/agent-done.jsonl"), &[
            json!({"type": "user", "timestamp": "2026-12-10T10:00:00Z", "message": {"content": "faça"}}),
            json!({"type": "assistant", "timestamp": "2026-12-10T10:00:10Z", "message": {"stop_reason": "end_turn", "content": [{"type": "text", "text": "pronto"}]}}),
        ]);
        write(&dir.path().join("c/subagents/agent-bg.jsonl"), &[
            json!({"type": "user", "timestamp": "2026-12-10T10:00:00Z", "message": {"content": "rode"}}),
            json!({"type": "assistant", "timestamp": "2026-12-10T10:00:02Z", "message": {"stop_reason": "tool_use", "content": [{"type": "tool_use", "id": "tu1", "name": "Bash", "input": {"command": "sleep 60", "run_in_background": true}}]}}),
            json!({"type": "user", "timestamp": "2026-12-10T10:00:03Z", "message": {"content": [{"type": "tool_result", "tool_use_id": "tu1", "content": "Command running in background with ID: b1"}]}}),
            json!({"type": "assistant", "timestamp": "2026-12-10T10:00:04Z", "message": {"stop_reason": "end_turn", "content": [{"type": "text", "text": "esperando"}]}}),
        ]);
        let claude_list = list_subagents("claude", &own);
        let done = claude_list.iter().find(|a| a["agentId"] == "done").unwrap();
        let bg = claude_list.iter().find(|a| a["agentId"] == "bg").unwrap();
        assert_eq!((done["state"].as_str(), done["endedAt"].as_str()), (Some("finished"), Some("2026-12-10T10:00:10Z")));
        assert!(bg.get("state").is_none(), "subagente com tarefa de fundo aberta segue vivo");

        // Entrada residual `running` do runtime headless preserva o `finished` do transcript; nova rodada no arquivo volta a `running`.
        let mut residual_item = done.clone();
        let lives = headless_lives(&json!({"done": {"state": "running", "end_time": null}}));
        decorate(&mut residual_item, lives.get("done"), None, None);
        assert_eq!(residual_item["state"], "finished");
        let mut resumed_item = bg.clone();
        decorate(&mut resumed_item, lives.get("done"), None, None);
        assert_eq!(resumed_item["state"], "running");

        // Subagente de vida anterior do Claude ou de pai morto vira failed.
        let mut stale = bg.clone();
        stale.insert("mtime".into(), json!(1_000.0));
        decorate(&mut stale, None, None, None);
        finalize_orphaned_state(&mut stale, "claude", false, Some(1_100.0), None);
        assert_eq!(stale["state"], "failed");

        let mut dead_parent = bg.clone();
        decorate(&mut dead_parent, None, None, None);
        finalize_orphaned_state(&mut dead_parent, "antigravity", true, None, None);
        assert_eq!(dead_parent["state"], "failed");

        // Pi: stopReason=aborted encerra como failed.
        let pi = dir.path().join("p.jsonl");
        write(&pi, &[]);
        write(&dir.path().join("p/task-abort/run-1/session.jsonl"), &[
            json!({"type": "message", "timestamp": "2026-12-10T10:00:00Z", "message": {"role": "user", "content": [{"type": "text", "text": "faz"}]}}),
            json!({"type": "message", "timestamp": "2026-12-10T10:00:05Z", "message": {"role": "assistant", "stopReason": "aborted", "content": [{"type": "text", "text": ""}]}}),
        ]);
        let mut pi_item = list_subagents("pi", &pi).remove(0);
        assert_eq!((pi_item["finished"].clone(), pi_item["state"].clone()), (json!(true), json!("failed")));
        decorate(&mut pi_item, None, message_blocked("pi"), None);
        assert_eq!(pi_item["state"], "failed");

        // Kimi: nova rodada após turn.ended volta a rodando; turn.ended com falha vira failed.
        let wire = dir.path().join("k/agents/main/wire.jsonl");
        write(&wire, &[]);
        let sub_wire = dir.path().join("k/agents/agent-1/wire.jsonl");
        write(&sub_wire, &[
            json!({"type": "turn.prompt", "input": [{"type": "text", "text": "rodada 1"}]}),
            json!({"type": "turn.ended", "reason": "completed", "time": 1_760_000_001_000_i64}),
            json!({"type": "turn.prompt", "input": [{"type": "text", "text": "rodada 2"}]}),
        ]);
        assert_eq!(list_subagents("kimi", &wire)[0]["finished"], false);
        write(&sub_wire, &[
            json!({"type": "turn.prompt", "input": [{"type": "text", "text": "rodada 1"}]}),
            json!({"type": "turn.ended", "reason": "aborted", "time": 1_760_000_002_000_i64}),
        ]);
        let mut kimi_item = list_subagents("kimi", &wire).remove(0);
        decorate(&mut kimi_item, None, message_blocked("kimi"), None);
        assert_eq!(kimi_item["state"], "failed");
    }

    #[test]
    fn agy_active_subagent_age_detects_recent_work_and_ignores_stale_or_finished() {
        const PARENT: &str = "88888888-8888-4888-8888-888888888888";
        const ACTIVE: &str = "99999999-9999-4999-8999-999999999999";
        const DONE: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        let root = tempfile::tempdir().unwrap();
        let brain = root.path();
        let parent_dir = brain.join(PARENT).join(".system_generated");
        write(&parent_dir.join("logs/transcript_full.jsonl"), &[json!({"step_index": 0, "type": "USER_INPUT", "content": "oi"})]);
        std::fs::create_dir_all(parent_dir.join("subagents")).unwrap();
        let put = |id: &str, state: &str, lines: &[Value], ts: u64| {
            std::fs::write(parent_dir.join("subagents").join(format!("{id}.json")),
                json!({"conversationId": id, "subagentDescriptor": {"typeName": "self", "role": "Worker"}, "state": state}).to_string()).unwrap();
            let p = brain.join(id).join(".system_generated/logs/transcript_full.jsonl");
            write(&p, lines);
            std::fs::File::options().write(true).open(&p).unwrap()
                .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(ts)).unwrap();
        };
        let now = 1_800_000_000.0;
        // Subagente já concluído recentemente não segura o turno.
        put(DONE, "SUBAGENT_STATE_ALIVE", &[
            json!({"step_index": 0, "type": "PLANNER_RESPONSE", "status": "DONE", "content": "fim"}),
        ], now as u64 - 60);
        assert_eq!(agy_active_subagent_age(brain, PARENT, 900.0, now), None);

        // Subagente ativo com escrita recente segura o turno.
        put(ACTIVE, "SUBAGENT_STATE_ALIVE", &[
            json!({"step_index": 0, "type": "PLANNER_RESPONSE", "status": "DONE", "tool_calls": [{"name": "run_command", "args": {"CommandLine": "cargo build"}}]}),
        ], now as u64 - 120);
        let age = agy_active_subagent_age(brain, PARENT, 900.0, now).expect("subagente ativo recente");
        assert!((age - 120.0).abs() < 1.0, "age={age}");

        // Subagente sem escrita além da janela não segura mais o turno.
        assert_eq!(agy_active_subagent_age(brain, PARENT, 900.0, now + 900.0), None);
    }

    #[test]
    fn agy_active_subagent_age_excludes_failed_without_transcript_and_statusline_completed() {
        const PARENT: &str = "11111111-1111-4111-8111-111111111111";
        const DIED_EARLY: &str = "22222222-2222-4222-8222-222222222222";
        const STATUS_DONE: &str = "33333333-3333-4333-8333-333333333333";
        let root = tempfile::tempdir().unwrap();
        let data = root.path();
        let brain = data.join("brain");
        let parent_dir = brain.join(PARENT).join(".system_generated");
        let now = 1_800_000_000u64;
        let died_iso = chrono::DateTime::from_timestamp(now as i64 - 50, 0).unwrap().to_rfc3339();
        write(&parent_dir.join("logs/transcript_full.jsonl"), &[
            json!({"step_index": 0, "type": "USER_INPUT", "content": "oi"}),
            json!({
                "step_index": 1,
                "type": "SYSTEM_MESSAGE",
                "created_at": died_iso,
                "content": format!("[Message] timestamp={died_iso} sender=system priority=HIGH content=The subagent Early with id \"{DIED_EARLY}\" encountered an error: quota")
            }),
        ]);
        std::fs::create_dir_all(parent_dir.join("subagents")).unwrap();
        // Falhou antes de criar transcript: descritor recente mas em signals.died não conta como ativo.
        let desc = parent_dir.join("subagents").join(format!("{DIED_EARLY}.json"));
        std::fs::write(&desc, json!({"conversationId": DIED_EARLY, "subagentDescriptor": {"typeName": "self", "role": "Early"}, "state": "SUBAGENT_STATE_ALIVE"}).to_string()).unwrap();
        std::fs::File::options().write(true).open(&desc).unwrap()
            .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(now - 55)).unwrap();
        assert_eq!(agy_active_subagent_age(&brain, PARENT, 900.0, now as f64), None);

        // Descritor recente + transcript sem conclusão, mas statusline posterior marca o role como completed.
        std::fs::write(parent_dir.join("subagents").join(format!("{STATUS_DONE}.json")),
            json!({"conversationId": STATUS_DONE, "subagentDescriptor": {"typeName": "self", "role": "Reviewer"}, "state": "SUBAGENT_STATE_ALIVE"}).to_string()).unwrap();
        let sub_log = brain.join(STATUS_DONE).join(".system_generated/logs/transcript_full.jsonl");
        write(&sub_log, &[
            json!({"step_index": 0, "type": "PLANNER_RESPONSE", "status": "DONE", "tool_calls": [{"name": "run_command", "args": {"CommandLine": "cargo check"}}]}),
        ]);
        std::fs::File::options().write(true).open(&sub_log).unwrap()
            .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(now - 100)).unwrap();
        let status_path = hangar_antigravity::status::path(data, PARENT).unwrap();
        std::fs::create_dir_all(status_path.parent().unwrap()).unwrap();
        std::fs::write(&status_path, json!({"subagents": [{"role": "Reviewer", "status": "completed"}]}).to_string()).unwrap();
        std::fs::File::options().write(true).open(&status_path).unwrap()
            .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(now - 20)).unwrap();
        assert_eq!(agy_active_subagent_age(&brain, PARENT, 900.0, now as f64), None);

        // Role duplicado com outro item ainda running mantém a proteção e conta como ativo.
        std::fs::write(&status_path, json!({"subagents": [
            {"role": "Reviewer", "status": "completed"},
            {"role": "Reviewer", "status": "running"}
        ]}).to_string()).unwrap();
        std::fs::File::options().write(true).open(&status_path).unwrap()
            .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(now - 10)).unwrap();
        assert!(agy_active_subagent_age(&brain, PARENT, 900.0, now as f64).is_some());
    }

    #[test]
    fn claude_completed_notification_quoting_waiting_phrase_in_result_closes_open_bg() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("s.jsonl");
        write(&parent, &[]);
        let sub = dir.path().join("s/subagents/agent-quote.jsonl");
        write(&sub, &[
            json!({"type": "user", "timestamp": "2026-12-10T10:00:00Z", "message": {"role": "user", "content": "faz"}}),
            json!({"type": "assistant", "timestamp": "2026-12-10T10:00:01Z", "message": {"role": "assistant", "stop_reason": "tool_use", "content": [
                {"type": "tool_use", "id": "bg1", "name": "Bash", "input": {"command": "sleep 5", "run_in_background": true}}
            ]}}),
            json!({"type": "user", "timestamp": "2026-12-10T10:00:02Z", "message": {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "bg1", "content": "Command running in background with ID: cmd_1"}
            ]}}),
            json!({"type": "user", "timestamp": "2026-12-10T10:00:05Z", "message": {"role": "user", "content":
                "<task-notification><task-id>cmd_1</task-id><summary>completed</summary><result>log citou is waiting on its own background work</result></task-notification>"
            }}),
            json!({"type": "assistant", "timestamp": "2026-12-10T10:00:06Z", "message": {"role": "assistant", "stop_reason": "end_turn", "content": [
                {"type": "text", "text": "pronto"}
            ]}}),
        ]);
        let item = list_subagents("claude", &parent).into_iter().find(|i| i["agentId"] == "quote").unwrap();
        assert_eq!(item["state"], "finished");
        assert_eq!(item["endedAt"], "2026-12-10T10:00:06Z");
    }
}
