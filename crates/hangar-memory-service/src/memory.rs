//! Memória privada do dono. A porta de convidados não registra estas rotas.
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::to_bytes;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::Response;
use axum::routing::get;
use hangar_core::http::json_response;
use hangar_memory::layer::Layer;
use hangar_memory::{
    Error, access, portable, privacy, project, settings,
    store::{Draft, Store},
};
use serde::Deserialize;
use serde_json::{Value, json};

use hangar_core::agent_headers;
use crate::host::{AgentSession, MemoryState};
pub mod claude_models;
mod forget;
mod graph;
pub mod habits;
pub mod message;
mod place;
mod places;
mod shared;
mod stats;
mod usage;

pub mod embedding;
pub mod recall;
pub mod replication;
pub mod summary;
pub mod team;

/// Espera pela troca de conversa na abertura; cabe no prazo do hook, que é de 3 s.
const OPENING_WAIT: Duration = Duration::from_secs(2);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FallbackChange {
    provider: String,
    #[serde(default)]
    model: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    enabled: bool,
    summary: Option<settings::SummaryMode>,
    summary_model: Option<String>,
    /// Esforço de quem anota pelo Claude; vazio volta ao padrão do modelo.
    summary_effort: Option<String>,
    summary_fallback: Option<FallbackChange>,
    api_id: Option<String>,
    storage_dir: Option<String>,
    /// Busca por significado em todos os projetos desta máquina (as camadas ficam só com texto).
    #[serde(default)]
    semantic: Option<bool>,
    /// Inclui termos do primeiro pedido de cada conversa na busca por significado.
    #[serde(default)]
    first_prompt: Option<bool>,
    /// Procura notas a cada mensagem do dono; a escolha delas vai à OpenRouter.
    #[serde(default)]
    each_message: Option<bool>,
}

/// Conversa que a Memória nunca lê: a de convidado e as da orquestração.
fn unread(row: &hangar_api::session::SessionRow) -> bool {
    row.owner.is_some() || row.guest_kind.is_some() || row.orq_arbiter.is_some() || row.provider == "orq"
}

/// A conversa da linha como o leitor de transcripts a pede. Sem a fila: ela não é conversa.
fn transcript_info(row: &hangar_api::session::SessionRow) -> hangar_transcript::InternalInfo {
    hangar_transcript::InternalInfo {
        provider: row.provider.clone(),
        jsonl: row.jsonl.as_ref().map(PathBuf::from),
        session_key: row.jsonl.as_deref().map(hangar_transcript::session_key).unwrap_or_default(),
        history: Value::Null,
        headless: row.headless,
        lifecycle_id: row.lifecycle_id.clone(),
        cwd: row.cwd.as_deref().filter(|c| !c.is_empty()).map(PathBuf::from),
    }
}

pub fn router(st: Arc<MemoryState>) -> Router {
    Router::new()
        .route(
            replication::EXCHANGE,
            axum::routing::post(replication::exchange),
        )
        .route(
            replication::DEPOSIT,
            axum::routing::post(replication::deposit),
        )
        .route(replication::LINK, axum::routing::post(replication::link))
        .route(shared::PATH, axum::routing::post(shared::receive_route))
        .route(forget::OWNER, axum::routing::post(forget::owner_route))
        .route(forget::PEER, axum::routing::post(forget::peer_route))
        .route("/api/memory/config", get(config).put(config))
        .route("/api/memory/claude/sources", get(claude_sources_global))
        .route(
            "/api/memory/claude/import",
            axum::routing::post(claude_import_global),
        )
        .route("/api/memory/layer", axum::routing::post(layers::route))
        .route(places::PATH, get(places::route))
        .route(place::PATH, axum::routing::post(place::route))
        .route(graph::PATH, get(graph::route))
        .route(stats::STATS, get(stats::stats))
        .route(stats::ACTIVITY, get(stats::activity))
        .route(habits::PATH, get(habits::view_route).post(habits::action_route))
        .route(team::PATH, axum::routing::post(team::route))
        .route("/api/memory", axum::routing::post(request))
        .with_state(st)
}

/// Valida e grava uma mudança das configurações. A tela e as outras máquinas do dono passam
/// por aqui.
async fn apply_change(
    st: &Arc<MemoryState>,
    apis: &summary::AvailableApis,
    change: Change,
) -> Result<settings::Settings, Error> {
    if change
        .summary
        .as_ref()
        .is_some_and(|mode| !apis.serves(mode, change.api_id.as_deref()))
    {
        return Err(Error::Conflict);
    }
    let destination = apis.dictation.as_ref().map(|(id, _)| id.clone());
    let default_on_enable = summary::default_summary_mode(apis);
    let home = st.env.home.clone();
    let hangar_dir = st.hangar_dir.clone();
    let semantic_change = change.semantic.is_some() || change.first_prompt.is_some();
    let reindex = change.storage_dir.is_some() || semantic_change;
    let value = tokio::task::spawn_blocking(move || {
        // Uma tela aberta antes de a memória ser desligada (aqui ou noutra máquina) não a
        // religa ao trocar a busca; ligar continua sendo um pedido só de ligar.
        if (semantic_change || change.summary_effort.is_some() || change.each_message.is_some())
            && settings::read(&hangar_dir)?.enabled != change.enabled
        {
            return Err(Error::Conflict);
        }
        let summary_effort = change.summary_effort.as_deref().map(str::trim);
        // Antes de gravar o resto: um nível inválido não pode deixar a mudança pela metade.
        if summary_effort.is_some_and(|e| !e.is_empty() && !hangar_dream::config::EFFORTS.contains(&e)) {
            return Err(Error::Invalid);
        }
        let summary_model = change.summary_model.map(|raw| {
            let trimmed = raw.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        });
        let summary_fallback = change.summary_fallback.map(|fb| {
            let provider = fb.provider.trim().to_ascii_lowercase();
            if provider.is_empty() {
                None
            } else {
                Some(settings::SummaryFallback {
                    provider,
                    model: fb.model.and_then(|m| {
                        let t = m.trim();
                        (!t.is_empty()).then(|| t.to_owned())
                    }),
                })
            }
        });
        let storage = change.storage_dir.map(|raw| {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                None
            } else if let Some(rest) = trimmed.strip_prefix("~/") {
                Some(home.join(rest).to_string_lossy().into_owned())
            } else if trimmed == "~" {
                Some(home.to_string_lossy().into_owned())
            } else {
                Some(trimmed.to_owned())
            }
        });
        let mut updated = settings::update_config(
            &hangar_dir,
            change.enabled,
            change.summary,
            default_on_enable,
            summary_model,
            summary_fallback,
            destination,
            storage,
        )?;
        if let Some(effort) = summary_effort {
            updated = settings::set_summary_effort(&hangar_dir, Some(effort).filter(|e| !e.is_empty()))?;
        }
        if let Some(on) = change.each_message {
            updated = settings::set_each_message(&hangar_dir, on)?;
        }
        if !updated.enabled || !semantic_change {
            return Ok(updated);
        }
        let (semantic, first_prompt) = updated.semantic_choice();
        let semantic = change.semantic.unwrap_or(semantic);
        let first_prompt = change.first_prompt.unwrap_or(first_prompt);
        settings::with_enabled(&hangar_dir, updated.generation, |_| {
            settings::set_semantic_all(&hangar_dir, semantic, first_prompt)
        })?;
        settings::read(&hangar_dir)
    })
    .await
    .map_err(|_| Error::Unavailable)??;
    if reindex {
        st.embeddings.changed();
    }
    Ok(value)
}

async fn config(State(st): State<Arc<MemoryState>>, req: Request) -> Response {
    if agent_headers::presented(req.headers()) {
        return denied();
    }
    let change = if req.method() == Method::PUT {
        // Cabe a pasta no teto dela mesmo com barras escapadas no JSON e os demais campos.
        let Ok(raw) = to_bytes(req.into_body(), 8 * 1024).await else {
            return failure(Error::Invalid);
        };
        let Ok(change) = serde_json::from_slice::<Change>(&raw) else {
            return failure(Error::Invalid);
        };
        Some(change)
    } else {
        None
    };
    let apis = summary::available_apis(&st).await;
    let (api_id, api_label) = apis.dictation.clone().unzip();
    let semantic_available = embedding::available(&st).await;
    let outcome = match change {
        Some(change) => {
            let _choices = st.memory_sync.choices.lock().await;
            let touched = shared::Touched {
                summary: change.summary.is_some()
                    || change.summary_model.is_some()
                    || change.summary_effort.is_some(),
                fallback: change.summary_fallback.is_some(),
                semantic: change.semantic.is_some() || change.first_prompt.is_some(),
                each_message: change.each_message.is_some(),
            };
            // A pasta é de cada máquina: só ela não vai às outras.
            let shared = change.storage_dir.is_none() || touched != shared::Touched::default();
            // Sem a chave do OpenRouter nesta máquina, a escolha feita aqui não tem como valer.
            let result = if (change.semantic == Some(true) || change.each_message == Some(true)) && !semantic_available {
                Err(Error::Conflict)
            } else {
                apply_change(&st, &apis, change).await
            };
            // As outras máquinas do dono recebem a escolha na próxima volta da sincronização.
            // Sem o carimbo, o erro volta à tela: a escolha já vale aqui, e repeti-la o grava.
            result.and_then(|value| {
                if shared {
                    shared::changed(&st.hangar_dir, &st.current_server_id(), touched)?;
                    st.memory_sync.wake.notify_one();
                }
                Ok(value)
            })
        }
        None => settings::read(&st.hangar_dir),
    };
    match outcome {
        Ok(value) => {
            let effective_storage = settings::effective_storage_dir(&st.hangar_dir, &value);
            let mode = if apis.serves(&value.summary, value.api_destination.as_deref()) {
                value.summary.clone()
            } else {
                settings::SummaryMode::Manual
            };
            let effective_model = summary::effective_model(
                &mode,
                value.summary_model.as_deref(),
                apis.dictation_model.as_deref(),
            );
            let effective_fallback_model = value
                .summary_fallback
                .as_ref()
                .map(|fb| summary::effective_harness_model(&fb.provider, fb.model.as_deref()));
            json_response(
                StatusCode::OK,
                json!({
                    "enabled": value.enabled,
                    "generation": value.generation,
                    "summary": mode,
                    "summary_model": value.summary_model,
                    "effective_summary_model": effective_model,
                    "summary_effort": value.summary_effort,
                    "summary_fallback": value.summary_fallback,
                    "effective_summary_fallback_model": effective_fallback_model,
                    "summary_models": summary::model_options(apis.dictation_model.as_deref(), claude_models::options(&st)),
                    "capture_since": value.capture_since,
                    "dream_api_available": apis.dream_api,
                    "openrouter_available": apis.openrouter,
                    "claude_harness_available": apis.claude_harness,
                    "codex_harness_available": apis.codex_harness,
                    "api_available": api_id.is_some(),
                    "api_id": api_id,
                    "api_label": api_label,
                    "semantic": value.semantic_choice().0,
                    "first_prompt": value.semantic_choice().1,
                    "each_message": value.each_message,
                    "semantic_available": semantic_available,
                    "storage_dir": value.storage_dir,
                    "effective_storage_dir": effective_storage.to_string_lossy(),
                }),
            )
        }
        Err(e) => failure(e),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GlobalClaudeImportRequest {
    #[serde(default)]
    sources: Option<Vec<String>>,
    #[serde(default)]
    all: bool,
}

async fn claude_sources_global(State(st): State<Arc<MemoryState>>, req: Request) -> Response {
    if agent_headers::presented(req.headers()) {
        return denied();
    }
    let home = st.env.home.clone();
    let hangar_dir = st.hangar_dir.clone();
    match tokio::task::spawn_blocking(move || {
        let cfg = settings::read(&hangar_dir)?;
        if !cfg.enabled {
            return Err(Error::Disabled);
        }
        settings::with_enabled(&hangar_dir, cfg.generation, |root| {
            portable::list_claude_project_groups(&home, root)
        })
    })
    .await
    {
        Ok(Ok(groups)) => json_response(StatusCode::OK, json!({ "groups": groups })),
        Ok(Err(e)) => failure(e),
        Err(_) => failure(Error::Unavailable),
    }
}

async fn claude_import_global(State(st): State<Arc<MemoryState>>, req: Request) -> Response {
    if agent_headers::presented(req.headers()) {
        return denied();
    }
    let Ok(raw) = to_bytes(req.into_body(), 128 * 1024).await else {
        return failure(Error::Invalid);
    };
    let payload: GlobalClaudeImportRequest = if raw.is_empty() {
        GlobalClaudeImportRequest {
            sources: None,
            all: true,
        }
    } else {
        match serde_json::from_slice(&raw) {
            Ok(p) => p,
            Err(_) => return failure(Error::Invalid),
        }
    };
    let selected = if payload.all {
        None
    } else {
        match payload.sources {
            Some(list) if !list.is_empty() => Some(list),
            _ => return failure(Error::Invalid),
        }
    };
    let home = st.env.home.clone();
    let hangar_dir = st.hangar_dir.clone();
    let state_ref = st.clone();
    match tokio::task::spawn_blocking(move || {
        let cfg = settings::read(&hangar_dir)?;
        if !cfg.enabled {
            return Err(Error::Disabled);
        }
        settings::with_enabled(&hangar_dir, cfg.generation, |root| {
            portable::import_claude_by_project(&home, root, selected.as_deref())
        })
    })
    .await
    {
        Ok(Ok(report)) => {
            // Um projeto que falhou no meio pode ter deixado notas gravadas.
            if report.imported_notes > 0 || report.projects.iter().any(|p| p.error.is_some()) {
                state_ref.embeddings.changed();
                state_ref.memory_sync.wake.notify_one();
            }
            json_response(StatusCode::OK, json!(report))
        }
        Ok(Err(e)) => failure(e),
        Err(_) => failure(Error::Unavailable),
    }
}

fn denied() -> Response {
    json_response(StatusCode::FORBIDDEN, json!({"code":"memory_private"}))
}

fn failure(error: Error) -> Response {
    let msg = error.to_string();
    let (status, code) = match error {
        // Só com o nome o dono sabe qual nota consertar.
        Error::Unreadable(note) => {
            let code = "memory_note_unreadable";
            let detail = json!({"code":code,"params":{"note":note},"msg":msg});
            return json_response(StatusCode::CONFLICT, json!({"code":code,"detail":detail}));
        }
        Error::Disabled => (StatusCode::FORBIDDEN, "memory_disabled"),
        Error::UnknownProject => (StatusCode::FORBIDDEN, "memory_unknown_project"),
        Error::Invalid => (StatusCode::BAD_REQUEST, "memory_invalid"),
        Error::Conflict => (StatusCode::CONFLICT, "memory_conflict"),
        Error::ScopeChanged => (StatusCode::CONFLICT, "memory_scope_changed"),
        Error::NotFound => (StatusCode::NOT_FOUND, "memory_not_found"),
        Error::Unavailable => (StatusCode::SERVICE_UNAVAILABLE, "memory_unavailable"),
    };
    json_response(status, json!({"code":code,"detail":{"code":code}}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SaveInput {
    id: Option<String>,
    #[serde(default)]
    expected_revision: u64,
    title: String,
    body: String,
    #[serde(default)]
    kind: Option<hangar_memory::store::Kind>,
    evidence: Option<String>,
    #[serde(default)]
    pinned: Option<bool>,
    #[serde(default)]
    validity: Option<hangar_memory::store::Validity>,
    /// `projeto` (padrão), `pessoal` ou `conhecimento`.
    #[serde(default)]
    layer: Option<String>,
    /// Tema da nota nova do Conhecimento (`rust`, `kubectl`).
    #[serde(default)]
    topic: Option<String>,
}

impl SaveInput {
    fn into_draft(self) -> Draft {
        Draft {
            id: self.id,
            expected_revision: self.expected_revision,
            title: self.title,
            body: self.body,
            kind: self.kind.unwrap_or_default(),
            evidence: self.evidence,
            pinned: self.pinned.unwrap_or(false),
            validity: self.validity.unwrap_or_default(),
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Action {
    Search {
        #[serde(default)]
        query: String,
        query_consent: Option<String>,
        limit: Option<usize>,
    },
    Read {
        id: String,
    },
    History {
        id: String,
    },
    Save {
        note: SaveInput,
    },
    Forget {
        id: String,
        expected_revision: u64,
        #[serde(default)]
        confirm: bool,
    },
    Bind {
        target: PathBuf,
    },
    Unbind,
    RecallStart {
        turn_id: String,
        query: String,
    },
    RecallTake {
        turn_id: String,
    },
    RecallStop {
        turn_id: String,
    },
    /// A mensagem que o dono acabou de mandar; responde na hora com as notas que servem a ela.
    RecallMessage {
        query: String,
    },
    Team {
        command: Value,
    },
    SemanticStatus,
    Sync {
        command: replication::Command,
    },
    Pause {
        paused: bool,
    },
    Preview {
        markdown: Option<String>,
        okf_base64: Option<String>,
        claude_project: Option<String>,
    },
    Import {
        markdown: Option<String>,
        okf_base64: Option<String>,
        claude_project: Option<String>,
        digest: String,
        selected: Vec<String>,
    },
    ClaudeSources,
    UndoImport {
        batch: String,
    },
    Export,
    Brief,
}

#[derive(Clone, PartialEq, Eq, Deserialize, serde::Serialize)]
pub(crate) struct Scope {
    #[serde(default)]
    provider: String,
    name: String,
    key: Option<String>,
    sid: Option<String>,
    project: String,
    transcript: Option<String>,
    transfer: Option<String>,
    claude_terminal: bool,
    public_life: String,
    pub(crate) cwd: PathBuf,
    pub(crate) life: String,
    pub(crate) generation: u64,
}

impl Scope {
    fn owner_life(&self, expected: &str) -> bool {
        // A lista de um Claude com plugin publica a chave do pane, a guarda usa o nascimento.
        self.public_life == expected
            || (self.claude_terminal
                && hangar_core::ids::session_life(self.key.as_deref(), None).as_deref()
                    == Some(expected))
    }

    fn identity(&self) -> privacy::Identity<'_> {
        privacy::Identity {
            name: &self.name,
            life: &self.life,
            key: self.key.as_deref(),
            sid: self.sid.as_deref(),
        }
    }
}

pub(crate) async fn scope(st: &MemoryState, name: &str) -> Result<Scope, Error> {
    resolve_scope(st, name, project::resolve).await
}

async fn resolve_scope(
    st: &MemoryState,
    name: &str,
    resolve: fn(&Path, &Path) -> Result<String, Error>,
) -> Result<Scope, Error> {
    if !hangar_core::ids::valid_session_name(name) {
        return Err(Error::UnknownProject);
    }
    let state = settings::read(&st.hangar_dir)?;
    if !state.enabled {
        return Err(Error::Disabled);
    }
    let row = st
        .host
        .fresh_session(name)
        .await
        .map_err(|()| Error::Unavailable)?
        .ok_or(Error::UnknownProject)?;
    let claude_terminal = row.provider == "claude" && !row.headless;
    if row.owner.is_some()
        || row.guest_kind.is_some()
        || (claude_terminal && !row.tracked)
    {
        return Err(Error::UnknownProject);
    }
    let key = st.host.session_key(&row).await;
    let home = st.list_home.clone().ok_or(Error::UnknownProject)?;
    let (host, bench_home, bench_name) = (st.host.clone(), home.clone(), name.to_owned());
    // A cópia do agente na bancada é um repositório novo a cada rodada: com acesso à memória, cada uma viraria um
    // projeto novo na memória e na lista do Sonho. Marca ilegível fecha a porta.
    if tokio::task::spawn_blocking(move || host.bench_session(&bench_home, &bench_name))
        .await
        .map_err(|_| Error::Unavailable)?
        .map_err(|_| Error::Unavailable)?
    {
        return Err(Error::Disabled);
    }
    let mut transcript = row.jsonl.clone();
    let life = row
        .lifecycle_id
        .clone()
        .filter(|v| !v.is_empty())
        .ok_or(Error::UnknownProject)?;
    let public_life = if let Some(actor) = st.host.other_terminal(&row) {
        let actor = actor.await.ok_or(Error::UnknownProject)?;
        let current = actor.lifecycle_id.ok_or(Error::UnknownProject)?;
        if actor.provider != row.provider
            || key.is_none()
            || hangar_api::session::runtime_key(Some(&current)) != key.as_deref()
        {
            return Err(Error::UnknownProject);
        }
        transcript = actor.jsonl.map(|p| p.to_string_lossy().into_owned());
        current
    } else {
        life.clone()
    };
    let sid = transcript.as_deref().map(hangar_transcript::session_key);
    let cwd = row
        .cwd
        .clone()
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or(Error::UnknownProject)?;
    let fresh = st.host.session_life(name).await;
    if fresh.as_ref() != Some(&life) || st.host.guest_opening(name) {
        return Err(Error::UnknownProject);
    }
    let (host, dir) = (st.host.clone(), st.hangar_dir.clone());
    let mut result = Scope {
        provider: row.provider.clone(),
        cwd,
        life,
        public_life,
        transcript,
        transfer: None,
        claude_terminal,
        sid,
        key,
        name: name.to_owned(),
        generation: state.generation,
        project: String::new(),
    };
    tokio::task::spawn_blocking(move || {
        if let Some(record) = host
            .session_transfer(&home, &row)
            .map_err(|_| Error::UnknownProject)?
        {
            match record.phase.as_str() {
                "complete" => result.transfer = Some(record.id),
                "rejected" | "rolled_back" => {}
                _ => return Err(Error::UnknownProject),
            }
        }
        settings::with_enabled(&dir, result.generation, |root| {
            if privacy::excluded(&dir, result.identity()) {
                return Err(Error::UnknownProject);
            }
            result.project = resolve(root, &result.cwd)?;
            Ok(result)
        })
    })
    .await
    .map_err(|_| Error::Unavailable)?
}

async fn request(State(st): State<Arc<MemoryState>>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let Ok(bytes) = to_bytes(body, 4 * 1024 * 1024).await else {
        return failure(Error::Invalid);
    };
    let Ok(mut input) = serde_json::from_slice::<serde_json::Map<String, Value>>(&bytes) else {
        return failure(Error::Invalid);
    };
    let selected = input.remove("scope_id");
    let session = input.remove("session");
    let life = input.remove("lifecycle_id");
    let Ok(action) = serde_json::from_value::<Action>(Value::Object(input)) else {
        return failure(Error::Invalid);
    };
    let owner_device = replication::owner_device(&st, &parts);
    let searching = matches!(action, Action::Search { .. });
    if matches!(action, Action::Sync { .. } | Action::Team { .. }) && !owner_device {
        return denied();
    }
    let outcome = if agent_headers::presented(&parts.headers) {
        if session.is_some() || life.is_some() || selected.is_some() {
            return denied();
        }
        match action {
            Action::RecallStart { turn_id, query } => {
                recall::start(st, &parts.headers, turn_id, query).await
            }
            Action::RecallTake { turn_id } => recall::take(st, &parts.headers, &turn_id).await,
            Action::RecallStop { turn_id } => recall::stop(&st, &parts.headers, &turn_id),
            Action::RecallMessage { query } => message::recall(&st, &parts.headers, &query).await,
            action => for_agent(st, &parts.headers, action).await,
        }
    } else {
        let (Some(Value::String(name)), Some(Value::String(life))) = (session, life) else {
            return denied();
        };
        let project = match selected {
            Some(Value::String(id)) => Some(id),
            None if matches!(action, Action::Search { .. }) => None,
            _ => return failure(Error::ScopeChanged),
        };
        execute(st, &name, &life, action, Caller::Owner(project))
            .await
            .map(|mut data| {
                if searching {
                    data["sync_supported"] = json!(owner_device);
                    data["team_supported"] = json!(owner_device);
                }
                data
            })
    };
    match outcome {
        Ok(data) => json_response(StatusCode::OK, data),
        Err(error) => failure(error),
    }
}

/// Apaga o uso das notas que saíram por fora da memória (o Desfazer do Sonho).
pub(crate) fn forget_usage(st: &MemoryState, place: &str, ids: &[String]) {
    usage::forget(st, place, ids);
}

enum Caller {
    Owner(Option<String>),
    Agent {
        key: Option<String>,
        sid: Option<String>,
    },
    /// A voz do dono em nome da sessão: age como agente, mas o que ela lê não entra na conversa da sessão.
    Voice,
}

/// O agente cria sem revisão ou edita com ela, e nunca fixa nem grava resumo ou conflito.
fn agent_may_save(action: &Action) -> bool {
    let Action::Save { note } = action else { return true };
    let creating = note.id.is_none() && note.expected_revision == 0;
    let editing = note.id.is_some() && note.expected_revision > 0;
    (creating || editing)
        && !note.pinned.unwrap_or(false)
        && note.kind != Some(hangar_memory::store::Kind::Summary)
        && note.validity != Some(hangar_memory::store::Validity::Conflicted)
}

pub(crate) async fn for_agent(
    st: Arc<MemoryState>,
    headers: &HeaderMap,
    action: Action,
) -> Result<Value, Error> {
    if !matches!(
        action,
        Action::Read { .. }
            | Action::Search { .. }
            | Action::Save { .. }
            | Action::History { .. }
            | Action::Forget { .. }
            | Action::Brief
    ) || !settings::enabled(&st.hangar_dir)
    {
        return Err(Error::Disabled);
    }
    if !agent_may_save(&action) {
        return Err(Error::UnknownProject);
    }
    let AgentSession { name, by_key } = st
        .host
        .agent_session(headers)
        .await
        .ok_or(Error::UnknownProject)?;
    if headers.contains_key("x-hangar-key") && !by_key {
        return Err(Error::UnknownProject);
    }
    let life = st
        .host
        .session_life(&name)
        .await
        .ok_or(Error::UnknownProject)?;
    let header = |id: &str| {
        headers
            .get(id)
            .and_then(|value| value.to_str().ok())
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
    };
    let key = header("x-hangar-key");
    let sid = header("x-hangar-conversation");
    if (headers.contains_key("x-hangar-conversation") && sid.is_none())
        || (matches!(action, Action::Brief) && key.is_none())
    {
        return Err(Error::UnknownProject);
    }
    // Só no `/clear`: nas outras origens a conversa que não é a da sessão é recusada na hora.
    if matches!(action, Action::Brief)
        && headers.contains_key("x-hangar-cleared")
        && let Some(sid) = sid.as_deref()
    {
        follow_conversation(&st, &name, sid).await?;
    }
    execute(st, &name, &life, action, Caller::Agent { key, sid }).await
}

/// No `/clear` o hook pede a abertura enquanto a troca de conversa ainda está sendo gravada. Espera
/// o servidor chegar à conversa do pedido; passado o prazo, quem recusa é a conferência de sempre.
async fn follow_conversation(st: &MemoryState, name: &str, sid: &str) -> Result<(), Error> {
    let wanted = privacy::conversation_id(sid);
    wait_for(OPENING_WAIT, move || async move {
        Ok(scope(st, name).await?.sid.as_deref().map(privacy::conversation_id) == Some(wanted))
    })
    .await
}

/// Repete `ready` até ela valer ou o prazo acabar.
async fn wait_for<F>(limit: Duration, mut ready: impl FnMut() -> F) -> Result<(), Error>
where
    F: Future<Output = Result<bool, Error>>,
{
    // O prazo cobre também a própria conferência, que pode esperar a trava da memória.
    tokio::time::timeout(limit, async {
        while !ready().await? {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Ok(())
    })
    .await
    .unwrap_or(Ok(()))
}

/// A resposta leva conteúdo privado ao agente: nota, lista de notas ou versões, ou contexto.
fn exposes(result: &Value) -> bool {
    result.get("note").is_some()
        || result["notes"].as_array().is_some_and(|a| !a.is_empty())
        || result["context"].as_str().is_some_and(|t| !t.is_empty())
}

/// Notas vigentes de uma camada para a abertura; camada nunca usada não cria pasta, e a que falha
/// não tira o contexto do projeto.
fn layer_notes(root: &Path, layer: Layer) -> Vec<hangar_memory::store::Note> {
    use hangar_memory::layer::{current_notes, open, or_left_out};

    or_left_out(layer, root, open(root, layer))
        .and_then(|store| or_left_out(layer, store.path(), current_notes(&store)))
        .unwrap_or_default()
}

async fn execute(
    st: Arc<MemoryState>,
    name: &str,
    expected: &str,
    action: Action,
    caller: Caller,
) -> Result<Value, Error> {
    let scoped = !matches!(caller, Caller::Owner(None));
    let authorized = if matches!(action, Action::Unbind) {
        resolve_scope(&st, name, project::bound_target).await?
    } else {
        scope(&st, name).await?
    };
    let discloses = matches!(caller, Caller::Agent { .. });
    let agent = match caller {
        Caller::Owner(selected) => {
            if !authorized.owner_life(expected) {
                return Err(Error::UnknownProject);
            }
            if selected.is_some_and(|id| id != authorized.project) {
                return Err(Error::ScopeChanged);
            }
            false
        }
        Caller::Agent { key, sid } => {
            if expected != authorized.life
                || key.is_some() && key != authorized.key
                || authorized.sid.as_deref().is_none_or(str::is_empty)
                || sid.is_some()
                    && sid.as_deref().map(privacy::conversation_id)
                        != authorized.sid.as_deref().map(privacy::conversation_id)
            {
                return Err(Error::UnknownProject);
            }
            true
        }
        Caller::Voice => {
            if expected != authorized.life {
                return Err(Error::UnknownProject);
            }
            true
        }
    };
    // O uso por nota é dos agentes: a voz não é a sessão em nome de quem ela lê.
    let opening = matches!(action, Action::Brief);
    let plan = if discloses { usage::Plan::of(&action) } else { None };
    // O esquecer do agente apaga o uso pelo registro dele; o do dono não passa por lá.
    let owner_forgot = match &action {
        Action::Forget { id, confirm: true, .. } if !agent => Some(id.clone()),
        _ => None,
    };
    if let Action::Team { command } = action {
        if agent {
            return Err(Error::UnknownProject);
        }
        let mut response = team::execute(&st, &authorized, command).await?;
        if scope(&st, name).await? != authorized {
            return Err(Error::ScopeChanged);
        }
        response["scope_id"] = json!(authorized.project);
        return Ok(response);
    }
    if let Action::Search {
        query,
        query_consent,
        limit,
    } = action
    {
        return execute_search(
            st,
            name,
            authorized,
            scoped,
            agent,
            discloses,
            query,
            query_consent,
            limit,
        )
        .await;
    }
    let dir = st.hangar_dir.clone();
    let available = !agent
        && matches!(action, Action::SemanticStatus | Action::Pause { .. })
        && embedding::available(&st).await;
    let state = st.clone();
    let path = authorized.cwd.clone();
    let home = st.env.home.clone();
    let generation = authorized.generation;
    let check = authorized.clone();
    let rebinding = matches!(action, Action::Bind { .. } | Action::Unbind);
    // O cliente mostra de que projeto veio a nota; camada Pessoal e Conhecimento não têm projeto.
    let names_project = agent
        && matches!(action, Action::Read { .. } | Action::Save { .. })
        && layers::target(&action).is_ok_and(|which| which == Layer::Project);
    let (mut result, shown) = tokio::task::spawn_blocking(move || {
        let mut shown = Vec::new();
        if matches!(action, Action::Unbind) {
            return settings::with_enabled(&dir, generation, |root| {
                if privacy::excluded(&dir, check.identity())
                    || project::bound_target(root, &path)? != check.project
                {
                    return Err(Error::ScopeChanged);
                }
                project::unbind(root, &path)?;
                Ok((json!({"bound":false}), shown))
            });
        }
        let mut result = access::in_project(&dir, generation, &path, |store| {
            let root = dir.join("memory");
            if store.project_id()? != check.project {
                return Err(Error::ScopeChanged);
            }
            if privacy::excluded(&dir, check.identity())
                || hangar_machine_move::guard::blocks(&home, &check.name)
            {
                return Err(Error::UnknownProject);
            }
            let which = layers::target(&action)?;
            let saving = matches!(action, Action::Save { .. });
            if which != Layer::Project {
                let writing = saving || matches!(action, Action::Forget { .. });
                if discloses && writing {
                    privacy::disclose(&dir, check.identity())?;
                }
                let layer_store = hangar_memory::layer::open(&root, which)?;
                let mut result = layers::execute(&layer_store, which, action, agent)?;
                if writing {
                    state.embeddings.changed();
                    state.memory_sync.wake.notify_one();
                }
                if agent && saving {
                    layers::attach_related(&root, store, which, &mut result);
                }
                if discloses && exposes(&result) {
                    privacy::disclose(&dir, check.identity())?;
                }
                return Ok(result);
            }
            let other = match action {
                Action::Sync { command } => {
                    return replication::manage(&state, &root, generation, store, command);
                }
                Action::Bind { target } => {
                    project::bind(&root, &path, &target)?;
                    return Ok(json!({"bound":true}));
                }
                Action::SemanticStatus => {
                    return Ok(json!({"semantic":embedding::status(&state, store, available)?}));
                }
                Action::Pause { paused } => {
                    settings::pause(&root, &check.project, paused)?;
                    state.embeddings.changed();
                    let mut result = json!({"paused":paused});
                    embedding::attach_status(&state, store, &mut result, available);
                    return Ok(result);
                }
                Action::Save { note } if agent && note.id.is_some() => {
                    let draft = layers::edit_draft(store, note)?;
                    // Marcar antes de gravar: falha depois da gravação esconderia uma edição já feita.
                    if discloses {
                        privacy::disclose(&dir, check.identity())?;
                    }
                    let mut result = json!({"note": store.save(draft)?});
                    state.embeddings.changed();
                    state.memory_sync.wake.notify_one();
                    layers::attach_related(&root, store, Layer::Project, &mut result);
                    return Ok(result);
                }
                Action::Forget {
                    id,
                    expected_revision,
                    confirm: true,
                } if agent => {
                    if discloses {
                        privacy::disclose(&dir, check.identity())?;
                    }
                    store.delete(&id, expected_revision)?;
                    state.embeddings.changed();
                    state.memory_sync.wake.notify_one();
                    return Ok(json!({"deleted": true, "id": id}));
                }
                Action::ClaudeSources => {
                    let sources = portable::list_claude_sources(&home, &path)?;
                    return Ok(json!({"sources": sources}));
                }
                Action::UndoImport { batch } => {
                    let undone = portable::undo(store, &batch)?;
                    state.embeddings.changed();
                    state.memory_sync.wake.notify_one();
                    usage::forget(&state, &check.project, &undone);
                    return Ok(json!({"undone": true}));
                }
                other => other,
            };
            let result = if matches!(other, Action::Brief) {
                let notes = store.newest(hangar_memory::brief::MAX_NOTES + 1)?;
                let personal = layer_notes(&root, Layer::Personal);
                let knowledge = layer_notes(&root, Layer::Knowledge);
                let matched = hangar_memory::layer::detect_topics(&path);
                let habits = habits::opening(&root, &check.project, &matched);
                let (context, refs) =
                    hangar_memory::brief::layered(&notes, &personal, &knowledge, &matched, &habits);
                shown = refs;
                json!({"context":context})
            } else {
                let changed = matches!(
                    other,
                    Action::Save { .. } | Action::Forget { .. } | Action::Import { .. }
                );
                let mut result = perform(store, other, &home)?;
                if changed {
                    state.embeddings.changed();
                    state.memory_sync.wake.notify_one();
                }
                if agent && saving {
                    layers::attach_related(&root, store, Layer::Project, &mut result);
                }
                result
            };
            if discloses && exposes(&result) {
                privacy::disclose(&dir, check.identity())?;
            }
            Ok(result)
        })?;
        if names_project {
            let label = project::label(&dir.join("memory"), &check.project);
            result["project"] = json!({"id": check.project, "label": label});
        }
        if let Some(id) = owner_forgot {
            usage::forget(&state, &check.project, &[id]);
        }
        Ok((result, shown))
    })
    .await
    .map_err(|_| Error::Unavailable)??;
    // Compartilhamento, troca de vida ou desligamento durante uma leitura invalidam o resultado.
    let current = scope(&st, name).await?;
    let mut expected = authorized;
    if rebinding {
        expected.project.clone_from(&current.project);
    }
    if current != expected {
        return Err(Error::ScopeChanged);
    }
    let used = plan.and_then(|plan| usage::executed(&current, plan, &result, &shown));
    if opening {
        st.recall.message.reopened(&recall::opening_key(&current));
    }
    recall::record_opening(&st, &current, shown)?;
    if let Some(event) = used {
        usage::spawn(&st, event);
    }
    if !agent {
        result["scope_id"] = json!(current.project);
    }
    Ok(result)
}

#[allow(clippy::too_many_arguments)]
async fn execute_search(
    st: Arc<MemoryState>,
    name: &str,
    authorized: Scope,
    scoped: bool,
    agent: bool,
    discloses: bool,
    query: String,
    query_consent: Option<String>,
    limit: Option<usize>,
) -> Result<Value, Error> {
    enum Step {
        Done(Value),
        Escalate,
    }

    let available = !agent && embedding::available(&st).await;
    let can_escalate = scoped
        && !query.trim().is_empty()
        && (agent || query_consent.is_some())
        && embedding::enabled_for(&st, &authorized.project);
    let clamped = limit.unwrap_or(10).clamp(1, 30);
    let searched = discloses.then(|| query.clone());
    let candidates = if can_escalate {
        clamped.max(30)
    } else {
        clamped
    };

    let step = {
        let dir = st.hangar_dir.clone();
        let state = st.clone();
        let path = authorized.cwd.clone();
        let home = st.env.home.clone();
        let generation = authorized.generation;
        let check = authorized.clone();
        let query_local = query.clone();
        tokio::task::spawn_blocking(move || {
            access::in_project(&dir, generation, &path, |store| {
                let root = dir.join("memory");
                if store.project_id()? != check.project {
                    return Err(Error::ScopeChanged);
                }
                if privacy::excluded(&dir, check.identity())
                    || hangar_machine_move::guard::blocks(&home, &check.name)
                {
                    return Err(Error::UnknownProject);
                }
                let local = store.search_local_bounded(&query_local, clamped, candidates)?;
                if !local.confident && can_escalate {
                    return Ok(Step::Escalate);
                }
                let mut result = embedding::local_results(local, &query_local, limit);
                if agent {
                    layers::append_search(&root, &query_local, clamped, &mut result)?;
                }
                if !agent {
                    result["paused"] = json!(settings::paused(&root, &check.project));
                    result["storage_path"] = json!(store.path().to_string_lossy());
                    embedding::attach_status(&state, store, &mut result, available);
                }
                if discloses && result["notes"].as_array().is_some_and(|a| !a.is_empty()) {
                    privacy::disclose(&dir, check.identity())?;
                }
                Ok(Step::Done(result))
            })
        })
        .await
        .map_err(|_| Error::Unavailable)??
    };

    let mut result = match step {
        Step::Done(result) => result,
        Step::Escalate => {
            let vector = embedding::query(
                &st,
                &authorized,
                &query,
                if agent {
                    None
                } else {
                    query_consent.as_deref()
                },
            )
            .await;
            let dir = st.hangar_dir.clone();
            let state = st.clone();
            let path = authorized.cwd.clone();
            let home = st.env.home.clone();
            let generation = authorized.generation;
            let check = authorized.clone();
            tokio::task::spawn_blocking(move || {
                access::in_project(&dir, generation, &path, |store| {
                    let root = dir.join("memory");
                    if store.project_id()? != check.project {
                        return Err(Error::ScopeChanged);
                    }
                    if privacy::excluded(&dir, check.identity())
                        || hangar_machine_move::guard::blocks(&home, &check.name)
                    {
                        return Err(Error::UnknownProject);
                    }
                    let mut result =
                        embedding::results_with_local(&state, store, &query, limit, vector)?;
                    if agent {
                        layers::append_search(&root, &query, clamped, &mut result)?;
                    }
                    if !agent {
                        result["paused"] = json!(settings::paused(&root, &check.project));
                        result["storage_path"] = json!(store.path().to_string_lossy());
                        embedding::attach_status(&state, store, &mut result, available);
                    }
                    if discloses && result["notes"].as_array().is_some_and(|a| !a.is_empty()) {
                        privacy::disclose(&dir, check.identity())?;
                    }
                    Ok(result)
                })
            })
            .await
            .map_err(|_| Error::Unavailable)??
        }
    };

    let current = scope(&st, name).await?;
    if current != authorized {
        return Err(Error::ScopeChanged);
    }
    if let Some(query) = searched {
        usage::spawn(&st, usage::search(&current, &query, &result));
    }
    if !agent {
        result["scope_id"] = json!(current.project);
    }
    Ok(result)
}

fn perform(store: &Store, action: Action, home: &Path) -> Result<Value, Error> {
    Ok(match action {
        Action::Export => {
            use base64::Engine;
            let markdown = portable::export(store)?;
            let okf_base64 =
                base64::engine::general_purpose::STANDARD.encode(portable::export_okf(store)?);
            json!({"markdown":markdown,"okf_base64":okf_base64})
        }
        Action::Preview {
            markdown,
            okf_base64,
            claude_project,
        } => json!(preview(markdown, okf_base64, claude_project, home)?),
        Action::Import {
            markdown,
            okf_base64,
            claude_project,
            digest,
            selected,
        } => {
            let data = preview(markdown, okf_base64, claude_project, home)?;
            json!(portable::import_notes(store, data, &digest, selected)?)
        }
        Action::Read { id } => {
            if let Some(meta) = store.read_meta_doc(&id)? {
                json!({"note": meta})
            } else {
                json!({"note": store.read_hit(&id)?})
            }
        }
        Action::History { id } => json!(store.history_view(&id)?),
        Action::Save { note } => json!({"note":store.save(note.into_draft())?}),
        Action::Forget {
            id,
            expected_revision,
            confirm: true,
        } => {
            store.delete(&id, expected_revision)?;
            json!({"deleted":true})
        }
        _ => return Err(Error::Invalid),
    })
}

fn preview(
    markdown: Option<String>,
    archive: Option<String>,
    claude_project: Option<String>,
    home: &Path,
) -> Result<portable::Preview, Error> {
    match (markdown, archive, claude_project) {
        (Some(md), None, None) => portable::preview(&md),
        (None, Some(data), None) => {
            use base64::Engine;
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(data)
                .map_err(|_| Error::Invalid)?;
            portable::okf(&bytes)
        }
        (None, None, Some(folder)) => portable::preview_claude(home, &folder),
        _ => Err(Error::Invalid),
    }
}

pub async fn tool(
    st: Arc<MemoryState>,
    headers: &HeaderMap,
    name: &str,
    raw: serde_json::Map<String, Value>,
) -> Result<Value, String> {
    let action = tool_action(name, raw)?;
    for_agent(st, headers, action)
        .await
        .map_err(|e| e.to_string())
}

const VOICE_PROJECT: &str = "memory_voice_needs_session: a memória do projeto pede `sessao` com o nome de uma sessão desta máquina que \
trabalha nele; sem ela valem só as camadas Pessoal (pessoal:<id>, layer=\"pessoal\") e Conhecimento (conhecimento:<tema>/<slug>, \
layer=\"conhecimento\" com topic)";

/// As tools da memória para a voz do dono, que não é sessão. Com `session`, a memória do projeto dela e as camadas; sem,
/// só as camadas. Quem chama já conferiu que é a voz do dono.
///
/// # Errors
///
/// O motivo em texto, para o modelo.
pub async fn voice_tool(
    st: Arc<MemoryState>,
    session: &str,
    name: &str,
    raw: serde_json::Map<String, Value>,
) -> Result<Value, String> {
    let action = tool_action(name, raw)?;
    if !agent_may_save(&action) {
        return Err(Error::Invalid.to_string());
    }
    let session = session.trim();
    if session.is_empty() {
        return in_layers(st, action).await;
    }
    let life = st
        .host
        .session_life(session)
        .await
        .ok_or_else(|| VOICE_PROJECT.to_owned())?;
    execute(st, session, &life, action, Caller::Voice)
        .await
        .map_err(|e| match e {
            Error::UnknownProject => VOICE_PROJECT.to_owned(),
            e => e.to_string(),
        })
}

/// Busca, leitura, gravação e exclusão só nas camadas, sem projeto.
async fn in_layers(st: Arc<MemoryState>, action: Action) -> Result<Value, String> {
    let which = layers::target(&action).map_err(|e| e.to_string())?;
    let searching = matches!(action, Action::Search { .. });
    if which == Layer::Project && !searching {
        return Err(VOICE_PROJECT.to_owned());
    }
    let writing = matches!(action, Action::Save { .. } | Action::Forget { .. });
    let state = st.clone();
    let result = tokio::task::spawn_blocking(move || {
        let cfg = settings::read(&state.hangar_dir)?;
        if !cfg.enabled {
            return Err(Error::Disabled);
        }
        settings::with_enabled(&state.hangar_dir, cfg.generation, |root| {
            if let Action::Search { query, limit, .. } = action {
                let mut result = json!({"notes": []});
                layers::append_search(root, &query, limit.unwrap_or(10).clamp(1, 30), &mut result)?;
                return Ok(result);
            }
            layers::execute(&hangar_memory::layer::open(root, which)?, which, action, true)
        })
    })
    .await
    .map_err(|_| Error::Unavailable.to_string())?
    .map_err(|e| e.to_string())?;
    if writing {
        st.embeddings.changed();
        st.memory_sync.wake.notify_one();
    }
    Ok(result)
}

/// A tool do MCP como ação da memória.
fn tool_action(name: &str, mut raw: serde_json::Map<String, Value>) -> Result<Action, String> {
    let invalid = || "memory_invalid: argumentos de memória inválidos".to_owned();
    let verb = match name {
        "memory_search" => "search",
        "memory_read" => match raw.remove("history") {
            Some(Value::Bool(true)) => "history",
            None | Some(Value::Bool(false)) => "read",
            _ => return Err(invalid()),
        },
        "memory_forget" => {
            raw.insert("confirm".into(), Value::Bool(true));
            "forget"
        }
        "memory_save" => {
            if raw.get("kind").is_some_and(|v| v == "summary") {
                return Err(invalid());
            }
            raw = serde_json::Map::from_iter([("note".into(), Value::Object(raw))]);
            "save"
        }
        _ => return Err(invalid()),
    };
    if raw.insert("action".into(), json!(verb)).is_some() {
        return Err(invalid());
    }
    serde_json::from_value(Value::Object(raw)).map_err(|_| invalid())
}

pub mod layers;

#[cfg(test)]
mod tests;
