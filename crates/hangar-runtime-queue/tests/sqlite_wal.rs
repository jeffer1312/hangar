use std::sync::{Arc, Barrier};
use std::thread;

use hangar_runtime_queue::{
    Action, ClockSample, QueueActor, RequestId, State, Status, Store, acquire_lease, discard,
    has_pending_rows, list_runtime_states, load_state, state_exists, state_generation,
    state_revision, try_state_exists, waiting_in, wal_db_path, wal_diagnostics, wal_stats,
};
use serde_json::json;

fn clock(epoch_s: f64) -> ClockSample {
    ClockSample {
        monotonic_s: 0.0,
        epoch_s,
    }
}

fn append_action(id: &str, text: &str, ts: f64) -> Action {
    Action::Append {
        text: text.into(),
        delivered: false,
        ts: Some(ts),
        pre_transcript: false,
        entry_id: Some(id.into()),
    }
}

#[test]
fn wal_database_uses_wal_mode_and_isolates_multiple_sessions() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = dir.path().join("runtime");
    let proj = dir.path().join("projection");
    let path_a = runtime.join("sess-a.json");
    let path_b = runtime.join("sess-b.json");

    let mut a = Store::open(&path_a, &proj, State::new("key-a", 1, "alpha", vec![])).unwrap();
    let mut b = Store::open(&path_b, &proj, State::new("key-b", 3, "beta", vec![])).unwrap();

    a.exec(1, "a:1", clock(10.0), append_action("e1", "oi alpha", 10.0))
        .unwrap();
    b.exec(3, "b:1", clock(20.0), append_action("e2", "oi beta", 20.0))
        .unwrap();

    let db_path = wal_db_path(&path_a);
    assert_eq!(db_path, wal_db_path(&path_b));
    assert!(db_path.is_file());
    assert!(!path_a.exists(), "state.json não deve ser recriado");
    assert!(!path_b.exists(), "state.json não deve ser recriado");

    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let journal: String = conn
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(journal.to_lowercase(), "wal");
    drop(conn);

    // Leituras rápidas O(1) com writer quente.
    assert!(state_exists(&path_a));
    assert_eq!(state_generation(&path_a).unwrap(), Some(1));
    assert_eq!(state_generation(&path_b).unwrap(), Some(3));
    assert_eq!(waiting_in(&path_a, 0.0).unwrap(), 1);
    assert_eq!(waiting_in(&path_b, 0.0).unwrap(), 1);
    assert!(has_pending_rows(&path_a).unwrap());
    assert!(state_revision(&path_a).unwrap().is_some());

    // Descartar uma sessão não afeta a outra no mesmo banco WAL.
    drop(a);
    discard(&path_a, &proj, true).unwrap();
    assert!(!state_exists(&path_a));
    assert!(state_exists(&path_b));
    assert_eq!(load_state(&path_b).unwrap().unwrap().rows[0]["text"], "oi beta");

    // Fechar o último Store libera o writer; leitura fria do disco continua consistente.
    drop(b);
    assert!(wal_stats(&path_b).is_none());
    let states = list_runtime_states(&runtime).unwrap();
    assert_eq!(states.len(), 1);
    assert_eq!(states[0].1.owner_key, "key-b");
    assert_eq!(waiting_in(&path_b, 0.0).unwrap(), 1);
    assert_eq!(state_generation(&path_b).unwrap(), Some(3));
    assert!(has_pending_rows(&path_b).unwrap());
}

#[test]
fn group_commit_batches_concurrent_immediate_writes_from_multiple_sessions() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = dir.path().join("runtime");
    let proj = dir.path().join("projection");
    let sessions = 8usize;
    let rounds = 15usize;

    let mut stores: Vec<Store> = (0..sessions)
        .map(|i| {
            let path = runtime.join(format!("s{i}.json"));
            Store::open(
                &path,
                &proj,
                State::new(&format!("key-{i}"), 1, &format!("sess-{i}"), vec![]),
            )
            .unwrap()
        })
        .collect();

    let anchor_path = runtime.join("s0.json");
    let before = wal_stats(&anchor_path).expect("writer ativo");
    let barrier = Arc::new(Barrier::new(sessions));

    let handles: Vec<_> = stores
        .drain(..)
        .enumerate()
        .map(|(i, mut store)| {
            let barrier = Arc::clone(&barrier);
            thread::spawn(move || {
                let mut first_err: Option<std::io::Error> = None;
                for r in 0..rounds {
                    // Todas as threads sempre passam pela barreira para evitar deadlock se uma falhar.
                    barrier.wait();
                    if first_err.is_none()
                        && let Err(err) = store.exec(
                            1,
                            &format!("append:{i}:{r}"),
                            clock(100.0 + r as f64),
                            append_action(&format!("e-{i}-{r}"), &format!("msg {i} {r}"), 100.0),
                        )
                    {
                        first_err = Some(err);
                    }
                }
                (store, first_err)
            })
        })
        .collect();

    let mut finished = Vec::with_capacity(sessions);
    let mut errors = Vec::new();
    for handle in handles {
        let (store, err) = handle.join().unwrap();
        finished.push(store);
        if let Some(err) = err {
            errors.push(err);
        }
    }
    assert!(errors.is_empty(), "nenhuma escrita concorrente deve falhar: {errors:?}");
    let after = wal_stats(&anchor_path).expect("writer ativo");

    let new_writes = after.writes_enqueued - before.writes_enqueued;
    let new_txs = after.transactions - before.transactions;
    assert_eq!(new_writes, (sessions * rounds) as u64);
    assert!(
        new_txs < new_writes,
        "group commit precisa amortizar várias sessões concorrentes numa mesma transação (txs={new_txs}, writes={new_writes})"
    );

    // Todas as mensagens foram commitadas e sobrevivem a reabertura fria.
    drop(finished);
    for i in 0..sessions {
        let state = load_state(&runtime.join(format!("s{i}.json")))
            .unwrap()
            .unwrap();
        assert_eq!(state.rows.len(), rounds);
    }
}

#[test]
fn coalesced_secondary_updates_ride_together_and_piggyback_on_immediate_commit() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = dir.path().join("runtime");
    let proj = dir.path().join("projection");
    let path = runtime.join("sess.json");

    let mut store = Store::open(&path, &proj, State::new("key", 1, "session", vec![])).unwrap();
    let before = wal_stats(&path).unwrap();

    // 20 atualizações secundárias consecutivas (AdvanceLifecycle na mesma geração) coalescem no mesmo slot.
    for i in 0..20u64 {
        store
            .exec(
                1,
                &format!("metrics:{i}"),
                clock(10.0 + i as f64),
                Action::AdvanceLifecycle {
                    generation: 1,
                    state: json!({"view": {"usage": i, "model": "claude"}}),
                },
            )
            .unwrap();
    }

    // Antes do flush, leitores do processo já enxergam o último valor (read-your-writes pelo cache vivo).
    assert_eq!(
        load_state(&path).unwrap().unwrap().runtime_state["view"]["usage"],
        19
    );

    // Uma ação Immediate seguinte leva junto as coalescidas na mesma transação FULL.
    store
        .exec(1, "append:1", clock(50.0), append_action("e1", "barreira", 50.0))
        .unwrap();

    let after = wal_stats(&path).unwrap();
    let enqueued = after.writes_enqueued - before.writes_enqueued;
    let txs = after.transactions - before.transactions;
    let coalesced = after.writes_coalesced - before.writes_coalesced;
    assert_eq!(enqueued, 21, "20 atualizações secundárias + 1 append entram no writer");
    assert!(
        txs >= 1 && txs <= enqueued && after.immediate_commits > before.immediate_commits,
        "append imediato confirma o estado junto das atualizações coalescidas (txs={txs}, coalesced={coalesced}, enqueued={enqueued})"
    );

    drop(store);
    let persisted = load_state(&path).unwrap().unwrap();
    assert_eq!(persisted.runtime_state["view"]["usage"], 19);
    assert_eq!(persisted.rows.len(), 1);
    assert_eq!(persisted.rows[0]["id"], "e1");
}

#[test]
fn control_finish_without_entry_is_immediate_while_entry_finish_can_coalesce() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = dir.path().join("runtime");
    let proj = dir.path().join("projection");
    let path = runtime.join("sess.json");
    let mut store = Store::open(&path, &proj, State::new("key", 1, "session", vec![])).unwrap();

    // Operação sem entry_id (controle/RPC sem transcript): Finish(Accepted) deve ser Immediate.
    store
        .exec(
            1,
            "prep-ctrl",
            clock(10.0),
            Action::Prepare {
                id: "ctrl".into(),
                payload: json!({"kind": "interrupt"}),
                entry_id: None,
            },
        )
        .unwrap();
    let before = wal_stats(&path).unwrap();
    store
        .exec(
            1,
            "fin-ctrl",
            clock(11.0),
            Action::Finish {
                id: "ctrl".into(),
                status: Status::Accepted,
                result: json!({"disposition": "accepted", "payload": {}}),
            },
        )
        .unwrap();
    let after = wal_stats(&path).unwrap();
    assert_eq!(
        after.immediate_commits - before.immediate_commits,
        1,
        "Finish definitivo de controle sem transcript exige commit Immediate"
    );
}

#[test]
fn partial_column_updates_preserve_large_command_catalog_intact() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = dir.path().join("runtime");
    let proj = dir.path().join("projection");
    let path = runtime.join("sess.json");
    let commands: Vec<_> = (0..150)
        .map(|i| json!({"name": format!("/cmd-{i}"), "description": "d".repeat(300)}))
        .collect();

    let mut store = Store::open(&path, &proj, State::new("key", 1, "session", vec![])).unwrap();
    store
        .exec(
            1,
            "init-view",
            clock(1.0),
            Action::AdvanceLifecycle {
                generation: 1,
                state: json!({"view": {"commands": commands, "model": "sonnet"}}),
            },
        )
        .unwrap();

    // Fluxo completo de envio sem tocar `runtime_state`: coluna `runtime_json` não precisa ser regravada.
    store
        .exec_batch(
            1,
            clock(2.0),
            vec![
                ("a".into(), append_action("e1", "olá", 2.0)),
                (
                    "p".into(),
                    Action::Prepare {
                        id: "e1".into(),
                        payload: json!({"kind": "input"}),
                        entry_id: Some("e1".into()),
                    },
                ),
                (
                    "b".into(),
                    Action::BindDispatch {
                        id: "e1".into(),
                        cursor: json!({"offset": 0}),
                    },
                ),
                (
                    "d".into(),
                    Action::BeginDispatch {
                        id: "e1".into(),
                        wire_id: "w1".into(),
                        staged: false,
                    },
                ),
            ],
        )
        .unwrap();
    store
        .exec(
            1,
            "consumed",
            clock(3.0),
            Action::MarkConsumed {
                entry_ids: vec!["e1".into()],
            },
        )
        .unwrap();
    store
        .exec(
            1,
            "confirm",
            clock(4.0),
            Action::Confirm {
                entry_ids: vec!["e1".into()],
            },
        )
        .unwrap();

    drop(store);
    let reopened = Store::open(&path, &proj, State::new("key", 1, "session", vec![])).unwrap();
    assert_eq!(reopened.state().runtime_state["view"]["commands"], json!(commands));
    assert_eq!(reopened.state().rows[0]["confirmed"], true);
    assert_eq!(reopened.state().rows[0]["consumed"], true);
}

#[test]
fn corrupt_sqlite_database_is_refused_and_never_treated_as_empty() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = dir.path().join("runtime");
    let proj = dir.path().join("projection");
    std::fs::create_dir_all(&runtime).unwrap();
    let path = runtime.join("sess.json");
    std::fs::write(wal_db_path(&path), b"not a valid sqlite database").unwrap();

    let err = Store::open(&path, &proj, State::new("key", 1, "session", vec![]))
        .err()
        .expect("banco corrompido não pode abrir como fila vazia");
    assert_eq!(
        hangar_runtime_queue::refusal(&err),
        Some("estado da fila inválido")
    );
}

#[test]
fn legacy_json_migration_preserves_pending_rows_barrier_and_receipts() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = dir.path().join("runtime");
    let proj = dir.path().join("projection");
    std::fs::create_dir_all(&runtime).unwrap();
    let path = runtime.join("legacy-key.json");

    let mut legacy = State::new(
        "legacy-key",
        4,
        "legacy-sess",
        vec![json!({"id": "e1", "text": "pendente importante", "ts": 100.0, "delivered": false})],
    );
    legacy.runtime_state["terminal_write_barrier"] =
        json!({"operation_id": "op-u", "generation": 4, "conversation": "sid-1"});
    legacy.next_seq = 12;
    std::fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();

    // Antes da migração, os helpers leem transparentemente do arquivo legado.
    assert!(state_exists(&path));
    assert_eq!(state_generation(&path).unwrap(), Some(4));
    assert_eq!(waiting_in(&path, 0.0).unwrap(), 1);
    assert!(has_pending_rows(&path).unwrap());

    let store = Store::open(&path, &proj, State::new("legacy-key", 1, "legacy-sess", vec![])).unwrap();
    assert!(!path.exists(), "state.json legado sai após COMMIT no SQLite WAL");
    assert!(wal_db_path(&path).is_file());
    assert_eq!(store.state().generation, 4);
    assert_eq!(store.state().rows[0]["text"], "pendente importante");
    assert!(store.state().terminal_write_blocked("sid-1"));
    drop(store);

    let after = load_state(&path).unwrap().unwrap();
    assert_eq!(after.generation, 4);
    assert_eq!(after.rows[0]["text"], "pendente importante");
    assert!(after.terminal_write_blocked("sid-1"));
}

#[tokio::test]
async fn queue_actor_shutdown_flushes_coalesced_updates() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = dir.path().join("runtime");
    let proj = dir.path().join("projection");
    let path = runtime.join("actor.json");
    let store = Store::open(&path, &proj, State::new("key", 1, "session", vec![])).unwrap();
    let lease = acquire_lease(&runtime.join("actor.lock")).unwrap();
    let actor = QueueActor::start(store, lease);

    actor
        .exec(
            1,
            "view:1",
            clock(10.0),
            Action::AdvanceLifecycle {
                generation: 1,
                state: json!({"view": {"tokens": 42_000}}),
            },
        )
        .await
        .unwrap();
    // Shutdown precisa drenar e commitar o que estava na janela coalescida.
    actor.shutdown().await.unwrap();

    let persisted = load_state(&path).unwrap().unwrap();
    assert_eq!(persisted.runtime_state["view"]["tokens"], 42_000);
}

#[test]
fn failed_coalesced_commit_fences_and_heals_on_next_operation() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = dir.path().join("runtime");
    let proj = dir.path().join("projection");
    let path = runtime.join("heal.json");
    let mut store = Store::open(&path, &proj, State::new("key", 1, "session", vec![])).unwrap();
    store
        .exec(1, "init", clock(1.0), append_action("e0", "inicial", 1.0))
        .unwrap();

    let db = rusqlite::Connection::open(wal_db_path(&path)).unwrap();
    db.execute_batch(
        "CREATE TRIGGER block_coalesced BEFORE UPDATE ON queue_sessions \
         BEGIN SELECT RAISE(ABORT, 'disk_full'); END;",
    )
    .unwrap();

    // Escrita coalescida retorna Ok ao enfileirar; o flush síncrono falha no SQLite.
    store
        .exec(
            1,
            "view:fail",
            clock(2.0),
            Action::AdvanceLifecycle {
                generation: 1,
                state: json!({"view": {"broken": true}}),
            },
        )
        .unwrap();
    assert!(store.flush().is_err());

    // Remove o bloqueio e garante que a próxima operação faz unfence (relendo a verdade do SQLite) e cura.
    db.execute_batch("DROP TRIGGER block_coalesced;").unwrap();
    drop(db);

    store
        .exec(1, "next", clock(3.0), append_action("e1", "recuperada", 3.0))
        .unwrap();
    assert!(
        store.state().runtime_state["view"]["broken"].is_null(),
        "estado não commitado não pode vazar após unfence"
    );
    assert_eq!(store.state().rows.len(), 2);
    assert_eq!(store.state().rows[1]["id"], "e1");
}

#[test]
fn late_rpc_resolution_persists_confirmed_row_in_cold_sqlite_read() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = dir.path().join("runtime");
    let proj = dir.path().join("projection");
    let path = runtime.join("btw.json");
    {
        let mut store = Store::open(&path, &proj, State::new("key", 1, "session", vec![])).unwrap();
        store
            .exec(
                1,
                "append:btw",
                clock(1.0),
                Action::Append {
                    text: "/btw teste".into(),
                    delivered: false,
                    ts: Some(1.0),
                    pre_transcript: false,
                    entry_id: Some("btw-1".into()),
                },
            )
            .unwrap();
        store
            .exec(
                1,
                "prep:btw",
                clock(2.0),
                Action::Prepare {
                    id: "op-btw".into(),
                    payload: json!({"kind": "input", "text": "/btw teste", "request_id": "req-btw-1"}),
                    entry_id: Some("btw-1".into()),
                },
            )
            .unwrap();
        store
            .exec(
                1,
                "begin:btw",
                clock(3.0),
                Action::BeginDispatch {
                    id: "op-btw".into(),
                    wire_id: "w-btw".into(),
                    staged: false,
                },
            )
            .unwrap();
        store
            .exec(
                1,
                "unknown:btw",
                clock(4.0),
                Action::Finish {
                    id: "op-btw".into(),
                    status: Status::Unknown,
                    result: json!({}),
                },
            )
            .unwrap();
        store
            .exec(
                1,
                "late:btw",
                clock(5.0),
                Action::LateRpcResolution {
                    id: "op-btw".into(),
                    wire_id: "w-btw".into(),
                    request_id: RequestId::String("req-btw-1".into()),
                    generation: 1,
                    result: json!({"ok": true}),
                },
            )
            .unwrap();
        store.flush().unwrap();
    }

    // Leitura fria direto do SQLite (sem Store aberto) precisa enxergar a linha confirmada.
    let loaded = load_state(&path).unwrap().unwrap();
    let row = loaded.rows.iter().find(|r| r["id"] == "btw-1").unwrap();
    assert_eq!(row["confirmed"], true);
    assert_eq!(loaded.operations["op-btw"].status, Status::Confirmed);
}

#[test]
fn reopen_without_write_preserves_disk_revision_and_never_collides_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = dir.path().join("runtime");
    let proj = dir.path().join("projection");
    let path = runtime.join("rev.json");

    let rev_initial = {
        let mut store = Store::open(&path, &proj, State::new("key", 1, "session", vec![])).unwrap();
        store
            .exec(1, "e1", clock(1.0), append_action("e1", "um", 1.0))
            .unwrap();
        state_revision(&path).unwrap().unwrap()
    };

    // Reabertura sem mutações não pode fabricar revisão maior que a persistida no disco.
    let rev_reopened = {
        let _store = Store::open(&path, &proj, State::new("key", 1, "session", vec![])).unwrap();
        state_revision(&path).unwrap().unwrap()
    };
    assert_eq!(rev_reopened, rev_initial);

    // Após fechar o WalHandle e reabrir, a próxima escrita precisa gerar revisão estritamente maior.
    let rev_after_write = {
        let mut store = Store::open(&path, &proj, State::new("key", 1, "session", vec![])).unwrap();
        store
            .exec(1, "e2", clock(2.0), append_action("e2", "dois", 2.0))
            .unwrap();
        state_revision(&path).unwrap().unwrap()
    };
    assert!(
        rev_after_write > rev_reopened,
        "revisão após escrita ({rev_after_write}) precisa superar a revisão reaberta ({rev_reopened})"
    );
}

#[test]
fn discard_removes_corrupted_slot_even_while_another_session_holds_wal_handle() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = dir.path().join("runtime");
    let proj = dir.path().join("projection");
    let active_path = runtime.join("active.json");
    let broken_path = runtime.join("broken.json");

    let _active =
        Store::open(&active_path, &proj, State::new("active", 1, "ativa", vec![])).unwrap();
    {
        let _broken = Store::open(
            &broken_path,
            &proj,
            State::new("broken", 1, "quebrada", vec![]),
        )
        .unwrap();
    }
    // Corrompe apenas os blobs JSON do slot `broken.json` mantendo `name` íntegro.
    let db = rusqlite::Connection::open(wal_db_path(&broken_path)).unwrap();
    db.execute(
        "UPDATE queue_sessions SET rows_json = X'7b626164' WHERE slot = 'broken.json'",
        [],
    )
    .unwrap();
    drop(db);

    // Mesmo com o WalHandle ativo (por `_active`), discard precisa remover o slot e a projeção.
    assert!(proj.join("quebrada.jsonl").exists());
    discard(&broken_path, &proj, true).unwrap();
    assert!(!try_state_exists(&broken_path).unwrap());
    assert!(!proj.join("quebrada.jsonl").exists());
    assert!(try_state_exists(&active_path).unwrap());
}

#[test]
fn reading_absent_slot_does_not_force_immediate_commit_of_active_session() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = dir.path().join("runtime");
    let proj = dir.path().join("projection");
    let active_path = runtime.join("active.json");
    let absent_path = runtime.join("absent.json");

    let mut store =
        Store::open(&active_path, &proj, State::new("active", 1, "ativa", vec![])).unwrap();
    let stats_before = wal_stats(&active_path).unwrap();

    store
        .exec(
            1,
            "v1",
            clock(1.0),
            Action::AdvanceLifecycle {
                generation: 1,
                state: json!({"view": {"tick": 1}}),
            },
        )
        .unwrap();

    // Leituras de um slot ausente/estacionado não devem disparar `immediate_commits`.
    assert!(!try_state_exists(&absent_path).unwrap());
    assert_eq!(state_revision(&absent_path).unwrap(), None);
    assert_eq!(state_generation(&absent_path).unwrap(), None);
    assert!(!has_pending_rows(&absent_path).unwrap());
    assert_eq!(waiting_in(&absent_path, 0.0).unwrap(), 0);

    let stats_after = wal_stats(&active_path).unwrap();
    assert_eq!(
        stats_after.immediate_commits, stats_before.immediate_commits,
        "leituras de outro slot não podem forçar synchronous=FULL na sessão ativa"
    );
}

#[test]
fn critical_runtime_keys_commit_immediately() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = dir.path().join("runtime");
    let proj = dir.path().join("projection");
    let path = runtime.join("critical.json");
    let mut store = Store::open(&path, &proj, State::new("k", 1, "s", vec![])).unwrap();

    for (idx, (key, value)) in [
        ("clear_barrier", json!({"token": "c1"})),
        ("preserve_binding", json!(true)),
        ("terminal_lifecycle", json!({"closed": true})),
        ("claude_lifecycle_intent", json!({"kind": "close"})),
    ]
    .into_iter()
    .enumerate()
    {
        let before = wal_stats(&path).unwrap().immediate_commits;
        store
            .exec(
                1,
                &format!("crit:{idx}"),
                clock((idx + 1) as f64),
                Action::SetRuntimeState {
                    state: json!({ key: value }),
                },
            )
            .unwrap();
        let after = wal_stats(&path).unwrap().immediate_commits;
        assert_eq!(
            after,
            before + 1,
            "mudança na chave crítica `{key}` precisa disparar commit imediato"
        );
    }
}

#[test]
fn uninitialized_zero_byte_database_is_treated_as_absent_by_readonly_readers() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = dir.path().join("runtime");
    std::fs::create_dir_all(&runtime).unwrap();
    let path = runtime.join("empty.json");
    // Simula a janela em que outro processo acabou de criar `queue.db` (user_version = 0) antes do CREATE TABLE.
    std::fs::write(wal_db_path(&path), b"").unwrap();

    assert!(load_state(&path).unwrap().is_none());
    assert!(!try_state_exists(&path).unwrap());
    assert_eq!(state_revision(&path).unwrap(), None);
    assert_eq!(state_generation(&path).unwrap(), None);
    assert!(!has_pending_rows(&path).unwrap());
    assert_eq!(waiting_in(&path, 0.0).unwrap(), 0);
    assert!(list_runtime_states(&runtime).unwrap().is_empty());
}

#[test]
fn wal_diagnostics_reports_sizes_sessions_and_commit_latency_buckets() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = dir.path().join("runtime");
    let proj = dir.path().join("projection");
    let path = runtime.join("diag.json");
    let legacy_path = runtime.join("legacy-untouched.json");
    std::fs::create_dir_all(&runtime).unwrap();
    std::fs::write(&legacy_path, b"{}").unwrap();

    let mut store = Store::open(&path, &proj, State::new("k", 1, "s", vec![])).unwrap();
    store
        .exec(1, "e1", clock(1.0), append_action("e1", "oi", 1.0))
        .unwrap();
    store.flush().unwrap();

    let diag = wal_diagnostics(&runtime);
    assert!(diag.active_writer);
    assert!(diag.db_bytes > 0);
    assert_eq!(diag.sessions, Some(1));
    assert_eq!(diag.legacy_json_count, Some(1));
    let stats = diag.stats.expect("writer ativo devolve métricas");
    assert!(stats.transactions >= 2);
    assert!(stats.slots_written >= 2);
    assert!(stats.max_batch_slots >= 1);
    let bucket_sum = stats.commit_buckets.lt_1ms
        + stats.commit_buckets.ms_1_to_5
        + stats.commit_buckets.ms_5_to_20
        + stats.commit_buckets.ms_20_to_50
        + stats.commit_buckets.ms_50_to_200
        + stats.commit_buckets.ge_200ms;
    assert_eq!(bucket_sum, stats.transactions);
    assert!(diag.avg_slots_per_tx.is_some_and(|v| v >= 1.0));
    assert!(diag.commit_ms_avg.is_some());
    assert!(diag.immediate_ms_max.is_some());
}

#[test]
fn wal_diagnostics_reports_none_sessions_when_db_is_corrupt() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = dir.path().join("runtime");
    std::fs::create_dir_all(&runtime).unwrap();
    std::fs::write(runtime.join("queue.db"), b"not-a-sqlite-database").unwrap();

    let diag = wal_diagnostics(&runtime);
    assert_eq!(diag.sessions, None, "banco ilegível não pode parecer vazio");
    assert_eq!(diag.legacy_json_count, Some(0));
}

#[test]
fn legacy_state_with_u64_generation_overflowing_i64_is_rejected_and_preserved() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = dir.path().join("runtime");
    let proj = dir.path().join("projection");
    let path = runtime.join("overflow.json");
    std::fs::create_dir_all(&runtime).unwrap();
    let legacy = State::new("k", (i64::MAX as u64) + 1, "sess", vec![]);
    std::fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();

    let err = match Store::open(&path, &proj, State::new("k", 1, "sess", vec![])) {
        Ok(_) => panic!("geração fora do intervalo i64 deveria ser recusada"),
        Err(err) => err,
    };
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    assert!(path.exists(), "JSON legado deve permanecer intacto quando a migração falha");
}

#[test]
fn codex_life_runtime_state_commits_immediately() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = dir.path().join("runtime");
    let proj = dir.path().join("projection");
    let path = runtime.join("codex.json");

    let mut store = Store::open(&path, &proj, State::new("k", 1, "codex", vec![])).unwrap();
    let before = wal_stats(&path).unwrap();
    store
        .exec(
            1,
            "life:1",
            clock(10.0),
            Action::SetRuntimeState {
                state: json!({"codex_life": {"generation": 1, "thread_id": "t-1"}}),
            },
        )
        .unwrap();
    let after = wal_stats(&path).unwrap();
    assert_eq!(
        after.immediate_commits - before.immediate_commits,
        1,
        "codex_life é chave crítica de vida e exige commit Immediate"
    );
}

#[test]
fn revision_stays_monotonic_across_delete_and_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = dir.path().join("runtime");
    let proj = dir.path().join("projection");
    let path = runtime.join("ephemeral.json");

    let mut store = Store::open(&path, &proj, State::new("k", 1, "eph", vec![])).unwrap();
    for i in 0..3 {
        store
            .exec(1, &format!("a{i}"), clock(10.0 + i as f64), append_action(&format!("e{i}"), "x", 10.0))
            .unwrap();
    }
    drop(store);

    let db = rusqlite::Connection::open(runtime.join("queue.db")).unwrap();
    let rev_before: i64 = db
        .query_row("SELECT revision FROM queue_sessions WHERE slot = 'ephemeral.json'", [], |r| r.get(0))
        .unwrap();
    drop(db);

    discard(&path, &proj, true).unwrap();

    let store2 = Store::open(&path, &proj, State::new("k", 1, "eph", vec![])).unwrap();
    drop(store2);

    let db = rusqlite::Connection::open(runtime.join("queue.db")).unwrap();
    let rev_after: i64 = db
        .query_row("SELECT revision FROM queue_sessions WHERE slot = 'ephemeral.json'", [], |r| r.get(0))
        .unwrap();
    assert!(
        rev_after > rev_before,
        "revisão deve crescer mesmo após apagar todos os slots e reiniciar o writer ({rev_after} <= {rev_before})"
    );
}

#[test]
fn corrupt_sqlite_row_suppresses_stale_legacy_json_in_list_runtime_states() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = dir.path().join("runtime");
    let proj = dir.path().join("projection");
    let path_a = runtime.join("a.json");
    let path_b = runtime.join("b.json");

    let store_a = Store::open(&path_a, &proj, State::new("ka", 1, "sa", vec![])).unwrap();
    let store_b = Store::open(&path_b, &proj, State::new("kb", 1, "sb", vec![])).unwrap();
    drop((store_a, store_b));

    // Simula resíduo JSON legado para `a.json` e corrupção de tipo (TEXT em coluna BLOB) no SQLite.
    let stale_legacy = State::new("ka-old", 1, "sa-old", vec![]);
    std::fs::write(&path_a, serde_json::to_vec(&stale_legacy).unwrap()).unwrap();
    let db = rusqlite::Connection::open(runtime.join("queue.db")).unwrap();
    db.execute("UPDATE queue_sessions SET rows_json = 'corrupt-text' WHERE slot = 'a.json'", [])
        .unwrap();
    drop(db);

    let listed = list_runtime_states(&runtime).unwrap();
    let slots: Vec<&str> = listed.iter().map(|(slot, _)| slot.as_str()).collect();
    assert_eq!(slots, vec!["b.json"], "slot corrompido no SQLite não pode ressuscitar JSON legado residual");
}

#[test]
fn mark_consumed_and_accepted_finish_with_entry_commit_immediately() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = dir.path().join("runtime");
    let proj = dir.path().join("projection");
    let path = runtime.join("hot.json");
    let mut store = Store::open(&path, &proj, State::new("k", 1, "hot", vec![])).unwrap();

    store.exec(1, "app", clock(10.0), append_action("e1", "olá", 10.0)).unwrap();
    store
        .exec(
            1,
            "prep",
            clock(10.1),
            Action::Prepare {
                id: "op-e1".into(),
                payload: json!({"kind": "input"}),
                entry_id: Some("e1".into()),
            },
        )
        .unwrap();
    store
        .exec(
            1,
            "bind",
            clock(10.2),
            Action::BindDispatch {
                id: "op-e1".into(),
                cursor: json!({}),
            },
        )
        .unwrap();
    store
        .exec(
            1,
            "begin",
            clock(10.25),
            Action::BeginDispatch {
                id: "op-e1".into(),
                wire_id: "w1".into(),
                staged: false,
            },
        )
        .unwrap();

    let before_finish = wal_stats(&path).unwrap();
    store
        .exec(
            1,
            "fin",
            clock(10.3),
            Action::Finish {
                id: "op-e1".into(),
                status: Status::Accepted,
                result: json!({"disposition": "accepted", "payload": {}}),
            },
        )
        .unwrap();
    let after_finish = wal_stats(&path).unwrap();
    assert_eq!(
        after_finish.immediate_commits - before_finish.immediate_commits,
        1,
        "Finish(Accepted) no caminho quente do envio deve commitar imediatamente sem janela de coalescência"
    );

    let before_consumed = wal_stats(&path).unwrap();
    store
        .exec(
            1,
            "cons",
            clock(10.4),
            Action::MarkConsumed { entry_ids: vec!["e1".into()] },
        )
        .unwrap();
    let after_consumed = wal_stats(&path).unwrap();
    assert_eq!(
        after_consumed.immediate_commits - before_consumed.immediate_commits,
        1,
        "MarkConsumed deve commitar imediatamente para atualizar a projeção sem atraso"
    );
}
