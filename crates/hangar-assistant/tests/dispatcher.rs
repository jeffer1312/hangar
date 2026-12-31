use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use hangar_api::assistant::{AgentMessage, FollowUpEvent, Round, RoundOrigin, RoundStatus, RoundTrigger, Settings, WatchMode, WatchedChat, WatchedContact, WhatsappNumber};
use hangar_assistant::personal::{Look, Mark};
use hangar_assistant::{Dispatcher, Error, Host, HostFuture, MESSAGES_MAX, NewFollowUp, Refused, RoundOutcome, Store};
use hangar_scheduled_tasks::zone_or_utc;
use tokio::sync::{Semaphore, mpsc};

type Call = (RoundTrigger, Option<DateTime<Utc>>, Option<RoundOrigin>);

fn at(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

/// Relógio parado em `now` até o teste o mover; cada rodada avisa ao começar e só termina com uma licença do `gate`.
struct FakeHost {
    store: Arc<Store>,
    now: Mutex<DateTime<Utc>>,
    /// Dá para atender os contatos vigiados.
    personal_ready: AtomicBool,
    calls: mpsc::UnboundedSender<Call>,
    refused: mpsc::UnboundedSender<Vec<AgentMessage>>,
    gate: Arc<Semaphore>,
    /// A próxima rodada entra em pânico antes de abrir o registro.
    panic_next: AtomicBool,
    /// A próxima rodada entra em pânico com o registro dela já aberto.
    panic_after_start: AtomicBool,
}

impl Host for FakeHost {
    fn now(&self) -> DateTime<Utc> {
        *self.now.lock().unwrap()
    }
    fn timezone(&self) -> Tz {
        zone_or_utc(Some("America/Sao_Paulo"))
    }
    fn run_round(&self, trigger: RoundTrigger, since: Option<DateTime<Utc>>, origin: Option<RoundOrigin>) -> HostFuture<'_, Result<Round, Error>> {
        Box::pin(async move {
            if self.panic_next.swap(false, Ordering::SeqCst) {
                self.calls.send((trigger, since, origin)).unwrap();
                panic!("host quebrado");
            }
            let round = self.store.start_round_from(trigger, since, origin.clone(), self.now())?;
            self.calls.send((trigger, since, origin)).unwrap();
            if self.panic_after_start.swap(false, Ordering::SeqCst) {
                panic!("host quebrado no meio da rodada");
            }
            self.gate.acquire().await.unwrap().forget();
            self.store.finish_round_with(&round.id, RoundStatus::Done, None, Vec::new(), RoundOutcome::default(), self.now())
        })
    }
    fn personal_ready(&self) -> HostFuture<'_, bool> {
        Box::pin(async { self.personal_ready.load(Ordering::SeqCst) })
    }
    fn refuse_messages(&self, messages: Vec<AgentMessage>) {
        self.refused.send(messages).unwrap();
    }
}

struct Setup {
    _dir: tempfile::TempDir,
    store: Arc<Store>,
    calls: mpsc::UnboundedReceiver<Call>,
    refused: mpsc::UnboundedReceiver<Vec<AgentMessage>>,
    gate: Arc<Semaphore>,
    host: Arc<FakeHost>,
}

fn setup(now: DateTime<Utc>) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(&dir.path().join("assistant.sqlite3")).unwrap());
    store.save_settings(Settings { enabled: true, beta: true, ..Settings::default() }, now).unwrap();
    let (sender, calls) = mpsc::unbounded_channel();
    let (refuse, refused) = mpsc::unbounded_channel();
    let gate = Arc::new(Semaphore::new(0));
    let host = Arc::new(FakeHost { store: store.clone(), now: Mutex::new(now), personal_ready: AtomicBool::new(true), calls: sender, refused: refuse, gate: gate.clone(),
        panic_next: AtomicBool::new(false), panic_after_start: AtomicBool::new(false) });
    Setup { _dir: dir, store, calls, refused, gate, host }
}

/// Com o tempo do tokio parado, o `timeout` só vence depois de o despachante dormir de novo.
async fn no_more_calls(calls: &mut mpsc::UnboundedReceiver<Call>) {
    let next = tokio::time::timeout(Duration::from_secs(600), calls.recv()).await;
    assert!(next.is_err(), "rodada a mais: {next:?}");
}

#[tokio::test(start_paused = true)]
async fn dispatcher_boot_after_missed_times_runs_one_catchup_since_the_last_round() {
    let mut s = setup(at("2026-12-15T10:00:00-03:00"));
    let last = s.store.start_round_from(RoundTrigger::Schedule, None, None, at("2026-12-14T19:59:00-03:00")).unwrap();
    s.store.finish_round_with(&last.id, RoundStatus::Done, None, Vec::new(), RoundOutcome::default(), at("2026-12-14T20:00:00-03:00")).unwrap();
    s.gate.add_permits(10);
    let (_handle, dispatcher) = Dispatcher::new(s.store.clone(), s.host.clone());
    tokio::spawn(dispatcher.run());

    assert_eq!(s.calls.recv().await, Some((RoundTrigger::Catchup, Some(at("2026-12-14T20:00:00-03:00")), None)));
    no_more_calls(&mut s.calls).await;
}

#[tokio::test(start_paused = true)]
async fn dispatcher_owner_message_during_a_round_chains_one_owner_round() {
    let now = at("2026-12-15T09:00:00-03:00");
    let mut s = setup(now);
    let (handle, dispatcher) = Dispatcher::new(s.store.clone(), s.host.clone());
    tokio::spawn(dispatcher.run());

    handle.request(RoundTrigger::Manual);
    assert_eq!(s.calls.recv().await, Some((RoundTrigger::Manual, None, None)));
    handle.request(RoundTrigger::Owner);
    handle.request(RoundTrigger::Owner);
    s.gate.add_permits(10);

    assert_eq!(s.calls.recv().await, Some((RoundTrigger::Owner, Some(now), None)));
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
    assert_eq!(s.calls.recv().await, Some((RoundTrigger::Manual, None, None)));
    handle.request(RoundTrigger::Owner);
    assert_eq!(s.calls.recv().await, Some((RoundTrigger::Owner, None, None)));
    no_more_calls(&mut s.calls).await;
}

#[tokio::test(start_paused = true)]
async fn dispatcher_host_panic_mid_round_leaves_the_round_failed() {
    let mut s = setup(at("2026-12-15T09:00:00-03:00"));
    s.host.panic_after_start.store(true, Ordering::SeqCst);
    let (handle, dispatcher) = Dispatcher::new(s.store.clone(), s.host.clone());
    tokio::spawn(dispatcher.run());

    handle.request(RoundTrigger::Manual);
    assert_eq!(s.calls.recv().await, Some((RoundTrigger::Manual, None, None)));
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
    let last = s.store.start_round_from(RoundTrigger::Schedule, None, None, at("2026-12-14T19:59:00-03:00")).unwrap();
    s.store.finish_round_with(&last.id, RoundStatus::Done, None, Vec::new(), RoundOutcome::default(), at("2026-12-14T20:00:00-03:00")).unwrap();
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
    let scheduled = s.store.start_round_from(RoundTrigger::Schedule, None, None, at("2026-12-15T08:00:00-03:00")).unwrap();
    s.store.finish_round_with(&scheduled.id, RoundStatus::Done, None, Vec::new(), RoundOutcome::default(), at("2026-12-15T08:05:00-03:00")).unwrap();
    let owner = s.store.start_round_from(RoundTrigger::Owner, None, None, at("2026-12-15T10:00:00-03:00")).unwrap();
    s.store.finish_round_with(&owner.id, RoundStatus::Done, None, Vec::new(), RoundOutcome::default(), at("2026-12-15T10:01:00-03:00")).unwrap();
    s.gate.add_permits(10);
    let (_handle, dispatcher) = Dispatcher::new(s.store.clone(), s.host.clone());
    tokio::spawn(dispatcher.run());

    assert_eq!(s.calls.recv().await, Some((RoundTrigger::Schedule, Some(at("2026-12-15T08:05:00-03:00")), None)));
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

    assert_eq!(s.calls.recv().await, Some((RoundTrigger::Manual, Some(at("2026-12-14T12:59:00Z")), None)));
    no_more_calls(&mut s.calls).await;
}

/// A próxima rodada, com teto no tempo parado do tokio: sem ela, o teste falha em vez de travar.
async fn next_call(calls: &mut mpsc::UnboundedReceiver<Call>) -> Option<Call> {
    tokio::time::timeout(Duration::from_secs(600), calls.recv()).await.unwrap_or(None)
}

fn message(seq: i64, text: &str) -> AgentMessage {
    message_id(seq, &format!("H{seq}"), text)
}

fn message_id(seq: i64, id: &str, text: &str) -> AgentMessage {
    AgentMessage { seq, id: id.into(), contact: "5511999990012@s.whatsapp.net".into(), text: text.into(), owner: false, group: false, kind: None, watch: None }
}

fn whatsapp(messages: Vec<AgentMessage>) -> Option<RoundOrigin> {
    Some(RoundOrigin::Whatsapp { messages })
}

#[tokio::test(start_paused = true)]
async fn dispatcher_two_messages_during_a_round_become_one_round_with_both() {
    let now = at("2026-12-15T09:00:00-03:00");
    let mut s = setup(now);
    let (handle, dispatcher) = Dispatcher::new(s.store.clone(), s.host.clone());
    tokio::spawn(dispatcher.run());

    handle.request(RoundTrigger::Manual);
    assert_eq!(next_call(&mut s.calls).await, Some((RoundTrigger::Manual, None, None)));
    handle.enqueue_message(message(18, "resuma o dia")).unwrap();
    handle.enqueue_message(message(19, "e a agenda?")).unwrap();
    s.gate.add_permits(10);

    let batch = whatsapp(vec![message(18, "resuma o dia"), message(19, "e a agenda?")]);
    assert_eq!(next_call(&mut s.calls).await, Some((RoundTrigger::Manual, Some(now), batch.clone())));
    no_more_calls(&mut s.calls).await;
    assert_eq!(s.store.last_round().unwrap().unwrap().origin, batch, "a rodada grava o lote que atendeu");
}

#[tokio::test(start_paused = true)]
async fn dispatcher_owner_request_runs_before_the_waiting_messages() {
    let now = at("2026-12-15T09:00:00-03:00");
    let mut s = setup(now);
    let (handle, dispatcher) = Dispatcher::new(s.store.clone(), s.host.clone());
    tokio::spawn(dispatcher.run());

    handle.request(RoundTrigger::Manual);
    assert_eq!(next_call(&mut s.calls).await, Some((RoundTrigger::Manual, None, None)));
    handle.enqueue_message(message(18, "resuma o dia")).unwrap();
    handle.request(RoundTrigger::Owner);
    s.gate.add_permits(10);

    assert_eq!(next_call(&mut s.calls).await, Some((RoundTrigger::Owner, Some(now), None)), "o texto de terceiros não entra na rodada do dono");
    assert_eq!(next_call(&mut s.calls).await, Some((RoundTrigger::Manual, Some(now), whatsapp(vec![message(18, "resuma o dia")]))));
    no_more_calls(&mut s.calls).await;
}

#[tokio::test(start_paused = true)]
async fn dispatcher_message_arriving_during_a_message_round_runs_in_the_next_one() {
    let now = at("2026-12-15T09:00:00-03:00");
    let mut s = setup(now);
    let (handle, dispatcher) = Dispatcher::new(s.store.clone(), s.host.clone());
    tokio::spawn(dispatcher.run());

    handle.enqueue_message(message(18, "resuma o dia")).unwrap();
    assert_eq!(next_call(&mut s.calls).await, Some((RoundTrigger::Manual, None, whatsapp(vec![message(18, "resuma o dia")]))));
    // A 18 ainda está pendente no zap e volta na releitura: já está na rodada, não repete.
    handle.enqueue_message(message(18, "resuma o dia")).unwrap();
    handle.enqueue_message(message(19, "e a agenda?")).unwrap();
    s.gate.add_permits(10);

    assert_eq!(next_call(&mut s.calls).await, Some((RoundTrigger::Manual, Some(now), whatsapp(vec![message(19, "e a agenda?")]))));
    no_more_calls(&mut s.calls).await;
}

#[tokio::test(start_paused = true)]
async fn dispatcher_off_hands_the_messages_back_as_refused() {
    let now = at("2026-12-15T09:00:00-03:00");
    let mut s = setup(now);
    s.store.save_settings(Settings { enabled: false, beta: true, ..Settings::default() }, now).unwrap();
    let (handle, dispatcher) = Dispatcher::new(s.store.clone(), s.host.clone());
    tokio::spawn(dispatcher.run());

    handle.enqueue_message(message(18, "resuma o dia")).unwrap();

    let refused = tokio::time::timeout(Duration::from_secs(600), s.refused.recv()).await.expect("a recusa chega");
    assert_eq!(refused, Some(vec![message(18, "resuma o dia")]));
    no_more_calls(&mut s.calls).await;
}

#[tokio::test(start_paused = true)]
async fn dispatcher_full_inbox_refuses_the_newest_and_keeps_the_rest() {
    let now = at("2026-12-15T09:00:00-03:00");
    let mut s = setup(now);
    let (handle, dispatcher) = Dispatcher::new(s.store.clone(), s.host.clone());
    let waiting: Vec<AgentMessage> = (1..=MESSAGES_MAX as i64).map(|seq| message(seq, "oi")).collect();
    for item in &waiting {
        handle.enqueue_message(item.clone()).unwrap();
    }

    assert_eq!(handle.enqueue_message(message(MESSAGES_MAX as i64 + 1, "oi")), Err(Refused::Full));
    s.gate.add_permits(10);
    tokio::spawn(dispatcher.run());
    assert_eq!(next_call(&mut s.calls).await, Some((RoundTrigger::Manual, None, whatsapp(waiting))));
    no_more_calls(&mut s.calls).await;
}

#[tokio::test(start_paused = true)]
async fn dispatcher_round_not_recorded_keeps_the_batch_for_the_retry() {
    let mut s = setup(at("2026-12-15T09:00:00-03:00"));
    s.host.panic_next.store(true, Ordering::SeqCst);
    s.gate.add_permits(10);
    let (handle, dispatcher) = Dispatcher::new(s.store.clone(), s.host.clone());
    tokio::spawn(dispatcher.run());

    handle.enqueue_message(message(18, "resuma o dia")).unwrap();
    let batch = whatsapp(vec![message(18, "resuma o dia")]);
    assert_eq!(next_call(&mut s.calls).await, Some((RoundTrigger::Manual, None, batch.clone())));
    assert_eq!(next_call(&mut s.calls).await, Some((RoundTrigger::Manual, None, batch)));
    no_more_calls(&mut s.calls).await;
}


/// O zap deu o `seq` 18 da mensagem apagada (H1) à seguinte (H9): na fila, o pedido novo toma o lugar do velho.
#[tokio::test(start_paused = true)]
async fn dispatcher_new_request_on_a_waiting_seq_replaces_the_old_one() {
    let mut s = setup(at("2026-12-15T09:00:00-03:00"));
    let (handle, dispatcher) = Dispatcher::new(s.store.clone(), s.host.clone());
    handle.enqueue_message(message_id(18, "H1", "resuma o dia")).unwrap();
    handle.enqueue_message(message_id(18, "H9", "e a agenda?")).unwrap();
    s.gate.add_permits(10);
    tokio::spawn(dispatcher.run());

    assert_eq!(next_call(&mut s.calls).await, Some((RoundTrigger::Manual, None, whatsapp(vec![message_id(18, "H9", "e a agenda?")]))));
    no_more_calls(&mut s.calls).await;
}

/// Com o 18 (H1) na rodada em curso, o pedido novo no mesmo `seq` não entra: a ponte o entrega de novo depois. A
/// releitura do H1 continua sem efeito.
#[tokio::test(start_paused = true)]
async fn dispatcher_new_request_on_a_seq_in_the_round_is_refused() {
    let mut s = setup(at("2026-12-15T09:00:00-03:00"));
    let (handle, dispatcher) = Dispatcher::new(s.store.clone(), s.host.clone());
    tokio::spawn(dispatcher.run());

    handle.enqueue_message(message_id(18, "H1", "resuma o dia")).unwrap();
    assert_eq!(next_call(&mut s.calls).await, Some((RoundTrigger::Manual, None, whatsapp(vec![message_id(18, "H1", "resuma o dia")]))));
    assert_eq!(handle.enqueue_message(message_id(18, "H9", "e a agenda?")), Err(Refused::InRound));
    assert_eq!(handle.enqueue_message(message_id(18, "H1", "resuma o dia")), Ok(()));
    s.gate.add_permits(10);
    no_more_calls(&mut s.calls).await;
}

fn owner_message(seq: i64, text: &str) -> AgentMessage {
    AgentMessage { owner: true, contact: "5511999990002@s.whatsapp.net".into(), ..message(seq, text) }
}

/// Decisão 3: a mensagem de quem não é o dono, ou de grupo, tem rodada só dela, sem o pedido do dono; o dono, na conversa
/// direta, tem a dele. Nenhuma mensagem se perde.
#[tokio::test(start_paused = true)]
async fn dispatcher_third_party_messages_run_in_a_round_of_their_own() {
    let now = at("2026-12-15T09:00:00-03:00");
    let mut s = setup(now);
    let (handle, dispatcher) = Dispatcher::new(s.store.clone(), s.host.clone());
    let group = AgentMessage { group: true, ..owner_message(20, "resuma a mesa") };
    for item in [owner_message(18, "e a agenda?"), message(19, "resuma o dia"), group.clone()] {
        handle.enqueue_message(item).unwrap();
    }
    s.gate.add_permits(10);
    tokio::spawn(dispatcher.run());

    assert_eq!(next_call(&mut s.calls).await, Some((RoundTrigger::Manual, None, whatsapp(vec![owner_message(18, "e a agenda?")]))));
    let third = next_call(&mut s.calls).await.expect("a rodada de terceiros");
    assert_eq!(third.2, whatsapp(vec![message(19, "resuma o dia"), group]));
    no_more_calls(&mut s.calls).await;
}

/// A agendada leva o contexto do dono: a mensagem de terceiro espera a rodada só dela, logo depois.
#[tokio::test(start_paused = true)]
async fn dispatcher_scheduled_round_leaves_third_party_messages_for_their_own_round() {
    let mut s = setup(at("2026-12-15T11:00:20-03:00"));
    let scheduled = s.store.start_round_from(RoundTrigger::Schedule, None, None, at("2026-12-15T08:00:00-03:00")).unwrap();
    s.store.finish_round_with(&scheduled.id, RoundStatus::Done, None, Vec::new(), RoundOutcome::default(), at("2026-12-15T08:05:00-03:00")).unwrap();
    let (handle, dispatcher) = Dispatcher::new(s.store.clone(), s.host.clone());
    handle.enqueue_message(message(19, "resuma o dia")).unwrap();
    handle.enqueue_message(owner_message(18, "e a agenda?")).unwrap();
    s.gate.add_permits(10);
    tokio::spawn(dispatcher.run());

    let first = next_call(&mut s.calls).await.expect("a agendada");
    assert_eq!((first.0, first.2), (RoundTrigger::Schedule, whatsapp(vec![owner_message(18, "e a agenda?")])));
    let second = next_call(&mut s.calls).await.expect("a de terceiros");
    assert_eq!((second.0, second.2), (RoundTrigger::Manual, whatsapp(vec![message(19, "resuma o dia")])));
    no_more_calls(&mut s.calls).await;
}

/// A conversa vigiada do WhatsApp pessoal espera a vez do dono e roda sozinha, uma vez, sem mover o `since`.
#[tokio::test(start_paused = true)]
async fn dispatcher_personal_chat_runs_after_the_owner_once() {
    let now = at("2026-12-15T09:00:00-03:00");
    let mut s = setup(now);
    let chat = queue_personal(&s.store, now);
    s.gate.add_permits(10);
    let (handle, dispatcher) = Dispatcher::new(s.store.clone(), s.host.clone());
    handle.request(RoundTrigger::Owner);
    tokio::spawn(dispatcher.run());

    assert_eq!(next_call(&mut s.calls).await.map(|call| call.0), Some(RoundTrigger::Owner));
    let origin = RoundOrigin::PersonalWhatsapp { chats: vec![chat] };
    assert_eq!(next_call(&mut s.calls).await, Some((RoundTrigger::Manual, None, Some(origin))));
    no_more_calls(&mut s.calls).await;
    assert!(s.store.queued_personal().unwrap().is_empty());
    assert_eq!(s.store.last_news_round().unwrap().unwrap().trigger, RoundTrigger::Owner);
}

#[tokio::test(start_paused = true)]
async fn dispatcher_off_forgets_the_personal_chats() {
    let now = at("2026-12-15T09:00:00-03:00");
    let mut s = setup(now);
    queue_personal(&s.store, now);
    let settings = s.store.settings().unwrap();
    s.store.save_settings(Settings { enabled: false, ..settings }, now).unwrap();
    let (_handle, dispatcher) = Dispatcher::new(s.store.clone(), s.host.clone());
    tokio::spawn(dispatcher.run());

    no_more_calls(&mut s.calls).await;
    assert!(s.store.queued_personal().unwrap().is_empty());
}

/// Uma conversa vigiada com mensagem à espera de rodada.
fn queue_personal(store: &Store, now: DateTime<Utc>) -> WatchedChat {
    let (jid, since) = ("5511999990012@s.whatsapp.net", at("2026-12-15T08:50:00-03:00"));
    let contact = WatchedContact { number: WhatsappNumber::Personal, jid: jid.into(), name: "Ana".into(), mode: WatchMode::Draft };
    store.set_watched_contacts(WhatsappNumber::Personal, vec![contact], now).unwrap();
    store.personal_marks(&[jid.to_owned()], at("2026-12-15T08:00:00-03:00")).unwrap();
    arrive(store, jid, since);
    store.queued_personal().unwrap().pop().unwrap()
}

/// O vigia viu mensagem nova em `jid`.
fn arrive(store: &Store, jid: &str, since: DateTime<Utc>) {
    let look = Look { chat: jid.to_owned(), answered: None, news: Some((Mark { entered: since, at: since, ids: vec!["A1".into()] }, Some(since))) };
    // Com a lista inteira: a conversa fora dela seria esquecida.
    let watched: Vec<String> = store.settings().unwrap().watched_contacts.into_iter().map(|contact| contact.jid).collect();
    let mark = store.personal_marks(&watched, since).unwrap().into_iter().find(|(known, _)| known == jid).unwrap().1;
    assert!(store.personal_looked(jid, &mark, &look).unwrap());
}

/// No silêncio, sem o WhatsApp de pé ou com o Assistente noutra máquina, a conversa espera na fila e roda depois.
#[tokio::test(start_paused = true)]
async fn dispatcher_keeps_the_personal_chat_queued_until_it_can_be_served() {
    let now = at("2026-12-15T09:00:00-03:00");
    let mut s = setup(now);
    let chat = queue_personal(&s.store, now);
    s.host.personal_ready.store(false, Ordering::SeqCst);
    s.gate.add_permits(10);
    let (_handle, dispatcher) = Dispatcher::new(s.store.clone(), s.host.clone());
    tokio::spawn(dispatcher.run());

    no_more_calls(&mut s.calls).await;
    assert_eq!(s.store.queued_personal().unwrap(), std::slice::from_ref(&chat), "nada saiu da fila");
    s.host.personal_ready.store(true, Ordering::SeqCst);
    let origin = RoundOrigin::PersonalWhatsapp { chats: vec![chat] };
    assert_eq!(next_call(&mut s.calls).await, Some((RoundTrigger::Manual, None, Some(origin))));
}

/// O grupo espera meia hora entre as rodadas dele; a conversa direta, cinco minutos.
#[tokio::test(start_paused = true)]
async fn dispatcher_spaces_the_group_rounds_more_than_the_direct_ones() {
    const ANA: &str = "5511999990012@s.whatsapp.net";
    const MESA: &str = "120363000000000000@g.us";
    let start = at("2026-12-15T09:00:00-03:00");
    let mut s = setup(start);
    let contact = |jid: &str| WatchedContact { number: WhatsappNumber::Personal, jid: jid.into(), name: "n".into(), mode: WatchMode::Draft };
    s.store.set_watched_contacts(WhatsappNumber::Personal, vec![contact(ANA), contact(MESA)], start).unwrap();
    s.store.personal_marks(&[ANA.to_owned(), MESA.to_owned()], start).unwrap();
    s.gate.add_permits(10);
    let (_handle, dispatcher) = Dispatcher::new(s.store.clone(), s.host.clone());
    let both = |s: &Setup| {
        arrive(&s.store, ANA, start);
        arrive(&s.store, MESA, start);
    };
    let served = |call: Option<Call>| match call.and_then(|call| call.2) {
        Some(RoundOrigin::PersonalWhatsapp { chats }) => chats.into_iter().map(|chat| chat.jid).collect::<Vec<_>>(),
        other => panic!("rodada inesperada: {other:?}"),
    };
    both(&s);
    tokio::spawn(dispatcher.run());
    assert_eq!(served(next_call(&mut s.calls).await), [MESA, ANA]);

    both(&s);
    no_more_calls(&mut s.calls).await;
    *s.host.now.lock().unwrap() = start + chrono::Duration::minutes(5);
    assert_eq!(served(next_call(&mut s.calls).await), [ANA], "o grupo ainda espera");
    no_more_calls(&mut s.calls).await;
    *s.host.now.lock().unwrap() = start + chrono::Duration::minutes(30);
    assert_eq!(served(next_call(&mut s.calls).await), [MESA]);
}

/// A sessão acompanhada espera a vez do dono, roda sozinha e não conta como a última rodada que olhou as novidades.
#[tokio::test(start_paused = true)]
async fn dispatcher_followup_runs_after_the_owner_and_does_not_move_since() {
    let now = at("2026-12-15T09:00:00-03:00");
    let mut s = setup(now);
    let last = s.store.start_round_from(RoundTrigger::Schedule, None, None, at("2026-12-15T07:59:00-03:00")).unwrap();
    let since = at("2026-12-15T08:00:00-03:00");
    s.store.finish_round_with(&last.id, RoundStatus::Done, None, Vec::new(), RoundOutcome::default(), since).unwrap();
    let follow = s.store.track_session(NewFollowUp { session: "api".into(), ..NewFollowUp::default() }, now).unwrap().unwrap();
    s.store.queue_followup(&follow.id, FollowUpEvent::Finished, "reply:1", true, now).unwrap();
    s.gate.add_permits(10);
    let (handle, dispatcher) = Dispatcher::new(s.store.clone(), s.host.clone());
    handle.request(RoundTrigger::Owner);
    tokio::spawn(dispatcher.run());

    assert_eq!(s.calls.recv().await, Some((RoundTrigger::Owner, Some(since), None)));
    let origin = RoundOrigin::SessionFollowUp { followup: follow.id, session: "api".into(), event: FollowUpEvent::Finished };
    assert_eq!(s.calls.recv().await, Some((RoundTrigger::Manual, None, Some(origin))));
    no_more_calls(&mut s.calls).await;
    assert!(s.store.followups().unwrap().is_empty(), "a rodada que terminou encerra o acompanhamento");
    let news = s.store.last_news_round().unwrap().unwrap();
    assert_eq!(news.trigger, RoundTrigger::Owner);
}
