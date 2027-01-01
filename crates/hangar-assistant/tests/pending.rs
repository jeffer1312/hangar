//! As pendências gravadas entre as rodadas: uma por assunto, avisada uma vez, fechada só com prova.
use chrono::{DateTime, Duration, Utc};
use hangar_api::assistant::{
    CardBody, CardState, DismissReason, Filtered, FilteredReason, MessageKind, Opened, PendingAsk, PendingKind, PendingState, Settings,
};
use hangar_assistant::{Change, OwnerCallGate, Promise, Store, Track};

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
        ask: None,
        stale: None,
        urgent: false,
        owed: None,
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
    CardBody::Task { title: "Revisar o PR".into(), context: "O PR #12".into(), cwd: None, provider: None, links: Vec::new(), machine: None, model: None, effort: None, account: None, send_to: None, reasons: Default::default() }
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

fn tell(store: &Store, id: &str, now: DateTime<Utc>) {
    store.add_post("Mudou isto", None, false, vec![id.into()], Vec::new(), None, now).unwrap();
}

#[test]
fn unseen_count_includes_new_reopened_and_woken_pendings_until_the_owner_opens() {
    let (_dir, store) = open();
    let now = at("2026-12-16T12:00:00Z");
    let (pending, _) = store.track_pending(track("slack:C1:1", "2026-12-16T08:00:00Z"), now).unwrap();
    tell(&store, &pending.id, now);
    assert_eq!(store.unseen_count().unwrap(), 1, "pendência sem cartão conta");
    store.mark_seen(None).unwrap();
    assert_eq!((store.unseen_count().unwrap(), store.open_pending_count(now).unwrap()), (0, 1), "vista segue aberta");

    let mut reworded = track("slack:C1:1", "2026-12-16T08:00:00Z");
    reworded.why = "DM há 6 h".into();
    assert_eq!(store.track_pending(reworded, now).unwrap().1, Change::Updated);
    tell(&store, &pending.id, now);
    assert_eq!(store.unseen_count().unwrap(), 0, "a já vista citada de novo não é novidade");

    store.resolve_pending(&pending.id, now).unwrap();
    assert_eq!(store.track_pending(track("slack:C1:1", "2026-12-16T09:00:00Z"), now).unwrap().1, Change::Reopened);
    tell(&store, &pending.id, now);
    assert_eq!(store.unseen_count().unwrap(), 1, "a reaberta conta de novo");
    store.resolve_pending(&pending.id, now).unwrap();
    assert_eq!(store.unseen_count().unwrap(), 0, "a resolvida sai da conta");

    store.track_pending(track("slack:C1:1", "2026-12-16T10:00:00Z"), now).unwrap();
    tell(&store, &pending.id, now);
    store.mark_seen(None).unwrap();
    store.snooze_pending(&pending.id, now + Duration::hours(21), now).unwrap();
    let later = now + Duration::days(1);
    store.expire_due(later).unwrap();
    tell(&store, &pending.id, later);
    assert_eq!(store.unseen_count().unwrap(), 1, "a adiada que voltou conta de novo");
}

#[test]
fn opening_before_the_round_posts_keeps_the_pending_unseen() {
    let (_dir, store) = open();
    let now = at("2026-12-16T12:00:00Z");
    let (pending, _) = store.track_pending(track("slack:C1:1", "2026-12-16T08:00:00Z"), now).unwrap();
    assert_eq!(store.unseen_count().unwrap(), 0, "a conversa ainda não mostrou");
    let seen = store.mark_seen(None).unwrap();
    tell(&store, &pending.id, now);
    assert_eq!(store.unseen_count().unwrap(), 1);
    store.mark_seen(Some(seen)).unwrap();
    assert_eq!(store.unseen_count().unwrap(), 1, "visto só até antes da mensagem");
    store.mark_seen(None).unwrap();
    assert_eq!(store.unseen_count().unwrap(), 0);
}

#[test]
fn reopened_before_the_owner_opens_waits_for_its_new_message() {
    let (_dir, store) = open();
    let now = at("2026-12-16T12:00:00Z");
    let (pending, _) = store.track_pending(track("slack:C1:1", "2026-12-16T08:00:00Z"), now).unwrap();
    tell(&store, &pending.id, now);
    store.resolve_pending(&pending.id, now).unwrap();
    store.track_pending(track("slack:C1:1", "2026-12-16T09:00:00Z"), now).unwrap();
    assert_eq!(store.unseen_count().unwrap(), 0, "a citação antiga não vale para a reaberta");
    store.mark_seen(None).unwrap();
    tell(&store, &pending.id, now);
    assert_eq!(store.unseen_count().unwrap(), 1);
}

#[test]
fn call_message_counts_without_a_message_citing_it() {
    let (_dir, store) = open();
    let now = at("2026-12-16T12:00:00Z");
    store.track_call_message(track("zap-call:1", "2026-12-16T08:00:00Z"), now).unwrap();
    assert_eq!(store.unseen_count().unwrap(), 1);
    store.mark_seen(None).unwrap();
    assert_eq!(store.unseen_count().unwrap(), 0);
}

#[test]
fn unseen_count_takes_a_pending_and_its_new_card_as_one() {
    let (_dir, store) = open();
    let now = at("2026-12-16T12:00:00Z");
    let propose = || {
        let mut body = reply();
        if let CardBody::Action { arguments, .. } = &mut body {
            arguments["thread_ts"] = "1".into();
        }
        store.add_message(MessageKind::Assistant, "", None, Some(body), now).unwrap().card.unwrap().id
    };
    let mut with_card = track("slack:C1:1", "2026-12-16T08:00:00Z");
    with_card.reply_card = Some(propose());
    let (pending, _) = store.track_pending(with_card, now).unwrap();
    tell(&store, &pending.id, now);
    assert_eq!(store.unseen_count().unwrap(), 1);
    propose();
    assert_eq!(store.unseen_count().unwrap(), 1, "o cartão que substituiu o primeiro é o mesmo assunto");
    let (other, _) = store.track_pending(track("slack:C1:2", "2026-12-16T08:00:00Z"), now).unwrap();
    tell(&store, &other.id, now);
    assert_eq!(store.unseen_count().unwrap(), 2);
    store.mark_seen(None).unwrap();
    assert_eq!(store.unseen_count().unwrap(), 0);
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

    // Aberta noutra máquina: a sessão é `servidor::nome`, como o send_to.
    store.start_task(&task_card, Some("notebook::revisar-pr"), None).unwrap();
    let working = &store.pendings(std::slice::from_ref(&pending.id), now).unwrap()[0];
    assert_eq!((working.state, working.session.as_deref()), (PendingState::Working, Some("notebook::revisar-pr")));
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
    let missing = store.add_post("Bom dia", None, true, vec!["nao-existe".into()], Vec::new(), None, now).unwrap_err();
    assert_eq!((missing.status, missing.code), (404, "assistant_pending_not_found"));
    let posted = store.add_post("", None, false, vec![pending.id.clone(), pending.id.clone()], filtered.clone(), None, now).unwrap();
    assert_eq!((posted.pendings.as_slice(), posted.filtered.as_slice()), (std::slice::from_ref(&pending.id), filtered.as_slice()));
    assert!(store.add_post("", None, false, Vec::new(), Vec::new(), None, now).is_err(), "sem texto e sem pendência");

    let quiet = store.add_message(MessageKind::Quiet, "Nada novo.", None, None, now).unwrap();
    assert_eq!((quiet.kind, quiet.open_pendings), (MessageKind::Quiet, Some(1)));
    assert_eq!(store.messages(None, 10).unwrap()[0].pendings, [pending.id]);
}

#[test]
fn edit_changes_the_draft_text_of_an_open_action_card_only() {
    let (_dir, store) = open();
    let now = at("2026-12-16T12:00:00Z");
    let card = store.add_message(MessageKind::Assistant, "", None, Some(reply()), now).unwrap().card.unwrap().id;
    let edited = store.edit_action_card(&card, "Olho amanhã", None, |arguments| Ok(format!("text: {}", arguments["text"]))).unwrap();
    let CardBody::Action { arguments, preview, .. } = &edited.body else { panic!("{edited:?}") };
    assert_eq!((arguments["text"].as_str(), preview.as_str()), (Some("Olho amanhã"), "text: \"Olho amanhã\""));
    store.set_card_state(&card, CardState::Hidden, None).unwrap();
    assert_eq!(store.edit_action_card(&card, "x", None, |_| Ok(String::new())).unwrap_err().code, "assistant_card_not_open");
    let task_card = store.add_message(MessageKind::Assistant, "", None, Some(task()), now).unwrap().card.unwrap().id;
    assert_eq!(store.edit_action_card(&task_card, "x", None, |_| Ok(String::new())).unwrap_err().status, 400, "tarefa não tem rascunho");

    let other = store.add_message(MessageKind::Assistant, "", None, Some(reply()), now).unwrap().card.unwrap().id;
    assert_eq!(store.edit_action_card(&other, "x", Some("Título"), |_| Ok(String::new())).unwrap_err().status, 400, "recado não tem título");
    let pm = CardBody::Action { integration: "Hangar".into(), tool: "help_create".into(), preview: "Criar PM no Help: Som".into(),
        arguments: serde_json::json!({"titulo": "Som", "body": "No web toca.", "tipo": "Bug"}), config_fingerprint: "Hangar".into() };
    let pm = store.add_message(MessageKind::Assistant, "", None, Some(pm), now).unwrap().card.unwrap().id;
    assert_eq!(store.edit_action_card(&pm, "x", Some("  "), |_| Ok(String::new())).unwrap_err().status, 400, "título vazio");
    let edited = store.edit_action_card(&pm, "No iOS não toca.", Some(" Som no iOS "), |_| Ok(String::new())).unwrap();
    let CardBody::Action { arguments, .. } = &edited.body else { panic!("{edited:?}") };
    assert_eq!((arguments["titulo"].as_str(), arguments["body"].as_str()), (Some("Som no iOS"), Some("No iOS não toca.")));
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

#[test]
fn dismissing_as_done_resolves_the_linked_pending_and_undo_reopens_it() {
    let (_dir, store) = open();
    let now = at("2026-12-16T12:00:00Z");
    let card = store.add_message(MessageKind::Assistant, "", None, Some(task()), now).unwrap().card.unwrap().id;
    let mut linked = track("slack:C1:1", "2026-12-16T08:00:00Z");
    linked.task_card = Some(card.clone());
    let (pending, _) = store.track_pending(linked, now).unwrap();
    let read = |id: &str| store.pendings(&[id.to_owned()], now).unwrap().remove(0);

    let hidden = store.dismiss_card(&card, DismissReason::Done, Some("d1"), now).unwrap();
    assert_eq!((hidden.state, hidden.dismissed, hidden.dismissal.as_deref()), (CardState::Hidden, Some(DismissReason::Done), Some("d1")));
    let closed = read(&pending.id);
    assert_eq!((closed.state, closed.resolved_reason.as_deref()), (PendingState::Resolved, Some("Você marcou como resolvida")));
    assert_eq!(store.dismiss_card(&card, DismissReason::Later, None, now).unwrap_err().code, "assistant_card_not_open");

    let back = store.restore_card(&card, "d1", now).unwrap();
    assert_eq!((back.state, back.dismissed, back.dismissal), (CardState::Open, None, None));
    let reopened = read(&pending.id);
    assert_eq!((reopened.state, reopened.resolved_reason), (PendingState::Open, None));
    assert_eq!(store.restore_card(&card, "d1", now).unwrap_err().code, "assistant_card_not_dismissed");

    // "Agora não" só esconde: a pendência segue aberta. Sem id do cliente, o servidor dá um.
    let later = store.dismiss_card(&card, DismissReason::Later, None, now).unwrap().dismissal.unwrap();
    assert_eq!(read(&pending.id).state, PendingState::Open);
    // A resolvida pela rodada não reabre no Desfazer.
    store.restore_card(&card, &later, now).unwrap();
    store.resolve_pending_key("slack:C1:1", "Você respondeu na DM", now).unwrap();
    store.dismiss_card(&card, DismissReason::Done, Some("d2"), now).unwrap();
    store.restore_card(&card, "d2", now).unwrap();
    assert_eq!(read(&pending.id).state, PendingState::Resolved);
    for bad in ["", "a b", "x/y", &"a".repeat(65)] {
        assert_eq!(store.dismiss_card(&card, DismissReason::Later, Some(bad), now).unwrap_err().status, 400, "{bad:?}");
    }
}

#[test]
fn undo_reopens_only_what_this_dismissal_resolved() {
    let (_dir, store) = open();
    let now = at("2026-12-16T12:00:00Z");
    let task_card = store.add_message(MessageKind::Assistant, "", None, Some(task()), now).unwrap().card.unwrap().id;
    let reply_card = store.add_message(MessageKind::Assistant, "", None, Some(reply()), now).unwrap().card.unwrap().id;
    let mut linked = track("slack:C1:1", "2026-12-16T08:00:00Z");
    (linked.task_card, linked.reply_card) = (Some(task_card.clone()), Some(reply_card.clone()));
    let (pending, _) = store.track_pending(linked, now).unwrap();
    let read = || store.pendings(std::slice::from_ref(&pending.id), now).unwrap().remove(0);

    // O Desfazer de um descarte já desfeito não desfaz o descarte seguinte do mesmo cartão.
    store.dismiss_card(&task_card, DismissReason::Later, Some("first"), now).unwrap();
    store.restore_card(&task_card, "first", now).unwrap();
    store.dismiss_card(&task_card, DismissReason::Never, Some("second"), now).unwrap();
    assert_eq!(store.restore_card(&task_card, "first", now).unwrap_err().code, "assistant_card_not_dismissed");
    store.restore_card(&task_card, "second", now).unwrap();

    // "Já resolvi" na tarefa; o Desfazer de outro descarte da resposta não reabre a pendência.
    store.dismiss_card(&task_card, DismissReason::Done, Some("done"), now).unwrap();
    store.dismiss_card(&reply_card, DismissReason::Later, Some("later"), now).unwrap();
    store.restore_card(&reply_card, "later", now).unwrap();
    assert_eq!(read().state, PendingState::Resolved, "resolvida pela tarefa, não pela resposta");

    // A resposta enviada depois do "Já resolvi" confirma a resolução: o Desfazer da tarefa não a reabre.
    store.set_card_state(&reply_card, CardState::Approved, None).unwrap();
    store.set_card_state(&reply_card, CardState::Sent, None).unwrap();
    store.restore_card(&task_card, "done", now).unwrap();
    let kept = read();
    assert_eq!((kept.state, kept.resolved_by_card), (PendingState::Resolved, None));
}

#[test]
fn undo_of_done_brings_a_snoozed_pending_back_snoozed_until_the_same_time() {
    let (_dir, store) = open();
    let now = at("2026-12-16T12:00:00Z");
    let card = store.add_message(MessageKind::Assistant, "", None, Some(task()), now).unwrap().card.unwrap().id;
    let mut linked = track("slack:C1:1", "2026-12-16T08:00:00Z");
    linked.task_card = Some(card.clone());
    let (pending, _) = store.track_pending(linked, now).unwrap();
    let until = now + Duration::hours(20);
    store.snooze_pending(&pending.id, until, now).unwrap();
    let read = || store.pendings(std::slice::from_ref(&pending.id), now).unwrap().remove(0);

    store.dismiss_card(&card, DismissReason::Done, Some("d1"), now).unwrap();
    let closed = read();
    assert_eq!((closed.state, closed.snooze_until), (PendingState::Resolved, None));
    store.restore_card(&card, "d1", now).unwrap();
    let back = read();
    assert_eq!((back.state, back.snooze_until.as_deref(), back.resolved_from), (PendingState::Snoozed, Some("2026-12-17T08:00:00Z"), None),
        "volta adiada até a mesma hora, não aberta");
    assert_eq!(store.open_pending_count(now).unwrap(), 0);
}

#[test]
fn dismiss_drops_the_old_error_so_undo_brings_the_card_back_clean() {
    let (_dir, store) = open();
    let now = at("2026-12-16T12:00:00Z");
    let card = store.add_message(MessageKind::Assistant, "", None, Some(task()), now).unwrap().card.unwrap().id;
    store.begin_send(&card, Some("outra")).unwrap();
    let refused = store.set_card_state(&card, CardState::Open, Some("sessão 'outra' não existe")).unwrap();
    assert_eq!(refused.error.as_deref(), Some("sessão 'outra' não existe"));
    let hidden = store.dismiss_card(&card, DismissReason::Later, Some("d1"), now).unwrap();
    assert_eq!(hidden.error, None);
    let back = store.restore_card(&card, "d1", now).unwrap();
    assert_eq!((back.state, back.error), (CardState::Open, None));
}

#[test]
fn send_keeps_the_suggested_target_and_a_card_with_one_can_still_be_started() {
    let (_dir, store) = open();
    let now = at("2026-12-16T12:00:00Z");
    let CardBody::Task { title, context, .. } = task() else { unreachable!() };
    let body = CardBody::Task { title, context, cwd: None, provider: None, links: Vec::new(), machine: None, model: None, effort: None,
        account: None, send_to: Some("hangar-memoria".into()), reasons: Default::default() };
    let suggested = |card: &hangar_api::assistant::Card| match &card.body { CardBody::Task { send_to, .. } => send_to.clone(), CardBody::Action { .. } => None };
    let card = store.add_message(MessageKind::Assistant, "", None, Some(body.clone()), now).unwrap().card.unwrap().id;
    let mut linked = track("gmail:1", "2026-12-16T08:00:00Z");
    linked.task_card = Some(card.clone());
    let (pending, _) = store.track_pending(linked, now).unwrap();

    // Mandado a outra sessão: ela vai em `session` e na pendência; a sugestão fica para o "voltar à sugestão".
    let sending = store.begin_send(&card, Some("casa::outra")).unwrap();
    assert_eq!((sending.session.as_deref(), suggested(&sending).as_deref()), (Some("casa::outra"), Some("hangar-memoria")));
    let back = store.set_card_state(&card, CardState::Open, Some("sessão 'outra' não existe")).unwrap();
    assert_eq!((back.session.as_deref(), suggested(&back).as_deref()), (None, Some("hangar-memoria")));
    store.begin_send(&card, Some("casa::certa")).unwrap();
    let sent = store.set_card_state(&card, CardState::Sent, None).unwrap();
    assert_eq!((sent.session.as_deref(), suggested(&sent).as_deref()), (Some("casa::certa"), Some("hangar-memoria")));
    assert_eq!(store.pendings(&[pending.id], now).unwrap().remove(0).session.as_deref(), Some("casa::certa"));

    // A sessão sugerida morreu: o dono abre uma nova pelo mesmo cartão.
    let other = store.add_message(MessageKind::Assistant, "", None, Some(body), now).unwrap().card.unwrap().id;
    let started = store.start_task(&other, Some("nova"), None).unwrap();
    assert_eq!((started.state, started.session.as_deref()), (CardState::Started, Some("nova")));
}

#[test]
fn never_and_later_list_the_titles_the_owner_refused_or_postponed_newest_first() {
    let (_dir, store) = open();
    let now = at("2026-12-16T12:00:00Z");
    let titled = |title: &str| {
        let CardBody::Task { context, .. } = task() else { unreachable!() };
        let body = CardBody::Task { title: title.into(), context, cwd: None, provider: None, links: Vec::new(), machine: None, model: None,
            effort: None, account: None, send_to: None, reasons: Default::default() };
        store.add_message(MessageKind::Assistant, "", None, Some(body), now).unwrap().card.unwrap().id
    };
    let (a, b, c) = (titled("Medir os hooks"), titled("Gravar o vídeo"), titled("Revisar o PR"));
    store.dismiss_card(&a, DismissReason::Never, None, now).unwrap();
    store.dismiss_card(&b, DismissReason::Later, None, now).unwrap();
    store.dismiss_card(&c, DismissReason::Never, Some("c"), now).unwrap();
    assert_eq!(store.never_suggest_titles(30).unwrap(), ["Revisar o PR", "Medir os hooks"]);
    assert_eq!(store.later_suggest_titles(30).unwrap(), ["Gravar o vídeo"]);
    store.restore_card(&c, "c", now).unwrap();
    assert_eq!(store.never_suggest_titles(30).unwrap(), ["Medir os hooks"], "o Desfazer tira da lista");
}

#[test]
fn sending_to_a_live_session_marks_the_card_sent_and_puts_the_pending_to_work() {
    let (_dir, store) = open();
    let now = at("2026-12-16T12:00:00Z");
    let to = |send_to: Option<&str>| {
        let CardBody::Task { title, context, .. } = task() else { unreachable!() };
        let body = CardBody::Task { title, context, cwd: None, provider: None, links: Vec::new(), machine: None, model: None, effort: None,
            account: None, send_to: send_to.map(str::to_owned), reasons: Default::default() };
        store.add_message(MessageKind::Assistant, "", None, Some(body), now).unwrap().card.unwrap().id
    };
    let card = to(Some("hangar-memoria"));
    let mut linked = track("gmail:1", "2026-12-16T08:00:00Z");
    linked.task_card = Some(card.clone());
    let (pending, _) = store.track_pending(linked, now).unwrap();

    let sending = store.begin_send(&card, None).unwrap();
    assert_eq!((sending.state, sending.session.as_deref()), (CardState::Approved, Some("hangar-memoria")));
    assert_eq!(store.begin_send(&card, None).unwrap_err().code, "assistant_card_not_open", "o segundo clique não manda de novo");
    let sent = store.set_card_state(&card, CardState::Sent, None).unwrap();
    assert_eq!((sent.state, sent.session.as_deref()), (CardState::Sent, Some("hangar-memoria")));
    let working = store.pendings(&[pending.id], now).unwrap().remove(0);
    assert_eq!((working.state, working.session.as_deref()), (PendingState::Working, Some("hangar-memoria")));

    // Sem send_to, só com a sessão escolhida pelo dono; a recusa volta a open com o erro, sem sessão, e manda de novo.
    let bare = to(None);
    assert_eq!(store.begin_send(&bare, None).unwrap_err().status, 400);
    assert_eq!(store.begin_send(&bare, Some("casa::outra")).unwrap().session.as_deref(), Some("casa::outra"));
    let back = store.set_card_state(&bare, CardState::Open, Some("sessão 'outra' não existe")).unwrap();
    assert_eq!((back.state, back.session, back.error.as_deref()), (CardState::Open, None, Some("sessão 'outra' não existe")));
    assert_eq!(store.restore_card(&bare, "x", now).unwrap_err().code, "assistant_card_not_dismissed", "não é o Desfazer");
    let again = store.begin_send(&bare, Some("casa::certa")).unwrap();
    assert_eq!((again.state, again.session.as_deref(), again.error), (CardState::Approved, Some("casa::certa"), None));
    let failed = store.set_card_state(&bare, CardState::Failed, Some("caiu")).unwrap();
    assert_eq!((failed.state, failed.session), (CardState::Failed, None));
    assert_eq!(store.set_card_state(&bare, CardState::Sent, None).unwrap_err().code, "assistant_card_state");
    assert_eq!(store.set_card_state(&card, CardState::Open, None).unwrap_err().code, "assistant_card_not_dismissed", "a enviada não volta");
}

#[test]
fn start_keeps_what_opened_clipped_and_the_card_refuses_an_oversized_effort() {
    let (_dir, store) = open();
    let now = at("2026-12-16T12:00:00Z");
    let card = store.add_message(MessageKind::Assistant, "", None, Some(task()), now).unwrap().card.unwrap().id;
    let opened = Opened { machine: Some("notebook".into()), account: Some("/h/.claude".into()), ..Opened::default() };
    let started = store.start_task(&card, Some("pmedico"), Some(opened.clone())).unwrap();
    assert_eq!(started.opened, Some(opened));
    for bad in ["::pmedico", "notebook::", "note book::pmedico", "notebook::pm medico", "a::b::c"] {
        let other = store.add_message(MessageKind::Assistant, "", None, Some(task()), now).unwrap().card.unwrap().id;
        assert_eq!(store.start_task(&other, Some(bad), None).unwrap_err().status, 400, "{bad}");
    }
    // A sessão já abriu: o campo grande demais é cortado no teto, e o vazio some, sem recusar o Iniciar.
    let long = Opened { model: Some("x".repeat(81)), effort: Some("  ".into()), cwd: Some("/a\nb".into()), ..Opened::default() };
    let other = store.add_message(MessageKind::Assistant, "", None, Some(task()), now).unwrap().card.unwrap().id;
    let clipped = store.start_task(&other, None, Some(long)).unwrap().opened.unwrap();
    assert_eq!((clipped.model, clipped.effort, clipped.cwd), (Some("x".repeat(80)), None, Some("/a b".into())));

    let CardBody::Task { title, context, .. } = task() else { unreachable!() };
    let body = CardBody::Task { title, context, cwd: None, provider: None, links: Vec::new(), machine: None, model: None,
        effort: Some("x".repeat(33)), account: None, send_to: None, reasons: Default::default() };
    assert_eq!(store.add_message(MessageKind::Assistant, "", None, Some(body), now).unwrap_err().status, 400);
}

#[test]
fn the_task_prompt_is_title_context_and_links() {
    let body = |links: Vec<String>| CardBody::Task { title: "Revisar".into(), context: "PR 12".into(), cwd: None, provider: None, links,
        machine: None, model: None, effort: None, account: None, send_to: None, reasons: Default::default() };
    assert_eq!(body(Vec::new()).task_prompt().as_deref(), Some("Revisar\n\nPR 12"));
    assert_eq!(body(vec!["https://a".into(), "https://b".into()]).task_prompt().as_deref(), Some("Revisar\n\nPR 12\n\nhttps://a\nhttps://b"));
}

/// A marca de urgente vale o que o último track disse, e só a pendência aberta liga para o dono.
#[test]
fn pending_urgent_mark_follows_the_last_track_and_only_an_open_one_can_call() {
    let (_dir, store) = open();
    let now = at("2026-12-15T09:00:00Z");
    store.save_settings(Settings { call_owner_urgent: true, ..Settings::default() }, now).unwrap();
    let urgent = || Track { urgent: true, ..track("slack:C1:1", "2026-12-15T08:00:00Z") };
    let (pending, _) = store.track_pending(urgent(), now).unwrap();
    store.track_pending(track("slack:C1:1", "2026-12-15T08:00:00Z"), now).unwrap();
    assert_eq!(store.reserve_owner_call(&pending.id, now).unwrap(), OwnerCallGate::NotUrgent, "o track sem urgent tira a marca");
    store.track_pending(urgent(), now).unwrap();
    store.resolve_pending(&pending.id, now).unwrap();
    assert_eq!(store.reserve_owner_call(&pending.id, now).unwrap(), OwnerCallGate::NotOpen, "a resolvida não liga");
}

fn ask(reply: &str) -> PendingAsk {
    PendingAsk { session: "api".into(), question: "Aprova o mock?".into(), answers: vec!["Aprovo".into()], reply: reply.into() }
}

/// A resposta pronta só vale para a pergunta em que nasceu.
#[test]
fn pending_ask_leaves_when_the_subject_moves_on_without_a_new_question() {
    let (_dir, store) = open();
    let now = at("2026-12-16T12:00:00Z");
    let asked = Track { ask: Some(ask("10")), ..track("hangar:api", "2026-12-16T09:00:00Z") };
    store.track_pending(asked, now).unwrap();
    let (same, _) = store.track_pending(track("hangar:api", "2026-12-16T09:00:00Z"), now).unwrap();
    assert_eq!(same.ask.map(|a| a.reply).as_deref(), Some("10"), "o mesmo momento sem a pergunta não a apaga");
    let (moved, _) = store.track_pending(track("hangar:api", "2026-12-16T11:00:00Z"), now).unwrap();
    assert_eq!(moved.ask, None);
}

/// O link de PR decide o grupo da tela: o do assunto anterior esconderia a pergunta nova.
#[test]
fn pending_link_leaves_with_the_subject_it_came_from() {
    let (_dir, store) = open();
    let now = at("2026-12-16T12:00:00Z");
    let pr = Some("https://github.com/a/b/pull/1".to_owned());
    let (first, _) = store.track_pending(Track { link: pr.clone(), ..track("hangar:api", "2026-12-16T09:00:00Z") }, now).unwrap();
    assert_eq!(store.track_pending(track("hangar:api", "2026-12-16T09:00:00Z"), now).unwrap().0.link, pr);
    store.resolve_pending(&first.id, now).unwrap();
    let (asked, _) = store.track_pending(Track { ask: Some(ask("20")), ..track("hangar:api", "2026-12-16T11:00:00Z") }, now).unwrap();
    assert_eq!((asked.state, asked.link), (PendingState::Open, None));
}

#[test]
fn pending_stale_mark_is_what_the_last_round_said() {
    let (_dir, store) = open();
    let now = at("2026-12-16T12:00:00Z");
    let stale = Track { stale: Some("A data passou".into()), ..track("slack:C1:1", "2026-12-16T09:00:00Z") };
    assert_eq!(store.track_pending(stale, now).unwrap().0.stale.as_deref(), Some("A data passou"));
    assert_eq!(store.track_pending(track("slack:C1:1", "2026-12-16T09:00:00Z"), now).unwrap().0.stale, None);
}

#[test]
fn pending_answered_closes_once_with_what_the_owner_said() {
    let (_dir, store) = open();
    let now = at("2026-12-16T12:00:00Z");
    let (pending, _) = store.track_pending(Track { ask: Some(ask("10")), ..track("hangar:api", "2026-12-16T09:00:00Z") }, now).unwrap();
    assert_eq!(store.answered_pending(&pending.id, &ask("9"), "Aprovo", now).unwrap_err().code, "assistant_pending_closed", "a pergunta trocou durante o envio");
    assert_eq!(store.open_pendings(now).unwrap().len(), 1, "a pergunta nova continua aberta");
    let closed = store.answered_pending(&pending.id, &ask("10"), "Aprovo", now).unwrap();
    assert_eq!(closed.state, PendingState::Resolved);
    assert!(closed.resolved_reason.unwrap().contains("Aprovo"));
    assert_eq!(store.answered_pending(&pending.id, &ask("10"), "Aprovo", now).unwrap_err().code, "assistant_pending_closed");
}

/// A promessa de `when` com o dia combinado `due`, no fuso de São Paulo.
fn owed(key: &str, when: &str, due: Option<&str>) -> Track {
    Track { owed: Some(Promise::new(due, when, &chrono_tz::America::Sao_Paulo).unwrap()), title: "Planilha de custos".into(), ..track(key, when) }
}

#[test]
fn owed_waits_for_the_agreed_day_and_opens_when_it_passes() {
    let (_dir, store) = open();
    let (told, now) = ("2026-12-16T14:00:00Z", at("2026-12-16T15:00:00Z"));
    let (kept, change) = store.track_pending(owed("owed:a", told, Some("2026-12-17")), now).unwrap();
    assert_eq!(change, Change::Held);
    assert_eq!((kept.state, kept.snooze_until.as_deref()), (PendingState::Snoozed, Some("2026-12-18T03:00:00Z")), "vale o dia 17 inteiro, no fuso da máquina");
    assert_eq!(kept.owed.unwrap().due.as_deref(), Some("2026-12-17"));
    assert!(store.open_pendings(now).unwrap().is_empty());
    let (free, _) = store.track_pending(owed("owed:b", told, None), now).unwrap();
    assert_eq!(free.snooze_until.as_deref(), Some("2026-12-18T03:00:00Z"), "sem dia combinado, dois dias depois da promessa");
    assert_eq!(store.open_pendings(at("2026-12-18T03:00:00Z")).unwrap().len(), 2);
    let santiago = Promise::new(Some("2027-09-04"), told, &chrono_tz::America::Santiago).unwrap();
    let (skipped, _) = store.track_pending(Track { owed: Some(santiago), ..track("owed:s", told) }, now).unwrap();
    assert_eq!(skipped.snooze_until.as_deref(), Some("2027-09-05T04:00:00Z"), "a meia-noite que o horário de verão pula vira a 1h local");
    let (late, _) = store.track_pending(owed("owed:c", told, Some("2026-12-16")), at("2026-12-20T12:00:00Z")).unwrap();
    assert_eq!(late.state, PendingState::Open, "vista já vencida abre na hora");
}

#[test]
fn owed_comes_back_after_the_charge_and_waits_again_for_a_new_day() {
    let (_dir, store) = open();
    let now = at("2026-12-18T12:00:00Z");
    let card = store.add_message(MessageKind::Assistant, "", None, Some(reply()), now).unwrap().card.unwrap().id;
    let charge = Track { reply_card: Some(card.clone()), ..owed("owed:a", "2026-12-16T14:00:00Z", Some("2026-12-17")) };
    let (open, _) = store.track_pending(charge, now).unwrap();
    assert_eq!(open.state, PendingState::Open);
    store.set_card_state_at(&card, CardState::Approved, None, now).unwrap();
    store.set_card_state_at(&card, CardState::Sent, None, now).unwrap();
    let read = |now| store.pendings(std::slice::from_ref(&open.id), now).unwrap().pop().unwrap();
    assert_eq!(read(now).state, PendingState::Snoozed, "cobrada não é entregue");
    assert_eq!(read(at("2026-12-20T12:00:00Z")).state, PendingState::Open, "nada chegou em 2 dias");
    let (moved, _) = store.track_pending(owed("owed:a", "2026-12-20T13:00:00Z", Some("2026-12-22")), at("2026-12-20T14:00:00Z")).unwrap();
    assert_eq!((moved.state, moved.reply_card), (PendingState::Snoozed, None), "prazo novo larga a cobrança do anterior");
}

#[test]
fn owed_unsent_charge_dies_with_the_old_day_and_waits_when_ignored() {
    let (_dir, store) = open();
    let now = at("2026-12-18T12:00:00Z");
    let charge = |key: &str| {
        let card = store.add_message(MessageKind::Assistant, "", None, Some(reply()), now).unwrap().card.unwrap().id;
        let (pending, _) = store.track_pending(Track { reply_card: Some(card.clone()), ..owed(key, "2026-12-16T14:00:00Z", Some("2026-12-17")) }, now).unwrap();
        (pending.id, card)
    };
    let read = |id: &str, now| store.pendings(&[id.to_owned()], now).unwrap().pop().unwrap();

    let (_, old) = charge("owed:a");
    store.track_pending(owed("owed:a", "2026-12-18T11:00:00Z", Some("2026-12-22")), now).unwrap();
    assert_eq!(store.card(&old).unwrap().state, CardState::Hidden, "a cobrança do prazo anterior não fica solta para enviar");

    let (_, both) = charge("owed:c");
    store.track_pending(Track { reply_card: Some(both.clone()), ..owed("owed:d", "2026-12-16T14:00:00Z", Some("2026-12-17")) }, now).unwrap();
    store.track_pending(owed("owed:c", "2026-12-18T11:00:00Z", Some("2026-12-22")), now).unwrap();
    assert_eq!(store.card(&both).unwrap().state, CardState::Open, "ainda cobra a outra entrega");

    let (_, undone) = charge("owed:e");
    store.dismiss_card(&undone, DismissReason::Later, Some("d0"), now).unwrap();
    store.track_pending(owed("owed:e", "2026-12-18T11:00:00Z", Some("2026-12-22")), now).unwrap();
    assert!(store.restore_card(&undone, "d0", now).is_err(), "o Desfazer não traz de volta a cobrança do prazo anterior");

    let (id, card) = charge("owed:b");
    store.dismiss_card(&card, DismissReason::Later, Some("d1"), now).unwrap();
    assert_eq!(read(&id, now).state, PendingState::Snoozed, "ignorada, não pede outra cobrança na rodada seguinte");
    store.restore_card(&card, "d1", now).unwrap();
    assert_eq!(read(&id, now).state, PendingState::Open, "o Desfazer a devolve");
    store.dismiss_card(&card, DismissReason::Later, Some("d2"), now).unwrap();
    assert_eq!(read(&id, at("2026-12-20T12:00:00Z")).state, PendingState::Open, "nada chegou em 2 dias");

    let (later, ignored) = charge("owed:f");
    store.dismiss_card(&ignored, DismissReason::Later, Some("d3"), now).unwrap();
    store.snooze_pending(&later, at("2026-12-25T12:00:00Z"), now).unwrap();
    store.restore_card(&ignored, "d3", now).unwrap();
    assert_eq!(read(&later, now).snooze_until.as_deref(), Some("2026-12-25T12:00:00Z"), "o Desfazer não apaga o adiamento feito depois");
}

#[test]
fn owed_follows_its_own_switch() {
    let (_dir, store) = open();
    let now = at("2026-12-16T15:00:00Z");
    let (kept, _) = store.track_pending(owed("owed:a", "2026-12-16T14:00:00Z", Some("2026-12-17")), now).unwrap();
    store.save_settings(Settings { watch_owed: false, ..Settings::default() }, now).unwrap();
    assert_eq!(store.track_pending(owed("owed:b", "2026-12-16T14:00:00Z", None), now).unwrap_err().code, "assistant_pending_unwatched");
    let later = store.pendings(&[kept.id], at("2026-12-19T12:00:00Z")).unwrap().pop().unwrap();
    assert_eq!(later.state, PendingState::Resolved, "a guardada não abre depois de o dono desligar");
    store.save_settings(Settings::default(), now).unwrap();
    let (seen, _) = store.track_pending(owed("owed:d", "2026-12-10T14:00:00Z", None), now).unwrap();
    store.save_settings(Settings { watch_owed: false, ..Settings::default() }, now).unwrap();
    store.snooze_pending(&seen.id, at("2026-12-17T12:00:00Z"), now).unwrap();
    assert_eq!(store.pendings(&[seen.id], at("2026-12-17T12:00:00Z")).unwrap()[0].state, PendingState::Open, "o adiamento do dono volta mesmo desligado");
    let nobody = Track { who: None, ..owed("owed:c", "2026-12-16T14:00:00Z", None) };
    assert_eq!(store.track_pending(nobody, now).unwrap_err().status, 400);
    assert!(Promise::new(Some("amanhã"), "2026-12-16T14:00:00Z", &chrono_tz::UTC).is_err());
}

#[test]
fn pending_linked_card_is_never_loose() {
    let (_dir, store) = open();
    let now = at("2026-12-16T12:00:00Z");
    let linked = store.add_message(MessageKind::Assistant, "", None, Some(reply()), now).unwrap().card.unwrap().id;
    store.add_message(MessageKind::Assistant, "", None, Some(task()), now).unwrap();
    let (first, _) = store.track_pending(Track { reply_card: Some(linked.clone()), ..track("slack:C1:1", "2026-12-16T09:00:00Z") }, now).unwrap();
    let (second, _) = store.track_pending(track("slack:C1:2", "2026-12-16T10:00:00Z"), now).unwrap();
    assert_eq!(store.loose_card_count().unwrap(), 1, "o cartão citado é a própria pendência");
    let ids: Vec<String> = store.open_pendings(now).unwrap().into_iter().map(|p| p.id).collect();
    assert_eq!(ids, [second.id.clone(), first.id], "da mais nova para a mais velha");
    assert!(store.held_cards().unwrap().is_empty(), "o da aberta aparece nela");
    store.resolve_pending(&ids[1], now).unwrap();
    assert_eq!(store.loose_card_count().unwrap(), 1, "o rascunho da pendência fechada não volta como cartão solto");
    assert_eq!(store.held_cards().unwrap(), [linked]);
}
