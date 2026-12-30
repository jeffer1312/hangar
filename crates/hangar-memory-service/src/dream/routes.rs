//! Rotas do sonho: as das telas e as que a máquina que sonha chama nos peers. Todas só do dono; o
//! convidado recebe 403. Uma rota que grava memória só aceita a máquina registrada como a que sonha.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::extract::Request;
use axum::http::{Method, StatusCode};
use axum::response::Response;
use chrono::{DateTime, Utc};
use hangar_dream::config::Config;
use hangar_dream::memory::{self, WriteError};
use hangar_dream::project::memory_dir;
use hangar_dream::render::{self, Header};
use hangar_dream::run::review::CRITERIA_VERSION;
use hangar_dream::state::{Mode, ProjectState, State};
use serde::Deserialize;
use serde_json::{json, Value};

use super::round::{self, private, Options, USER_MEMORY_PATH};
use super::{inventory, load_config, load_state, peers, progress, this_machine, Paths, RUNNING, WAKE};
use crate::host::MemoryState;

const ROUTES: &[(&str, &str)] = &[
    ("/api/dream/config", "GET"),
    ("/api/dream/config", "PUT"),
    ("/api/dream/status", "GET"),
    ("/api/dream/events", "GET"),
    ("/api/dream/run", "POST"),
    ("/api/dream/stop", "POST"),
    ("/api/dream/runs", "GET"),
    ("/api/dream/runs/{id}", "GET"),
    ("/api/dream/runs/{id}/calls", "GET"),
    ("/api/dream/runs/{id}/calls/{n}", "GET"),
    ("/api/dream/runs/{id}/undo", "POST"),
    ("/api/dream/project", "PUT"),
    ("/api/dream/projects", "PUT"),
    ("/api/dream/suggestions/dismiss", "POST"),
    ("/api/dream/inventory", "GET"),
    ("/api/dream/transcript", "GET"),
    ("/api/dream/memory", "GET"),
    ("/api/dream/memory", "PUT"),
    ("/api/dream/user-memory", "PUT"),
];

const BODY_LIMIT: usize = 2 * 1024 * 1024;
/// Teto de IDs por pedido em lote: a tela manda no máximo os projetos visíveis.
const PROJECTS_BATCH_LIMIT: usize = 1000;
const USER_MEMORY_LIMIT: usize = 64 * 1024;

pub fn matches(_method: &Method, path: &str) -> bool {
    let path = path.trim_end_matches('/');
    path == "/api/dream" || path.starts_with("/api/dream/")
}

pub async fn route(st: Arc<MemoryState>, peer: std::net::SocketAddr, req: Request) -> Response {
    let headers = req.headers().clone();
    let method = req.method().clone();
    let mut response = route_inner(st, peer, req).await;
    hangar_core::http::cors(&headers, response.headers_mut());
    hangar_core::http_route_response::suppress_head(&method, &mut response);
    response
}

async fn route_inner(st: Arc<MemoryState>, peer: std::net::SocketAddr, req: Request) -> Response {
    let path = req.uri().path().trim_end_matches('/').to_string();
    if let Some(response) = hangar_core::http_cors::preflight(req.method(), req.headers()) {
        return response;
    }
    let decision = hangar_core::http_contract::resolve(ROUTES, req.method().as_str(), &path);
    let forward = st.edge.forward_for(peer, &req);
    if let Some(response) = hangar_core::http_route_response::response(&decision, req.method(), req.uri(), req.headers(), forward.https, "") {
        return response;
    }
    match st.edge.who(peer, &req).await {
        Err(e) => return hangar_core::auth::unavailable(e),
        Ok((_, Some(hangar_core::guest::Caller::Guest(_)))) => return error(403, "guest_forbidden", "convidado não acessa o sonho da memória"),
        _ => {}
    }
    if let Err(response) = st.edge.owner_gate(peer, &req).await {
        return response;
    }
    let legacy = matches!(path.as_str(), "/api/dream/inventory" | "/api/dream/transcript" | "/api/dream/memory" | "/api/dream/user-memory");
    if legacy && !hangar_memory::settings::read(&st.hangar_dir).is_ok_and(|s| !s.enabled) {
        return error(409, "dream_memory_changed", "a memória privada está ativa ou indisponível");
    }
    let query: HashMap<String, String> = form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).into_owned().collect();
    let method = req.method().clone();
    match (method.as_str(), path.as_str()) {
        ("GET", "/api/dream/config") => get_config(&st).await,
        ("PUT", "/api/dream/config") => put_config(&st, req).await,
        ("GET", "/api/dream/status") => status(&st).await,
        ("GET", "/api/dream/events") => events(),
        ("POST", "/api/dream/run") => start(&st, req).await,
        ("POST", "/api/dream/stop") => stop(),
        ("GET", "/api/dream/runs") => runs(&st, &query).await,
        ("PUT", "/api/dream/project") => put_project(&st, &query, req).await,
        ("PUT", "/api/dream/projects") => put_projects(&st, req).await,
        ("POST", "/api/dream/suggestions/dismiss") => dismiss(&st, req).await,
        ("GET", "/api/dream/inventory") => serve_inventory(&st, &query).await,
        ("GET", "/api/dream/transcript") => serve_transcript(&st, &query).await,
        ("GET", "/api/dream/memory") => serve_memory(&st, &query).await,
        ("PUT", "/api/dream/memory") => receive_memory(&st, req).await,
        ("PUT", "/api/dream/user-memory") => receive_user_memory(&st, req).await,
        ("GET", p) if p.starts_with("/api/dream/runs/") && p.contains("/calls") => calls(&st, &p["/api/dream/runs/".len()..], &query),
        ("GET", p) if p.starts_with("/api/dream/runs/") => {
            let (app, run_id) = (st.clone(), p["/api/dream/runs/".len()..].to_owned());
            tokio::task::spawn_blocking(move || run_detail(&app, &run_id)).await.unwrap_or_else(|_| failure("dream_io"))
        }
        ("POST", p) if p.starts_with("/api/dream/runs/") && p.ends_with("/undo") => {
            undo(&st, &p["/api/dream/runs/".len()..p.len() - "/undo".len()], query.get("project").map(String::as_str)).await
        }
        _ => error(404, "not_found", "rota do sonho desconhecida"),
    }
}

fn ok(value: Value) -> Response {
    hangar_core::http::json_response(StatusCode::OK, value)
}

fn error(status: u16, code: &str, msg: &str) -> Response {
    hangar_core::http::detail(StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY), code, msg, json!({}))
}

/// Erro interno com código no começo (`dream_xxx: detalhe`): 409 para estado, 500 para o resto.
fn failure(message: &str) -> Response {
    let code = message.split(':').next().unwrap_or("dream_failed");
    let status = match code {
        "dream_running" | "dream_not_dreamer" | "dream_memory_changed" | "dream_locked" => 409,
        "dream_run_not_found" => 404,
        _ => 500,
    };
    error(status, code, message)
}

/// A rodada grava o `state.json` ao fim de cada projeto: gravar por cima dela perderia uma das duas.
fn round_running() -> Option<Response> {
    RUNNING.lock().unwrap_or_else(|e| e.into_inner()).is_some().then(|| failure("dream_running: uma rodada está em andamento"))
}

async fn body<T: for<'de> Deserialize<'de>>(req: Request) -> Result<T, Response> {
    let bytes = match tokio::time::timeout(Duration::from_secs(15), axum::body::to_bytes(req.into_body(), BODY_LIMIT)).await {
        Ok(Ok(bytes)) => bytes,
        _ => return Err(error(422, "erro_corpo_invalido", "corpo inválido")),
    };
    serde_json::from_slice(&bytes).map_err(|_| error(422, "erro_corpo_invalido", "corpo inválido"))
}

/// A chave do modelo auxiliar, quando o endereço dele é a Anthropic.
fn aux_key(st: &MemoryState) -> Option<String> {
    let values = st.host.runtime_config_or_empty()?;
    let url = values.get("jev_aux_base_url")?.as_str()?;
    let key = values.get("jev_aux_api_key")?.as_str()?;
    (url.contains("api.anthropic.com") && !key.is_empty()).then(|| key.to_string())
}

/// Chave Anthropic ativa do Sonho (catálogo central, `dream/config.json` ou auxiliar Anthropic).
pub(crate) fn anthropic_api_key(st: &MemoryState) -> Option<String> {
    // A chave vinculada no cadastro central já é espelhada no campo do Sonho; uma chave solta do
    // cadastro só entra quando o dono não digitou nem limpou a dele. Configuração ilegível pode
    // esconder a limpeza: sem ela, nenhuma chave.
    let cfg = load_config(st).ok()?;
    let trimmed = cfg.api_key.trim();
    if !trimmed.is_empty() {
        return Some(trimmed.to_owned());
    }
    if cfg.key_cleared {
        return None;
    }
    if let Some(key) = aux_key(st) {
        return Some(key);
    }
    crate::api_keys::anthropic_key(st).map(|key| key.to_string())
}

/// Primeira leitura com a chave vazia: vem a do modelo auxiliar, gravada no campo próprio (depois
/// trocar o auxiliar não tira a chave do sonho).
fn config_with_key(st: &MemoryState) -> Result<Config, String> {
    let mut config = load_config(st)?;
    if config.api_key.is_empty() && !config.key_cleared {
        if let Some(key) = aux_key(st) {
            config.api_key = key;
            config.save(&Paths::of(st).config()).map_err(|e| format!("dream_io: {e}"))?;
        }
    }
    Ok(config)
}

fn config_json(st: &MemoryState, config: &Config) -> Value {
    let mut out = json!({
        "enabled": config.enabled,
        "api_key": hangar_core::credentials::mask_token(&config.api_key),
        "hour": config.hour,
        "project_cap_usd": config.project_cap_usd,
        "month_cap_usd": config.month_cap_usd,
        "rounds_per_night": config.rounds_per_night,
        "machine": config.machine,
        "user_memory": config.user_memory,
        "new_projects_enabled": config.new_projects_enabled,
        "new_projects_mode": config.new_projects_mode,
        "model": config.model,
        "effort": config.effort,
        "models": crate::memory::claude_models::options(st),
        "first_writer": first_writer(st),
        "this_machine": this_machine(st),
    });
    // Sem a memória privada as pastas não valem: a tela as esconde, como num servidor sem o campo.
    if hangar_memory::settings::enabled(&st.hangar_dir) {
        out["project_folders"] = json!(config.project_folders);
    }
    out
}

/// Quem revê as notas antes do Claude, com o modelo que já anota: o modelo do Sonho só entra se ele falhar.
fn first_writer(st: &MemoryState) -> Option<&'static str> {
    use hangar_memory::settings::SummaryMode;
    let memory = hangar_memory::settings::read(&st.hangar_dir).ok().filter(|m| m.enabled)?;
    match memory.summary {
        SummaryMode::OpenRouter => Some("openrouter"),
        SummaryMode::Api => Some("api"),
        SummaryMode::Harness { provider } | SummaryMode::Account { provider, .. } if provider == "codex" => Some("codex"),
        _ => None,
    }
}

async fn get_config(st: &Arc<MemoryState>) -> Response {
    let state = st.clone();
    match tokio::task::spawn_blocking(move || super::with_config_lock(|| config_with_key(&state))).await {
        Ok(Ok(config)) => ok(config_json(st, &config)),
        Ok(Err(e)) => failure(&e),
        Err(_) => failure("dream_io"),
    }
}

#[derive(Deserialize)]
struct ConfigPatch {
    enabled: Option<bool>,
    api_key: Option<String>,
    hour: Option<String>,
    project_cap_usd: Option<f64>,
    #[serde(default, with = "double_option")]
    month_cap_usd: Option<Option<f64>>,
    /// `null` = sem limite.
    #[serde(default, with = "double_option")]
    rounds_per_night: Option<Option<u32>>,
    machine: Option<String>,
    user_memory: Option<bool>,
    new_projects_enabled: Option<bool>,
    new_projects_mode: Option<Mode>,
    /// A lista inteira, em caminhos desta máquina: absolutos ou a partir de `~`.
    project_folders: Option<Vec<String>>,
    model: Option<String>,
    /// Vazio volta ao padrão do modelo.
    effort: Option<String>,
}

mod double_option {
    use serde::{Deserialize, Deserializer};
    pub fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>>(d: D) -> Result<Option<Option<T>>, D::Error> {
        Option::<T>::deserialize(d).map(Some)
    }
}

async fn put_config(st: &Arc<MemoryState>, req: Request) -> Response {
    let patch: ConfigPatch = match body(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    // Um prazo só para as duas buscas: a das pastas de agora, antes de congelar, e a das acrescentadas.
    let deadline = tokio::time::Instant::now() + private::FOLDER_SCAN_WAIT;
    if patch.project_folders.is_some() || patch.new_projects_enabled.is_some() || patch.new_projects_mode.is_some() {
        private::learn_unsaved(st, None, deadline).await;
    }
    let app = st.clone();
    let locked = tokio::task::spawn_blocking(move || super::with_config_lock(|| -> Result<(Config, bool, Vec<String>), Response> {
        let st = &app;
        let mut config = match config_with_key(st) {
            Ok(c) => c,
            Err(e) => return Err(failure(&e)),
        };
        if let Some(v) = patch.enabled {
            config.enabled = v;
        }
        // A tela devolve a máscara quando não mexeu no campo.
        let mut reconcile = false;
        if let Some(key) = patch.api_key.filter(|k| *k != hangar_core::credentials::mask_token(&config.api_key)) {
            let trimmed = key.trim().to_string();
            config.key_cleared = trimmed.is_empty();
            config.api_key = trimmed;
            reconcile = true;
        }
        if let Some(v) = patch.hour {
            config.hour = v;
        }
        if let Some(v) = patch.project_cap_usd {
            config.project_cap_usd = v;
        }
        if let Some(v) = patch.month_cap_usd {
            config.month_cap_usd = v;
        }
        if let Some(v) = patch.rounds_per_night {
            config.rounds_per_night = v;
        }
        if let Some(v) = patch.machine {
            config.machine = v;
        }
        if let Some(v) = patch.user_memory {
            config.user_memory = v;
        }
        if let Some(v) = patch.model {
            config.model = v;
        }
        if let Some(v) = patch.effort {
            config.effort = Some(v).filter(|e| !e.is_empty());
        }
        let previous = config.clone();
        if let Some(v) = patch.new_projects_enabled {
            config.new_projects_enabled = v;
        }
        if let Some(v) = patch.new_projects_mode {
            config.new_projects_mode = v;
        }
        let folders = patch.project_folders.map_or(Ok(()), |list| {
            let own = |folder: String| hangar_core::account_env::expand(&folder, &st.env.home).to_string_lossy().into_owned();
            config.set_project_folders(list.into_iter().map(own).collect())
        });
        if let Err(field) = folders.and_then(|()| config.validate()) {
            return Err(hangar_core::http::detail(StatusCode::UNPROCESSABLE_ENTITY, "dream_invalid_config", "valor inválido", json!({"field": field})));
        }
        let publish = || config.save(&Paths::of(st).config()).map_err(|e| failure(&format!("dream_io: {e}")));
        let choice = |c: &Config| (c.new_projects_enabled, c.new_projects_mode);
        if config.project_folders != previous.project_folders || choice(&config) != choice(&previous) {
            freeze_new_projects(st, &previous, publish)?;
        } else {
            publish()?;
        }
        let added = config.project_folders.iter().filter(|folder| !previous.project_folders.contains(folder)).cloned().collect();
        Ok((config, reconcile, added))
    }))
    .await;
    let (saved, reconcile_key, added_folders) = match locked {
        Ok(Ok(res)) => res,
        Ok(Err(resp)) => return resp,
        Err(_) => return failure("dream_io"),
    };
    if reconcile_key {
        let state = st.clone();
        match tokio::task::spawn_blocking(move || {
            crate::api_keys::reconcile_manual_secret(&state, crate::api_keys::Feature::MemoryDream)
        })
        .await
        {
            Ok(Ok(())) => {}
            Ok(Err(err)) => {
                tracing::warn!(error = %err, "dream: falha ao reconciliar chave com cadastro central");
                return failure(&format!("dream_io: {err}"));
            }
            Err(_) => return failure("dream_io"),
        }
    }
    WAKE.notify_one();
    // A tela relê o status logo depois; varredura longa termina sozinha, sem estourar o prazo dela.
    let scan = private::learn_paths(st, added_folders, deadline).await;
    let mut reply = config_json(st, &saved);
    if let Some(scan) = scan {
        reply["project_folders_scan"] = json!(scan);
    }
    ok(reply)
}

/// Os projetos do acervo sem escolha gravada, pausados inclusive, ficam com a que valia antes da troca
/// dos projetos novos ou das pastas. `publish` grava a configuração nova sob a mesma trava do estado: quem lê os dois
/// (rodada, status) vê o padrão novo só junto com o congelamento.
fn freeze_new_projects(st: &MemoryState, previous: &Config, publish: impl FnOnce() -> Result<(), Response>) -> Result<(), Response> {
    let Ok(memory) = hangar_memory::settings::read(&st.hangar_dir) else { return Err(failure("dream_io")) };
    // A escolha só vale no acervo privado: gravada sem ele, valeria para todos ao ligá-lo.
    if !memory.enabled {
        return Err(error(409, "dream_memory_changed", "a escolha dos projetos novos e das pastas vale só na memória privada"));
    }
    super::with_state_lock(|| {
        if let Some(busy) = round_running() {
            return Err(busy);
        }
        let listed = private::all_listed(&st.hangar_dir, memory.generation).map_err(|e| failure(&e))?;
        let mut state = load_state(st).map_err(|e| failure(&e))?;
        if private::freeze_new(&mut state, previous, &listed) {
            state.save(&Paths::of(st).state()).map_err(|e| failure(&format!("dream_io: {e}")))?;
        }
        publish()
    })
}

async fn status(st: &Arc<MemoryState>) -> Response {
    // Mesma ordem de travas da troca do padrão: projeto sem escolha nunca aparece com o padrão novo
    // antes do congelamento.
    let app = st.clone();
    let snapshot = tokio::task::spawn_blocking(move || {
        super::with_config_lock(|| {
            let config = load_config(&app);
            super::with_state_lock(|| load_state(&app)).map(|state| (state, config))
        })
    })
    .await;
    let (state, config) = match snapshot {
        Ok(Ok(snapshot)) => snapshot,
        Ok(Err(e)) => return failure(&e),
        Err(_) => return failure("dream_io"),
    };
    let me = this_machine(st);
    // O teto acompanha o gasto do mês para quem mostra os dois.
    let cap = config.as_ref().ok().and_then(|c| c.month_cap_usd);
    let Ok(memory) = hangar_memory::settings::read(&st.hangar_dir) else { return failure("dream_io") };
    if memory.enabled {
        // Configuração ilegível não derruba a tela: os projetos sem escolha aparecem pelo padrão.
        let config = config.unwrap_or_else(|e| {
            st.diag.record_line(json!({"evento": "dream.status_config_unreadable", "nivel": "aviso", "codigo": super::code_of(&e)}));
            Config::default()
        });
        let dir = st.hangar_dir.clone();
        return match tokio::task::spawn_blocking(move || {
            private::status(&private::COUNTS, private::STATUS_WAIT, &dir, memory.generation, &state, &config, &me).map(|projects| (state,projects))
        }).await {
            Ok(Ok((state,projects))) => status_response(state,projects,false,cap),
            Ok(Err(e)) => failure(&e),
            Err(_) => failure("dream_io"),
        };
    }
    let index = st.host.search_index();
    // A mesma janela da rodada; "nova" é a mexida depois do último sonho do projeto, que é o que ela lê.
    let since = Some(Utc::now() - chrono::Duration::days(hangar_dream::budget::FIRST_DREAM_DAYS));
    let local = tokio::task::spawn_blocking(move || inventory::local_sessions(&index, since)).await.ok().and_then(Result::ok);
    // Índice ilegível não é "nenhuma sessão nova": a contagem sai `null`.
    if local.is_none() {
        st.diag.record_line(json!({"evento": "dream.status_inventory_failed", "nivel": "aviso", "codigo": "dream_inventory_unavailable"}));
    }
    let new_sessions: Option<BTreeMap<String, usize>> = local.map(|local| {
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for s in &local {
            if let Some(project) = &s.project {
                let key = round::project_key(&state, project, &me);
                let last = state.projects.get(&key).and_then(|p| p.last_dream_at);
                if last.is_none_or(|last| s.mtime > last) {
                    *counts.entry(key).or_default() += 1;
                }
            }
        }
        counts
    });
    let mut machines: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (key, entry) in &state.roots {
        let machine = key.split('/').next().unwrap_or_default().to_string();
        let list = machines.entry(round::project_key(&state, &entry.project, &machine)).or_default();
        if !list.contains(&machine) {
            list.push(machine);
        }
    }
    // O projeto juntado a outro some da lista: as sessões dele já contam no destino.
    let ids: std::collections::BTreeSet<&String> =
        state.projects.keys().chain(machines.keys()).filter(|id| !state.aliases.contains_key(*id) && private::project_id(id).is_none()).collect();
    let projects: Vec<Value> = ids
        .into_iter()
        .map(|id| {
            let p = state.projects.get(id).cloned().unwrap_or_default();
            json!({
                "id": id,
                "name": id.rsplit(['/', ':']).next().unwrap_or(id),
                "path": Value::Null,
                "folder": Value::Null,
                "outside": false,
                "machines": machines.get(id).cloned().unwrap_or_default(),
                "new_sessions": new_sessions.as_ref().map(|n| n.get(id).copied().unwrap_or(0)),
                "enabled": p.enabled, "mode": p.mode, "last_dream_at": p.last_dream_at,
                "last_cost_usd": p.last_cost_usd, "last_run_id": p.last_run_id, "last_error": p.last_error,
                "needs_confirm": id.starts_with("dir:"),
            })
        })
        .collect();
    status_response(state,projects,true,cap)
}

fn status_response(mut state: State, projects: Vec<Value>, legacy: bool, cap: Option<f64>) -> Response {
    if !legacy { state.suggestions.clear(); }
    let running = RUNNING.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let progress = progress::PROGRESS.borrow().clone();
    let mut response = json!({"projects": projects, "month": state.month, "month_cap_usd": cap, "running": running, "progress": progress, "suggestions": state.suggestions, "last_round_at": state.last_round_at,
        "key_no_credit_at": state.key_no_credit.as_ref().map(|r| r.at)});
    if !legacy { response["private_memory"] = json!(true); }
    ok(response)
}

/// Cada mudança do andamento vira um `progress`; o primeiro sai na conexão. Mudanças seguidas se
/// juntam em 300 ms: as linhas dos analisadores chegam várias por segundo.
fn events() -> Response {
    use axum::response::sse::{Event, KeepAlive, Sse};
    use axum::response::IntoResponse;
    use futures_util::StreamExt;
    let rx = progress::PROGRESS.subscribe();
    let event = |value: &Option<progress::Progress>| {
        let data = serde_json::to_string(value).unwrap_or_else(|_| "null".into());
        Ok::<_, std::convert::Infallible>(Event::default().event("progress").data(data))
    };
    let stream = futures_util::stream::unfold((rx, true), move |(mut rx, first)| async move {
        if !first {
            rx.changed().await.ok()?;
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        let current = rx.borrow_and_update().clone();
        let mut out = Vec::new();
        // A rodada acabou: o retrato final vai antes do `null`, que sozinho apagaria o resultado.
        if !first && current.is_none() {
            if let Some(last) = progress::FINISHED.lock().unwrap_or_else(|e| e.into_inner()).clone() {
                out.push(event(&Some(last)));
            }
        }
        out.push(event(&current));
        Some((futures_util::stream::iter(out), (rx, false)))
    })
    .flatten();
    // Evento com nome: comentário de keep-alive não chega ao app, e o leitor do celular fecha o canal
    // depois de um tempo sem evento, no meio de uma chamada longa sem mudança.
    let ping = Event::default().event("ping").data("1");
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(10)).event(ping)).into_response()
}

fn stop() -> Response {
    // Com a marca presa, uma rodada nova não começa (e zera o Parar) entre a conferência e o pedido.
    let running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    if running.is_none() {
        return error(409, "dream_not_running", "nenhuma rodada em andamento");
    }
    progress::stop();
    drop(running);
    ok(json!({"stopping": true}))
}

/// `{run}/calls` (lista) e `{run}/calls/{n}` (detalhe com o pedido e os passos), do projeto `?project=`.
fn calls(st: &MemoryState, rest: &str, query: &HashMap<String, String>) -> Response {
    let mut parts = rest.split('/');
    let (Some(run_id), Some("calls"), n, None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return error(404, "not_found", "rota do sonho desconhecida");
    };
    if !hangar_dream::run::valid_input_name(run_id) {
        return failure("dream_run_not_found");
    }
    let Some(project) = query.get("project") else { return error(422, "erro_corpo_invalido", "falta o projeto") };
    if private::project_id(project).is_some() != hangar_memory::settings::enabled(&st.hangar_dir) {
        return failure("dream_run_not_found");
    }
    let dir = progress::calls_dir(&Paths::of(st).runs(), run_id, project);
    let live = RUNNING.lock().unwrap_or_else(|e| e.into_inner()).as_deref() == Some(run_id);
    let Some(n) = n else {
        return match progress::list_calls(&dir, live) {
            Ok((calls, 0)) => ok(json!({"calls": calls})),
            Ok((calls, unread)) => ok(json!({"calls": calls, "unread": unread})),
            Err(e) => failure(&format!("dream_io: {e}")),
        };
    };
    let Ok(n) = n.parse::<usize>() else { return error(404, "dream_call_not_found", "chamada desconhecida") };
    let mut meta = match progress::read_call(&dir, n) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return error(404, "dream_call_not_found", "chamada desconhecida"),
        Err(e) => return failure(&format!("dream_io: {e}")),
    };
    // Sem os passos, o pedido e o resultado da chamada continuam na tela.
    let steps = progress::read_steps(&dir, n);
    if let Err(error) = &steps {
        if hangar_core::warn_limit::allow(None, "dream_call_unreadable") {
            tracing::warn!(code = "dream_call_unreadable", reason = ?error.kind(), "os passos de uma chamada do Sonho não puderam ser lidos");
        }
        meta.error.get_or_insert_with(|| "dream_steps_unreadable".into());
    }
    let steps = steps.unwrap_or_default();
    if meta.status == "running" {
        meta.steps = steps.len();
        if !live {
            meta.status = "failed".into();
            meta.error = Some("dream_interrupted".into());
        }
    }
    let prompt = std::mem::take(&mut meta.prompt);
    ok(json!({"meta": meta, "prompt": prompt, "steps": steps}))
}

#[derive(Deserialize)]
struct RunBody {
    project: Option<String>,
}

async fn start(st: &Arc<MemoryState>, req: Request) -> Response {
    let run: RunBody = match body(req).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    match load_config(st) {
        Ok(c) if c.machine != this_machine(st) => return failure("dream_not_dreamer: esta máquina não é a que sonha"),
        Err(e) => return failure(&e),
        _ => {}
    }
    match round::start(st, Options { project: run.project, forced: true }).await {
        Ok(run_id) => hangar_core::http::json_response(StatusCode::ACCEPTED, json!({"run_id": run_id})),
        Err(e) => failure(&e),
    }
}

#[derive(Deserialize)]
struct ProjectPatch {
    enabled: Option<bool>,
    mode: Option<Mode>,
    alias_of: Option<String>,
}

async fn put_project(st: &Arc<MemoryState>, query: &HashMap<String, String>, req: Request) -> Response {
    let Some(id) = query.get("id").cloned() else { return error(422, "erro_corpo_invalido", "falta o id") };
    let patch: ProjectPatch = match body(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    if patch.enabled.is_none() {
        private::learn_unsaved(st, Some(vec![id.clone()]), tokio::time::Instant::now() + private::FOLDER_SCAN_WAIT).await;
    }
    let app = st.clone();
    tokio::task::spawn_blocking(move || super::with_state_lock(|| {
        if let Some(busy) = round_running() {
            return busy;
        }
        let (mut state, _) = match patch_projects(&app, std::slice::from_ref(&id), patch.enabled, patch.mode, patch.alias_of.is_some()) {
            Ok(done) => done,
            Err(r) => return r,
        };
        if let Some(target) = patch.alias_of {
            if target.is_empty() || target == id {
                state.aliases.remove(&id);
            } else {
                state.aliases.insert(id, target);
            }
        }
        match state.save(&Paths::of(&app).state()) {
            Ok(()) => ok(json!({"ok": true})),
            Err(e) => failure(&format!("dream_io: {e}")),
        }
    }))
    .await
    .unwrap_or_else(|_| failure("dream_io"))
}

/// Aplica `enabled`/`mode` a cada ID sobre uma só leitura do estado e devolve quantos mudaram
/// de fato. ID sem escolha gravada parte do padrão dele: a camada sem `enabled` no pedido segue os projetos.
fn patch_projects(st: &MemoryState, ids: &[String], enabled: Option<bool>, mode: Option<Mode>, aliasing: bool) -> Result<(State, usize), Response> {
    let mut state = load_state(st).map_err(|e| failure(&e))?;
    let Ok(memory) = hangar_memory::settings::read(&st.hangar_dir) else { return Err(failure("dream_io")) };
    if ids.iter().any(|id| private::project_id(id).is_some() != memory.enabled) || (memory.enabled && aliasing) {
        return Err(error(409, "dream_memory_changed", "projeto fora do acervo ativo"));
    }
    let mut fresh: BTreeMap<&str, ProjectState> = BTreeMap::new();
    if memory.enabled {
        // Só o formato não basta: um ID fora do acervo viraria uma entrada fantasma no estado.
        let listed = private::all_listed(&st.hangar_dir, memory.generation).map_err(|e| failure(&e))?;
        if ids.iter().any(|id| private::layer_of(id).is_none() && !listed.contains_key(id)) {
            return Err(error(422, "erro_corpo_invalido", "projeto fora do acervo"));
        }
        let missing: Vec<&String> = ids.iter().filter(|id| !state.projects.contains_key(*id)).collect();
        if !missing.is_empty() {
            let config = load_config(st).map_err(|e| failure(&e))?;
            fresh = missing.iter().map(|id| (id.as_str(), private::unsaved(&config, id, &listed))).collect();
        }
    }
    let mut changed = 0;
    for id in ids {
        let entry = state.projects.entry(id.clone()).or_insert_with(|| fresh.remove(id.as_str()).unwrap_or_default());
        let before = (entry.enabled, entry.mode);
        if let Some(v) = enabled {
            entry.enabled = v;
        }
        if let Some(v) = mode {
            entry.mode = v;
        }
        if (entry.enabled, entry.mode) != before {
            changed += 1;
        }
    }
    Ok((state, changed))
}

#[derive(Deserialize)]
struct ProjectsPatch {
    ids: Vec<String>,
    enabled: Option<bool>,
    mode: Option<Mode>,
}

/// O "Todos os projetos" da tela: um carregamento e uma gravação para o lote inteiro.
async fn put_projects(st: &Arc<MemoryState>, req: Request) -> Response {
    let patch: ProjectsPatch = match body(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    if patch.ids.is_empty() || patch.ids.len() > PROJECTS_BATCH_LIMIT || (patch.enabled.is_none() && patch.mode.is_none()) {
        return error(422, "erro_corpo_invalido", "ids (1 a 1000) e enabled ou mode");
    }
    let mut ids = patch.ids;
    ids.sort();
    ids.dedup();
    if patch.enabled.is_none() {
        private::learn_unsaved(st, Some(ids.clone()), tokio::time::Instant::now() + private::FOLDER_SCAN_WAIT).await;
    }
    let app = st.clone();
    tokio::task::spawn_blocking(move || super::with_state_lock(|| {
        if let Some(busy) = round_running() {
            return busy;
        }
        let (state, changed) = match patch_projects(&app, &ids, patch.enabled, patch.mode, false) {
            Ok(done) => done,
            Err(r) => return r,
        };
        match state.save(&Paths::of(&app).state()) {
            Ok(()) => ok(json!({"ok": true, "changed": changed})),
            Err(e) => failure(&format!("dream_io: {e}")),
        }
    }))
    .await
    .unwrap_or_else(|_| failure("dream_io"))
}

#[derive(Deserialize)]
struct Dismiss {
    index: usize,
}

async fn dismiss(st: &Arc<MemoryState>, req: Request) -> Response {
    let d: Dismiss = match body(req).await {
        Ok(d) => d,
        Err(r) => return r,
    };
    let app = st.clone();
    tokio::task::spawn_blocking(move || super::with_state_lock(|| {
        if let Some(busy) = round_running() {
            return busy;
        }
        let mut state = match load_state(&app) {
            Ok(s) => s,
            Err(e) => return failure(&e),
        };
        if d.index < state.suggestions.len() {
            state.suggestions.remove(d.index);
        }
        match state.save(&Paths::of(&app).state()) {
            Ok(()) => ok(json!({"ok": true})),
            Err(e) => failure(&format!("dream_io: {e}")),
        }
    }))
    .await
    .unwrap_or_else(|_| failure("dream_io"))
}

/// As rodadas guardadas desde `since` (segundos Unix; sem ele, todas as que ainda não venceram),
/// com o gasto do mês e o teto: a página da memória de outra máquina lê tudo numa chamada.
async fn runs(st: &Arc<MemoryState>, query: &HashMap<String, String>) -> Response {
    let since = match query.get("since").filter(|s| !s.is_empty()) {
        None => 0,
        Some(s) => match s.parse::<i64>() {
            Ok(since) => since,
            Err(_) => return error(422, "erro_corpo_invalido", "since inválido"),
        },
    };
    match peers::local_runs(st, since).await {
        Ok((runs, month, cap)) => ok(json!({"runs": runs, "month": month, "month_cap_usd": cap})),
        Err(e) => failure(&e),
    }
}

fn run_detail(st: &MemoryState, run_id: &str) -> Response {
    let Ok(memory) = hangar_memory::settings::read(&st.hangar_dir) else { return failure("dream_io") };
    let (mut records, bad) = match round::load_records(&Paths::of(st), run_id, None) {
        Ok(loaded) => loaded,
        Err(e) => return failure(&e),
    };
    for record in &mut records {
        if private::project_id(&record.project).is_some() != memory.enabled {
            return failure("dream_run_not_found");
        }
        if memory.enabled {
            private::show_review(&st.hangar_dir, memory.generation, record);
        }
    }
    if !bad.is_empty() {
        // O estado só dá o nome do projeto antigo: sem ele, vale o nome do arquivo.
        let (state, me) = (load_state(st).unwrap_or_default(), this_machine(st));
        records.extend(bad.iter().filter(|b| b.is_private() == memory.enabled).map(|b| b.shown(run_id, &me, &state)));
        if records.is_empty() {
            return failure("dream_run_not_found");
        }
    }
    ok(json!({"run_id": run_id, "projects": records}))
}

/// Grava a memória de antes onde a rodada gravou, só se a pasta ainda for a que a rodada deixou.
/// Com `project`, só aquele projeto volta: a rodada da noite cobre vários.
async fn undo(st: &Arc<MemoryState>, run_id: &str, project: Option<&str>) -> Response {
    if let Some(busy) = round_running() {
        return busy;
    }
    let (app, id, wanted) = (st.clone(), run_id.to_owned(), project.map(str::to_owned));
    let loaded = tokio::task::spawn_blocking(move || -> Result<_, String> {
        let (records, bad) = round::load_records(&Paths::of(&app), &id, wanted.as_deref())?;
        let memory = hangar_memory::settings::read(&app.hangar_dir).map_err(|_| "dream_io".to_owned())?;
        let state = if bad.is_empty() { State::default() } else { load_state(&app).unwrap_or_default() };
        let unread: Vec<String> = bad
            .iter()
            .filter(|b| b.is_private() == memory.enabled)
            .map(|b| wanted.clone().unwrap_or_else(|| b.project(&state)))
            .collect();
        Ok((records, unread, memory))
    })
    .await;
    let (records, unread, memory) = match loaded {
        Ok(Ok(loaded)) => loaded,
        Ok(Err(e)) => return failure(&e),
        Err(_) => return failure("dream_io"),
    };
    let me = this_machine(st);
    if records.iter().any(|record| private::project_id(&record.project).is_some() != memory.enabled) {
        return error(409, "dream_memory_changed", "a rodada pertence a outro acervo");
    }
    let _guard = if memory.enabled { None } else {
        match super::native_guard(&st.hangar_dir, Some(memory.generation)).await {
            Ok(guard) => Some(guard), Err(e) => return failure(&e),
        }
    };
    let (mut results, saved) = if memory.enabled {
        let (app, wanted, machine) = (st.clone(), project.map(str::to_owned), me.clone());
        // A rodada se marca sob a trava do estado: conferida aqui, nenhuma começa entre a restauração e
        // a gravação do estado, nem carrega o estado de antes do Desfazer.
        let undone = tokio::task::spawn_blocking(move || super::with_state_lock(|| {
            if RUNNING.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
                return Err("dream_running: uma rodada está em andamento".to_owned());
            }
            let mut results = Vec::new();
            // Na rodada inteira, projeto em que ela não gravou nada não tem o que voltar nem é falha.
            let undoable = |r: &round::RunRecord| match wanted.as_deref() {
                Some(project) => project == r.project,
                None => r.places.iter().any(|place| !place.after.is_empty()),
            };
            for record in records.iter().filter(|r| undoable(r)) {
                // As notas que o Desfazer apagou levam o uso junto.
                let result = load_state(&app)
                    .and_then(|state| private::undo(&app.hangar_dir, memory.generation, record, &state))
                    .map(|removed| {
                        for (place, ids) in removed {
                            crate::memory::forget_usage(&app, &place, &ids);
                        }
                    });
                results.push(json!({"project":record.project, "machine":machine, "root":record.project, "ok":result.is_ok(), "error":result.err()}));
            }
            let restored = restored_of(records, &results, wanted.as_deref());
            let saved = if restored.is_empty() { Ok(()) } else { reread_restored(&app, &restored, true) };
            Ok((results, saved))
        }))
        .await;
        match undone {
            Ok(Ok(done)) => done,
            Ok(Err(e)) => return failure(&e),
            Err(_) => return failure("dream_io"),
        }
    } else {
        let mut results = Vec::new();
        for record in records.iter().filter(|r| project.map_or(true, |p| p == r.project)) {
            for place in record.places.iter().filter(|p| p.written) {
                let expect = memory::digest(&place.after);
                // Só o código vai na resposta: o erro do peer e o de IO podem trazer caminho ou texto de lá.
                let result: Result<(), String> = match &place.dir {
                    Some(dir) => {
                        let (dir, before) = (PathBuf::from(dir), place.before.clone());
                        tokio::task::spawn_blocking(move || memory::write(&dir, &before, &expect))
                            .await
                            .map_err(|_| "dream_io".to_string())
                            .and_then(|r| r.map_err(|e| e.code().to_string()))
                    }
                    None => peers::memory_put(st, &place.machine, &place.root, &place.before, &expect, &me).await.map_err(|e| super::code_of(&e)),
                };
                results.push(json!({"project": record.project, "machine": place.machine, "root": place.root, "ok": result.is_ok(), "error": result.err()}));
            }
        }
        let restored = restored_of(records, &results, project);
        let saved = if restored.is_empty() {
            Ok(())
        } else {
            let app = st.clone();
            tokio::task::spawn_blocking(move || super::with_state_lock(|| reread_restored(&app, &restored, false)))
                .await
                .unwrap_or_else(|_| Err("dream_io".into()))
        };
        (results, saved)
    };
    // Sem o registro não há o que devolver: o projeto dele sai como falha e os outros voltam.
    results.extend(unread.iter().map(|project| json!({"project": project, "machine": me, "root": project, "ok": false, "error": round::RECORD_UNREADABLE})));
    // A memória já voltou: a resposta diz onde, mesmo sem o estado gravado.
    if let Err(e) = saved {
        return hangar_core::http::detail(StatusCode::INTERNAL_SERVER_ERROR, &super::code_of(&e), &e, json!({"results": results}));
    }
    if project.is_none() && !memory.enabled {
        results.extend(undo_user_memory(st, run_id, &me).await);
    }
    if results.is_empty() {
        return failure("dream_run_not_found: nada a desfazer nesta rodada");
    }
    ok(json!({"results": results}))
}

/// Só projeto que voltou em todos os lugares relê as sessões; com um lugar falhando a memória
/// ficaria meio antes, meio depois.
fn restored_of(records: Vec<round::RunRecord>, results: &[Value], project: Option<&str>) -> Vec<round::RunRecord> {
    records
        .into_iter()
        .filter(|r| project.is_none_or(|p| p == r.project))
        .filter(|r| {
            let mine: Vec<&Value> = results.iter().filter(|x| x["project"] == r.project.as_str()).collect();
            !mine.is_empty() && mine.iter().all(|x| x["ok"] == true)
        })
        .collect()
}

/// O que a rodada leu volta a ser novo: o próximo sonho relê o que foi desfeito. Chamar com a trava
/// do estado presa.
pub(in crate::dream) fn reread_restored(app: &MemoryState, restored: &[round::RunRecord], private: bool) -> Result<(), String> {
    let forgotten = hangar_memory::forget::read(&app.hangar_dir.join("memory"))
        .map_err(|_| "dream_forgotten_unreadable".to_owned())?
        .ids;
    // Desfazer não traz de volta projeto esquecido: a limpeza do Sonho já passou e não roda de novo.
    let gone = |key: &str| {
        key.strip_prefix(super::round::private::PREFIX)
            .and_then(|rest| rest.split('/').next())
            .is_some_and(|id| forgotten.contains(id))
    };
    let mut state = load_state(app)?;
    for (key, before) in restored.iter().flat_map(|r| &r.cursors_before).filter(|(key, _)| !gone(key)) {
        match before {
            Some(n) => state.cursors.insert(key.clone(), *n),
            None => state.cursors.remove(key),
        };
    }
    for key in restored.iter().flat_map(|r| &r.swept).filter(|key| !gone(key)) {
        state.swept.remove(key);
    }
    // Recusa contada com critérios antigos não volta: a troca deles zerou a conta.
    let current = restored.iter().filter(|r| r.criteria_version >= CRITERIA_VERSION);
    for (key, before) in current.flat_map(|r| &r.dropped_before).filter(|(key, _)| !gone(key)) {
        match before {
            Some(count) => state.dropped.insert(key.clone(), *count),
            None => state.dropped.remove(key),
        };
    }
    for record in restored.iter().filter(|record| !gone(&record.project)) {
        let entry = state.projects.entry(record.project.clone()).or_default();
        if private { entry.last_run_id = None; }
        entry.last_dream_at = record.last_dream_before;
        entry.deferred = record.deferred_before.clone();
    }
    state.save(&Paths::of(app).state()).map_err(|e| format!("dream_io: {e}"))
}

/// O arquivo global volta ao de antes da rodada, aqui e depois nos peers, só se ainda for o que ela
/// gravou. Um resultado por máquina; rodada sem a passada do usuário não devolve nenhum.
async fn undo_user_memory(st: &Arc<MemoryState>, run_id: &str, me: &str) -> Vec<Value> {
    let result = |machine: &str, outcome: Result<(), String>| {
        json!({"project": "user-memory", "machine": machine, "root": "", "ok": outcome.is_ok(), "error": outcome.err()})
    };
    let record = round::record_dir(&Paths::of(st), run_id);
    let target = st.env.claude_base.join(USER_MEMORY_PATH);
    let local = tokio::task::spawn_blocking(move || undo_user_local(&record, &target)).await.unwrap_or_else(|_| Err("dream_io".into()));
    let (before, after) = match local {
        Ok(None) => return Vec::new(),
        Ok(Some(texts)) => texts,
        Err(code) => return vec![result(me, Err(code))],
    };
    let mut results = vec![result(me, Ok(()))];
    for peer in st.peers.enabled_ids() {
        let outcome = peers::user_put(st, &peer, &before, Some(&after), me).await.map_err(|e| super::code_of(&e));
        if let Err(code) = &outcome {
            st.diag.record_line(json!({"evento": "dream.undo_peer_failed", "nivel": "aviso", "maquina": peer, "codigo": code}));
        }
        results.push(result(peer.as_str(), outcome));
    }
    results
}

/// Parte local do Desfazer do arquivo global: `Ok(None)` = a rodada não teve a passada do usuário;
/// `Ok(Some((antes, depois)))` = voltou aqui; os peers recebem o de antes só se ainda tiverem o de depois.
pub(super) fn undo_user_local(record: &Path, target: &Path) -> Result<Option<(String, String)>, String> {
    let read = |name: &str| match std::fs::read_to_string(record.join(name)) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err("dream_io".to_string()),
    };
    let (Some(before), Some(after)) = (read(round::USER_BEFORE)?, read(round::USER_AFTER)?) else { return Ok(None) };
    round::write_user_memory(target, &before, Some(&after))?;
    Ok(Some((before, after)))
}

/// Peer: só a máquina registrada aqui como a que sonha grava memória nesta.
fn from_dreamer(st: &MemoryState, from: &str) -> Result<(), Response> {
    match load_config(st) {
        Ok(c) if !c.machine.is_empty() && c.machine == from => Ok(()),
        Ok(_) => Err(error(403, "dream_not_dreamer", "a máquina que pediu não é a que sonha")),
        Err(e) => Err(failure(&e)),
    }
}

async fn serve_inventory(st: &Arc<MemoryState>, query: &HashMap<String, String>) -> Response {
    let since = match query.get("since").filter(|s| !s.is_empty()) {
        None => None,
        Some(s) => match DateTime::parse_from_rfc3339(s) {
            Ok(t) => Some(t.with_timezone(&Utc)),
            Err(_) => return error(422, "erro_corpo_invalido", "since inválido"),
        },
    };
    let index = st.host.search_index();
    match tokio::task::spawn_blocking(move || inventory::local_sessions(&index, since)).await {
        Ok(Ok(sessions)) => ok(json!({"machine": this_machine(st), "sessions": sessions})),
        Ok(Err(e)) => failure(&e),
        Err(e) => failure(&format!("dream_index_unavailable: {e}")),
    }
}

/// `(caminho, from, to)` → partes já renderizadas e o fim: a máquina que sonha pede uma parte por
/// chamada e cada chamada relia a sessão inteira.
type PartsKey = (String, usize, Option<usize>);
static PARTS: LazyLock<Mutex<HashMap<PartsKey, (Instant, Vec<String>, Vec<usize>, usize)>>> = LazyLock::new(Default::default);
const PARTS_TTL: Duration = Duration::from_secs(10 * 60);
const PARTS_KEPT: usize = 8;

/// `(total de partes, a parte pedida, fim dela, fim)` se a sessão já foi renderizada há pouco.
fn cached_part(key: &PartsKey, part: usize) -> Option<(usize, Option<String>, Option<usize>, usize)> {
    let mut cache = PARTS.lock().unwrap_or_else(|e| e.into_inner());
    cache.retain(|_, (at, ..)| at.elapsed() < PARTS_TTL);
    cache.get(key).map(|(_, parts, ends, end)| (parts.len(), parts.get(part).cloned(), ends.get(part).copied(), *end))
}

fn keep_parts(key: PartsKey, parts: Vec<String>, part_ends: Vec<usize>, end: usize) {
    let mut cache = PARTS.lock().unwrap_or_else(|e| e.into_inner());
    while cache.len() >= PARTS_KEPT && !cache.contains_key(&key) {
        let Some(oldest) = cache.iter().min_by_key(|(_, (at, ..))| *at).map(|(k, _)| k.clone()) else { break };
        cache.remove(&oldest);
    }
    cache.insert(key, (Instant::now(), parts, part_ends, end));
}

/// Uma parte do texto novo de uma sessão; só serve arquivo que está no índice.
async fn serve_transcript(st: &Arc<MemoryState>, query: &HashMap<String, String>) -> Response {
    let (Some(path), Some(from), Some(part)) = (
        query.get("path").cloned(),
        query.get("from").and_then(|v| v.parse::<usize>().ok()),
        query.get("part").and_then(|v| v.parse::<usize>().ok()),
    ) else {
        return error(422, "erro_corpo_invalido", "path, from e part obrigatórios");
    };
    let until = query.get("to").and_then(|v| v.parse::<usize>().ok());
    if let Some(to) = until {
        if let Some((total, text, part_end, end)) = cached_part(&(path.clone(), from, Some(to)), part) {
            return ok(json!({"parts": total, "text": text, "part_end": part_end, "end_event": end}));
        }
    }
    let index = st.host.search_index();
    let machine = this_machine(st);
    let key_path = path.clone();
    let result = tokio::task::spawn_blocking(move || -> Result<Option<render::Rendered>, String> {
        let conn = rusqlite::Connection::open_with_flags(&index, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| format!("dream_index_unavailable: {e}"))?;
        let provider: Option<String> = conn.query_row("SELECT provider FROM files WHERE path=?1", [&path], |r| r.get(0)).ok();
        let Some(provider) = provider.as_deref().and_then(hangar_transcript::Provider::parse) else { return Ok(None) };
        let session = Path::new(&path).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let r = render::render(provider, Path::new(&path), from, until, &Header { session: &session, machine: &machine }, &|t| hangar_dream::secrets::scrub(t).into_owned())
            .map_err(|e| format!("dream_io: {e}"))?;
        Ok(Some(r))
    })
    .await;
    match result {
        Ok(Ok(Some(r))) => {
            let response = ok(json!({"parts": r.parts.len(), "text": r.parts.get(part), "part_end": r.part_ends.get(part), "end_event": r.end_event}));
            // As partes seguintes chegam com `to` = este fim: a sessão é renderizada uma vez só.
            keep_parts((key_path, from, Some(until.unwrap_or(r.end_event))), r.parts, r.part_ends, r.end_event);
            response
        }
        Ok(Ok(None)) => error(404, "dream_unknown_transcript", "transcrição fora do índice"),
        Ok(Err(e)) => failure(&e),
        Err(e) => failure(&format!("dream_io: {e}")),
    }
}

async fn serve_memory(st: &Arc<MemoryState>, query: &HashMap<String, String>) -> Response {
    let Some(root) = query.get("root").filter(|r| Path::new(r).is_absolute()) else {
        return error(422, "erro_corpo_invalido", "raiz absoluta obrigatória");
    };
    match memory::read(&memory_dir(&st.env.claude_base, Path::new(root))) {
        Ok(snap) => ok(json!({"files": snap.files, "digest": snap.digest})),
        Err(e) => failure(&format!("dream_io: {e}")),
    }
}

#[derive(Deserialize)]
struct MemoryPut {
    root: String,
    files: BTreeMap<String, String>,
    expect_digest: String,
    from_machine: String,
}

async fn receive_memory(st: &Arc<MemoryState>, req: Request) -> Response {
    let put: MemoryPut = match body(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let _guard = match super::native_guard(&st.hangar_dir, None).await {
        Ok(guard) => guard, Err(e) => return failure(&e),
    };
    if let Err(r) = from_dreamer(st, &put.from_machine) {
        return r;
    }
    if !Path::new(&put.root).is_absolute() {
        return error(422, "erro_corpo_invalido", "raiz absoluta obrigatória");
    }
    let dir = memory_dir(&st.env.claude_base, Path::new(&put.root));
    match tokio::task::spawn_blocking(move || memory::write(&dir, &put.files, &put.expect_digest)).await {
        Ok(Ok(())) => ok(json!({"ok": true})),
        Ok(Err(WriteError::Changed)) => error(409, "dream_memory_changed", "a memória mudou depois da leitura"),
        Ok(Err(WriteError::Locked)) => error(409, "dream_locked", "outra consolidação em andamento"),
        Ok(Err(WriteError::InvalidName(n))) => error(422, "dream_invalid_name", &n),
        Ok(Err(WriteError::Io(e))) => failure(&format!("dream_io: {e}")),
        Err(e) => failure(&format!("dream_io: {e}")),
    }
}

#[derive(Deserialize)]
struct UserMemoryPut {
    content: String,
    /// O Desfazer manda o texto que a rodada gravou: o arquivo mexido depois não volta.
    #[serde(default)]
    expect: Option<String>,
    from_machine: String,
}

async fn receive_user_memory(st: &Arc<MemoryState>, req: Request) -> Response {
    let put: UserMemoryPut = match body(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let _guard = match super::native_guard(&st.hangar_dir, None).await {
        Ok(guard) => guard, Err(e) => return failure(&e),
    };
    if let Err(r) = from_dreamer(st, &put.from_machine) {
        return r;
    }
    if put.content.len() > USER_MEMORY_LIMIT {
        return error(422, "erro_corpo_invalido", "arquivo grande demais");
    }
    let target = st.env.claude_base.join(USER_MEMORY_PATH);
    match round::write_user_memory(&target, &put.content, put.expect.as_deref()) {
        Ok(()) => ok(json!({"ok": true})),
        Err(code) => failure(&code),
    }
}
