//! As pendências gravadas entre as rodadas: uma por assunto, avisada uma vez, fechada só com prova.
use chrono::{DateTime, Duration, Utc};
use hangar_api::assistant::{CardBody, CardState, Filtered, FilteredReason, MessageKind, PendingKind, PendingState, Settings};
use hangar_assistant::{Change, Store, Track};

fn at(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

fn open() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("assistant/assistant.sqlite3")).unwrap();
    (dir, store)
}

fn track(key: &str, when: &str) -> Track {
    Track {
        key: key.into(),
        kind: PendingKind::Waiting,
        source: "slack".into(),
        who: Some("Bruno".into()),
        title: "Revisar o PR".into(),
        why: "DM há 5 h sem resposta".into(),
        quote: Some("Consegue olhar hoje?".into()),
        link: None,
        at: when.into(),
        session: None,
        reply_card: None,
        task_card: None,
    }
}

fn reply() -> CardBody {
    CardBody::Action {
        integration: "slack".into(),
        tool: "send_message".into(),
        arguments: serde_json::json!({"channel": "C1", "text": "Olho às 15h"}),
        preview: "channel: C1\ntext: Olho às 15h".into(),
        config_fingerprint: "abc".into(),
    }
}

fn task() -> CardBody {
    CardBody::Task { title: "Revisar o PR".into(), context: "O PR #12".into(), cwd: None, provider: None, links: Vec::new() }
}

#[test]
fn pending_is_told_once_and_comes_back_only_with_a_newer_message() {
    let (_dir, store) = open();
    let now = at("2026-12-16T12:00:00Z");
    assert_eq!(store.pendings_rev().unwrap(), 0);
    let (first, change) = store.track_pending(track("slack:C1:1", "2026-12-16T09:00:00-03:00"), now).unwrap();
    assert_eq!((change, first.state, first.at.as_str()), (Change::New, PendingState::Open, "2026-12-16T12:00:00Z"));
    assert_eq!(store.pendings_rev().unwrap(), 1, "gravação de pendência sobe o contador");
    let (same, change) = store.track_pending(track("slack:C1:1", "2026-12-16T12:00:00Z"), now).unwrap();
    assert_eq!((change, same.id.as_str()), (Change::Unchanged, first.id.as_str()), "o mesmo assunto não vira outra pendência");
    let mut reworded = track("slack:C1:1", "2026-12-16T12:00:00Z");
    reworded.why = "DM há 6 h".into();
    assert_eq!(store.track_pending(reworded, now).unwrap().1, Change::Updated);

    let (resolved, closed) = store.resolve_pending_key("slack:C1:1", "Você respondeu às 13:00", now).unwrap();
    assert!(closed);
    assert!(!store.resolve_pending_key("slack:C1:1", "de novo", now).unwrap().1, "já fechada fica como está");
    assert_eq!((resolved.state, resolved.resolved_reason.as_deref()), (PendingState::Resolved, Some("Você respondeu às 13:00")));
    assert_eq!(store.track_pending(track("slack:C1:1", "2026-12-16T12:00:00Z"), now).unwrap().1, Change::Unchanged, "sem mensagem nova não reabre");
    let (back, change) = store.track_pending(track("slack:C1:1", "2026-12-16T14:00:00Z"), now).unwrap();
    assert_eq!((change, back.state, back.resolved_reason), (Change::Reopened, PendingState::Open, None));

    let muted = store.mute_pending(&back.id, now).unwrap();
    assert_eq!(muted.state, PendingState::Dismissed);
    let rev = store.pendings_rev().unwrap();
    let (still, change) = store.track_pending(track("slack:C1:1", "2026-12-17T14:00:00Z"), now).unwrap();
    assert_eq!((change, still.state), (Change::Unchanged, PendingState::Dismissed), "dispensada nunca volta");
    assert_eq!(store.pendings_rev().unwrap(), rev, "registro sem mudança não sobe o contador");
    assert!(store.settings().unwrap().instructions.is_empty(), "dispensar não escreve nas instruções");
    assert_eq!(store.dismissed_pendings(30).unwrap().iter().map(|p| p.key.as_str()).collect::<Vec<_>>(), ["slack:C1:1"]);
    assert_eq!(store.resolve_pending(&back.id, now).unwrap_err().code, "assistant_pending_closed");
}

#[test]
fn snoozed_pending_counts_as_open_again_when_it_expires() {
    let (_dir, store) = open();
    let now = at("2026-12-16T12:00:00Z");
    let (pending, _) = store.track_pending(track("gmail:t1", "2026-12-16T08:00:00Z"), now).unwrap();
    assert_eq!(store.open_pending_count(now).unwrap(), 1);
    let snoozed = store.snooze_pending(&pending.id, now + Duration::hours(21), now).unwrap();
    assert_eq!(snoozed.state, PendingState::Snoozed);
    assert_eq!(store.open_pending_count(now).unwrap(), 0);
    assert_eq!(store.track_pending(track("gmail:t1", "2026-12-16T08:00:00Z"), now).unwrap().1, Change::Unchanged);
    assert_eq!(store.track_pending(track("gmail:t1", "2026-12-16T09:00:00Z"), now).unwrap().1, Change::Reopened, "a pessoa escreveu de novo");
    let snoozed = store.snooze_pending(&pending.id, now + Duration::hours(21), now).unwrap();

    let woke = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = woke.clone();
    store.on_pendings_expired(move || {
        seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    assert_eq!(store.next_snooze_end().unwrap(), Some(now + Duration::hours(21)));
    store.open_pending_count(now).unwrap();
    assert_eq!(woke.load(std::sync::atomic::Ordering::SeqCst), 0, "nada vencido, nada avisado");
    let later = now + Duration::days(1);
    let rev = store.pendings_rev().unwrap();
    assert_eq!(store.open_pending_count(later).unwrap(), 1, "o adiamento venceu");
    assert!(store.pendings_rev().unwrap() > rev, "vencer o adiamento é gravação de pendência");
    assert_eq!(woke.load(std::sync::atomic::Ordering::SeqCst), 1, "o vencimento avisa as telas");
    assert_eq!(store.next_snooze_end().unwrap(), None);
    let shown = store.pendings(&[pending.id.clone(), "nao-existe".into(), pending.id.clone()], later).unwrap();
    assert_eq!((shown.len(), shown[0].state, shown[0].snooze_until.as_deref()), (1, PendingState::Open, Some("2026-12-17T09:00:00Z")),
        "o adiamento vencido fica gravado: a rodada avisa de novo a que voltou: {snoozed:?}");
    assert_eq!(store.snooze_pending(&pending.id, now, later).unwrap_err().status, 400, "adiar para o passado");
}

#[test]
fn track_refuses_unwatched_kinds_bad_dates_and_cards_of_the_wrong_type() {
    let (_dir, store) = open();
    let now = at("2026-12-16T12:00:00Z");
    store.save_settings(Settings { watch_promised: false, ..Settings::default() }, now).unwrap();
    let mut promised = track("slack:C2:1", "2026-12-16T08:00:00Z");
    promised.kind = PendingKind::Promised;
    assert_eq!(store.track_pending(promised, now).unwrap_err().code, "assistant_pending_unwatched");
    assert_eq!(store.track_pending(track("k", "ontem"), now).unwrap_err().status, 400);

    let task_card = store.add_message(MessageKind::Assistant, "", None, Some(task()), now).unwrap().card.unwrap().id;
    let mut wrong = track("k", "2026-12-16T08:00:00Z");
    wrong.reply_card = Some(task_card);
    assert_eq!(store.track_pending(wrong, now).unwrap_err().status, 400, "resposta precisa ser cartão de ação");
    let mut missing = track("k", "2026-12-16T08:00:00Z");
    missing.task_card = Some("nao-existe".into());
    assert_eq!(store.track_pending(missing, now).unwrap_err().status, 404);
}

#[test]
fn starting_the_task_puts_the_pending_to_work_and_sending_the_reply_closes_it() {
    let (_dir, store) = open();
    let now = at("2026-12-16T12:00:00Z");
    let reply_card = store.add_message(MessageKind::Assistant, "", None, Some(reply()), now).unwrap().card.unwrap().id;
    let task_card = store.add_message(MessageKind::Assistant, "", None, Some(task()), now).unwrap().card.unwrap().id;
    let mut both = track("slack:C1:1", "2026-12-16T08:00:00Z");
    both.reply_card = Some(reply_card.clone());
    both.task_card = Some(task_card.clone());
    let (pending, _) = store.track_pending(both, now).unwrap();

    store.start_task(&task_card, Some("revisar-pr")).unwrap();
    let working = &store.pendings(std::slice::from_ref(&pending.id), now).unwrap()[0];
    assert_eq!((working.state, working.session.as_deref()), (PendingState::Working, Some("revisar-pr")));
    assert_eq!(store.open_pending_count(now).unwrap(), 0, "em andamento não pede nada ao dono");

    store.set_card_state(&reply_card, CardState::Approved, None).unwrap();
    store.set_card_state(&reply_card, CardState::Sent, None).unwrap();
    let sent = &store.pendings(std::slice::from_ref(&pending.id), now).unwrap()[0];
    assert_eq!((sent.state, sent.resolved_reason.as_deref()), (PendingState::Resolved, None));
}

#[test]
fn post_cites_existing_pendings_and_quiet_counts_the_open_ones() {
    let (_dir, store) = open();
    let now = at("2026-12-16T12:00:00Z");
    let (pending, _) = store.track_pending(track("slack:C1:1", "2026-12-16T08:00:00Z"), now).unwrap();
    let filtered = vec![Filtered { title: "Alerta do Grafana".into(), reason: FilteredReason::Bot }];
    let missing = store.add_post("Bom dia", None, true, vec!["nao-existe".into()], Vec::new(), now).unwrap_err();
    assert_eq!((missing.status, missing.code), (404, "assistant_pending_not_found"));
    let posted = store.add_post("", None, false, vec![pending.id.clone(), pending.id.clone()], filtered.clone(), now).unwrap();
    assert_eq!((posted.pendings.as_slice(), posted.filtered.as_slice()), (std::slice::from_ref(&pending.id), filtered.as_slice()));
    assert!(store.add_post("", None, false, Vec::new(), Vec::new(), now).is_err(), "sem texto e sem pendência");

    let quiet = store.add_message(MessageKind::Quiet, "Nada novo.", None, None, now).unwrap();
    assert_eq!((quiet.kind, quiet.open_pendings), (MessageKind::Quiet, Some(1)));
    assert_eq!(store.messages(None, 10).unwrap()[0].pendings, [pending.id]);
}

#[test]
fn edit_changes_the_draft_text_of_an_open_action_card_only() {
    let (_dir, store) = open();
    let now = at("2026-12-16T12:00:00Z");
    let card = store.add_message(MessageKind::Assistant, "", None, Some(reply()), now).unwrap().card.unwrap().id;
    let edited = store.edit_action_card(&card, "Olho amanhã", |arguments| Ok(format!("text: {}", arguments["text"]))).unwrap();
    let CardBody::Action { arguments, preview, .. } = &edited.body else { panic!("{edited:?}") };
    assert_eq!((arguments["text"].as_str(), preview.as_str()), (Some("Olho amanhã"), "text: \"Olho amanhã\""));
    store.set_card_state(&card, CardState::Hidden, None).unwrap();
    assert_eq!(store.edit_action_card(&card, "x", |_| Ok(String::new())).unwrap_err().code, "assistant_card_not_open");
    let task_card = store.add_message(MessageKind::Assistant, "", None, Some(task()), now).unwrap().card.unwrap().id;
    assert_eq!(store.edit_action_card(&task_card, "x", |_| Ok(String::new())).unwrap_err().status, 400, "tarefa não tem rascunho");
}

#[test]
fn settings_check_the_ignored_list_and_the_hours() {
    let (_dir, store) = open();
    let now = at("2026-12-16T12:00:00Z");
    let saved = store.save_settings(Settings { ignored: vec![" #alertas ".into(), "news@x.com".into()], ..Settings::default() }, now).unwrap();
    assert_eq!(saved.ignored, ["#alertas", "news@x.com"]);
    for ignored in [vec!["#A".to_owned(), "#a".to_owned()], vec!["  ".to_owned()], vec!["x".repeat(81)], vec!["i".to_owned(); 51]
        .into_iter().enumerate().map(|(n, i)| format!("{i}{n}")).collect()] {
        let error = store.save_settings(Settings { ignored: ignored.clone(), ..Settings::default() }, now).unwrap_err();
        assert_eq!(error.code, "assistant_invalid", "{ignored:?}");
    }
    assert!(store.save_settings(Settings { pending_after_hours: 3, ..Settings::default() }, now).is_err());
    assert!(store.save_settings(Settings { pending_after_hours: 24, ..Settings::default() }, now).is_ok());
}

#[test]
fn reopened_pending_drops_the_old_cards_and_a_hangar_session_keeps_it_open() {
    let (_dir, store) = open();
    let now = at("2026-12-16T12:00:00Z");
    let reply_card = store.add_message(MessageKind::Assistant, "", None, Some(reply()), now).unwrap().card.unwrap().id;
    let mut first = track("slack:C1:1", "2026-12-16T08:00:00Z");
    first.reply_card = Some(reply_card);
    first.session = Some("barra".into());
    let (pending, _) = store.track_pending(first, now).unwrap();
    assert_eq!(pending.state, PendingState::Working, "sessão no assunto de uma conversa: em andamento");
    store.resolve_pending(&pending.id, now).unwrap();
    let (back, change) = store.track_pending(track("slack:C1:1", "2026-12-16T10:00:00Z"), now).unwrap();
    assert_eq!((change, back.state, back.session, back.reply_card), (Change::Reopened, PendingState::Open, None, None),
        "a reaberta pede ação de novo, sem o cartão já usado");

    let mut waiting = track("hangar:barra", "2026-12-16T09:00:00Z");
    waiting.kind = PendingKind::Hangar;
    waiting.source = "hangar".into();
    waiting.session = Some("barra".into());
    let (hangar, _) = store.track_pending(waiting.clone(), now).unwrap();
    assert_eq!((hangar.state, hangar.session.as_deref()), (PendingState::Open, Some("barra")), "a sessão do Hangar espera o dono");
    waiting.why = "parada há 2 h".into();
    assert_eq!(store.track_pending(waiting, now).unwrap().0.state, PendingState::Open);
}
