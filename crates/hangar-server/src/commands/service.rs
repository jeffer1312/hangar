use super::{
    Catalog, CommandInfo,
    cache::{Cache, valid_commands},
    probe::NativeProbe,
};
use crate::{accounts::AccountService, routes::AppState};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

pub struct Context {
    pub cwd: Option<PathBuf>,
    pub config_dir: Option<PathBuf>,
    pub settings: Value,
    pub terminal: bool,
    pub cli: Vec<Value>,
    pub terminal_commands: Value,
    /// Sem a sondagem guardada, espera por ela (sessão aberta) ou responde já com a lista do disco
    /// (tela sem sessão), e a próxima abertura do `/` pega a da CLI.
    pub wait_probe: bool,
}

impl Default for Context {
    fn default() -> Self {
        Self {
            cwd: None,
            config_dir: None,
            settings: Value::Null,
            terminal: true,
            cli: Vec::new(),
            terminal_commands: Value::Null,
            wait_probe: true,
        }
    }
}

impl Context {
    pub fn headless(metadata: &Value, view: &Value) -> Self {
        Self {
            cwd: metadata["cwd"]
                .as_str()
                .filter(|p| !p.is_empty())
                .map(PathBuf::from),
            config_dir: metadata["config_dir"]
                .as_str()
                .filter(|p| !p.is_empty())
                .map(PathBuf::from),
            settings: metadata["claude_settings"].clone(),
            terminal: false,
            cli: valid_commands(&view["commands"]),
            terminal_commands: view["terminal_commands"].clone(),
            wait_probe: true,
        }
    }
}

#[derive(Default)]
pub struct Service {
    catalog: Mutex<Catalog>,
    caches: Mutex<HashMap<PathBuf, Arc<Cache>>>,
}

impl Service {
    pub async fn list(
        self: &Arc<Self>,
        accounts: AccountService,
        context: Context,
    ) -> Result<Vec<CommandInfo>, &'static str> {
        let cache = self
            .caches
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(accounts.env.home.clone())
            .or_insert_with(|| Arc::new(Cache::new(&accounts.env.home)))
            .clone();
        let config_dir = context
            .config_dir
            .clone()
            .unwrap_or_else(|| accounts.env.claude_base.clone());
        let cli = if context.cli.is_empty() {
            let probe = Arc::new(NativeProbe {
                accounts: accounts.clone(),
                // Pasta apagada: a consulta volta à pasta temporária em vez de falhar.
                cwd: context.cwd.clone().filter(|cwd| {
                    let usable = cwd.is_dir();
                    if !usable {
                        tracing::warn!(
                            code = "claude_commands_cwd_unavailable",
                            "pasta da sessão inacessível; catálogo sem as configurações do projeto"
                        );
                    }
                    usable
                }),
                settings: context.settings.clone(),
            });
            // A conta padrão roda sem CLAUDE_CONFIG_DIR, como o pane da sessão.
            let account = context.config_dir.clone();
            if context.wait_probe {
                cache.get_ready(probe, account).await
            } else {
                cache.get(probe, account).await
            }
        } else {
            Some(context.cli.clone())
        };
        let service = self.clone();
        tokio::task::spawn_blocking(move || {
            let excluded: Vec<String> = if context.terminal {
                Vec::new()
            } else {
                let names = context
                    .terminal_commands
                    .as_array()
                    .filter(|v| !v.is_empty())
                    .cloned()
                    .unwrap_or_else(|| vec![json!("color"), json!("doctor")]);
                // O CLI ainda marca reload-plugins como TUI embora o aceite em stream-json.
                names
                    .into_iter()
                    .filter_map(|v| {
                        v.as_str()
                            .filter(|n| *n != "reload-plugins")
                            .map(str::to_owned)
                    })
                    .collect()
            };
            let commands = service
                .catalog
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .compose_for_config(
                    &config_dir,
                    context.cwd.as_deref(),
                    cli.as_deref(),
                    &excluded,
                    context.terminal,
                );
            match crate::claude_customizations::filter_commands(
                context.cwd,
                config_dir,
                context.settings,
                &commands,
            ) {
                Ok(hidden) => commands
                    .into_iter()
                    .filter(|c| !hidden.contains(&c.name))
                    .collect(),
                Err(error) => {
                    tracing::warn!(
                        code = error.code,
                        "filtro de comandos indisponível; conservando o catálogo completo"
                    );
                    commands
                }
            }
        })
        .await
        .map_err(|_| "claude_commands_catalog_failed")
    }
}

pub async fn route(
    State(st): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let (_, who) = match crate::routes::who(&st, peer, &req).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    let Some(name) = crate::session_write::session_name(req.uri().path()).filter(|name| {
        who.as_ref()
            .is_some_and(|caller| caller.can(name, req.method()))
    }) else {
        // O Python não tem mais a rota: quem não pode recebe a recusa daqui.
        return crate::session_write::stranger(&st, peer, req, who.as_ref()).await;
    };
    let file = format!(
        "{}.json",
        crate::list::discover_other::sanitize_session_name(&name)
    );
    let sidecar = |folder: &str| st.accounts.env.home.join(".hangar").join(folder).join(&file).is_file();
    let provider = match st.state.runtime.get() {
        Some(runtime) => runtime.entry_provider(&name).await,
        None => None,
    };
    if provider.as_deref() == Some("codex") || sidecar("codex-sessions") {
        return crate::session_write::codex::commands(State(st), ConnectInfo(peer), req).await;
    }
    let headers = req.headers().clone();
    // O catálogo daqui é o do Claude, que o OpenCode não atende.
    if provider.as_deref() == Some("opencode") || sidecar("opencode-sessions") {
        let mut response = crate::session_write::json_response(StatusCode::OK, json!([]));
        crate::routes::cors(&headers, response.headers_mut());
        return response;
    }
    let mut response = serve(&st, req).await;
    crate::routes::cors(&headers, response.headers_mut());
    response
}

pub async fn serve(st: &Arc<AppState>, req: Request) -> Response {
    let Some(name) = crate::session_write::session_name(req.uri().path()) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let context = match context(st, &name).await {
        Ok(context) => context,
        Err(code) => return failed(st, &name, code),
    };
    match st.command_catalog.list(st.accounts.clone(), context).await {
        Ok(commands) => crate::session_write::json_response(StatusCode::OK, json!(commands)),
        Err(code) => failed(st, &name, code),
    }
}

pub(crate) const NEW_CHAT_PATH: &str = "/api/claude/commands";

/// `GET /api/claude/commands`: a lista do `/` da conversa que ainda vai nascer, na pasta e conta
/// escolhidas. Só o dono.
pub async fn new_chat_route(
    State(st): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let (forward, owner) = match crate::routes::gate(&st, peer, &req).await {
        Ok(value) => value,
        Err(e) => return crate::auth::unavailable(e),
    };
    if !owner {
        return crate::routes::pass(&st, req, &forward).await;
    }
    let headers = req.headers().clone();
    let mut response = serve_new_chat(&st, req).await;
    crate::routes::cors(&headers, response.headers_mut());
    response
}

fn refused(status: StatusCode, code: &'static str, msg: &str, params: Value) -> Response {
    crate::diag::coded(
        crate::session_write::json_response(
            status,
            crate::session_write::detail_body(code, msg, params),
        ),
        code,
    )
}

/// Pasta e conta opcionais: sem pasta, só o que é da conta (comandos, skills e plugins dela).
pub async fn serve_new_chat(st: &Arc<AppState>, req: Request) -> Response {
    let query: HashMap<String, String> =
        form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes())
            .into_owned()
            .collect();
    let raw_cwd = query.get("cwd").filter(|v| !v.is_empty()).cloned();
    let chosen = query.get("config_dir").filter(|v| !v.is_empty()).cloned();
    let terminal = !query
        .get("headless")
        .is_some_and(|v| v == "1" || v == "true");
    let accounts = st.accounts.clone();
    let checked = tokio::task::spawn_blocking(
        move || -> Result<(Option<PathBuf>, Option<PathBuf>), Response> {
            let config_dir = match chosen {
                None => None,
                Some(dir) => {
                    let known = accounts.claude_catalog().map_err(|e| {
                        refused(StatusCode::SERVICE_UNAVAILABLE, e.code, &e.message, json!({}))
                    })?;
                    let Some(entry) = known
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|a| a["path"].as_str() == Some(dir.as_str()))
                    else {
                        return Err(refused(
                            StatusCode::BAD_REQUEST,
                            "erro_config_dir_invalido",
                            "config_dir inválido",
                            json!({}),
                        ));
                    };
                    // A conta ativa do servidor nasce sem CLAUDE_CONFIG_DIR: a mesma sondagem guardada das sessões dela.
                    (entry["active"] != json!(true)).then(|| PathBuf::from(dir))
                }
            };
            let cwd = match raw_cwd {
                None => None,
                Some(raw) => {
                    let path = hangar_workspace::real(Path::new(&raw));
                    if !path.is_dir() {
                        return Err(refused(
                            StatusCode::BAD_REQUEST,
                            "erro_cwd_inexistente",
                            "a pasta não existe",
                            json!({"cwd": raw}),
                        ));
                    }
                    Some(path)
                }
            };
            Ok((cwd, config_dir))
        },
    )
    .await;
    let (cwd, config_dir) = match checked {
        Ok(Ok(value)) => value,
        Ok(Err(response)) => return response,
        Err(_) => return failed(st, "", "claude_commands_context_failed"),
    };
    let context = Context {
        cwd,
        config_dir,
        terminal,
        wait_probe: false,
        ..Default::default()
    };
    match st.command_catalog.list(st.accounts.clone(), context).await {
        Ok(commands) => crate::session_write::json_response(StatusCode::OK, json!(commands)),
        Err(code) => failed(st, "", code),
    }
}

fn failed(st: &AppState, name: &str, code: &'static str) -> Response {
    st.diag.report(
        "rust.commands_failed",
        name,
        code,
        "catálogo de comandos indisponível",
    );
    crate::session_write::json_response(
        StatusCode::SERVICE_UNAVAILABLE,
        crate::session_write::detail_body(
            code,
            "Não foi possível consultar os comandos desta sessão.",
            json!({}),
        ),
    )
}

async fn context(st: &Arc<AppState>, name: &str) -> Result<Context, &'static str> {
    if let Some(runtime) = st.state.runtime.get() {
        if let Some(view) = runtime.claude_catalog_view(name).await {
            let (metadata, view) = view.map_err(|_| "claude_commands_runtime_unavailable")?;
            return Ok(Context::headless(&metadata, &view));
        }
        if let Some(target) = runtime
            .terminal_target(name)
            .await
            .map_err(|_| "claude_commands_runtime_unavailable")?
        {
            let procs = st.list.env().procs.clone();
            let pid = i64::from(target.metadata.agent_pid);
            let found = tokio::task::spawn_blocking(move || process_context(&*procs, pid, None))
                .await
                .map_err(|_| "claude_commands_context_failed")?;
            if found.cwd.is_some() {
                return Ok(found);
            }
        }
    }
    let path = st
        .accounts
        .env
        .home
        .join(".hangar/claude-headless")
        .join(format!(
            "{}.json",
            crate::list::discover_other::sanitize_session_name(name)
        ));
    let metadata = tokio::task::spawn_blocking(move || read_metadata(&path))
        .await
        .map_err(|_| "claude_commands_context_failed")?;
    if let Some(metadata) = metadata {
        return Ok(Context::headless(&metadata, &Value::Null));
    }
    match st.list.discovered_session(name).await {
        Ok(Some((row, pid))) => {
            let procs = st.list.env().procs.clone();
            tokio::task::spawn_blocking(move || {
                let cwd = row.cwd.filter(|v| !v.is_empty()).map(PathBuf::from);
                match pid {
                    Some(pid) => process_context(&*procs, i64::from(pid), cwd),
                    None => Context {
                        cwd,
                        ..Default::default()
                    },
                }
            })
            .await
            .map_err(|_| "claude_commands_context_failed")
        }
        outcome => {
            let code = outcome
                .err()
                .map(|e| e.code)
                .unwrap_or("claude_commands_session_missing");
            st.diag.report(
                "rust.commands_context",
                name,
                code,
                "sem pasta da sessão; catálogo global de reserva",
            );
            Ok(Context::default())
        }
    }
}

fn read_metadata(path: &Path) -> Option<Value> {
    match crate::runtime::queue::read_replaced(path) {
        Ok(raw) => match serde_json::from_slice::<Value>(&raw) {
            Ok(value) if value.is_object() => Some(value),
            _ => {
                tracing::warn!(
                    code = "claude_commands_sidecar_invalid",
                    "sidecar da sessão ilegível; usando contexto de reserva"
                );
                None
            }
        },
        Err(error) => {
            if error.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(code = "claude_commands_sidecar_unreadable", io_kind = ?error.kind(), "sidecar da sessão ilegível");
            }
            None
        }
    }
}

fn process_context(
    procs: &dyn crate::list::procs::ProcessView,
    pid: i64,
    cwd: Option<PathBuf>,
) -> Context {
    let variable = |key| match procs.env_var(pid, key) {
        Ok(value) => value.filter(|v| !v.is_empty()),
        Err(_) => {
            tracing::warn!(
                code = "claude_commands_environ_unreadable",
                "ambiente do agente ilegível; usando contexto de reserva"
            );
            None
        }
    };
    let settings = variable("HANGAR_CLAUDE_SETTINGS")
        .and_then(|raw| serde_json::from_str(&raw.to_string_lossy()).ok())
        .unwrap_or(Value::Null);
    Context {
        cwd: cwd.or_else(|| procs.cwd(pid)),
        config_dir: variable("CLAUDE_CONFIG_DIR").map(PathBuf::from),
        settings,
        ..Default::default()
    }
}
