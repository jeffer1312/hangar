use super::*;
struct BusyIo;
impl OtherIo for BusyIo {
    fn prove<'a>(&'a self, _: &'a OtherTarget) -> BoxFuture<'a, Result<bool, RuntimeError>> {
        Box::pin(async { Ok(true) })
    }
    fn capture<'a>(&'a self) -> BoxFuture<'a, Result<OtherFrame, RuntimeError>> {
        Box::pin(async {
            Ok(OtherFrame::from_styled(
                "────────────────────────────────\nrascunho\n────────────────────────────────\n"
                    .into(),
            ))
        })
    }
    fn write<'a>(
        &'a self,
        _: &'a OtherTarget,
        _: &'a str,
        _: bool,
        _: Option<&'a OtherWriteGuard>,
    ) -> BoxFuture<'a, Result<(), RuntimeError>> {
        Box::pin(async { panic!("rascunho ocupado não autoriza escrita") })
    }
    fn kimi_permission(&self) -> BoxFuture<'_, Result<Option<String>, RuntimeError>> {
        Box::pin(async { Ok(None) })
    }
    fn release<'a>(&'a self) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}
#[tokio::test]
async fn other_deferred_actor_reports_thresholds_from_real_drains() {
    let root = tempfile::tempdir().unwrap();
    let diary = tempfile::tempdir().unwrap();
    let diag = crate::diag::DiagClient::new()
        .with_diary(Some(diary.path().to_owned()));
    let registry = Arc::new(
        super::super::gateway::RuntimeRegistry::new("test".into())
        .with_diagnostics(diag.clone()),
    );
    let mut target = tests::target();
    target.provider = hangar_transcript::Provider::Kimi;
    target.transcript = root.path().join("conversation.jsonl");
    std::fs::write(&target.transcript, b"").unwrap();
    target.state_path = root.path().join("state.json");
    target.lease_path = root.path().join("state.lock");
    target.projection_dir = root.path().join("queue");
    let store = super::super::queue::Store::open(
        &target.state_path,
        &target.projection_dir,
        super::super::queue::State::new(&target.key, 1, &target.name, vec![]),
    )
    .unwrap();
    let queue = QueueActor::start(
        store,
        super::super::queue::acquire_lease(&target.lease_path).unwrap(),
    );
    let mut options = OtherOptions::new(
        crate::terminal_control::TerminalPool::new(),
        crate::provider_models::inbox::Store::new(),
        Arc::new(crate::list::procs::SystemProcs::default()),
        Arc::new(crate::interactions::InteractionStore::default()),
    );
    options.registry = Some(Arc::downgrade(&registry));
    options.io_override = Some(Arc::new(BusyIo));
    options.tick = Duration::from_secs(3600);
    let handle = OtherHandle::spawn(target, queue, options, tokio::sync::watch::channel(None).0);
    let mut frames = handle.last_frame();
    tokio::time::timeout(Duration::from_secs(3), async {
        while frames.borrow().is_none() {
            frames.changed().await.unwrap();
        }
    })
    .await
    .unwrap();
    handle
        .queue(
            "append".into(),
            Action::Append {
                text: "continuar".into(),
                delivered: false,
                ts: None,
                pre_transcript: false,
                entry_id: Some("entry".into()),
            },
        )
        .await
        .unwrap();
    for _ in 0..10 {
        handle.drain().await.unwrap();
    }
    handle.stop().await.unwrap();
    diag.flush().await;
    let rows = crate::diag::test_support::rows(diary.path());
    let mut counts: Vec<_> = rows
        .iter()
        .filter(|row| row["codigo"] == "composer_busy")
        .map(|row| row["count"].as_u64().unwrap())
        .collect();
    // Cada linha do diário é gravada numa tarefa própria: a ordem no arquivo varia.
    counts.sort_unstable();
    assert_eq!(counts, vec![1, 6, 10]);
}
#[tokio::test]
async fn idle_kimi_only_writes_the_queue_when_an_entry_is_overdue() {
    let root = tempfile::tempdir().unwrap();
    let mut target = tests::target();
    target.provider = hangar_transcript::Provider::Kimi;
    target.transcript = root.path().join("conversation.jsonl");
    std::fs::write(&target.transcript, b"").unwrap();
    let store = super::super::queue::Store::open(
        &root.path().join("state.json"),
        &root.path().join("queue"),
        super::super::queue::State::new(&target.key, 1, &target.name, vec![]),
    )
    .unwrap();
    let queue = Arc::new(QueueActor::start(
        store,
        super::super::queue::acquire_lease(&root.path().join("state.lock")).unwrap(),
    ));
    let receipt = Arc::new(std::sync::Mutex::new(super::super::receipt::ReceiptIndex::new(
        target.provider.as_str(),
        &target.binding.conversation,
    )));
    let snapshot = tokio::sync::watch::channel(json!({})).0;
    let before = queue.snapshot().await.unwrap().next_seq;
    confirm(&target, &queue, &receipt, &snapshot, None).await.unwrap();
    assert_eq!(
        queue.snapshot().await.unwrap().next_seq,
        before,
        "Kimi parado sem entrada vencida regravou a fila"
    );
    queue
        .exec(
            1,
            "append",
            clock(),
            Action::Append {
                text: "perdida".into(),
                delivered: true,
                ts: Some(1.0),
                pre_transcript: false,
                entry_id: Some("lost".into()),
            },
        )
        .await
        .unwrap();
    confirm(&target, &queue, &receipt, &snapshot, None).await.unwrap();
    let state = queue.snapshot().await.unwrap();
    assert_eq!(state.rows[0]["desistiu"], true, "a vencida deixou de ser desistida");
}
#[tokio::test]
async fn confirm_republishes_the_snapshot_only_when_the_queue_changed() {
    let root = tempfile::tempdir().unwrap();
    let mut target = tests::target();
    target.transcript = root.path().join("conversation.jsonl");
    std::fs::write(&target.transcript, b"").unwrap();
    let store = super::super::queue::Store::open(
        &root.path().join("state.json"),
        &root.path().join("queue"),
        super::super::queue::State::new(&target.key, 1, &target.name, vec![]),
    )
    .unwrap();
    let queue = Arc::new(QueueActor::start(
        store,
        super::super::queue::acquire_lease(&root.path().join("state.lock")).unwrap(),
    ));
    let receipt = Arc::new(std::sync::Mutex::new(super::super::receipt::ReceiptIndex::new(
        target.provider.as_str(),
        &target.binding.conversation,
    )));
    let (snapshot, mut seen) = tokio::sync::watch::channel(snapshot_value(&target, &[], None));
    confirm(&target, &queue, &receipt, &snapshot, None).await.unwrap();
    assert!(!seen.has_changed().unwrap(), "fila igual republicou o retrato");
    queue
        .exec(
            1,
            "append",
            clock(),
            Action::Append {
                text: "continuar".into(),
                delivered: false,
                ts: None,
                pre_transcript: false,
                entry_id: Some("entry".into()),
            },
        )
        .await
        .unwrap();
    confirm(&target, &queue, &receipt, &snapshot, None).await.unwrap();
    assert!(seen.has_changed().unwrap());
    assert_eq!(seen.borrow_and_update()["queue"][0]["id"], "entry");
}

struct IdleNoWriteIo {
    writes: Arc<std::sync::atomic::AtomicUsize>,
}

impl OtherIo for IdleNoWriteIo {
    fn prove<'a>(&'a self, _: &'a OtherTarget) -> BoxFuture<'a, Result<bool, RuntimeError>> {
        Box::pin(async { Ok(true) })
    }
    fn capture<'a>(&'a self) -> BoxFuture<'a, Result<OtherFrame, RuntimeError>> {
        Box::pin(async {
            Ok(OtherFrame::from_styled(
                "────────────────────────────────\n❯ \n────────────────────────────────\n".into(),
            ))
        })
    }
    fn write<'a>(
        &'a self,
        _: &'a OtherTarget,
        _: &'a str,
        _: bool,
        _: Option<&'a OtherWriteGuard>,
    ) -> BoxFuture<'a, Result<(), RuntimeError>> {
        self.writes.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    }
    fn kimi_permission(&self) -> BoxFuture<'_, Result<Option<String>, RuntimeError>> {
        Box::pin(async { Ok(None) })
    }
    fn release<'a>(&'a self) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

#[tokio::test]
async fn other_terminal_respects_queue_held_for_drain_input_and_steer() {
    let root = tempfile::tempdir().unwrap();
    let registry = Arc::new(super::super::gateway::RuntimeRegistry::new("test".into()));
    let mut target = tests::target();
    target.provider = hangar_transcript::Provider::Kimi;
    target.transcript = root.path().join("conversation.jsonl");
    std::fs::write(&target.transcript, b"").unwrap();
    target.state_path = root.path().join("state.json");
    target.lease_path = root.path().join("state.lock");
    target.projection_dir = root.path().join("queue");
    let store = super::super::queue::Store::open(
        &target.state_path,
        &target.projection_dir,
        super::super::queue::State::new(&target.key, 1, &target.name, vec![]),
    )
    .unwrap();
    let queue = QueueActor::start(
        store,
        super::super::queue::acquire_lease(&target.lease_path).unwrap(),
    );
    let writes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut options = OtherOptions::new(
        crate::terminal_control::TerminalPool::new(),
        crate::provider_models::inbox::Store::new(),
        Arc::new(crate::list::procs::SystemProcs::default()),
        Arc::new(crate::interactions::InteractionStore::default()),
    );
    options.registry = Some(Arc::downgrade(&registry));
    options.io_override = Some(Arc::new(IdleNoWriteIo { writes: writes.clone() }));
    options.tick = Duration::from_secs(3600);
    let name = target.name.clone();
    registry.hold_limit_for_test(&name);

    let handle = OtherHandle::spawn(target, queue, options, tokio::sync::watch::channel(None).0);
    let mut frames = handle.last_frame();
    tokio::time::timeout(Duration::from_secs(3), async {
        while frames.borrow().is_none() {
            frames.changed().await.unwrap();
        }
    })
    .await
    .unwrap();

    // Input com queue_held ativo deve enfileirar e devolver Deferred("queue_held"), sem escrever no terminal.
    let reply = handle
        .control(
            "op-held-1".into(),
            "input".into(),
            json!({"text": "mensagem retida", "pre_transcript": false}),
        )
        .await
        .unwrap();
    assert_eq!(reply.disposition, Disposition::Deferred, "input com queue_held deve ser adiado");
    assert_eq!(reply.payload["code"], "queue_held");
    assert_eq!(writes.load(std::sync::atomic::Ordering::SeqCst), 0, "não pode escrever no terminal com queue_held");

    // Comando de barra não tem linha na fila: com a retenção, também não chega ao terminal de origem.
    let slash = handle
        .control("op-held-slash".into(), "input".into(), json!({"text": "/clear"}))
        .await
        .unwrap();
    assert_eq!(slash.disposition, Disposition::Deferred, "comando de barra com queue_held deve ser adiado");
    assert_eq!(slash.payload["code"], "queue_held");
    assert_eq!(writes.load(std::sync::atomic::Ordering::SeqCst), 0, "comando de barra não pode escrever com queue_held");

    // Drain explícito também não pode drenar enquanto queue_held estiver ativo.
    let _ = handle.drain().await;
    assert_eq!(writes.load(std::sync::atomic::Ordering::SeqCst), 0, "drain não pode drenar com queue_held");

    // Steer* deve ser recusado enquanto queue_held estiver ativo.
    for kind in ["steer_queue", "steer_entry", "steer_first"] {
        let steer = handle
            .control(format!("op-{kind}"), kind.into(), json!({}))
            .await
            .unwrap();
        assert_eq!(steer.disposition, Disposition::Rejected, "{kind} deve ser recusado com queue_held");
        assert_eq!(steer.payload["code"], "session_transfer_busy");
    }

    drop(handle);
}

struct AgyQuestionIo;
impl OtherIo for AgyQuestionIo {
    fn prove<'a>(&'a self, _: &'a OtherTarget) -> BoxFuture<'a, Result<bool, RuntimeError>> {
        Box::pin(async { Ok(true) })
    }
    fn capture<'a>(&'a self) -> BoxFuture<'a, Result<OtherFrame, RuntimeError>> {
        Box::pin(async {
            Ok(OtherFrame::from_styled(
                "Question\n────────────────────────────────\nQual erro específico está aparecendo?\n> 1. Erro de rede\n  2. Outro\n↑/↓ Navigate · Enter Select\n"
                    .into(),
            ))
        })
    }
    fn write<'a>(
        &'a self,
        _: &'a OtherTarget,
        _: &'a str,
        _: bool,
        _: Option<&'a OtherWriteGuard>,
    ) -> BoxFuture<'a, Result<(), RuntimeError>> {
        Box::pin(async { panic!("pergunta aberta no agy não autoriza escrita") })
    }
    fn kimi_permission(&self) -> BoxFuture<'_, Result<Option<String>, RuntimeError>> {
        Box::pin(async { Ok(None) })
    }
    fn release<'a>(&'a self) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

#[tokio::test]
async fn agy_open_question_defers_without_claiming_or_churning_queue() {
    let root = tempfile::tempdir().unwrap();
    let diary = tempfile::tempdir().unwrap();
    let diag = crate::diag::DiagClient::new().with_diary(Some(diary.path().to_owned()));
    let registry = Arc::new(
        super::super::gateway::RuntimeRegistry::new("test".into())
            .with_diagnostics(diag.clone()),
    );
    let mut target = tests::target();
    target.provider = hangar_transcript::Provider::Antigravity;
    target.transcript = root.path().join("conversation.jsonl");
    std::fs::write(&target.transcript, b"").unwrap();
    target.state_path = root.path().join("state.json");
    target.lease_path = root.path().join("state.lock");
    target.projection_dir = root.path().join("queue");
    let store = super::super::queue::Store::open(
        &target.state_path,
        &target.projection_dir,
        super::super::queue::State::new(&target.key, 1, &target.name, vec![]),
    )
    .unwrap();
    let queue = QueueActor::start(
        store,
        super::super::queue::acquire_lease(&target.lease_path).unwrap(),
    );
    let mut options = OtherOptions::new(
        crate::terminal_control::TerminalPool::new(),
        crate::provider_models::inbox::Store::new(),
        Arc::new(crate::list::procs::SystemProcs::default()),
        Arc::new(crate::interactions::InteractionStore::default()),
    );
    options.registry = Some(Arc::downgrade(&registry));
    options.io_override = Some(Arc::new(AgyQuestionIo));
    options.tick = Duration::from_secs(3600);
    let state_path = target.state_path.clone();
    let handle = OtherHandle::spawn(target, queue, options, tokio::sync::watch::channel(None).0);
    let mut frames = handle.last_frame();
    tokio::time::timeout(Duration::from_secs(3), async {
        while frames.borrow().is_none() {
            frames.changed().await.unwrap();
        }
    })
    .await
    .unwrap();

    handle
        .queue(
            "append".into(),
            Action::Append {
                text: "esperar resposta".into(),
                delivered: false,
                ts: None,
                pre_transcript: false,
                entry_id: Some("entry".into()),
            },
        )
        .await
        .unwrap();
    let before_disk: Value =
        serde_json::to_value(crate::runtime::queue::load_state(&state_path).unwrap().unwrap()).unwrap();
    let mut snapshot_rx = handle.snapshot.clone();
    let _ = snapshot_rx.borrow_and_update();

    for _ in 0..6 {
        handle.drain().await.unwrap();
    }

    assert!(
        !snapshot_rx.has_changed().unwrap(),
        "drain com pergunta aberta no agy não pode republicar nem alternar a fila"
    );
    let after_disk: Value =
        serde_json::to_value(crate::runtime::queue::load_state(&state_path).unwrap().unwrap()).unwrap();
    assert_eq!(
        after_disk["next_seq"], before_disk["next_seq"],
        "pergunta aberta no agy não pode reivindicar nem regravar a fila"
    );
    assert_eq!(
        after_disk["operations"],
        before_disk["operations"],
        "pergunta aberta no agy não pode abrir operação de envio"
    );
    let snap = handle.snapshot().await.unwrap();
    assert_eq!(snap["queue"][0]["id"], "entry");
    assert_eq!(snap["queue"][0]["delivered"], false);

    handle.stop().await.unwrap();
    diag.flush().await;
    let rows = crate::diag::test_support::rows(diary.path());
    let counts: Vec<_> = rows
        .iter()
        .filter(|row| row["codigo"] == "input_unavailable")
        .map(|row| row["count"].as_u64().unwrap())
        .collect();
    assert_eq!(counts, vec![1, 6]);
}

const AGY_FEEDBACK_PANE: &str = concat!(
    "● Resposta concluída.\n",
    "────────────────────────────────────────────────────────────\n",
    "How's the CLI experience so far? Help us improve:\n",
    "> 1. Good\n",
    "  2. Fine\n",
    "  3. Bad\n",
    "  ↑/↓ navigate · 1-3 select · enter confirm · esc dismiss\n",
);
const AGY_INLINE_FEEDBACK_PANE: &str = concat!(
    "  Encerrando o turno para aguardar os avisos.\n",
    "\n",
    "How's the CLI experience so far? Help us improve:\n",
    "[1] Good  [2] Fine  [3] Bad  [0] Skip\n",
    "\n",
    "? for shortcuts\n",
);
const AGY_IDLE_PANE: &str = concat!(
    "────────────────────────────────────────────────────────────\n",
    "> \n",
    "────────────────────────────────────────────────────────────\n",
    "? for shortcuts                          auto · Gemini 4 Neon · high\n",
);

struct AgyFeedbackIo {
    dismiss_on_escape: bool,
    state: std::sync::Mutex<String>,
    keys: std::sync::Mutex<Vec<String>>,
}
impl AgyFeedbackIo {
    fn new(dismiss_on_escape: bool) -> Self {
        Self::with_pane(AGY_FEEDBACK_PANE, dismiss_on_escape)
    }
    fn with_pane(pane: &str, dismiss_on_escape: bool) -> Self {
        Self {
            dismiss_on_escape,
            state: std::sync::Mutex::new(pane.into()),
            keys: std::sync::Mutex::new(Vec::new()),
        }
    }
    fn keys(&self) -> Vec<String> {
        self.keys.lock().unwrap().clone()
    }
}
impl OtherIo for AgyFeedbackIo {
    fn prove<'a>(&'a self, _: &'a OtherTarget) -> BoxFuture<'a, Result<bool, RuntimeError>> {
        Box::pin(async { Ok(true) })
    }
    fn capture<'a>(&'a self) -> BoxFuture<'a, Result<OtherFrame, RuntimeError>> {
        let text = self.state.lock().unwrap().clone();
        Box::pin(async move { Ok(OtherFrame::from_styled(text)) })
    }
    fn write<'a>(
        &'a self,
        _: &'a OtherTarget,
        value: &'a str,
        literal: bool,
        _: Option<&'a OtherWriteGuard>,
    ) -> BoxFuture<'a, Result<(), RuntimeError>> {
        self.keys.lock().unwrap().push(value.to_owned());
        let mut pane = self.state.lock().unwrap();
        if !literal && value == "Escape" && self.dismiss_on_escape {
            *pane = AGY_IDLE_PANE.into();
        } else if literal && pane.contains("\n> \n") {
            *pane = AGY_IDLE_PANE.replace("\n> \n", &format!("\n> {value}\n"));
        } else if !literal && value == "Enter" && !pane.contains("esc dismiss") {
            *pane = AGY_IDLE_PANE.into();
        }
        Box::pin(async { Ok(()) })
    }
    fn kimi_permission(&self) -> BoxFuture<'_, Result<Option<String>, RuntimeError>> {
        Box::pin(async { Ok(None) })
    }
    fn release<'a>(&'a self) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

#[tokio::test]
async fn agy_feedback_survey_is_auto_dismissed_and_unblocks_sending() {
    let root = tempfile::tempdir().unwrap();
    let mut target = tests::target();
    target.provider = hangar_transcript::Provider::Antigravity;
    target.transcript = root.path().join("transcript_full.jsonl");
    std::fs::write(&target.transcript, b"").unwrap();
    target.state_path = root.path().join("state.json");
    target.lease_path = root.path().join("state.lock");
    target.projection_dir = root.path().join("queue");
    let store = super::super::queue::Store::open(
        &target.state_path,
        &target.projection_dir,
        super::super::queue::State::new(&target.key, 1, &target.name, vec![]),
    )
    .unwrap();
    let queue = QueueActor::start(
        store,
        super::super::queue::acquire_lease(&target.lease_path).unwrap(),
    );
    let io = Arc::new(AgyFeedbackIo::new(true));
    let mut options = OtherOptions::new(
        crate::terminal_control::TerminalPool::new(),
        crate::provider_models::inbox::Store::new(),
        Arc::new(crate::list::procs::SystemProcs::default()),
        Arc::new(crate::interactions::InteractionStore::default()),
    );
    options.io_override = Some(io.clone());
    options.tick = Duration::from_secs(3600);
    let handle = OtherHandle::spawn(target, queue, options, tokio::sync::watch::channel(None).0);
    let mut frames = handle.last_frame();
    tokio::time::timeout(Duration::from_secs(10), async {
        while frames.borrow().is_none() {
            frames.changed().await.unwrap();
        }
    })
    .await
    .unwrap();

    let snap = handle.snapshot().await.unwrap();
    assert_eq!(snap["view"]["public_state"]["state"], "idle");
    assert_eq!(io.keys(), vec!["Escape"]);

    let reply = handle
        .control("op-msg".into(), "input".into(), json!({"text": "continuar"}))
        .await
        .unwrap();
    assert_eq!(reply.disposition, Disposition::Accepted, "{reply:?}");
    assert_eq!(io.keys(), vec!["Escape", "continuar", "Enter"]);
    handle.stop().await.unwrap();
}

#[tokio::test]
async fn agy_feedback_survey_falls_back_to_menu_after_exhausting_dismiss_attempts() {
    let root = tempfile::tempdir().unwrap();
    let mut target = tests::target();
    target.provider = hangar_transcript::Provider::Antigravity;
    target.transcript = root.path().join("transcript_full.jsonl");
    std::fs::write(&target.transcript, b"").unwrap();
    target.state_path = root.path().join("state.json");
    target.lease_path = root.path().join("state.lock");
    target.projection_dir = root.path().join("queue");
    let store = super::super::queue::Store::open(
        &target.state_path,
        &target.projection_dir,
        super::super::queue::State::new(&target.key, 1, &target.name, vec![]),
    )
    .unwrap();
    let queue = QueueActor::start(
        store,
        super::super::queue::acquire_lease(&target.lease_path).unwrap(),
    );
    let io = Arc::new(AgyFeedbackIo::new(false));
    let mut options = OtherOptions::new(
        crate::terminal_control::TerminalPool::new(),
        crate::provider_models::inbox::Store::new(),
        Arc::new(crate::list::procs::SystemProcs::default()),
        Arc::new(crate::interactions::InteractionStore::default()),
    );
    options.io_override = Some(io.clone());
    options.tick = Duration::from_secs(3600);
    let handle = OtherHandle::spawn(target, queue, options, tokio::sync::watch::channel(None).0);
    let mut frames = handle.last_frame();
    tokio::time::timeout(Duration::from_secs(10), async {
        while frames.borrow().is_none() {
            frames.changed().await.unwrap();
        }
    })
    .await
    .unwrap();

    // 1ª tentativa no tick falhou: expõe o menu de fallback em awaiting_input.
    let snap = handle.snapshot().await.unwrap();
    assert_eq!(snap["view"]["public_state"]["state"], "awaiting_input");
    assert_eq!(snap["view"]["public_state"]["options"], json!(["Good", "Fine", "Bad"]));
    assert_eq!(io.keys(), vec!["Escape"]);

    // 2ª tentativa ao tentar enviar também falha e atinge o limite de 2 tentativas.
    let r1 = handle
        .control("op-1".into(), "input".into(), json!({"text": "primeiro"}))
        .await
        .unwrap();
    assert_eq!(r1.disposition, Disposition::Deferred);
    assert_eq!(io.keys(), vec!["Escape", "Escape"]);

    // 3º envio não repete mais Escape: para de insistir e preserva o fallback.
    let r2 = handle
        .control("op-2".into(), "input".into(), json!({"text": "segundo"}))
        .await
        .unwrap();
    assert_eq!(r2.disposition, Disposition::Deferred);
    assert_eq!(io.keys(), vec!["Escape", "Escape"]);
    handle.stop().await.unwrap();
}

#[tokio::test]
async fn agy_feedback_survey_does_not_send_escape_while_queue_held() {
    let root = tempfile::tempdir().unwrap();
    let registry = Arc::new(super::super::gateway::RuntimeRegistry::new("test".into()));
    let mut target = tests::target();
    target.provider = hangar_transcript::Provider::Antigravity;
    target.transcript = root.path().join("transcript_full.jsonl");
    std::fs::write(&target.transcript, b"").unwrap();
    target.state_path = root.path().join("state.json");
    target.lease_path = root.path().join("state.lock");
    target.projection_dir = root.path().join("queue");
    let store = super::super::queue::Store::open(
        &target.state_path,
        &target.projection_dir,
        super::super::queue::State::new(&target.key, 1, &target.name, vec![]),
    )
    .unwrap();
    let queue = QueueActor::start(
        store,
        super::super::queue::acquire_lease(&target.lease_path).unwrap(),
    );
    let io = Arc::new(AgyFeedbackIo::new(true));
    let mut options = OtherOptions::new(
        crate::terminal_control::TerminalPool::new(),
        crate::provider_models::inbox::Store::new(),
        Arc::new(crate::list::procs::SystemProcs::default()),
        Arc::new(crate::interactions::InteractionStore::default()),
    );
    options.registry = Some(Arc::downgrade(&registry));
    options.io_override = Some(io.clone());
    options.tick = Duration::from_secs(3600);
    registry.hold_limit_for_test(&target.name);

    let handle = OtherHandle::spawn(target, queue, options, tokio::sync::watch::channel(None).0);
    let mut frames = handle.last_frame();
    tokio::time::timeout(Duration::from_secs(10), async {
        while frames.borrow().is_none() {
            frames.changed().await.unwrap();
        }
    })
    .await
    .unwrap();

    let reply = handle
        .control("op-held".into(), "input".into(), json!({"text": "retida"}))
        .await
        .unwrap();
    assert_eq!(reply.disposition, Disposition::Deferred);
    assert_eq!(reply.payload["code"], "queue_held");
    assert!(io.keys().is_empty(), "queue_held não pode enviar Escape nem digitar");
    handle.stop().await.unwrap();
}

#[tokio::test]
async fn agy_inline_feedback_survey_is_auto_dismissed_and_unblocks_sending() {
    let root = tempfile::tempdir().unwrap();
    let mut target = tests::target();
    target.provider = hangar_transcript::Provider::Antigravity;
    target.transcript = root.path().join("transcript_full.jsonl");
    std::fs::write(&target.transcript, b"").unwrap();
    target.state_path = root.path().join("state.json");
    target.lease_path = root.path().join("state.lock");
    target.projection_dir = root.path().join("queue");
    let store = super::super::queue::Store::open(
        &target.state_path,
        &target.projection_dir,
        super::super::queue::State::new(&target.key, 1, &target.name, vec![]),
    )
    .unwrap();
    let queue = QueueActor::start(
        store,
        super::super::queue::acquire_lease(&target.lease_path).unwrap(),
    );
    let io = Arc::new(AgyFeedbackIo::with_pane(AGY_INLINE_FEEDBACK_PANE, true));
    let mut options = OtherOptions::new(
        crate::terminal_control::TerminalPool::new(),
        crate::provider_models::inbox::Store::new(),
        Arc::new(crate::list::procs::SystemProcs::default()),
        Arc::new(crate::interactions::InteractionStore::default()),
    );
    options.io_override = Some(io.clone());
    options.tick = Duration::from_secs(3600);
    let handle = OtherHandle::spawn(target, queue, options, tokio::sync::watch::channel(None).0);
    let mut frames = handle.last_frame();
    tokio::time::timeout(Duration::from_secs(10), async {
        while frames.borrow().is_none() {
            frames.changed().await.unwrap();
        }
    })
    .await
    .unwrap();

    let snap = handle.snapshot().await.unwrap();
    assert_eq!(snap["view"]["public_state"]["state"], "idle");
    assert_eq!(io.keys(), vec!["Escape"]);

    let reply = handle
        .control("op-inline-msg".into(), "input".into(), json!({"text": "recado"}))
        .await
        .unwrap();
    assert_eq!(reply.disposition, Disposition::Accepted, "{reply:?}");
    assert_eq!(io.keys(), vec!["Escape", "recado", "Enter"]);
    handle.stop().await.unwrap();
}

#[tokio::test]
async fn agy_inline_feedback_survey_blocks_typing_when_dismiss_fails() {
    let root = tempfile::tempdir().unwrap();
    let mut target = tests::target();
    target.provider = hangar_transcript::Provider::Antigravity;
    target.transcript = root.path().join("transcript_full.jsonl");
    std::fs::write(&target.transcript, b"").unwrap();
    target.state_path = root.path().join("state.json");
    target.lease_path = root.path().join("state.lock");
    target.projection_dir = root.path().join("queue");
    let store = super::super::queue::Store::open(
        &target.state_path,
        &target.projection_dir,
        super::super::queue::State::new(&target.key, 1, &target.name, vec![]),
    )
    .unwrap();
    let queue = QueueActor::start(
        store,
        super::super::queue::acquire_lease(&target.lease_path).unwrap(),
    );
    // Mesmo com régua no histórico acima, a pesquisa inline bloqueia digitação se Escape falhar.
    let pane_with_rule_above = format!(
        "────────────────────────────────────────────────────────────\n{AGY_INLINE_FEEDBACK_PANE}"
    );
    let io = Arc::new(AgyFeedbackIo::with_pane(&pane_with_rule_above, false));
    let mut options = OtherOptions::new(
        crate::terminal_control::TerminalPool::new(),
        crate::provider_models::inbox::Store::new(),
        Arc::new(crate::list::procs::SystemProcs::default()),
        Arc::new(crate::interactions::InteractionStore::default()),
    );
    options.io_override = Some(io.clone());
    options.tick = Duration::from_secs(3600);
    let handle = OtherHandle::spawn(target, queue, options, tokio::sync::watch::channel(None).0);
    let mut frames = handle.last_frame();
    tokio::time::timeout(Duration::from_secs(10), async {
        while frames.borrow().is_none() {
            frames.changed().await.unwrap();
        }
    })
    .await
    .unwrap();

    let snap = handle.snapshot().await.unwrap();
    assert_eq!(snap["view"]["public_state"]["state"], "awaiting_input");
    assert_eq!(
        snap["view"]["public_state"]["options"],
        json!(["Good", "Fine", "Bad", "Skip"])
    );
    assert_eq!(io.keys(), vec!["Escape"]);

    let reply = handle
        .control("op-inline-blocked".into(), "input".into(), json!({"text": "1 recado"}))
        .await
        .unwrap();
    assert_eq!(reply.disposition, Disposition::Deferred);
    assert_eq!(io.keys(), vec!["Escape", "Escape"]);
    handle.stop().await.unwrap();
}
