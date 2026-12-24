// crates/hangar-server/src/subagents.rs
//! `GET /api/sessions/{name}/subagents[/{agent_id}]`: os subagentes da conversa que o Rust escolheu
//! para a sessão (a da lista, ou a que o hub confirmou), nunca "o transcript mais novo do cwd".
//! Portado de backend/app/subagents.py, com o mesmo JSON nos três layouts:
//!   Claude `<transcript sem .jsonl>/subagents/agent-<id>.jsonl` (+ `.meta.json`),
//!   Kimi   `<sessão>/agents/<id>/wire.jsonl` ao lado do `agents/main/wire.jsonl`,
//!   Pi     `<transcript sem .jsonl>/<taskId>/run-<n>/session.jsonl` (só o run mais alto).
//!   OpenCode o formato do Claude, gravado por `runtime/opencode_link/children.rs`,
//!   Codex  rollouts da mesma conta com `parent_thread_id` igual à conversa principal.
mod codex;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use axum::extract::{ConnectInfo, Path as UrlPath, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use hangar_api::chat::{ChatEvent, ChatKind};
use hangar_api::session::SessionRow;
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::interactions::InteractionBinding;
use crate::list::capped::{Capped, SESSION_CAP};
use crate::plugin::{AgentLife, AgentSend, AgentState};
use crate::routes::{AppState, cors, gate, pass, route_failed};
use crate::side::Binding;
use crate::transcript::{LineParser, Provider, decode_line};

const LIST_TAIL: usize = 12;
const DETAIL_TAIL: usize = 40;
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

/// `{"<agentId>": {"state": running|completed|failed|stopped, "start_time": ms, "end_time": ms|null}}` do ator; o começo
/// só o OpenCode diz.
fn headless_lives(map: &Value) -> HashMap<String, AgentLife> {
    map.as_object().into_iter().flatten().filter_map(|(id, v)| {
        let state = match v.get("state").and_then(Value::as_str)? {
            "running" => AgentState::Running,
            "completed" => AgentState::Finished,
            "failed" | "stopped" => AgentState::Failed,
            _ => return None,
        };
        let at = |name: &str| v.get(name).and_then(Value::as_i64)
            .and_then(chrono::DateTime::from_timestamp_millis).map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        Some((id.clone(), AgentLife { state, ended_at: at("end_time"), since: at("start_time") }))
    }).collect()
}

/// O ciclo que o ator leu (`runtime`, no formato de `headless_lives`) vence o aviso do plugin, id por id. Devolve o
/// começo que o plugin tinha para cada Running que o ator relê sem começo.
pub(crate) fn merge_lives(lives: &mut HashMap<String, AgentLife>, runtime: &Value) -> HashMap<String, String> {
    let mut resumed_at = HashMap::new();
    for (id, life) in headless_lives(runtime) {
        if life.state == AgentState::Running && life.since.is_none()
            && let Some(since) = lives.get(&id).and_then(|previous| previous.since.clone()) {
            resumed_at.insert(id.clone(), since);
        }
        lives.insert(id, life);
    }
    resumed_at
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

/// O que a vista do ator do OpenCode diz das filhas além do ciclo de cada uma.
#[derive(Default)]
struct OpenCodeFamily {
    known: Map<String, Value>,
    /// O ator já sabe quem são, ou não está abrindo a conversa: quem ficou fora do mapa não roda.
    settled: bool,
}

impl OpenCodeFamily {
    fn of(view: &Value) -> Self {
        let known = view["subagents"].as_object().cloned();
        let settled = known.is_some() || (view["ready"] != true && view["iniciando"] != true);
        Self { known: known.unwrap_or_default(), settled }
    }

    /// O OpenCode é quem sabe: rodando, o fim que o arquivo mostra é o de uma resposta anterior.
    fn prepare(&self, a: &mut Map<String, Value>) {
        let Some(child) = a.get("agentId").and_then(Value::as_str).and_then(|id| self.known.get(id)) else { return };
        if child["state"] == "running" { for key in ["state", "endedAt", "finished"] { a.remove(key); } }
        if child["behind"] == true { a.insert("ilegivel".into(), json!(true)); }
    }

    /// Filhas cuja conversa nunca chegou ao disco: entram na lista como ilegíveis, em vez de sumirem dela.
    fn unread(&self, jsonl: &Path) -> Vec<Map<String, Value>> {
        let dir = jsonl.with_extension("").join("subagents");
        self.known.iter().filter(|(id, child)| child["behind"] == true && !dir.join(format!("agent-{id}.jsonl")).is_file())
            .map(|(id, child)| unreadable(id, child["start_time"].as_f64().unwrap_or(0.0) / 1000.0)).collect()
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
            None => opencode.settled = true,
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
            let gone = parent_dead || (opencode.settled && life.is_none());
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
                .map(|rows| json!(rows.into_iter().chain(opencode.unread(&jsonl)).map(&mut fill).collect::<Vec<_>>())),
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
        Ok(Ok(v)) => reply(StatusCode::OK, v, headers),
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
                let status = if error.code == "erro_subagente_mensagem_sem_resposta" { StatusCode::GATEWAY_TIMEOUT }
                    else if error.code.starts_with("erro_subagente") { StatusCode::CONFLICT } else { StatusCode::SERVICE_UNAVAILABLE };
                refusal(status, &error.code, &error.message, &headers)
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

fn opencode_refusal(error: &crate::runtime::protocol::RuntimeError, headers: &HeaderMap) -> Response {
    let status = match error.code.as_str() {
        "erro_subagente_mensagem_sem_resposta" => StatusCode::GATEWAY_TIMEOUT,
        code if code.starts_with("erro_subagente_") => StatusCode::CONFLICT,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    };
    reply(status, json!({"detail": {"code": error.code, "params": {"reason": error.message}, "msg": error.message, "reason": error.message}}), headers)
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

// ── leitura ───────────────────────────────────────────────────────────────────

/// Todos os subagentes da conversa, do mais recém-escrito pro mais antigo.
pub fn list_subagents(provider: &str, jsonl: &Path) -> Vec<Map<String, Value>> {
    if provider == "codex" { return codex::list(jsonl); }
    let mut out = Vec::new();
    if let Some((brain, conversation)) = agy_place(provider, jsonl) {
        let ids = hangar_antigravity::paths::subagent_ids(&brain, &conversation).unwrap_or_else(|error| {
            tracing::warn!(code = "agy_subagents_unreadable", kind = ?error.kind(), "subagents: pasta de subagentes do Antigravity ilegível");
            Vec::new()
        });
        let signals = if ids.is_empty() { AgyParentSignals::default() } else { agy_parent_signals(jsonl) };
        let statusline = if ids.is_empty() { None } else { read_agy_statusline(&brain, &conversation) };
        for id in ids {
            let descriptor = hangar_antigravity::paths::subagent_descriptor(&brain, &conversation, &id).unwrap_or_default();
            let killed = hangar_antigravity::paths::subagent_state(&brain, &conversation, &id).as_deref() == Some(AGY_KILLED);
            if let Some((mut agent, f)) = read_agent_agy(&brain, &descriptor, &id, LIST_TAIL, killed) {
                apply_agy_signals(&mut agent, &f, &id, killed, &signals, statusline.as_ref());
                out.push(agent);
            }
        }
    } else if let Some(root) = pi_agents_dir(provider, jsonl) {
        for task in sorted_dirs(&root) {
            let Some(run) = pi_run_dir(&task) else { continue };
            let id = file_name(&task);
            out.push(read_agent_pi(&task, &run, LIST_TAIL).unwrap_or_else(|| unreadable(&id, mtime(&run.join("session.jsonl")))));
        }
    } else if let Some(root) = kimi_agents_dir(jsonl) {
        for d in sorted_dirs(&root) {
            let id = file_name(&d);
            if id == "main" {
                continue;
            }
            out.push(read_agent_kimi(&d, LIST_TAIL).unwrap_or_else(|| unreadable(&id, mtime(&d.join("wire.jsonl")))));
        }
    } else {
        let mut files: Vec<PathBuf> = std::fs::read_dir(jsonl.with_extension("").join("subagents")).into_iter().flatten().flatten()
            .map(|e| e.path())
            .filter(|p| { let n = file_name(p); n.starts_with("agent-") && n.ends_with(".jsonl") })
            .collect();
        files.sort();
        for f in files {
            let id = claude_id(&f);
            out.push(read_agent_claude(&f, LIST_TAIL).unwrap_or_else(|| unreadable(&id, mtime(&f))));
        }
    }
    out.sort_by(|a, b| num(b, "mtime").total_cmp(&num(a, "mtime")));
    out
}

/// Um subagente com a cauda maior e, com `events != 0`, o transcript dele nos `ChatEvent` do chat.
/// None = não existe (404); arquivo existente e ilegível volta marcado `ilegivel`.
pub fn get_subagent(provider: &str, jsonl: &Path, agent_id: &str, events: i64) -> Option<Map<String, Value>> {
    if provider == "codex" { return codex::get(jsonl, agent_id, events); }
    let limit = usize::try_from(events.max(0)).unwrap_or(0);
    let (mut a, file, kind) = if let Some((brain, conversation)) = agy_place(provider, jsonl) {
        // A lista mostra o subagente mesmo com o descritor ilegível: o detalhe abre o mesmo.
        let ids = hangar_antigravity::paths::subagent_ids(&brain, &conversation)
            .map_err(|error| tracing::warn!(code = "agy_subagents_unreadable", kind = ?error.kind(), "subagents: pasta de subagentes do Antigravity ilegível")).ok()?;
        if !ids.iter().any(|id| id == agent_id) { return None; }
        let descriptor = hangar_antigravity::paths::subagent_descriptor(&brain, &conversation, agent_id).unwrap_or_default();
        let killed = hangar_antigravity::paths::subagent_state(&brain, &conversation, agent_id).as_deref() == Some(AGY_KILLED);
        let (mut agent, f) = read_agent_agy(&brain, &descriptor, agent_id, DETAIL_TAIL, killed)?;
        let signals = agy_parent_signals(jsonl);
        let statusline = read_agy_statusline(&brain, &conversation);
        apply_agy_signals(&mut agent, &f, agent_id, killed, &signals, statusline.as_ref());
        (agent, f, Layout::Agy)
    } else if let Some(root) = pi_agents_dir(provider, jsonl) {
        let task = child(&root, agent_id)?;
        let run = pi_run_dir(&task)?;
        let f = run.join("session.jsonl");
        (read_agent_pi(&task, &run, DETAIL_TAIL).unwrap_or_else(|| unreadable(agent_id, mtime(&f))), f, Layout::Pi)
    } else if let Some(root) = kimi_agents_dir(jsonl) {
        if agent_id == "main" {
            return None;
        }
        let d = child(&root, agent_id)?;
        let f = d.join("wire.jsonl");
        if !f.is_file() {
            return None;
        }
        (read_agent_kimi(&d, DETAIL_TAIL).unwrap_or_else(|| unreadable(agent_id, mtime(&f))), f, Layout::Kimi)
    } else {
        if agent_id.contains(['/', '\\']) || agent_id.contains(':') {
            return None;
        }
        let f = jsonl.with_extension("").join("subagents").join(format!("agent-{agent_id}.jsonl"));
        if !f.is_file() {
            return None;
        }
        (read_agent_claude(&f, DETAIL_TAIL).unwrap_or_else(|| unreadable(agent_id, mtime(&f))), f, Layout::Claude)
    };
    if a.contains_key("ilegivel") || events == 0 {
        return Some(a);
    }
    // Falha de leitura deixa a chave ausente: lista vazia diria "nenhuma ferramenta chamada".
    if let Some(ev) = tail_events(&file, limit, kind) {
        a.insert("events".into(), serde_json::to_value(ev).unwrap_or(Value::Array(Vec::new())));
    }
    Some(a)
}

#[derive(Clone, Copy)]
enum Layout {
    Claude,
    Kimi,
    Pi,
    Agy,
}

/// Pasta filha de nome `id`, conferida pelo caminho resolvido: `..`, caminho absoluto, `D:x` e
/// symlink para fora da pasta não abrem nada.
fn child(base: &Path, id: &str) -> Option<PathBuf> {
    let d = base.join(id);
    let real = std::fs::canonicalize(&d).ok()?;
    (real.parent()? == std::fs::canonicalize(base).ok()?).then_some(d)
}

fn sorted_dirs(root: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(root).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    v.sort();
    v
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn claude_id(f: &Path) -> String {
    let stem = f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    stem.strip_prefix("agent-").map(str::to_owned).unwrap_or(stem)
}

fn mtime(f: &Path) -> f64 {
    f.metadata().and_then(|m| m.modified()).ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0.0, |d| d.as_secs_f64())
}

fn num(a: &Map<String, Value>, k: &str) -> f64 {
    a.get(k).and_then(Value::as_f64).unwrap_or(0.0)
}

/// Linhas JSON-objeto do arquivo, uma por vez: o transcript inteiro em `Value` custava várias
/// vezes o tamanho dele. None se não abriu; item None = falha de leitura no meio (já registrada).
fn objects(f: &Path) -> Option<impl Iterator<Item = Option<Map<String, Value>>>> {
    let file = File::open(f).map_err(|e| tracing::warn!("subagents: não consegui ler {}: {e}", f.display())).ok()?;
    let shown = f.display().to_string();
    Some(BufReader::new(file).split(b'\n').filter_map(move |line| match line {
        Err(e) => {
            tracing::warn!("subagents: não consegui ler {shown}: {e}");
            Some(None)
        }
        Ok(line) => match decode_line(&line) {
            Some(Value::Object(o)) => Some(Some(o)),
            _ => None,
        },
    }))
}

fn s<'a>(o: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    o.get(k).and_then(Value::as_str)
}

fn chars(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

/// Texto de um `content` (string ou lista de blocos `text`).
fn text_of(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(t)) => t.clone(),
        Some(Value::Array(blocks)) => blocks.iter().filter_map(Value::as_object)
            .filter(|b| s(b, "type") == Some("text"))
            .map(|b| s(b, "text").unwrap_or("")).collect::<Vec<_>>().join(" ").trim().to_owned(),
        _ => String::new(),
    }
}

/// Uma linha curta do que a tool está tocando: caminho, comando ou padrão.
fn tool_target(name: &str, input: Option<&Value>) -> String {
    let Some(inp) = input.and_then(Value::as_object) else { return String::new() };
    for k in ["file_path", "path", "notebook_path"] {
        if let Some(v) = s(inp, k) {
            return v.to_owned();
        }
    }
    // Case-fold: o Pi chama a tool de `bash`.
    if name.eq_ignore_ascii_case("bash") {
        return s(inp, "command").unwrap_or("").to_owned();
    }
    if matches!(name, "exec_command" | "functions.exec_command") {
        return s(inp, "cmd").unwrap_or("").to_owned();
    }
    ["pattern", "query", "url", "prompt", "description"].iter().find_map(|k| s(inp, k)).unwrap_or("").to_owned()
}

/// O que as três leituras acumulam, no mesmo dicionário de saída.
#[derive(Clone, Default)]
struct Acc {
    prompt: Option<String>,
    agent_type: Option<String>,
    tools: Vec<(String, usize)>,
    calls: Vec<Value>,
    last_text: String,
    started: String,
    updated: String,
}

impl Acc {
    fn when(&mut self, ts: String) {
        if self.started.is_empty() {
            self.started = ts.clone();
        }
        self.updated = ts;
    }

    fn call(&mut self, name: &str, input: Option<&Value>) {
        match self.tools.iter_mut().find(|(n, _)| n == name) {
            Some((_, c)) => *c += 1,
            None => self.tools.push((name.to_owned(), 1)),
        }
        self.calls.push(json!({"name": name, "target": chars(&tool_target(name, input), 200)}));
    }

    fn into_map(mut self, id: &str, mtime: f64, tail: usize) -> Map<String, Value> {
        // Estável: empate fica na ordem em que a tool apareceu, como o `sorted` do Python.
        self.tools.sort_by_key(|(_, c)| std::cmp::Reverse(*c));
        let total: usize = self.tools.iter().map(|(_, c)| c).sum();
        let recent = self.calls.split_off(self.calls.len().saturating_sub(tail));
        let Value::Object(m) = json!({
            "agentId": id, "agentType": self.agent_type, "prompt": self.prompt,
            "startedAt": self.started, "updatedAt": self.updated, "mtime": mtime,
            "toolCalls": total,
            "tools": self.tools.iter().map(|(n, c)| json!({"name": n, "count": c})).collect::<Vec<_>>(),
            "recent": recent, "lastText": chars(&self.last_text, 2000),
        }) else { unreachable!() };
        m
    }
}

/// Subagente que existe mas não deu pra ler agora: aparece marcado em vez de sumir da lista.
fn unreadable(id: &str, mtime: f64) -> Map<String, Value> {
    let Value::Object(m) = json!({"agentId": id, "agentType": null, "prompt": null, "startedAt": "", "updatedAt": "",
        "mtime": mtime, "toolCalls": 0, "tools": [], "recent": [], "lastText": "", "ilegivel": true}) else { unreachable!() };
    m
}

// ── Claude ────────────────────────────────────────────────────────────────────

const FORK_DIRECTIVE: &str = "\nYour directive: ";
static TEAMMATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)^\s*<teammate-message\b[^>]*>\n?(.*?)\n?</teammate-message>\s*$").unwrap());

type FileStamp = (std::time::SystemTime, u64);
type ClaudeStamp = (FileStamp, Option<FileStamp>);

/// Teto de entradas nos caches de resumo de subagentes: sessões ativas acumulam dezenas de subagentes.
const SUBAGENT_CAP: usize = SESSION_CAP * 4;

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = path.metadata().ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

fn system_time_secs(t: std::time::SystemTime) -> f64 {
    t.duration_since(std::time::UNIX_EPOCH).ok().map_or(0.0, |d| d.as_secs_f64())
}

/// Resumo por (arquivo, cauda); a lista é pedida a cada 5 s enquanto a sessão trabalha e só o
/// arquivo que cresceu precisa ser relido.
static CLAUDE_AGENTS: LazyLock<Mutex<Capped<(PathBuf, usize), (ClaudeStamp, Map<String, Value>)>>> =
    LazyLock::new(|| Mutex::new(Capped::new(SUBAGENT_CAP)));

fn read_agent_claude(f: &Path, tail: usize) -> Option<Map<String, Value>> {
    let stamp = file_stamp(f).map(|main| (main, file_stamp(&f.with_extension("meta.json"))));
    let key = (f.to_path_buf(), tail);
    if let Some(stamp) = stamp
        && let Some((seen, agent)) = CLAUDE_AGENTS.lock().unwrap_or_else(PoisonError::into_inner).get(&key)
        && *seen == stamp
    {
        return Some(agent.clone());
    }
    let agent = parse_agent_claude(f, tail)?;
    if let Some(stamp) = stamp {
        CLAUDE_AGENTS.lock().unwrap_or_else(PoisonError::into_inner).insert(key, (stamp, agent.clone()));
    }
    Some(agent)
}

/// Extrai o identificador alfanumérico logo após um marcador no texto de resultado de ferramenta.
fn word_after<'a>(text: &'a str, marker: &str) -> Option<&'a str> {
    let rest = text[text.find(marker)? + marker.len()..].trim_start();
    let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')).unwrap_or(rest.len());
    (end > 0).then(|| &rest[..end])
}

/// Só o `<summary>` indica espera interina: `<result>` de uma conclusão pode citar a frase.
fn is_waiting_notification(notification: &str) -> bool {
    notification.split_once("<summary>")
        .and_then(|(_, rest)| rest.split_once("</summary>"))
        .is_some_and(|(summary, _)| summary.contains("is waiting on its own background work"))
}

/// Rastreia tarefas em segundo plano abertas pelo próprio subagente Claude para não marcá-lo como
/// encerrado enquanto espera o próprio trabalho de fundo.
fn track_claude_bg_user(r: &Map<String, Value>, content: Option<&Value>, bg_pending: &mut HashSet<String>, open_bg: &mut HashSet<String>) {
    if let Some(Value::Array(blocks)) = content {
        for b in blocks.iter().filter_map(Value::as_object).filter(|b| s(b, "type") == Some("tool_result")) {
            let Some(tuid) = s(b, "tool_use_id") else { continue };
            if !bg_pending.remove(tuid) { continue; }
            let result_text = text_of(b.get("content"));
            let launched = r.get("toolUseResult").and_then(Value::as_object).and_then(|res| {
                s(res, "backgroundTaskId").or_else(|| (s(res, "status") == Some("async_launched")).then(|| s(res, "agentId")).flatten())
            }).or_else(|| word_after(&result_text, "Command running in background with ID:"))
              .or_else(|| result_text.contains("Async agent launched").then(|| word_after(&result_text, "agentId:")).flatten());
            if let Some(id) = launched { open_bg.insert(id.to_owned()); }
        }
    }
    let full = text_of(content);
    let mut rest = full.as_str();
    while let Some((_, after_open)) = rest.split_once("<task-notification>") {
        let (block, tail) = after_open.split_once("</task-notification>").unwrap_or((after_open, ""));
        rest = tail;
        if is_waiting_notification(block) { continue; }
        if let Some((_, after_id)) = block.split_once("<task-id>")
            && let Some((id, _)) = after_id.split_once("</task-id>")
        {
            open_bg.remove(id.trim());
        }
    }
}

fn parse_agent_claude(f: &Path, tail: usize) -> Option<Map<String, Value>> {
    let mut acc = Acc::default();
    let mut failed = false;
    let mut model = None;
    let mut interrupted = None;
    let mut bg_pending: HashSet<String> = HashSet::new();
    let mut open_bg: HashSet<String> = HashSet::new();
    let mut turn_ended: Option<String> = None;
    for r in objects(f)? {
        let r = r?;
        if let Some(ts) = s(&r, "timestamp") {
            acc.when(ts.to_owned());
        }
        let message = r.get("message").and_then(Value::as_object);
        let content = message.and_then(|m| m.get("content"));
        let kind = s(&r, "type");
        if matches!(kind, Some("user" | "assistant")) {
            interrupted = (kind == Some("user") && text_of(content).starts_with("[Request interrupted by user"))
                .then(|| s(&r, "timestamp").map(str::to_owned));
        }
        if kind == Some("user") {
            turn_ended = None;
            track_claude_bg_user(&r, content, &mut bg_pending, &mut open_bg);
        }
        if kind == Some("assistant") {
            // Erro de API gravado como última resposta (529, 429); resposta normal depois desfaz.
            failed = r.get("isApiErrorMessage") == Some(&Value::Bool(true));
            // Erro de API vem com modelo `<synthetic>`: não é quem respondeu.
            if let Some(m) = message.and_then(|m| s(m, "model")).filter(|m| !m.is_empty() && *m != "<synthetic>") {
                model = Some(m.to_owned());
            }
        }
        if kind == Some("user") && acc.prompt.is_none() {
            let mut t = text_of(content);
            if !t.is_empty() {
                if t.trim_start().starts_with("<fork-boilerplate>") && t.contains(FORK_DIRECTIVE) {
                    t = t.split_once(FORK_DIRECTIVE).map(|(_, d)| d.trim().to_owned()).unwrap_or(t);
                } else if let Some(m) = TEAMMATE.captures(&t).and_then(|c| c.get(1)) {
                    t = m.as_str().trim().to_owned();
                }
                acc.prompt = Some(t);
            }
        } else if kind == Some("assistant") {
            let mut has_tool_use = false;
            if let Some(Value::Array(blocks)) = content {
                for b in blocks.iter().filter_map(Value::as_object) {
                    match s(b, "type") {
                        Some("tool_use") => {
                            has_tool_use = true;
                            let name = s(b, "name").filter(|n| !n.is_empty()).unwrap_or("?");
                            if matches!(name, "Bash" | "Agent")
                                && b.get("input").and_then(Value::as_object).and_then(|i| i.get("run_in_background")) == Some(&Value::Bool(true))
                                && let Some(id) = s(b, "id")
                            {
                                bg_pending.insert(id.to_owned());
                            }
                            // O `Poll` só espera pelo script: não é ação do subagente.
                            if name != "Poll" { acc.call(name, b.get("input")); }
                        }
                        Some("text") => {
                            let t = s(b, "text").unwrap_or("").trim();
                            if !t.is_empty() {
                                acc.last_text = t.to_owned();
                            }
                        }
                        _ => {}
                    }
                }
            }
            let stop = message.and_then(|m| s(m, "stop_reason"));
            if !failed && !has_tool_use && open_bg.is_empty() && matches!(stop, Some("end_turn" | "stop_sequence" | "max_tokens" | "refusal")) {
                turn_ended = s(&r, "timestamp").map(str::to_owned).or_else(|| Some(ms_iso(Some(&json!(mtime(f) * 1000.0)))));
            } else {
                turn_ended = None;
            }
        }
    }
    let meta = std::fs::read(f.with_extension("meta.json")).ok().and_then(|b| decode_line(&b));
    acc.agent_type = meta.as_ref().and_then(|m| m.get("agentType")).and_then(Value::as_str).map(str::to_owned);
    let mut m = acc.into_map(&claude_id(f), mtime(f), tail);
    // A frase curta que o agente deu ao lançar: o pedido inteiro raramente abre dizendo o que fazer.
    if let Some(description) = meta.as_ref().and_then(|m| m.get("description")).and_then(Value::as_str) {
        m.insert("description".into(), json!(description));
    }
    // Só a falha: quem diz que terminou é o tool_result no transcript do pai.
    m.insert("failed".into(), Value::Bool(failed));
    // Interrompido não manda aviso ao pai: sem isto o agente ficaria "rodando" para sempre.
    if let Some(ended) = interrupted {
        m.insert("state".into(), json!("failed"));
        m.insert("endedAt".into(), json!(ended));
    } else if let Some(ended) = finished_in_meta(f, meta.as_ref()) {
        m.insert("state".into(), json!("finished"));
        m.insert("endedAt".into(), json!(ended));
    } else if let Some(ended) = turn_ended {
        m.insert("state".into(), json!("finished"));
        m.insert("endedAt".into(), json!(ended));
    }
    if let Some(model) = model { m.insert("model".into(), Value::String(model)); }
    Some(m)
}

/// O Claude Code regrava o `.meta.json` com `finished` no fim de cada execução, e o agente lançado de dentro de
/// um script não avisa o fim ao plugin nem ao runtime. Escrita do agente depois disso é retomada.
fn finished_in_meta(f: &Path, meta: Option<&Value>) -> Option<String> {
    if meta?.get("finished") != Some(&Value::Bool(true)) { return None; }
    let done = f.with_extension("meta.json").metadata().and_then(|m| m.modified()).ok()?;
    let wrote = f.metadata().and_then(|m| m.modified()).ok()?;
    // A última linha do agente chega ao disco logo depois do `.meta.json`.
    (wrote <= done + Duration::from_secs(2))
        .then(|| chrono::DateTime::<chrono::Utc>::from(done).to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
}

// ── Kimi ──────────────────────────────────────────────────────────────────────

/// A pasta `brain` e a conversa de uma sessão Antigravity: os subagentes moram em
/// `brain/<conversa>/.system_generated/subagents/<id>.json`, cada um com conversa própria em `brain/<id>`.
fn agy_place(provider: &str, jsonl: &Path) -> Option<(PathBuf, String)> {
    if provider != "antigravity" { return None; }
    hangar_antigravity::paths::place_of_transcript(jsonl)
}

/// O subagente pelo leitor do chat: o pedido é o primeiro recado do principal. O arquivo do `agy` mantém
/// `SUBAGENT_STATE_ALIVE` mesmo quando o subagente terminou o turno ou foi cancelado pelo pai; o fim vem do
/// próprio transcript (`PLANNER_RESPONSE` DONE sem pendências), do cancelamento forçado no pai, do erro ou de `KILLED`.
/// `None` só para id que não é UUID; transcript que não abre volta marcado `ilegivel`.
const AGY_ALIVE: &str = "SUBAGENT_STATE_ALIVE";
const AGY_KILLED: &str = "SUBAGENT_STATE_KILLED";
/// Marcas de leitura rápida antes de decodificar a linha: o principal tem milhares de passos.
const AGY_DIED_MARK: &[u8] = b"encountered an error";
const AGY_FORCE_CANCEL_MARK: &[u8] = b"All your subagents and background tasks have been stopped due to user force cancellation";

/// Folga entre o aviso do sistema e a última escrita do subagente que morreu.
const AGY_REVIVED_AFTER_SECS: f64 = 60.0;
/// Folga curta para o último flush do subagente ao receber o cancelamento forçado do pai.
const AGY_CANCEL_FLUSH_SECS: f64 = 5.0;
/// Retrato da statusline só decide se for mais recente que a última escrita do subagente.
const AGY_STATUSLINE_GRACE_SECS: f64 = 2.0;

#[derive(Clone, Default)]
struct AgyParentSignals {
    died: HashMap<String, f64>,
    last_force_cancel_at: Option<f64>,
}

static AGY_PARENT_SIGNALS: LazyLock<Mutex<Capped<PathBuf, (FileStamp, AgyParentSignals)>>> =
    LazyLock::new(|| Mutex::new(Capped::new(SESSION_CAP)));

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

/// Sinais do transcript do principal sobre subagentes: morte por erro (cota, rede) e cancelamento forçado em bloco.
fn agy_parent_signals(parent: &Path) -> AgyParentSignals {
    let stamp = file_stamp(parent);
    if let Some(stamp) = stamp
        && let Some((seen, signals)) = AGY_PARENT_SIGNALS.lock().unwrap_or_else(PoisonError::into_inner).get(parent)
        && *seen == stamp
    {
        return signals.clone();
    }
    let file = match File::open(parent) {
        Ok(file) => file,
        Err(error) => {
            tracing::warn!(code = "agy_parent_unreadable", kind = ?error.kind(), "subagents: transcript do principal do Antigravity ilegível");
            return AgyParentSignals::default();
        }
    };
    let mut signals = AgyParentSignals::default();
    let mut complete = true;
    let fallback_mtime = stamp.map_or_else(|| mtime(parent), |(t, _)| system_time_secs(t));
    for line in BufReader::new(file).split(b'\n') {
        let line = match line {
            Ok(line) => line,
            Err(error) => {
                tracing::warn!(code = "agy_parent_unreadable", kind = ?error.kind(), "subagents: leitura do transcript do principal do Antigravity parou");
                complete = false;
                break;
            }
        };
        let has_died = contains_bytes(&line, AGY_DIED_MARK);
        let has_cancel = contains_bytes(&line, AGY_FORCE_CANCEL_MARK);
        if !has_died && !has_cancel { continue; }
        let Some(value) = decode_line(&line).filter(|value| value["type"] == "SYSTEM_MESSAGE") else { continue };
        let parsed_at = value["created_at"].as_str()
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
            .map(|t| t.timestamp_millis() as f64 / 1000.0);
        if has_died && let Some(id) = value["content"].as_str().and_then(crate::transcript::agy_failed_subagent) {
            signals.died.insert(id, parsed_at.unwrap_or(0.0));
        }
        if has_cancel && value["content"].as_str().is_some_and(crate::transcript::agy_is_force_cancellation) {
            let at = parsed_at.unwrap_or(fallback_mtime);
            signals.last_force_cancel_at = Some(signals.last_force_cancel_at.map_or(at, |prev| prev.max(at)));
        }
    }
    if complete && let Some(stamp) = stamp {
        AGY_PARENT_SIGNALS.lock().unwrap_or_else(PoisonError::into_inner).insert(parent.to_path_buf(), (stamp, signals.clone()));
    }
    signals
}

/// O agy revive o subagente morto quando o principal lhe manda outra mensagem: escrita bem depois do aviso é vida.
/// Um erro relatado depois de um turno concluído (ex.: falha ao tentar reviver) sobrescreve o `finished` anterior,
/// salvo quando o subagente foi explicitamente encerrado (`KILLED`).
fn mark_died(agent: &mut Map<String, Value>, transcript: &Path, died_at: f64, killed: bool) {
    if killed { return; }
    let mt = mtime(transcript);
    if mt > died_at + AGY_REVIVED_AFTER_SECS { return; }
    if agent.get("state").and_then(Value::as_str) == Some("finished") && died_at <= mt + 1.0 { return; }
    agent.insert("state".into(), json!("failed"));
    if died_at > 0.0 {
        agent.insert("endedAt".into(), json!(ms_iso(Some(&json!(died_at * 1000.0)))));
    }
}

/// Cancelamento forçado encerra todos os subagentes sem trocar o JSON para `KILLED`; escrita posterior indica revivificação.
fn mark_force_cancelled(agent: &mut Map<String, Value>, transcript: &Path, cancelled_at: f64) {
    if matches!(agent.get("state").and_then(Value::as_str), Some("finished" | "failed")) { return; }
    let mt = mtime(transcript);
    if mt > cancelled_at + AGY_CANCEL_FLUSH_SECS { return; }
    let end_ts = if cancelled_at > 0.0 { cancelled_at } else { mt };
    agent.insert("state".into(), json!("finished"));
    agent.insert("endedAt".into(), json!(ms_iso(Some(&json!(end_ts * 1000.0)))));
}

fn read_agy_statusline(brain: &Path, conversation: &str) -> Option<(f64, Value)> {
    let data = brain.parent()?;
    let path = hangar_antigravity::status::path(data, conversation)?;
    let status_mtime = mtime(&path);
    let snapshot = hangar_antigravity::status::read(data, conversation)?;
    Some((status_mtime, snapshot))
}

/// A statusline traz subagentes só por `role` (sem UUID): só afirma desfecho quando mais nova que a escrita
/// do subagente e nenhum item com o mesmo `role` consta como `running`.
fn agy_statusline_state(role: &str, sub_mtime: f64, status_mtime: f64, snapshot: &Value) -> Option<&'static str> {
    if role.trim().is_empty() || status_mtime <= sub_mtime + AGY_STATUSLINE_GRACE_SECS { return None; }
    let matches: Vec<&str> = snapshot["subagents"].as_array().into_iter().flatten()
        .filter(|sub| sub["role"].as_str() == Some(role))
        .filter_map(|sub| sub["status"].as_str())
        .collect();
    if matches.is_empty() || matches.iter().any(|st| *st == "running") { return None; }
    Some(if matches.iter().all(|st| *st == "failed") { "failed" } else { "finished" })
}

fn mark_agy_statusline(agent: &mut Map<String, Value>, transcript: &Path, status_mtime: f64, snapshot: &Value) {
    if matches!(agent.get("state").and_then(Value::as_str), Some("finished" | "failed")) { return; }
    let sub_mtime = mtime(transcript);
    let Some(role) = agent.get("nickname").and_then(Value::as_str) else { return };
    let Some(state) = agy_statusline_state(role, sub_mtime, status_mtime, snapshot) else { return };
    agent.insert("state".into(), json!(state));
    agent.insert("endedAt".into(), json!(ms_iso(Some(&json!(sub_mtime * 1000.0)))));
}

fn apply_agy_signals(
    agent: &mut Map<String, Value>,
    transcript: &Path,
    id: &str,
    killed: bool,
    signals: &AgyParentSignals,
    statusline: Option<&(f64, Value)>,
) {
    if let Some(at) = signals.died.get(id) { mark_died(agent, transcript, *at, killed); }
    if let Some(at) = signals.last_force_cancel_at { mark_force_cancelled(agent, transcript, at); }
    if let Some((status_mtime, snapshot)) = statusline { mark_agy_statusline(agent, transcript, *status_mtime, snapshot); }
}

#[derive(Clone)]
struct AgyCached {
    base: Map<String, Value>,
    errored: bool,
    completed: bool,
    ended_at: Option<String>,
    mtime: f64,
}

static AGY_AGENTS: LazyLock<Mutex<Capped<(PathBuf, usize), (FileStamp, AgyCached)>>> =
    LazyLock::new(|| Mutex::new(Capped::new(SUBAGENT_CAP)));

fn parse_agent_agy(f: &Path, id: &str, tail: usize, file_mtime: f64) -> Option<AgyCached> {
    let file = File::open(f).ok()?;
    let mut stream = crate::transcript::AgyStream::for_transcript(Some(f));
    let mut acc = Acc::default();
    let mut errored = false;
    let mut turn_done = false;
    let mut step_running = false;
    let mut pending_calls: usize = 0;
    let mut open_bg: HashSet<String> = HashSet::new();
    let mut ended_at: Option<String> = None;
    for line in BufReader::new(file).split(b'\n') {
        let line = line.ok()?;
        let Some(value) = decode_line(&line) else { continue };
        let kind = value["type"].as_str();
        let status = value["status"].as_str();
        errored = kind == Some("ERROR_MESSAGE");
        for ev in stream.feed(&value) {
            if let Some(ts) = ev.ts { acc.when(ms_iso(Some(&json!(ts * 1000.0)))); }
            match ev.kind {
                ChatKind::UserMsg if acc.prompt.is_none() => {
                    let main = format!("[de: {}] ", crate::transcript::AGY_MAIN_SENDER);
                    acc.prompt = ev.text.as_deref().map(|t| t.strip_prefix(main.as_str()).unwrap_or(t).to_owned());
                }
                ChatKind::ToolUse => acc.call(ev.tool_name.as_deref().unwrap_or("?"), ev.tool_input.map(Value::Object).as_ref()),
                ChatKind::AssistantMsg => if let Some(text) = ev.text.as_deref().map(str::trim).filter(|t| !t.is_empty()) { acc.last_text = text.to_owned(); },
                ChatKind::ToolResult => {
                    if let Some(bg_id) = ev.bg_agent_id.as_deref() {
                        open_bg.insert(bg_id.to_owned());
                    }
                    if let Some(task) = ev.result.as_deref().and_then(|res| res.strip_prefix("Command running in background with ID: ")) {
                        open_bg.insert(task.trim().to_owned());
                    }
                    if let Some(task) = ev.tool_use_id.as_deref().and_then(|tid| tid.strip_prefix("task:")) {
                        open_bg.remove(task);
                    }
                }
                _ => {}
            }
        }
        if matches!(status, Some("RUNNING" | "PENDING")) {
            step_running = true;
            turn_done = false;
        } else {
            step_running = false;
            match kind {
                Some("USER_INPUT" | "CHECKPOINT" | "ERROR_MESSAGE") => {
                    pending_calls = 0;
                    turn_done = false;
                }
                Some("SYSTEM_MESSAGE") => {
                    let content = value["content"].as_str().unwrap_or("");
                    // Mensagem de alta prioridade (pedido novo ou retomada pelo pai) inicia turno novo.
                    if content.contains("[Message]") && !content.contains("priority=MESSAGE_PRIORITY_LOW") {
                        pending_calls = 0;
                        turn_done = false;
                    }
                }
                Some("PLANNER_RESPONSE") => {
                    let calls = value["tool_calls"].as_array().map_or(0, Vec::len);
                    pending_calls = calls;
                    if calls == 0 && status == Some("DONE") && open_bg.is_empty() {
                        turn_done = true;
                        ended_at = value["created_at"].as_str().map(str::to_owned);
                    } else {
                        turn_done = false;
                    }
                }
                Some("GENERIC" | "RUN_COMMAND") => {
                    pending_calls = pending_calls.saturating_sub(1);
                    turn_done = false;
                }
                _ => {}
            }
        }
    }
    let completed = turn_done && !step_running && pending_calls == 0 && open_bg.is_empty();
    Some(AgyCached { base: acc.into_map(id, file_mtime, tail), errored, completed, ended_at, mtime: file_mtime })
}

fn read_cached_agy(f: &Path, id: &str, tail: usize) -> Option<AgyCached> {
    let stamp = file_stamp(f);
    let key = (f.to_path_buf(), tail);
    if let Some(stamp) = stamp
        && let Some((seen, parsed)) = AGY_AGENTS.lock().unwrap_or_else(PoisonError::into_inner).get(&key)
        && *seen == stamp
    {
        return Some(parsed.clone());
    }
    let file_mtime = stamp.map_or_else(|| mtime(f), |(t, _)| system_time_secs(t));
    let parsed = parse_agent_agy(f, id, tail, file_mtime)?;
    if let Some(stamp) = stamp {
        AGY_AGENTS.lock().unwrap_or_else(PoisonError::into_inner).insert(key, (stamp, parsed.clone()));
    }
    Some(parsed)
}

fn read_agent_agy(brain: &Path, descriptor: &Value, id: &str, tail: usize, killed: bool) -> Option<(Map<String, Value>, PathBuf)> {
    let f = hangar_antigravity::paths::transcript_in(brain, id)?;
    let Some(cached) = read_cached_agy(&f, id, tail) else {
        return Some((unreadable(id, mtime(&f)), f));
    };
    // `descriptor` e `killed` vêm do JSON de estado fora do transcript e podem mudar sem reescrever o JSONL.
    let mut m = cached.base;
    if let Some(agent_type) = descriptor["typeName"].as_str() {
        m.insert("agentType".into(), Value::String(agent_type.to_owned()));
    }
    if let Some(role) = descriptor["role"].as_str().filter(|r| !r.trim().is_empty()) {
        m.insert("nickname".into(), role.into());
    }
    let (ended_state, ended_at) = if killed {
        (Some("finished"), ms_iso(Some(&json!(cached.mtime * 1000.0))))
    } else if cached.errored {
        (Some("failed"), ms_iso(Some(&json!(cached.mtime * 1000.0))))
    } else if cached.completed {
        (Some("finished"), cached.ended_at.unwrap_or_else(|| ms_iso(Some(&json!(cached.mtime * 1000.0)))))
    } else {
        (None, String::new())
    };
    if let Some(state) = ended_state {
        m.insert("state".into(), json!(state));
        m.insert("endedAt".into(), json!(ended_at));
    }
    Some((m, f))
}

/// Menor idade (em segundos desde a última escrita) entre subagentes Antigravity ainda em execução
/// dentro da janela `window_s`; `None` quando não há atividade recente de subagente ativo.
pub(crate) fn agy_active_subagent_age(brain: &Path, conversation: &str, window_s: f64, now_epoch_s: f64) -> Option<f64> {
    if !window_s.is_finite() || window_s <= 0.0 { return None; }
    let ids = hangar_antigravity::paths::subagent_ids(brain, conversation).ok()?;
    if ids.is_empty() { return None; }
    let signals = hangar_antigravity::paths::transcript_in(brain, conversation)
        .map(|p| agy_parent_signals(&p))
        .unwrap_or_default();
    let statusline = read_agy_statusline(brain, conversation);
    let mut best_age: Option<f64> = None;
    for id in ids {
        if hangar_antigravity::paths::subagent_state(brain, conversation, &id).as_deref() != Some(AGY_ALIVE) {
            continue;
        }
        let Some(transcript) = hangar_antigravity::paths::transcript_in(brain, &id) else { continue };
        let (file_mtime, has_transcript) = if let Some(stamp) = file_stamp(&transcript) {
            (system_time_secs(stamp.0), true)
        } else {
            // Subagente recém-criado ainda sem transcript: confere o descritor `<id>.json`.
            let desc = hangar_antigravity::paths::subagents_dir(brain, conversation).join(format!("{id}.json"));
            let Some(stamp) = file_stamp(&desc) else { continue };
            (system_time_secs(stamp.0), false)
        };
        let age_s = (now_epoch_s - file_mtime).max(0.0);
        if age_s >= window_s { continue; }
        if let Some(&died_at) = signals.died.get(&id) && file_mtime <= died_at + AGY_REVIVED_AFTER_SECS {
            continue;
        }
        if let Some(cancelled_at) = signals.last_force_cancel_at && file_mtime <= cancelled_at + AGY_CANCEL_FLUSH_SECS {
            continue;
        }
        if has_transcript && read_cached_agy(&transcript, &id, LIST_TAIL).is_some_and(|c| c.errored || c.completed) {
            continue;
        }
        if let Some((status_mtime, snapshot)) = &statusline
            && let Some(role) = hangar_antigravity::paths::subagent_descriptor(brain, conversation, &id)
                .as_ref()
                .and_then(hangar_antigravity::paths::subagent_name)
            && agy_statusline_state(&role, file_mtime, *status_mtime, snapshot).is_some()
        {
            continue;
        }
        best_age = Some(best_age.map_or(age_s, |b| b.min(age_s)));
    }
    best_age
}

/// A pasta `agents/` quando o transcript é o `agents/main/wire.jsonl` do Kimi.
fn kimi_agents_dir(jsonl: &Path) -> Option<PathBuf> {
    let main = jsonl.parent()?;
    let agents = main.parent()?;
    (file_name(jsonl) == "wire.jsonl" && file_name(main) == "main" && file_name(agents) == "agents").then(|| agents.to_path_buf())
}

/// Epoch em milissegundos -> ISO, como o `datetime.isoformat()` do Python.
fn ms_iso(ms: Option<&Value>) -> String {
    let Some(ms) = ms.filter(|v| v.is_number()).and_then(Value::as_f64).filter(|m| *m > 0.0) else { return String::new() };
    let Some(dt) = chrono::DateTime::from_timestamp_micros((ms * 1000.0).round() as i64) else { return String::new() };
    if dt.timestamp_subsec_micros() == 0 { dt.format("%Y-%m-%dT%H:%M:%S+00:00").to_string() } else { dt.format("%Y-%m-%dT%H:%M:%S%.6f+00:00").to_string() }
}

fn truthy(v: Option<&Value>) -> Option<&Value> {
    v.filter(|v| !matches!(v, Value::Null | Value::Bool(false)) && v.as_f64() != Some(0.0) && v.as_str() != Some(""))
}

static KIMI_AGENTS: LazyLock<Mutex<Capped<(PathBuf, usize), (FileStamp, Map<String, Value>)>>> =
    LazyLock::new(|| Mutex::new(Capped::new(SUBAGENT_CAP)));

fn read_agent_kimi(d: &Path, tail: usize) -> Option<Map<String, Value>> {
    let f = d.join("wire.jsonl");
    let stamp = file_stamp(&f);
    let key = (f.clone(), tail);
    if let Some(stamp) = stamp
        && let Some((seen, agent)) = KIMI_AGENTS.lock().unwrap_or_else(PoisonError::into_inner).get(&key)
        && *seen == stamp
    {
        return Some(agent.clone());
    }
    let file_mtime = stamp.map_or_else(|| mtime(&f), |(t, _)| system_time_secs(t));
    let agent = parse_agent_kimi(d, &f, tail, file_mtime)?;
    if let Some(stamp) = stamp {
        KIMI_AGENTS.lock().unwrap_or_else(PoisonError::into_inner).insert(key, (stamp, agent.clone()));
    }
    Some(agent)
}

fn parse_agent_kimi(d: &Path, f: &Path, tail: usize, file_mtime: f64) -> Option<Map<String, Value>> {
    let mut acc = Acc::default();
    let mut ended = false;
    let mut failed = false;
    for r in objects(f)? {
        let r = r?;
        let when = ms_iso(truthy(r.get("time")).or(r.get("created_at")));
        if !when.is_empty() {
            acc.when(when);
        }
        match s(&r, "type") {
            Some("profile.bind") => {
                if let Some(v) = s(&r, "profileName") {
                    acc.agent_type = Some(v.to_owned());
                }
            }
            Some("turn.prompt") => {
                ended = false;
                failed = false;
                if acc.prompt.is_none() {
                    let parts: Vec<&str> = r.get("input").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object)
                        .filter(|b| s(b, "type") == Some("text")).map(|b| s(b, "text").unwrap_or("")).collect();
                    // O bloco <git-context> é igual em todos os subagentes: viraria o título de todos.
                    let joined = parts.join(" ");
                    let text = joined.find("</git-context>").map_or(joined.as_str(), |i| &joined[i + "</git-context>".len()..]).trim();
                    if !text.is_empty() {
                        acc.prompt = Some(text.to_owned());
                    }
                }
            }
            Some("turn.ended") => {
                ended = true;
                failed = matches!(s(&r, "reason"), Some("failed" | "error" | "aborted" | "cancelled" | "interrupted"));
            }
            Some("turn.aborted" | "turn.failed" | "turn.cancelled") => {
                ended = true;
                failed = true;
            }
            _ => {}
        }
        let Some(ev) = r.get("event").and_then(Value::as_object) else { continue };
        match s(ev, "type") {
            Some("tool.call") => acc.call(s(ev, "name").filter(|n| !n.is_empty()).unwrap_or("?"), ev.get("args")),
            Some("content.part") => {
                if let Some(part) = ev.get("part").and_then(Value::as_object).filter(|p| s(p, "type") == Some("text")) {
                    let t = s(part, "text").unwrap_or("").trim();
                    if !t.is_empty() {
                        acc.last_text = t.to_owned();
                    }
                }
            }
            _ => {}
        }
    }
    let mut m = acc.into_map(&file_name(d), file_mtime, tail);
    // O Kimi diz sozinho que o subagente acabou (`turn.ended` no próprio wire).
    m.insert("finished".into(), Value::Bool(ended));
    if failed {
        m.insert("state".into(), json!("failed"));
        let ended_at = m.get("updatedAt").filter(|v| v.as_str().is_some_and(|t| !t.is_empty())).cloned().unwrap_or(Value::Null);
        m.insert("endedAt".into(), ended_at);
    }
    Some(m)
}

/// `adapters/kimi/transcript.parse_obj`: o wire nos `ChatEvent` do chat.
fn kimi_events(obj: &Map<String, Value>) -> Vec<ChatEvent> {
    let ts = obj.get("time").filter(|v| v.is_number()).and_then(Value::as_f64).map(|t| t / 1000.0);
    let ev_of = |kind, id: &str| ChatEvent { ts, ..crate::transcript::event(kind, id.to_owned()) };
    if s(obj, "type") == Some("context.append_message") {
        let Some(msg) = obj.get("message").and_then(Value::as_object) else { return Vec::new() };
        let from_user = msg.get("origin").and_then(Value::as_object).is_some_and(|o| s(o, "kind") == Some("user"));
        if s(msg, "role") != Some("user") || !from_user {
            return Vec::new();
        }
        let base = s(msg, "id").unwrap_or("");
        return msg.get("content").and_then(Value::as_array).into_iter().flatten().enumerate()
            .filter_map(|(k, b)| {
                let b = b.as_object().filter(|b| s(b, "type") == Some("text"))?;
                let t = s(b, "text").filter(|t| !t.trim().is_empty())?;
                let id = if k == 0 { base.to_owned() } else { format!("{base}:{k}") };
                Some(ChatEvent { text: Some(t.to_owned()), ..ev_of(ChatKind::UserMsg, &id) })
            })
            .collect();
    }
    if s(obj, "type") != Some("context.append_loop_event") {
        return Vec::new();
    }
    let Some(ev) = obj.get("event").and_then(Value::as_object) else { return Vec::new() };
    let eid = s(ev, "uuid").unwrap_or("");
    match s(ev, "type") {
        Some("content.part") => {
            let Some(part) = ev.get("part").and_then(Value::as_object) else { return Vec::new() };
            if s(part, "type") == Some("text") && s(part, "text").is_some_and(|t| !t.trim().is_empty()) {
                return vec![ChatEvent { text: s(part, "text").map(str::to_owned), ..ev_of(ChatKind::AssistantMsg, eid) }];
            }
            match s(part, "think") {
                Some(t) if s(part, "type") == Some("think") && !t.trim().is_empty() => vec![ChatEvent { text: Some(t.to_owned()), ..ev_of(ChatKind::Thinking, eid) }],
                _ => Vec::new(),
            }
        }
        Some("tool.call") => vec![ChatEvent {
            tool_name: s(ev, "name").map(str::to_owned),
            tool_input: Some(ev.get("args").and_then(Value::as_object).cloned().unwrap_or_default()),
            tool_use_id: s(ev, "toolCallId").map(str::to_owned),
            ..ev_of(ChatKind::ToolUse, eid)
        }],
        Some("tool.result") => {
            let result = ev.get("result");
            let is_error = result.and_then(Value::as_object).and_then(|r| r.get("isError")).is_some_and(|v| truthy(Some(v)).is_some());
            let text = match result {
                Some(Value::Object(r)) => match r.get("output") {
                    Some(Value::String(o)) => o.clone(),
                    _ => crate::transcript::pyjson::dumps_unicode(result.unwrap(), false),
                },
                Some(Value::String(t)) => t.clone(),
                _ => String::new(),
            };
            // O tool.result não tem `uuid`: o id sai do toolCallId, com prefixo para não colidir.
            let cid = [s(ev, "toolCallId"), s(ev, "parentUuid"), Some(eid)].into_iter().flatten().find(|c| !c.is_empty()).unwrap_or("");
            let id = if cid.is_empty() { String::new() } else { format!("res:{cid}") };
            vec![ChatEvent { tool_use_id: s(ev, "toolCallId").map(str::to_owned), result: Some(text), is_error: Some(is_error),
                ..ev_of(ChatKind::ToolResult, &id) }]
        }
        _ => Vec::new(),
    }
}

// ── Pi ────────────────────────────────────────────────────────────────────────

static RUN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^run-(\d+)$").unwrap());
static SUB_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^subagent-(.+?)-[0-9a-f]{8}-[0-9a-f-]+-\d+$").unwrap());
static ANSI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-9;:?]*[ -/]*[@-~]").unwrap());
/// `stopReason` que encerra o run; `toolUse` é "vou chamar mais uma ferramenta".
const PI_ENDED: [&str; 5] = ["stop", "error", "length", "aborted", "cancelled"];
const PI_FAILED: [&str; 3] = ["error", "aborted", "cancelled"];

/// A pasta dos subagentes de um transcript do Pi: `<transcript sem .jsonl>/`.
fn pi_agents_dir(provider: &str, jsonl: &Path) -> Option<PathBuf> {
    let d = jsonl.with_extension("");
    (provider == "pi" && jsonl.extension().is_some_and(|e| e == "jsonl") && d.is_dir()).then_some(d)
}

/// O `run-<n>` mais alto com `session.jsonl`: os outros são retentativas abandonadas.
fn pi_run_dir(task: &Path) -> Option<PathBuf> {
    std::fs::read_dir(task).ok()?.flatten()
        .filter_map(|e| {
            let n: u64 = RUN.captures(&e.file_name().to_string_lossy())?.get(1)?.as_str().parse().ok()?;
            e.path().join("session.jsonl").is_file().then(|| (n, e.path()))
        })
        .max_by_key(|(n, _)| *n)
        .map(|(_, p)| p)
}

static PI_AGENTS: LazyLock<Mutex<Capped<(PathBuf, usize), (FileStamp, Map<String, Value>)>>> =
    LazyLock::new(|| Mutex::new(Capped::new(SUBAGENT_CAP)));

fn read_agent_pi(task: &Path, run: &Path, tail: usize) -> Option<Map<String, Value>> {
    let f = run.join("session.jsonl");
    let stamp = file_stamp(&f);
    let key = (f.clone(), tail);
    if let Some(stamp) = stamp
        && let Some((seen, agent)) = PI_AGENTS.lock().unwrap_or_else(PoisonError::into_inner).get(&key)
        && *seen == stamp
    {
        return Some(agent.clone());
    }
    let file_mtime = stamp.map_or_else(|| mtime(&f), |(t, _)| system_time_secs(t));
    let agent = parse_agent_pi(task, &f, tail, file_mtime)?;
    if let Some(stamp) = stamp {
        PI_AGENTS.lock().unwrap_or_else(PoisonError::into_inner).insert(key, (stamp, agent.clone()));
    }
    Some(agent)
}

fn parse_agent_pi(task: &Path, f: &Path, tail: usize, file_mtime: f64) -> Option<Map<String, Value>> {
    let mut acc = Acc::default();
    let mut last: (Option<String>, Option<String>) = (None, None);
    for r in objects(f)? {
        let r = r?;
        if let Some(ts) = s(&r, "timestamp") {
            acc.when(ts.to_owned());
        }
        if s(&r, "type") == Some("session_info") && acc.agent_type.is_none() {
            acc.agent_type = SUB_NAME.captures(s(&r, "name").unwrap_or("")).and_then(|c| c.get(1)).map(|m| m.as_str().to_owned());
            continue;
        }
        if s(&r, "type") != Some("message") {
            continue;
        }
        let Some(msg) = r.get("message").and_then(Value::as_object) else { continue };
        let Some(blocks) = msg.get("content").and_then(Value::as_array) else { continue };
        let role = s(msg, "role");
        last = (role.map(str::to_owned), s(msg, "stopReason").map(str::to_owned));
        if role == Some("user") && acc.prompt.is_none() {
            let t = text_of(msg.get("content"));
            if !t.is_empty() {
                acc.prompt = Some(t);
            }
        } else if role == Some("assistant") {
            for b in blocks.iter().filter_map(Value::as_object) {
                match s(b, "type") {
                    Some("toolCall") => acc.call(s(b, "name").filter(|n| !n.is_empty()).unwrap_or("?"), b.get("arguments")),
                    Some("text") => {
                        let t = s(b, "text").unwrap_or("").trim();
                        if !t.is_empty() {
                            acc.last_text = t.to_owned();
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    let finished = last.0.as_deref() == Some("assistant") && last.1.as_deref().is_some_and(|r| PI_ENDED.contains(&r));
    let failed = last.0.as_deref() == Some("assistant") && last.1.as_deref().is_some_and(|r| PI_FAILED.contains(&r));
    let mut m = acc.into_map(&file_name(task), file_mtime, tail);
    // O pai do Pi nunca cita o taskId: sem isto todo subagente ficaria "rodando" pra sempre.
    m.insert("finished".into(), Value::Bool(finished));
    if failed {
        m.insert("state".into(), json!("failed"));
        let ended_at = m.get("updatedAt").filter(|v| v.as_str().is_some_and(|t| !t.is_empty())).cloned().unwrap_or(Value::Null);
        m.insert("endedAt".into(), ended_at);
    }
    Some(m)
}

/// `adapters/pi/transcript.parse_obj`: uma linha do Pi nos `ChatEvent` do chat.
fn pi_events(obj: &Map<String, Value>) -> Vec<ChatEvent> {
    let clean = |t: &str| {
        let mut out = ANSI.replace_all(t, "").into_owned();
        crate::transcript::py::scrub_str(&mut out);
        out
    };
    if s(obj, "type") != Some("message") {
        return Vec::new();
    }
    let Some(msg) = obj.get("message").and_then(Value::as_object) else { return Vec::new() };
    let Some(content) = msg.get("content").and_then(Value::as_array) else { return Vec::new() };
    let node = s(obj, "id").unwrap_or("");
    let ts = msg.get("timestamp").filter(|v| v.is_number()).and_then(Value::as_f64).map(|t| t / 1000.0);
    let ev_of = |kind, k: usize| ChatEvent { ts, ..crate::transcript::event(kind, if k == 0 { node.to_owned() } else { format!("{node}:{k}") }) };
    let blocks = content.iter().enumerate().filter_map(|(k, b)| b.as_object().map(|b| (k, b)));
    match s(msg, "role") {
        Some("toolResult") => {
            let text: Vec<String> = blocks.filter_map(|(_, b)| match s(b, "type") {
                Some("text") => Some(clean(s(b, "text").unwrap_or(""))),
                Some("image") => Some(format!("[imagem {}]", s(b, "mimeType").filter(|m| !m.is_empty()).unwrap_or("desconhecida"))),
                _ => None,
            }).filter(|p| !p.is_empty()).collect();
            vec![ChatEvent { tool_use_id: s(msg, "toolCallId").map(str::to_owned), result: Some(text.join("\n")),
                is_error: Some(truthy(msg.get("isError")).is_some()), ..ev_of(ChatKind::ToolResult, 0) }]
        }
        Some("user") => blocks.filter(|(_, b)| s(b, "type") == Some("text") && s(b, "text").is_some_and(|t| !t.trim().is_empty()))
            .map(|(k, b)| ChatEvent { text: Some(clean(s(b, "text").unwrap_or(""))), ..ev_of(ChatKind::UserMsg, k) })
            .collect(),
        Some("assistant") => {
            let cache_read = msg.get("usage").and_then(Value::as_object).and_then(|u| u.get("cacheRead")).and_then(Value::as_u64);
            blocks.filter_map(|(k, b)| match s(b, "type") {
                Some("text") if s(b, "text").is_some_and(|t| !t.trim().is_empty()) =>
                    Some(ChatEvent { text: Some(clean(s(b, "text").unwrap_or(""))), cache_read, ..ev_of(ChatKind::AssistantMsg, k) }),
                Some("thinking") if s(b, "thinking").is_some_and(|t| !t.trim().is_empty()) =>
                    Some(ChatEvent { text: Some(clean(s(b, "thinking").unwrap_or(""))), ..ev_of(ChatKind::Thinking, k) }),
                Some("toolCall") => Some(ChatEvent {
                    tool_name: s(b, "name").map(str::to_owned),
                    tool_input: Some(b.get("arguments").and_then(Value::as_object).cloned().unwrap_or_default()),
                    tool_use_id: s(b, "id").map(str::to_owned),
                    ..ev_of(ChatKind::ToolUse, k)
                }),
                _ => None,
            }).collect()
        }
        _ => Vec::new(),
    }
}

/// A cauda do transcript do subagente nos `ChatEvent` do chat; None se não deu pra ler.
fn tail_events(f: &Path, limit: usize, layout: Layout) -> Option<Vec<ChatEvent>> {
    let file = File::open(f).map_err(|e| tracing::warn!("subagents: não consegui ler os eventos de {}: {e}", f.display())).ok()?;
    let mut out = VecDeque::with_capacity(limit.min(1024));
    let mut claude = LineParser::new(Provider::Claude);
    let mut agy = crate::transcript::AgyStream::for_transcript(Some(f));
    let mut offset = 0u64;
    for line in BufReader::new(file).split(b'\n') {
        let line = line.map_err(|e| tracing::warn!("subagents: não consegui ler os eventos de {}: {e}", f.display())).ok()?;
        let evs = match layout {
            Layout::Claude => claude.feed(&line, offset),
            Layout::Agy => match decode_line(&line) { Some(value) => agy.feed(&value), None => Vec::new() },
            Layout::Kimi | Layout::Pi => match decode_line(&line) {
                Some(Value::Object(o)) => if matches!(layout, Layout::Kimi) { kimi_events(&o) } else { pi_events(&o) },
                _ => Vec::new(),
            },
        };
        offset += line.len() as u64 + 1;
        for mut ev in evs {
            if limit == 0 {
                continue;
            }
            crate::transcript::finish(&mut ev);
            if out.len() == limit {
                out.pop_front();
            }
            out.push_back(ev);
        }
    }
    Some(out.into())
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
            ]).unwrap();
            std::fs::write(path.with_extension("meta.json"), r#"{"agentType":"explore","description":"Ler"}"#).unwrap();
        };
        for id in ["ses_again", "ses_stopped", "ses_gone"] { copy(id); }
        let detail = get_subagent("opencode", &jsonl, "ses_again", 10).unwrap();
        assert_eq!((&detail["agentType"], &detail["prompt"], &detail["lastText"]), (&json!("explore"), &json!("leia"), &json!("achei")));
        assert!(detail["events"].as_array().unwrap().iter().any(|event| event["text"] == "achei"));

        let view = json!({"ready": true, "subagents": {"ses_again": {"state": "running", "start_time": 2_500, "end_time": null, "behind": false},
            "ses_stopped": {"state": "stopped", "start_time": 1, "end_time": 4_000, "behind": true},
            "ses_new": {"state": "running", "start_time": 5_000, "end_time": null, "behind": true}}});
        let (family, lives) = (OpenCodeFamily::of(&view), headless_lives(&view["subagents"]));
        let shown: HashMap<String, Map<String, Value>> = list_subagents("opencode", &jsonl).into_iter().chain(family.unread(&jsonl)).map(|mut a| {
            family.prepare(&mut a);
            let id = a["agentId"].as_str().unwrap().to_owned();
            let life = lives.get(&id);
            decorate(&mut a, life, message_blocked("opencode"), None);
            finalize_orphaned_state(&mut a, "opencode", family.settled && life.is_none(), None, life);
            (id, a)
        }).collect();
        assert_eq!(shown["ses_again"]["state"], "running", "o fim do arquivo é o da resposta anterior");
        assert_eq!(shown["ses_again"]["canMessage"], true);
        assert_eq!((&shown["ses_stopped"]["state"], &shown["ses_stopped"]["ilegivel"]), (&json!("failed"), &json!(true)));
        assert_eq!((&shown["ses_new"]["state"], &shown["ses_new"]["ilegivel"]), (&json!("running"), &json!(true)), "sem arquivo, não some da lista");
        assert!(!shown.contains_key("ses_root"));
        assert_eq!(shown["ses_gone"]["state"], "finished");
    }

    #[test]
    fn an_opencode_subagent_unknown_to_the_actor_is_not_running() {
        let settled = |view: Value| OpenCodeFamily::of(&view).settled;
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
