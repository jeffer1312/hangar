//! Um proprietário por vida para entrada, observação e fila de Pi, omp e Kimi.
use std::path::PathBuf;
mod io;
pub use io::ProcessOtherIo;
mod dispatch;
pub(in crate::runtime) use dispatch::{send_opening, set_opening_permission_mode};
mod deferred_episode;
mod native;
mod observe;
pub(crate) use hangar_agy_live::{STATUS_UNREADABLE as AGY_LIVE_STATUS_UNREADABLE, SUBAGENTS_UNREADABLE as AGY_LIVE_SUBAGENTS_UNREADABLE,
    TRANSCRIPT_UNREADABLE as AGY_LIVE_TRANSCRIPT_UNREADABLE};
pub(crate) mod kimi_status;
pub(in crate::runtime) mod storage;
pub(in crate::runtime) mod targets;
pub use hangar_terminal_drive::{
    OtherFrame, OtherIo, OtherTarget, OtherWriteGuard, PendingInteraction, drive,
    kimi_approval_open, kimi_picker_open, lifecycle_id, menu_interaction, read_pending_interaction,
};
pub use storage::open_queue;
pub use targets::discovery;

use crate::terminal_input::TerminalBinding;
use hangar_terminal_drive::failed;

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn target() -> OtherTarget {
        OtherTarget {
            key: "life-a".into(),
            generation: 1,
            name: "pi-a".into(),
            provider: hangar_transcript::Provider::Pi,
            binding: TerminalBinding {
                name: "pi-a".into(),
                pane: "%1".into(),
                conversation: "conversation-a".into(),
                generation: 1,
                created: 100,
                mux_argv: vec!["tmux".into()],
                windows: false,
                clipboard_lock_path: None,
            },
            pane_address: "%1".into(),
            dirs: crate::list::discover_other::Dirs {
                home: "home".into(),
                claude: "home/.claude".into(),
                codex_home: "home/.codex".into(),
                pi_sessions: "home/.pi/agent/sessions".into(),
                omp_config: "home/.omp".into(),
                omp_agent: "home/.omp/agent".into(),
                kimi_home: "home/.kimi-code".into(),
            },
            cwd: "project".into(),
            pane_pid: 123,
            agent_pid: 123,
            agent_birth: 100.5,
            transcript: "conversation-a.jsonl".into(),
            state_path: "state.json".into(),
            lease_path: "state.lock".into(),
            projection_dir: "queue".into(),
            config_dirs: vec![],
            created: 100.0,
        }
    }
    #[test]
    fn other_terminal_same_life_requires_the_process_birth_and_conversation() {
        let original = target();
        assert!(original.same_life(&target()));
        let mut reused = target();
        reused.agent_birth = 101.0;
        assert!(!original.same_life(&reused));
        reused = target();
        reused.binding.conversation = "conversation-b".into();
        assert!(!original.same_life(&reused));
        reused = target();
        reused.generation = 2;
        assert!(!original.same_life(&reused));
        reused = target();
        reused.provider = hangar_transcript::Provider::Kimi;
        assert!(!original.same_life(&reused));
    }
    #[derive(Default)]
    struct CountingIo {
        strict: std::sync::atomic::AtomicUsize,
        observed: std::sync::atomic::AtomicUsize,
    }
    impl OtherIo for CountingIo {
        fn prove<'a>(&'a self, _: &'a OtherTarget) -> BoxFuture<'a, Result<bool, RuntimeError>> {
            self.strict.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Box::pin(async { Ok(true) })
        }
        fn prove_observed<'a>(&'a self, _: &'a OtherTarget) -> BoxFuture<'a, Result<bool, RuntimeError>> {
            self.observed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Box::pin(async { Ok(true) })
        }
        fn capture<'a>(&'a self) -> BoxFuture<'a, Result<OtherFrame, RuntimeError>> {
            Box::pin(async { Ok(OtherFrame::from_styled("> \n".into())) })
        }
        fn write<'a>(&'a self, _: &'a OtherTarget, _: &'a str, _: bool, _: Option<&'a OtherWriteGuard>)
            -> BoxFuture<'a, Result<(), RuntimeError>> {
            Box::pin(async { unreachable!("observar não escreve") })
        }
        fn kimi_permission(&self) -> BoxFuture<'_, Result<Option<String>, RuntimeError>> { Box::pin(async { Ok(None) }) }
        fn release<'a>(&'a self) -> BoxFuture<'a, ()> { Box::pin(async {}) }
    }
    #[tokio::test]
    async fn other_terminal_observation_proves_the_life_once_per_round() {
        let root = tempfile::tempdir().unwrap();
        let mut target = target();
        target.transcript = root.path().join("conversation-a.jsonl");
        std::fs::write(&target.transcript, b"").unwrap();
        let options = OtherOptions::new(
            crate::terminal_control::TerminalPool::new(),
            crate::provider_models::inbox::Store::new(),
            Arc::new(crate::list::procs::SystemProcs::default()),
            Arc::new(crate::interactions::InteractionStore::default()),
        );
        let observer = Observer::new(&target, &options).unwrap();
        let counting = Arc::new(CountingIo::default());
        let io: Arc<dyn OtherIo> = counting.clone();
        observer.read(&target, &io, false).await.unwrap();
        let count = |counter: &std::sync::atomic::AtomicUsize| counter.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!((count(&counting.observed), count(&counting.strict)), (1, 0), "a rodada prova a vida uma vez, com a prova de quem observa");
    }
    #[tokio::test]
    async fn other_terminal_round_without_change_does_not_republish_the_snapshot() {
        let root = tempfile::tempdir().unwrap();
        let mut target = target();
        target.transcript = root.path().join("conversation-a.jsonl");
        std::fs::write(&target.transcript, b"").unwrap();
        let options = OtherOptions::new(
            crate::terminal_control::TerminalPool::new(),
            crate::provider_models::inbox::Store::new(),
            Arc::new(crate::list::procs::SystemProcs::default()),
            Arc::new(crate::interactions::InteractionStore::default()),
        );
        let mut observer = Observer::new(&target, &options).unwrap();
        let io: Arc<dyn OtherIo> = Arc::new(CountingIo::default());
        let live = tokio::sync::watch::channel(None).0;
        let (snapshots, mut seen) = tokio::sync::watch::channel(snapshot_value(&target, &[], None));
        let frames = tokio::sync::watch::channel(None).0;
        observer.round(&target, &options, &io, &live, &snapshots, &frames, false).await.unwrap();
        assert!(seen.has_changed().unwrap(), "a primeira rodada publica o estado");
        let first = seen.borrow_and_update().clone();
        observer.round(&target, &options, &io, &live, &snapshots, &frames, false).await.unwrap();
        assert_eq!(*snapshots.borrow(), first);
        assert!(!seen.has_changed().unwrap(), "rodada sem mudança republicou o retrato");
    }

    #[tokio::test]
    async fn confirm_releases_stale_antigravity_write_barrier_when_idle_and_composer_empty() {
        let root = tempfile::tempdir().unwrap();
        let mut target = target();
        target.provider = hangar_transcript::Provider::Antigravity;
        target.transcript = root.path().join("transcript_full.jsonl");
        std::fs::write(&target.transcript, b"").unwrap();
        target.state_path = root.path().join("state.json");
        target.lease_path = root.path().join("state.lock");
        target.projection_dir = root.path().join("queue");

        let now = clock().epoch_s;
        let mut initial = super::super::queue::State::new(&target.key, target.generation, &target.name, vec![]);
        initial.rows.push(json!({
            "id": "e1",
            "text": "mensagem incerta",
            "ts": now - 60.0,
            "delivered": true,
            "dispatched_ts": now - 60.0,
        }));
        initial.rows.push(json!({
            "id": "e2",
            "text": "proxima na fila",
            "ts": now - 10.0,
            "delivered": false,
        }));
        let store = super::super::queue::Store::open(&target.state_path, &target.projection_dir, initial).unwrap();
        let queue = Arc::new(QueueActor::start(
            store,
            super::super::queue::acquire_lease(&target.lease_path).unwrap(),
        ));
        let op = "other-send:e1";
        let old_clock = super::super::protocol::ClockSample { monotonic_s: 0.0, epoch_s: now - 60.0 };
        queue.exec(target.generation, "prep", old_clock, Action::Prepare {
            id: op.into(),
            entry_id: Some("e1".into()),
            payload: json!({"kind": "input", "payload": {"text": "mensagem incerta", "conversation": target.binding.conversation, "_terminal_generation": target.generation}}),
        }).await.unwrap();
        queue.exec(target.generation, "bind", old_clock, Action::BindDispatch {
            id: op.into(),
            cursor: json!({"conversation": target.binding.conversation, "offset": 0}),
        }).await.unwrap();
        queue.exec(target.generation, "begin", old_clock, Action::BeginDispatch {
            id: op.into(),
            wire_id: "w1".into(),
            staged: true,
        }).await.unwrap();
        queue.exec(target.generation, "write", old_clock, Action::MarkWriting {
            id: op.into(),
            wire_id: "w1".into(),
        }).await.unwrap();
        queue.exec(target.generation, "finish", old_clock, Action::Finish {
            id: op.into(),
            status: super::super::queue::Status::Unknown,
            result: json!({"operation_id": op, "disposition": "unknown", "payload": {"code": "other_terminal_delivery_unconfirmed", "stage": "write"}}),
        }).await.unwrap();
        assert!(queue.snapshot().await.unwrap().terminal_write_blocked(&target.binding.conversation));

        let receipt = Arc::new(std::sync::Mutex::new(super::super::receipt::ReceiptIndex::new(
            target.provider.as_str(),
            &target.binding.conversation,
        )));
        let (snapshots, _) = tokio::sync::watch::channel(json!({
            "key": target.key,
            "generation": target.generation,
            "view": {"public_state": {"state": "idle"}}
        }));

        // Sem observação válida (`None`), nunca autoriza desistir nem soltar a barreira.
        confirm(&target, &queue, &receipt, &snapshots, None).await.unwrap();
        assert!(queue.snapshot().await.unwrap().terminal_write_blocked(&target.binding.conversation));

        // Com texto ainda preso no composer, não desiste nem solta a barreira.
        let busy_frame = OtherFrame::from_styled(
            "──────────────────────────────\n> mensagem incerta\n──────────────────────────────\n? for shortcuts   auto · Gemini 4 Neon · high\n".into()
        );
        confirm(&target, &queue, &receipt, &snapshots, Some(&busy_frame)).await.unwrap();
        assert!(queue.snapshot().await.unwrap().terminal_write_blocked(&target.binding.conversation));

        // Com o composer vazio e agente parado há >30s, desiste da incerta e destrava a fila.
        let empty_frame = OtherFrame::from_styled(
            "──────────────────────────────\n> \n──────────────────────────────\n? for shortcuts   auto · Gemini 4 Neon · high\n".into()
        );
        confirm(&target, &queue, &receipt, &snapshots, Some(&empty_frame)).await.unwrap();
        let after = queue.snapshot().await.unwrap();
        assert!(!after.terminal_write_blocked(&target.binding.conversation), "barreira deve cair com composer vazio e agente parado");
        assert_eq!(after.rows[0]["desistiu"], json!(true));
        assert_eq!(after.rows[1]["delivered"], json!(false), "próxima mensagem segue pronta para drenar");

        // Com o composer vazio e agente trabalhando numa mensagem mais nova do usuário no transcript,
        // também desiste da incerta antiga após o prazo (a conversa já seguiu adiante no terminal).
        {
            let dir = tempfile::tempdir().unwrap();
            let mut t2 = target.clone();
            t2.state_path = dir.path().join("q2.json");
            t2.lease_path = dir.path().join("q2.lock");
            t2.projection_dir = dir.path().to_path_buf();
            t2.transcript = dir.path().join("transcript_full.jsonl");
            std::fs::write(
                &t2.transcript,
                "{\"step_index\":0,\"type\":\"USER_INPUT\",\"content\":\"mensagem posterior no terminal\",\"created_at\":\"2099-01-01T00:00:00Z\"}\n",
            ).unwrap();
            let initial2 = super::super::queue::State::new(&t2.key, t2.generation, &t2.name, vec![json!({
                "id": "old-q",
                "text": "?",
                "ts": now - 60.0,
                "delivered": true,
                "attempt_ts": now - 60.0,
            })]);
            let store2 = super::super::queue::Store::open(&t2.state_path, &t2.projection_dir, initial2).unwrap();
            let queue2 = Arc::new(QueueActor::start(
                store2,
                super::super::queue::acquire_lease(&t2.lease_path).unwrap(),
            ));
            let op2 = "other-send:old-q";
            let old_clock = super::super::protocol::ClockSample { monotonic_s: 0.0, epoch_s: now - 60.0 };
            queue2.exec(t2.generation, "prep2", old_clock, Action::Prepare {
                id: op2.into(),
                entry_id: Some("old-q".into()),
                payload: json!({"kind": "input", "payload": {"text": "?", "conversation": t2.binding.conversation, "_terminal_generation": t2.generation}}),
            }).await.unwrap();
            queue2.exec(t2.generation, "bind2", old_clock, Action::BindDispatch {
                id: op2.into(),
                cursor: json!({
                    "conversation": t2.binding.conversation,
                    "file_identity": null,
                    "offset": 0,
                    "anchor": "da39a3ee5e6b4b0d3255bfef95601890afd80709",
                    "absent_since": now - 60.0,
                }),
            }).await.unwrap();
            queue2.exec(t2.generation, "begin2", old_clock, Action::BeginDispatch {
                id: op2.into(),
                wire_id: "w2".into(),
                staged: true,
            }).await.unwrap();
            queue2.exec(t2.generation, "write2", old_clock, Action::MarkWriting {
                id: op2.into(),
                wire_id: "w2".into(),
            }).await.unwrap();
            queue2.exec(t2.generation, "finish2", old_clock, Action::Finish {
                id: op2.into(),
                status: super::super::queue::Status::Unknown,
                result: json!({"operation_id": op2, "disposition": "unknown", "payload": {"code": "submit_unproved", "stage": "submit_proof"}}),
            }).await.unwrap();
            let receipt2 = Arc::new(std::sync::Mutex::new(super::super::receipt::ReceiptIndex::new(
                t2.provider.as_str(),
                &t2.binding.conversation,
            )));
            let (snapshots2, _) = tokio::sync::watch::channel(json!({
                "key": t2.key,
                "generation": t2.generation,
                "view": {"public_state": {"state": "working"}}
            }));
            confirm(&t2, &queue2, &receipt2, &snapshots2, Some(&empty_frame)).await.unwrap();
            let after2 = queue2.snapshot().await.unwrap();
            assert!(!after2.terminal_write_blocked(&t2.binding.conversation), "mensagem posterior no transcript + composer vazio devem soltar a barreira mesmo com state=working");
            assert_eq!(after2.rows[0]["desistiu"], json!(true));
        }
    }

    #[tokio::test]
    async fn antigravity_gives_up_an_unproved_entry_only_when_idle_with_the_composer_empty() {
        let root = tempfile::tempdir().unwrap();
        let mut target = target();
        target.provider = hangar_transcript::Provider::Antigravity;
        target.transcript = root.path().join("transcript_full.jsonl");
        std::fs::write(&target.transcript, b"").unwrap();
        let store = super::super::queue::Store::open(
            &root.path().join("state.json"),
            &root.path().join("queue"),
            super::super::queue::State::new(&target.key, target.generation, &target.name, vec![]),
        ).unwrap();
        let queue = Arc::new(QueueActor::start(
            store,
            super::super::queue::acquire_lease(&root.path().join("state.lock")).unwrap(),
        ));
        queue.exec(target.generation, "append", clock(), Action::Append {
            text: "aceita sem prova".into(),
            delivered: true,
            ts: Some(1.0),
            pre_transcript: false,
            entry_id: Some("lost".into()),
        }).await.unwrap();
        let receipt = Arc::new(std::sync::Mutex::new(super::super::receipt::ReceiptIndex::new(
            target.provider.as_str(),
            &target.binding.conversation,
        )));
        let view = |state: &str| json!({"key": target.key, "generation": target.generation, "view": {"public_state": {"state": state}}});
        let (snapshots, _) = tokio::sync::watch::channel(view("awaiting_input"));
        let empty_frame = OtherFrame::from_styled(
            "──────────────────────────────\n> \n──────────────────────────────\n? for shortcuts   auto · Gemini 4 Neon · high\n".into()
        );
        let busy_frame = OtherFrame::from_styled(
            "──────────────────────────────\n> aceita sem prova\n──────────────────────────────\n? for shortcuts   auto · Gemini 4 Neon · high\n".into()
        );

        confirm(&target, &queue, &receipt, &snapshots, Some(&empty_frame)).await.unwrap();
        assert_ne!(queue.snapshot().await.unwrap().rows[0]["desistiu"], json!(true), "esperando resposta, a linha não vira desistida");

        snapshots.send_replace(view("idle"));
        confirm(&target, &queue, &receipt, &snapshots, Some(&busy_frame)).await.unwrap();
        assert_ne!(queue.snapshot().await.unwrap().rows[0]["desistiu"], json!(true), "texto ainda na caixa não vira desistido");

        confirm(&target, &queue, &receipt, &snapshots, Some(&empty_frame)).await.unwrap();
        assert_eq!(queue.snapshot().await.unwrap().rows[0]["desistiu"], json!(true));
    }

    #[tokio::test]
    async fn antigravity_terminal_quota_failure_emits_limit_hit_once_per_turn() {
        let root = tempfile::tempdir().unwrap();
        let mut target = target();
        target.name = "ag-term".into();
        target.provider = hangar_transcript::Provider::Antigravity;
        target.dirs.home = root.path().to_path_buf();
        let brain = root.path().join(".gemini/antigravity-cli/brain/46681654-ba5a-46ec-a3c2-46e13eb2fafc/.system_generated/logs");
        std::fs::create_dir_all(&brain).unwrap();
        target.transcript = brain.join("transcript_full.jsonl");
        std::fs::write(
            &target.transcript,
            "{\"type\":\"USER_INPUT\",\"content\":\"oi\"}\n{\"type\":\"ERROR_MESSAGE\",\"error\":\"API error (attempt 1): RESOURCE_EXHAUSTED. Resets in 45m.\"}\n",
        ).unwrap();
        // A falha foi gravada muito antes de o observador a ler: o prazo conta da gravação.
        std::fs::File::options().write(true).open(&target.transcript).unwrap()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000)).unwrap();

        let registry = Arc::new(crate::runtime::gateway::RuntimeRegistry::new("test".into()));
        let (sink, mut hits) = tokio::sync::mpsc::unbounded_channel();
        registry.set_limit_sink(sink);

        let mut options = OtherOptions::new(
            crate::terminal_control::TerminalPool::new(),
            crate::provider_models::inbox::Store::new(),
            Arc::new(crate::list::procs::SystemProcs::default()),
            Arc::new(crate::interactions::InteractionStore::default()),
        );
        options.registry = Some(Arc::downgrade(&registry));
        let mut observer = Observer::new(&target, &options).unwrap();
        let io: Arc<dyn OtherIo> = Arc::new(CountingIo::default());
        let live = tokio::sync::watch::channel(None).0;
        let snapshots = tokio::sync::watch::channel(snapshot_value(&target, &[], None)).0;
        let frames = tokio::sync::watch::channel(None).0;

        observer.round(&target, &options, &io, &live, &snapshots, &frames, false).await.unwrap();
        let hit = hits.try_recv().expect("esperava LimitHit para Antigravity com terminal");
        assert_eq!(hit.name, "ag-term");
        assert_eq!(hit.provider, "antigravity");
        assert_eq!(hit.account, None, "a conta vem do spec no vigia, não do alvo");
        assert_eq!(hit.limit.window, "antigravity");
        assert_eq!(hit.limit.resets_at, Some(1_000_000.0 + 45.0 * 60.0));

        // Segunda rodada no mesmo erro parado não deve emitir novamente.
        observer.round(&target, &options, &io, &live, &snapshots, &frames, false).await.unwrap();
        assert!(hits.try_recv().is_err(), "mesmo erro no mesmo turno não deve repetir LimitHit");
    }

    #[tokio::test]
    async fn kimi_terminal_wire_rate_limit_emits_limit_hit_once_per_turn() {
        let root = tempfile::tempdir().unwrap();
        let mut target = target();
        target.name = "kimi-term".into();
        target.provider = hangar_transcript::Provider::Kimi;
        target.dirs.home = root.path().to_path_buf();
        target.dirs.kimi_home = root.path().join(".kimi-code");
        std::fs::create_dir_all(&target.dirs.kimi_home).unwrap();
        std::fs::write(
            target.dirs.kimi_home.join("config.toml"),
            "[models.\"kimi-code/k3\"]\nprovider = \"managed:kimi-code\"\n",
        ).unwrap();
        target.transcript = root.path().join("wire.jsonl");
        std::fs::write(
            &target.transcript,
            concat!(
                "{\"type\":\"profile.bind\",\"agentId\":\"main\",\"modelAlias\":\"kimi-code/k3\"}\n",
                "{\"type\":\"turn.prompt\",\"agentId\":\"main\",\"time\":1000000}\n",
                "{\"type\":\"api.error\",\"agentId\":\"main\",\"statusCode\":429,\"message\":\"HTTP 429 rate limit exceeded\"}\n",
                "{\"type\":\"turn.ended\",\"agentId\":\"main\",\"time\":1001000}\n"
            ),
        ).unwrap();

        let registry = Arc::new(crate::runtime::gateway::RuntimeRegistry::new("test".into()));
        let (sink, mut hits) = tokio::sync::mpsc::unbounded_channel();
        registry.set_limit_sink(sink);

        let mut options = OtherOptions::new(
            crate::terminal_control::TerminalPool::new(),
            crate::provider_models::inbox::Store::new(),
            Arc::new(crate::list::procs::SystemProcs::default()),
            Arc::new(crate::interactions::InteractionStore::default()),
        );
        options.registry = Some(Arc::downgrade(&registry));
        let mut observer = Observer::new(&target, &options).unwrap();
        let io: Arc<dyn OtherIo> = Arc::new(CountingIo::default());
        let live = tokio::sync::watch::channel(None).0;
        let snapshots = tokio::sync::watch::channel(snapshot_value(&target, &[], None)).0;
        let frames = tokio::sync::watch::channel(None).0;

        observer.round(&target, &options, &io, &live, &snapshots, &frames, false).await.unwrap();
        let hit = hits.try_recv().expect("esperava LimitHit para Kimi com terminal");
        assert_eq!(hit.name, "kimi-term");
        assert_eq!(hit.provider, "kimi");
        assert_eq!(hit.account.as_deref(), Some("kimi:managed:kimi-code"));
        assert_eq!(hit.limit.window, "kimi");

        observer.round(&target, &options, &io, &live, &snapshots, &frames, false).await.unwrap();
        assert!(hits.try_recv().is_err(), "mesmo erro no Kimi não deve repetir LimitHit");
    }

    #[tokio::test]
    async fn kimi_terminal_recovered_429_does_not_emit_limit_hit() {
        let root = tempfile::tempdir().unwrap();
        let mut target = target();
        target.name = "kimi-recovered".into();
        target.provider = hangar_transcript::Provider::Kimi;
        target.dirs.home = root.path().to_path_buf();
        target.dirs.kimi_home = root.path().join(".kimi-code");
        std::fs::create_dir_all(&target.dirs.kimi_home).unwrap();
        std::fs::write(
            target.dirs.kimi_home.join("config.toml"),
            "[models.\"kimi-code/k3\"]\nprovider = \"managed:kimi-code\"\n",
        ).unwrap();
        target.transcript = root.path().join("wire.jsonl");
        std::fs::write(
            &target.transcript,
            concat!(
                "{\"type\":\"profile.bind\",\"agentId\":\"main\",\"modelAlias\":\"kimi-code/k3\"}\n",
                "{\"type\":\"turn.prompt\",\"agentId\":\"main\",\"time\":1000000}\n",
                "{\"type\":\"api.error\",\"agentId\":\"main\",\"statusCode\":429,\"message\":\"HTTP 429 rate limit exceeded\"}\n",
                "{\"type\":\"context.append_message\",\"agentId\":\"main\",\"message\":{\"id\":\"a1\",\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"Concluído\"}]}}\n",
                "{\"type\":\"turn.ended\",\"agentId\":\"main\",\"time\":1001000}\n"
            ),
        ).unwrap();

        let registry = Arc::new(crate::runtime::gateway::RuntimeRegistry::new("test".into()));
        let (sink, mut hits) = tokio::sync::mpsc::unbounded_channel();
        registry.set_limit_sink(sink);

        let mut options = OtherOptions::new(
            crate::terminal_control::TerminalPool::new(),
            crate::provider_models::inbox::Store::new(),
            Arc::new(crate::list::procs::SystemProcs::default()),
            Arc::new(crate::interactions::InteractionStore::default()),
        );
        options.registry = Some(Arc::downgrade(&registry));
        let mut observer = Observer::new(&target, &options).unwrap();
        let io: Arc<dyn OtherIo> = Arc::new(CountingIo::default());
        let live = tokio::sync::watch::channel(None).0;
        let snapshots = tokio::sync::watch::channel(snapshot_value(&target, &[], None)).0;
        let frames = tokio::sync::watch::channel(None).0;

        observer.round(&target, &options, &io, &live, &snapshots, &frames, false).await.unwrap();
        assert!(
            hits.try_recv().is_err(),
            "erro 429 intermediário seguido de resposta real do assistente não pode disparar LimitHit"
        );
    }

    #[tokio::test]
    async fn kimi_terminal_limit_hit_names_the_account_of_the_model_that_failed() {
        let root = tempfile::tempdir().unwrap();
        let mut target = target();
        target.name = "kimi-switched".into();
        target.provider = hangar_transcript::Provider::Kimi;
        target.dirs.home = root.path().to_path_buf();
        target.dirs.kimi_home = root.path().join(".kimi-code");
        std::fs::create_dir_all(&target.dirs.kimi_home).unwrap();
        std::fs::write(
            target.dirs.kimi_home.join("config.toml"),
            "[models.\"kimi-code/k3\"]\nprovider = \"managed:kimi-code\"\n[models.\"other/m\"]\nprovider = \"apikey\"\n",
        ).unwrap();
        target.transcript = root.path().join("wire.jsonl");
        // O 429 veio no modelo A; a troca para B foi gravada antes de o observador ler.
        std::fs::write(
            &target.transcript,
            concat!(
                "{\"type\":\"profile.bind\",\"agentId\":\"main\",\"modelAlias\":\"kimi-code/k3\"}\n",
                "{\"type\":\"turn.prompt\",\"agentId\":\"main\",\"time\":1000000}\n",
                "{\"type\":\"api.error\",\"agentId\":\"main\",\"statusCode\":429,\"message\":\"HTTP 429 rate limit exceeded\"}\n",
                "{\"type\":\"turn.ended\",\"agentId\":\"main\",\"time\":1001000}\n",
                "{\"type\":\"config.update\",\"agentId\":\"main\",\"modelAlias\":\"other/m\"}\n"
            ),
        ).unwrap();

        let registry = Arc::new(crate::runtime::gateway::RuntimeRegistry::new("test".into()));
        let (sink, mut hits) = tokio::sync::mpsc::unbounded_channel();
        registry.set_limit_sink(sink);
        let mut options = OtherOptions::new(
            crate::terminal_control::TerminalPool::new(),
            crate::provider_models::inbox::Store::new(),
            Arc::new(crate::list::procs::SystemProcs::default()),
            Arc::new(crate::interactions::InteractionStore::default()),
        );
        options.registry = Some(Arc::downgrade(&registry));
        let mut observer = Observer::new(&target, &options).unwrap();
        let io: Arc<dyn OtherIo> = Arc::new(CountingIo::default());
        let live = tokio::sync::watch::channel(None).0;
        let snapshots = tokio::sync::watch::channel(snapshot_value(&target, &[], None)).0;
        let frames = tokio::sync::watch::channel(None).0;

        observer.round(&target, &options, &io, &live, &snapshots, &frames, false).await.unwrap();
        let hit = hits.try_recv().expect("esperava LimitHit para Kimi com terminal");
        assert_eq!(hit.account.as_deref(), Some("kimi:managed:kimi-code"), "a conta de B não bateu o limite");
    }

    #[tokio::test]
    async fn kimi_terminal_limit_from_a_previous_life_is_not_read() {
        let root = tempfile::tempdir().unwrap();
        let mut target = target();
        target.provider = hangar_transcript::Provider::Kimi;
        target.dirs.home = root.path().to_path_buf();
        target.dirs.kimi_home = root.path().join(".kimi-code");
        target.transcript = root.path().join("wire.jsonl");
        std::fs::write(
            &target.transcript,
            concat!(
                "{\"type\":\"turn.prompt\",\"agentId\":\"main\",\"time\":1000000}\n",
                "{\"type\":\"api.error\",\"agentId\":\"main\",\"statusCode\":429,\"message\":\"HTTP 429 rate limit exceeded\"}\n",
                "{\"type\":\"turn.ended\",\"agentId\":\"main\",\"time\":1001000}\n"
            ),
        ).unwrap();
        let options = OtherOptions::new(
            crate::terminal_control::TerminalPool::new(),
            crate::provider_models::inbox::Store::new(),
            Arc::new(crate::list::procs::SystemProcs::default()),
            Arc::new(crate::interactions::InteractionStore::default()),
        );
        let io: Arc<dyn OtherIo> = Arc::new(CountingIo::default());

        target.agent_birth = 999.0;
        let (observed, _) = Observer::new(&target, &options).unwrap().read(&target, &io, false).await.unwrap();
        assert_eq!(observed.kimi_limit_error.as_deref(), Some("HTTP 429 rate limit exceeded"));

        // Processo novo retomando a mesma conversa: a leitura recomeça do início do arquivo.
        target.agent_birth = 2000.0;
        let (observed, _) = Observer::new(&target, &options).unwrap().read(&target, &io, false).await.unwrap();
        assert_eq!(observed.kimi_limit_error, None, "o 429 da vida anterior pediria outra troca");
    }
}

use super::{
    protocol::{Disposition, LiveSender, RuntimeCommand, RuntimeError, RuntimeReply},
    queue::{Action, QueueActor},
};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::{Mutex, mpsc, oneshot};

#[derive(Clone, Debug)]
pub struct OtherOpening {
    pub dirs: crate::list::discover_other::Dirs,
    pub config_dirs: Vec<PathBuf>,
    pub pane_pid: Option<i64>,
    pub agent: Option<OtherProcess>,
    pub spec: crate::session_open::SessionSpec,
    pub binding: TerminalBinding,
    pub pane_address: String,
    pub projection_dir: PathBuf,
    /// `true` quando o bilhete desta vida foi limpo por `/clear` (ex.: `agy` voltando ao estado sem conversa).
    pub cleared: bool,
}
impl OtherOpening {
    pub fn lifecycle_id(&self) -> String {
        lifecycle_id(&self.spec.key, self.binding.generation)
    }
    pub(in crate::runtime) fn input_target(&self) -> Option<OtherTarget> {
        let agent = self.agent.as_ref()?;
        let (state_path, lease_path) = super::codex_terminal::queue_files(&self.projection_dir, &self.spec.key);
        Some(OtherTarget {
            key:self.spec.key.clone(), generation:self.binding.generation, name:self.spec.name.clone(),
            provider:hangar_transcript::Provider::parse(self.spec.provider.name())?, binding:self.binding.clone(),
            pane_address:self.pane_address.clone(), dirs:self.dirs.clone(), cwd:self.spec.cwd.clone(),
            pane_pid:self.pane_pid?, agent_pid:agent.pid, agent_birth:agent.birth,
            transcript:PathBuf::new(), state_path, lease_path, projection_dir:self.projection_dir.clone(),
            config_dirs:self.config_dirs.clone(), created:agent.birth.max(self.binding.created as f64),
        })
    }

}
#[derive(Clone, Debug)]
pub struct OtherProcess {
    pub pid: i64,
    pub birth: f64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OtherEnd {
    Requested,
    Disappeared,
    Replaced,
}
#[derive(Clone, Debug)]
pub struct OtherClosed {
    pub life: OtherDiscoveryState,
    pub reason: OtherEnd,
}
pub type OtherAfterClosed =
    Arc<dyn Fn(OtherClosed) -> BoxFuture<'static, Result<Vec<Value>, RuntimeError>> + Send + Sync>;
#[derive(Clone, Debug)]
pub enum OtherDiscoveryState {
    Ready(OtherTarget),
    Opening(OtherOpening),
}
#[derive(Clone)]
pub struct OtherDiscovery {
    pub find: Arc<
        dyn Fn(String) -> BoxFuture<'static, Option<Result<OtherDiscoveryState, RuntimeError>>>
            + Send
            + Sync,
    >,
    pub names: Arc<dyn Fn() -> BoxFuture<'static, Result<Vec<String>, RuntimeError>> + Send + Sync>,
}
pub struct OtherPreviewContext<'a> {
    pub target: &'a OtherTarget,
    pub state: &'a hangar_api::state::StateEvent,
    pub frame: Option<&'a str>,
    pub files: &'a [crate::state::preview::HookFile],
    pub marker: Option<(&'a str, f64)>,
    pub now: f64,
}
pub trait OtherPreviewSource: Send + Sync {
    fn interested(&self, target: &OtherTarget) -> bool;
    fn update(
        &self,
        context: OtherPreviewContext<'_>,
    ) -> Result<Option<hangar_api::preview::PreviewEvent>, RuntimeError>;
    fn forget(&self, target: &OtherTarget);
}
#[derive(Clone)]
pub struct OtherOptions {
    pub pool: crate::terminal_control::TerminalPool,
    pub inbox: Arc<crate::provider_models::inbox::Store>,
    pub processes: Arc<dyn crate::list::procs::ProcessView>,
    pub interactions: Arc<crate::interactions::InteractionStore>,
    pub hook_states: crate::list::facts_files::SharedHookStates,
    pub preview: Option<Arc<dyn OtherPreviewSource>>,
    pub after_closed: Option<OtherAfterClosed>,
    pub(crate) registry: Option<std::sync::Weak<super::gateway::RuntimeRegistry>>,
    pub tick: Duration,
    pub io_override: Option<Arc<dyn OtherIo>>,
}
impl OtherOptions {
    pub fn new(
        pool: crate::terminal_control::TerminalPool,
        inbox: Arc<crate::provider_models::inbox::Store>,
        processes: Arc<dyn crate::list::procs::ProcessView>,
        interactions: Arc<crate::interactions::InteractionStore>,
    ) -> Self {
        Self {
            pool,
            inbox,
            processes,
            interactions,
            hook_states: crate::list::facts_files::SharedHookStates::default(),
            preview: None,
            after_closed: None,
            registry: None,
            tick: Duration::from_millis(500),
            io_override: None,
        }
    }
}
type Response = oneshot::Sender<Result<RuntimeReply, RuntimeError>>;
enum Message {
    Control {
        id: String,
        kind: String,
        payload: Value,
        receipt: Option<Arc<super::queue::InputReceipt>>,
        response: Response,
    },
    Queue {
        id: String,
        action: Action,
        response: oneshot::Sender<Result<Value, RuntimeError>>,
    },
    Query {
        kind: String,
        response: oneshot::Sender<Result<Value, RuntimeError>>,
    },
    LimitProblem(Option<(String, String)>),
    Stop(oneshot::Sender<Result<(), RuntimeError>>),
}
const AGY_FEEDBACK_DISMISS_LIMIT: u8 = 2;

async fn try_dismiss_agy_feedback(
    target: &OtherTarget,
    io: &Arc<dyn OtherIo>,
    frame: Option<&OtherFrame>,
    held: bool,
    attempts: &mut u8,
) -> Option<OtherFrame> {
    if target.provider != hangar_transcript::Provider::Antigravity {
        return None;
    }
    let current = frame?;
    if !hangar_core::terminal_state::agy_feedback_survey(&current.text) {
        *attempts = 0;
        return None;
    }
    if held || *attempts >= AGY_FEEDBACK_DISMISS_LIMIT {
        return None;
    }
    *attempts = attempts.saturating_add(1);
    match drive::dismiss_agy_feedback(target, &**io).await {
        Ok(Some(after)) => {
            *attempts = 0;
            Some(after)
        }
        Ok(None) => {
            tracing::warn!(
                session = %target.name,
                attempts = *attempts,
                "pesquisa de feedback do Antigravity permaneceu aberta após Escape"
            );
            None
        }
        Err(error) => {
            tracing::warn!(
                session = %target.name,
                code = %error.code,
                attempts = *attempts,
                "falha ao dispensar pesquisa de feedback do Antigravity"
            );
            None
        }
    }
}

async fn dismiss_agy_feedback_for_input(
    target: &OtherTarget,
    io: &Arc<dyn OtherIo>,
    frames: &tokio::sync::watch::Sender<Option<Arc<OtherFrame>>>,
    frame: &mut Option<Arc<OtherFrame>>,
    attempts: &mut u8,
) {
    if let Some(after) = try_dismiss_agy_feedback(target, io, frame.as_deref(), false, attempts).await {
        let after = Arc::new(after);
        frames.send_replace(Some(after.clone()));
        *frame = Some(after);
    }
}

#[derive(Clone)]
pub struct OtherHandle {
    tx: mpsc::Sender<Message>,
    closed: Arc<AtomicBool>,
    task: Arc<Mutex<Option<tokio::task::JoinHandle<Result<(), RuntimeError>>>>>,
    snapshot: tokio::sync::watch::Receiver<Value>,
    frame: tokio::sync::watch::Receiver<Option<Arc<OtherFrame>>>,
}
impl OtherHandle {
    pub fn spawn(
        target: OtherTarget,
        queue: QueueActor,
        options: OtherOptions,
        live: LiveSender,
    ) -> Self {
        let queue = Arc::new(queue);
        let (tx, mut rx) = mpsc::channel(64);
        let closed = Arc::new(AtomicBool::new(false));
        let actor_closed = closed.clone();
        let (snapshots, snapshot) =
            tokio::sync::watch::channel(snapshot_value(&target, &queue.initial_state().rows, None));
        let io = options
            .io_override
            .clone()
            .unwrap_or_else(|| Arc::new(io::ProcessOtherIo::new(&target, &options)));
        let (frames, frame) = tokio::sync::watch::channel(None);
        let task = tokio::spawn(async move {
            let mut observer = Observer::new(&target, &options)?;
            let mut inputs = crate::telemetry_hooks::terminal::Watch::attach(queue.initial_state(), &target.binding.conversation, target.provider, &target.transcript);
            let mut deferred_episode = deferred_episode::DeferredEpisode::default();
            let receipt = Arc::new(std::sync::Mutex::new(super::receipt::ReceiptIndex::new(
                target.provider.as_str(),
                &target.binding.conversation,
            )));
            let mut tick = Box::pin(tokio::time::sleep(Duration::ZERO));
            let mut screen_rx: Option<tokio::sync::watch::Receiver<u64>> = None;
            let mut interested = false;
            let mut observed_at: Option<tokio::time::Instant> = None;
            let mut feedback_dismiss_attempts: u8 = 0;
            let flight = Arc::new(AtomicBool::new(false));
            loop {
                let message = tokio::select! {
                    message=rx.recv()=>message,
                    changed = async {
                        match screen_rx.as_mut() {
                            Some(rx) => rx.changed().await,
                            None => std::future::pending().await,
                        }
                    } => {
                        match changed {
                            Ok(()) => dispatch::coalesce_shadow_tick(&mut tick, observed_at, options.tick),
                            Err(_) => screen_rx = None,
                        }
                        continue;
                    }
                    _=&mut tick=>{
                        let next=options.preview.as_ref().is_some_and(|preview|preview.interested(&target));
                        if interested && !next {if let Some(preview)=&options.preview {preview.forget(&target);}let mut value=live.borrow().as_deref().cloned().unwrap_or_default();value.preview.clear();value.preview_flags=None;live.send_replace(Some(Arc::new(value)));}
                        interested=next;
                        let queue_held = || {
                            options
                                .registry
                                .as_ref()
                                .and_then(std::sync::Weak::upgrade)
                                .is_some_and(|registry| registry.queue_held(&target.name))
                        };
                        let mut observed = observer.read(&target, &io, interested).await;
                        if let Ok((_, ref read_frame)) = observed
                            && try_dismiss_agy_feedback(
                                &target,
                                &io,
                                Some(read_frame),
                                queue_held(),
                                &mut feedback_dismiss_attempts,
                            )
                            .await
                            .is_some()
                        {
                            observed = observer.read(&target, &io, interested).await;
                        }
                        let round_ok = match observer.publish(&target,&options,&live,&snapshots,&frames,interested,observed).await {
                            Ok(()) => {
                                observed_at = Some(tokio::time::Instant::now());
                                inputs.tick();
                                if screen_rx.as_ref().is_none_or(|rx| rx.has_changed().is_err()) {
                                    screen_rx = io.screen_changes().await;
                                }
                                if let Some(rx) = screen_rx.as_mut() {
                                    let _ = rx.borrow_and_update();
                                }
                                true
                            }
                            Err(error) => {
                                observed_at = None;
                                tracing::warn!(code=%error.code,"observação sem prova; conserva o último retrato");
                                if matches!(error.code.as_str(),"other_terminal_life_changed"|"other_terminal_conversation_changed"|"other_terminal_conversation_unavailable") && !flight.swap(true,Ordering::SeqCst) {
                                    if let Some(registry)=options.registry.as_ref().and_then(std::sync::Weak::upgrade) {let name=target.name.clone();let flight=flight.clone();tokio::spawn(async move {let _=registry.reconcile_other(&name).await;flight.store(false,Ordering::SeqCst);});}else{flight.store(false,Ordering::SeqCst);}
                                }
                                false
                            }
                        };
                        let frame=frames.borrow().clone();
                        if !queue_held()
                            && let Err(error) = dispatch::drain(
                                &target,
                                &queue,
                                &options,
                                &io,
                                &snapshots,
                                frame.as_deref(),
                                &mut deferred_episode,
                            )
                            .await
                        {
                            tracing::warn!(code=%error.code,"drenagem espera prova; não redigita");
                        }
                        let confirm_frame = round_ok.then_some(frame.as_deref()).flatten();
                        let _=confirm(&target,&queue,&receipt,&snapshots,confirm_frame).await;
                        // Fila retida ou tela presa numa pergunta não entrega nada: aí a cadência fica a de sempre.
                        let pending_queue = !queue_held()
                            && !frame.as_deref().is_some_and(|frame| drive::blocked(&target, frame))
                            && queue.snapshot().await.is_ok_and(|s| s.rows.iter().any(|r| r["confirmed"] != true && r["desistiu"] != true));
                        let working = live.borrow().as_ref().is_some_and(|state| state.public_state["state"] == "working");
                        let cadence = if interested {
                            Duration::from_millis(if working || pending_queue { 150 } else { 750 })
                        } else if pending_queue && options.tick < Duration::from_secs(60) {
                            options.tick.min(Duration::from_millis(150))
                        } else {
                            options.tick
                        };
                        tick.as_mut().reset(tokio::time::Instant::now()+cadence);
                        continue;
                    }
                };
                let Some(message) = message else {
                    break;
                };
                match message {
                    Message::Control {
                        id,
                        kind,
                        payload,
                        receipt: _receipt,
                        response,
                    } => {
                        let result = async {
                            if kind == "input" {
                                if let Some(text) = payload["text"].as_str().filter(|text| text.trim_start().starts_with('/')) {
                                    // Comando de barra não tem linha na fila: com a fila retida pela troca, ele cairia na
                                    // origem (um `/clear` esvaziaria a conversa que está indo embora).
                                    if options
                                        .registry
                                        .as_ref()
                                        .and_then(std::sync::Weak::upgrade)
                                        .is_some_and(|registry| registry.queue_held(&target.name))
                                    {
                                        return Ok(RuntimeReply {
                                            operation_id: id,
                                            disposition: Disposition::Deferred,
                                            payload: json!({"code": "queue_held", "queued": false}),
                                        });
                                    }
                                    let mut frame = frames.borrow().clone();
                                    dismiss_agy_feedback_for_input(&target, &io, &frames, &mut frame, &mut feedback_dismiss_attempts).await;
                                    let sent_at = crate::provider_hooks::timestamp();
                                    let reply = dispatch::direct_prompt(&target, &options, &io, &id, text, frame.as_deref(), &mut deferred_episode).await?;
                                    if target.provider == hangar_transcript::Provider::Antigravity
                                        && text.split_whitespace().next() == Some("/clear")
                                        && reply.disposition == Disposition::Accepted
                                    {
                                        let pane = target.binding.pane.clone();
                                        let pane_pid = target.pane_pid;
                                        let dirs = target.dirs.clone();
                                        let processes = options.processes.clone();
                                        let marked = tokio::task::spawn_blocking(move || {
                                            let path = crate::list::discover_other::agy_ticket_path(&pane, Some(pane_pid), &*processes, &dirs);
                                            crate::provider_hooks::clear_agy_ticket_after(&path, sent_at)
                                        }).await;
                                        match marked {
                                            Ok(Ok(false)) => tracing::debug!(session = %target.name, "bilhete do agy regravado depois do /clear: vínculo mais novo fica"),
                                            Ok(Ok(true)) => {
                                                if !flight.swap(true, Ordering::SeqCst) {
                                                    if let Some(registry) = options.registry.as_ref().and_then(std::sync::Weak::upgrade) {
                                                        let name = target.name.clone();
                                                        let flight = flight.clone();
                                                        tokio::spawn(async move {
                                                            if let Some(Err(error)) = registry.reconcile_other(&name).await {
                                                                tracing::warn!(session = %name, code = %error.code, "reconciliação do /clear no agy falhou");
                                                            }
                                                            flight.store(false, Ordering::SeqCst);
                                                        });
                                                    } else {
                                                        flight.store(false, Ordering::SeqCst);
                                                    }
                                                }
                                            }
                                            Ok(Err(code)) => tracing::warn!(session = %target.name, code, "bilhete do /clear no agy não gravado"),
                                            Err(_) => tracing::warn!(session = %target.name, "worker do bilhete do /clear no agy caiu"),
                                        }
                                    }
                                    return Ok(reply);
                                }
                                match payload["text"]
                                    .as_str()
                                    .filter(|text| super::queue::queue_text_ok(text))
                                {
                                    Some(text) => match queue
                                        .exec(
                                            target.generation,
                                            &format!("other-input:{id}"),
                                            clock(),
                                            Action::Append {
                                                text: text.into(),
                                                delivered: false,
                                                ts: None,
                                                pre_transcript: payload["pre_transcript"] == true,
                                                entry_id: Some(id.clone()),
                                            },
                                        )
                                        .await
                                    {
                                        Ok(_) => {
                                            if options
                                                .registry
                                                .as_ref()
                                                .and_then(std::sync::Weak::upgrade)
                                                .is_some_and(|registry| registry.queue_held(&target.name))
                                            {
                                                return Ok(RuntimeReply {
                                                    operation_id: id,
                                                    disposition: Disposition::Deferred,
                                                    payload: json!({"code": "queue_held"}),
                                                });
                                            }
                                            let mut frame = frames.borrow().clone();
                                            dismiss_agy_feedback_for_input(&target, &io, &frames, &mut frame, &mut feedback_dismiss_attempts).await;
                                            match dispatch::drain(
                                                &target,
                                                &queue,
                                                &options,
                                                &io,
                                                &snapshots,
                                                frame.as_deref(),
                                                &mut deferred_episode,
                                            )
                                            .await
                                            {
                                                Ok(_) => {
                                                    native::input_reply(&target, &queue, id).await
                                                }
                                                Err(error) => Err(error),
                                            }
                                        }
                                        Err(_) => Err(failed("queue_io")),
                                    },
                                    None => Err(failed("invalid_text")),
                                }
                            } else {
                                let payload = payload;
                                let mut control = kind.as_str();
                                if matches!(control, "steer_entry" | "steer_queue" | "steer_first")
                                {
                                    if options
                                        .registry
                                        .as_ref()
                                        .and_then(std::sync::Weak::upgrade)
                                        .is_some_and(|registry| registry.queue_held(&target.name))
                                    {
                                        return Ok(RuntimeReply {
                                            operation_id: id.clone(),
                                            disposition: Disposition::Rejected,
                                            payload: json!({
                                                "error": "a sessão está trocando de agente",
                                                "code": "session_transfer_busy",
                                            }),
                                        });
                                    }
                                    // O C-s orienta a fila interna da TUI, que só tem as linhas já digitadas.
                                    if let Some(entry) = payload["entry_id"].as_str() {
                                        let state =
                                            queue.snapshot().await.map_err(|_| failed("queue_io"))?;
                                        if !state.rows.iter().any(|row| row["id"] == entry && row["delivered"] == true) {
                                            return Ok(RuntimeReply { operation_id: id.clone(), disposition: Disposition::Rejected,
                                                payload: json!({"ok": false, "code": "steer_no_turn"}) });
                                        }
                                    }
                                    // O Jev decidiu sobre um turno: outro turno não recebe a mensagem.
                                    if let Some(expected) = payload.get("expected_turn").filter(|value| !value.is_null())
                                        && crate::runtime::protocol::turn_marker(&snapshots.borrow()["view"]).as_ref() != Some(expected)
                                    {
                                        return Ok(RuntimeReply { operation_id: id.clone(), disposition: Disposition::Rejected,
                                            payload: json!({"ok": false, "code": "queue_steer_work_changed"}) });
                                    }
                                    control = "steer_queue";
                                }
                                let frame = frames.borrow().clone();
                                match drive::control(
                                    &target,
                                    &*io,
                                    &options.interactions,
                                    &id,
                                    control,
                                    &payload,
                                    frame.as_deref(),
                                )
                                .await
                                {
                                    Ok(mut outcome) => {
                                        if let Some(text) = outcome.fallback_text {
                                            let entry = payload["entry_id"]
                                                .as_str()
                                                .unwrap_or(&id)
                                                .to_owned();
                                            let state = queue
                                                .snapshot()
                                                .await
                                                .map_err(|_| failed("queue_io"))?;
                                            let action = if state
                                                .rows
                                                .iter()
                                                .any(|row| row["id"] == entry)
                                            {
                                                Action::Promote {
                                                    entry_id: entry.clone(),
                                                }
                                            } else {
                                                Action::Append {
                                                    text,
                                                    delivered: false,
                                                    ts: None,
                                                    pre_transcript: false,
                                                    entry_id: Some(entry.clone()),
                                                }
                                            };
                                            queue
                                                .exec(
                                                    target.generation,
                                                    &format!("fallback:{id}"),
                                                    clock(),
                                                    action,
                                                )
                                                .await
                                                .map_err(|_| failed("queue_io"))?;
                                            let _ = dispatch::drain(
                                                &target, &queue, &options, &io, &snapshots, None, &mut deferred_episode,
                                            )
                                            .await?;
                                            outcome.reply =
                                                native::input_reply(&target, &queue, entry).await?;
                                        }
                                        if control == "interrupt"
                                            && payload["clear"] == true
                                            && outcome.reply.disposition == Disposition::Accepted
                                        {
                                            queue
                                                .exec(
                                                    target.generation,
                                                    &format!("interrupt-clear:{id}"),
                                                    clock(),
                                                    Action::Clear,
                                                )
                                                .await
                                                .map_err(|_| failed("queue_io"))?;
                                        }
                                        // O Kimi só grava a mensagem orientada no fim do turno: a baixa é agora.
                                        if control == "steer_queue" && outcome.reply.payload["steered"] == true {
                                            let state = queue.snapshot().await.map_err(|_| failed("queue_io"))?;
                                            let ids: Vec<String> = state.rows.iter()
                                                .filter(|row| row["delivered"] == true && row["confirmed"] != true)
                                                .filter_map(|row| row["id"].as_str().map(str::to_owned)).collect();
                                            if !ids.is_empty() {
                                                queue.exec(target.generation, &format!("steer-confirm:{id}"), clock(),
                                                    Action::Confirm { entry_ids: ids.clone() }).await.map_err(|_| failed("queue_io"))?;
                                            }
                                            outcome.reply.payload["ids"] = json!(ids);
                                        }
                                        Ok(outcome.reply)
                                    }
                                    Err(error) => Err(error),
                                }
                            }
                        }
                        .await;
                        let _ = publish_snapshot(&target, &queue, &snapshots, None).await;
                        if result.is_ok() {
                            dispatch::hurry_tick(&mut tick, options.tick);
                        }
                        let _ = response.send(result);
                    }
                    Message::Queue {
                        id,
                        action,
                        response,
                    } => {
                        let result = queue
                            .exec(target.generation, &id, clock(), action)
                            .await
                            .map_err(|_| failed("queue_io"));
                        let _ = publish_snapshot(&target, &queue, &snapshots, None).await;
                        if result.is_ok() {
                            dispatch::hurry_tick(&mut tick, options.tick);
                        }
                        let _ = response.send(result);
                    }
                    Message::Query { kind, response } => {
                        let value = match kind.as_str() {
                            "confirm" => {
                                let fresh_limit = options.tick.saturating_mul(2).max(Duration::from_secs(5));
                                let fresh = observed_at.is_some_and(|at| at.elapsed() <= fresh_limit);
                                let frame = fresh.then(|| frames.borrow().clone()).flatten();
                                confirm(&target, &queue, &receipt, &snapshots, frame.as_deref()).await
                            }
                            "drain" => {
                                let held = options
                                    .registry
                                    .as_ref()
                                    .and_then(std::sync::Weak::upgrade)
                                    .is_some_and(|registry| registry.queue_held(&target.name));
                                let mut frame = frames.borrow().clone();
                                if !held {
                                    dismiss_agy_feedback_for_input(
                                        &target,
                                        &io,
                                        &frames,
                                        &mut frame,
                                        &mut feedback_dismiss_attempts,
                                    )
                                    .await;
                                }
                                dispatch::drain(
                                    &target,
                                    &queue,
                                    &options,
                                    &io,
                                    &snapshots,
                                    frame.as_deref(),
                                    &mut deferred_episode,
                                )
                                .await
                            }
                            "projection" => queue
                                .exec(
                                    target.generation,
                                    "other-projection",
                                    clock(),
                                    Action::EnsureProjection,
                                )
                                .await
                                .map_err(|_| failed("queue_io")),
                            _ => publish_snapshot(&target, &queue, &snapshots, None)
                                .await
                                .map(|_| snapshots.borrow().clone()),
                        };
                        let _ = response.send(value);
                    }
                    Message::LimitProblem(problem) => {
                        observer.limit_problem = problem.clone();
                        let prior = live.borrow().clone();
                        if let Some(prior) = prior {
                            let mut next = (*prior).clone();
                            match problem {
                                Some((code, detail)) => {
                                    next.public_state["problema"] = json!(code);
                                    next.public_state["problema_detalhe"] = json!(detail);
                                }
                                None => {
                                    if next.public_state["problema"]
                                        .as_str()
                                        .is_some_and(|code| code.starts_with("limit_switch_"))
                                    {
                                        next.public_state["problema"] = Value::Null;
                                        next.public_state["problema_detalhe"] = Value::Null;
                                    }
                                }
                            }
                            let public_state = next.public_state.clone();
                            snapshots.send_if_modified(|view| {
                                if view["view"]["public_state"] != public_state {
                                    view["view"]["public_state"] = public_state;
                                    true
                                } else {
                                    false
                                }
                            });
                            live.send_replace(Some(Arc::new(next)));
                        }
                    }
                    Message::Stop(response) => {
                        let _ = response.send(Ok(()));
                        break;
                    }
                }
            }
            actor_closed.store(true, Ordering::Release);
            io.release().await;
            drive::forget(&target);
            if let Some(preview) = &options.preview {
                preview.forget(&target);
            }
            Arc::try_unwrap(queue)
                .map_err(|_| failed("queue_busy"))?
                .shutdown()
                .await
                .map_err(|_| failed("queue_io"))
        });
        Self {
            tx,
            closed,
            task: Arc::new(Mutex::new(Some(task))),
            snapshot,
            frame,
        }
    }
    pub fn last_frame(&self) -> tokio::sync::watch::Receiver<Option<Arc<OtherFrame>>> {
        self.frame.clone()
    }
    pub async fn command(&self, command: RuntimeCommand) -> Result<RuntimeReply, RuntimeError> {
        let kind = serde_json::to_value(command.kind)
            .map_err(|_| failed("runtime_command"))?
            .as_str()
            .ok_or_else(|| failed("runtime_command"))?
            .to_owned();
        self.control(command.operation_id, kind, command.payload)
            .await
    }
    pub async fn control(
        &self,
        id: String,
        kind: String,
        payload: Value,
    ) -> Result<RuntimeReply, RuntimeError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(failed("runtime_stopping"));
        }
        let (response, rx) = oneshot::channel();
        self.tx
            .send(Message::Control {
                receipt: super::queue::InputReceipt::get(&id),
                id,
                kind,
                payload,
                response,
            })
            .await
            .map_err(|_| failed("runtime_closed"))?;
        rx.await.map_err(|_| failed(super::protocol::REPLY_LOST))?
    }
    pub async fn queue(&self, id: String, action: Action) -> Result<Value, RuntimeError> {
        let (response, rx) = oneshot::channel();
        self.tx
            .send(Message::Queue {
                id,
                action,
                response,
            })
            .await
            .map_err(|_| failed("runtime_closed"))?;
        rx.await.map_err(|_| failed("runtime_closed"))?
    }
    async fn query(&self, kind: &str) -> Result<Value, RuntimeError> {
        let (response, rx) = oneshot::channel();
        self.tx
            .send(Message::Query {
                kind: kind.into(),
                response,
            })
            .await
            .map_err(|_| failed("runtime_closed"))?;
        rx.await.map_err(|_| failed("runtime_closed"))?
    }
    pub async fn snapshot(&self) -> Result<Value, RuntimeError> {
        if self.closed.load(Ordering::Acquire) {
            Err(failed("runtime_closed"))
        } else {
            Ok(self.snapshot.borrow().clone())
        }
    }
    pub async fn drain(&self) -> Result<Value, RuntimeError> {
        self.query("drain").await
    }
    pub async fn confirm(&self) -> Result<Value, RuntimeError> {
        self.query("confirm").await
    }
    pub async fn ensure_projection(&self) -> Result<Value, RuntimeError> {
        self.query("projection").await
    }
    pub async fn show_limit_problem(&self, problem: Option<(String, String)>) {
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        let _ = self.tx.send(Message::LimitProblem(problem)).await;
    }
    pub async fn stop(&self) -> Result<(), RuntimeError> {
        let mut task = self.task.lock().await;
        let Some(task) = task.take() else {
            return Ok(());
        };
        self.closed.store(true, Ordering::Release);
        let (response, rx) = oneshot::channel();
        let sent = self.tx.send(Message::Stop(response)).await;
        let reply = if sent.is_ok() {
            rx.await.map_err(|_| failed("runtime_closed"))?
        } else {
            Ok(())
        };
        task.await.map_err(|_| failed("runtime_panic"))??;
        reply
    }
}

/// A geração só nasce em um quando não existe estado durável desta chave.
pub fn queue_identity(
    queue_dir: &std::path::Path,
    key: &str,
) -> Result<(u64, PathBuf, PathBuf), RuntimeError> {
    if !super::codex_terminal::valid_key(key) {
        return Err(failed("runtime_binding"));
    }
    let (state, lease) = super::codex_terminal::queue_files(queue_dir, key);
    let generation = match super::queue::load_state(&state) {
        Ok(None) => 1,
        Err(_) => return Err(failed("queue_io")),
        Ok(Some(state)) => {
            if state.owner_key != key || state.generation == 0 {
                return Err(failed("runtime_generation"));
            }
            state.generation
        }
    };
    Ok((generation, state, lease))
}

fn clock() -> super::protocol::ClockSample {
    super::protocol::ClockSample {
        monotonic_s: 0.0,
        epoch_s: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |time| time.as_secs_f64()),
    }
}

fn snapshot_value(target: &OtherTarget, rows: &[Value], alive: Option<bool>) -> Value {
    json!({"key":target.key,"generation":target.generation,"error":null,"queue":rows,
        "view":{"alive":alive,"conversation":target.binding.conversation,"transcript":target.transcript,"terminal":true,"headless":false,"public_state":null}})
}
async fn publish_snapshot(
    target: &OtherTarget,
    queue: &QueueActor,
    snapshot: &tokio::sync::watch::Sender<Value>,
    alive: Option<bool>,
) -> Result<(), RuntimeError> {
    let state = queue.snapshot().await.map_err(|_| failed("queue_io"))?;
    snapshot.send_if_modified(|next| {
        let mut changed = next["queue"].as_array().is_none_or(|rows| *rows != state.rows);
        if changed {
            next["queue"] = Value::Array(state.rows.clone());
        }
        if let Some(alive) = alive {
            changed |= replace(&mut next["view"]["alive"], json!(alive));
        }
        changed |= replace(&mut next["key"], json!(target.key));
        changed | replace(&mut next["generation"], json!(target.generation))
    });
    Ok(())
}
/// Troca o campo só se o valor mudou: o retrato igual não é republicado a cada rodada.
fn replace(slot: &mut Value, value: Value) -> bool {
    let changed = *slot != value;
    if changed {
        *slot = value;
    }
    changed
}

struct Observer {
    cache: Arc<std::sync::Mutex<observe::FileCache>>,
    memory: crate::terminal_state::ReducerMemory,
    pending: Option<crate::interactions::InteractionTarget>,
    binding: crate::interactions::InteractionBinding,
    working_revision: u64,
    in_progress: bool,
    /// A faixa ao vivo do `agy`, que o sem terminal recebe pelo ACP.
    agy_tool: Arc<std::sync::Mutex<hangar_agy_live::AgyLiveTool>>,
    /// Último limite já emitido para o vigia neste turno (`working_revision`, chave).
    limit_emitted: Option<(u64, String)>,
    /// Aviso publicado pelo vigia da troca automática quando não houve destino com folga ou houve falha.
    limit_problem: Option<(String, String)>,
}
impl Observer {
    fn new(target: &OtherTarget, options: &OtherOptions) -> Result<Self, RuntimeError> {
        let binding = crate::interactions::InteractionBinding {
            key: target.key.clone(),
            generation: target.generation,
            conversation: target.binding.conversation.clone(),
        };
        options
            .interactions
            .bind(&binding)
            .map_err(crate::interactions::runtime_error)?;
        Ok(Self {
            cache: Arc::new(std::sync::Mutex::new(observe::FileCache::new(options.hook_states.clone()))),
            memory: Default::default(),
            pending: None,
            binding,
            working_revision: 0,
            in_progress: false,
            agy_tool: Arc::new(std::sync::Mutex::new(Default::default())),
            limit_emitted: None,
            limit_problem: None,
        })
    }
    #[cfg(test)]
    async fn round(
        &mut self,
        target: &OtherTarget,
        options: &OtherOptions,
        io: &Arc<dyn OtherIo>,
        live: &LiveSender,
        snapshot: &tokio::sync::watch::Sender<Value>,
        frames: &tokio::sync::watch::Sender<Option<Arc<OtherFrame>>>,
        interested: bool,
    ) -> Result<(), RuntimeError> {
        let observed = self.read(target, io, interested).await;
        self.publish(target, options, live, snapshot, frames, interested, observed)
            .await
    }
    async fn publish(
        &mut self,
        target: &OtherTarget,
        options: &OtherOptions,
        live: &LiveSender,
        snapshot: &tokio::sync::watch::Sender<Value>,
        frames: &tokio::sync::watch::Sender<Option<Arc<OtherFrame>>>,
        interested: bool,
        observed: Result<(observe::Observation, OtherFrame), RuntimeError>,
    ) -> Result<(), RuntimeError> {
        match observed {
            Ok((mut observed, frame)) => {
                if let Some(previous) = &self.pending
                    && observed
                        .pending
                        .as_ref()
                        .is_none_or(|pending| pending.target != *previous)
                {
                    options
                        .interactions
                        .observe(&self.binding, previous, None)
                        .map_err(crate::interactions::runtime_error)?;
                }
                self.pending = observed
                    .pending
                    .as_ref()
                    .map(|pending| pending.target.clone());
                if let Some(pending) = observed.pending {
                    let id = options
                        .interactions
                        .observe(&self.binding, &pending.target, Some(pending.semantic))
                        .map_err(crate::interactions::runtime_error)?;
                    observed.state.interaction_id = id.clone();
                    if pending.target.kind == crate::interactions::InteractionKind::Question {
                        let mut form = json!({
                            "interaction_id": id,
                            "questions": question_payload(&pending.questions),
                        });
                        if target.provider == hangar_transcript::Provider::Antigravity {
                            form["provider"] = json!("antigravity");
                        }
                        observed.state.codex_question = form.as_object().cloned();
                    }
                }
                let progress = observed.state.state == "working"
                    || self.in_progress && observed.state.state == "awaiting_input";
                if progress && !self.in_progress {
                    self.working_revision = self.working_revision.saturating_add(1);
                    self.limit_problem = None;
                }
                self.in_progress = progress;
                if crate::telemetry_hooks::speed_awaits_ready(&target.name) && (observed.state.state == "working" || drive::ready(target, &frame) && !drive::blocked(target, &frame)) {
                    crate::telemetry_hooks::speed_ready(&target.name);
                }
                self.memory = observed.memory;
                // Turno do Antigravity que parou numa falha (cota, rede): o mesmo aviso do sem terminal, que a pessoa vê
                // até o próximo pedido. A tentativa que o `agy` recupera não conta.
                if target.provider == hangar_transcript::Provider::Antigravity && observed.state.state == "idle" && observed.state.problema.is_none() {
                    let (band, transcript) = (self.agy_tool.clone(), target.transcript.clone());
                    let failure = tokio::task::spawn_blocking(move || {
                        let failure = band.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).failure(&transcript)?;
                        // A falha fecha o turno: a data do transcript é a hora dela (ou logo depois), não a desta rodada,
                        // que pode vir muito depois (servidor que subiu de novo).
                        let written = std::fs::metadata(&transcript).and_then(|metadata| metadata.modified()).ok()
                            .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
                            .map(|at| at.as_secs_f64());
                        Some((failure, written))
                    })
                        .await.unwrap_or_else(|_| {
                            tracing::warn!(code = "agy_live_task_failed", "falha do turno do Antigravity não lida nesta rodada");
                            None
                        });
                    if let Some((detail, written)) = failure {
                        observed.state.problema = Some("headless_turno_erro".into());
                        observed.state.problema_detalhe = Some(detail.clone());
                        if hangar_antigravity::acp::is_quota_limit_error(&detail)
                            && self.limit_emitted.as_ref() != Some(&(self.working_revision, detail.clone()))
                        {
                            self.limit_emitted = Some((self.working_revision, detail.clone()));
                            if let Some(registry) = options.registry.as_ref().and_then(std::sync::Weak::upgrade) {
                                let failed_at = written.map_or(observed.now, |at| at.min(observed.now));
                                let resets_at = hangar_antigravity::acp::quota_limit_reset_secs(&detail)
                                    .map(|secs| failed_at + secs);
                                // Sem a conta: o alvo não sabe em qual conta do Antigravity a sessão roda, e o vigia
                                // a tira do spec.
                                registry.usage_limit(super::gateway::LimitHit {
                                    name: target.name.clone(),
                                    provider: "antigravity".into(),
                                    account: None,
                                    limit: super::protocol::UsageLimit {
                                        window: "antigravity".into(),
                                        resets_at,
                                    },
                                });
                            }
                        }
                    }
                }
                if target.provider == hangar_transcript::Provider::Kimi && observed.state.state == "idle" {
                    let kimi_key = observed
                        .kimi_limit_error
                        .clone()
                        .or_else(|| observed.state.limited.then(|| observed.state.limit_reset.clone().unwrap_or_else(|| "limited".into())));
                    if let Some(key) = kimi_key
                        && self.limit_emitted.as_ref() != Some(&(self.working_revision, key.clone()))
                    {
                        self.limit_emitted = Some((self.working_revision, key));
                        if let Some(registry) = options.registry.as_ref().and_then(std::sync::Weak::upgrade) {
                            registry.usage_limit(super::gateway::LimitHit {
                                name: target.name.clone(),
                                provider: "kimi".into(),
                                account: observed.kimi_account.clone(),
                                limit: super::protocol::UsageLimit {
                                    window: "kimi".into(),
                                    resets_at: None,
                                },
                            });
                        }
                    }
                }
                if let Some((code, detail)) = &self.limit_problem {
                    observed.state.problema = Some(code.clone());
                    observed.state.problema_detalhe = Some(detail.clone());
                }
                let prior = live.borrow().clone();
                let mut next = super::protocol::LiveState {
                    binding: Some(self.binding.clone()),
                    public_state: {
                        let mut value = serde_json::to_value(&observed.state)
                            .map_err(|_| failed("other_terminal_state_invalid"))?;
                        // A lista lê o estado pelo retrato do registro, que só leva o `public_state`.
                        let footer = footer_model(observed.footer.as_ref());
                        if !footer.is_null() { value["footer_model"] = footer; }
                        value
                    },
                    error: None,
                    ..prior.as_deref().cloned().unwrap_or_default()
                };
                // A faixa só com o chat aberto, como a prévia: ninguém lê a faixa sem ele. A ferramenta em uso da linha
                // da lista também com o turno rodando.
                let mut current_tool = None;
                let working = observed.state.state == "working";
                if target.provider == hangar_transcript::Provider::Antigravity && (interested || working) {
                    // Lê arquivos: fora do executor, como a leitura da rodada; o cache segue entre as rodadas.
                    let (band, transcript) = (self.agy_tool.clone(), target.transcript.clone());
                    let found = tokio::task::spawn_blocking(move || band.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).tool(&transcript, working))
                        .await.unwrap_or_else(|_| {
                            tracing::warn!(code = "agy_live_task_failed", "faixa ao vivo do Antigravity não lida nesta rodada");
                            None
                        });
                    current_tool = found.as_ref().map(|(name, input)| hangar_transcript::current_tool::current_tool(name, &Value::Object(input.clone())));
                    next.tool = if interested { found.map(|(name, input)| crate::runtime::antigravity::live_tool(&name, input)).unwrap_or_default() } else { String::new() };
                }
                if interested
                    && let Some(preview) = &options.preview
                    && let Some(event) = preview.update(OtherPreviewContext {
                        target,
                        state: &observed.state,
                        frame: frame.styled.as_deref().or(Some(&frame.text)),
                        files: &observed.files,
                        marker: observed
                            .marker
                            .as_ref()
                            .map(|(state, ts)| (state.as_str(), *ts)),
                        now: observed.now,
                    })?
                {
                    next.preview = event.text;
                    next.preview_flags = Some((event.md, event.full, event.vivo));
                }
                snapshot.send_if_modified(|view| {
                    let mut changed = replace(&mut view["error"], Value::Null);
                    changed |= replace(&mut view["view"]["alive"], json!(true));
                    if view["view"]["public_state"] != next.public_state {
                        view["view"]["public_state"] = next.public_state.clone();
                        changed = true;
                    }
                    changed |= replace(&mut view["view"]["in_progress"], json!(progress));
                    changed |= replace(&mut view["view"]["current_tool"], json!(current_tool));
                    changed | replace(&mut view["view"]["working_revision"], json!(self.working_revision))
                });
                frames.send_replace(Some(Arc::new(frame)));
                if prior.as_ref().is_none_or(|prior| **prior != next) {
                    live.send_replace(Some(Arc::new(next)));
                }
                Ok(())
            }
            Err(error) => {
                let previous = live.borrow().clone();
                let mut next = previous.as_deref().cloned().unwrap_or_default();
                next.binding = Some(self.binding.clone());
                next.error = Some((error.code.clone(), error.message.clone()));
                live.send_replace(Some(Arc::new(next)));
                if error.code == "other_terminal_life_changed"
                    || error.code == "other_terminal_conversation_changed"
                {
                    options
                        .interactions
                        .forget_binding(&self.binding)
                        .map_err(crate::interactions::runtime_error)?;
                    if let Some(preview) = &options.preview {
                        preview.forget(target);
                    }
                    let mut view = snapshot.borrow().clone();
                    view["error"] = json!(error.code);
                    snapshot.send_replace(view);
                }
                Err(error)
            }
        }
    }
    async fn read(
        &self,
        target: &OtherTarget,
        io: &Arc<dyn OtherIo>,
        interested: bool,
    ) -> Result<(observe::Observation, OtherFrame), RuntimeError> {
        // Uma prova só, depois da leitura. A identidade do pane é a do instante da captura (veio na
        // mesma chamada); o agente é conferido no fim. Vida trocada entre os dois aparece na rodada
        // seguinte. Sem a identidade da captura, a prova inteira é do fim.
        let frame = match io.capture().await {
            Ok(frame) => frame,
            Err(_) if !io.prove(target).await? => return Err(failed("other_terminal_life_changed")),
            Err(error) => return Err(error),
        };
        let (owned, text, memory, cache) = (
            target.clone(),
            frame.text.clone(),
            self.memory.clone(),
            self.cache.clone(),
        );
        let observed = tokio::task::spawn_blocking(move || {
            let mut cache = cache
                .lock()
                .map_err(|_| failed("other_terminal_files_unavailable"))?;
            observe::read(&owned, &text, memory, &mut cache, interested)
        })
        .await
        .map_err(|_| failed("other_terminal_observation_worker"))??;
        if !io.prove_observed(target).await? {
            return Err(failed("other_terminal_life_changed"));
        }
        Ok((observed, frame))
    }
}

/// Modelo e esforço do rodapé do `agy` no retrato: a lista não captura o pane.
fn footer_model(footer: Option<&crate::terminal_state::AgyFooter>) -> Value {
    footer.map_or(Value::Null, |footer| json!({"name":footer.model,"effort":footer.effort}))
}

fn inbox_line(target: &OtherTarget, inbox: &crate::provider_models::inbox::Store) -> Option<String> {
    inbox.line_for(Some(&target.key), (!target.binding.windows).then_some(target.binding.pane.as_str()))
}

fn question_payload(questions: &[Value]) -> Vec<Value> {
    questions.iter().map(|question| {
        let multi = question["multiSelect"].as_bool()
            .or_else(|| question["multi_select"].as_bool())
            .unwrap_or(false);
        let mut obj = json!({
            "header": question["header"].as_str().unwrap_or(""),
            "question": question["question"].as_str().unwrap_or(""),
            "multiSelect": multi,
            "options": question["options"].as_array().into_iter().flatten().map(|option| json!({
                "label": option["label"].as_str().unwrap_or(""),
                "description": option["description"].as_str().unwrap_or(""),
                "preview": option["preview"].as_str().unwrap_or("")
            })).collect::<Vec<_>>()
        });
        if let Some(is_other) = question["isOther"].as_bool().or_else(|| question["is_other"].as_bool()) {
            obj["isOther"] = json!(is_other);
        }
        obj
    }).collect()
}
const UNPROVED_GIVE_UP_AFTER: f64 = 30.0;

/// Só libera a desistência de uma entrega incerta quando a caixa do terminal foi lida e está vazia:
/// se o texto ainda está no prompt, desistir deixaria o rascunho preso no terminal.
fn composer_free_for_give_up(target: &OtherTarget, frame: Option<&OtherFrame>) -> bool {
    let Some(frame) = frame else { return false };
    let pane = hangar_other_terminal_policy::CapturedPane {
        text: &frame.text,
        typed: frame.typed.as_deref(),
        styled: frame.styled.as_deref(),
        editor: frame.editor.as_deref(),
    };
    hangar_other_terminal_policy::composer(target.provider, pane)
        .is_some_and(|composer| composer.content.trim().is_empty() && composer.placeholders.is_empty())
}

async fn confirm(
    target: &OtherTarget,
    queue: &Arc<QueueActor>,
    receipt: &Arc<std::sync::Mutex<super::receipt::ReceiptIndex>>,
    snapshot: &tokio::sync::watch::Sender<Value>,
    frame: Option<&OtherFrame>,
) -> Result<Value, RuntimeError> {
    let state = queue.snapshot().await.map_err(|_| failed("queue_io"))?;
    receipt.lock().map_err(|_| failed("receipt_panic"))?.set_other_rows(state);
    let (mut confirmed, legacy) = super::actor::prove_inputs(
        queue.clone(),
        receipt.clone(),
        target.transcript.clone(),
        Some(target.binding.conversation.clone()),
        target.generation,
        clock(),
    )
    .await?;
    let public_state = snapshot.borrow()["view"]["public_state"]["state"].as_str().map(str::to_owned);
    let state = queue.snapshot().await.map_err(|_| failed("queue_io"))?;
    let sample = clock();
    let blocked = state.terminal_write_blocked(&target.binding.conversation);
    let composer_empty = composer_free_for_give_up(target, frame);
    let composer_free = || public_state.as_deref() == Some("idle") && composer_empty;
    // Entrega incerta que segue sem prova depois do prazo, com a caixa vazia, é desistida sozinha
    // (sem reenviar) quando o agente está parado ou quando o transcript já recebeu mensagem posterior
    // do usuário (a conversa já seguiu adiante no terminal), soltando a `terminal_write_barrier`.
    if blocked && composer_empty {
        let owner = state.runtime_state["terminal_write_barrier"]["operation_id"].as_str();
        let op = owner
            .and_then(|id| state.operations.get(id).map(|op| (id, op)))
            // Trava sem dona gravada: a incerta que segura a escrita, nunca outra linha à espera de prova.
            .or_else(|| {
                state.operations.iter()
                    .find(|(key, op)| !key.starts_with("call::") && op.status == super::queue::Status::Unknown
                        && op.entry_id.is_some() && op.payload["kind"] == "input")
                    .map(|(key, op)| (key.as_str(), op))
            });
        if let Some((op_id, op)) = op && let Some(entry_id) = op.entry_id.clone() {
            let row = state.rows.iter().find(|row| row["id"].as_str() == Some(entry_id.as_str())).cloned();
            let dispatched = row.as_ref()
                .and_then(|row| ["attempt_ts", "dispatched_ts", "claimed_ts", "ts"].iter().find_map(|key| row[*key].as_f64()));
            if dispatched.is_some_and(|ts| sample.epoch_s - ts >= UNPROVED_GIVE_UP_AFTER) {
                let cursor = serde_json::from_value::<super::receipt::DispatchCursor>(op.dispatch_cursor.clone()).ok();
                enum BarrierCheck {
                    Confirmed(super::receipt::ReceiptProof),
                    Advanced,
                    Hold,
                }
                let check = if public_state.as_deref() == Some("idle") {
                    BarrierCheck::Advanced
                } else {
                    let receipt = Arc::clone(receipt);
                    let transcript = target.transcript.clone();
                    let cursor_for_scan = cursor.clone();
                    let row_for_match = row.clone();
                    let used = state.used_occurrences.clone();
                    let rows_now = Arc::clone(&state);
                    tokio::task::spawn_blocking(move || {
                        let mut guard = receipt.lock().map_err(|_| failed("receipt_panic"))?;
                        // A seleção pelo maior prefixo precisa das confirmações feitas por `prove_inputs`.
                        guard.set_other_rows(rows_now);
                        // `prove_inputs` sai cedo sem ler o transcript quando não há cursor válido; garante leitura aqui.
                        if guard.scan(&transcript).is_err() {
                            return Ok(BarrierCheck::Hold);
                        }
                        // Se a própria entrada apareceu no transcript entre `prove_inputs` e este scan,
                        // confirma a ocorrência em vez de gravar `GiveUp` falso.
                        if let (Some(cur), Some(r)) = (cursor_for_scan.as_ref(), row_for_match.as_ref())
                            && let Ok(Some(proof)) = guard.match_after(&transcript, cur, r, &used)
                        {
                            return Ok(BarrierCheck::Confirmed(proof));
                        }
                        if guard.has_user_after(&transcript, cursor_for_scan.as_ref(), dispatched) {
                            Ok(BarrierCheck::Advanced)
                        } else {
                            Ok(BarrierCheck::Hold)
                        }
                    })
                    .await
                    .map_err(|_| failed("receipt_worker"))??
                };
                match check {
                    BarrierCheck::Confirmed(proof) => {
                        let accepted = queue.exec(
                            target.generation,
                            &format!("other-proof:{op_id}:{}", state.next_seq),
                            sample,
                            Action::ConfirmOccurrence { id: op_id.to_owned(), proof },
                        ).await.map_err(|_| failed("queue_io"))?;
                        if accepted == json!(true) {
                            confirmed.push(op_id.to_owned());
                        }
                    }
                    BarrierCheck::Advanced => {
                        let given = queue.exec(
                            target.generation,
                            &format!("other-give-up:{entry_id}:{}", state.next_seq),
                            sample,
                            Action::GiveUp { entry_id: entry_id.clone() },
                        ).await.map_err(|_| failed("queue_io"))?;
                        if given == json!(true) {
                            tracing::warn!(
                                key = %target.key,
                                session = %target.name,
                                code = "delivery_given_up",
                                entry = %entry_id,
                                "entrega incerta sem prova no prazo: desistida, sem reenviar; a fila segue"
                            );
                        }
                    }
                    BarrierCheck::Hold => {}
                }
            }
        }
    }
    // Entrega aceita sem prova, só sem a trava: o Kimi desiste fora de `working`; o Antigravity só parado e com a
    // caixa lida vazia, senão o texto ainda no prompt viraria "não chegou" e a pessoa o mandaria de novo.
    let unproved_allowed = || match target.provider {
        hangar_transcript::Provider::Kimi => public_state.as_deref() != Some("working"),
        hangar_transcript::Provider::Antigravity => composer_free(),
        _ => false,
    };
    if !blocked && state.unproved_due(sample.epoch_s, UNPROVED_GIVE_UP_AFTER) && unproved_allowed() {
        queue.exec(target.generation, &format!("other-unproved:{}", state.next_seq), sample,
            Action::GiveUpUnproved { now: sample.epoch_s, grace: UNPROVED_GIVE_UP_AFTER }).await.map_err(|_| failed("queue_io"))?;
    }
    publish_snapshot(target, queue, snapshot, None).await?;
    Ok(json!({"confirmed":confirmed.len()+legacy}))
}
#[cfg(test)]
mod deferred_actor_tests;

#[cfg(test)]
mod deferred_episode_tests;
