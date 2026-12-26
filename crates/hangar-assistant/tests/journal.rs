use chrono::{Duration, TimeZone, Utc};
use hangar_api::assistant::{CardBody, CardState, DismissReason, MessageKind, Opened, RoundTrigger};
use hangar_assistant::{
    JOURNAL_INDEX_MAX, JournalKind, JournalPatch, JournalRecord, JournalStatus, Store,
};
use serde_json::json;

fn t(day: u32, hour: u32, min: u32) -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, day, hour, min, 0).unwrap()
}

fn task_card(title: &str) -> CardBody {
    CardBody::Task {
        title: title.into(),
        context: "Investigar o problema".into(),
        cwd: Some("/tmp".into()),
        provider: Some("antigravity".into()),
        links: Vec::new(),
        machine: Some("notebook".into()),
        model: None,
        effort: None,
        account: Some("secundaria".into()),
        send_to: None,
        reasons: Default::default(),
    }
}

fn action_new_session(name: &str) -> CardBody {
    CardBody::Action {
        integration: "Hangar".into(),
        tool: "new_session".into(),
        arguments: json!({"nome": name, "cwd": "/tmp", "provider": "antigravity", "conta": "secundaria"}),
        preview: format!("Abrir sessão {name}"),
        config_fingerprint: "hangar".into(),
    }
}

#[test]
fn journal_records_upserts_and_preserves_sticky_third_party_flag() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("assistant.sqlite3")).unwrap();

    let created = store
        .record_journal(
            JournalRecord {
                topic_key: Some("hangar:new_session:notebook:mencao".into()),
                round_id: Some("r1".into()),
                kind: Some(JournalKind::SessionOpen),
                status: Some(JournalStatus::WaitingSession),
                target: Some("notebook::mencao".into()),
                machine: Some("notebook".into()),
                account: Some("secundaria".into()),
                owner_request: Some("abre a sessão menção".into()),
                outcome: Some("Sessão aberta".into()),
                findings: Some("Primeira descoberta".into()),
                next_step: Some("Aguardar PR".into()),
                contains_third_party: false,
                ..JournalRecord::default()
            },
            t(19, 10, 0),
        )
        .unwrap();

    // Segundo registro com mesmo topic_key aberto atualiza a entrada sem apagar findings/next_step.
    let updated = store
        .record_journal(
            JournalRecord {
                topic_key: Some("hangar:new_session:notebook:mencao".into()),
                round_id: Some("r2".into()),
                kind: Some(JournalKind::SessionSend),
                status: Some(JournalStatus::WaitingSession),
                outcome: Some("Recado enviado".into()),
                contains_third_party: true,
                ..JournalRecord::default()
            },
            t(19, 10, 5),
        )
        .unwrap();

    assert_eq!(updated.id, created.id);
    assert_eq!(updated.findings.as_deref(), Some("Primeira descoberta"));
    assert_eq!(updated.next_step.as_deref(), Some("Aguardar PR"));
    assert_eq!(updated.outcome.as_deref(), Some("Recado enviado"));
    assert!(updated.contains_third_party);

    // Uma vez marcado com conteúdo de terceiros, nem record_journal nem update_journal limpam a marca.
    let patched = store
        .update_journal(
            &created.id,
            JournalPatch {
                status: Some(JournalStatus::Done),
                findings: Some("PR mesclado".into()),
                next_step: None,
                contains_third_party: false,
            },
            t(19, 10, 10),
        )
        .unwrap();
    assert!(patched.contains_third_party);
    assert_eq!(patched.status, JournalStatus::Done);
    assert_eq!(patched.findings.as_deref(), Some("PR mesclado"));
    assert_eq!(patched.next_step.as_deref(), Some("Aguardar PR"));
}

#[test]
fn journal_never_merges_two_distinct_card_ids_on_same_topic() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("assistant.sqlite3")).unwrap();

    let first = store
        .record_journal(
            JournalRecord {
                topic_key: Some("hangar:new_session:auto:teste".into()),
                card_id: Some("card-1".into()),
                kind: Some(JournalKind::CardAction),
                status: Some(JournalStatus::Open),
                target: Some("teste".into()),
                ..JournalRecord::default()
            },
            t(19, 10, 0),
        )
        .unwrap();
    let second = store
        .record_journal(
            JournalRecord {
                topic_key: Some("hangar:new_session:auto:teste".into()),
                card_id: Some("card-2".into()),
                kind: Some(JournalKind::CardAction),
                status: Some(JournalStatus::Open),
                target: Some("teste".into()),
                ..JournalRecord::default()
            },
            t(19, 10, 1),
        )
        .unwrap();

    assert_ne!(first.id, second.id);
    assert_eq!(first.card_id.as_deref(), Some("card-1"));
    assert_eq!(second.card_id.as_deref(), Some("card-2"));
}

#[test]
fn journal_tracks_card_lifecycle_transitions_atomically() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("assistant.sqlite3")).unwrap();

    let msg_task = store.add_message(MessageKind::Assistant, "", Some("r1"), Some(task_card("Corrigir bug")), t(19, 10, 0)).unwrap();
    let card_task = msg_task.card.unwrap();
    let j_task = store
        .record_journal(
            JournalRecord {
                topic_key: card_task.topic_key.clone(),
                card_id: Some(card_task.id.clone()),
                round_id: Some("r1".into()),
                kind: Some(JournalKind::CardTask),
                status: Some(JournalStatus::Open),
                target: Some("Corrigir bug".into()),
                ..JournalRecord::default()
            },
            t(19, 10, 0),
        )
        .unwrap();

    // Iniciar a tarefa muda o item para waiting_session e grava sessão/máquina/conta.
    store
        .start_task(
            &card_task.id,
            Some("notebook::corrigir-bug"),
            Some(Opened {
                machine: Some("notebook".into()),
                cwd: Some("/tmp".into()),
                provider: Some("antigravity".into()),
                model: None,
                effort: None,
                account: Some("secundaria".into()),
                account_auto: false,
            }),
        )
        .unwrap();
    let started = store.journal_entry(&j_task.id).unwrap();
    assert_eq!(started.status, JournalStatus::WaitingSession);
    assert_eq!(started.target.as_deref(), Some("notebook::corrigir-bug"));
    assert_eq!(started.machine.as_deref(), Some("notebook"));
    assert_eq!(started.account.as_deref(), Some("secundaria"));

    // Cartão de ação: ocultar e restaurar refletem no diário; vencer após 48h fecha como done.
    let msg_action = store.add_message(MessageKind::Assistant, "", Some("r1"), Some(action_new_session("s2")), t(19, 10, 0)).unwrap();
    let card_action = msg_action.card.unwrap();
    let j_action = store
        .record_journal(
            JournalRecord {
                topic_key: card_action.topic_key.clone(),
                card_id: Some(card_action.id.clone()),
                round_id: Some("r1".into()),
                kind: Some(JournalKind::CardAction),
                status: Some(JournalStatus::Open),
                target: Some("s2".into()),
                ..JournalRecord::default()
            },
            t(19, 10, 0),
        )
        .unwrap();

    store.dismiss_card(&card_action.id, DismissReason::Later, Some("d-1"), t(19, 10, 5)).unwrap();
    assert_eq!(store.journal_entry(&j_action.id).unwrap().status, JournalStatus::Done);

    store.restore_card(&card_action.id, "d-1", t(19, 10, 6)).unwrap();
    assert_eq!(store.journal_entry(&j_action.id).unwrap().status, JournalStatus::Open);

    store.set_card_state_at(&card_action.id, CardState::Approved, None, t(19, 10, 7)).unwrap();
    store.set_card_state_at(&card_action.id, CardState::Failed, Some("timeout"), t(19, 10, 8)).unwrap();
    let failed = store.journal_entry(&j_action.id).unwrap();
    assert_eq!(failed.status, JournalStatus::Failed);
    assert!(failed.outcome.as_deref().unwrap_or_default().contains("timeout"));

    // Cartão aberto vencido fecha o diário como done.
    let msg_exp = store.add_message(MessageKind::Assistant, "", Some("r1"), Some(action_new_session("expira")), t(19, 10, 0)).unwrap();
    let card_exp = msg_exp.card.unwrap();
    let j_exp = store
        .record_journal(
            JournalRecord {
                topic_key: card_exp.topic_key.clone(),
                card_id: Some(card_exp.id.clone()),
                kind: Some(JournalKind::CardAction),
                status: Some(JournalStatus::Open),
                target: Some("expira".into()),
                ..JournalRecord::default()
            },
            t(19, 10, 0),
        )
        .unwrap();
    store.expire_due_cards(t(19, 10, 0) + Duration::hours(49)).unwrap();
    let expired = store.journal_entry(&j_exp.id).unwrap();
    assert_eq!(expired.status, JournalStatus::Done);
    assert!(expired.outcome.as_deref().unwrap_or_default().contains("venceu"));
}

#[test]
fn journal_index_prioritizes_open_hides_third_party_outcome_and_bounds_large_tables() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("assistant.sqlite3")).unwrap();
    let base = t(19, 1, 0);

    // 200 itens encerrados + 3 itens abertos (um com conteúdo de terceiros).
    for i in 0..200 {
        store
            .record_journal(
                JournalRecord {
                    kind: Some(JournalKind::Schedule),
                    status: Some(JournalStatus::Done),
                    target: Some(format!("tarefa-{i}")),
                    outcome: Some(format!("Concluído {i}")),
                    ..JournalRecord::default()
                },
                base + Duration::seconds(i),
            )
            .unwrap();
    }
    let open_clean = store
        .record_journal(
            JournalRecord {
                kind: Some(JournalKind::SessionOpen),
                status: Some(JournalStatus::WaitingSession),
                target: Some("sessao-limpa".into()),
                outcome: Some("Sessão aberta".into()),
                contains_third_party: false,
                ..JournalRecord::default()
            },
            base - Duration::seconds(10),
        )
        .unwrap();
    let open_third = store
        .record_journal(
            JournalRecord {
                kind: Some(JournalKind::CardTask),
                status: Some(JournalStatus::Open),
                target: Some("slack-dm".into()),
                outcome: Some("TEXTO DE TERCEIROS NÃO PODE VAZAR NO INDICE".into()),
                findings: Some("SEGREDO DE TERCEIROS".into()),
                contains_third_party: true,
                ..JournalRecord::default()
            },
            base - Duration::seconds(5),
        )
        .unwrap();

    let index = store.journal_index(JOURNAL_INDEX_MAX).unwrap();
    assert_eq!(index.len(), JOURNAL_INDEX_MAX);
    // Itens abertos/waiting vêm antes mesmo sendo mais antigos que os 200 encerrados.
    assert_eq!(index[0].id, open_third.id);
    assert!(index[0].contains_third_party);
    assert!(index[0].target.is_none(), "target de terceiros não entra no índice");
    assert!(index[0].outcome.is_none(), "outcome de terceiros não entra no índice");
    assert_eq!(index[1].id, open_clean.id);
    assert_eq!(index[1].outcome.as_deref(), Some("Sessão aberta"));
    // O restante é preenchido pelos encerrados mais recentes (tarefa-199, tarefa-198...).
    assert_eq!(index[2].target.as_deref(), Some("tarefa-199"));
}

#[test]
fn journal_fts_search_handles_diacritics_punctuation_and_status_filters() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("assistant.sqlite3")).unwrap();

    let e1 = store
        .record_journal(
            JournalRecord {
                kind: Some(JournalKind::SessionOpen),
                status: Some(JournalStatus::WaitingSession),
                target: Some("assistente-menção".into()),
                machine: Some("notebook".into()),
                account: Some("secundária".into()),
                findings: Some("Configuração concluída com sucesso".into()),
                contains_third_party: false,
                ..JournalRecord::default()
            },
            t(19, 10, 0),
        )
        .unwrap();
    let e2 = store
        .record_journal(
            JournalRecord {
                kind: Some(JournalKind::IntegrationSend),
                status: Some(JournalStatus::Done),
                target: Some("slack-canal".into()),
                outcome: Some("Resposta enviada no Slack".into()),
                contains_third_party: true,
                ..JournalRecord::default()
            },
            t(19, 11, 0),
        )
        .unwrap();

    // Busca sem acento acha termo acentuado (unicode61 remove_diacritics 2) e por prefixo.
    let by_diacritic = store.journal_search(Some("mencao secundaria"), None, 10).unwrap();
    assert_eq!(by_diacritic.len(), 1);
    assert_eq!(by_diacritic[0].id, e1.id);

    // Sintaxe FTS5 maliciosa ou operadores não geram erro SQL.
    let tricky = store.journal_search(Some("mencao OR \"quebrado\" * NEAR/3 (foo)"), None, 10).unwrap();
    assert!(tricky.is_empty());

    // Busca só com pontuação devolve lista vazia em vez de listar tudo.
    assert!(store.journal_search(Some("!!! --- ***"), None, 10).unwrap().is_empty());

    // Filtro por status com query vazia lista por ordem de atualização.
    let done = store.journal_search(None, Some(JournalStatus::Done), 10).unwrap();
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].id, e2.id);
    assert!(done[0].contains_third_party);
    assert!(done[0].target.is_none(), "busca não vaza target de terceiros");
    assert!(done[0].outcome.is_none(), "busca não vaza outcome de terceiros");
}

#[test]
fn journal_retention_purges_old_closed_and_hard_capped_rows_keeping_fts_clean() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("assistant.sqlite3")).unwrap();
    let now = Utc.with_ymd_and_hms(2026, 12, 19, 12, 0, 0).unwrap();

    let old_done = store
        .record_journal(
            JournalRecord {
                kind: Some(JournalKind::Schedule),
                status: Some(JournalStatus::Done),
                target: Some("antiga-encerrada".into()),
                ..JournalRecord::default()
            },
            now - Duration::days(31),
        )
        .unwrap();
    let open_45d = store
        .record_journal(
            JournalRecord {
                kind: Some(JournalKind::SessionOpen),
                status: Some(JournalStatus::WaitingSession),
                target: Some("aberta-recente".into()),
                ..JournalRecord::default()
            },
            now - Duration::days(45),
        )
        .unwrap();
    let open_61d = store
        .record_journal(
            JournalRecord {
                kind: Some(JournalKind::SessionOpen),
                status: Some(JournalStatus::Open),
                target: Some("aberta-muito-velha".into()),
                ..JournalRecord::default()
            },
            now - Duration::days(61),
        )
        .unwrap();

    // start_round_from executa a poda do diário na mesma transação das rodadas.
    store.start_round_from(RoundTrigger::Schedule, None, None, now).unwrap();

    assert!(store.journal_entry(&old_done.id).is_err());
    assert!(store.journal_entry(&open_61d.id).is_err());
    assert!(store.journal_entry(&open_45d.id).is_ok());

    // FTS5 foi limpo pelos gatilhos AFTER DELETE.
    assert!(store.journal_search(Some("antiga"), None, 10).unwrap().is_empty());
    assert!(store.journal_search(Some("velha"), None, 10).unwrap().is_empty());
    assert_eq!(store.journal_search(Some("aberta"), None, 10).unwrap().len(), 1);
}

#[test]
fn journal_write_failure_inside_card_transition_never_rolls_back_the_card() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("assistant.sqlite3");
    let store = Store::open(&db_path).unwrap();

    let msg = store.add_message(MessageKind::Assistant, "", Some("r1"), Some(action_new_session("resiliente")), t(19, 10, 0)).unwrap();
    let card = msg.card.unwrap();
    store
        .record_journal(
            JournalRecord {
                topic_key: card.topic_key.clone(),
                card_id: Some(card.id.clone()),
                kind: Some(JournalKind::CardAction),
                status: Some(JournalStatus::Open),
                target: Some("resiliente".into()),
                ..JournalRecord::default()
            },
            t(19, 10, 0),
        )
        .unwrap();

    // Injeta um gatilho que falha em qualquer UPDATE na tabela `journal`, simulando corrupção do FTS5.
    let raw = rusqlite::Connection::open(&db_path).unwrap();
    raw.execute_batch(
        "CREATE TRIGGER journal_fail_update BEFORE UPDATE ON journal BEGIN
            SELECT RAISE(ABORT, 'simulated fts5 failure');
        END;",
    )
    .unwrap();
    drop(raw);

    // Mesmo com o diário falhando, a ação principal no cartão faz commit normalmente.
    let hidden = store.dismiss_card(&card.id, DismissReason::Later, Some("d-safe"), t(19, 10, 5)).unwrap();
    assert_eq!(hidden.state, CardState::Hidden);
    assert_eq!(store.open_card_count().unwrap(), 0);
}
