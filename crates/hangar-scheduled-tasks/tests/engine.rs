use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Utc};
use hangar_scheduled_tasks::{
    Attempt, Clock, Engine, Error, Host, HostFuture, Outcome, Schedule, Status, Store, Target, TaskInput, TaskPatch,
    Visibility,
};

fn at(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}
fn new_conversation(schedule: Schedule) -> TaskInput {
    TaskInput {
        name: "Revisão".into(),
        prompt: "Revise o projeto.".into(),
        enabled: true,
        schedule,
        target: Target::New { launch: serde_json::json!({"cwd":"/project"}), worktree: false, base: None, session_name: None },
        visibility: Visibility::Visible,
        card: Default::default(),
    }
}

struct FixedClock(Mutex<DateTime<Utc>>);
impl FixedClock {
    fn advance(&self, minutes: i64) {
        *self.0.lock().unwrap() += chrono::Duration::minutes(minutes);
    }
}
impl Clock for FixedClock {
    fn now(&self) -> DateTime<Utc> {
        *self.0.lock().unwrap()
    }
}

/// Responde cada envio com o próximo estado da fila (o padrão é enviado) e guarda as conversas que abriu.
#[derive(Default)]
struct ScriptedHost {
    calls: Mutex<Vec<String>>,
    results: Mutex<VecDeque<Status>>,
    open: Mutex<HashSet<String>>,
    dispatched: tokio::sync::Notify,
}
impl ScriptedHost {
    fn with(results: &[Status]) -> Arc<Self> {
        Arc::new(Self { results: Mutex::new(results.iter().copied().collect()), ..Self::default() })
    }
    fn calls(&self) -> usize {
        self.calls.lock().unwrap().len()
    }
}
impl Host for ScriptedHost {
    fn prepare_target<'a>(&'a self, target: Target, _guest: Option<&'a str>) -> HostFuture<'a, Result<Target, Error>> {
        Box::pin(async move { Ok(target) })
    }
    fn dispatch(&self, attempt: Attempt) -> HostFuture<'_, Outcome> {
        Box::pin(async move {
            self.calls.lock().unwrap().push(attempt.session_name.clone());
            self.dispatched.notify_one();
            let status = self.results.lock().unwrap().pop_front().unwrap_or(Status::Sent);
            if status == Status::Sent {
                self.open.lock().unwrap().insert(attempt.session_name.clone());
            }
            Outcome {
                status,
                error: (status != Status::Sent).then(|| "A abertura foi recusada.".into()),
                session: (status != Status::Failed).then_some(attempt.session_name),
                disable: false,
                conversation: None,
            }
        })
    }
    fn is_open(&self, name: &str) -> HostFuture<'_, Result<bool, Error>> {
        let open = self.open.lock().unwrap().contains(name);
        Box::pin(async move { Ok(open) })
    }
}

fn engine(host: Arc<ScriptedHost>, clock: Arc<FixedClock>) -> (tempfile::TempDir, Engine) {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(&directory.path().join("tasks.sqlite")).unwrap());
    (directory, Engine::new(store, chrono_tz::UTC, host, clock))
}
async fn run(engine: &Engine, id: &str, manual: bool) {
    let attempt = engine.reserve(id, manual).await.unwrap();
    assert!(engine.dispatch(attempt).await);
}

#[tokio::test]
async fn engine_transport_uncertainty_is_not_resent_and_new_occurrences_collapse() {
    let now = at("2026-11-12T12:00:00Z");
    let clock = Arc::new(FixedClock(Mutex::new(now)));
    let host = ScriptedHost::with(&[Status::Uncertain, Status::Uncertain]);
    let (_dir, engine) = engine(host.clone(), clock.clone());
    let task = engine.create(new_conversation(Schedule::Interval { minutes: 5 })).await.unwrap();
    clock.advance(8 * 60);
    run(&engine, &task.id, false).await;
    assert_eq!(host.calls(), 1);
    assert_eq!(engine.list().await.unwrap()[0].last_status, Status::Uncertain);
    assert!(engine.reserve(&task.id, false).await.is_err());
    clock.advance(60);
    run(&engine, &task.id, false).await;
    assert_eq!(host.calls(), 2);
    assert_eq!(engine.list().await.unwrap()[0].next_run_at.as_deref(), Some("2026-11-12T21:05:00+00:00"));
}

#[tokio::test]
async fn interval_new_conversation_waits_for_the_previous_one_to_close() {
    let clock = Arc::new(FixedClock(Mutex::new(at("2026-11-12T12:00:00Z"))));
    let host = ScriptedHost::with(&[]);
    let (_dir, engine) = engine(host.clone(), clock.clone());
    let task = engine.create(new_conversation(Schedule::Interval { minutes: 5 })).await.unwrap();
    clock.advance(5);
    run(&engine, &task.id, false).await;
    let first = host.calls.lock().unwrap()[0].clone();
    clock.advance(5);
    run(&engine, &task.id, false).await;
    assert_eq!(host.calls(), 1, "abriu outra conversa com a anterior ainda aberta");
    let row = engine.list().await.unwrap().remove(0);
    assert_eq!(row.last_status, Status::Skipped);
    assert_eq!(row.last_session.as_deref(), Some(first.as_str()), "a conversa que segue aberta é a mostrada");
    assert!(row.last_error.is_some_and(|error| error.contains(&first)));
    // "Executar agora" é escolha da pessoa: abre mesmo assim.
    run(&engine, &task.id, true).await;
    assert_eq!(host.calls(), 2);
    host.open.lock().unwrap().clear();
    clock.advance(5);
    run(&engine, &task.id, false).await;
    assert_eq!(host.calls(), 3, "fechada a anterior, a próxima ocorrência abre");
}

#[tokio::test]
async fn a_failed_automatic_run_is_retried_and_the_once_task_keeps_its_run() {
    let clock = Arc::new(FixedClock(Mutex::new(at("2026-11-12T12:00:00Z"))));
    let host = ScriptedHost::with(&[Status::Failed]);
    let (_dir, engine) = engine(host.clone(), clock.clone());
    let task = engine.create(new_conversation(Schedule::Once { at: "2026-11-12T13:00:00Z".into() })).await.unwrap();
    clock.advance(60);
    run(&engine, &task.id, false).await;
    let row = engine.list().await.unwrap().remove(0);
    assert_eq!(row.last_status, Status::Failed);
    assert_eq!(row.next_run_at.as_deref(), Some("2026-11-12T13:01:00+00:00"), "a única execução se perdeu");
    assert!(row.last_error.is_some_and(|error| error.contains("1 de 3")));
    clock.advance(1);
    run(&engine, &task.id, false).await;
    let row = engine.list().await.unwrap().remove(0);
    assert_eq!((row.last_status, row.next_run_at), (Status::Sent, None));
    assert_eq!(host.calls(), 2);
}

#[tokio::test]
async fn retries_stop_after_three_and_manual_runs_are_not_retried() {
    let clock = Arc::new(FixedClock(Mutex::new(at("2026-11-12T12:00:00Z"))));
    let host = ScriptedHost::with(&[Status::Failed; 5]);
    let (_dir, engine) = engine(host.clone(), clock.clone());
    let once = engine.create(new_conversation(Schedule::Once { at: "2026-11-12T13:00:00Z".into() })).await.unwrap();
    clock.advance(60);
    // Novas tentativas em 1, 5 e 15 min; a quarta falha encerra.
    for wait in [1, 5, 15] {
        run(&engine, &once.id, false).await;
        clock.advance(wait);
    }
    run(&engine, &once.id, false).await;
    assert_eq!(host.calls(), 4);
    assert_eq!(engine.list().await.unwrap()[0].next_run_at, None, "depois de três novas tentativas a tarefa única para");
    let interval = engine.create(new_conversation(Schedule::Interval { minutes: 60 })).await.unwrap();
    run(&engine, &interval.id, true).await;
    let row = engine.list().await.unwrap().into_iter().find(|t| t.id == interval.id).unwrap();
    assert_eq!(row.next_run_at.as_deref(), Some("2026-11-12T14:21:00+00:00"), "a execução manual que falha não é repetida");
}

#[tokio::test]
async fn a_manual_run_replaces_the_pending_retry_of_a_once_task() {
    let clock = Arc::new(FixedClock(Mutex::new(at("2026-11-12T12:00:00Z"))));
    let host = ScriptedHost::with(&[Status::Failed]);
    let (_dir, engine) = engine(host.clone(), clock.clone());
    let task = engine.create(new_conversation(Schedule::Once { at: "2026-11-12T13:00:00Z".into() })).await.unwrap();
    clock.advance(60);
    run(&engine, &task.id, false).await;
    run(&engine, &task.id, true).await;
    clock.advance(1);
    assert!(engine.reserve(&task.id, false).await.is_err(), "a nova tentativa mandaria o pedido de novo");
    assert_eq!(host.calls(), 2);
}

#[tokio::test]
async fn running_a_task_keeps_the_revision_an_open_editor_holds() {
    let clock = Arc::new(FixedClock(Mutex::new(at("2026-11-12T12:00:00Z"))));
    let host = ScriptedHost::with(&[]);
    let (_dir, engine) = engine(host.clone(), clock.clone());
    let task = engine.create(new_conversation(Schedule::Interval { minutes: 5 })).await.unwrap();
    run(&engine, &task.id, true).await;
    let edited = engine
        .update(&task.id, TaskPatch { prompt: Some("Revise de novo.".into()), ..TaskPatch::default() }, task.revision)
        .await
        .expect("a execução não muda o que o editor aberto mostra");
    assert_eq!(edited.input.prompt, "Revise de novo.");
    assert_eq!((edited.input.name.as_str(), &edited.input.schedule), ("Revisão", &Schedule::Interval { minutes: 5 }),
        "o que a edição não trouxe fica como estava");
}

/// O relógio das tarefas anda com o tempo do tokio, que o teste pausa e avança.
struct TokioClock {
    base: DateTime<Utc>,
    start: tokio::time::Instant,
    reads: std::sync::atomic::AtomicUsize,
}
impl TokioClock {
    fn new(base: DateTime<Utc>) -> Self {
        Self { base, start: tokio::time::Instant::now(), reads: Default::default() }
    }
    fn reads(&self) -> usize {
        self.reads.load(std::sync::atomic::Ordering::SeqCst)
    }
}
impl Clock for TokioClock {
    fn now(&self) -> DateTime<Utc> {
        self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.base + chrono::Duration::from_std(self.start.elapsed()).unwrap()
    }
}
async fn advance_until(seconds: u64, done: impl Fn() -> bool) {
    for _ in 0..seconds {
        if done() {
            return;
        }
        tokio::time::advance(std::time::Duration::from_secs(1)).await;
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
    }
}
#[tokio::test(start_paused = true)]
async fn dispatcher_sleeps_until_the_next_run_and_wakes_when_the_list_changes() {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(&directory.path().join("tasks.sqlite")).unwrap());
    let clock = Arc::new(TokioClock::new(at("2026-11-12T12:00:00Z")));
    let host = ScriptedHost::with(&[]);
    let engine = Arc::new(Engine::new(store, chrono_tz::UTC, host.clone(), clock.clone()));
    engine.create(new_conversation(Schedule::Interval { minutes: 60 })).await.unwrap();
    let (_handle, dispatcher) = hangar_scheduled_tasks::Dispatcher::new(engine.clone(), true);
    let worker = tokio::spawn(dispatcher.run());
    let before = clock.reads();
    advance_until(600, || false).await;
    let woke = clock.reads() - before;
    assert!(woke < 60, "o despachante acordou {woke} vezes em 10 min sem nada a fazer");
    assert_eq!(host.calls(), 0);
    // Criada com o despachante dormindo, a tarefa roda na hora dela, sem esperar a próxima da lista. O
    // relógio pausado só avança sozinho quando nada corre, nem o SQLite em spawn_blocking.
    let created = tokio::time::Instant::now();
    engine.create(new_conversation(Schedule::Once { at: "2026-11-12T12:12:00Z".into() })).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(600), host.dispatched.notified())
        .await
        .expect("a tarefa nova não rodou");
    let waited = created.elapsed();
    assert!(waited >= std::time::Duration::from_secs(110), "rodou antes da hora: {waited:?}");
    assert!(waited <= std::time::Duration::from_secs(130), "a tarefa nova não rodou na hora dela: {waited:?}");
    assert_eq!(host.calls(), 1);
    worker.abort();
}

struct PanickingHost;
impl Host for PanickingHost {
    fn prepare_target<'a>(&'a self, target: Target, _guest: Option<&'a str>) -> HostFuture<'a, Result<Target, Error>> {
        Box::pin(async move { Ok(target) })
    }
    fn dispatch(&self, attempt: Attempt) -> HostFuture<'_, Outcome> {
        Box::pin(async move {
            assert!(attempt.id.is_empty(), "host interrompido");
            Outcome { status: Status::Sent, error: None, session: None, disable: false, conversation: None }
        })
    }
    fn is_open(&self, _name: &str) -> HostFuture<'_, Result<bool, Error>> {
        Box::pin(async { Ok(false) })
    }
}
#[tokio::test]
async fn dispatcher_panicking_host_releases_the_reservation_as_uncertain() {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(&directory.path().join("tasks.sqlite")).unwrap());
    let engine = Arc::new(Engine::new(
        store,
        chrono_tz::UTC,
        Arc::new(PanickingHost),
        Arc::new(FixedClock(Mutex::new(at("2026-11-12T12:00:00Z")))),
    ));
    let task = engine.create(new_conversation(Schedule::Interval { minutes: 5 })).await.unwrap();
    let (handle, dispatcher) = hangar_scheduled_tasks::Dispatcher::new(engine.clone(), false);
    let worker = tokio::spawn(dispatcher.run());
    handle.run_now(&task.id).await.unwrap();
    let mut row = engine.list().await.unwrap().remove(0);
    for _ in 0..500 {
        if row.last_status != Status::Dispatching {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        row = engine.list().await.unwrap().remove(0);
    }
    assert_eq!(row.last_status, Status::Uncertain);
    assert_eq!(row.last_session, None, "sem a abertura, o nome decidido (`-2` se em uso) não é conhecido");
    // Sem reserva presa: a próxima execução manual é aceita.
    handle.run_now(&task.id).await.unwrap();
    worker.abort();
}

#[tokio::test]
async fn visibility_defaults_updates_and_refuses_guests() {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(&directory.path().join("tasks.sqlite")).unwrap());
    let engine = Engine::new(
        store,
        chrono_tz::UTC,
        Arc::new(PanickingHost),
        Arc::new(FixedClock(Mutex::new(at("2026-11-12T12:00:00Z")))),
    );
    let mut hidden_input = new_conversation(Schedule::Interval { minutes: 10 });
    hidden_input.visibility = Visibility::HiddenNotify;
    let err = engine.create_as(hidden_input.clone(), None, Some("guest-1")).await.unwrap_err();
    assert_eq!((err.status, err.code), (403, "scheduled_visibility_owner_only"));

    let created = engine.create(hidden_input).await.unwrap();
    assert_eq!(created.input.visibility, Visibility::HiddenNotify);
    let unchanged = engine
        .update(
            &created.id,
            TaskPatch { name: Some("Revisão 2".into()), ..Default::default() },
            created.revision,
        )
        .await
        .unwrap();
    assert_eq!(unchanged.input.visibility, Visibility::HiddenNotify);
    let switched = engine
        .update(
            &unchanged.id,
            TaskPatch { visibility: Some(Visibility::Hidden), ..Default::default() },
            unchanged.revision,
        )
        .await
        .unwrap();
    assert_eq!(switched.input.visibility, Visibility::Hidden);

    // Idempotência: mesmo request_id com visibility diferente dá conflito 409, e convidado leva 403 antes do atalho.
    let visible_input = new_conversation(Schedule::Interval { minutes: 15 });
    let first = engine.create_as(visible_input.clone(), Some("req-vis-1"), None).await.unwrap();
    let repeat_same = engine.create_as(visible_input.clone(), Some("req-vis-1"), None).await.unwrap();
    assert_eq!(repeat_same.id, first.id);
    let mut diff_vis = visible_input.clone();
    diff_vis.visibility = Visibility::HiddenNotify;
    let conflict = engine.create_as(diff_vis.clone(), Some("req-vis-1"), None).await.unwrap_err();
    assert_eq!((conflict.status, conflict.code), (409, "scheduled_request_conflict"));
    let guest_first = engine.create_as(visible_input, Some("req-guest-1"), Some("guest-1")).await.unwrap();
    assert_eq!(guest_first.input.visibility, Visibility::Visible);
    let guest_err = engine.create_as(diff_vis, Some("req-guest-1"), Some("guest-1")).await.unwrap_err();
    assert_eq!((guest_err.status, guest_err.code), (403, "scheduled_visibility_owner_only"));
}

/// A escolha do dono só se leu depois de o despachante nascer: ligar executa o que já venceu, sem reiniciar.
#[tokio::test]
async fn dispatcher_turned_on_later_runs_what_is_due() {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(&directory.path().join("tasks.sqlite")).unwrap());
    let clock = Arc::new(FixedClock(Mutex::new(at("2026-11-12T12:00:00Z"))));
    let host = ScriptedHost::with(&[]);
    let engine = Arc::new(Engine::new(store, chrono_tz::UTC, host.clone(), clock.clone()));
    engine.create(new_conversation(Schedule::Interval { minutes: 5 })).await.unwrap();
    clock.advance(5);
    let (handle, dispatcher) = hangar_scheduled_tasks::Dispatcher::new(engine.clone(), false);
    let worker = tokio::spawn(dispatcher.run());
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }
    assert_eq!((handle.automatic(), host.calls()), (false, 0));
    handle.set_automatic(true);
    tokio::time::timeout(std::time::Duration::from_secs(60), host.dispatched.notified()).await.expect("ligado, o despachante não rodou a vencida");
    assert_eq!((handle.automatic(), host.calls()), (true, 1));
    worker.abort();
}
