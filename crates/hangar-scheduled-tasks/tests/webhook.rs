use chrono::{DateTime, Duration, Utc};
use hangar_scheduled_tasks::webhook::{Coalesce, Encoding, Filter, FilterValue, Notice, Op, Signature, Source, Trigger};
use hangar_scheduled_tasks::{Arrival, Attempt, CardFields, Dropped, Endpoint, Outcome, Schedule, Status, Store, Target, Task, TaskInput, Visibility};
use ring::hmac;
use serde_json::json;

fn at(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}
fn start() -> DateTime<Utc> {
    at("2026-12-26T12:00:00Z")
}
fn minutes(minutes: i64) -> DateTime<Utc> {
    start() + Duration::minutes(minutes)
}

fn trigger() -> Trigger {
    Trigger {
        source: Source::Github,
        signature: Some(Signature { header: "x-hub-signature-256".into(), prefix: "sha256=".into(), encoding: Encoding::Hex }),
        filters: vec![Filter { path: "body.result".into(), op: Op::Eq, value: Some(FilterValue::One("failure".into())) }],
        coalesce: Some(Coalesce { key: "body.sha".into(), minutes: 2 }),
        replay_key: Some("headers.x-github-delivery".into()),
        continue_by: None,
    }
}
fn input(trigger: Trigger) -> TaskInput {
    TaskInput {
        name: "CI".into(),
        prompt: "Investigue {{body.link}}".into(),
        enabled: true,
        schedule: Schedule::Webhook(trigger),
        target: Target::New { launch: json!({"cwd": "/project"}), worktree: false, base: None, session_name: None },
        visibility: Visibility::Visible,
        card: Default::default(),
    }
}
/// O segredo "cifrado" do teste é o próprio texto: a cifra é de quem chama.
fn endpoint(secret: &str) -> Endpoint {
    Endpoint { token_hash: "a".repeat(64), secret: secret.as_bytes().to_vec() }
}
fn unseal(sealed: &[u8]) -> Option<Vec<u8>> {
    Some(sealed.to_vec())
}

struct Fixture {
    _dir: tempfile::TempDir,
    store: Store,
    task: Task,
}
impl Fixture {
    fn new(trigger: Trigger) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("tasks.sqlite")).unwrap();
        let task = store.create_task(input(trigger), None, None, Some(("t1", &endpoint("segredo"))), start(), &Utc).unwrap();
        Self { _dir: dir, store, task }
    }
    fn arrive(&self, delivery: &str, sha: &str, result: &str, now: DateTime<Utc>) -> bool {
        self.store.accept(&[signed(&self.task.id, "segredo", delivery, sha, result, now)], &unseal, now).unwrap()
    }
    fn next(&self) -> Option<DateTime<Utc>> {
        self.store.get(&self.task.id).unwrap().next_run_at.as_deref().map(at)
    }
    fn reserve(&self, now: DateTime<Utc>) -> Attempt {
        self.store.reserve(&self.task.id, now, &Utc, false).unwrap()
    }
    fn finish(&self, attempt: &Attempt, status: Status, now: DateTime<Utc>) {
        self.finish_in(attempt, status, None, now);
    }
    /// `conversation`: a que recebeu o pedido.
    fn finish_in(&self, attempt: &Attempt, status: Status, conversation: Option<Target>, now: DateTime<Utc>) {
        let outcome = Outcome { status, error: None, session: Some("ci".into()), disable: false, conversation };
        assert!(self.store.finish(attempt, outcome, now).unwrap());
    }
    /// O aviso com este `sha`, já reservado.
    fn run(&self, delivery: &str, sha: &str, now: DateTime<Utc>) -> Attempt {
        assert!(self.arrive(delivery, sha, "failure", now));
        self.reserve(now)
    }
    /// Do mais novo ao mais antigo.
    fn rows(&self) -> Vec<(String, Option<String>)> {
        self.store.deliveries(&self.task.id).unwrap().into_iter().map(|row| (row.outcome, row.reason)).collect()
    }
}
fn row(outcome: &str, reason: Option<&str>) -> (String, Option<String>) {
    (outcome.into(), reason.map(Into::into))
}

fn signed(task: &str, secret: &str, delivery: &str, sha: &str, result: &str, now: DateTime<Utc>) -> Arrival {
    let body = json!({"result": result, "sha": sha, "link": format!("https://ci/{delivery}")}).to_string().into_bytes();
    let tag = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes()), &body);
    let digest: String = tag.as_ref().iter().map(|byte| format!("{byte:02x}")).collect();
    Arrival {
        task_id: task.into(),
        received_at: now,
        fingerprint: format!("{delivery}-{}", now.timestamp()),
        notice: Some(Notice {
            query: String::new(),
            headers: vec![("x-hub-signature-256".into(), format!("sha256={digest}")), ("x-github-delivery".into(), delivery.into())],
            body,
        }),
    }
}

#[test]
fn repeated_notices_join_into_one_run_with_the_newest_content() {
    let f = Fixture::new(trigger());
    assert_eq!(f.next(), None, "sem aviso não há hora marcada");
    assert!(f.arrive("d1", "abc", "failure", start()));
    assert!(!f.arrive("d2", "abc", "failure", minutes(1)));
    assert_eq!(f.next(), Some(minutes(2)));
    assert!(f.store.reserve("t1", minutes(1), &Utc, false).is_err(), "a janela ainda não fechou");
    let attempt = f.reserve(minutes(2));
    assert!(attempt.task.input.prompt.contains("https://ci/d2"));
    assert_eq!(f.store.get("t1").unwrap().input.prompt, "Investigue {{body.link}}", "o modelo gravado não muda");
    f.finish(&attempt, Status::Sent, minutes(2));
    assert_eq!(f.rows(), [row("ignored", Some("coalesced")), row("sent", None)]);
    assert_eq!(f.next(), None);
}

#[test]
fn what_does_not_match_is_recorded_and_opens_nothing() {
    let f = Fixture::new(trigger());
    assert!(!f.arrive("d1", "abc", "success", start()));
    let forged = signed("t1", "outro", "d2", "abc", "failure", start());
    assert!(!f.store.accept(&[forged], &unseal, start()).unwrap());
    let sealed = Arrival { notice: None, ..signed("t1", "segredo", "d3", "abc", "failure", start()) };
    assert!(!f.store.accept(&[sealed], &unseal, start()).unwrap());
    assert_eq!(f.rows(), [row("lost", Some("unreadable")), row("ignored", Some("signature")), row("ignored", Some("filter"))]);
    assert_eq!(f.next(), None);
}

#[test]
fn an_unsigned_flood_does_not_push_the_real_notices_out() {
    let f = Fixture::new(trigger());
    f.arrive("d1", "abc", "failure", start());
    for n in 0..150 {
        f.store.accept(&[signed("t1", "outro", &format!("x{n}"), "abc", "failure", start())], &unseal, start()).unwrap();
    }
    let rows = f.rows();
    assert_eq!(rows.iter().filter(|(_, reason)| reason.as_deref() == Some("signature")).count(), 20);
    assert!(rows.contains(&row("waiting", None)));
}

/// O serviço reentrega o que não foi confirmado; o remetente reenvia com o mesmo id.
#[test]
fn the_same_notice_runs_once_unless_its_run_failed_for_good() {
    let f = Fixture::new(Trigger { coalesce: None, ..trigger() });
    let first = signed("t1", "segredo", "d1", "abc", "failure", start());
    assert!(f.store.accept(std::slice::from_ref(&first), &unseal, start()).unwrap());
    assert!(!f.store.accept(std::slice::from_ref(&first), &unseal, start()).unwrap());
    assert_eq!(f.rows().len(), 1, "a reentrega do serviço não vira linha");
    assert!(!f.arrive("d1", "abc", "failure", minutes(1)));
    assert_eq!(f.rows()[0], row("ignored", Some("duplicate")));

    let mut now = minutes(1);
    for wait in [1, 5, 15] {
        let attempt = f.reserve(now);
        f.finish(&attempt, Status::Failed, now);
        now += Duration::minutes(wait);
        assert_eq!(f.next(), Some(now), "as tentativas são do aviso");
    }
    let last = f.reserve(now);
    f.finish(&last, Status::Failed, now);
    assert_eq!(f.next(), None);
    assert!(f.arrive("d1", "abc", "failure", now), "o reenvio recupera o aviso que falhou de vez");
}

#[test]
fn an_ignored_notice_can_be_sent_again_after_the_filter_changes() {
    let f = Fixture::new(Trigger { coalesce: None, ..trigger() });
    assert!(!f.arrive("d1", "abc", "timed_out", start()));
    let open = Trigger { coalesce: None, filters: vec![], ..trigger() };
    f.store.update("t1", input(open), true, f.task.revision, start(), &Utc).unwrap();
    assert!(f.arrive("d1", "abc", "timed_out", minutes(1)));
}

#[test]
fn the_queue_runs_one_at_a_time_and_waits_past_the_hourly_limit() {
    let f = Fixture::new(Trigger { coalesce: None, ..trigger() });
    for n in 0..11 {
        f.arrive(&format!("d{n}"), "abc", "failure", start());
    }
    let first = f.reserve(start());
    assert_eq!(f.store.reserve("t1", start(), &Utc, false).unwrap_err().status, 409);
    assert!(first.task.input.prompt.contains("https://ci/d0"));
    f.finish(&first, Status::Sent, start());
    for _ in 1..10 {
        let attempt = f.reserve(start());
        f.finish(&attempt, Status::Sent, start());
    }
    assert_eq!(f.next(), Some(minutes(60)), "a décima primeira espera, não se perde");
    let attempt = f.reserve(minutes(60));
    assert!(attempt.task.input.prompt.contains("https://ci/d10"));
}

#[test]
fn a_full_queue_records_what_it_refuses() {
    let f = Fixture::new(Trigger { coalesce: None, ..trigger() });
    for n in 0..101 {
        f.arrive(&format!("d{n}"), "abc", "failure", start());
    }
    assert_eq!(f.rows()[0], row("ignored", Some("queue_full")));
}

#[test]
fn turning_off_drops_the_queue_and_turning_on_does_not_bring_it_back() {
    let f = Fixture::new(trigger());
    f.arrive("d1", "abc", "failure", start());
    let off = f.store.set_enabled("t1", false, f.task.revision, start(), &Utc).unwrap();
    assert_eq!((off.next_run_at, f.rows()), (None, vec![row("ignored", Some("disabled"))]));
    assert!(!f.arrive("d2", "abc", "failure", start()));
    let on = f.store.set_enabled("t1", true, off.revision, start(), &Utc).unwrap();
    assert_eq!(on.next_run_at, None);
    assert!(f.arrive("d1", "abc", "failure", minutes(1)), "o descartado pode ser reenviado");
}

#[test]
fn editing_keeps_the_queue_and_leaving_the_webhook_forgets_it() {
    let f = Fixture::new(trigger());
    f.arrive("d1", "abc", "failure", start());
    let renamed = TaskInput { name: "Outro".into(), ..input(trigger()) };
    let edited = f.store.update("t1", renamed, true, f.task.revision, start(), &Utc).unwrap();
    assert_eq!(edited.next_run_at.as_deref().map(at), Some(minutes(2)));
    let interval = TaskInput { schedule: Schedule::Interval { minutes: 5 }, ..input(trigger()) };
    let edited = f.store.update("t1", interval, true, edited.revision, start(), &Utc).unwrap();
    assert_eq!(edited.next_run_at.as_deref().map(at), Some(minutes(5)));
    assert!(f.store.endpoints().unwrap().is_empty());
    let back = f.store.update("t1", input(trigger()), true, edited.revision, start(), &Utc).unwrap_err();
    assert_eq!(back.code, "scheduled_webhook_no_endpoint");
    f.store.update_task("t1", input(trigger()), true, edited.revision, Some(&endpoint("novo")), start(), &Utc).unwrap();
}

#[test]
fn a_restart_keeps_the_queue_and_marks_the_running_one_uncertain() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    let store = Store::open(&path).unwrap();
    let alone = Trigger { coalesce: None, ..trigger() };
    store.create_task(input(alone), None, None, Some(("t1", &endpoint("segredo"))), start(), &Utc).unwrap();
    for delivery in ["d1", "d2"] {
        store.accept(&[signed("t1", "segredo", delivery, "abc", "failure", start())], &unseal, start()).unwrap();
    }
    store.reserve("t1", start(), &Utc, false).unwrap();
    drop(store);
    let store = Store::open(&path).unwrap();
    store.recover(start()).unwrap();
    let outcomes: Vec<_> = store.deliveries("t1").unwrap().into_iter().map(|row| row.outcome).collect();
    assert_eq!(outcomes, ["waiting", "uncertain"]);
    assert!(store.reserve("t1", start(), &Utc, false).unwrap().task.input.prompt.contains("https://ci/d2"));
}

#[test]
fn run_now_uses_the_last_accepted_notice_and_leaves_the_queue_alone() {
    let f = Fixture::new(Trigger { coalesce: None, ..trigger() });
    assert_eq!(f.store.reserve("t1", start(), &Utc, true).unwrap_err().code, "scheduled_webhook_no_delivery");
    f.arrive("d1", "abc", "failure", start());
    let attempt = f.reserve(start());
    f.finish(&attempt, Status::Sent, start());
    let again = f.store.reserve("t1", minutes(1), &Utc, true).unwrap();
    assert!(again.manual && again.task.input.prompt.contains("https://ci/d1"));
    f.finish(&again, Status::Failed, minutes(1));
    assert_eq!((f.next(), f.rows()), (None, vec![row("sent", None)]));
}

#[test]
fn the_old_secret_only_opens_what_arrived_before_the_change() {
    let f = Fixture::new(Trigger { coalesce: None, ..trigger() });
    f.store.rotate_endpoint("t1", &endpoint("novo"), minutes(10)).unwrap();
    assert!(f.store.accept(&[signed("t1", "segredo", "d1", "abc", "failure", minutes(9))], &unseal, minutes(11)).unwrap());
    assert!(!f.store.accept(&[signed("t1", "segredo", "d2", "abc", "failure", minutes(11))], &unseal, minutes(11)).unwrap());
    assert!(f.store.accept(&[signed("t1", "novo", "d3", "abc", "failure", minutes(11))], &unseal, minutes(11)).unwrap());
}

#[test]
fn what_the_service_dropped_shows_only_the_difference() {
    let f = Fixture::new(trigger());
    let totals = |expired: u64| Dropped::from([("expired".to_owned(), expired), ("too_large".to_owned(), 0)]);
    assert!(f.store.note_dropped("t1", &totals(3), start()).unwrap());
    assert!(!f.store.note_dropped("t1", &totals(3), start()).unwrap());
    assert!(f.store.note_dropped("t1", &totals(5), start()).unwrap());
    assert!(f.store.note_dropped("t1", &totals(1), start()).unwrap(), "endereço recriado recomeça a conta");
    let counts: Vec<_> = f.store.deliveries("t1").unwrap().into_iter().map(|row| (row.reason.unwrap(), row.count)).collect();
    assert_eq!(counts, [("expired".to_owned(), 6)], "uma linha por motivo, com a soma");
}

#[test]
fn deleting_the_task_deletes_its_address_and_its_notices() {
    let f = Fixture::new(trigger());
    f.arrive("d1", "abc", "failure", start());
    f.store.delete("t1", f.task.revision).unwrap();
    assert!(f.store.endpoints().unwrap().is_empty());
    assert!(!f.store.accept(&[signed("t1", "segredo", "d2", "abc", "failure", start())], &unseal, start()).unwrap());
}

#[test]
fn a_webhook_task_needs_its_address_and_valid_conditions() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("tasks.sqlite")).unwrap();
    assert_eq!(store.create(input(trigger()), start(), &Utc).unwrap_err().code, "scheduled_webhook_no_endpoint");
    let broken = Trigger { filters: vec![Filter { path: "corpo.x".into(), op: Op::Exists, value: None }], ..trigger() };
    assert_eq!(store.create_task(input(broken), None, None, Some(("t2", &endpoint("s"))), start(), &Utc).unwrap_err().status, 400);
}

/// O GitHub avisa de todo workflow, e quem só tem o endereço também manda: nada disso apaga o último aviso que valeu.
#[test]
fn filtered_notices_do_not_push_out_the_last_accepted_one() {
    let f = Fixture::new(Trigger { coalesce: None, ..trigger() });
    f.arrive("d1", "abc", "failure", start());
    let attempt = f.reserve(start());
    f.finish(&attempt, Status::Sent, start());
    for n in 0..150 {
        f.arrive(&format!("x{n}"), "abc", "success", minutes(120));
    }
    let again = f.store.reserve("t1", minutes(121), &Utc, true).unwrap();
    assert!(again.task.input.prompt.contains("https://ci/d1"));
    assert!(f.store.endpoints().unwrap()[0].last_at.is_some());
}

/// Desligar a tarefa descarta o que esperava, mas ele ainda é o último aviso aceito para o "Executar agora".
#[test]
fn filtered_notices_do_not_push_out_the_one_discarded_by_turning_the_task_off() {
    let f = Fixture::new(Trigger { coalesce: None, ..trigger() });
    f.arrive("d1", "abc", "failure", start());
    let attempt = f.reserve(start());
    f.finish(&attempt, Status::Sent, start());
    f.arrive("d2", "abc", "failure", minutes(1));
    let revision = f.store.get("t1").unwrap().revision;
    let off = f.store.set_enabled("t1", false, revision, minutes(2), &Utc).unwrap();
    f.store.set_enabled("t1", true, off.revision, minutes(3), &Utc).unwrap();
    for n in 0..150 {
        f.arrive(&format!("x{n}"), "abc", "success", minutes(120));
    }
    assert!(f.store.reserve("t1", minutes(121), &Utc, true).unwrap().task.input.prompt.contains("https://ci/d2"));
}

#[test]
fn the_content_of_a_finished_notice_expires_without_another_one_arriving() {
    let f = Fixture::new(Trigger { coalesce: None, ..trigger() });
    f.arrive("d1", "abc", "failure", start());
    let attempt = f.reserve(start());
    f.finish(&attempt, Status::Sent, start());
    f.store.expire_notices(start() + Duration::days(8)).unwrap();
    // No próprio dia, para provar que o conteúdo saiu, e não só que o prazo passou.
    assert_eq!(f.store.reserve("t1", start(), &Utc, true).unwrap_err().code, "scheduled_webhook_no_delivery");
}

#[test]
fn an_old_notice_is_not_run_by_hand() {
    let f = Fixture::new(Trigger { coalesce: None, ..trigger() });
    f.arrive("d1", "abc", "failure", start());
    let attempt = f.reserve(start());
    f.finish(&attempt, Status::Sent, start());
    let late = start() + Duration::days(8);
    assert_eq!(f.store.reserve("t1", late, &Utc, true).unwrap_err().code, "scheduled_webhook_no_delivery");
}

#[test]
fn changing_the_trigger_during_a_run_keeps_the_new_time() {
    let f = Fixture::new(Trigger { coalesce: None, ..trigger() });
    f.arrive("d1", "abc", "failure", start());
    let attempt = f.reserve(start());
    let once = TaskInput { schedule: Schedule::Once { at: "2026-12-27T09:00:00Z".into() }, ..input(trigger()) };
    f.store.update("t1", once, true, f.task.revision, start(), &Utc).unwrap();
    f.finish(&attempt, Status::Failed, start());
    assert_eq!(f.next(), Some(at("2026-12-27T09:00:00Z")));
}

/// O GitLab manda o segredo num cabeçalho: a condição vale, e o valor não fica gravado nem aparece.
#[test]
fn a_condition_on_a_secret_header_matches_and_stays_hidden() {
    let condition = Filter { path: "headers.x-gitlab-token".into(), op: Op::Eq, value: Some(FilterValue::One("valor-secreto".into())) };
    let f = Fixture::new(Trigger { signature: None, coalesce: None, filters: vec![condition], ..trigger() });
    let sent = |delivery: &str, token: &str| {
        let mut arrival = signed("t1", "segredo", delivery, "abc", "failure", start());
        arrival.notice.as_mut().unwrap().headers.push(("x-gitlab-token".into(), token.into()));
        f.store.accept(&[arrival], &unseal, start()).unwrap()
    };
    assert!(!sent("d1", "outro"));
    assert!(sent("d2", "valor-secreto"));
    let rows = f.store.deliveries("t1").unwrap();
    assert!(!rows[1].detail.as_deref().unwrap().contains("valor-secreto"), "{rows:?}");
}

fn by_sha() -> Trigger {
    Trigger { coalesce: None, continue_by: Some("body.sha".into()), ..trigger() }
}
fn conversation(name: &str) -> Target {
    Target::Session { name: name.into(), session_key: Some(format!("chave-{name}")), conversation: Some(format!("conversa-{name}")) }
}

#[test]
fn notices_with_the_same_value_follow_the_conversation_the_first_one_opened() {
    let f = Fixture::new(by_sha());
    let first = f.run("d1", "abc", start());
    assert_eq!(first.linked, None);
    assert!(f.arrive("d2", "abc", "failure", start()));
    assert_eq!(f.store.reserve("t1", start(), &Utc, false).unwrap_err().status, 409, "o segundo espera a conversa do primeiro");
    f.finish_in(&first, Status::Sent, Some(conversation("video")), start());

    let second = f.reserve(start());
    assert_eq!(second.linked, Some(conversation("video")));
    f.finish_in(&second, Status::Sent, Some(conversation("video-2")), start());
    let other = f.run("d3", "def", start());
    assert_eq!(other.linked, None, "outro valor abre a dele");
    f.finish_in(&other, Status::Sent, Some(conversation("outro")), start());

    let third = f.run("d4", "abc", start());
    assert_eq!(third.linked, Some(conversation("video-2")), "o vínculo passa para a última vida");
    f.finish(&third, Status::Failed, start());
    assert_eq!(f.reserve(minutes(1)).linked, Some(conversation("video-2")), "a falha sem conversa não solta o vínculo");
}

#[test]
fn an_uncertain_run_still_leaves_its_conversation_linked() {
    let f = Fixture::new(by_sha());
    let first = f.run("d1", "abc", start());
    f.finish_in(&first, Status::Uncertain, Some(conversation("video")), start());
    assert_eq!(f.run("d2", "abc", minutes(1)).linked, Some(conversation("video")));
}

#[test]
fn a_notice_without_the_value_opens_its_own_conversation() {
    let f = Fixture::new(Trigger { continue_by: Some("body.missing".into()), ..by_sha() });
    for delivery in ["d1", "d2"] {
        let attempt = f.run(delivery, "abc", start());
        assert_eq!(attempt.linked, None);
        f.finish_in(&attempt, Status::Sent, Some(conversation("video")), start());
    }
}

#[test]
fn the_links_leave_with_the_task_or_with_its_webhook() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("tasks.sqlite")).unwrap();
    let create = || store.create_task(input(by_sha()), None, None, Some(("t1", &endpoint("segredo"))), start(), &Utc).unwrap();
    let linked = |delivery: &str| {
        store.accept(&[signed("t1", "segredo", delivery, "abc", "failure", start())], &unseal, start()).unwrap();
        let attempt = store.reserve("t1", start(), &Utc, false).unwrap();
        let outcome = Outcome { status: Status::Sent, error: None, session: None, disable: false, conversation: Some(conversation("video")) };
        store.finish(&attempt, outcome, start()).unwrap();
        attempt.linked
    };
    create();
    assert_eq!(linked("d1"), None);
    assert_eq!(linked("d2"), Some(conversation("video")));
    store.delete("t1", store.get("t1").unwrap().revision).unwrap();

    let task = create();
    assert_eq!(linked("d3"), None, "a tarefa apagada leva os vínculos");
    let interval = TaskInput { schedule: Schedule::Interval { minutes: 5 }, ..input(by_sha()) };
    let edited = store.update("t1", interval, true, task.revision, start(), &Utc).unwrap();
    store.update_task("t1", input(by_sha()), true, edited.revision, Some(&endpoint("segredo")), start(), &Utc).unwrap();
    assert_eq!(linked("d4"), None, "a troca de gatilho também");
}

/// A conversa ainda trabalha no aviso anterior: esperar não é falha.
#[test]
fn a_notice_that_waits_for_its_conversation_spends_no_retry_and_no_quota() {
    let f = Fixture::new(by_sha());
    let first = f.run("d1", "abc", start());
    f.finish_in(&first, Status::Sent, Some(conversation("video")), start());
    let waiting = f.run("d2", "abc", start());
    for minute in 0..30 {
        let attempt = if minute == 0 { waiting.clone() } else { f.reserve(minutes(minute)) };
        f.finish(&attempt, Status::Skipped, minutes(minute));
        assert_eq!((f.next(), f.rows()[0].clone()), (Some(minutes(minute + 1)), row("waiting", None)));
    }
    let attempt = f.reserve(minutes(30));
    assert_eq!(attempt.linked, Some(conversation("video")));
    f.finish(&attempt, Status::Failed, minutes(30));
    assert_eq!(f.next(), Some(minutes(31)), "a primeira falha ainda tem a primeira espera");
}

/// A janela de juntar do primeiro fechou quando ele saiu: esperar a conversa não a reabre.
#[test]
fn a_waiting_notice_is_not_replaced_by_the_next_one() {
    let f = Fixture::new(Trigger { continue_by: Some("body.sha".into()), ..trigger() });
    assert!(f.arrive("d1", "abc", "failure", start()));
    let first = f.reserve(minutes(2));
    f.finish(&first, Status::Skipped, minutes(2));
    assert!(f.arrive("d2", "abc", "failure", minutes(2) + Duration::seconds(30)), "abre a janela dele");
    assert_eq!(f.rows(), [row("waiting", None), row("waiting", None)]);
    let again = f.reserve(minutes(3));
    assert!(again.task.input.prompt.contains("https://ci/d1"));
}

#[test]
fn changing_how_the_conversation_opens_drops_the_links() {
    let f = Fixture::new(by_sha());
    let edit = |target: Target| {
        let revision = f.store.get("t1").unwrap().revision;
        f.store.update("t1", TaskInput { target, ..input(by_sha()) }, false, revision, start(), &Utc).unwrap();
    };
    let new = |cwd: &str, name: Option<&str>| Target::New { launch: json!({"cwd": cwd}), worktree: false, base: None, session_name: name.map(Into::into) };
    let first = f.run("d1", "abc", start());
    f.finish_in(&first, Status::Sent, Some(conversation("video")), start());
    edit(new("/project", Some("video-{{body.sha}}")));
    let second = f.run("d2", "abc", start());
    assert_eq!(second.linked, Some(conversation("video")), "o nome não muda como ela abre");
    edit(new("/outro", None));
    f.finish_in(&second, Status::Sent, Some(conversation("video")), start());
    let third = f.run("d3", "abc", start());
    assert_eq!(third.linked, None, "nem o resultado da execução que já corria religa a antiga");
}

#[test]
fn a_continue_by_that_is_not_a_field_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("tasks.sqlite")).unwrap();
    let broken = Trigger { continue_by: Some("id do vídeo".into()), ..trigger() };
    let error = store.create_task(input(broken), None, None, Some(("t1", &endpoint("s"))), start(), &Utc).unwrap_err();
    assert_eq!((error.status, error.message.contains("continue_by")), (400, true));
}

/// Uma sessão que já existe já recebe todos: o campo ali não faria nada, e calado enganaria quem o pediu.
#[test]
fn a_continue_by_with_an_existing_session_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("tasks.sqlite")).unwrap();
    let to_session = |trigger: Trigger| TaskInput { target: conversation("video"), ..input(trigger) };
    let error = store.create_task(to_session(by_sha()), None, None, Some(("t1", &endpoint("s"))), start(), &Utc).unwrap_err();
    assert_eq!((error.status, error.message.contains("continue_by")), (400, true));

    let task = store.create_task(input(by_sha()), None, None, Some(("t1", &endpoint("s"))), start(), &Utc).unwrap();
    assert_eq!(store.update("t1", to_session(by_sha()), false, task.revision, start(), &Utc).unwrap_err().status, 400);
    store.update("t1", to_session(trigger()), false, task.revision, start(), &Utc).unwrap();
}

/// Quem envia só mostra a conversa oculta quando a falha é a última.
#[test]
fn the_run_knows_if_the_notice_still_has_a_retry() {
    let f = Fixture::new(by_sha());
    let (mut now, mut attempt, mut left) = (start(), f.run("d1", "abc", start()), Vec::new());
    loop {
        left.push(attempt.retries_left);
        f.finish(&attempt, Status::Failed, now);
        let Some(next) = f.next() else { break };
        now = next;
        attempt = f.reserve(now);
    }
    assert_eq!(left, [true, true, true, false]);
    assert!(!f.store.reserve("t1", minutes(60), &Utc, true).unwrap().retries_left, "a manual não volta sozinha");
}

/// O valor vem da internet: só o nome saneado chega à abertura.
#[test]
fn the_conversation_name_comes_from_the_notice_and_is_sanitized() {
    let named = |template: &str, sha: &str| {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("tasks.sqlite")).unwrap();
        let target = Target::New { launch: json!({"cwd": "/project"}), worktree: false, base: None, session_name: Some(template.into()) };
        let input = TaskInput { target, ..input(by_sha()) };
        store.create_task(input, None, None, Some(("t1", &endpoint("segredo"))), start(), &Utc).unwrap();
        store.accept(&[signed("t1", "segredo", "d1", sha, "failure", start())], &unseal, start()).unwrap();
        store.reserve("t1", start(), &Utc, false).unwrap().session_name
    };
    assert_eq!(named("video-{{body.sha}}", "Abc 12"), "video-abc-12");
    let hostile = named("video-{{body.sha}}", "../../etc; rm -rf ~\n[de: outra]");
    assert!(hostile.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')), "{hostile}");
    assert!(named("video-{{body.sha}}", &"x".repeat(5_000)).len() <= 64);
    assert_eq!(named("{{body.missing}}", "abc"), "ci", "sem nada que sobre, vale o nome da tarefa");
}

/// O cartão da conversa: a etapa e o título do aviso, a chave só para o agente.
#[test]
fn the_card_of_a_notice_has_its_step_and_title_and_never_the_key() {
    let run = |card: CardFields| {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("tasks.sqlite")).unwrap();
        let prompt = "Chamada do painel: {{body.sha}}. Chave: {{body.key}}.";
        let input = TaskInput { prompt: prompt.into(), card, ..input(by_sha()) };
        store.create_task(input, None, None, Some(("t1", &endpoint("segredo"))), start(), &Utc).unwrap();
        let body = json!({"result": "failure", "sha": "abc", "key": "chave-de-teste", "step": "Fazer o vídeo", "title": "Qual a\ndiferença"}).to_string().into_bytes();
        let tag = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, b"segredo"), &body);
        let digest: String = tag.as_ref().iter().map(|byte| format!("{byte:02x}")).collect();
        let notice = Notice { query: String::new(), headers: vec![("x-hub-signature-256".into(), format!("sha256={digest}"))], body };
        store.accept(&[Arrival { task_id: "t1".into(), received_at: start(), fingerprint: "f1".into(), notice: Some(notice) }], &unseal, start()).unwrap();
        store.reserve("t1", start(), &Utc, false).unwrap()
    };
    let attempt = run(CardFields { step: Some("{{body.step}}".into()), title: Some("{{body.title}}".into()) });
    assert!(attempt.task.input.prompt.contains("chave-de-teste"), "o agente recebe a chave");
    let sent = &attempt.card;
    assert!(!sent.shown.contains("chave-de-teste") && !sent.shown.contains("aviso-"), "{}", sent.shown);
    assert!(attempt.task.input.prompt.contains(&format!("<{}>", sent.tag.as_deref().unwrap())));
    let card = &sent.card;
    assert_eq!((card.name.as_str(), card.source.as_str(), &card.schedule), ("CI", "webhook", &None));
    assert_eq!((card.step.as_deref(), card.title.as_str()), (Some("Fazer o vídeo"), "Qual a diferença"));
    assert_eq!(card.sent_at, start().timestamp() as f64);
    let plain = run(CardFields { step: Some("{{body.none}}".into()), title: None }).card.card;
    assert_eq!((plain.step, plain.title.as_str()), (None, "Chamada do painel: abc."));
}
