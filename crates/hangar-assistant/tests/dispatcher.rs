use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use hangar_api::assistant::{Round, RoundStatus, RoundTrigger, Settings};
use hangar_assistant::{Dispatcher, Error, Host, HostFuture, Store};
use hangar_scheduled_tasks::zone_or_utc;
use tokio::sync::{Semaphore, mpsc};

type Call = (RoundTrigger, Option<DateTime<Utc>>);

fn at(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

/// Relógio parado em `now`; cada rodada avisa ao começar e só termina com uma licença do `gate`.
struct FakeHost {
    store: Arc<Store>,
    now: DateTime<Utc>,
    calls: mpsc::UnboundedSender<Call>,
    gate: Arc<Semaphore>,
    /// A próxima rodada entra em pânico antes de abrir o registro.
    panic_next: AtomicBool,
    /// A próxima rodada entra em pânico com o registro dela já aberto.
    panic_after_start: AtomicBool,
}

impl Host for FakeHost {
    fn now(&self) -> DateTime<Utc> {
        self.now
    }
    fn timezone(&self) -> Tz {
        zone_or_utc(Some("America/Sao_Paulo"))
    }
    fn run_round(&self, trigger: RoundTrigger, since: Option<DateTime<Utc>>) -> HostFuture<'_, Result<Round, Error>> {
        Box::pin(async move {
            if self.panic_next.swap(false, Ordering::SeqCst) {
                self.calls.send((trigger, since)).unwrap();
                panic!("host quebrado");
            }
            let round = self.store.start_round(trigger, since, self.now)?;
            self.calls.send((trigger, since)).unwrap();
            if self.panic_after_start.swap(false, Ordering::SeqCst) {
                panic!("host quebrado no meio da rodada");
            }
            self.gate.acquire().await.unwrap().forget();
            self.store.finish_round(&round.id, RoundStatus::Done, None, Vec::new(), self.now)
        })
    }
}

struct Setup {
    _dir: tempfile::TempDir,
    store: Arc<Store>,
    calls: mpsc::UnboundedReceiver<Call>,
    gate: Arc<Semaphore>,
    host: Arc<FakeHost>,
}

fn setup(now: DateTime<Utc>) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(&dir.path().join("assistant.sqlite3")).unwrap());
    store.save_settings(Settings { enabled: true, beta: true, ..Settings::default() }, now).unwrap();
    let (sender, calls) = mpsc::unbounded_channel();
    let gate = Arc::new(Semaphore::new(0));
    let host = Arc::new(FakeHost { store: store.clone(), now, calls: sender, gate: gate.clone(), panic_next: AtomicBool::new(false),
        panic_after_start: AtomicBool::new(false) });
    Setup { _dir: dir, store, calls, gate, host }
}

/// Com o tempo do tokio parado, o `timeout` só vence depois de o despachante dormir de novo.
async fn no_more_calls(calls: &mut mpsc::UnboundedReceiver<Call>) {
    let next = tokio::time::timeout(Duration::from_secs(600), calls.recv()).await;
    assert!(next.is_err(), "rodada a mais: {next:?}");
}

#[tokio::test(start_paused = true)]
async fn dispatcher_boot_after_missed_times_runs_one_catchup_since_the_last_round() {
    let mut s = setup(at("2026-12-15T10:00:00-03:00"));
    let last = s.store.start_round(RoundTrigger::Schedule, None, at("2026-12-14T19:59:00-03:00")).unwrap();
    s.store.finish_round(&last.id, RoundStatus::Done, None, Vec::new(), at("2026-12-14T20:00:00-03:00")).unwrap();
    s.gate.add_permits(10);
    let (_handle, dispatcher) = Dispatcher::new(s.store.clone(), s.host.clone());
    tokio::spawn(dispatcher.run());

    assert_eq!(s.calls.recv().await, Some((RoundTrigger::Catchup, Some(at("2026-12-14T20:00:00-03:00")))));
    no_more_calls(&mut s.calls).await;
}

#[tokio::test(start_paused = true)]
async fn dispatcher_owner_message_during_a_round_chains_one_owner_round() {
    let now = at("2026-12-15T09:00:00-03:00");
    let mut s = setup(now);
    let (handle, dispatcher) = Dispatcher::new(s.store.clone(), s.host.clone());
    tokio::spawn(dispatcher.run());

    handle.request(RoundTrigger::Manual);
    assert_eq!(s.calls.recv().await, Some((RoundTrigger::Manual, None)));
    handle.request(RoundTrigger::Owner);
    handle.request(RoundTrigger::Owner);
    s.gate.add_permits(10);

    assert_eq!(s.calls.recv().await, Some((RoundTrigger::Owner, Some(now))));
    no_more_calls(&mut s.calls).await;
}

#[tokio::test(start_paused = true)]
async fn dispatcher_survives_a_host_panic() {
    let mut s = setup(at("2026-12-15T09:00:00-03:00"));
    s.host.panic_next.store(true, Ordering::SeqCst);
    s.gate.add_permits(10);
    let (handle, dispatcher) = Dispatcher::new(s.store.clone(), s.host.clone());
    tokio::spawn(dispatcher.run());

    handle.request(RoundTrigger::Manual);
    assert_eq!(s.calls.recv().await, Some((RoundTrigger::Manual, None)));
    handle.request(RoundTrigger::Owner);
    assert_eq!(s.calls.recv().await, Some((RoundTrigger::Owner, None)));
    no_more_calls(&mut s.calls).await;
}

#[tokio::test(start_paused = true)]
async fn dispatcher_host_panic_mid_round_leaves_the_round_failed() {
    let mut s = setup(at("2026-12-15T09:00:00-03:00"));
    s.host.panic_after_start.store(true, Ordering::SeqCst);
    let (handle, dispatcher) = Dispatcher::new(s.store.clone(), s.host.clone());
    tokio::spawn(dispatcher.run());

    handle.request(RoundTrigger::Manual);
    assert_eq!(s.calls.recv().await, Some((RoundTrigger::Manual, None)));
    no_more_calls(&mut s.calls).await;
    let round = s.store.last_round().unwrap().expect("a rodada foi aberta");
    assert_eq!(round.status, RoundStatus::Failed, "a rodada que caiu não fica running");
    assert!(round.finished_at.is_some());
}

#[tokio::test(start_paused = true)]
async fn dispatcher_runs_nothing_outside_the_beta() {
    let mut s = setup(at("2026-12-15T10:00:00-03:00"));
    s.store.save_settings(Settings { enabled: true, beta: false, ..Settings::default() }, at("2026-12-15T10:00:00-03:00")).unwrap();
    // Uma rodada perdida e um pedido do dono: ligado, os dois rodariam.
    let last = s.store.start_round(RoundTrigger::Schedule, None, at("2026-12-14T19:59:00-03:00")).unwrap();
    s.store.finish_round(&last.id, RoundStatus::Done, None, Vec::new(), at("2026-12-14T20:00:00-03:00")).unwrap();
    s.gate.add_permits(10);
    let (handle, dispatcher) = Dispatcher::new(s.store.clone(), s.host.clone());
    tokio::spawn(dispatcher.run());

    handle.request(RoundTrigger::Owner);
    no_more_calls(&mut s.calls).await;
}

/// A agendada das 08:00 terminou 08:05 e o dono conversou das 10:00 às 10:01: a das 11:00 olha desde 08:05.
#[tokio::test(start_paused = true)]
async fn dispatcher_owner_round_does_not_shrink_the_next_scheduled_window() {
    let mut s = setup(at("2026-12-15T11:00:20-03:00"));
    let scheduled = s.store.start_round(RoundTrigger::Schedule, None, at("2026-12-15T08:00:00-03:00")).unwrap();
    s.store.finish_round(&scheduled.id, RoundStatus::Done, None, Vec::new(), at("2026-12-15T08:05:00-03:00")).unwrap();
    let owner = s.store.start_round(RoundTrigger::Owner, None, at("2026-12-15T10:00:00-03:00")).unwrap();
    s.store.finish_round(&owner.id, RoundStatus::Done, None, Vec::new(), at("2026-12-15T10:01:00-03:00")).unwrap();
    s.gate.add_permits(10);
    let (_handle, dispatcher) = Dispatcher::new(s.store.clone(), s.host.clone());
    tokio::spawn(dispatcher.run());

    assert_eq!(s.calls.recv().await, Some((RoundTrigger::Schedule, Some(at("2026-12-15T08:05:00-03:00")))));
    no_more_calls(&mut s.calls).await;
}

/// Ligado pouco antes de o servidor parar, sem a primeira rodada: ela roda na subida, olhando 24 h antes do ligar.
#[tokio::test(start_paused = true)]
async fn dispatcher_boot_runs_the_first_round_the_turning_on_lost() {
    let now = at("2026-12-15T10:00:00-03:00");
    let mut s = setup(now);
    let on = Settings { enabled: true, beta: true, enabled_at: Some("2026-12-15T12:59:00Z".into()), ..Settings::default() };
    s.store.save_settings(on, now).unwrap();
    s.gate.add_permits(10);
    let (_handle, dispatcher) = Dispatcher::new(s.store.clone(), s.host.clone());
    tokio::spawn(dispatcher.run());

    assert_eq!(s.calls.recv().await, Some((RoundTrigger::Manual, Some(at("2026-12-14T12:59:00Z")))));
    no_more_calls(&mut s.calls).await;
}
