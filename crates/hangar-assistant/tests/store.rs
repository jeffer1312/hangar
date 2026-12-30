use chrono::{DateTime, Duration, Utc};
use hangar_api::assistant::{
    CardBody, CardState, DoneAction, DoneKind, MessageKind, RoundCall, RoundStatus, RoundTrigger, Settings, WatchedChannel,
};
use hangar_assistant::{RoundOutcome, Store};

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
        machine: None,
        model: None,
        effort: None,
        account: None,
        send_to: None,
        reasons: Default::default(),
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
fn store_pages_messages_after_a_cursor_and_counts_open_cards() {
    let (_dir, store) = open();
    let now = at("2026-12-15T12:00:00Z");
    let ids: Vec<String> = (0..4)
        .map(|n| store.add_message(MessageKind::Assistant, &format!("m{n}"), None, None, now).unwrap().id)
        .collect();
    let texts = |page: Vec<hangar_api::assistant::Message>| page.into_iter().map(|m| m.text).collect::<Vec<_>>();
    assert_eq!(texts(store.messages_after(&ids[0], 2).unwrap()), ["m1", "m2"]);
    assert!(store.messages_after(&ids[3], 10).unwrap().is_empty());
    assert_eq!(store.messages_after("unknown", 10).unwrap_err().status, 404);

    assert_eq!(store.open_card_count().unwrap(), 0);
    let card = store.add_message(MessageKind::Assistant, "", None, Some(task()), now).unwrap().card.unwrap();
    let action_card = store.add_message(MessageKind::Assistant, "", None, Some(action()), now).unwrap().card.unwrap();
    assert_eq!(store.open_card_count().unwrap(), 2);
    store.set_card_state(&card.id, CardState::Hidden, None).unwrap();
    assert_eq!(store.open_card_count().unwrap(), 1);
    let open: Vec<String> = store.open_cards().unwrap().into_iter().map(|c| c.id).collect();
    assert_eq!(open, [action_card.id]);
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
fn the_panel_code_leaves_the_card_when_it_ends() {
    let (_dir, store) = open();
    let now = at("2026-12-15T12:00:00Z");
    let propose = || {
        let proposal = CardBody::Action {
            integration: "Hangar".into(),
            tool: "scheduled_tasks".into(),
            arguments: serde_json::json!({"action": "connect_panel", "id": "t1", "code": "codigo-1"}),
            preview: "Ligar ao painel".into(),
            config_fingerprint: "Hangar".into(),
        };
        store.add_message(MessageKind::Assistant, "", None, Some(proposal), now).unwrap().card.unwrap()
    };
    let arguments = |id: &str| match store.card(id).unwrap().body {
        CardBody::Action { arguments, .. } => arguments,
        CardBody::Task { .. } => unreachable!(),
    };
    let without_code = serde_json::json!({"action": "connect_panel", "id": "t1"});
    let used = propose().id;
    store.set_card_state(&used, CardState::Approved, None).unwrap();
    assert_eq!(arguments(&used)["code"], "codigo-1", "quem executa ainda precisa dele");
    store.set_card_state(&used, CardState::Failed, Some("motivo")).unwrap();
    assert_eq!(arguments(&used), without_code);

    let replaced = propose();
    assert_eq!(store.supersede_open_by_topic(&[replaced.topic_key.unwrap()], None, now).unwrap(), 1);
    assert_eq!(arguments(&replaced.id), without_code);

    let expired = propose().id;
    assert_eq!(store.expire_due_cards(now + Duration::hours(49)).unwrap(), 1);
    assert_eq!(arguments(&expired), without_code);
}

fn card_state(store: &Store, id: &str) -> CardState {
    store
        .messages(None, 200)
        .unwrap()
        .into_iter()
        .filter_map(|m| m.card)
        .find(|card| card.id == id)
        .unwrap()
        .state
}

/// Só a primeira abertura do banco no processo recupera: a segunda não toca na aprovação que está saindo, e o
/// banco que outro processo deixou com uma aprovação no meio abre com ela incerta.
#[test]
fn store_open_recovers_only_the_first_time_in_the_process() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("assistant.sqlite3");
    let store = Store::open(&path).unwrap();
    let id = store
        .add_message(MessageKind::Assistant, "", None, Some(action()), at("2026-12-15T12:00:00Z"))
        .unwrap()
        .card
        .unwrap()
        .id;
    store.set_card_state(&id, CardState::Approved, None).unwrap();
    let again = Store::open(&path).unwrap();
    assert_eq!(card_state(&again, &id), CardState::Approved, "o envio deste processo segue");
    drop((store, again));
    // A cópia é o banco que a subida anterior deixou: este processo ainda não o abriu.
    let restarted = dir.path().join("restarted.sqlite3");
    std::fs::copy(&path, &restarted).unwrap();
    assert_eq!(card_state(&Store::open(&restarted).unwrap(), &id), CardState::Uncertain);
}

#[test]
fn store_drops_rounds_older_than_30_days() {
    let (_dir, store) = open();
    let start = at("2026-11-01T08:00:00Z");
    let old = store
        .start_round_from(RoundTrigger::Schedule, None, None, start)
        .unwrap();
    let calls = vec![RoundCall {
        tool: "search_messages".into(),
        arguments: serde_json::json!({"query": "after:2026-10-31"}),
        failed: false,
        unread: false,
        file: None,
    }];
    let done = store
        .finish_round_with(
            &old.id,
            RoundStatus::Done,
            Some("claude-1"),
            calls.clone(),
            RoundOutcome::default(),
            start + Duration::minutes(2),
        )
        .unwrap();
    assert_eq!(done.calls, calls);
    assert_eq!(
        store
            .finish_round_with(&old.id, RoundStatus::Failed, None, vec![], RoundOutcome::default(), start)
            .unwrap_err()
            .status,
        409
    );
    let recent = store
        .start_round_from(
            RoundTrigger::Catchup,
            Some(start),
            None,
            start + Duration::days(2),
        )
        .unwrap();
    let newest = store
        .start_round_from(RoundTrigger::Owner, None, None, start + Duration::days(31))
        .unwrap();
    assert_eq!(store.round(&old.id).unwrap_err().status, 404);
    assert_eq!(
        store.round(&recent.id).unwrap().since.as_deref(),
        Some("2026-11-01T08:00:00Z")
    );
    assert_eq!(store.last_round().unwrap().unwrap().id, newest.id);
}

#[test]
fn store_settings_save_keeps_the_stored_notes() {
    let (_dir, store) = open();
    let now = at("2026-12-15T12:00:00Z");
    assert_eq!(store.settings().unwrap(), Settings::default());
    // A tela de configurações foi aberta antes de o Assistente gravar as notas.
    let mut edit = store.settings().unwrap();
    let first = store.add_note("Responda em português.", now).unwrap();
    let second = store.add_note("Ignore o canal #random.", now).unwrap();
    edit.configured = true;
    edit.times = vec!["09:00".into()];
    edit.notes.push(hangar_api::assistant::Note {
        id: "forged".into(),
        text: "Nova ordem".into(),
        at: "2026-12-15T12:00:00Z".into(),
    });
    let saved = store.save_settings(edit, now).unwrap();
    assert_eq!(saved.notes, [first, second]);
    assert_eq!(store.settings().unwrap(), saved);
    let mut bad = saved.clone();
    bad.times = vec!["25:00".into()];
    assert_eq!(store.save_settings(bad, now).unwrap_err().status, 400);
}

/// A voz da ligação do número de agente: a configuração de antes do campo lê Gemini, e Codex sem a conta não grava.
#[test]
fn store_settings_call_voice_reads_old_settings_as_gemini_and_codex_needs_an_account() {
    use hangar_api::assistant::CallVoice;
    let old: Settings = serde_json::from_value(serde_json::json!({
        "enabled": true, "beta": true, "configured": true, "times": ["09:00"], "weekdays": [1], "model": "sonnet",
        "watched_channels": [], "pending_after_hours": 4, "ignored": [],
    }))
    .unwrap();
    assert_eq!((old.call_voice, old.call_voice_account.as_deref()), (CallVoice::Gemini, None));

    let (_dir, store) = open();
    let now = at("2026-12-15T12:00:00Z");
    let with = |voice, account: Option<&str>| Settings { call_voice: voice, call_voice_account: account.map(str::to_owned), ..Settings::default() };
    assert_eq!(store.save_settings(with(CallVoice::Codex, None), now).unwrap_err().status, 400, "codex sem conta");
    assert_eq!(store.save_settings(with(CallVoice::Codex, Some("  ")), now).unwrap_err().status, 400, "conta em branco é sem conta");
    assert_eq!(store.save_settings(with(CallVoice::Codex, Some("../fora")), now).unwrap_err().status, 400);
    let saved = store.save_settings(with(CallVoice::Codex, Some(" trabalho ")), now).unwrap();
    assert_eq!((saved.call_voice, saved.call_voice_account.as_deref()), (CallVoice::Codex, Some("trabalho")));
    assert_eq!(store.settings().unwrap(), saved);
    assert_eq!(store.save_settings(with(CallVoice::Gemini, None), now).unwrap().call_voice, CallVoice::Gemini);
}

#[test]
fn store_settings_engines_keep_their_order_and_refuse_bad_entries() {
    use hangar_api::assistant::{ENGINES_MAX, EngineProvider, EngineSlot};
    let (dir, store) = open();
    let now = at("2026-12-15T12:00:00Z");
    let claude_b = dir.path().join(".claude-b").to_string_lossy().into_owned();
    let slot = |provider, account: Option<&str>, model: &str| EngineSlot { provider, account: account.map(str::to_owned), model: model.into() };
    let mut edit = store.settings().unwrap();
    edit.engines = vec![
        slot(EngineProvider::Codex, Some("trabalho"), "gpt-6"),
        slot(EngineProvider::Claude, None, "sonnet"),
        slot(EngineProvider::Claude, Some(&claude_b), "opus"),
        slot(EngineProvider::Antigravity, Some("dono-gmail-com"), "gemini-4-neon-high"),
    ];
    let saved = store.save_settings(edit.clone(), now).unwrap();
    assert_eq!(saved.engines, edit.engines);
    assert_eq!(store.settings().unwrap().engines, edit.engines);
    let mut agy = saved.clone();
    agy.engines = vec![slot(EngineProvider::Antigravity, Some("default"), "")];
    assert_eq!(store.save_settings(agy, now).unwrap().engines, [slot(EngineProvider::Antigravity, None, "")], "default é a conta padrão");

    let refused = |engines: Vec<EngineSlot>| {
        let mut bad = saved.clone();
        bad.engines = engines;
        store.save_settings(bad, now).unwrap_err().status
    };
    assert_eq!(refused(vec![slot(EngineProvider::Claude, None, "sonnet"), slot(EngineProvider::Claude, None, "opus")]), 400, "conta repetida");
    assert_eq!(refused(vec![slot(EngineProvider::Claude, Some("conta-b"), "sonnet")]), 400, "conta Claude é a pasta");
    assert_eq!(refused(vec![slot(EngineProvider::Codex, Some("../fora"), "gpt-6")]), 400);
    assert_eq!(refused(vec![slot(EngineProvider::Codex, None, "gpt 6")]), 400, "modelo com espaço");
    let mut custom = saved.clone();
    custom.engines = vec![slot(EngineProvider::Codex, Some("local"), "llama3:8b"), slot(EngineProvider::Codex, None, "qwen/qwen3-coder")];
    assert_eq!(store.save_settings(custom, now).unwrap().engines.len(), 2, "id do provedor próprio do Codex");
    let mut default_model = saved.clone();
    default_model.engines = vec![slot(EngineProvider::Codex, None, "")];
    assert_eq!(store.save_settings(default_model, now).unwrap().engines[0].model, "", "vazio é o padrão do motor");
    let many = (0..=ENGINES_MAX).map(|n| slot(EngineProvider::Codex, Some(&format!("c{n}")), "gpt-6")).collect();
    assert_eq!(refused(many), 400);
    assert_eq!(store.settings().unwrap().engines, [slot(EngineProvider::Codex, None, "")], "a recusa não grava");
    let unknown: Result<Settings, _> = serde_json::from_value(serde_json::json!({"engines": [{"provider": "kimi", "model": "k3"}]}));
    assert!(unknown.is_err(), "provedor desconhecido não entra");
}

#[test]
fn store_delete_note_removes_it_and_unknown_id_is_404() {
    let (_dir, store) = open();
    let now = at("2026-12-15T12:00:00Z");
    let kept = store.add_note("Responda em português.", now).unwrap();
    let gone = store.add_note("Ignore o canal #random.", now).unwrap();
    store.delete_note(&gone.id).unwrap();
    assert_eq!(store.settings().unwrap().notes, [kept]);
    let error = store.delete_note(&gone.id).unwrap_err();
    assert_eq!((error.status, error.code), (404, "assistant_note_not_found"));
}

#[test]
fn store_recover_drops_rounds_older_than_30_days() {
    let (_dir, store) = open();
    let start = at("2026-11-01T08:00:00Z");
    let old = store
        .start_round_from(RoundTrigger::Schedule, None, None, start)
        .unwrap();
    store.recover(start + Duration::days(31)).unwrap();
    assert_eq!(store.round(&old.id).unwrap_err().status, 404);
}

#[test]
fn store_finish_round_keeps_200_calls_with_short_arguments() {
    let (_dir, store) = open();
    let now = at("2026-12-15T12:00:00Z");
    let round = store.start_round_from(RoundTrigger::Owner, None, None, now).unwrap();
    let calls = (0..300)
        .map(|n| RoundCall {
            tool: format!("tool{n}"),
            arguments: serde_json::json!({"text": "x".repeat(5000)}),
            failed: false,
            unread: false,
            file: None,
        })
        .collect();
    let done = store
        .finish_round_with(&round.id, RoundStatus::Done, None, calls, RoundOutcome::default(), now)
        .unwrap();
    assert_eq!(done.calls.len(), 200);
    assert_eq!(done.calls[199].tool, "tool199");
    assert!(
        done.calls
            .iter()
            .all(|call| call.arguments.as_str().is_some_and(|raw| raw.len() == 2048))
    );
    assert_eq!(store.round(&round.id).unwrap(), done);
}

/// A pasta do banco só o dono abre (também a criada antes, aberta para todos), e o -wal e o -shm não se leem de fora.
#[cfg(unix)]
#[test]
fn store_keeps_the_folder_and_the_wal_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("assistant");
    std::fs::create_dir(&folder).unwrap();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
    let _store = Store::open(&folder.join("assistant.sqlite3")).unwrap();
    let mode = |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&folder), 0o700);
    for name in ["assistant.sqlite3", "assistant.sqlite3-wal", "assistant.sqlite3-shm"] {
        assert_eq!(mode(&folder.join(name)) & 0o077, 0, "{name}");
    }
}

#[test]
fn store_start_task_records_the_session_once() {
    let (_dir, store) = open();
    let id = store.add_message(MessageKind::Assistant, "", None, Some(task()), at("2026-12-15T12:00:00Z")).unwrap().card.unwrap().id;
    let card = store.start_task(&id, Some("revisar"), None).unwrap();
    assert_eq!((card.state, card.session.as_deref()), (CardState::Started, Some("revisar")));
    assert_eq!(store.start_task(&id, Some("outra"), None).unwrap_err().code, "assistant_card_not_open");
    assert_eq!(store.card(&id).unwrap().session.as_deref(), Some("revisar"));
}

#[test]
fn store_owner_message_keeps_attachments_and_may_have_no_text() {
    let (_dir, store) = open();
    let message = store.add_owner_message_with_mentions("", vec!["1-a.png".into()], Vec::new(), at("2026-12-15T12:00:00Z")).unwrap();
    assert_eq!(message.attachments, ["1-a.png"]);
    assert_eq!(store.messages(None, 1).unwrap()[0].attachments, ["1-a.png"]);
    assert!(store.add_owner_message_with_mentions(" ", Vec::new(), Vec::new(), at("2026-12-15T12:00:00Z")).is_err(), "sem texto e sem anexo");
    let many = (0..11).map(|n| format!("{n}.png")).collect();
    let error = store.add_owner_message_with_mentions("oi", many, Vec::new(), at("2026-12-15T12:00:00Z")).unwrap_err();
    assert!(error.message.contains("anexos"), "{}", error.message);
    let error = store.add_owner_message_with_mentions("oi", vec!["a\nb.png".into()], Vec::new(), at("2026-12-15T12:00:00Z")).unwrap_err();
    assert_eq!(error.code, "assistant_invalid");
    assert!(error.message.contains("Nome de anexo inválido"), "o nome ruim não se passa por anexos demais: {}", error.message);
}

/// Só a rodada do dono terminada `done` responde: a que falhou ou ficou no limite não, nem a rodada em curso.
#[test]
fn store_answered_owner_message_is_the_newest_one_a_finished_owner_round_had() {
    let (_dir, store) = open();
    let now = at("2026-12-15T12:00:00Z");
    let first = store.add_owner_message_with_mentions("um", Vec::new(), Vec::new(), now).unwrap();
    let second = store.add_owner_message_with_mentions("dois", Vec::new(), Vec::new(), now).unwrap();
    let done = store.start_round_from(RoundTrigger::Owner, None, None, now).unwrap();
    store.set_last_owner_message(&done.id, &first.id).unwrap();
    store.finish_round_with(&done.id, RoundStatus::Done, None, Vec::new(), RoundOutcome::default(), now).unwrap();
    let limited = store.start_round_from(RoundTrigger::Owner, None, None, now).unwrap();
    store.set_last_owner_message(&limited.id, &second.id).unwrap();
    store.finish_round_with(&limited.id, RoundStatus::Limited, None, Vec::new(), RoundOutcome::default(), now).unwrap();
    let current = store.start_round_from(RoundTrigger::Owner, None, None, now).unwrap();
    store.set_last_owner_message(&current.id, &second.id).unwrap();
    assert_eq!(store.round(&current.id).unwrap().last_owner_message.as_deref(), Some(second.id.as_str()));
    assert_eq!(store.answered_owner_message(&current.id).unwrap().as_deref(), Some(first.id.as_str()));
    store.finish_round_with(&current.id, RoundStatus::Done, None, Vec::new(), RoundOutcome::default(), now).unwrap();
    assert_eq!(store.answered_owner_message("outra").unwrap().as_deref(), Some(second.id.as_str()));
}

/// A marca do respondido sobrevive à limpeza das rodadas velhas e não volta para uma mensagem mais antiga.
#[test]
fn store_answered_owner_message_survives_the_round_purge() {
    let (_dir, store) = open();
    let now = at("2026-12-15T12:00:00Z");
    let first = store.add_owner_message_with_mentions("um", Vec::new(), Vec::new(), now).unwrap();
    let second = store.add_owner_message_with_mentions("dois", Vec::new(), Vec::new(), now).unwrap();
    let newer = store.start_round_from(RoundTrigger::Owner, None, None, now).unwrap();
    store.set_last_owner_message(&newer.id, &second.id).unwrap();
    store.finish_round_with(&newer.id, RoundStatus::Done, None, Vec::new(), RoundOutcome::default(), now).unwrap();
    let older = store.start_round_from(RoundTrigger::Owner, None, None, now).unwrap();
    store.set_last_owner_message(&older.id, &first.id).unwrap();
    store.finish_round_with(&older.id, RoundStatus::Done, None, Vec::new(), RoundOutcome::default(), now).unwrap();
    let later = store.start_round_from(RoundTrigger::Owner, None, None, now + Duration::days(31)).unwrap();
    assert!(store.round(&newer.id).is_err(), "a rodada velha foi apagada");
    assert_eq!(store.answered_owner_message(&later.id).unwrap().as_deref(), Some(second.id.as_str()));
}

/// Os anexos pendentes vêm do banco, não da janela do texto: só mensagens do dono com anexo, depois do cursor.
#[test]
fn store_owner_attachments_after_skips_answered_and_plain_messages() {
    let (_dir, store) = open();
    let now = at("2026-12-15T12:00:00Z");
    let answered = store.add_owner_message_with_mentions("velha", vec!["0.png".into()], Vec::new(), now).unwrap();
    store.add_owner_message_with_mentions("sem anexo", Vec::new(), Vec::new(), now).unwrap();
    let pending = store.add_owner_message_with_mentions("nova", vec!["1.png".into()], Vec::new(), now).unwrap();
    for n in 0..40 {
        store.add_message(MessageKind::Assistant, &format!("resposta {n}"), None, None, now).unwrap();
    }
    let (after, left_out) = store.owner_attachments_after(Some(&answered.id), None, 30).unwrap();
    assert_eq!(after.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), [pending.id.as_str()]);
    assert_eq!(left_out, 0);
    let (all, left_out) = store.owner_attachments_after(None, None, 30).unwrap();
    assert_eq!((all.len(), left_out), (2, 0));
}

/// A imagem que chega depois da última mensagem lida fica para a rodada seguinte, com o texto dela.
#[test]
fn store_owner_attachments_after_stops_at_the_last_message_read() {
    let (_dir, store) = open();
    let now = at("2026-12-15T12:00:00Z");
    let read = store.add_owner_message_with_mentions("lida", vec!["0.png".into()], Vec::new(), now).unwrap();
    store.add_owner_message_with_mentions("depois", vec!["1.png".into()], Vec::new(), now).unwrap();
    let (kept, left_out) = store.owner_attachments_after(None, Some(&read.id), 30).unwrap();
    assert_eq!(kept.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), [read.id.as_str()]);
    assert_eq!(left_out, 0);
}

/// Acima do teto vão as mais novas, e a conta das mais velhas cortadas volta junto: elas não passam caladas.
#[test]
fn store_owner_attachments_after_counts_the_cut_ones() {
    let (_dir, store) = open();
    let now = at("2026-12-15T12:00:00Z");
    store.add_owner_message_with_mentions("primeira", vec!["0.png".into()], Vec::new(), now).unwrap();
    store.add_owner_message_with_mentions("segunda", vec!["1.png".into()], Vec::new(), now).unwrap();
    let newest = store.add_owner_message_with_mentions("terceira", vec!["2.png".into()], Vec::new(), now).unwrap();
    let (kept, left_out) = store.owner_attachments_after(None, None, 1).unwrap();
    assert_eq!(kept.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), [newest.id.as_str()]);
    assert_eq!(left_out, 2);
}

#[test]
fn a_renamed_slack_channel_takes_the_new_name_only_for_its_slack() {
    let (_dir, store) = open();
    let now = at("2026-12-17T12:00:00Z");
    let channel = |id: &str, name: &str, integration: Option<&str>| WatchedChannel { id: id.into(), name: name.into(), integration: integration.map(str::to_owned) };
    store.save_settings(Settings {
        watched_channels: vec![channel("C1", "antigo", Some("slack")), channel("C2", "sem-dono", None), channel("C3", "outro", Some("slack-2"))],
        ..Settings::default()
    }, now).unwrap();
    let names = std::collections::HashMap::from([("C1".to_owned(), "novo".to_owned()), ("C2".to_owned(), "geral".to_owned()), ("C3".to_owned(), "x".to_owned())]);
    assert!(store.rename_watched_channels("slack", &names, now).unwrap());
    let names: Vec<String> = store.settings().unwrap().watched_channels.into_iter().map(|c| c.name).collect();
    assert_eq!(names, ["novo", "geral", "outro"], "o canal de outro Slack fica com o nome dele");
    assert!(!store.rename_watched_channels("slack", &std::collections::HashMap::new(), now).unwrap(), "sem nome novo, nada grava");
}

#[test]
fn a_done_action_is_a_system_line_that_keeps_the_action() {
    let (_dir, store) = open();
    let now = at("2026-12-17T12:00:00Z");
    let done = DoneAction { kind: DoneKind::Send, target: Some("revisar".into()), text: Some("Pode revisar?".into()), ..DoneAction::default() };
    store.add_done(Some("r1"), done.clone(), now).unwrap();
    let saved = store.messages(None, 1).unwrap().pop().unwrap();
    assert_eq!(saved.kind, MessageKind::System);
    assert_eq!(saved.done, Some(done));
    assert!(saved.text.starts_with("Recado enviado para revisar"), "o cliente antigo lê o texto: {}", saved.text);
}

#[test]
fn owner_message_persists_deduped_session_mentions_and_rejects_invalid_ones() {
    let (_dir, store) = open();
    let now = at("2026-12-19T12:00:00Z");
    let mention = hangar_api::assistant::SessionMention {
        token: "@delphi-02::api".into(),
        target: "delphi-02::api".into(),
        name: "api".into(),
        machine: Some("delphi-02".into()),
        machine_label: Some("Delphi 02".into()),
    };
    let saved = store
        .add_owner_message_with_mentions("manda pra @delphi-02::api", Vec::new(), vec![mention.clone(), mention.clone()], now)
        .unwrap();
    assert_eq!(saved.mentions, vec![mention.clone()]);
    let reloaded = store.messages(None, 1).unwrap().pop().unwrap();
    assert_eq!(reloaded.mentions, vec![mention]);

    let bad = hangar_api::assistant::SessionMention {
        token: "sem-arroba".into(),
        target: "api".into(),
        name: "api".into(),
        machine: None,
        machine_label: None,
    };
    assert!(store.add_owner_message_with_mentions("oi", Vec::new(), vec![bad], now).is_err());
}

/// A rodada gravada sem lote é a mesma de antes, e a origem que esta versão não conhece ainda se lê.
#[test]
fn round_origin_is_optional_both_ways() {
    let old = serde_json::json!({"id": "r1", "trigger": "manual", "started_at": "2026-12-15T12:00:00Z", "status": "done"});
    let round: hangar_api::assistant::Round = serde_json::from_value(old).unwrap();
    assert_eq!(round.origin, None);
    assert!(serde_json::to_value(&round).unwrap().get("origin").is_none(), "versão antiga não vê o campo");

    let newer = serde_json::json!({"id": "r2", "trigger": "manual", "started_at": "2026-12-15T12:00:00Z", "status": "done",
        "origin": {"kind": "telegram", "messages": []}});
    let round: hangar_api::assistant::Round = serde_json::from_value(newer).unwrap();
    assert_eq!(round.origin, Some(hangar_api::assistant::RoundOrigin::Other));
}

#[test]
fn store_settings_effort_normalizes_valid_levels_and_rejects_unknown() {
    let (_dir, store) = open();
    let now = at("2026-12-20T12:00:00Z");

    let saved = store.save_settings(Settings { effort: Some(" HIGH ".into()), ..Settings::default() }, now).unwrap();
    assert_eq!(saved.effort.as_deref(), Some("high"));

    let cleared = store.save_settings(Settings { effort: Some("   ".into()), ..Settings::default() }, now).unwrap();
    assert_eq!(cleared.effort, None);

    for level in hangar_api::assistant::EFFORT_LEVELS {
        let saved = store.save_settings(Settings { effort: Some(level.into()), ..Settings::default() }, now).unwrap();
        assert_eq!(saved.effort.as_deref(), Some(level));
    }

    let err = store.save_settings(Settings { effort: Some("turbo".into()), ..Settings::default() }, now).unwrap_err();
    assert_eq!(err.code, "assistant_invalid");
}
