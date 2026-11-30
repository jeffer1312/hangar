//! Ligação do agendador com a identidade do dono e os serviços de sessão do servidor.
use std::net::SocketAddr;
use std::sync::{Arc, Weak};

use axum::body::to_bytes;
use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::{Method, StatusCode};
use axum::response::Response;
use chrono_tz::Tz;
use hangar_scheduled_tasks::{
    DispatchHandle, Dispatcher, Engine, Error, Host, HostFuture, Outcome, Status, Store,
    SystemClock, Target, Task, TaskInput, TaskPatch,
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::OnceCell;

use crate::login_guests::store::Guest;
use crate::routes::AppState;
use crate::session_open::{OpenCaller, SessionOpenRequest};

#[derive(Default)]
pub struct Service {
    /// Só a abertura que deu certo fica guardada: a que falhou tenta de novo no próximo pedido.
    engine: OnceCell<Arc<Engine>>,
    dispatch: std::sync::OnceLock<DispatchHandle>,
    /// Se o despachante executa sozinho (`CP_AUTOMACOES`); vazio antes de ele nascer.
    automatic: std::sync::OnceLock<bool>,
}
impl Service {
    /// Costura para servidor isolado, sem inicializar produtores, sessões ou hooks da máquina.
    pub fn with_engine(engine: Arc<Engine>, dispatch: DispatchHandle) -> Self {
        let service = Self::from_engine(engine);
        let _ = service.dispatch.set(dispatch);
        let _ = service.automatic.set(true);
        service
    }
    pub fn from_engine(engine: Arc<Engine>) -> Self {
        Self {
            engine: OnceCell::new_with(Some(engine)),
            dispatch: std::sync::OnceLock::new(),
            automatic: std::sync::OnceLock::new(),
        }
    }

    async fn engine(&self, state: &Arc<AppState>) -> Result<Arc<Engine>, Error> {
        self.engine
            .get_or_try_init(|| async {
                let home = state.accounts.env.home.clone();
                let (store, timezone) = tokio::task::spawn_blocking(move || {
                    // Fuso ilegível não trava o agendador: vale UTC, que a lista mostra a quem agenda.
                    let name = iana_time_zone::get_timezone().ok();
                    let timezone: Tz = hangar_scheduled_tasks::zone_or_utc(name.as_deref());
                    if name.as_deref() != Some(timezone.name()) {
                        tracing::warn!(code = "scheduled_timezone_fallback", "fuso da máquina ilegível; tarefas em UTC");
                    }
                    Ok::<_, Error>((
                        Store::open(&home.join(".hangar/scheduled-tasks.sqlite3"))?,
                        timezone,
                    ))
                })
                .await
                .map_err(|_| Error::unavailable())??;
                Ok::<_, Error>(Arc::new(Engine::new(
                    Arc::new(store),
                    timezone,
                    Arc::new(SessionHost(Arc::downgrade(state))),
                    Arc::new(SystemClock),
                )))
            })
            .await
            .cloned()
    }
}

pub(crate) fn spawn(
    state: Arc<AppState>,
    restoration: crate::startup::Readiness,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(run_after_restoration(state, restoration))
}

/// Quanto o despachante espera o restauro das sessões antes de nascer mesmo assim.
const RESTORATION_DEADLINE: std::time::Duration = std::time::Duration::from_secs(300);

/// Só publica o despachante depois do restauro e da preparação efetiva dos provedores. Restauro que
/// não termina não deixa a máquina sem tarefas: passado o prazo, ele nasce e avisa no log.
pub async fn run_after_restoration(state: Arc<AppState>, restoration: crate::startup::Readiness) {
    let ready = async {
        state.startup.wait().await;
        restoration.wait().await;
    };
    if tokio::time::timeout(RESTORATION_DEADLINE, ready).await.is_err() {
        tracing::warn!(code = "scheduled_restoration_timeout", "restauro das sessões sem fim; agendador segue sem ele");
    }
    // Falha de abertura ou recuperação pode ser passageira (disco, trava do SQLite): o despachante
    // só nasce depois da recuperação, então a subida insiste com espera crescente.
    let mut wait = std::time::Duration::from_secs(1);
    let engine = loop {
        let ready = match state.scheduled_tasks.engine(&state).await {
            Ok(engine) => engine.recover().await.map(|()| engine),
            Err(error) => Err(error),
        };
        match ready {
            Ok(engine) => break engine,
            Err(error) => {
                tracing::warn!(code = error.code, "agendador indisponível; nova tentativa");
                tokio::time::sleep(wait).await;
                wait = (wait * 2).min(std::time::Duration::from_secs(60));
            }
        }
    };
    let automatic = match state
        .settings_snapshot()
        .and_then(|s| s.value("CP_AUTOMACOES"))
    {
        Ok(value) => value.is_none_or(|v| {
            !matches!(
                v.to_ascii_lowercase().as_str(),
                "0" | "false" | "off" | "no"
            )
        }),
        Err(_) => {
            tracing::warn!(
                code = "scheduled_automation_config_unavailable",
                "agendamento automático sem configuração; execução manual preservada"
            );
            false
        }
    };
    let (handle, dispatcher) = Dispatcher::new(engine, automatic);
    if state.scheduled_tasks.dispatch.set(handle).is_err() {
        return;
    }
    let _ = state.scheduled_tasks.automatic.set(automatic);
    dispatcher.run().await;
}

/// O convidado dono da tarefa, lido agora: a pasta e o alcance valem os de hoje, não os da criação.
async fn task_guest(state: &AppState, id: &str) -> Result<Option<Guest>, Error> {
    let (service, id) = (state.login_guests.clone(), id.to_owned());
    tokio::task::spawn_blocking(move || service.store.by_id(&id))
        .await
        .map_err(|_| Error::unavailable())?
        .map_err(|_| guests_unreadable())
}
/// A mesma regra da lista de sessões do convidado. O `visible` lê sem erro (sem leitura, vale o
/// `sees_owner`): o cadastro é relido antes, e ilegível é erro.
async fn guest_reaches(state: &AppState, guest: &Guest, name: &str) -> Result<bool, Error> {
    let life = crate::login_guests::gate::session_life(state, name).await;
    let (service, guest, name) = (state.login_guests.clone(), guest.clone(), name.to_owned());
    tokio::task::spawn_blocking(move || {
        service.store.by_id(&guest.id).map_err(|_| guests_unreadable())?;
        Ok(service.store.visible(Some(&guest), &name, life.as_deref()))
    })
    .await
    .map_err(|_| Error::unavailable())?
}
fn guests_unreadable() -> Error {
    Error {
        status: 503,
        code: "scheduled_guests_unreadable",
        message: "O cadastro de convidados está ilegível.".into(),
    }
}
fn guest_removed() -> Error {
    Error {
        status: 403,
        code: "scheduled_guest_removed",
        message: "O convidado dono desta tarefa foi removido.".into(),
    }
}

struct SessionHost(Weak<AppState>);
impl Host for SessionHost {
    fn prepare_target<'a>(&'a self, target: Target, guest: Option<&'a str>) -> HostFuture<'a, Result<Target, Error>> {
        Box::pin(async move {
            let state = self.0.upgrade().ok_or_else(Error::unavailable)?;
            let guest = match guest {
                Some(id) => Some(task_guest(&state, id).await?.ok_or_else(guest_removed)?),
                None => None,
            };
            match target {
                Target::New {
                    launch,
                    worktree,
                    base,
                } => {
                    let request = validate_launch(&launch)?;
                    // A abertura confere de novo; recusar aqui não deixa gravar tarefa que nunca abriria.
                    if let Some(guest) = &guest {
                        let cwd = crate::accounts::environment::expand(&request.cwd, &state.accounts.env.home);
                        // Os dois lados normalizados: no Windows o `canonicalize` devolve `\\?\` e a raiz gravada não.
                        if !crate::login_guests::gate::inside_root(cwd.to_str(), &guest.root) {
                            return Err(Error {
                                status: 403,
                                code: "scheduled_outside_guest_root",
                                message: "A conversa nova precisa ficar dentro da sua pasta.".into(),
                            });
                        }
                    }
                    Ok(Target::New {
                        launch,
                        worktree,
                        base,
                    })
                }
                Target::Session {
                    name,
                    session_key,
                    conversation: expected_conversation,
                } => {
                    if !hangar_core::ids::valid_session_name(&name) {
                        return Err(Error::invalid("Nome de sessão inválido."));
                    }
                    // Sessão fora do alcance do convidado é como sessão que não existe.
                    if let Some(guest) = &guest
                        && !guest_reaches(&state, guest, &name).await?
                    {
                        return Err(missing_session());
                    }
                    let home = state.accounts.env.home.clone();
                    let lookup = name.clone();
                    let recorded = tokio::task::spawn_blocking(move || {
                        crate::session_open::record::live(&home, &lookup)
                    })
                    .await
                    .map_err(|_| Error::unavailable())?
                    .map_err(|_| Error::unavailable())?;
                    let Some(runtime) = state.state.runtime.get() else {
                        return Err(if recorded.is_some() {
                            Error::unavailable()
                        } else {
                            missing_session()
                        });
                    };
                    let route = if let Some(mark) = runtime.asleep(&name).await {
                        crate::session_write::Write::Asleep(mark.key)
                    } else {
                        crate::session_write::route_write(
                            runtime,
                            &name,
                            crate::session_write::WriteRoute::Input,
                            state.write_gate_wait,
                        )
                        .await
                    };
                    let key = match route {
                        crate::session_write::Write::Rust(_pass, target) => target.key,
                        crate::session_write::Write::Asleep(key)
                        | crate::session_write::Write::Opening(key) => key,
                        crate::session_write::Write::Busy => return Err(changed_life()),
                        crate::session_write::Write::Failed(_) => return Err(Error::unavailable()),
                        _ => return Err(missing_session()),
                    };
                    if session_key
                        .as_ref()
                        .is_some_and(|expected| expected != &key)
                        || recorded.as_ref().is_some_and(|spec| spec.key != key)
                    {
                        return Err(changed_life());
                    }
                    let conversation = match tokio::time::timeout(
                        crate::locate::LOCATE_TIMEOUT,
                        state.side.info(&name),
                    )
                    .await
                    .unwrap_or(Err(crate::locate::InfoFailed("locate_timeout")))
                    {
                        Ok(info) => info.map(|info| info.session_key).filter(|id| !id.is_empty()),
                        Err(_) => return Err(Error::unavailable()),
                    };
                    // Sem conversa achada (adormecida, abrindo) não há prova de troca: o vínculo gravado fica.
                    if let (Some(expected), Some(current)) = (&expected_conversation, &conversation)
                        && expected != current
                    {
                        return Err(changed_life());
                    }
                    Ok(Target::Session {
                        name,
                        session_key: Some(key),
                        conversation: conversation.or(expected_conversation),
                    })
                }
            }
        })
    }
    fn is_open(&self, name: &str) -> HostFuture<'_, Result<bool, Error>> {
        let name = name.to_owned();
        Box::pin(async move {
            let state = self.0.upgrade().ok_or_else(Error::unavailable)?;
            if let Some(runtime) = state.state.runtime.get()
                && runtime.asleep(&name).await.is_some()
            {
                return Ok(true);
            }
            // Pane no multiplexador (com terminal, de qualquer agente) ou sidecar (sem terminal).
            let home = state.accounts.env.home.clone();
            let local = crate::mcp::identity::Local { home: &home, mux: &state.list.env().mux };
            Ok(crate::mcp::identity::exists(&local, &name).await)
        })
    }
    fn dispatch(&self, attempt: hangar_scheduled_tasks::Attempt) -> HostFuture<'_, Outcome> {
        Box::pin(async move {
            let Some(state) = self.0.upgrade() else {
                return failed("O servidor está encerrando.", false, None);
            };
            let guest = match attempt.task.guest.as_deref() {
                None => None,
                Some(id) => match task_guest(&state, id).await {
                    Ok(Some(guest)) => Some(guest),
                    Ok(None) => {
                        return Outcome {
                            disable: true,
                            ..failed("O convidado dono desta tarefa foi removido; a tarefa foi desligada.", false, None)
                        };
                    }
                    // Falha que nada abriu: a próxima ocorrência e as novas tentativas leem de novo.
                    Err(error) => return failed(&error.message, false, None),
                },
            };
            if let (Some(guest), Target::Session { name, .. }) = (&guest, &attempt.task.input.target) {
                match guest_reaches(&state, guest, name).await {
                    Ok(true) => {}
                    Ok(false) => return failed("A sessão de destino não está mais ao alcance do convidado.", false, None),
                    Err(error) => return failed(&error.message, false, None),
                }
            }
            match &attempt.task.input.target {
                Target::Session {
                    name,
                    session_key: Some(key),
                    conversation,
                } => {
                    let (status, body) = crate::session_write::input::write_bound_input(
                        &state,
                        name,
                        key,
                        conversation.as_deref(),
                        &attempt.task.input.prompt,
                    )
                    .await;
                    if body["uncertain"] == true {
                        failed(
                            "A entrada foi conservada, mas a entrega não foi confirmada. Confira a conversa antes de repetir.",
                            true,
                            Some(name.clone()),
                        )
                    } else if status.is_success() {
                        Outcome {
                            status: Status::Sent,
                            error: None,
                            session: Some(name.clone()),
                            disable: false,
                        }
                    } else {
                        // 4xx e os 5xx destes códigos vêm antes da escrita e podem ser repetidos; outro 5xx fica incerto.
                        let before_write = matches!(
                            body["detail"]["code"].as_str(),
                            Some("scheduled_runtime_unavailable" | "runtime_unhealthy" | "locate_timeout")
                        );
                        failed(
                            body["detail"]["msg"]
                                .as_str()
                                .unwrap_or("Não foi possível confirmar o envio para a sessão."),
                            status.is_server_error() && !before_write,
                            Some(name.clone()),
                        )
                    }
                }
                Target::Session { .. } => {
                    failed("A identidade da sessão não foi vinculada.", false, None)
                }
                Target::New {
                    launch,
                    worktree,
                    base,
                } => {
                    let mut request = match validate_launch(launch) {
                        Ok(request) => request,
                        Err(error) => return failed(&error.message, false, None),
                    };
                    request.name = Some(attempt.session_name.clone());
                    request.initial_prompt = Some(attempt.task.input.prompt.clone());
                    request.remember_provider = false;
                    request.take_reserved_name = false;
                    if *worktree {
                        request.branch = Some(attempt.session_name.clone());
                        request.new_branch = true;
                        request.base = base.clone();
                    }
                    let host = crate::session_open::server::ServerHost::new(state.clone()).await;
                    // A do convidado abre pelas regras dele e fica registrada nele, como no `POST /api/sessions`.
                    let caller = guest.as_ref().map_or(OpenCaller::Owner, |g| OpenCaller::Guest { root: g.root.clone() });
                    let decided = async {
                        let decision = crate::session_open::server::decide(&state, &host, request, caller, None, guest.as_ref().map(|g| g.id.as_str())).await;
                        match (decision, &guest) {
                            (crate::session_open::server::Decision::Opened(opened), Some(guest)) => {
                                let owner = crate::session_open::server::LoginGuest {
                                    id: guest.id.clone(),
                                    name: guest.name.clone(),
                                    root: guest.root.clone(),
                                };
                                let name = opened.body["name"].as_str().unwrap_or_default().to_owned();
                                let claimed = host.claim(opened, &owner).await;
                                state.login_guests.release_opening(&name);
                                match claimed {
                                    Ok(opened) => crate::session_open::server::Decision::Opened(opened),
                                    Err(error) => crate::session_open::server::Decision::Refused(error),
                                }
                            }
                            (decision, _) => decision,
                        }
                    };
                    match crate::session_open::open::SCHEDULED_OPEN.scope((), decided).await {
                        crate::session_open::server::Decision::Opened(opened) => {
                            let name = opened.body["name"]
                                .as_str()
                                .unwrap_or(&attempt.session_name)
                                .to_owned();
                            if opened.body["avisos"]
                                .as_array()
                                .is_some_and(|warnings| !warnings.is_empty())
                            {
                                failed(
                                    "A conversa foi criada com um aviso. Confira se recebeu o pedido antes de repetir.",
                                    true,
                                    Some(name),
                                )
                            } else {
                                Outcome {
                                    status: Status::Sent,
                                    error: None,
                                    session: Some(name),
                                    disable: false,
                                }
                            }
                        }
                        crate::session_open::server::Decision::Refused(error) => refused(&error),
                        crate::session_open::server::Decision::NotOurs => {
                            failed("Este destino precisa do lançador Rust.", false, None)
                        }
                    }
                }
            }
        })
    }
}

/// Os campos permitidos o armazenamento confere ao gravar; aqui só a forma do pedido de abertura.
fn validate_launch(launch: &Value) -> Result<SessionOpenRequest, Error> {
    if !launch.is_object() {
        return Err(Error::invalid("Opções de abertura inválidas."));
    }
    SessionOpenRequest::parse(
        &serde_json::to_vec(launch).map_err(|_| Error::invalid("Opções inválidas."))?,
    )
    .map_err(|_| Error::invalid("As opções da nova conversa são inválidas."))
}
fn failed(message: &str, uncertain: bool, session: Option<String>) -> Outcome {
    // O resultado não guarda a saída bruta do harness, que pode conter credenciais.
    let message = crate::diag_report::Scrubber::new(None, None)
        .scrub(message)
        .into_owned();
    Outcome {
        status: if uncertain {
            Status::Uncertain
        } else {
            Status::Failed
        },
        error: Some(message),
        session,
        disable: false,
    }
}
/// A abertura recusada; o terminal que talvez tenha ficado de pé leva o nome, para a pessoa conferir.
fn refused(error: &crate::session_open::OpenError) -> Outcome {
    if error.params["cleanup"] == false
        && let Some(name) = error.params["session"].as_str()
    {
        return failed(&error.msg, true, Some(name.to_owned()));
    }
    failed(&error.msg, error.status >= 500, None)
}
fn missing_session() -> Error {
    Error {
        status: 404,
        code: "scheduled_session_missing",
        message: "A sessão de destino não existe mais.".into(),
    }
}
fn changed_life() -> Error {
    Error {
        status: 409,
        code: "scheduled_session_changed",
        message: "A sessão de destino foi encerrada, recriada ou começou outra conversa. Escolha o destino novamente."
            .into(),
    }
}
fn error(error: Error) -> Response {
    hangar_core::http::json_response(
        StatusCode::from_u16(error.status).unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
        json!({"detail":{"code":error.code,"msg":error.message}}),
    )
}
fn task_value(task: Task) -> Value {
    let guest = task.guest.clone();
    let mut value = serde_json::to_value(task).unwrap_or(Value::Null);
    if let Some(object) = value.as_object_mut() {
        object.remove("attempt");
        object.remove("retries");
        if let Some(guest) = guest {
            object.insert("guest".into(), json!(guest));
        }
    }
    value
}

pub fn router() -> axum::Router<Arc<AppState>> {
    axum::Router::new()
        .route(
            "/api/scheduled-tasks",
            axum::routing::get(collection)
                .post(collection)
                .options(collection),
        )
        .route(
            "/api/scheduled-tasks/{id}",
            axum::routing::put(item).delete(item).options(item),
        )
        .route(
            "/api/scheduled-tasks/{id}/enabled",
            axum::routing::patch(enabled).options(enabled),
        )
        .route(
            "/api/scheduled-tasks/{id}/run",
            axum::routing::post(run).options(run),
        )
}

pub async fn collection(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    serve(state, peer, None, None, req).await
}
pub async fn item(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    serve(state, peer, Some(id), None, req).await
}
pub async fn enabled(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    serve(state, peer, Some(id), Some("enabled"), req).await
}
pub async fn run(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    serve(state, peer, Some(id), Some("run"), req).await
}
async fn serve(
    state: Arc<AppState>,
    peer: SocketAddr,
    id: Option<String>,
    action: Option<&str>,
    req: Request,
) -> Response {
    let headers = req.headers().clone();
    let method = req.method().clone();
    if let Some(response) = crate::http_cors::preflight(&method, &headers) {
        return response;
    }
    // O convidado com login usa as tarefas dele; o do convite e a porta do convidado, nenhuma.
    let login = req
        .extensions()
        .get::<crate::login_guests::gate::Login>()
        .map(|login| login.guest.clone());
    if crate::routes::on_guest_port(&req)
        || (login.is_none()
            && matches!(
                crate::share::caller::caller(&req),
                Some(crate::share::caller::Caller::Guest(_))
            ))
    {
        let mut response = error(Error {
            status: 403,
            code: "scheduled_owner_only",
            message: "Só o dono pode acessar as tarefas agendadas.".into(),
        });
        crate::routes::cors(&headers, response.headers_mut());
        return response;
    }
    if login.is_none()
        && let Err(mut response) = crate::routes::owner_gate(&state, peer, &req).await
    {
        crate::routes::cors(&headers, response.headers_mut());
        return response;
    }
    let mut response = match inner(state, id, action, req, login).await {
        Ok((status, value)) => hangar_core::http::json_response(status, value),
        Err(cause) => error(cause),
    };
    crate::routes::cors(&headers, response.headers_mut());
    crate::http_route_response::suppress_head(&method, &mut response);
    response
}
async fn inner(
    state: Arc<AppState>,
    id: Option<String>,
    action: Option<&str>,
    req: Request,
    guest: Option<Guest>,
) -> Result<(StatusCode, Value), Error> {
    let engine = state.scheduled_tasks.engine(&state).await?;
    let guest_id = guest.as_ref().map(|guest| guest.id.as_str());
    let method = req.method().clone();
    let revision = req.uri().query().and_then(|query| {
        form_urlencoded::parse(query.as_bytes())
            .find(|(key, _)| key == "revision")
            .and_then(|(_, value)| value.parse::<u64>().ok())
    });
    if matches!(method, Method::GET | Method::HEAD) && id.is_none() {
        // O dono vê todas; o convidado, só as dele.
        let tasks = engine.list().await?.into_iter().filter(|task| guest_id.is_none() || task.guest.as_deref() == guest_id);
        let mut body = json!({"tasks":tasks.map(task_value).collect::<Vec<_>>(),"server_time":engine.now().to_rfc3339(),"timezone":engine.timezone.name()});
        if let Some(automatic) = state.scheduled_tasks.automatic.get() {
            body["automatic"] = json!(automatic);
        }
        return Ok((StatusCode::OK, body));
    }
    // Tarefa de outro dono é, para o convidado, tarefa que não existe.
    if let (Some(guest_id), Some(id)) = (guest_id, id.as_deref())
        && engine.get(id).await?.guest.as_deref() != Some(guest_id)
    {
        return Err(Error::missing());
    }
    if method == Method::DELETE {
        engine
            .delete(
                id.as_deref()
                    .ok_or_else(|| Error::invalid("Identificador ausente."))?,
                revision.ok_or_else(|| Error::invalid("Informe a revisão da tarefa."))?,
            )
            .await?;
        return Ok((StatusCode::OK, json!({"ok":true})));
    }
    if action == Some("run") {
        let bytes = to_bytes(req.into_body(), 1024)
            .await
            .map_err(|_| Error::invalid("O corpo desta ação deve estar vazio."))?;
        if !bytes.is_empty() && serde_json::from_slice::<Value>(&bytes).ok() != Some(json!({})) {
            return Err(Error::invalid("O corpo desta ação deve estar vazio."));
        }
        state
            .scheduled_tasks
            .dispatch
            .get()
            .ok_or_else(Error::unavailable)?
            .run_now(
                id.as_deref()
                    .ok_or_else(|| Error::invalid("Identificador ausente."))?,
            )
            .await?;
        return Ok((StatusCode::ACCEPTED, json!({"ok":true})));
    }
    let bytes = to_bytes(req.into_body(), 192 * 1024)
        .await
        .map_err(|_| Error::invalid("O corpo da tarefa ultrapassa 192 KiB."))?;
    let mut body: Value = serde_json::from_slice(&bytes)
        .map_err(|_| Error::invalid("Pedido em formato inválido."))?;
    if action == Some("enabled") {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Enabled {
            enabled: bool,
            revision: u64,
        }
        let patch: Enabled = serde_json::from_value(body)
            .map_err(|_| Error::invalid("Informe enabled e revision."))?;
        return Ok((
            StatusCode::OK,
            task_value(
                engine
                    .set_enabled(id.as_deref().unwrap_or_default(), patch.enabled, patch.revision)
                    .await?,
            ),
        ));
    }
    let revision = if method == Method::PUT {
        body.as_object_mut()
            .and_then(|b| b.remove("revision"))
            .and_then(|r| r.as_u64())
            .ok_or_else(|| Error::invalid("Informe a revisão da tarefa."))?
    } else {
        0
    };
    // Só a criação usa o request_id; na edição ele é ignorado.
    let request_id = match body.as_object_mut().and_then(|b| b.remove("request_id")) {
        None => None,
        Some(Value::String(id)) => Some(id),
        Some(_) if method == Method::POST => return Err(Error::request_id()),
        Some(_) => None,
    };
    let task = if method == Method::POST {
        let input: TaskInput = serde_json::from_value(body).map_err(|_| {
            Error::invalid("Informe todos os campos da tarefa no formato esperado.")
        })?;
        engine
            .create_as(input, request_id.as_deref(), guest_id)
            .await?
    } else {
        // A edição pode trazer só o que muda: o agente não precisa reenviar a tarefa inteira.
        let patch: TaskPatch = serde_json::from_value(body)
            .map_err(|_| Error::invalid("Os campos da edição não estão no formato esperado."))?;
        engine
            .update(id.as_deref().unwrap_or_default(), patch, revision)
            .await?
    };
    Ok((
        if method == Method::POST {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
        task_value(task),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Conversa do convidado que abriu sem dono e não fechou: incerta e com o nome, nunca só "falhou".
    #[test]
    fn an_unclaimed_conversation_left_open_is_uncertain_with_its_name() {
        let error = crate::session_open::OpenError::new(500, "erro_criacao_sessao", "o dono da sessão não foi registrado")
            .with_params(json!({"session": "task-1", "cleanup": false}));
        let outcome = refused(&error);
        assert_eq!((outcome.status, outcome.session.as_deref()), (Status::Uncertain, Some("task-1")));
        let closed = crate::session_open::OpenError::new(500, "erro_criacao_sessao", "o dono da sessão não foi registrado")
            .with_params(json!({"session": "task-1", "cleanup": true}));
        assert_eq!(refused(&closed).session, None, "fechada, não há conversa a conferir");
    }

    /// Cadastro ilegível não decide o alcance pelo `sees_owner`.
    #[tokio::test]
    async fn an_unreadable_guest_file_is_an_error_not_a_reach() {
        let home = tempfile::tempdir().unwrap();
        let guests = home.path().join("guests.json");
        let cfg = crate::config::Config { listen: "127.0.0.1:0".parse().unwrap(), internal_secret: "s".into(), auth_token: "dono".into(),
            log_path: None, trusted: crate::auth::TrustedHosts::parse("127.0.0.1") };
        let mut state = AppState::new(cfg);
        state.login_guests = Arc::new(crate::login_guests::Service::new(crate::login_guests::Settings {
            guests: guests.clone(), vault: home.path().join("vault.json"), runtime_config: home.path().join("config.json"),
            sync_enabled: false, bootstrap: String::new(), secret: b"fixture".to_vec(), secure: false,
            rate_max: 10.into(), rate_window: 300.into() }));
        state.login_guests.store.create("Ana", home.path().to_str().unwrap(), true, true, "ana".into(), "t".into()).unwrap();
        let guest = state.login_guests.store.by_id("ana").unwrap().unwrap();
        std::fs::write(&guests, "ilegível").unwrap();
        let error = guest_reaches(&state, &guest, "do-dono").await.unwrap_err();
        assert_eq!((error.status, error.code), (503, "scheduled_guests_unreadable"));
    }
}
