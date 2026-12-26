use chrono::{DateTime, Duration, Utc};
use hangar_scheduled_tasks::webhook::{Coalesce, Encoding, Filter, FilterValue, Notice, Op, Signature, Source, Trigger};
use hangar_scheduled_tasks::{Arrival, Attempt, Dropped, Endpoint, Outcome, Schedule, Status, Store, Target, Task, TaskInput, Visibility};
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
    }
}
fn input(trigger: Trigger) -> TaskInput {
    TaskInput {
        name: "CI".into(),
        prompt: "Investigue {{body.link}}".into(),
        enabled: true,
        schedule: Schedule::Webhook(trigger),
        target: Target::New { launch: json!({"cwd": "/project"}), worktree: false, base: None },
        visibility: Visibility::Visible,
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
        let outcome = Outcome { status, error: None, session: Some("ci".into()), disable: false };
        assert!(self.store.finish(attempt, outcome, now).unwrap());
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
