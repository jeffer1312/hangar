use chrono::{DateTime, Utc};
use hangar_scheduled_tasks::{Outcome, Schedule, Status, Store, Target, TaskInput, Visibility};
fn at(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}
fn input() -> TaskInput {
    TaskInput {
        name: "Relatório".into(),
        prompt: "Revise as mudanças.".into(),
        enabled: true,
        schedule: Schedule::Interval { minutes: 5 },
        target: Target::New {
            launch: serde_json::json!({"cwd":"/project"}),
            worktree: false,
            base: None,
            session_name: None,
        },
        visibility: Visibility::Visible,
        card: Default::default(),
    }
}
#[test]
fn storage_reserves_once_before_effect_and_restart_marks_uncertain() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    let now = at("2026-11-12T12:00:00Z");
    let later = at("2026-11-12T15:00:00Z");
    let store = Store::open(&path).unwrap();
    let task = store.create(input(), now, &Utc).unwrap();
    let attempt = store.reserve(&task.id, later, &Utc, false).unwrap();
    assert_eq!(store.list().unwrap()[0].last_status, Status::Dispatching);
    assert_eq!(
        store.list().unwrap()[0].next_run_at.as_deref(),
        Some("2026-11-12T15:05:00+00:00")
    );
    assert_eq!(
        store
            .reserve(&task.id, later, &Utc, true)
            .unwrap_err()
            .status,
        409
    );
    drop(store);
    let store = Store::open(&path).unwrap();
    store.recover(at("2026-11-13T12:00:00Z")).unwrap();
    assert_eq!(store.list().unwrap()[0].last_status, Status::Uncertain);
    assert!(store.reserve(&task.id, later, &Utc, false).is_err());
    assert!(
        !store
            .finish(
                &attempt,
                Outcome {
                    status: Status::Sent,
                    error: None,
                    session: Some("created".into()),
                    disable: false,
                    conversation: None,
                },
                at("2026-11-12T12:00:00Z"),
            )
            .unwrap()
    );
}
#[test]
fn storage_revision_pause_delete_and_failed_attempt_do_not_replay() {
    let dir = tempfile::tempdir().unwrap();
    let now = at("2026-11-12T12:00:00Z");
    let store = Store::open(&dir.path().join("tasks.sqlite")).unwrap();
    let task = store.create(input(), now, &Utc).unwrap();
    let paused = store
        .set_enabled(&task.id, false, task.revision, now, &Utc)
        .unwrap();
    assert_eq!(
        store
            .set_enabled(&task.id, true, task.revision, now, &Utc)
            .unwrap_err()
            .status,
        409
    );
    assert!(store.reserve(&task.id, now, &Utc, false).is_err());
    let attempt = store.reserve(&task.id, now, &Utc, true).unwrap();
    // A execução não sobe a revisão: ela é da edição da pessoa.
    store.delete(&task.id, paused.revision).unwrap();
    assert!(
        !store
            .finish(
                &attempt,
                Outcome {
                    status: Status::Failed,
                    error: Some("falhou".into()),
                    session: None,
                    disable: false,
                    conversation: None,
                },
                at("2026-11-12T12:00:00Z"),
            )
            .unwrap()
    );
    assert!(store.list().unwrap().is_empty());
}
#[test]
fn storage_independent_connections_cannot_reserve_the_same_attempt() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    let now = at("2026-11-12T12:00:00Z");
    let first = Store::open(&path).unwrap();
    let task = first.create(input(), now, &Utc).unwrap();
    let second = Store::open(&path).unwrap();
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let one = {
        let barrier = barrier.clone();
        let id = task.id.clone();
        std::thread::spawn(move || {
            barrier.wait();
            first.reserve(&id, now, &Utc, true)
        })
    };
    barrier.wait();
    let two = second.reserve(&task.id, now, &Utc, true);
    assert_ne!(one.join().unwrap().is_ok(), two.is_ok());
}
#[test]
fn storage_once_due_during_shutdown_is_reserved_on_return_and_never_replayed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    let now = at("2026-11-12T12:00:00Z");
    let store = Store::open(&path).unwrap();
    let mut request = input();
    request.schedule = Schedule::Once {
        at: "2026-11-12T13:00:00Z".into(),
    };
    let task = store.create(request, now, &Utc).unwrap();
    drop(store);
    let store = Store::open(&path).unwrap();
    store.recover(at("2026-11-13T12:00:00Z")).unwrap();
    let later = at("2026-11-13T12:00:00Z");
    let attempt = store.reserve(&task.id, later, &Utc, false).unwrap();
    assert_eq!(store.list().unwrap()[0].next_run_at, None);
    store
        .finish(
            &attempt,
            Outcome {
                status: Status::Failed,
                error: Some("Recusada".into()),
                session: None,
                disable: false,
                conversation: None,
            },
            later,
        )
        .unwrap();
    // Sem repetição na hora: a falha comprovada só volta como nova tentativa marcada.
    assert!(store.reserve(&task.id, later, &Utc, false).is_err());
    assert_eq!(store.list().unwrap()[0].next_run_at.as_deref(), Some("2026-11-13T12:01:00+00:00"));
}
#[test]
fn storage_internal_launch_fields_are_never_persisted() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("tasks.sqlite")).unwrap();
    for key in [
        "creator",
        "link",
        "prewarm",
        "take_reserved_name",
        "remember_provider",
        "initial_prompt",
        "api_key",
    ] {
        let mut request = input();
        if let Target::New { launch, .. } = &mut request.target {
            launch[key] = serde_json::json!("forbidden");
        }
        assert_eq!(
            store
                .create(request, at("2026-11-12T12:00:00Z"), &Utc)
                .unwrap_err()
                .status,
            400
        );
    }
    assert!(store.list().unwrap().is_empty());
}
#[test]
fn storage_update_refuses_a_new_past_once_but_keeps_editing_the_unchanged_one() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("tasks.sqlite")).unwrap();
    let now = at("2026-11-12T12:00:00Z");
    let mut request = input();
    request.schedule = Schedule::Once {
        at: "2026-11-12T13:00:00Z".into(),
    };
    let task = store.create(request.clone(), now, &Utc).unwrap();
    let later = at("2026-11-13T12:00:00Z");
    let mut past = request.clone();
    past.schedule = Schedule::Once {
        at: "2026-11-13T11:00:00Z".into(),
    };
    assert_eq!(
        store
            .update(&task.id, past, false, task.revision, later, &Utc)
            .unwrap_err()
            .status,
        400
    );
    let mut renamed = request;
    renamed.name = "Histórica".into();
    // O mesmo instante escrito em outro fuso, como o desktop reenvia.
    renamed.schedule = Schedule::Once {
        at: "2026-11-12T10:00:00-03:00".into(),
    };
    let edited = store
        .update(&task.id, renamed, false, task.revision, later, &Utc)
        .unwrap();
    assert_eq!(edited.input.name, "Histórica");
}
#[test]
fn storage_manual_run_before_the_once_date_keeps_the_scheduled_run() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("tasks.sqlite")).unwrap();
    let now = at("2026-11-12T12:00:00Z");
    let mut request = input();
    request.schedule = Schedule::Once {
        at: "2026-11-13T08:00:00Z".into(),
    };
    let task = store.create(request, now, &Utc).unwrap();
    let scheduled = task.next_run_at.clone();
    assert!(scheduled.is_some());
    store.reserve(&task.id, now, &Utc, true).unwrap();
    assert_eq!(store.list().unwrap()[0].next_run_at, scheduled);
}
#[test]
fn storage_failed_new_conversation_without_session_drops_the_reserved_name() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("tasks.sqlite")).unwrap();
    let now = at("2026-11-12T12:00:00Z");
    let task = store.create(input(), now, &Utc).unwrap();
    let attempt = store.reserve(&task.id, now, &Utc, true).unwrap();
    assert!(
        store
            .finish(
            &attempt,
            Outcome {
                    status: Status::Failed,
                    error: Some("abertura recusada".into()),
                    session: None,
                    disable: false,
                    conversation: None,
                },
            at("2026-11-12T12:00:00Z"),
        )
            .unwrap()
    );
    assert_eq!(store.list().unwrap()[0].last_session, None);
}
#[test]
fn storage_uncertain_new_conversation_without_session_records_no_name() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("tasks.sqlite")).unwrap();
    let now = at("2026-11-12T12:00:00Z");
    let task = store.create(input(), now, &Utc).unwrap();
    let attempt = store.reserve(&task.id, now, &Utc, true).unwrap();
    assert!(
        store
            .finish(
            &attempt,
            Outcome {
                    status: Status::Uncertain,
                    error: Some("sem resposta".into()),
                    session: None,
                    disable: false,
                    conversation: None,
                },
            at("2026-11-12T12:00:00Z"),
        )
            .unwrap()
    );
    assert_eq!(store.list().unwrap()[0].last_session, None);
}
#[test]
fn storage_repeated_request_id_returns_the_first_task_even_on_an_old_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    // Arquivo do formato anterior, sem a coluna request_id.
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("CREATE TABLE scheduled_tasks (id TEXT PRIMARY KEY, body TEXT NOT NULL);")
        .unwrap();
    let now = at("2026-11-12T12:00:00Z");
    let store = Store::open(&path).unwrap();
    let first = store
        .create_with_request(input(), Some("req-1"), now, &Utc)
        .unwrap();
    let again = store
        .create_with_request(input(), Some("req-1"), now, &Utc)
        .unwrap();
    assert_eq!(again.id, first.id);
    let mut changed = input();
    changed.name = "Outra".into();
    let conflict = store
        .create_with_request(changed, Some("req-1"), now, &Utc)
        .unwrap_err();
    assert_eq!(
        (conflict.status, conflict.code),
        (409, "scheduled_request_conflict")
    );
    assert_eq!(store.list().unwrap().len(), 1);
    assert_eq!(store.find_request("req-1").unwrap().unwrap().id, first.id);
    store
        .create_with_request(input(), Some("req-2"), now, &Utc)
        .unwrap();
    store.create(input(), now, &Utc).unwrap();
    assert_eq!(store.list().unwrap().len(), 3);
    let long = "a".repeat(65);
    for invalid in ["", "com espaço", long.as_str()] {
        assert_eq!(
            store
                .create_with_request(input(), Some(invalid), now, &Utc)
                .unwrap_err()
                .status,
            400
        );
    }
    drop(store);
    let store = Store::open(&path).unwrap();
    assert_eq!(store.find_request("req-1").unwrap().unwrap().id, first.id);
}

/// O arquivo de antes do dono por tarefa: o que já existia continua do dono, e a do convidado nasce dele.
#[test]
fn storage_migration_keeps_old_tasks_as_the_owners() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    let connection = rusqlite::Connection::open(&path).unwrap();
    connection
        .execute_batch("CREATE TABLE scheduled_tasks (id TEXT PRIMARY KEY, body TEXT NOT NULL, request_id TEXT);")
        .unwrap();
    let body = serde_json::json!({"id":"0123456789abcdef0123456789abcdef","revision":1,"name":"Antiga","prompt":"Revise.",
        "enabled":true,"schedule":{"kind":"interval","minutes":5},"target":{"kind":"new","launch":{"cwd":"/project"},"worktree":false},
        "next_run_at":null,"last_run_at":null,"last_status":"never","last_error":null,"last_session":null});
    connection
        .execute(
            "INSERT INTO scheduled_tasks(id, body, request_id) VALUES (?1, ?2, 'req-old')",
            rusqlite::params![body["id"].as_str().unwrap(), body.to_string()],
        )
        .unwrap();
    drop(connection);
    let now = at("2026-11-12T12:00:00Z");
    let store = Store::open(&path).unwrap();
    let old = store.list().unwrap();
    assert_eq!((old.len(), old[0].input.name.as_str(), old[0].guest.as_deref()), (1, "Antiga", None));
    let guest = store.create_as(input(), None, Some("ana"), now, &Utc).unwrap();
    assert_eq!(guest.guest.as_deref(), Some("ana"));
    let reopened = Store::open(&path).unwrap();
    let owners: Vec<_> = reopened.list().unwrap().into_iter().map(|task| task.guest).collect();
    assert_eq!(owners, vec![None, Some("ana".to_owned())]);
    let other = reopened.create_as(input(), Some("req-old"), Some("ana"), now, &Utc).unwrap_err();
    assert_eq!(other.code, "scheduled_request_conflict", "o pedido do dono não volta ao convidado");
}

/// A conversa nova leva o nome da tarefa saneado (minúsculas, sem acento, hífens, até 64 bytes); sem nada que sobre, `tarefa`.
#[test]
fn storage_new_conversation_is_named_after_the_task() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("tasks.sqlite")).unwrap();
    let now = at("2026-11-12T12:00:00Z");
    for (name, expected) in [
        ("Revisão diária do PR", "revisao-diaria-do-pr".to_owned()),
        ("!!!", "tarefa".to_owned()),
        (&"Relatório ".repeat(12), format!("{}rela", "relatorio-".repeat(6))),
    ] {
        let task = store.create(TaskInput { name: name.to_owned(), ..input() }, now, &Utc).unwrap();
        let attempt = store.reserve(&task.id, now, &Utc, true).unwrap();
        assert_eq!(attempt.session_name, expected, "{name}");
        assert!(attempt.session_name.len() <= 64 && hangar_core::ids::valid_session_name(&attempt.session_name));
    }
}

/// O destino de sessão segue a vida nova sem subir a revisão; a edição feita durante o envio vence.
#[test]
fn storage_rebind_follows_the_session_without_touching_the_revision() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("tasks.sqlite")).unwrap();
    let now = at("2026-11-12T12:00:00Z");
    let bound = Target::Session { name: "revisao".into(), session_key: Some("k-old".into()), conversation: Some("c-old".into()) };
    let task = store.create(TaskInput { target: bound.clone(), ..input() }, now, &Utc).unwrap();
    let followed = Target::Session { name: "revisao".into(), session_key: Some("k-new".into()), conversation: Some("c-new".into()) };
    assert!(store.rebind(&task.id, &bound, followed.clone()).unwrap());
    let row = store.get(&task.id).unwrap();
    assert_eq!((row.input.target, row.revision), (followed.clone(), task.revision));
    let other = Target::Session { name: "outra".into(), session_key: Some("k-x".into()), conversation: None };
    assert!(!store.rebind(&task.id, &bound, other).unwrap(), "o destino já não é o que a execução leu");
    assert_eq!(store.get(&task.id).unwrap().input.target, followed);
}

#[test]
fn storage_edit_without_target_keeps_the_followed_target() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("tasks.sqlite")).unwrap();
    let now = at("2026-11-12T12:00:00Z");
    let session = |key: &str| Target::Session { name: "api".into(), session_key: Some(key.into()), conversation: None };
    let mut first = input();
    first.target = session("k1");
    let task = store.create(first.clone(), now, &Utc).unwrap();
    assert!(store.rebind(&task.id, &session("k1"), session("k2")).unwrap());
    let renamed = TaskInput { name: "Outra".into(), ..first };
    let saved = store.update(&task.id, renamed, true, task.revision, now, &Utc).unwrap();
    assert_eq!(saved.input.target, session("k2"), "a edição sem destino não desfaz o destino seguido");
}

/// Uma linha gravada por outra versão: some só ela, com o motivo, e continua intocada no arquivo.
#[test]
fn storage_unreadable_row_does_not_stop_the_others_and_stays_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    let now = at("2026-11-12T12:00:00Z");
    let store = Store::open(&path).unwrap();
    let newer = store.create_as(input(), Some("req-newer"), Some("ana"), now, &Utc).unwrap();
    let kept = store.create(TaskInput { name: "Outra".into(), ..input() }, now, &Utc).unwrap();
    store.reserve(&kept.id, now, &Utc, true).unwrap();
    let raw = rusqlite::Connection::open(&path).unwrap();
    let body = |id: &str| -> String {
        raw.query_row("SELECT body FROM scheduled_tasks WHERE id=?1", [id], |row| row.get(0)).unwrap()
    };
    let readable = body(&newer.id);
    let mut changed: serde_json::Value = serde_json::from_str(&readable).unwrap();
    changed["schedule"] = serde_json::json!({"kind": "monthly", "day": 3});
    raw.execute("UPDATE scheduled_tasks SET body=?2 WHERE id=?1", rusqlite::params![newer.id, changed.to_string()]).unwrap();

    store.recover(at("2026-11-13T12:00:00Z")).unwrap();
    let (tasks, unreadable) = store.list_all().unwrap();
    assert_eq!(tasks.iter().map(|task| (task.id.as_str(), task.last_status)).collect::<Vec<_>>(), vec![(kept.id.as_str(), Status::Uncertain)]);
    assert_eq!(tasks[0].next_run_at, kept.next_run_at, "o horário das outras não muda");
    assert_eq!(unreadable.len(), 1);
    assert_eq!((unreadable[0].id.as_str(), unreadable[0].name.as_deref(), unreadable[0].guest.as_deref()),
        (newer.id.as_str(), Some("Relatório"), Some("ana")));
    assert!(unreadable[0].reason.contains("monthly"), "{}", unreadable[0].reason);
    assert_eq!(body(&newer.id), changed.to_string(), "a recuperação não regrava o que não leu");

    // As ações sobre ela são recusadas sem dizer que o armazenamento caiu, e a criação dela não se repete.
    for error in [
        store.reserve(&newer.id, now, &Utc, true).unwrap_err(),
        store.delete(&newer.id, newer.revision).unwrap_err(),
        store.create_as(input(), Some("req-newer"), Some("ana"), now, &Utc).unwrap_err(),
    ] {
        assert_eq!((error.status, error.code), (409, "scheduled_task_unreadable"));
    }
    assert_eq!(store.owner(&newer.id).unwrap().as_deref(), Some("ana"));

    raw.execute("UPDATE scheduled_tasks SET body=?2 WHERE id=?1", rusqlite::params![newer.id, readable]).unwrap();
    let (tasks, unreadable) = store.list_all().unwrap();
    assert_eq!((tasks.len(), unreadable.len()), (2, 0), "legível de novo, volta sozinha");
}

#[test]
fn storage_delete_without_revision_only_reaches_the_unreadable_row() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    let now = at("2026-11-12T12:00:00Z");
    let store = Store::open(&path).unwrap();
    let kept = store.create(input(), now, &Utc).unwrap();
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("INSERT INTO scheduled_tasks(id, body) VALUES ('broken', '{'), ('binary', x'00ff');")
        .unwrap();
    assert_eq!(store.list_all().unwrap().1.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(), vec!["broken", "binary"]);
    assert_eq!(store.delete_unreadable(&kept.id).unwrap_err().status, 400, "a legível exige a revisão");
    store.delete_unreadable("broken").unwrap();
    store.delete_unreadable("binary").unwrap();
    assert_eq!(store.delete_unreadable("broken").unwrap_err().status, 404);
    let (tasks, unreadable) = store.list_all().unwrap();
    assert_eq!((tasks.len(), unreadable.len()), (1, 0));
}

/// O motivo vai ao registro e à tela: diz o campo ou o tipo, nunca o texto gravado.
#[test]
fn storage_unreadable_reason_leaves_the_stored_text_out() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    let store = Store::open(&path).unwrap();
    let task = store.create(input(), at("2026-11-12T12:00:00Z"), &Utc).unwrap();
    let raw = rusqlite::Connection::open(&path).unwrap();
    let body: String = raw.query_row("SELECT body FROM scheduled_tasks", [], |row| row.get(0)).unwrap();
    let mut body: serde_json::Value = serde_json::from_str(&body).unwrap();
    body["enabled"] = serde_json::json!("texto \"só\" da pessoa");
    raw.execute("UPDATE scheduled_tasks SET body=?2 WHERE id=?1", rusqlite::params![task.id, body.to_string()]).unwrap();
    let (_, unreadable) = store.list_all().unwrap();
    assert_eq!(unreadable.len(), 1);
    assert!(!unreadable[0].reason.contains("pessoa") && unreadable[0].reason.contains("boolean"), "{}", unreadable[0].reason);
}

#[test]
fn storage_card_fields_survive_an_edit_that_does_not_mention_them() {
    use hangar_scheduled_tasks::{CardFields, TaskPatch};
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("tasks.sqlite")).unwrap();
    let now = at("2026-11-12T12:00:00Z");
    let card = CardFields { step: Some("Fazer o vídeo".into()), title: None };
    let task = store.create(TaskInput { card: card.clone(), ..input() }, now, &Utc).unwrap();
    let patch = |raw: serde_json::Value, base: TaskInput| serde_json::from_value::<TaskPatch>(raw).unwrap().apply(base);
    let renamed = store.update(&task.id, patch(serde_json::json!({"name": "Outro"}), task.input), true, task.revision, now, &Utc).unwrap();
    assert_eq!(renamed.input.card, card);
    let cleared = store.update(&task.id, patch(serde_json::json!({"card": {}}), renamed.input), true, renamed.revision, now, &Utc).unwrap();
    assert!(cleared.input.card.is_empty());
    assert!(!serde_json::to_value(&cleared).unwrap().as_object().unwrap().contains_key("card"), "versão anterior segue lendo a tarefa");
    for bad in ["", " ", "a\nb", "x".repeat(257).as_str()] {
        assert!(store.create(TaskInput { card: CardFields { step: None, title: Some(bad.into()) }, ..input() }, now, &Utc).is_err(), "{bad:?}");
    }
}

/// O registro sai da reserva: é o que a conversa mostra quando o pedido chega.
#[test]
fn storage_card_of_a_timed_task_says_when_it_repeats_and_the_first_sentence() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("tasks.sqlite")).unwrap();
    let now = at("2026-11-12T12:00:00Z");
    let task = store.create(TaskInput { prompt: "Revise as mudanças. Depois avise.".into(), ..input() }, now, &Utc).unwrap();
    let sent = store.reserve(&task.id, now, &Utc, true).unwrap().card;
    assert_eq!((sent.tag, sent.shown.as_str()), (None, "Revise as mudanças. Depois avise."));
    assert_eq!((sent.card.source.as_str(), sent.card.schedule), ("schedule", Some(serde_json::json!({"kind": "interval", "minutes": 5}))));
    assert_eq!((sent.card.task_id, sent.card.title.as_str(), sent.card.step), (task.id, "Revise as mudanças.", None));
    // A chave cruza o corte do rótulo.
    let card = hangar_scheduled_tasks::CardFields { step: Some("Publicar com a chave password=hunter2-hunter2".into()), title: Some("Rode com password=hunter2".into()) };
    let task = store.create(TaskInput { card, ..input() }, now, &Utc).unwrap();
    let card = store.reserve(&task.id, now, &Utc, true).unwrap().card.card;
    assert_eq!((card.step.as_deref(), card.title.as_str()), (Some("Publicar com a chave password=***"), "Rode com password=***"));
}
