//! O acompanhamento das sessões que o Assistente abriu ou acionou, no banco.
use chrono::{DateTime, Duration, TimeZone, Utc};
use hangar_api::assistant::{CardBody, CardState, DoneAction, FollowUpEvent, MessageKind, RoundTrigger, Settings};
use hangar_assistant::{
    FOLLOWUP_MAX_AGE_SECS, FOLLOWUP_RESUMES_MAX, FollowUp, JournalKind, JournalRecord, JournalStatus, NewFollowUp, Store,
};
use serde_json::json;

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 21, 10, 0, 0).unwrap()
}

struct Setup {
    _dir: tempfile::TempDir,
    store: Store,
}

fn setup(enabled: bool) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("assistant.sqlite3")).unwrap();
    store.save_settings(Settings { enabled, beta: true, ..Settings::default() }, now()).unwrap();
    Setup { _dir: dir, store }
}

fn waiting(store: &Store) -> String {
    let record = JournalRecord {
        kind: Some(JournalKind::SessionOpen),
        status: Some(JournalStatus::WaitingSession),
        target: Some("pedido".into()),
        owner_request: Some("abre e depois manda testar".into()),
        ..JournalRecord::default()
    };
    store.record_journal(record, now()).unwrap().id
}

fn track(store: &Store, journal: &str) -> FollowUp {
    let new = NewFollowUp { session: "api".into(), journal_id: Some(journal.into()), opened: true, ..NewFollowUp::default() };
    store.track_session(new, now()).unwrap().expect("ligado acompanha")
}

#[test]
fn a_new_order_restarts_the_count_and_closes_the_previous_item() {
    let s = setup(true);
    let (first, second) = (waiting(&s.store), waiting(&s.store));
    let old = track(&s.store, &first);
    assert_eq!(s.store.journal_entry(&first).unwrap().target.as_deref(), Some("api"), "o alvo real, não o nome pedido");
    for _ in 0..FOLLOWUP_RESUMES_MAX {
        assert!(s.store.use_followup_resume(&old.id).unwrap());
    }
    assert!(!s.store.use_followup_resume(&old.id).unwrap(), "o limite é por ordem do dono");

    let new = track(&s.store, &second);
    assert!(s.store.use_followup_resume(&new.id).unwrap());
    assert_eq!(s.store.followups().unwrap().len(), 1);
    assert_eq!(s.store.journal_entry(&first).unwrap().status, JournalStatus::Done);
    assert_eq!(s.store.journal_entry(&second).unwrap().status, JournalStatus::WaitingSession);
}

#[test]
fn a_failed_round_waits_and_gives_up_after_three_tries() {
    let s = setup(true);
    let journal = waiting(&s.store);
    let follow = track(&s.store, &journal);
    assert!(s.store.next_followup(now()).unwrap().is_none(), "ainda observada");
    assert!(s.store.queue_followup(&follow.id, FollowUpEvent::Finished, "reply:1", true, now()).unwrap());

    let mut at = now();
    for wait in [10, 30] {
        let served = s.store.next_followup(at).unwrap().expect("na fila");
        assert!(!served.last_try());
        s.store.settle_followup(&served, false, at).unwrap();
        assert!(s.store.next_followup(at).unwrap().is_none(), "espera antes de repetir");
        at += Duration::minutes(wait);
    }
    let served = s.store.next_followup(at).unwrap().expect("a terceira tentativa");
    assert!(served.last_try());
    s.store.settle_followup(&served, false, at).unwrap();
    assert!(s.store.followups().unwrap().is_empty());
    assert_eq!(s.store.journal_entry(&journal).unwrap().status, JournalStatus::Failed);
}

#[test]
fn a_question_keeps_the_session_followed_and_the_end_closes_the_item() {
    let s = setup(true);
    let journal = waiting(&s.store);
    let follow = track(&s.store, &journal);
    s.store.queue_followup(&follow.id, FollowUpEvent::Question, "ask:q1", true, now()).unwrap();
    s.store.settle_followup(&s.store.next_followup(now()).unwrap().unwrap(), true, now()).unwrap();
    let kept = s.store.followup(&follow.id).unwrap().expect("a sessão ainda pode voltar ao trabalho");
    assert_eq!((kept.event, kept.event_key.as_deref()), (None, Some("ask:q1")), "a mesma pergunta não pede outra rodada");

    s.store.queue_followup(&follow.id, FollowUpEvent::Finished, "reply:2", true, now()).unwrap();
    s.store.settle_followup(&s.store.next_followup(now()).unwrap().unwrap(), true, now()).unwrap();
    assert!(s.store.followup(&follow.id).unwrap().is_none());
    assert_eq!(s.store.journal_entry(&journal).unwrap().status, JournalStatus::Done);
}

#[test]
fn a_direct_message_sends_the_session_back_to_the_watch() {
    let s = setup(true);
    let journal = waiting(&s.store);
    let follow = track(&s.store, &journal);
    s.store.queue_followup(&follow.id, FollowUpEvent::Finished, "reply:1", true, now()).unwrap();
    let served = s.store.next_followup(now()).unwrap().unwrap();
    assert!(s.store.use_followup_resume(&follow.id).unwrap());
    s.store.followup_resumed(&follow.id, 1.0, now()).unwrap();
    s.store.settle_followup(&served, true, now()).unwrap();

    let kept = s.store.followup(&follow.id).unwrap().expect("o fim da rodada não encerra o que voltou a trabalhar");
    assert_eq!((kept.event, kept.base_reply, kept.resumes), (None, Some(1.0), 1));
    assert_eq!(s.store.journal_entry(&journal).unwrap().status, JournalStatus::WaitingSession);
}

#[test]
fn an_unproven_turn_has_no_direct_message() {
    let s = setup(true);
    let follow = track(&s.store, &waiting(&s.store));
    s.store.queue_followup(&follow.id, FollowUpEvent::Finished, "reply:1", false, now()).unwrap();
    assert_eq!(s.store.next_followup(now()).unwrap().unwrap().resumes_left(), 0);
    assert!(!s.store.use_followup_resume(&follow.id).unwrap());
}

#[test]
fn the_deadline_ends_the_follow_up() {
    let s = setup(true);
    let journal = waiting(&s.store);
    track(&s.store, &journal);
    assert_eq!(s.store.expire_followups(now() + Duration::seconds(FOLLOWUP_MAX_AGE_SECS - 1)).unwrap(), 0);
    assert_eq!(s.store.followups().unwrap().len(), 1);
    assert_eq!(s.store.expire_followups(now() + Duration::seconds(FOLLOWUP_MAX_AGE_SECS)).unwrap(), 1);
    assert!(s.store.followups().unwrap().is_empty());
    let told = s.store.messages(None, 10).unwrap();
    assert!(told.iter().any(|message| message.kind == MessageKind::System && message.text.contains("api")), "o dono fica sabendo");
    assert_eq!(s.store.journal_entry(&journal).unwrap().status, JournalStatus::Failed);
}

#[test]
fn a_rename_onto_a_newer_order_keeps_the_newer_one() {
    let s = setup(true);
    let (first, second) = (waiting(&s.store), waiting(&s.store));
    let old = track(&s.store, &first);
    let new = NewFollowUp { session: "web".into(), journal_id: Some(second.clone()), ..NewFollowUp::default() };
    let new = s.store.track_session(new, now()).unwrap().unwrap();
    s.store.followup_seen(&old.id, "web", None, now()).unwrap();
    assert_eq!(s.store.followups().unwrap().into_iter().map(|follow| follow.id).collect::<Vec<_>>(), [new.id]);
    assert_eq!(s.store.journal_entry(&first).unwrap().status, JournalStatus::Done);
    assert_eq!(s.store.journal_entry(&second).unwrap().status, JournalStatus::WaitingSession);
}

#[test]
fn a_rename_onto_the_name_of_a_closed_session_keeps_the_live_one() {
    let s = setup(true);
    let (first, second) = (waiting(&s.store), waiting(&s.store));
    let live = track(&s.store, &first);
    s.store.followup_seen(&live.id, "api", Some("k1"), now()).unwrap();
    let closed = NewFollowUp { session: "web".into(), life: Some("k2".into()), journal_id: Some(second.clone()), ..NewFollowUp::default() };
    s.store.track_session(closed, now()).unwrap().unwrap();
    s.store.followup_seen(&live.id, "web", Some("k1"), now()).unwrap();
    assert_eq!(s.store.followups().unwrap().into_iter().map(|follow| follow.id).collect::<Vec<_>>(), [live.id]);
    assert_eq!(s.store.journal_entry(&first).unwrap().status, JournalStatus::WaitingSession);
    assert_eq!(s.store.journal_entry(&second).unwrap().status, JournalStatus::Done);
}

#[test]
fn a_queued_outcome_outlives_the_deadline() {
    let s = setup(true);
    let follow = track(&s.store, &waiting(&s.store));
    s.store.queue_followup(&follow.id, FollowUpEvent::Finished, "reply:1", true, now()).unwrap();
    let late = now() + Duration::seconds(FOLLOWUP_MAX_AGE_SECS);
    assert_eq!(s.store.expire_followups(late).unwrap(), 0, "o dono ainda não soube do desfecho");
    assert!(s.store.next_followup(late).unwrap().is_some());
}

#[test]
fn only_the_rounds_own_words_count_as_told() {
    let s = setup(true);
    let round = s.store.start_round_from(RoundTrigger::Manual, None, None, now()).unwrap();
    s.store.add_done(Some(&round.id), DoneAction::default(), now()).unwrap();
    assert!(!s.store.round_told_owner(&round.id).unwrap(), "a linha da ação é do servidor");
    s.store.add_message(MessageKind::Assistant, "pronto", Some(&round.id), None, now()).unwrap();
    assert!(s.store.round_told_owner(&round.id).unwrap());
}

#[test]
fn a_disabled_assistant_follows_nothing() {
    let s = setup(false);
    assert!(s.store.track_session(NewFollowUp { session: "api".into(), ..NewFollowUp::default() }, now()).unwrap().is_none());
    assert!(s.store.followups().unwrap().is_empty());
}

#[test]
fn one_open_card_per_followed_session() {
    let s = setup(true);
    let round = s.store.start_round_from(RoundTrigger::Manual, None, None, now()).unwrap();
    let send = |text: &str| CardBody::Action {
        integration: "Hangar".into(),
        tool: "send".into(),
        arguments: json!({"alvo": "api", "texto": text}),
        preview: text.into(),
        config_fingerprint: "Hangar".into(),
    };
    let first = s.store.add_followup_card(&round.id, send("a"), "api", now()).unwrap().card.unwrap();
    let other = s.store.add_followup_card(&round.id, send("b"), "web", now()).unwrap().card.unwrap();
    let last = s.store.add_followup_card(&round.id, send("c"), "api", now()).unwrap().card.unwrap();
    let state = |id: &str| s.store.card(id).unwrap().state;
    assert_eq!((state(&first.id), state(&other.id), state(&last.id)), (CardState::Hidden, CardState::Open, CardState::Open));
}
