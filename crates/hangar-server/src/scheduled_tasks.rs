//! Ligação do agendador com a identidade do dono e os serviços de sessão do servidor.
pub mod jev;
pub mod watch;
pub(crate) mod webhook;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use axum::body::to_bytes;
use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::{Method, StatusCode};
use axum::response::Response;
use chrono_tz::Tz;
use hangar_scheduled_tasks::{
    DispatchHandle, Dispatcher, Engine, Error, Host, HostFuture, Outcome, Schedule, Status, Store,
    SystemClock, Target, Task, TaskInput, TaskPatch, Unreadable, Visibility,
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::OnceCell;

use hangar_api::session::{ScheduledMark, SessionRow};

use crate::list::mux::Mux;
use crate::login_guests::store::Guest;
use crate::routes::AppState;
use crate::groups::link_state::blocking;
use crate::session_open::{Account, AgentProvider, OpenCaller, PermissionMode, SessionOpenRequest, SessionSpec, Surface};
use crate::session_write::message_source::MessageContext;

/// Chave do spec → tarefa que abriu a sessão: lido dos specs na primeira lista e acrescido a cada abertura.
#[derive(Default)]
struct Opened {
    index: Option<Arc<HashMap<String, String>>>,
    /// Aberturas de antes do índice existir: entram nele quando a leitura termina.
    early: HashMap<String, String>,
}

#[derive(Default)]
pub struct Service {
    /// Só a abertura que deu certo fica guardada: a que falhou tenta de novo no próximo pedido.
    engine: OnceCell<Arc<Engine>>,
    dispatch: std::sync::OnceLock<DispatchHandle>,
    opened: Mutex<Opened>,
    pub(crate) tracker: Arc<watch::Tracker>,
    intake: webhook::Intake,
}
impl Service {
    /// Costura para servidor isolado, sem inicializar produtores, sessões ou hooks da máquina.
    pub fn from_engine(engine: Arc<Engine>) -> Self {
        Self {
            engine: OnceCell::new_with(Some(engine)),
            dispatch: std::sync::OnceLock::new(),
            opened: Mutex::default(),
            tracker: Arc::default(),
            intake: webhook::Intake::default(),
        }
    }

    pub(crate) fn is_silencing_finished(&self, session_name: &str) -> bool {
        self.tracker.is_silencing_finished(session_name)
    }

    /// Pedido interativo (cofre, rascunho de WhatsApp) numa execução oculta a revela e cancela o fechamento silencioso.
    /// Se chegar durante a janela entre abrir/enviar e registrar o acompanhamento, guarda o pedido atomicamente
    /// sob a mesma trava para aplicar no registro.
    pub(crate) fn reveal_if_tracked(&self, st: &Arc<AppState>, session_name: &str) {
        if !self.tracker.check_or_note_pending_reveal(session_name) {
            return;
        }
        let (st, name) = (st.clone(), session_name.to_owned());
        tokio::spawn(async move {
            let _ = watch::reveal_session(&st, &name, None, None, false, "interactive_request").await;
        });
    }

    /// A última lista de tarefas que o motor leu; `None` antes de ele abrir.
    pub(crate) fn published(&self) -> Option<Arc<Vec<Task>>> {
        self.engine.get().map(|engine| engine.published())
    }

    fn remember_opened(&self, key: &str, task: &str) {
        let mut opened = self.opened.lock().unwrap_or_else(PoisonError::into_inner);
        match opened.index.as_mut() {
            Some(index) => { Arc::make_mut(index).insert(key.to_owned(), task.to_owned()); }
            // A leitura em curso pode ter passado pela pasta antes do spec novo.
            None => { opened.early.insert(key.to_owned(), task.to_owned()); }
        }
    }

    async fn opened_index(&self, home: &std::path::Path) -> Arc<HashMap<String, String>> {
        if let Some(index) = self.opened.lock().unwrap_or_else(PoisonError::into_inner).index.clone() {
            return index;
        }
        let dir = crate::session_open::record::dir(home);
        match tokio::task::spawn_blocking(move || scan_opened(&dir)).await {
            Ok(Ok(mut index)) => {
                let mut opened = self.opened.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(kept) = &opened.index {
                    return kept.clone();
                }
                index.extend(std::mem::take(&mut opened.early));
                let index = Arc::new(index);
                opened.index = Some(index.clone());
                index
            }
            // Leitura que falhou não fica guardada: a rodada seguinte lê de novo.
            Ok(Err(error)) => {
                if crate::warn_limit::allow(Some("scheduled.list"), "scheduled_specs_unreadable") {
                    tracing::warn!(code = "scheduled_specs_unreadable", %error, "agendamento: os registros das sessões não se leram");
                }
                Arc::default()
            }
            Err(_) => Arc::default(),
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

/// Só publica o despachante depois do restauro e da preparação efetiva dos provedores. Restauro que
/// não termina não deixa a máquina sem tarefas: passado o prazo, ele nasce e avisa no log.
pub async fn run_after_restoration(state: Arc<AppState>, restoration: crate::startup::Readiness) {
    if !crate::startup::restored(&state, &restoration).await {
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
    // Sem ler a escolha do dono nada roda sozinho, só o "Executar agora"; a leitura insiste até conseguir.
    let automatic = automatic_setting(&state);
    let (handle, dispatcher) = Dispatcher::new(engine.clone(), automatic.unwrap_or(false));
    if state.scheduled_tasks.dispatch.set(handle.clone()).is_err() {
        return;
    }
    state.list.set_scheduled(state.scheduled_tasks.clone());
    let intake = webhook::run(state.clone(), engine, handle.clone());
    if automatic.is_some() {
        tokio::join!(dispatcher.run(), intake);
    } else {
        tokio::join!(dispatcher.run(), intake, set_automatic_when_readable(&handle, || automatic_setting(&state)));
    }
}

/// `CP_AUTOMACOES`; `None` = o arquivo de ajustes não se leu agora.
fn automatic_setting(state: &AppState) -> Option<bool> {
    match state
        .settings_snapshot()
        .and_then(|s| s.value("CP_AUTOMACOES"))
    {
        Ok(value) => Some(value.is_none_or(|v| {
            !matches!(
                v.to_ascii_lowercase().as_str(),
                "0" | "false" | "off" | "no"
            )
        })),
        Err(error) => {
            if crate::warn_limit::allow(Some("scheduled.automatic"), "scheduled_automation_config_unavailable") {
                tracing::warn!(
                    code = "scheduled_automation_config_unavailable", %error,
                    "agendamento automático sem configuração; execução manual preservada e nova leitura em seguida"
                );
            }
            None
        }
    }
}

async fn set_automatic_when_readable(handle: &DispatchHandle, read: impl Fn() -> Option<bool>) {
    let mut wait = std::time::Duration::from_secs(1);
    loop {
        tokio::time::sleep(wait).await;
        if let Some(automatic) = read() {
            handle.set_automatic(automatic);
            return;
        }
        wait = (wait * 2).min(std::time::Duration::from_secs(60));
    }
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

/// Antes de servir a primeira conversa: sem o registro aberto, o pedido sai cru, com a chave.
pub fn open_cards(home: &std::path::Path, claude: &std::path::Path) {
    let queues = claude.join(".hangar-queue");
    match hangar_task_cards::Cards::open(&home.join(".hangar/task-cards.sqlite3")) {
        Ok(cards) => hangar_task_cards::install(cards.with_queue(move |session| {
            let state = crate::runtime::queue::load_state(&crate::runtime::codex_terminal::queue_files(&queues, session).0)?;
            Ok(state.map(|state| {
                let waiting = crate::runtime::queue::waiting_ids(&state, 0.0);
                queued_entries(&state.rows, |row| waiting.iter().any(|id| row["id"] == *id))
            }).unwrap_or_default())
        })),
        Err(error) => tracing::warn!(code = "task_cards_unavailable", %error, "cartões das tarefas indisponíveis; os pedidos aparecem como mensagem comum"),
    }
}

/// As entradas da fila como o registro dos cartões as confere; o lote entregue dá uma por mensagem que juntou.
pub(crate) fn queued_entries(rows: &[Value], waits: impl Fn(&Value) -> bool) -> Vec<hangar_task_cards::Queued> {
    let mut entries = Vec::new();
    for row in rows.iter().filter(|row| row["papel"] != "assistant") {
        let members = row["batch_entries"].as_array().map_or(std::slice::from_ref(row), Vec::as_slice);
        let left_at = if waits(row) { None } else if members.len() > 1 { Some(f64::INFINITY) } else {
            Some(["claimed_ts", "dispatched_ts"].iter().find_map(|key| row[*key].as_f64()).unwrap_or(0.0))
        };
        entries.extend(members.iter().filter_map(|member| Some(hangar_task_cards::Queued {
            id: member["id"].as_str()?.to_owned(),
            text: hangar_core::handoff::strip_inline_dossier(member["text"].as_str()?),
            ts: member["ts"].as_f64()?,
            left_at,
        })));
    }
    entries
}

/// Antes do envio: a mensagem pode aparecer na conversa antes de a entrega responder.
async fn record_card(card: &hangar_task_cards::Sent, dispatched: &str) -> Option<i64> {
    let (card, dispatched) = (card.clone(), dispatched.to_owned());
    tokio::task::spawn_blocking(move || hangar_task_cards::record(&card, &dispatched)).await.ok().flatten()
}

/// O envio que não vira mensagem (recusado com certeza, tirado ou editado na fila) sai do registro: a mesma frase escrita
/// depois é da pessoa.
pub(crate) async fn forget_card(card: Option<i64>) {
    let Some(card) = card else { return };
    let _ = tokio::task::spawn_blocking(move || hangar_task_cards::forget(card)).await;
}

/// Liga o envio à sessão que o recebe e à conversa dela; a que ainda não existe se liga quando a lista a vir ([`bind_cards`]).
async fn bind_card(state: &AppState, card: Option<i64>, name: &str, key: &str) {
    let Some(card) = card else { return };
    let row = tokio::time::timeout(crate::locate::LOCATE_TIMEOUT, state.list.find_row(name)).await;
    let conversation = row.ok().and_then(Result::ok).flatten().as_ref().and_then(card_conversation);
    let key = key.to_owned();
    let _ = tokio::task::spawn_blocking(move || hangar_task_cards::bind(card, &key, conversation.as_deref())).await;
}

/// O Antigravity no primeiro uso mostra uma conversa provisória, sem arquivo.
fn card_conversation(row: &SessionRow) -> Option<String> {
    row.jsonl.as_deref().filter(|path| row.provider != "antigravity" || std::path::Path::new(path).is_file())
        .map(crate::locate::session_key).filter(|id| !id.is_empty())
}

/// Codex, Pi, omp e Kimi só criam a conversa depois de a sessão abrir: a primeira lista que a mostra liga o pedido a ela.
async fn bind_cards(mux: &Mux, rows: &[SessionRow]) {
    let unbound = hangar_task_cards::unbound(crate::state::monitor::wall_now());
    if unbound.is_empty() { return; }
    for row in rows {
        let Some(conversation) = card_conversation(row) else { continue };
        let Some(key) = crate::session_description::index::row_key(mux, row).await.filter(|key| unbound.contains(key)) else { continue };
        let _ = tokio::task::spawn_blocking(move || hangar_task_cards::appeared(&key, &conversation)).await;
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
                    session_name,
                } => {
                    let request = validate_launch(&launch)?;
                    // A abertura confere de novo; recusar aqui não deixa gravar tarefa que nunca abriria.
                    if let Some(guest) = &guest {
                        let cwd = crate::accounts::environment::expand(&request.cwd, &state.accounts.env.home);
                        if !hangar_workspace::real(&cwd).starts_with(hangar_workspace::real(&guest.root)) {
                            return Err(Error {
                                status: 403,
                                code: "scheduled_outside_guest_root",
                                message: "A conversa nova precisa ficar dentro da sua pasta.".into(),
                            });
                        }
                        if guest.asks_approval && request.permission_mode.as_deref().is_some_and(crate::session_open::PermissionMode::named_acts_alone) {
                            return Err(Error {
                                status: 403,
                                code: hangar_session_open_policy::GUEST_MODE_REFUSED,
                                message: "O convidado não agenda conversa num modo que age sem pedir aprovação.".into(),
                            });
                        }
                    }
                    Ok(Target::New {
                        launch,
                        worktree,
                        base,
                        session_name,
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
                    // Vincula a vida que atende o nome agora: a de antes pode ter fechado, sido recriada ou trocado de conversa.
                    let key = live_key(&state, &name).await?.ok_or_else(missing_session)?;
                    let conversation = current_conversation(&state, &name).await?;
                    Ok(session_target(name, key, session_key.as_deref(), expected_conversation, conversation))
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
            let message = MessageContext::automation(&state, guest.is_none());
            let mut visibility = attempt.task.input.visibility;
            let list_home = watch::list_home(&state);
            let mut target = attempt.linked.as_ref().unwrap_or(&attempt.task.input.target);
            let linked = attempt.linked.is_some();
            let started_at = crate::state::monitor::wall_now();
            let mut followed = None;
            if let Target::Session { name, session_key: Some(key), conversation } = target {
                // Outro pedido agora trocaria o acompanhamento do aviso anterior, e o alerta dele se perderia.
                if linked && state.scheduled_tasks.tracker.tracks(key) {
                    return waits_for_the_conversation(&state, name);
                }
                let mut record = None;
                if linked {
                    let (home, key, conversation) = (list_home.clone(), key.clone(), conversation.clone());
                    let wants_hidden = visibility.is_hidden();
                    let read = blocking(move || {
                        let record = thread_record(&home, &key, conversation.as_deref())?;
                        let hidden = wants_hidden && watch::is_still_hidden(&home, record.as_ref().map_or(&key, |spec| &spec.key))?;
                        Ok((record, hidden))
                    })
                    .await;
                    match read {
                        Ok((found, hidden)) => {
                            // A que o dono mostrou, ou em que ele escreveu, segue à vista: não se oculta nem se fecha de novo.
                            if !hidden { visibility = Visibility::Visible; }
                            record = found;
                        }
                        Err(_) => return failed("O registro da conversa não se leu; nada foi enviado.", false, Some(name.clone())),
                    }
                }
                let thread = linked.then(|| (attempt.task.id.as_str(), record.clone()));
                let follow = follow_with_resume_flag(&state, guest.is_some(), name, key, conversation.as_deref(), thread);
                let found = if visibility.is_hidden() {
                    crate::session_open::open::START_HIDDEN.scope((), follow).await
                } else {
                    follow.await
                };
                match found {
                    // A mesma conversa, acompanhada com outra chave que não a do vínculo.
                    Ok((name, key, _)) if linked && state.scheduled_tasks.tracker.tracks(&key) => return waits_for_the_conversation(&state, &name),
                    Ok(found) => {
                        // A chave nova da conversa também é desta tarefa: a linha segue com a marca dela.
                        if linked && (found.2 || record.as_ref().is_some_and(|spec| spec.key == found.1 && spec.scheduled_task.is_some())) { state.scheduled_tasks.remember_opened(&found.1, &attempt.task.id); }
                        followed = Some(found);
                    }
                    Err(lost) if linked && lost.gone => {
                        tracing::info!(code = "scheduled_thread_gone", session = %name, "a conversa deste assunto não existe mais; abrindo outra");
                        (target, visibility) = (&attempt.task.input.target, attempt.task.input.visibility);
                    }
                    Err(lost) => {
                        let uncertain = lost.outcome.status == Status::Uncertain;
                        if visibility.is_hidden() && shows_on_failure(linked, attempt.retries_left, uncertain, lost.opened.is_some()) {
                            match (&lost.opened, &record) {
                                (Some(name), _) => reveal_if_open(&state, name, None, "resume_not_ready").await,
                                (None, Some(spec)) => reveal_if_open(&state, &spec.name, Some(&spec.key), "send_failed").await,
                                (None, None) => {}
                            }
                        }
                        return lost.outcome;
                    }
                }
            }
            match (target, followed) {
                (Target::Session { session_key: Some(key), conversation, .. }, Some((name, current_key, resumed_from_archive))) => {
                    let name = &name;
                    let (baseline_reply_at, hid_by_us) = if visibility.is_hidden() {
                        let baseline = state
                            .list
                            .find_row(name)
                            .await
                            .ok()
                            .flatten()
                            .and_then(|row| row.last_reply_at)
                            .or(Some(started_at));
                        let (home_mark, key_mark, now) = (list_home.clone(), current_key.clone(), started_at);
                        // A conversa já aberta de um assunto só é conferida: ocultar aqui desfaria um "Mostrar".
                        let only_check = linked && !resumed_from_archive;
                        // `None`: a sessão não tem registro e não pode ser ocultada.
                        let marked = tokio::task::spawn_blocking(move || -> std::io::Result<Option<bool>> {
                            if !crate::session_visibility::store::registered(&home_mark, &key_mark)? {
                                return Ok(None);
                            }
                            let was_hidden = watch::is_still_hidden(&home_mark, &key_mark)?;
                            if !only_check {
                                crate::session_visibility::store::set_hidden(&home_mark, &key_mark, true, now)?;
                            }
                            Ok(Some(!was_hidden))
                        })
                        .await;
                        crate::session_visibility::fill::forget(name);
                        state.list.invalidate();
                        let hid_by_us = match marked {
                            Ok(Ok(Some(shown))) if only_check => {
                                if shown { visibility = Visibility::Visible; }
                                false
                            }
                            Ok(Ok(Some(changed))) => changed || resumed_from_archive,
                            other => {
                                let reason = match &other {
                                    Ok(Ok(_)) => "sessão sem registro".to_owned(),
                                    Ok(Err(error)) => error.to_string(),
                                    Err(_) => "tarefa interrompida".to_owned(),
                                };
                                tracing::warn!(code = "scheduled_hidden_mark_failed", session = %name, %reason, "sessão não ocultada; envio agendado oculto cancelado");
                                state.diag.report("rust.scheduled_tasks", name, "scheduled_hidden_mark_failed", "sessão não ocultada; envio agendado oculto cancelado");
                                // A retomada do Arquivo já a ocultou: volta visível, como em qualquer falha antes do envio.
                                if shows_on_failure(linked, attempt.retries_left, false, resumed_from_archive) {
                                    reveal_or_track(&state, &list_home, &attempt, name, &current_key, started_at, None, false, "hide_failed").await;
                                }
                                return failed("Não foi possível ocultar a sessão de destino; nada foi enviado.", false, Some(name.clone()));
                            }
                        };
                        (baseline, hid_by_us)
                    } else {
                        (None, false)
                    };
                    let dispatched_prompt = watch::wrap_prompt(&attempt.task.input.prompt, visibility);
                    let card = record_card(&attempt.card, &dispatched_prompt).await;
                    bind_card(&state, card, name, &current_key).await;
                    crate::owner_ask::guest_wrote(&state, name, Some(&dispatched_prompt), crate::state::monitor::wall_now()).await;
                    // A vida achada agora é a conferida: a conversa dela é a que recebe, também depois do `/clear`.
                    let (status, body) = message.scope(crate::session_write::input::write_bound_input(
                        &state,
                        name,
                        &current_key,
                        None,
                        &dispatched_prompt,
                    ))
                    .await;
                    let uncertain = delivery_uncertain(status, &body);
                    let mut reached = None;
                    if status.is_success() || linked {
                        let current = current_conversation(&state, name).await.ok().flatten();
                        let seen = session_target(name.clone(), current_key.clone(), Some(key), conversation.clone(), current);
                        if !linked && seen != attempt.task.input.target {
                            rebind(&state, &attempt.task.id, attempt.task.input.target.clone(), seen.clone()).await;
                        }
                        reached = Some(seen);
                    }
                    // De novo depois do envio: um `/clear` no meio troca a conversa que o recebeu.
                    if status.is_success() || uncertain { bind_card(&state, card, name, &current_key).await; } else { forget_card(card).await; }
                    if status.is_success() && !uncertain && visibility.is_hidden() {
                        let run = watch::TrackedRun {
                            // A conversa que a própria tarefa abriu fecha sozinha; a do dono, nunca.
                            auto_close_on_silent: linked,
                            baseline_reply_at,
                            ..watch::TrackedRun::new(&attempt, visibility, name, &current_key, started_at)
                        };
                        if state.scheduled_tasks.tracker.register(&list_home, run).await {
                            let _ = watch::reveal_session(&state, name, Some(current_key.clone()), None, false, "interactive_request").await;
                        }
                    }
                    if visibility.is_hidden() && (uncertain || !status.is_success()) && shows_on_failure(linked, attempt.retries_left, uncertain, hid_by_us) {
                        let reason = uncertain.then(|| "entrega não confirmada; confira a conversa".to_owned());
                        let send_push = uncertain && visibility == hangar_scheduled_tasks::Visibility::HiddenNotify;
                        let cause = if uncertain { "delivery_uncertain" } else { "send_failed" };
                        reveal_or_track(&state, &list_home, &attempt, name, &current_key, started_at, reason, send_push, cause).await;
                    }
                    let outcome = if body["uncertain"] == true {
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
                            conversation: None,
                        }
                    } else {
                        failed(
                            body["detail"]["msg"]
                                .as_str()
                                .unwrap_or("Não foi possível confirmar o envio para a sessão."),
                            uncertain,
                            Some(name.clone()),
                        )
                    };
                    Outcome { conversation: reached, ..outcome }
                }
                (Target::Session { .. }, _) => {
                    failed("A identidade da sessão não foi vinculada.", false, None)
                }
                (Target::New { launch, worktree, base, .. }, _) => {
                    let mut request = match validate_launch(launch) {
                        Ok(request) => request,
                        Err(error) => return failed(&error.message, false, None),
                    };
                    // O `-2`… do nome em uso e a branch com o nome decidido saem da resolução da abertura.
                    request.name = None;
                    request.name_base = Some(attempt.session_name.clone());
                    request.scheduled_task = Some(attempt.task.id.clone());
                    // Tarefa gravada antes de o agente ser decidido na criação.
                    if let Ok(None) = hangar_session_open_policy::decided_provider(&request) {
                        match default_provider(&state, attempt.task.guest.is_some()).await {
                            Ok(provider) => request.provider = Some(provider.name().to_owned()),
                            Err(error) => return failed(&error.message, false, None),
                        }
                    }
                    let dispatched_prompt = watch::wrap_prompt(&attempt.task.input.prompt, visibility);
                    let card = record_card(&attempt.card, &dispatched_prompt).await;
                    request.initial_prompt = Some(dispatched_prompt);
                    request.remember_provider = false;
                    request.take_reserved_name = false;
                    if *worktree {
                        request.branch = None;
                        request.new_branch = true;
                        request.branch_from_name = true;
                        request.base = base.clone();
                    }
                    let host = crate::session_open::server::ServerHost::new(state.clone()).await;
                    // A do convidado abre pelas regras dele e fica registrada nele, como no `POST /api/sessions`.
                    let caller = guest.as_ref().map_or(OpenCaller::Owner, |g| OpenCaller::Guest { root: g.root.clone(), asks_approval: g.asks_approval });
                    let decided = async {
                        let decision = crate::session_open::server::decide(&state, &host, request, caller, None, guest.as_ref().map(|g| g.id.as_str())).await;
                        match (decision, &guest) {
                            (crate::session_open::server::Decision::Opened(opened), Some(guest)) => {
                                let owner = crate::session_open::server::LoginGuest {
                                    id: guest.id.clone(),
                                    name: guest.name.clone(),
                                    root: guest.root.clone(),
                                    asks_approval: guest.asks_approval,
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
                    let started_at = crate::state::monitor::wall_now();
                    let opened_decision = if visibility.is_hidden() {
                        message
                            .scope(crate::session_open::open::SCHEDULED_OPEN.scope(
                                (),
                                crate::session_open::open::START_HIDDEN.scope((), decided),
                            ))
                            .await
                    } else {
                        message
                            .scope(crate::session_open::open::SCHEDULED_OPEN.scope((), decided))
                            .await
                    };
                    match opened_decision {
                        crate::session_open::server::Decision::Opened(opened) => {
                            state.scheduled_tasks.remember_opened(&opened.key, &attempt.task.id);
                            let outcome = opened_outcome(&opened.body, &opened.key, &attempt.session_name);
                            let name = outcome.session.as_deref().unwrap_or_default();
                            note_opening_warnings(&state, name, &opened.body);
                            if visibility.is_hidden() {
                                let run = watch::TrackedRun::new(&attempt, visibility, name, &opened.key, started_at);
                                if state.scheduled_tasks.tracker.register(&list_home, run).await {
                                    let _ = watch::reveal_session(&state, name, Some(opened.key.clone()), None, false, "interactive_request").await;
                                }
                            }
                            bind_card(&state, card, name, &opened.key).await;
                            outcome
                        }
                        crate::session_open::server::Decision::Refused(error) => {
                            let outcome = refused(&error);
                            if outcome.status == Status::Failed { forget_card(card).await; }
                            outcome
                        }
                        crate::session_open::server::Decision::NotOurs => {
                            forget_card(card).await;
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
/// Quem pede pela sessão (tool ou `hangar-send`), e não pela tela do app.
struct AskedBy {
    /// `None`: a voz ou o Assistente, que não têm conversa de onde herdar o agente.
    session: Option<String>,
    /// O dono já disse sim ao agente cobrado por chave de API.
    confirmed: bool,
}
/// Tira do corpo os campos que valem só para o pedido e não ficam na tarefa.
fn asked_by(body: &mut Value) -> Result<Option<AskedBy>, Error> {
    let Some(body) = body.as_object_mut() else { return Ok(None) };
    let confirmed = match body.remove("confirm_paid") {
        None => false,
        Some(Value::Bool(confirmed)) => confirmed,
        Some(_) => return Err(Error::invalid("confirm_paid deve ser true ou false.")),
    };
    match body.remove("creator") {
        None => Ok(None),
        Some(Value::String(session)) => Ok(Some(AskedBy { session: Some(session), confirmed })),
        Some(Value::Null) => Ok(Some(AskedBy { session: None, confirmed })),
        Some(_) => Err(Error::invalid("creator deve ser o nome da sessão.")),
    }
}
/// O agente de quem não disse qual. O cobrado por chave nunca é escolhido sozinho.
async fn default_provider(state: &AppState, guest: bool) -> Result<AgentProvider, Error> {
    use crate::engines::providers::{codex_login, read};
    let mut task = read(&state.accounts)
        .await
        .map_err(|error| Error { status: error.status, code: "scheduled_providers_unavailable", message: error.msg })?
        .task;
    // O convidado só abre o Codex na conta padrão; as outras são do dono.
    if guest && task == Some(AgentProvider::Codex) {
        let accounts = state.accounts.visible_codex_accounts().map_err(|_| Error::unavailable())?;
        let login = match accounts.iter().find(|account| account.is_default) {
            Some(account) => Some(codex_login(&state.accounts.read_codex_auth_fast(account).await)),
            None => None,
        };
        task = task.filter(|_| login == Some(hangar_session_open_policy::Login::Subscription));
    }
    task.ok_or_else(|| Error {
            status: 409,
            code: "scheduled_agent_required",
            message: "A tarefa não diz o agente, e nesta máquina só há os que podem cobrar por chave de API ou estão desconectados. Escolha o agente da tarefa.".into(),
        })
}
/// A sessão de quem pede, ao alcance do convidado; lista que não se leu é erro, e não ausência.
async fn session_row(state: &AppState, name: &str, guest: Option<&Guest>) -> Result<Option<SessionRow>, Error> {
    if let Some(guest) = guest
        && !guest_reaches(state, guest, name).await?
    {
        return Ok(None);
    }
    state.list.find_row(name).await.map_err(|error| Error {
        status: 503,
        code: error.code,
        message: "A lista de sessões não respondeu. Tente de novo em instantes.".into(),
    })
}
/// Agente que pode cobrar por chave de API. O Hangar não sabe se a chave é de um plano: na dúvida, pergunta.
/// `account`: pasta ou nome da conta; sem ela, ou sem achá-la, valem todas as que a abertura pode escolher.
async fn charged_by_key(state: &AppState, provider: AgentProvider, engine: Option<&str>, account: Option<&str>) -> Result<bool, Error> {
    use crate::engines::providers::{codex_login, read_claude_login};
    let accounts = match provider {
        AgentProvider::OpenCode | AgentProvider::Pi | AgentProvider::Omp => return Ok(true),
        AgentProvider::Kimi | AgentProvider::Antigravity => return Ok(false),
        AgentProvider::Claude if engine.is_some() => return Ok(true),
        AgentProvider::Claude => state.accounts.claude_accounts().map(|rows| rows.into_iter().map(|(_, account)| account).collect::<Vec<_>>()),
        AgentProvider::Codex => state.accounts.visible_codex_accounts(),
    };
    let mut accounts = accounts.map_err(|_| Error::unavailable())?;
    accounts.sort_by_key(|account| !account.is_default);
    if let Some(chosen) = account {
        let home = std::fs::canonicalize(chosen).ok();
        let is_chosen = |id: &str, path: &std::path::Path| id == chosen || (home.is_some() && std::fs::canonicalize(path).ok() == home);
        if accounts.iter().any(|account| is_chosen(&account.id, &account.home)) {
            accounts.retain(|account| is_chosen(&account.id, &account.home));
        }
    }
    let logins = futures_util::future::join_all(accounts.iter().map(|account| async move {
        match provider {
            AgentProvider::Claude => read_claude_login(&state.accounts, account).await.1,
            _ => codex_login(&state.accounts.read_codex_auth_fast(account).await),
        }
    }))
    .await;
    Ok(hangar_session_open_policy::charged_by_key(&logins))
}
/// Decide o agente na gravação: o pedido, senão o da sessão que pede, senão o padrão.
async fn settle_agent(state: &AppState, target: &mut Target, asked: Option<&AskedBy>, guest: Option<&Guest>) -> Result<(), Error> {
    let Target::New { launch, .. } = target else { return Ok(()) };
    let request = validate_launch(launch)?;
    let provider = match hangar_session_open_policy::decided_provider(&request).map_err(|error| Error::invalid(error.msg))? {
        Some(provider) => provider,
        // O modelo é de um agente só: herdado por outro, a tarefa falharia apenas na hora de rodar.
        None if asked.is_some() && (request.model.is_some() || request.effort.is_some()) => {
            return Err(Error {
                status: 400,
                code: "scheduled_model_without_agent",
                message: "Informe em `target.launch.provider` o agente do modelo ou do esforço pedido.".into(),
            });
        }
        None => match asked.and_then(|asked| asked.session.as_deref()) {
            Some(name) => {
                let row = session_row(state, name, guest).await?.ok_or_else(unknown_caller)?;
                // Sem o motor, a conversa do Claude que roda por ele agendaria noutra conta sem avisar.
                if let Some(engine) = row.engine.filter(|engine| !engine.is_empty()) {
                    launch["engine"] = json!(engine);
                    if let Some(account) = row.engine_account.filter(|account| !account.is_empty()) {
                        launch["engine_account"] = json!(account);
                    }
                }
                AgentProvider::parse(&row.provider).ok_or_else(unknown_caller)?
            }
            None => default_provider(state, guest.is_some()).await?,
        },
    };
    launch["provider"] = json!(provider.name());
    Ok(())
}
/// Pedido de sessão que faz rodar um agente cobrado por chave só passa com o sim do dono.
async fn confirm_agent(state: &AppState, target: &Target, asked: Option<&AskedBy>, guest: Option<&Guest>) -> Result<(), Error> {
    if asked.is_none_or(|asked| asked.confirmed) {
        return Ok(());
    }
    let (provider, engine, account) = match target {
        Target::New { launch, .. } => {
            let request = validate_launch(launch)?;
            // Tarefa antiga sem agente roda no padrão, que nunca é o cobrado por chave.
            let Ok(Some(provider)) = hangar_session_open_policy::decided_provider(&request) else { return Ok(()) };
            let account = if provider == AgentProvider::Codex { request.codex_account } else { request.config_dir };
            (provider, request.engine, account)
        }
        Target::Session { name, session_key, .. } => {
            let Some(row) = session_row(state, name, guest).await? else {
                // A execução segue a chave até a sessão renomeada ou encerrada; o convidado só alcança a do nome.
                return match session_key.as_deref().filter(|_| guest.is_none()) {
                    Some(key) => confirm_recorded(state, key).await,
                    None => Ok(()),
                };
            };
            let Some(provider) = AgentProvider::parse(&row.provider) else { return Ok(()) };
            // `claude:<pasta>` ou `codex:<pasta>`.
            let account = row.conta.and_then(|account| account.split_once(':').map(|(_, home)| home.to_owned()));
            (provider, row.engine, account)
        }
    };
    let engine = engine.filter(|engine| !engine.is_empty());
    if charged_by_key(state, provider, engine.as_deref(), account.as_deref()).await? {
        return Err(unconfirmed_paid_agent(provider, engine.as_deref()));
    }
    Ok(())
}
/// `confirm_agent` pelo registro da sessão; sem registro, a execução não tem o que seguir.
async fn confirm_recorded(state: &AppState, key: &str) -> Result<(), Error> {
    let (home, key) = (state.accounts.env.home.clone(), key.to_owned());
    let recorded = tokio::task::spawn_blocking(move || crate::session_open::record::read(&home, &key))
        .await
        .map_err(|_| Error::unavailable())?
        .map_err(|_| Error::unavailable())?;
    let Some(spec) = recorded else { return Ok(()) };
    let (engine, account) = match &spec.account {
        Account::Engine { name, .. } => (Some(name.as_str()), None),
        Account::Claude { config_dir } => (None, Some(config_dir.as_str())),
        Account::Codex { account_id } => (None, Some(account_id.as_str())),
        _ => (None, None),
    };
    if charged_by_key(state, spec.provider, engine, account).await? {
        return Err(unconfirmed_paid_agent(spec.provider, engine));
    }
    Ok(())
}
fn unknown_caller() -> Error {
    Error {
        status: 409,
        code: "scheduled_caller_unknown",
        message: "Não achei a sessão que pede para herdar o agente dela. Informe `target.launch.provider`.".into(),
    }
}
fn unconfirmed_paid_agent(provider: AgentProvider, engine: Option<&str>) -> Error {
    let agent = match engine {
        Some(engine) => format!("{} com o motor {engine}", provider.name()),
        None => provider.name().to_owned(),
    };
    Error {
        status: 409,
        code: "scheduled_paid_agent_unconfirmed",
        message: format!(
            "Nada foi gravado: a tarefa rodaria no {agent}, que pode cobrar por chave de API a cada execução. \
             Pergunte ao dono, dizendo o agente, o modelo e a frequência; com o sim dele, repita com `confirm_paid: true` em `task`. \
             Para outro agente, informe `target.launch.provider`."
        ),
    }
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
        conversation: None,
    }
}
/// A abertura que deu certo já pôs o pedido na conversa: quando ele não entra, ela é recusada. Os `avisos` falam de
/// outra coisa (conta trocada pela cota, padrão salvo ilegível) e não deixam a execução em dúvida.
fn opened_outcome(body: &Value, key: &str, base: &str) -> Outcome {
    let name = body["name"].as_str().unwrap_or(base).to_owned();
    // O registro da vida já tem a conversa.
    let conversation = Target::Session { name: name.clone(), session_key: Some(key.to_owned()), conversation: None };
    Outcome { status: Status::Sent, error: None, session: Some(name), disable: false, conversation: Some(conversation) }
}
/// Se o pedido pode ter entrado sem confirmação. 4xx e os 5xx destes códigos vêm antes da escrita e podem ser repetidos.
fn delivery_uncertain(status: StatusCode, body: &Value) -> bool {
    let before_write = matches!(
        body["detail"]["code"].as_str(),
        Some("scheduled_runtime_unavailable" | "runtime_unhealthy" | "locate_timeout")
    );
    body["uncertain"] == true || (status.is_server_error() && !before_write)
}
/// A conversa do assunto ainda está no aviso anterior. Esperar a vez não é erro da tarefa: o motivo fica no log e no diário.
fn waits_for_the_conversation(state: &AppState, name: &str) -> Outcome {
    tracing::info!(code = "scheduled_thread_busy", session = %name, "a conversa ainda está no aviso anterior; este volta à fila");
    state.diag.report("rust.scheduled_tasks", name, "scheduled_thread_busy", "a conversa ainda está no aviso anterior; este volta à fila");
    Outcome { status: Status::Skipped, error: None, session: Some(name.to_owned()), disable: false, conversation: None }
}
/// Os `avisos` da abertura: ninguém está na tela para lê-los.
fn note_opening_warnings(state: &AppState, name: &str, body: &Value) {
    let scrubber = crate::diag_report::Scrubber::new(None, None);
    for warning in body["avisos"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        tracing::warn!(code = "scheduled_opening_warning", session = %name, warning = %scrubber.scrub(warning), "a conversa da tarefa agendada abriu com aviso");
        state.diag.report("rust.scheduled_tasks", name, "scheduled_opening_warning", "a conversa da tarefa agendada abriu com aviso; o texto está no log");
    }
}
/// O registro que vale para a conversa do vínculo: cada reabertura grava outro, com a chave, a conta e o modelo de
/// então. Só leitura em qualquer um deles vale para a conversa, e por isso o ilegível é erro.
fn thread_record(home: &std::path::Path, key: &str, conversation: Option<&str>) -> std::io::Result<Option<SessionSpec>> {
    use crate::session_open::record;
    let linked = match record::read(home, key) {
        // Chave que nunca teve registro.
        Err(error) if error.kind() == std::io::ErrorKind::InvalidInput => None,
        other => other?,
    };
    let mut records = match conversation.or_else(|| linked.as_ref()?.conversation.as_deref()) {
        Some(conversation) => record::of_conversation(home, conversation)?,
        None => Vec::new(),
    };
    if records.is_empty() {
        return Ok(linked);
    }
    // O do vínculo pode ter nascido sem a conversa (Codex, Kimi e Antigravity).
    let read_only = linked.iter().chain(&records).any(|spec| spec.read_only);
    Ok(Some(SessionSpec { read_only, ..records.swap_remove(0) }))
}
/// Se a falha mostra a conversa oculta. Com vínculo, a nova tentativa a encontra como está; sem outra pela frente,
/// ninguém mais a mostraria.
fn shows_on_failure(linked: bool, retries_left: bool, uncertain: bool, hid_by_us: bool) -> bool {
    uncertain || if linked { !retries_left } else { hid_by_us }
}
/// Mostra a sessão que atende `name`; com `key`, só se for ela: a conversa que já fechou guarda a marca para o próximo aviso.
async fn reveal_if_open(state: &Arc<AppState>, name: &str, key: Option<&str>, cause: &'static str) {
    let (home, lookup) = (watch::list_home(state), name.to_owned());
    // A lista pode ainda não enxergar a que acabou de abrir.
    let recorded = blocking(move || crate::session_open::record::live(&home, &lookup)).await.ok().flatten().map(|spec| spec.key);
    let open = match recorded {
        Some(key) => Some(key),
        None => {
            let life = state.list.find_row(name).await.ok().flatten().and_then(|row| row.lifecycle_id);
            crate::dictation::rename_suggestion::key_of(state, name, life.as_deref()).await
        }
    };
    if key.is_none_or(|key| open.as_deref() == Some(key)) {
        let _ = watch::reveal_session(state, name, open, None, false, cause).await;
    }
}
/// A sessão vai fechar, e depois disso só ela dizia qual era a conversa de quem nasceu sem ela no registro (Codex, Kimi
/// e Antigravity): o próximo aviso do mesmo assunto volta por aqui.
pub(crate) async fn keep_conversation(state: &AppState, name: &str) {
    let Ok(Some(row)) = state.list.find_row(name).await else { return };
    let Some(key) = crate::dictation::rename_suggestion::key_of(state, name, row.lifecycle_id.as_deref()).await else { return };
    let home = state.accounts.env.home.clone();
    if !state.scheduled_tasks.opened_index(&home).await.contains_key(&key) {
        return;
    }
    // O arquivo da conversa provisória do Antigravity no primeiro uso não existe.
    let Some(conversation) = row.jsonl.as_deref().filter(|path| std::path::Path::new(path).is_file()).map(crate::locate::session_key) else { return };
    if let Err(error) = blocking(move || crate::session_open::record::write_task_conversation(&home, &key, &conversation)).await {
        tracing::warn!(code = "scheduled_conversation_unrecorded", session = %name, %error, "a conversa da tarefa agendada não ficou no registro; o próximo aviso do assunto abrirá outra");
    }
}
/// Revela; se o disco não gravar, a execução fica acompanhada com a revelação pendente para o vigia repetir.
#[allow(clippy::too_many_arguments)]
async fn reveal_or_track(
    state: &Arc<AppState>,
    home: &std::path::Path,
    attempt: &hangar_scheduled_tasks::Attempt,
    name: &str,
    key: &str,
    started_at: f64,
    reason: Option<String>,
    send_push: bool,
    cause: &'static str,
) {
    if watch::reveal_session(state, name, Some(key.to_owned()), reason, send_push, cause).await.is_ok() {
        return;
    }
    let run = watch::TrackedRun {
        auto_close_on_silent: false,
        reveal_pending: true,
        // O `reveal_session` que falhou já mandou o push pedido (sem execução acompanhada, o aviso não é deduplicado):
        // a nova tentativa só revela.
        reveal_push: Some(false),
        ..watch::TrackedRun::new(attempt, attempt.task.input.visibility, name, key, started_at)
    };
    state.scheduled_tasks.tracker.register(home, run).await;
}
/// A abertura recusada; o terminal que talvez tenha ficado de pé leva o nome, para a pessoa conferir.
fn refused(error: &crate::session_open::OpenError) -> Outcome {
    // A marca falhou antes de existir sidecar ou pane: nada foi lançado, então pode repetir.
    if error.code == Some("scheduled_hidden_mark_failed") {
        return failed(&error.msg, false, None);
    }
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
fn busy_session() -> Error {
    Error {
        status: 409,
        code: "scheduled_session_busy",
        message: "A sessão de destino está ocupada com outra troca. Tente de novo em instantes.".into(),
    }
}

/// A chave da vida que atende `name` agora; `None` = não há sessão com esse nome.
async fn live_key(state: &AppState, name: &str) -> Result<Option<String>, Error> {
    let Some(runtime) = state.state.runtime.get() else {
        let (home, lookup) = (state.accounts.env.home.clone(), name.to_owned());
        let recorded = tokio::task::spawn_blocking(move || crate::session_open::record::live(&home, &lookup))
            .await
            .map_err(|_| Error::unavailable())?
            .map_err(|_| Error::unavailable())?;
        // Sessão gravada com o servidor ainda abrindo as sessões: indisponível, não inexistente.
        return if recorded.is_some() { Err(Error::unavailable()) } else { Ok(None) };
    };
    let route = if let Some(mark) = runtime.asleep(name).await {
        crate::session_write::Write::Asleep(mark.key)
    } else {
        crate::session_write::route_write(runtime, name, crate::session_write::WriteRoute::Input, state.write_gate_wait).await
    };
    match route {
        crate::session_write::Write::Rust(_pass, target) => Ok(Some(target.key)),
        crate::session_write::Write::Asleep(key) | crate::session_write::Write::Opening(key) => Ok(Some(key)),
        crate::session_write::Write::Busy => Err(busy_session()),
        crate::session_write::Write::Failed(_) => Err(Error::unavailable()),
        // Nome ainda no multiplexador sem entrada no Rust: retomar pelo Arquivo brigaria pelo nome.
        crate::session_write::Write::Unowned => {
            let home = state.accounts.env.home.clone();
            let local = crate::mcp::identity::Local { home: &home, mux: &state.list.env().mux };
            if crate::mcp::identity::exists(&local, name).await { Err(Error::unavailable()) } else { Ok(None) }
        }
    }
}

/// A conversa que a sessão mostra agora; `None` quando não se acha (adormecida, abrindo).
async fn current_conversation(state: &AppState, name: &str) -> Result<Option<String>, Error> {
    match tokio::time::timeout(crate::locate::LOCATE_TIMEOUT, state.side.info(name))
        .await
        .unwrap_or(Err(crate::locate::InfoFailed("locate_timeout")))
    {
        Ok(info) => Ok(info.map(|info| info.session_key).filter(|id| !id.is_empty())),
        Err(_) => Err(Error::unavailable()),
    }
}

/// Onde o pedido vai agora: a sessão com o nome gravado enquanto houver uma (outra conversa depois do
/// `/clear` ou outra vida com o mesmo nome inclusive); sem ela, a da chave gravada que foi renomeada; sem
/// nenhuma, a conversa gravada volta pelo Arquivo com o nome gravado. O convidado só alcança a do nome.
pub async fn follow(state: &Arc<AppState>, guest: bool, name: &str, key: &str, conversation: Option<&str>) -> Result<(String, String), Outcome> {
    follow_with_resume_flag(state, guest, name, key, conversation, None)
        .await
        .map(|(name, key, _)| (name, key))
        .map_err(|lost| lost.outcome)
}

struct NotFollowed {
    outcome: Outcome,
    /// Não existe mais nem volta pelo Arquivo; falso é falha que uma nova tentativa pode vencer.
    gone: bool,
    /// A sessão que a retomada abriu, ou pode ter deixado aberta, sem receber o pedido.
    opened: Option<String>,
}
impl From<Outcome> for NotFollowed {
    fn from(outcome: Outcome) -> Self {
        Self { outcome, gone: false, opened: None }
    }
}
fn gone() -> NotFollowed {
    NotFollowed { outcome: failed(&missing_session().message, false, None), gone: true, opened: None }
}
/// A retomada que nenhuma nova tentativa consegue: a conversa, a pasta ou a conta dela sumiu ou é outra.
fn beyond_resume(error: &crate::session_open::OpenError) -> bool {
    matches!(
        error.code,
        Some(
            "erro_transcript_nao_encontrado"
                | "erro_cwd_inexistente"
                | "erro_cwd_ausente"
                | "erro_config_dir_invalido"
                | "erro_cliproxy_conta"
                | "erro_conversa_ja_na_conta"
                // A de só leitura volta com terminal, que não abre a conta adicional onde ela está.
                | "erro_conta_antigravity_adicional"
                | "session_transfer_resume_unsupported"
        )
    )
}

/// A superfície em que a conversa do vínculo volta: só leitura só existe com terminal.
fn return_surface(spec: &SessionSpec) -> Surface {
    if spec.read_only { Surface::Terminal } else { spec.surface }
}

/// As escolhas com que a conversa nasceu: sem elas, a de só leitura voltaria podendo escrever.
fn birth_options(spec: &SessionSpec, task: &str) -> SessionOpenRequest {
    let mode = match (spec.provider, return_surface(spec)) {
        // O Codex com terminal recusa modo na abertura.
        (AgentProvider::Codex, Surface::Terminal) => None,
        // O `agy` com terminal recusa o que pergunta antes de agir; sem modo, abriria num que age sozinho.
        (AgentProvider::Antigravity, Surface::Terminal) if spec.permission_mode == Some(PermissionMode::Manual) => Some(PermissionMode::Plan),
        _ => spec.permission_mode,
    };
    SessionOpenRequest {
        effort: spec.effort.clone(),
        service_tier: spec.service_tier,
        permission_mode: mode.map(|mode| mode.name().to_owned()),
        subagent_model: spec.subagent_model.clone(),
        code_mode: Some(spec.code_mode),
        claude_customizations: spec.customizations.clone(),
        jev: Some(spec.jev),
        omp_profile: match &spec.account {
            Account::Omp { profile, .. } => Some(profile.clone()),
            _ => None,
        },
        read_only: spec.read_only,
        scheduled_task: Some(task.to_owned()),
        ..Default::default()
    }
}

/// `thread`: a tarefa dona do vínculo e o registro da conversa (`thread_record`); com ela só vale a própria conversa. O
/// nome de quem fechou pode já ser de outra.
async fn follow_with_resume_flag(
    state: &Arc<AppState>,
    guest: bool,
    name: &str,
    key: &str,
    conversation: Option<&str>,
    thread: Option<(&str, Option<SessionSpec>)>,
) -> Result<(String, String, bool), NotFollowed> {
    let exact = thread.is_some();
    let not_sent = |error: Error| failed(&error.message, false, Some(name.to_owned()));
    if let Some(found) = live_key(state, name).await.map_err(not_sent)?
        && (!exact || found == key || (conversation.is_some() && current_conversation(state, name).await.map_err(not_sent)?.as_deref() == conversation))
    {
        return Ok((name.to_owned(), found, false));
    }
    if guest {
        return Err(gone());
    }
    let (task, recorded) = match thread {
        Some((task, record)) => (Some(task), record),
        None => {
            let (home, lookup) = (state.accounts.env.home.clone(), key.to_owned());
            // Registro ilegível ou ausente: sem renomeação conhecida, nem agente e conta para retomar.
            (None, blocking(move || crate::session_open::record::read(&home, &lookup)).await.ok().flatten())
        }
    };
    if let Some(spec) = &recorded
        && (exact || spec.name != name)
        && live_key(state, &spec.name).await.map_err(not_sent)?.as_deref() == Some(spec.key.as_str())
    {
        return Ok((spec.name.clone(), spec.key.clone(), false));
    }
    let Some(spec) = recorded else {
        return Err(gone());
    };
    let Some(conversation) = conversation.map(str::to_owned).or_else(|| spec.conversation.clone()) else {
        return Err(gone());
    };
    // Motor e modelo do spec: sem eles a retomada abriria no padrão do servidor.
    let (engine, engine_account) = match &spec.account {
        Account::Engine { name, account, .. } => (Some(name.clone()), account.clone()),
        _ => (None, None),
    };
    let surface = if exact { return_surface(&spec) } else { spec.surface };
    let body = crate::session_open::archive::ArchiveBody {
        model: spec.model.clone(),
        engine,
        engine_account,
        provider: spec.provider.name().to_owned(),
        name: Some(name.to_owned()),
        config_dir: spec.account.config_dir().map(str::to_owned),
        headless: Some(surface == Surface::Headless),
        options: task.map(|task| Box::new(birth_options(&spec, task))),
        ..Default::default()
    };
    let resumed = match crate::session_open::server::resume_archived(state, "-", &conversation, body).await {
        Ok(resumed) => resumed,
        // Reaberta pelo dono com outro nome.
        Err(error) if exact && error.code == Some("erro_conversa_viva") => {
            let live = error.params["sessao"].as_str().unwrap_or(name);
            return match live_key(state, live).await.map_err(not_sent)? {
                Some(found) => Ok((live.to_owned(), found, false)),
                None => Err(refused(&error).into()),
            };
        }
        Err(error) => {
            let outcome = refused(&error);
            return Err(NotFollowed { gone: beyond_resume(&error), opened: outcome.session.clone(), outcome });
        }
    };
    // Com o nome gravado em uso por outra, a conversa volta com `-2`.
    let name = resumed["name"].as_str().unwrap_or(name);
    note_opening_warnings(state, name, &resumed);
    // Retomada que ainda não atende fica para a nova tentativa: nada foi enviado.
    let outcome = match live_key(state, name).await {
        Ok(Some(found)) => return Ok((name.to_owned(), found, true)),
        Ok(None) => failed("A conversa foi retomada, mas a sessão ainda não recebe o pedido.", false, Some(name.to_owned())),
        Err(error) => failed(&error.message, false, Some(name.to_owned())),
    };
    Err(NotFollowed { outcome, gone: false, opened: Some(name.to_owned()) })
}

/// O vínculo seguido passa a ser o gravado; falha aqui só deixa o antigo, que a próxima execução segue de novo.
/// Sem conversa achada (adormecida, abrindo), fica a gravada, se a vida for a mesma.
fn session_target(name: String, key: String, recorded_key: Option<&str>, recorded: Option<String>, current: Option<String>) -> Target {
    let kept = recorded.filter(|_| recorded_key == Some(key.as_str()));
    Target::Session { name, session_key: Some(key), conversation: current.or(kept) }
}

async fn rebind(state: &Arc<AppState>, id: &str, from: Target, to: Target) {
    let saved = match state.scheduled_tasks.engine(state).await {
        Ok(engine) => engine.rebind(id, from, to).await.map(|_| ()),
        Err(error) => Err(error),
    };
    if let Err(error) = saved {
        tracing::warn!(code = error.code, "vínculo seguido da tarefa agendada não gravado");
    }
}

const OPENED_MARK: &[u8] = b"\"scheduled_task\"";

/// Pasta ausente: nenhuma. Registro que não se lê fica de fora: a descrição e a reabertura já avisam dele.
fn scan_opened(dir: &std::path::Path) -> std::io::Result<HashMap<String, String>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(HashMap::new()),
        Err(error) => return Err(error),
    };
    let mut found = HashMap::new();
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_none_or(|x| x != "json") { continue; }
        let Ok(bytes) = crate::runtime::queue::read_replaced(&path) else { continue };
        if !bytes.windows(OPENED_MARK.len()).any(|w| w == OPENED_MARK) { continue; }
        let Ok(spec) = serde_json::from_slice::<Value>(&bytes) else { continue };
        if let (Some(key), Some(task)) = (spec["key"].as_str(), spec["scheduled_task"].as_str()) {
            found.insert(key.to_owned(), task.to_owned());
        }
    }
    Ok(found)
}

/// A marca de agendamento de cada linha do dono: a conversa que a tarefa abriu (pelo spec) e a sessão em
/// que ela manda (pelo nome). Lê a lista que o motor publicou, nunca o SQLite.
pub(crate) async fn fill_rows(service: &Service, home: &std::path::Path, mux: &Mux, rows: &mut [SessionRow]) {
    bind_cards(mux, rows).await;
    for row in rows.iter_mut() { row.scheduled = None; }
    let Some(tasks) = service.published().filter(|tasks| !tasks.is_empty()) else { return };
    let opened = if tasks.iter().any(|task| matches!(task.input.target, Target::New { .. })) {
        service.opened_index(home).await
    } else {
        Arc::default()
    };
    for row in rows.iter_mut() {
        let key = if opened.is_empty() { None } else { crate::session_description::index::row_key(mux, row).await };
        row.scheduled = mark(&tasks, &row.name, key.as_deref(), &opened);
    }
}

/// A tarefa que manda na sessão `name` ou que abriu a de chave `key`; com várias, a de próxima execução mais cedo.
fn mark(tasks: &[Task], name: &str, key: Option<&str>, opened: &HashMap<String, String>) -> Option<ScheduledMark> {
    let opener = key.and_then(|key| opened.get(key));
    tasks
        .iter()
        .filter(|task| match &task.input.target {
            Target::Session { name: target, .. } => target == name,
            Target::New { .. } => opener == Some(&task.id),
        })
        .map(|task| ScheduledMark {
            task: task.id.clone(),
            name: task.input.name.clone(),
            next_run_at: task.next_run_at.clone().filter(|_| task.input.enabled),
        })
        // Os instantes saem todos em UTC (`to_rfc3339`): o texto ordena como o tempo.
        .min_by(|a, b| (a.next_run_at.is_none(), &a.next_run_at).cmp(&(b.next_run_at.is_none(), &b.next_run_at)))
}
fn error(error: Error) -> Response {
    hangar_core::http::json_response(
        StatusCode::from_u16(error.status).unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
        json!({"detail":{"code":error.code,"msg":error.message}}),
    )
}
/// `agent`: quem lê é uma conversa, e o valor de condição sobre credencial ficaria nela.
fn task_value(mut task: Task, agent: bool) -> Value {
    if agent {
        task.input.schedule.hide_secrets();
    }
    let guest = task.guest.clone();
    let mut value = serde_json::to_value(task).unwrap_or(Value::Null);
    if let Some(object) = value.as_object_mut() {
        object.remove("attempt");
        object.remove("retries");
        if let Some(guest) = guest {
            object.insert("guest".into(), json!(guest));
        }
    }
    // Tarefa antiga que só tem a opção exclusiva de um agente: as telas recebem o agente dito.
    if let Some(launch) = value.pointer_mut("/target/launch").filter(|launch| launch["provider"].is_null())
        && let Some(provider) = validate_launch(launch).ok().and_then(|request| hangar_session_open_policy::decided_provider(&request).ok().flatten())
    {
        launch["provider"] = json!(provider.name());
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
        .route(
            "/api/scheduled-tasks/{id}/webhook/rotate",
            axum::routing::post(webhook_rotate).options(webhook_rotate),
        )
        .route(
            "/api/scheduled-tasks/{id}/webhook/github",
            axum::routing::post(webhook_github).options(webhook_github),
        )
        .route(
            "/api/scheduled-tasks/{id}/webhook/panel",
            axum::routing::post(webhook_panel).options(webhook_panel),
        )
        .route(
            "/api/scheduled-tasks/{id}/webhook/deliveries",
            axum::routing::get(webhook_deliveries).options(webhook_deliveries),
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
async fn webhook_rotate(State(state): State<Arc<AppState>>, Path(id): Path<String>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    serve(state, peer, Some(id), Some("webhook/rotate"), req).await
}
async fn webhook_github(State(state): State<Arc<AppState>>, Path(id): Path<String>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    serve(state, peer, Some(id), Some("webhook/github"), req).await
}
async fn webhook_panel(State(state): State<Arc<AppState>>, Path(id): Path<String>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    serve(state, peer, Some(id), Some("webhook/panel"), req).await
}
async fn webhook_deliveries(State(state): State<Arc<AppState>>, Path(id): Path<String>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    serve(state, peer, Some(id), Some("webhook/deliveries"), req).await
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
    let reads_webhooks = req.uri().query().is_some_and(|query| form_urlencoded::parse(query.as_bytes()).any(|(key, value)| key == "webhooks" && value == "1"));
    let session = hangar_core::agent_headers::header(req.headers(), "x-hangar-session").map(|name| String::from_utf8_lossy(name).into_owned());
    if matches!(method, Method::GET | Method::HEAD) && id.is_none() {
        // O dono vê todas; o convidado, só as dele.
        let (mut tasks, mut unreadable) = engine.list_all().await?;
        tasks.retain(|task| guest_id.is_none() || task.guest.as_deref() == guest_id);
        unreadable.retain(|row| guest_id.is_none() || row.guest.as_deref() == guest_id);
        let mut endpoints = Vec::new();
        if tasks.iter().any(|task| task.input.schedule.webhook().is_some()) {
            if reads_webhooks {
                endpoints = engine.endpoints().await?;
            } else {
                // O app anterior ao webhook quebra, ou mostra outro horário, com um gatilho que não conhece.
                let (hidden, known): (Vec<Task>, Vec<Task>) = tasks.into_iter().partition(|task| task.input.schedule.webhook().is_some());
                tasks = known;
                unreadable.extend(hidden.into_iter().map(|task| Unreadable {
                    id: task.id,
                    reason: "Esta tarefa roda por webhook. Atualize o app para vê-la e editá-la.".into(),
                    name: Some(task.input.name),
                    guest: None,
                }));
            }
        }
        let tasks: Vec<Value> = tasks
            .into_iter()
            .map(|task| {
                let endpoint = endpoints.iter().find(|row| row.task_id == task.id).map(webhook::row_value);
                let mut value = task_value(task, session.is_some());
                if let Some(endpoint) = endpoint {
                    value["webhook"] = endpoint;
                }
                value
            })
            .collect();
        let mut body = json!({"tasks":tasks,"unreadable":unreadable,"server_time":engine.now().to_rfc3339(),"timezone":engine.timezone.name()});
        if guest_id.is_none() {
            body["webhook"] = webhook::capability(&state, state.scheduled_tasks.dispatch.get()).await;
        }
        // Só depois de o despachante nascer.
        if let Some(dispatch) = state.scheduled_tasks.dispatch.get() {
            body["automatic"] = json!(dispatch.automatic());
        }
        return Ok((StatusCode::OK, body));
    }
    // Tarefa de outro dono é, para o convidado, tarefa que não existe.
    if let (Some(guest_id), Some(id)) = (guest_id, id.as_deref())
        && engine.owner(id).await?.as_deref() != Some(guest_id)
    {
        return Err(Error::missing());
    }
    if method == Method::DELETE {
        let id = id
            .as_deref()
            .ok_or_else(|| Error::invalid("Identificador ausente."))?;
        // A que esta versão não lê também pode ter endereço no serviço.
        let stored = engine.get(id).await.ok();
        let addressed = stored.as_ref().is_none_or(|task| task.input.schedule.webhook().is_some());
        match (revision, stored) {
            (Some(revision), _) => engine.delete(id, revision).await?,
            // O app antigo recebe a de webhook como ilegível e a apaga sem a revisão.
            (None, Some(task)) if addressed => engine.delete(id, task.revision).await?,
            // Sem revisão, só a linha que esta versão não lê; a legível é recusada.
            (None, _) => engine.delete_unreadable(id).await?,
        }
        if addressed {
            state.scheduled_tasks.intake.wake();
        }
        return Ok((StatusCode::OK, json!({"ok":true})));
    }
    if let Some(verb) = action.and_then(|action| action.strip_prefix("webhook/")) {
        webhook::owner_only(&state, guest.as_ref(), session.as_deref()).await?;
        let id = id.as_deref().unwrap_or_default();
        let value = match verb {
            "deliveries" => webhook::deliveries(&engine, id).await?,
            "rotate" if session.is_some() => {
                // O segredo novo sairia na conversa.
                return Err(Error {
                    status: 403,
                    code: "scheduled_webhook_app_only",
                    message: "Trocar o endereço e o segredo é pelo app do dono. Para cadastrar no GitHub, use connect-github; no painel de vídeos, connect-panel.".into(),
                });
            }
            "rotate" => {
                let (state, engine, id) = (state.clone(), engine.clone(), id.to_owned());
                webhook::to_the_end(async move { webhook::rotated(&state, &engine, &id).await }).await?
            }
            "panel" => {
                #[derive(Deserialize)]
                struct Code {
                    code: String,
                }
                let bytes = to_bytes(req.into_body(), 4096).await.map_err(|_| Error::invalid("Pedido grande demais."))?;
                let Code { code } = serde_json::from_slice(&bytes).map_err(|_| Error::invalid("Informe em `code` o código que o painel mostrou."))?;
                let (state, engine, id) = (state.clone(), engine.clone(), id.to_owned());
                webhook::to_the_end(async move { webhook::connect_panel(&state, &engine, &id, code.trim()).await }).await?
            }
            _ => {
                #[derive(Deserialize)]
                struct Repo {
                    repo: String,
                }
                let bytes = to_bytes(req.into_body(), 4096).await.map_err(|_| Error::invalid("Pedido grande demais."))?;
                let Repo { repo } = serde_json::from_slice(&bytes).map_err(|_| Error::invalid("Informe `repo` como dono/nome."))?;
                let (state, engine, id) = (state.clone(), engine.clone(), id.to_owned());
                webhook::to_the_end(async move { webhook::connect_github(&state, &engine, &id, repo.trim()).await }).await?
            }
        };
        return Ok((StatusCode::OK, value));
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
        let asked = asked_by(&mut body)?;
        let agent = asked.is_some() || session.is_some();
        let patch: Enabled = serde_json::from_value(body)
            .map_err(|_| Error::invalid("Informe enabled e revision."))?;
        if patch.enabled && asked.is_some() {
            let stored = engine.get(id.as_deref().unwrap_or_default()).await?;
            confirm_agent(&state, &stored.input.target, asked.as_ref(), guest.as_ref()).await?;
        }
        return Ok((
            StatusCode::OK,
            task_value(
                engine
                    .set_enabled(id.as_deref().unwrap_or_default(), patch.enabled, patch.revision)
                    .await?,
                agent,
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
    let asked = asked_by(&mut body)?;
    let caller = asked.as_ref().and_then(|asked| asked.session.as_deref()).or(session.as_deref());
    let (task, credentials) = if method == Method::POST {
        let mut input: TaskInput = serde_json::from_value(body).map_err(|_| {
            Error::invalid("Informe todos os campos da tarefa no formato esperado.")
        })?;
        let by_webhook = input.schedule.webhook().is_some();
        if by_webhook {
            webhook::owner_only(&state, guest.as_ref(), caller).await?;
        }
        // A repetição não depende de a sessão que pediu ainda existir.
        match engine.created_by(&input, request_id.as_deref(), guest_id).await? {
            Some(task) => (task, None),
            None => {
                settle_agent(&state, &mut input.target, asked.as_ref(), guest.as_ref()).await?;
                confirm_agent(&state, &input.target, asked.as_ref(), guest.as_ref()).await?;
                if by_webhook {
                    let (state, engine) = (state.clone(), engine.clone());
                    webhook::to_the_end(async move { webhook::create(&state, &engine, input, request_id.as_deref()).await }).await?
                } else {
                    (engine.create_as(input, request_id.as_deref(), guest_id).await?, None)
                }
            }
        }
    } else {
        // A edição pode trazer só o que muda: o agente não precisa reenviar a tarefa inteira.
        let mut patch: TaskPatch = serde_json::from_value(body)
            .map_err(|_| Error::invalid("Os campos da edição não estão no formato esperado."))?;
        if matches!(patch.schedule, Some(Schedule::Webhook(_))) {
            webhook::owner_only(&state, guest.as_ref(), caller).await?;
        }
        if let Some(target) = &mut patch.target {
            settle_agent(&state, target, asked.as_ref(), guest.as_ref()).await?;
            confirm_agent(&state, target, asked.as_ref(), guest.as_ref()).await?;
        } else if asked.is_some() && (patch.schedule.is_some() || patch.enabled == Some(true)) {
            // Rodar mais vezes ou voltar a rodar também gasta.
            let stored = engine.get(id.as_deref().unwrap_or_default()).await?;
            confirm_agent(&state, &stored.input.target, asked.as_ref(), guest.as_ref()).await?;
        }
        let (state, engine, id) = (state.clone(), engine.clone(), id.unwrap_or_default());
        webhook::to_the_end(async move { webhook::update(&state, &engine, &id, patch, revision).await }).await?
    };
    let mut value = task_value(task, asked.is_some() || session.is_some());
    // Pedido de agente não recebe o segredo: ele ficaria na conversa.
    if let Some(credentials) = credentials.filter(|_| asked.is_none()) {
        value["credentials"] = credentials;
    }
    Ok((
        if method == Method::POST {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
        value,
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

    #[test]
    fn the_queue_says_which_requests_still_wait_and_which_left_alone() {
        let rows = [
            json!({"id": "a", "text": "confira", "ts": 10.0, "delivered": false}),
            json!({"id": "b", "text": "confira", "ts": 11.0, "delivered": true, "claimed_ts": 40.0}),
            json!({"id": "batch-1", "text": "um\ndois", "ts": 12.0, "delivered": true, "claimed_ts": 41.0,
                "batch_entries": [{"id": "c", "text": "um", "ts": 12.0}, {"id": "d", "text": "dois", "ts": 13.0}]}),
            json!({"id": "nota", "text": "confira", "ts": 14.0, "papel": "assistant", "delivered": true}),
        ];
        let entries = queued_entries(&rows, crate::runtime::queue::row_waits);
        let seen: Vec<_> = entries.iter().map(|entry| (entry.id.as_str(), entry.text.as_str(), entry.ts, entry.left_at)).collect();
        assert_eq!(seen, [("a", "confira", 10.0, None), ("b", "confira", 11.0, Some(40.0)),
            ("c", "um", 12.0, Some(f64::INFINITY)), ("d", "dois", 13.0, Some(f64::INFINITY))]);
    }

    #[test]
    fn a_request_is_tied_only_to_a_conversation_that_exists() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("11111111-1111-1111-1111-111111111111.jsonl");
        let row = |provider: &str, jsonl: Option<&std::path::Path>| -> SessionRow {
            serde_json::from_value(json!({"name": "s", "provider": provider, "jsonl": jsonl})).unwrap()
        };
        assert_eq!(card_conversation(&row("codex", None)), None, "ainda sem conversa");
        assert_eq!(card_conversation(&row("antigravity", Some(&path))), None, "a provisória do primeiro uso");
        std::fs::write(&path, "").unwrap();
        for provider in ["antigravity", "codex"] {
            assert_eq!(card_conversation(&row(provider, Some(&path))), Some(crate::locate::session_key(path.to_str().unwrap())));
        }
    }

    /// A conta trocada pela cota avisa na abertura, e o pedido entrou do mesmo jeito.
    #[test]
    fn an_opening_warning_does_not_leave_the_run_in_doubt() {
        let body = json!({"name": "video-7", "avisos": ["conta A com 95% de uso; a sessão nasceu em B"]});
        let outcome = opened_outcome(&body, "k1", "video");
        assert_eq!((outcome.status, outcome.error, outcome.session.as_deref()), (Status::Sent, None, Some("video-7")));
        assert_eq!(outcome.conversation, Some(Target::Session { name: "video-7".into(), session_key: Some("k1".into()), conversation: None }));
    }

    /// Só a conversa que sumiu abre outra; a que não se leu agora espera a nova tentativa.
    #[tokio::test]
    async fn a_linked_conversation_is_gone_only_when_nothing_can_bring_it_back() {
        let home = tempfile::tempdir().unwrap();
        let (diag, _reports) = crate::diag::test_support::diag_sink().await;
        let st = watch::tests::isolated_state(home.path(), diag);
        let key = "a".repeat(32);
        let lost = follow_with_resume_flag(&st, false, "video", &key, Some("c1"), Some(("t1", None))).await.err().unwrap();
        assert!(lost.gone);
        assert_eq!(thread_record(home.path(), &key, Some("c1")).unwrap(), None);
        let record = crate::session_open::record::path(home.path(), &key).unwrap();
        std::fs::create_dir_all(record.parent().unwrap()).unwrap();
        std::fs::write(record, "ilegível").unwrap();
        assert!(thread_record(home.path(), &key, Some("c1")).is_err(), "o registro ilegível espera a nova tentativa");

        let error = |status: u16, code: &'static str| crate::session_open::OpenError::new(status, code, "recusada");
        assert!(beyond_resume(&error(404, "erro_transcript_nao_encontrado")) && beyond_resume(&error(400, "erro_cwd_inexistente")));
        assert!(beyond_resume(&error(409, "erro_cliproxy_conta")) && beyond_resume(&error(409, "erro_conversa_ja_na_conta")), "a conta da conversa é outra");
        assert!(beyond_resume(&error(409, "erro_conta_antigravity_adicional")), "o terminal não abre a conta da conversa");
        assert!(!beyond_resume(&error(500, "erro_criacao_sessao")) && !beyond_resume(&error(409, "erro_conversa_viva")));
    }

    fn spec(key: char, created_at: f64, conversation: Option<&str>) -> SessionSpec {
        serde_json::from_value(json!({"version": 1, "key": key.to_string().repeat(32), "name": "video", "cwd": "/w", "provider": "codex",
            "surface": "terminal", "account": {"kind": "codex", "account_id": "default"}, "account_source": "default", "model": "gpt", "effort": "high",
            "permission_mode": "Ask for approval", "jev": true, "read_only": true, "created_at": created_at, "conversation": conversation,
            "scheduled_task": "t1"})).unwrap()
    }

    /// O dono a reabriu pelo Arquivo com outra chave, à vista, e a cota trocou a conta: valem a marca, a conta e o modelo de
    /// agora, e a que nasceu só de leitura continua assim.
    #[test]
    fn the_latest_record_of_the_conversation_decides_how_it_comes_back() {
        let home = tempfile::tempdir().unwrap();
        let old = spec('a', 1.0, Some("c1"));
        let new = SessionSpec { account: Account::Codex { account_id: "folgada".into() }, model: Some("gpt-novo".into()), read_only: false, ..spec('b', 2.0, Some("c1")) };
        let found = |conversation: Option<&str>| thread_record(home.path(), &old.key, conversation).unwrap().unwrap();
        crate::session_open::record::write(home.path(), &old).unwrap();
        assert_eq!(found(None).key, old.key);
        crate::session_open::record::write(home.path(), &new).unwrap();
        for conversation in [None, Some("c1")] {
            let latest = found(conversation);
            assert_eq!((&latest.key, &latest.account, &latest.model), (&new.key, &new.account, &new.model));
            assert!(latest.read_only);
        }
        assert_eq!(found(Some("depois-do-clear")).key, old.key, "sem registro da conversa, vale a chave do vínculo");

        let restricted = crate::session_open::record::path(home.path(), &old.key).unwrap();
        std::fs::write(&restricted, r#"{"conversation": "c1", "read_only": tr"#).unwrap();
        assert!(thread_record(home.path(), &new.key, Some("c1")).is_err(), "o ilegível podia ser o de só leitura");
        std::fs::write(&restricted, "{}").unwrap();
        assert!(!thread_record(home.path(), &new.key, Some("c1")).unwrap().unwrap().read_only, "o ilegível de outra conversa não a segura");
    }

    /// O 5xx sem a marca no corpo também pode ter escrito: a revelação e o resultado usam a mesma conta.
    #[test]
    fn a_server_error_is_uncertain_unless_it_came_before_the_write() {
        let failed = |code: &str| json!({"detail": {"code": code}});
        assert!(delivery_uncertain(StatusCode::INTERNAL_SERVER_ERROR, &failed("other_failure")));
        assert!(delivery_uncertain(StatusCode::OK, &json!({"uncertain": true})));
        assert!(!delivery_uncertain(StatusCode::SERVICE_UNAVAILABLE, &failed("runtime_unhealthy")));
        assert!(!delivery_uncertain(StatusCode::CONFLICT, &failed("other_failure")) && !delivery_uncertain(StatusCode::OK, &json!({})));
    }

    /// A falha que ainda se repete não mostra a conversa de uma tarefa oculta; a última e a incerta mostram.
    #[test]
    fn a_linked_conversation_only_shows_when_no_retry_is_left() {
        for hid_by_us in [false, true] {
            assert!(!shows_on_failure(true, true, false, hid_by_us));
            assert!(shows_on_failure(true, false, false, hid_by_us) && shows_on_failure(true, true, true, hid_by_us));
            assert_eq!(shows_on_failure(false, true, false, hid_by_us), hid_by_us, "no destino Sessão, só a que ocultamos");
        }
    }

    /// A conversa que já fechou guarda a marca; a aberta com outra chave no mesmo nome não é dela.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_failed_run_only_shows_the_conversation_that_is_still_open() {
        use crate::session_visibility::{fixture, store};
        let root = tempfile::tempdir().unwrap();
        let st = fixture::state(root.path());
        crate::session_open::record::write(root.path(), &SessionSpec { key: fixture::KEY.into(), ..spec('a', 1.0, None) }).unwrap();
        store::set_hidden(root.path(), fixture::KEY, true, 1.0).unwrap();
        reveal_if_open(&st, "fixture", Some(&"b".repeat(32)), "send_failed").await;
        assert!(watch::is_still_hidden(root.path(), fixture::KEY).unwrap());
        reveal_if_open(&st, "fixture", Some(fixture::KEY), "send_failed").await;
        assert!(!watch::is_still_hidden(root.path(), fixture::KEY).unwrap());
    }

    #[test]
    fn a_resumed_conversation_keeps_the_options_it_was_born_with() {
        let born = spec('a', 1.0, None);
        let options = birth_options(&born, "t1");
        assert!(options.read_only && options.jev == Some(true));
        assert_eq!((options.effort.as_deref(), options.scheduled_task.as_deref()), (Some("high"), Some("t1")));
        assert_eq!(options.permission_mode, None, "o Codex com terminal recusa modo na abertura");
        let headless = SessionSpec { surface: Surface::Headless, read_only: false, ..born };
        assert_eq!(return_surface(&headless), Surface::Headless);
        assert_eq!(birth_options(&headless, "t1").permission_mode.as_deref(), Some("Ask for approval"));
    }

    /// Nasceu só de leitura com terminal, e o dono a reabriu sem ele e podendo escrever: volta com terminal, sem o modo
    /// que só a outra superfície aceita.
    #[test]
    fn a_read_only_conversation_reopened_without_a_terminal_comes_back_with_the_options_of_a_terminal() {
        let home = tempfile::tempdir().unwrap();
        let born = spec('a', 1.0, Some("c1"));
        let reopened = SessionSpec { surface: Surface::Headless, permission_mode: Some(PermissionMode::FullAccess), read_only: false, ..spec('b', 2.0, Some("c1")) };
        for spec in [&born, &reopened] { crate::session_open::record::write(home.path(), spec).unwrap(); }
        let codex = thread_record(home.path(), &born.key, Some("c1")).unwrap().unwrap();
        assert_eq!((codex.key.as_str(), return_surface(&codex)), (reopened.key.as_str(), Surface::Terminal));
        let options = birth_options(&codex, "t1");
        assert_eq!((options.read_only, options.permission_mode), (true, None));

        let agy = |mode| {
            let spec = SessionSpec { provider: AgentProvider::Antigravity, account: Account::Antigravity { gemini_home: None }, permission_mode: Some(mode), ..codex.clone() };
            birth_options(&spec, "t1").permission_mode
        };
        assert_eq!(agy(PermissionMode::Manual).as_deref(), Some("plan"), "nunca mais solta que a escolha do dono");
        assert_eq!(agy(PermissionMode::AcceptEdits).as_deref(), Some("acceptEdits"));
    }

    /// O Codex nasce sem conversa no registro: a que fecha a deixa gravada para o próximo aviso.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_closing_conversation_stays_reachable_when_its_record_had_none() {
        use crate::session_open::record;
        use crate::session_visibility::fixture;
        let root = tempfile::tempdir().unwrap();
        let mut st = fixture::state(root.path());
        let env = std::collections::BTreeMap::from([("HOME".to_owned(), root.path().to_string_lossy().into_owned())]);
        Arc::get_mut(&mut st).unwrap().accounts = crate::accounts::AccountService::new(crate::accounts::environment::AccountEnvironment::from_map(env));
        let recorded = || record::read(root.path(), fixture::KEY).unwrap().unwrap().conversation;
        let born = SessionSpec { key: fixture::KEY.into(), ..spec('a', 1.0, None) };
        record::write(root.path(), &born).unwrap();
        keep_conversation(&st, "fixture").await;
        assert_eq!(recorded().as_deref(), Some("life"));

        record::write(root.path(), &SessionSpec { conversation: Some("de-nascença".into()), ..born }).unwrap();
        keep_conversation(&st, "fixture").await;
        assert_eq!(recorded().as_deref(), Some("de-nascença"));
    }

    fn task(id: &str, enabled: bool, next: Option<&str>, target: Value) -> Task {
        serde_json::from_value(json!({"id": id, "revision": 1, "name": format!("Tarefa {id}"), "prompt": "Revise.",
            "enabled": enabled, "schedule": {"kind": "interval", "minutes": 5}, "target": target, "next_run_at": next,
            "last_run_at": null, "last_status": "never", "last_error": null, "last_session": null})).unwrap()
    }

    /// A tarefa antiga só com a opção exclusiva sai com o agente dito, e a sem nenhuma continua sem.
    #[test]
    fn an_old_task_leaves_with_the_agent_its_options_decide() {
        let shown = |launch: Value| task_value(task("a", true, None, json!({"kind": "new", "launch": launch, "worktree": false})), false)["target"]["launch"]["provider"].clone();
        assert_eq!(shown(json!({"cwd": "/w", "codex_account": "trabalho"})), "codex");
        assert_eq!(shown(json!({"cwd": "/w"})), Value::Null);
    }

    /// A linha marca a sessão em que a tarefa manda (pelo nome) e a conversa que ela abriu (pela chave do spec);
    /// com várias, vale a de próxima execução mais cedo, e a desligada não diz próxima execução.
    #[test]
    fn the_row_mark_comes_from_the_target_name_or_the_opened_key() {
        let new = json!({"kind": "new", "launch": {"cwd": "/w"}, "worktree": false});
        let tasks = vec![
            task("a", true, Some("2026-12-07T12:00:00+00:00"), json!({"kind": "session", "name": "s1", "session_key": "k1"})),
            task("b", true, Some("2026-12-07T09:00:00+00:00"), json!({"kind": "session", "name": "s1", "session_key": "k1"})),
            task("c", false, None, new.clone()),
            task("d", true, Some("2026-12-07T10:00:00+00:00"), new),
        ];
        let opened: HashMap<String, String> = [("k-c".into(), "c".into()), ("k-gone".into(), "apagada".into())].into();
        let marked = mark(&tasks, "s1", None, &opened).unwrap();
        assert_eq!((marked.task.as_str(), marked.next_run_at.as_deref()), ("b", Some("2026-12-07T09:00:00+00:00")));
        assert_eq!(mark(&tasks, "aberta", Some("k-c"), &opened), Some(ScheduledMark { task: "c".into(), name: "Tarefa c".into(), next_run_at: None }));
        assert_eq!(mark(&tasks, "outra", Some("k-gone"), &opened), None, "tarefa que não existe mais não marca");
        assert_eq!(mark(&tasks, "outra", None, &opened), None);
    }

    /// Ajustes que não se leram na subida não desligam o agendamento até reiniciar.
    #[tokio::test(start_paused = true)]
    async fn the_automatic_choice_is_read_again_until_it_is_known() {
        let home = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(&home.path().join("tasks.sqlite")).unwrap());
        let engine = Arc::new(Engine::new(store, chrono_tz::UTC, Arc::new(SessionHost(Weak::new())), Arc::new(SystemClock)));
        let (handle, _dispatcher) = Dispatcher::new(engine, false);
        let reads = std::cell::Cell::new(0);
        set_automatic_when_readable(&handle, || {
            assert!(!handle.automatic(), "sem saber a escolha do dono, nada roda sozinho");
            reads.set(reads.get() + 1);
            (reads.get() == 10).then_some(true)
        })
        .await;
        assert_eq!((reads.get(), handle.automatic()), (10, true));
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
