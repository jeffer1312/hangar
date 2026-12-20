use chrono::{Duration, TimeZone, Utc};
use hangar_api::assistant::{CardBody, CardState, DismissReason, MessageKind};
use hangar_assistant::{
    ACTION_CARD_TTL_SECS, Store, card_topic_key, hangar_action_topic_key, integration_action_topic_key,
    session_open_topic_key,
};
use serde_json::json;

fn action_new_session(name: &str) -> CardBody {
    CardBody::Action {
        integration: "Hangar".into(),
        tool: "new_session".into(),
        arguments: json!({"nome": name, "cwd": "/tmp", "provider": "antigravity"}),
        preview: format!("Abrir sessão {name}"),
        config_fingerprint: "hangar".into(),
    }
}

fn task_card(title: &str) -> CardBody {
    CardBody::Task {
        title: title.into(),
        context: "Fazer o ajuste pedido".into(),
        cwd: Some("/tmp".into()),
        provider: Some("claude".into()),
        links: Vec::new(),
        machine: None,
        model: None,
        effort: None,
        account: None,
        send_to: None,
        reasons: Default::default(),
    }
}

#[test]
fn seen_mark_clears_unseen_count_while_keeping_open_cards() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("assistant.sqlite3")).unwrap();
    let t0 = Utc.with_ymd_and_hms(2026, 12, 19, 10, 0, 0).unwrap();

    store.add_message(MessageKind::Assistant, "c1", None, Some(action_new_session("s1")), t0).unwrap();
    store.add_message(MessageKind::Assistant, "c2", None, Some(task_card("Tarefa A")), t0 + Duration::seconds(5)).unwrap();
    assert_eq!(store.open_card_count().unwrap(), 2);
    assert_eq!(store.unseen_open_card_count().unwrap(), 2);

    store.mark_cards_seen(None).unwrap();
    assert_eq!(store.open_card_count().unwrap(), 2);
    assert_eq!(store.unseen_open_card_count().unwrap(), 0);

    // Novo cartão depois da abertura volta a contar só ele.
    store.add_message(MessageKind::Assistant, "c3", None, Some(task_card("Tarefa B")), t0 + Duration::seconds(10)).unwrap();
    assert_eq!(store.open_card_count().unwrap(), 3);
    assert_eq!(store.unseen_open_card_count().unwrap(), 1);
}

#[test]
fn same_topic_supersedes_old_card_and_start_task_or_direct_action_closes_open_card() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("assistant.sqlite3")).unwrap();
    let t0 = Utc.with_ymd_and_hms(2026, 12, 19, 10, 0, 0).unwrap();

    let first = store
        .add_message(MessageKind::Assistant, "", None, Some(action_new_session("filtro-canais")), t0)
        .unwrap()
        .card
        .unwrap();
    let second = store
        .add_message(MessageKind::Assistant, "", None, Some(action_new_session("filtro-canais")), t0 + Duration::seconds(30))
        .unwrap()
        .card
        .unwrap();

    let first_now = store.card(&first.id).unwrap();
    assert_eq!(first_now.state, CardState::Hidden);
    assert!(first_now.is_superseded());
    assert_eq!(first_now.superseded_by.as_deref(), Some(second.id.as_str()));
    assert_eq!(store.card(&second.id).unwrap().state, CardState::Open);
    assert_eq!(store.open_card_count().unwrap(), 1);

    // Iniciar uma tarefa abrindo a mesma sessão fecha o cartão de ação aberto.
    let task = store
        .add_message(MessageKind::Assistant, "", None, Some(task_card("Ajustar filtro")), t0 + Duration::seconds(40))
        .unwrap()
        .card
        .unwrap();
    store.start_task(&task.id, Some("filtro-canais"), None).unwrap();
    let second_now = store.card(&second.id).unwrap();
    assert_eq!(second_now.state, CardState::Hidden);
    assert!(second_now.is_superseded());
    assert_eq!(second_now.superseded_by.as_deref(), Some(task.id.as_str()));
    assert_eq!(store.open_card_count().unwrap(), 0);

    // Ação direta fecha cartão aberto do mesmo assunto.
    let direct_target = store
        .add_message(MessageKind::Assistant, "", None, Some(action_new_session("outra-sessao")), t0 + Duration::seconds(50))
        .unwrap()
        .card
        .unwrap();
    let key = hangar_action_topic_key("new_session", &json!({"nome": "outra-sessao"})).unwrap();
    assert_eq!(key, session_open_topic_key(None, "outra-sessao"));
    assert_eq!(store.supersede_open_by_topic(&[key], None, t0 + Duration::seconds(60)).unwrap(), 1);
    let direct_now = store.card(&direct_target.id).unwrap();
    assert_eq!(direct_now.state, CardState::Hidden);
    assert!(direct_now.is_superseded());
    assert_eq!(direct_now.superseded_by.as_deref(), Some("direct"));
}

#[test]
fn action_cards_expire_after_48h_while_tasks_never_expire() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("assistant.sqlite3")).unwrap();
    let t0 = Utc.with_ymd_and_hms(2026, 12, 19, 10, 0, 0).unwrap();

    let action = store
        .add_message(MessageKind::Assistant, "", None, Some(action_new_session("exp-sess")), t0)
        .unwrap()
        .card
        .unwrap();
    let task = store
        .add_message(MessageKind::Assistant, "", None, Some(task_card("Não vence")), t0)
        .unwrap()
        .card
        .unwrap();

    assert!(action.expires_at.is_some());
    assert!(task.expires_at.is_none());

    // Antes do prazo, nenhum vence.
    assert_eq!(store.next_card_expiry().unwrap(), Some(t0 + Duration::seconds(ACTION_CARD_TTL_SECS)));
    assert_eq!(store.expire_due_cards(t0 + Duration::seconds(ACTION_CARD_TTL_SECS - 1)).unwrap(), 0);
    assert_eq!(store.open_card_count().unwrap(), 2);

    // Depois do prazo, só a ação vence; a tarefa segue aberta.
    assert_eq!(store.expire_due_cards(t0 + Duration::seconds(ACTION_CARD_TTL_SECS + 1)).unwrap(), 1);
    let action_now = store.card(&action.id).unwrap();
    assert_eq!(action_now.state, CardState::Hidden);
    assert!(action_now.is_expired());
    assert_eq!(store.card(&task.id).unwrap().state, CardState::Open);
    assert_eq!(store.next_card_expiry().unwrap(), None);

    // Tentar aprovar cartão vencido retorna 409 assistant_card_expired.
    let err = store.set_card_state(&action.id, CardState::Approved, None).unwrap_err();
    assert_eq!((err.status, err.code), (409, "assistant_card_expired"));
}

#[test]
fn batch_dismiss_and_restore_work_for_both_action_and_task_cards() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("assistant.sqlite3")).unwrap();
    let t0 = Utc.with_ymd_and_hms(2026, 12, 19, 10, 0, 0).unwrap();

    let action = store
        .add_message(MessageKind::Assistant, "", None, Some(action_new_session("lote-1")), t0)
        .unwrap()
        .card
        .unwrap();
    let task = store
        .add_message(MessageKind::Assistant, "", None, Some(task_card("Lote tarefa")), t0 + Duration::seconds(2))
        .unwrap()
        .card
        .unwrap();

    let items = store.open_card_items(t0 + Duration::seconds(5)).unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].card.id, task.id, "mais novo primeiro");

    let ids = vec![action.id.clone(), task.id.clone()];
    let (dismissal, dismissed) = store
        .dismiss_cards_batch(&ids, Some(DismissReason::Later), None, t0 + Duration::seconds(10))
        .unwrap();
    assert_eq!(dismissed.len(), 2);
    assert_eq!(store.open_card_count().unwrap(), 0);
    assert_eq!(store.card(&action.id).unwrap().state, CardState::Hidden);
    assert_eq!(store.card(&task.id).unwrap().state, CardState::Hidden);

    let restored = store.restore_cards_batch(&ids, &dismissal, t0 + Duration::seconds(15)).unwrap();
    assert_eq!(restored.len(), 2);
    assert_eq!(store.open_card_count().unwrap(), 2);
    assert_eq!(store.card(&action.id).unwrap().state, CardState::Open);
    assert_eq!(store.card(&task.id).unwrap().state, CardState::Open);
}

#[test]
fn expiry_persists_on_hide_and_blocks_restore_after_deadline_or_supersede() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("assistant.sqlite3")).unwrap();
    let t0 = Utc.with_ymd_and_hms(2026, 12, 19, 10, 0, 0).unwrap();

    // Ocultar uma ação já vencida confirma o vencimento no banco antes de responder 409.
    let overdue = store.add_message(MessageKind::Assistant, "", None, Some(action_new_session("atrasada")), t0).unwrap().card.unwrap();
    let after = t0 + Duration::seconds(ACTION_CARD_TTL_SECS + 5);
    let err = store.hide_card(&overdue.id, Some("d1"), after).unwrap_err();
    assert_eq!((err.status, err.code), (409, "assistant_card_expired"));
    let saved = store.card(&overdue.id).unwrap();
    assert_eq!(saved.state, CardState::Hidden);
    assert!(saved.is_expired());

    // Descartada antes do prazo e restaurada depois: não reabre como aberta.
    let near = store.add_message(MessageKind::Assistant, "", None, Some(action_new_session("quase-vence")), t0).unwrap().card.unwrap();
    let (dismissal, _) = store.dismiss_cards_batch(&[near.id.clone()], None, Some("d-near"), t0 + Duration::seconds(ACTION_CARD_TTL_SECS - 1)).unwrap();
    let restored = store.restore_cards_batch(&[near.id.clone()], &dismissal, after).unwrap();
    assert!(restored.is_empty());
    assert!(store.card(&near.id).unwrap().is_expired());

    // Descartada e depois substituída por cartão novo do mesmo assunto: Desfazer não reabre.
    let hidden = store.add_message(MessageKind::Assistant, "", None, Some(action_new_session("mesmo-assunto")), t0).unwrap().card.unwrap();
    let (d_hidden, _) = store.dismiss_cards_batch(&[hidden.id.clone()], None, Some("d-hid"), t0 + Duration::seconds(5)).unwrap();
    let _newer = store.add_message(MessageKind::Assistant, "", None, Some(action_new_session("mesmo-assunto")), t0 + Duration::seconds(10)).unwrap().card.unwrap();
    let reopened = store.restore_cards_batch(&[hidden.id.clone()], &d_hidden, t0 + Duration::seconds(15)).unwrap();
    assert!(reopened.is_empty());
    assert!(store.card(&hidden.id).unwrap().is_superseded());
}

#[test]
fn topic_keys_require_thread_identity_for_external_channels_and_separate_auto_from_local() {
    assert_eq!(
        integration_action_topic_key("Slack", "send_message", &json!({"channel": "C123", "text": "oi"})),
        None
    );
    assert!(
        integration_action_topic_key("Slack", "send_message", &json!({"channel": "C123", "thread_ts": "1700.1", "text": "oi"})).is_some()
    );
    let bare_email = CardBody::Action {
        integration: "Gmail".into(),
        tool: "send".into(),
        arguments: json!({"to": "a@b.com"}),
        preview: "email".into(),
        config_fingerprint: "fp".into(),
    };
    assert_eq!(card_topic_key(&bare_email), None);
    assert_ne!(
        session_open_topic_key(Some("auto"), "sess"),
        session_open_topic_key(Some("local"), "sess"),
    );
    assert_eq!(
        session_open_topic_key(None, "sess"),
        session_open_topic_key(Some("auto"), "sess"),
    );
    // Dois pedidos distintos para a mesma sessão não colidem.
    assert_ne!(
        hangar_action_topic_key("send", &json!({"alvo": "work", "texto": "Rodar testes"})),
        hangar_action_topic_key("send", &json!({"alvo": "work", "texto": "Abrir PR"})),
    );
    let t1 = CardBody::Task {
        title: "Rodar testes".into(), context: "c".into(), cwd: None, provider: None, links: Vec::new(),
        machine: None, model: None, effort: None, account: None, send_to: Some("work".into()), reasons: Default::default(),
    };
    let t2 = CardBody::Task {
        title: "Abrir PR".into(), context: "c".into(), cwd: None, provider: None, links: Vec::new(),
        machine: None, model: None, effort: None, account: None, send_to: Some("work".into()), reasons: Default::default(),
    };
    assert_ne!(card_topic_key(&t1), card_topic_key(&t2));
}
