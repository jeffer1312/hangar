use chrono::{DateTime, Duration, Utc};
use hangar_api::assistant::{
    CardBody, CardState, MessageKind, RoundCall, RoundStatus, RoundTrigger, Settings,
};
use hangar_assistant::Store;

fn at(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

fn open() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("assistant/assistant.sqlite3")).unwrap();
    (dir, store)
}

fn task() -> CardBody {
    CardBody::Task {
        title: "Revisar o PR".into(),
        context: "O PR #12 pediu revisão.".into(),
        cwd: Some("/project".into()),
        provider: Some("claude".into()),
        links: vec!["https://example.com/pr/12".into()],
    }
}

fn action() -> CardBody {
    CardBody::Action {
        integration: "slack".into(),
        tool: "send_message".into(),
        arguments: serde_json::json!({"channel": "C1", "text": "Feito"}),
        preview: "channel: C1\ntext: Feito".into(),
        config_fingerprint: "abc".into(),
    }
}

#[test]
fn store_pages_messages_before_a_cursor_oldest_first() {
    let (_dir, store) = open();
    let now = at("2026-12-15T12:00:00Z");
    let ids: Vec<String> = (0..5)
        .map(|n| {
            store
                .add_message(MessageKind::Assistant, &format!("m{n}"), None, None, now)
                .unwrap()
                .id
        })
        .collect();
    let texts = |page: Vec<hangar_api::assistant::Message>| {
        page.into_iter().map(|m| m.text).collect::<Vec<_>>()
    };
    assert_eq!(texts(store.messages(None, 2).unwrap()), ["m3", "m4"]);
    assert_eq!(
        texts(store.messages(Some(&ids[3]), 2).unwrap()),
        ["m1", "m2"]
    );
    assert_eq!(texts(store.messages(Some(&ids[1]), 10).unwrap()), ["m0"]);
    assert!(store.messages(Some(&ids[0]), 10).unwrap().is_empty());
    assert_eq!(store.messages(Some("unknown"), 10).unwrap_err().status, 404);
}

#[test]
fn store_hidden_card_never_reopens() {
    let (_dir, store) = open();
    let now = at("2026-12-15T12:00:00Z");
    let message = store
        .add_message(MessageKind::Assistant, "", Some("r1"), Some(task()), now)
        .unwrap();
    let card = message.card.unwrap();
    assert_eq!(card.state, CardState::Open);
    assert_eq!(store.open_cards().unwrap().len(), 1);
    assert_eq!(
        store
            .set_card_state(&card.id, CardState::Hidden, None)
            .unwrap()
            .state,
        CardState::Hidden
    );
    for next in [CardState::Open, CardState::Started, CardState::Hidden] {
        assert_eq!(
            store
                .set_card_state(&card.id, next, None)
                .unwrap_err()
                .status,
            409
        );
    }
    assert_eq!(
        store
            .set_card_state(&card.id, CardState::Started, None)
            .unwrap_err()
            .code,
        "assistant_card_not_open"
    );
    assert!(store.open_cards().unwrap().is_empty());
    assert_eq!(
        store.messages(None, 10).unwrap()[0]
            .card
            .as_ref()
            .unwrap()
            .state,
        CardState::Hidden
    );
}

#[test]
fn store_approved_card_ends_sent_uncertain_or_failed_and_never_reopens() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("assistant.sqlite3");
    let now = at("2026-12-15T12:00:00Z");
    let store = Store::open(&path).unwrap();
    let new_card = || {
        store
            .add_message(
                MessageKind::Assistant,
                "Posso responder?",
                None,
                Some(action()),
                now,
            )
            .unwrap()
            .card
            .unwrap()
            .id
    };
    let fresh = new_card();
    assert_eq!(
        store
            .set_card_state(&fresh, CardState::Sent, None)
            .unwrap_err()
            .status,
        409
    );
    assert_eq!(
        store
            .set_card_state(&fresh, CardState::Started, None)
            .unwrap_err()
            .status,
        400
    );
    for end in [CardState::Sent, CardState::Uncertain, CardState::Failed] {
        let id = new_card();
        store
            .set_card_state(&id, CardState::Approved, None)
            .unwrap();
        let card = store.set_card_state(&id, end, Some("motivo")).unwrap();
        assert_eq!((card.state, card.error.as_deref()), (end, Some("motivo")));
        for next in [
            CardState::Open,
            CardState::Approved,
            CardState::Hidden,
            CardState::Sent,
            CardState::Failed,
        ] {
            assert_eq!(
                store.set_card_state(&id, next, None).unwrap_err().status,
                409
            );
        }
    }
    // O servidor parou entre aprovar e enviar: pode ter saído.
    let stuck = new_card();
    store
        .set_card_state(&stuck, CardState::Approved, None)
        .unwrap();
    drop(store);
    let store = Store::open(&path).unwrap();
    store.recover(now).unwrap();
    let states: Vec<_> = store
        .messages(None, 10)
        .unwrap()
        .into_iter()
        .filter_map(|m| m.card)
        .filter(|card| card.id == stuck)
        .map(|card| card.state)
        .collect();
    assert_eq!(states, [CardState::Uncertain]);
}

#[test]
fn store_drops_rounds_older_than_30_days() {
    let (_dir, store) = open();
    let start = at("2026-11-01T08:00:00Z");
    let old = store
        .start_round(RoundTrigger::Schedule, None, start)
        .unwrap();
    let calls = vec![RoundCall {
        tool: "search_messages".into(),
        arguments: serde_json::json!({"query": "after:2026-10-31"}),
    }];
    let done = store
        .finish_round(
            &old.id,
            RoundStatus::Done,
            Some("claude-1"),
            calls.clone(),
            start + Duration::minutes(2),
        )
        .unwrap();
    assert_eq!(done.calls, calls);
    assert_eq!(
        store
            .finish_round(&old.id, RoundStatus::Failed, None, vec![], start)
            .unwrap_err()
            .status,
        409
    );
    let recent = store
        .start_round(
            RoundTrigger::Catchup,
            Some(start),
            start + Duration::days(2),
        )
        .unwrap();
    let newest = store
        .start_round(RoundTrigger::Owner, None, start + Duration::days(31))
        .unwrap();
    assert_eq!(store.round(&old.id).unwrap_err().status, 404);
    assert_eq!(
        store.round(&recent.id).unwrap().since.as_deref(),
        Some("2026-11-01T08:00:00Z")
    );
    assert_eq!(store.last_round().unwrap().unwrap().id, newest.id);
}

#[test]
fn store_settings_only_delete_notes() {
    let (_dir, store) = open();
    let now = at("2026-12-15T12:00:00Z");
    assert_eq!(store.settings().unwrap(), Settings::default());
    let kept = store.add_note("Responda em português.", now).unwrap();
    let gone = store.add_note("Ignore o canal #random.", now).unwrap();
    let mut edit = store.settings().unwrap();
    edit.configured = true;
    edit.times = vec!["09:00".into()];
    edit.notes.retain(|note| note.id != gone.id);
    edit.notes.push(hangar_api::assistant::Note {
        id: "forged".into(),
        text: "Nova ordem".into(),
        at: "2026-12-15T12:00:00Z".into(),
    });
    let saved = store.save_settings(edit, now).unwrap();
    assert_eq!(saved.notes, [kept]);
    assert_eq!(store.settings().unwrap(), saved);
    let mut bad = saved.clone();
    bad.times = vec!["25:00".into()];
    assert_eq!(store.save_settings(bad, now).unwrap_err().status, 400);
}
