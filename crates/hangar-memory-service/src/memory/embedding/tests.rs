use super::super::tests::{headless, post, state, state_with};
use super::*;
use crate::host::testing::{TestHost, TestVault};
use axum::http::StatusCode;
use hangar_memory::semantic::DIMENSIONS;
use hangar_memory::{access, store::Draft};

fn sample(inputs: &[&str]) -> Result<Vec<Vec<f32>>, Failure> {
    assert!(
        !inputs
            .iter()
            .any(|text| text.contains("evidência reservada"))
    );
    Ok(inputs
        .iter()
        .map(|s| {
            let mut values = vec![0.0; DIMENSIONS];
            values[usize::from(s.contains("outra"))] = 1.0;
            values
        })
        .collect())
}

fn setup(home: &std::path::Path) -> MemoryState {
    setup_with(home, TestVault::holding("sk-or-TEST-not-a-key"))
}

fn setup_with(home: &std::path::Path, vault: TestVault) -> MemoryState {
    headless(home, "alpha");
    let mut st = state_with(home, TestHost { vault, ..TestHost::new(home) });
    transport(&mut st, sample);
    st
}

/// Troca a rede por uma resposta pronta.
fn transport(st: &mut MemoryState, answer: fn(&[&str]) -> Result<Vec<Vec<f32>>, Failure>) {
    Arc::get_mut(&mut st.embeddings).unwrap().transport = Some(answer);
}

fn create(st: &MemoryState, title: &str) -> String {
    let dir = &st.hangar_dir;
    let config = settings::read(dir).unwrap();
    access::in_project(
        dir,
        config.generation,
        &st.env.home.join("alpha"),
        |store| {
            let note = store.save(Draft {
                title: title.into(),
                body: "Uma nota de projeto".into(),
                evidence: Some("evidência reservada".into()),
                ..Default::default()
            })?;
            Ok(note.id)
        },
    )
    .unwrap()
}

async fn preview(api: &axum::Router) -> Value {
    let list = post(api, json!({"action":"search"}), None, StatusCode::OK).await;
    post(
        api,
        json!({"action":"semantic_status","scope_id":list["scope_id"]}),
        None,
        StatusCode::OK,
    )
    .await
}

async fn choose(api: &axum::Router, change: Value) -> Value {
    super::super::tests::config_request(api, Some(change), StatusCode::OK).await
}

async fn switch(st: &Arc<MemoryState>, active: bool) -> (String, Value) {
    let api = super::super::router(st.clone());
    choose(&api, json!({"enabled":true,"semantic":active})).await;
    let status = preview(&api).await;
    assert_eq!(status["semantic"]["enabled"], active);
    (status["scope_id"].as_str().unwrap().to_owned(), status)
}

#[tokio::test]
async fn memory_embedding_choice_reaches_every_project_and_stops_on_disable() {
    let dir = tempfile::tempdir().unwrap();
    let st = Arc::new(setup(dir.path()));
    let api = super::super::router(st.clone());
    create(&st, "alteração");
    let (id, enabled) = switch(&st, true).await;
    assert_eq!(enabled["semantic"]["state"], "indexing");
    let grant = permission(&st, &id).unwrap();
    let settings = settings::read(&st.hangar_dir).unwrap();
    // A escolha vale para todos os projetos desta máquina.
    headless(dir.path(), "beta");
    let other = post(&api, json!({"action":"search"}), None, StatusCode::OK).await;
    assert_eq!(other["semantic"]["enabled"], true);
    headless(dir.path(), "alpha");
    switch(&st, false).await;
    headless(dir.path(), "beta");
    let other = post(&api, json!({"action":"search"}), None, StatusCode::OK).await;
    assert_eq!(other["semantic"]["enabled"], false);
    headless(dir.path(), "alpha");
    assert!(matches!(
        advance(&st, settings.generation, &id, &grant).await,
        Err(Error::Disabled)
    ));
    assert!(!serde_json::to_string(&enabled).unwrap().contains("sk-or-"));
}

#[tokio::test]
async fn memory_embedding_search_uses_only_the_complete_index_and_stops_on_pause() {
    let dir = tempfile::tempdir().unwrap();
    let st = Arc::new(setup(dir.path()));
    let api = super::super::router(st.clone());
    let wanted = create(&st, "entrega");
    create(&st, "outra");
    let (id, _) = switch(&st, true).await;
    let grant = permission(&st, &id).unwrap();
    let generation = settings::read(&st.hangar_dir).unwrap().generation;
    let search = json!({"action":"search","scope_id":id,"query":"qual prazo?", "query_consent":active_consent(&id,&grant)});
    let before = post(&api, search.clone(), None, StatusCode::OK).await;
    assert_eq!(before["search_mode"], "text");
    assert!(before["notes"].as_array().unwrap().is_empty());
    assert!(advance(&st, generation, &id, &grant).await.unwrap());
    assert!(!advance(&st, generation, &id, &grant).await.unwrap());
    let legacy = json!({"action":"search","scope_id":id,"query":"qual prazo?"});
    assert_eq!(
        post(&api, legacy, None, StatusCode::OK).await["search_mode"],
        "text"
    );
    let mut stale = search.clone();
    stale["query_consent"] = json!("old");
    assert_eq!(
        post(&api, stale, None, StatusCode::OK).await["search_mode"],
        "text"
    );
    let after = post(&api, search.clone(), None, StatusCode::OK).await;
    assert_eq!(after["search_mode"], "hybrid");
    assert_eq!(after["notes"][0]["id"], wanted);
    let direct = post(
        &api,
        json!({"action":"search","query":wanted,"scope_id":id,"query_consent":active_consent(&id,&grant)}),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(direct["search_mode"], "identifier");
    let paused = post(
        &api,
        json!({"action":"pause","scope_id":id,"paused":true}),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(paused["semantic"]["state"], "paused");
    let result = post(&api, search, None, StatusCode::OK).await;
    assert_eq!(result["search_mode"], "text");
    assert!(matches!(
        advance(&st, generation, &id, &grant).await,
        Err(Error::Disabled)
    ));
}

#[tokio::test]
async fn memory_embedding_preserves_fts_after_quota_and_revocation() {
    let dir = tempfile::tempdir().unwrap();
    let mut st = setup(dir.path());
    transport(&mut st, |_| Err(Failure::Quota));
    let st = Arc::new(st);
    let wanted = create(&st, "fila");
    let (id, _) = switch(&st, true).await;
    let grant = permission(&st, &id).unwrap();
    let generation = settings::read(&st.hangar_dir).unwrap().generation;
    assert!(advance(&st, generation, &id, &grant).await.is_err());
    let api = super::super::router(st.clone());
    let result = post(
        &api,
        json!({"action":"search","scope_id":id,"query":"fila"}),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(result["search_mode"], "text");
    assert_eq!(result["semantic"]["state"], "quota");
    assert_eq!(result["notes"][0]["id"], wanted);
    settings::set(&st.hangar_dir, false).unwrap();
    assert!(matches!(
        with_project(&st, generation, &id, &grant, semantic::plan),
        Err(Error::Disabled)
    ));
}

#[tokio::test]
async fn memory_embedding_never_uses_a_general_key_or_an_ask_entry() {
    let temp = tempfile::tempdir().unwrap();
    let vault = TestVault::holding("sk-or-TEST-not-a-key");
    let mut state = setup_with(temp.path(), vault.clone());
    assert!(available(&state).await);
    state
        .env
        .base
        .insert("OPENROUTER_API_KEY".into(), "sk-or-TEST-other-key".into());
    vault.put(None).await;
    assert!(!available(&state).await);
}

/// Faz de conta que a espera da marca já passou.
fn expire(st: &MemoryState, grant: &SemanticGrant) {
    let path = marker_path(st, grant);
    let marker = Marker {
        retry_at: 0,
        ..Marker::read(&path).unwrap()
    };
    marker.write(&path).unwrap();
}

#[test]
fn memory_embedding_marker_waits_longer_after_each_failure_and_reads_the_old_one() {
    let now = 1_000_000;
    let mut marker = Marker::default();
    for minutes in [5, 15, 60, 360, 360] {
        marker = marker.sending(now);
        assert_eq!(marker.retry_at, now + minutes * 60);
        assert!(marker.waiting(now) && !marker.waiting(marker.retry_at));
    }
    assert_eq!((marker.attempts, marker.limit), (5, None));
    // O relógio voltou um dia: a espera não vira outra suspensão sem fim.
    assert!(!marker.waiting(now - 24 * 3600));

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("marca");
    assert_eq!(Marker::read(&path), None);
    std::fs::write(&path, []).unwrap();
    let old = Marker::read(&path).unwrap();
    assert_eq!((old.attempts, old.waiting(now)), (1, false));
    marker.write(&path).unwrap();
    assert_eq!(Marker::read(&path), Some(marker));
    // Marca de antes de a recusa guardar o texto.
    std::fs::write(&path, r#"{"attempts":4,"refused":2,"retry_at":7,"limit":1}"#).unwrap();
    let old = Marker::read(&path).unwrap();
    assert_eq!((old.attempts, old.refused, old.retry_at, old.limit), (4, 2, 7, Some(1)));
    assert_eq!(old.refused_text, None);
}

#[tokio::test]
async fn memory_embedding_refused_batch_retries_by_itself_and_blames_no_note_in_an_outage() {
    let temp = tempfile::tempdir().unwrap();
    let mut state = setup(temp.path());
    transport(&mut state, |_| Err(Failure::Rejected(200)));
    let state = Arc::new(state);
    create(&state, "validar retorno");
    let (id, _) = switch(&state, true).await;
    let grant = permission(&state, &id).unwrap();
    let generation = settings::read(&state.hangar_dir).unwrap().generation;
    let api = super::super::router(state.clone());
    for shown in ["indexing", "indexing", "suspended", "suspended"] {
        assert!(matches!(
            advance(&state, generation, &id, &grant).await,
            Err(Error::Unavailable)
        ));
        assert!(matches!(
            advance(&state, generation, &id, &grant).await,
            Err(Error::Disabled)
        ));
        let status = preview(&api).await;
        assert_eq!(status["semantic"]["state"], shown);
        let at = status["semantic"]["retry_at"].as_str().unwrap();
        assert!(at.ends_with('Z') && DateTime::parse_from_rfc3339(at).is_ok());
        assert!(waiting(&state, &grant));
        expire(&state, &grant);
    }
    let restarted = Arc::new(setup(temp.path()));
    // A contagem atravessa o reinício.
    assert_eq!(failing(&restarted, &grant).unwrap().failures, 4);
    let generation = settings::read(&restarted.hangar_dir).unwrap().generation;
    assert!(advance(&restarted, generation, &id, &grant).await.unwrap());
    assert!(!marker_path(&restarted, &grant).exists());
    assert!(!advance(&restarted, generation, &id, &grant).await.unwrap());
    let status = preview(&super::super::router(restarted.clone())).await;
    assert_eq!(status["semantic"]["state"], "ready");
    // Nenhuma nota ficou de fora: a sondagem também foi recusada.
    assert_eq!(status["semantic"]["total"], 1);
    assert!(status["semantic"].get("retry_at").is_none());
}

#[tokio::test]
async fn memory_embedding_recovers_a_project_suspended_by_the_previous_version() {
    let temp = tempfile::tempdir().unwrap();
    let st = Arc::new(setup(temp.path()));
    create(&st, "Decisão");
    let (id, _) = switch(&st, true).await;
    let grant = permission(&st, &id).unwrap();
    let generation = settings::read(&st.hangar_dir).unwrap().generation;
    std::fs::write(marker_path(&st, &grant), []).unwrap();
    let status = preview(&super::super::router(st.clone())).await;
    assert_eq!(status["semantic"]["state"], "indexing");
    assert!(advance(&st, generation, &id, &grant).await.unwrap());
    assert!(!marker_path(&st, &grant).exists());
}

#[tokio::test]
async fn memory_embedding_isolates_the_refused_note_and_indexes_the_rest() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = setup(temp.path());
    transport(&mut app, |inputs| {
        if inputs.iter().any(|text| text.contains("intragável")) {
            Err(Failure::Rejected(400))
        } else {
            sample(inputs)
        }
    });
    let st = Arc::new(app);
    let bad = create(&st, "nota intragável");
    for title in ["entrega", "outra", "fila", "cache"] {
        create(&st, title);
    }
    let (id, _) = switch(&st, true).await;
    let grant = permission(&st, &id).unwrap();
    let generation = settings::read(&st.hangar_dir).unwrap().generation;
    let mut done = false;
    for _ in 0..20 {
        match advance(&st, generation, &id, &grant).await {
            Ok(true) => {}
            Ok(false) => {
                done = true;
                break;
            }
            Err(Error::Unavailable) => expire(&st, &grant),
            Err(error) => panic!("{error:?}"),
        }
    }
    assert!(done, "a nota recusada travou o projeto");
    assert!(!marker_path(&st, &grant).exists());
    let status = preview(&super::super::router(st.clone())).await;
    assert_eq!(status["semantic"]["state"], "ready");
    assert_eq!((&status["semantic"]["indexed"], &status["semantic"]["total"]), (&json!(4), &json!(4)));

    // Editada, a nota volta a ser enviada.
    with_project(&st, generation, &id, &grant, |store| {
        store.save(Draft {
            id: Some(bad.clone()),
            expected_revision: 1,
            title: "nota corrigida".into(),
            body: "Uma nota de projeto".into(),
            ..Default::default()
        })
    })
    .unwrap();
    assert!(advance(&st, generation, &id, &grant).await.unwrap());
    let plan = with_project(&st, generation, &id, &grant, semantic::plan).unwrap();
    assert!(plan.ready);
    assert_eq!(plan.total, 5);
}

#[tokio::test]
async fn memory_embedding_refusals_of_bigger_batches_do_not_count_against_a_lone_note() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static REFUSALS: AtomicUsize = AtomicUsize::new(3);

    let temp = tempfile::tempdir().unwrap();
    let mut app = setup(temp.path());
    // Os lotes de 4, 2 e 1 são recusados numa pane curta; a sondagem já seria aceita.
    transport(&mut app, |inputs| {
        let refused = REFUSALS
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |left| left.checked_sub(1))
            .is_ok();
        if refused { Err(Failure::Rejected(400)) } else { sample(inputs) }
    });
    let st = Arc::new(app);
    for title in ["entrega", "outra", "fila", "cache"] {
        create(&st, title);
    }
    let (id, _) = switch(&st, true).await;
    let grant = permission(&st, &id).unwrap();
    let generation = settings::read(&st.hangar_dir).unwrap().generation;
    for refused in [0, 0, 1] {
        assert!(matches!(
            advance(&st, generation, &id, &grant).await,
            Err(Error::Unavailable)
        ));
        assert_eq!(Marker::read(&marker_path(&st, &grant)).unwrap().refused, refused);
        expire(&st, &grant);
    }
    let mut done = false;
    for _ in 0..10 {
        if !advance(&st, generation, &id, &grant).await.unwrap() {
            done = true;
            break;
        }
    }
    assert!(done, "a indexação não terminou");
    let plan = with_project(&st, generation, &id, &grant, semantic::plan).unwrap();
    assert!(plan.ready);
    assert_eq!(plan.total, 4, "uma nota boa ficou de fora");
}

#[tokio::test]
async fn memory_embedding_refusals_restart_when_another_text_is_alone_in_the_batch() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = setup(temp.path());
    transport(&mut app, |inputs| {
        if inputs == [PROBE] { sample(inputs) } else { Err(Failure::Rejected(400)) }
    });
    let st = Arc::new(app);
    let note = create(&st, "primeira");
    let (id, _) = switch(&st, true).await;
    let grant = permission(&st, &id).unwrap();
    let generation = settings::read(&st.hangar_dir).unwrap().generation;
    for (refused, edited) in [(1, false), (2, true), (1, false), (2, false)] {
        assert!(matches!(
            advance(&st, generation, &id, &grant).await,
            Err(Error::Unavailable)
        ));
        assert_eq!(Marker::read(&marker_path(&st, &grant)).unwrap().refused, refused);
        expire(&st, &grant);
        if edited {
            with_project(&st, generation, &id, &grant, |store| {
                store.save(Draft {
                    id: Some(note.clone()),
                    expected_revision: 1,
                    title: "segunda".into(),
                    body: "Uma nota de projeto".into(),
                    ..Default::default()
                })
            })
            .unwrap();
        }
    }
    // A terceira recusa do mesmo texto tira a nota do índice.
    assert!(advance(&st, generation, &id, &grant).await.unwrap());
    assert!(!marker_path(&st, &grant).exists());
}

#[tokio::test]
async fn memory_embedding_unavailable_provider_keeps_the_failure_count() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = setup(temp.path());
    transport(&mut app, |_| Err(Failure::Unavailable));
    let st = Arc::new(app);
    create(&st, "Decisão");
    let (id, _) = switch(&st, true).await;
    let grant = permission(&st, &id).unwrap();
    let generation = settings::read(&st.hangar_dir).unwrap().generation;
    let before = Marker {
        attempts: 2,
        refused: 2,
        refused_text: Some("texto".into()),
        retry_at: 0,
        limit: Some(4),
    };
    before.write(&marker_path(&st, &grant)).unwrap();
    assert!(advance(&st, generation, &id, &grant).await.is_err());
    assert_eq!(blocked(&st, &grant), Some(Failure::Unavailable));
    assert_eq!(Marker::read(&marker_path(&st, &grant)), Some(before));
}

#[tokio::test]
async fn memory_embedding_interrupted_send_waits_and_retries_without_another_authorization() {
    let dir = tempfile::tempdir().unwrap();
    let st = Arc::new(setup(dir.path()));
    create(&st, "Decisão");
    let (id, _) = switch(&st, true).await;
    let grant = permission(&st, &id).unwrap();
    let receipt = Receipt::reserve(&st, &grant).unwrap();
    // Com o lote em envio, nem falha aparece nem outro lote sai.
    assert!(failing(&st, &grant).is_none());
    assert!(matches!(Receipt::reserve(&st, &grant), Err(Error::Conflict)));
    drop(receipt);
    assert!(matches!(Receipt::reserve(&st, &grant), Err(Error::Conflict)));
    let restarted = Arc::new(setup(dir.path()));
    let generation = settings::read(&restarted.hangar_dir).unwrap().generation;
    assert!(matches!(
        advance(&restarted, generation, &id, &grant).await,
        Err(Error::Disabled)
    ));
    expire(&restarted, &grant);
    assert!(advance(&restarted, generation, &id, &grant).await.unwrap());
    assert!(failing(&restarted, &grant).is_none());
}

#[tokio::test]
async fn memory_embedding_locks_policy_at_admission_and_recovers_rotated_key() {
    let dir = tempfile::tempdir().unwrap();
    let vault = TestVault::holding("sk-or-TEST-not-a-key");
    let st = Arc::new(setup_with(dir.path(), vault.clone()));
    create(&st, "origem");
    let (id, _) = switch(&st, true).await;
    let grant = permission(&st, &id).unwrap();
    let generation = settings::read(&st.hangar_dir).unwrap().generation;
    let lease = key(&st).await.unwrap();
    st.embeddings
        .remember(&grant, Failure::InvalidKey, version(&lease));
    let mut patch = Box::pin(vault.put(None));
    assert!(patch.as_mut().now_or_never().is_none());
    drop(lease);
    patch.await;
    assert!(!available(&st).await);
    assert!(matches!(
        advance(&st, generation, &id, &grant).await,
        Err(Error::Disabled)
    ));
    vault.put(Some("sk-or-TEST-replacement")).await;
    assert!(advance(&st, generation, &id, &grant).await.unwrap());
}

#[tokio::test]
async fn memory_embedding_discards_an_erased_batch_before_dispatch() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = setup(dir.path());
    transport(&mut app, |_| panic!("texto esquecido enviado"));
    let st = Arc::new(app);
    let note = create(&st, "original");
    let (id, _) = switch(&st, true).await;
    let grant = permission(&st, &id).unwrap();
    let generation = settings::read(&st.hangar_dir).unwrap().generation;
    let plan = with_project(&st, generation, &id, &grant, semantic::plan).unwrap();
    with_project(&st, generation, &id, &grant, |store| store.delete(&note, 1)).unwrap();
    let credential = key(&st).await.unwrap();
    let ret = with_project(&st, generation, &id, &grant, |store| {
        admit(&st, store, generation, &grant, plan, credential)
    });
    assert!(matches!(ret, Err(Error::Conflict)));
    assert!(!marker_path(&st, &grant).exists());
}

#[tokio::test]
async fn memory_embedding_pause_allows_an_already_paid_result_without_resending() {
    let dir = tempfile::tempdir().unwrap();
    let st = Arc::new(setup(dir.path()));
    create(&st, "válida");
    let (id, _) = switch(&st, true).await;
    let grant = permission(&st, &id).unwrap();
    let generation = settings::read(&st.hangar_dir).unwrap().generation;
    let plan = with_project(&st, generation, &id, &grant, semantic::plan).unwrap();
    let credential = key(&st).await.unwrap();
    let (plan, receipt, sending) = with_project(&st, generation, &id, &grant, |store| {
        admit(&st, store, generation, &grant, plan, credential)
    })
    .unwrap();
    settings::with_enabled(&st.hangar_dir, generation, |root| {
        settings::pause(root, &id, true)
    })
    .unwrap();
    let answer = sending.response.await.unwrap();
    with_project(&st, generation, &id, &grant, |store| {
        semantic::apply(store, &plan, answer)
    })
    .unwrap();
    receipt.finish().unwrap();
    assert!(!valid(&st, generation, &id, &grant));
    settings::with_enabled(&st.hangar_dir, generation, |root| {
        settings::pause(root, &id, false)
    })
    .unwrap();
    assert!(!advance(&st, generation, &id, &grant).await.unwrap());
    assert!(
        with_project(&st, generation, &id, &grant, semantic::plan)
            .unwrap()
            .ready
    );
}

#[tokio::test]
async fn memory_embedding_keeps_plain_ids_local_and_does_not_suspend_query_failures() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = setup(dir.path());
    transport(&mut app, |inputs| {
        if inputs[0].starts_with("Instruct:") {
            assert!(!inputs[0].ends_with("Query: cache"));
            Err(Failure::Rejected(400))
        } else {
            sample(inputs)
        }
    });
    let st = Arc::new(app);
    let generation = settings::read(&st.hangar_dir).unwrap().generation;
    access::in_project(
        &st.hangar_dir,
        generation,
        &dir.path().join("alpha"),
        |store| {
            store.save(Draft {
                id: Some("cache".into()),
                title: "Conferência".into(),
                body: "Verificar a publicação".into(),
                ..Default::default()
            })
        },
    )
    .unwrap();
    let (id, _) = switch(&st, true).await;
    let grant = permission(&st, &id).unwrap();
    assert!(advance(&st, generation, &id, &grant).await.unwrap());
    let api = super::super::router(st.clone());
    let search = |q: &str| json!({"action":"search","scope_id":id,"query":q,"query_consent":active_consent(&id,&grant)});
    let exact = post(&api, search("cache"), None, StatusCode::OK).await;
    assert_eq!(exact["search_mode"], "identifier");
    let fallback = post(&api, search("publicação"), None, StatusCode::OK).await;
    assert_eq!(fallback["notes"][0]["id"], "cache");
    assert_eq!(fallback["semantic"]["state"], "unavailable");
    assert_eq!(blocked(&st, &grant), Some(Failure::Unavailable));
    assert!(!marker_path(&st, &grant).exists());
}

#[tokio::test(start_paused = true)]
async fn memory_embedding_idle_pass_skips_the_project_until_the_disk_changes() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static EDITED: AtomicBool = AtomicBool::new(false);

    let dir = tempfile::tempdir().unwrap();
    let mut app = setup(dir.path());
    transport(&mut app, |inputs| {
        if inputs.iter().any(|text| text.contains("Trocada à mão")) {
            EDITED.store(true, Ordering::SeqCst);
        }
        sample(inputs)
    });
    let st = Arc::new(app);
    let note = create(&st, "entrega");
    let (id, _) = switch(&st, true).await;
    let grant = permission(&st, &id).unwrap();
    let generation = settings::read(&st.hangar_dir).unwrap().generation;
    // A revisão de um projeto completo apaga a marca vencida; a volta que o pula não mexe nela.
    let mark = marker_path(&st, &grant);
    let leave_mark = || Marker::default().write(&mark).unwrap();
    let pass = |seconds| tokio::time::sleep(Duration::from_secs(seconds));
    let worker = spawn(st.clone());
    pass(100).await;
    leave_mark();
    pass(100).await;
    assert!(mark.exists(), "o projeto parado foi relido");

    let path = with_project(&st, generation, &id, &grant, |store| {
        Ok(store.path().join(format!("{note}.md")))
    })
    .unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("Uma nota de projeto", "Trocada à mão")).unwrap();
    pass(31).await;
    assert!(EDITED.load(Ordering::SeqCst), "a edição à mão entra na volta seguinte");
    assert!(!mark.exists());

    pass(100).await;
    leave_mark();
    pass(100).await;
    assert!(mark.exists());
    pass(REVIEW_EVERY.as_secs()).await;
    assert!(!mark.exists(), "a revisão completa não aconteceu");

    let kept = || st.embeddings.reviewed.lock().unwrap().contains_key(&id);
    assert!(kept());
    let project = with_project(&st, generation, &id, &grant, |store| Ok(store.path().to_owned()));
    std::fs::remove_dir_all(project.unwrap()).unwrap();
    pass(31).await;
    assert!(!kept(), "o projeto apagado continuou guardado");
    worker.abort();
}

#[cfg(unix)]
#[tokio::test(start_paused = true)]
async fn memory_embedding_idle_pass_keeps_reviewing_a_note_that_failed_in_passing() {
    let dir = tempfile::tempdir().unwrap();
    let st = Arc::new(setup(dir.path()));
    let note = create(&st, "entrega");
    let (id, _) = switch(&st, true).await;
    let grant = permission(&st, &id).unwrap();
    let generation = settings::read(&st.hangar_dir).unwrap().generation;
    let pass = |seconds| tokio::time::sleep(Duration::from_secs(seconds));
    let worker = spawn(st.clone());
    pass(100).await;
    // Um atalho no lugar da pasta da nota é a falha sem carimbo que dá para provocar sem depender do usuário.
    with_project(&st, generation, &id, &grant, |store| {
        let folder = store.path().join(note.split_once('/').unwrap().0);
        let moved = store.path().join(".fora");
        std::fs::rename(&folder, &moved)?;
        std::os::unix::fs::symlink(&moved, &folder)?;
        assert!(store.current_notes()?.is_empty());
        assert!(store.has_passing_fault()?);
        Ok(())
    })
    .unwrap();
    pass(100).await;
    let mark = marker_path(&st, &grant);
    Marker::default().write(&mark).unwrap();
    pass(31).await;
    assert!(!mark.exists(), "a nota que pode voltar sozinha esperou a revisão completa");
    worker.abort();
}

#[tokio::test]
async fn memory_first_prompt_only_uses_vectors_with_the_specific_permission() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static QUERIES: AtomicUsize = AtomicUsize::new(0);
    let sid = super::super::tests::SID;
    for enabled in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut app = setup(dir.path());
        transport(&mut app, |inputs| {
            if inputs[0].starts_with("Instruct:") {
                QUERIES.fetch_add(1, Ordering::Relaxed);
            }
            sample(inputs)
        });
        let st = Arc::new(app);
        let api = super::super::router(st.clone());
        let note = create(&st, "Acervo da biblioteca");
        let active = choose(
            &api,
            json!({"enabled":true,"semantic":true,"first_prompt":enabled}),
        )
        .await;
        assert_eq!(active["first_prompt"], enabled);
        let consent = preview(&api).await;
        let id = consent["scope_id"].as_str().unwrap();
        let grant = permission(&st, id).unwrap();
        let generation = settings::read(&st.hangar_dir).unwrap().generation;
        advance(&st, generation, id, &grant).await.unwrap();
        advance(&st, generation, id, &grant).await.unwrap();
        let signal = json!({"action":"recall_start","turn_id":"original","query":"Como renovar empréstimos?"});
        let response = post(&api, signal, Some(sid), StatusCode::OK).await;
        assert_eq!(response["accepted"], true);
        st.recall.completed.notified().await;
        assert_eq!(QUERIES.load(Ordering::Relaxed), usize::from(enabled));
        let result = post(
            &api,
            json!({"action":"recall_take","turn_id":"original"}),
            Some(sid),
            StatusCode::OK,
        )
        .await;
        assert_eq!(result["context"].as_str().unwrap().contains(&note), enabled);
    }
}

#[tokio::test]
async fn semantic_search_uses_central_api_key_without_vault() {
    let dir = tempfile::tempdir().unwrap();
    headless(dir.path(), "alpha");
    let mut app = state(dir.path());
    transport(&mut app, sample);
    let st = Arc::new(app);
    // Sem Cofre configurado: começa indisponível.
    assert!(!available(&st).await);

    // Ao vincular uma chave OpenRouter pelo cadastro central, a busca por significado fica disponível.
    crate::api_keys::create(
        &st,
        crate::api_keys::CreateRequest {
            provider: crate::api_keys::Provider::Openrouter,
            name: "OpenRouter".into(),
            base_url: String::new(),
            secret: "sk-or-TEST-central-key".into(),
            bind_feature: Some(crate::api_keys::Feature::MemorySemantic),
        },
    )
    .unwrap();
    assert!(available(&st).await);

    let (id, _) = switch(&st, true).await;
    let _note = create(&st, "Regra de backup");
    let grant = permission(&st, &id).unwrap();
    let generation = settings::read(&st.hangar_dir).unwrap().generation;
    assert!(advance(&st, generation, &id, &grant).await.unwrap());
}

#[tokio::test]
async fn memory_embedding_cascade_skips_remote_on_confident_local_and_escalates_when_uncertain() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static REMOTE_QUERIES: AtomicUsize = AtomicUsize::new(0);
    REMOTE_QUERIES.store(0, Ordering::SeqCst);

    let dir = tempfile::tempdir().unwrap();
    let mut app = setup(dir.path());
    transport(&mut app, |inputs| {
        if inputs[0].starts_with("Instruct:") {
            REMOTE_QUERIES.fetch_add(1, Ordering::SeqCst);
        }
        sample(inputs)
    });
    let st = Arc::new(app);
    let api = super::super::router(st.clone());
    let pbuilder = create(&st, "outra nota: PBuilder publicação de build no Backblaze");
    let prazo = create(&st, "entrega");
    let (id, _) = switch(&st, true).await;
    let grant = permission(&st, &id).unwrap();
    let generation = settings::read(&st.hangar_dir).unwrap().generation;
    assert!(advance(&st, generation, &id, &grant).await.unwrap());
    assert!(!advance(&st, generation, &id, &grant).await.unwrap());

    let consent = active_consent(&id, &grant);
    // 1. Frase descritiva bem coberta localmente -> resolve sem chamar OpenRouter.
    let local_hit = post(
        &api,
        json!({
            "action": "search",
            "scope_id": id,
            "query": "como funciona publicacao de build no pbuilder",
            "query_consent": consent,
        }),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(local_hit["search_mode"], "text");
    assert_eq!(local_hit["notes"][0]["id"], pbuilder);
    assert_eq!(REMOTE_QUERIES.load(Ordering::SeqCst), 0);

    // 2. Consulta conceitual sem termos literais -> escala para o Qwen (modo híbrido).
    let semantic_hit = post(
        &api,
        json!({
            "action": "search",
            "scope_id": id,
            "query": "qual prazo?",
            "query_consent": consent,
        }),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(semantic_hit["search_mode"], "hybrid");
    assert_eq!(semantic_hit["notes"][0]["id"], prazo);
    assert_eq!(REMOTE_QUERIES.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn memory_embedding_of_drafts_follows_the_permission_of_the_index() {
    let dir = tempfile::tempdir().unwrap();
    let st = Arc::new(setup(dir.path()));
    create(&st, "alteração");
    let send = |id: String| {
        let st = st.clone();
        async move {
            let generation = settings::read(&st.hangar_dir).unwrap().generation;
            drafts(&st, generation, &id, vec!["# outra\nrascunho".into()]).await
        }
    };
    let (id, _) = switch(&st, true).await;
    assert_eq!(send(id.clone()).await.unwrap()[0][1], 1.0);
    assert!(send("0".repeat(64)).await.is_none(), "projeto que não existe aqui");
    settings::pause(&st.hangar_dir.join("memory"), &id, true).unwrap();
    assert!(send(id.clone()).await.is_none(), "projeto em pausa");
    settings::pause(&st.hangar_dir.join("memory"), &id, false).unwrap();
    switch(&st, false).await;
    assert!(send(id).await.is_none(), "busca por significado desligada");
}

#[tokio::test]
async fn one_settings_choice_turns_on_meaning_search_for_every_project_but_not_the_layers() {
    let temp = tempfile::tempdir().unwrap();
    let st = Arc::new(setup(temp.path()));
    create(&st, "Entrega");
    let root = st.hangar_dir.join("memory");
    let personal = hangar_memory::layer::Layer::Personal;
    settings::with_enabled(
        &st.hangar_dir,
        settings::read(&st.hangar_dir).unwrap().generation,
        |root| {
            hangar_memory::layer::open(root, personal)?.save(Draft {
                title: "Resposta direta".into(),
                body: "Responder primeiro.".into(),
                ..Default::default()
            })
        },
    )
    .unwrap();
    let api = super::super::router(st.clone());
    let body = choose(&api, json!({"enabled":true,"semantic":true})).await;
    assert_eq!(body["semantic"], true);
    let config = settings::read(&st.hangar_dir).unwrap();
    let ids: Vec<String> = granted(&st, &config)
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    let projects = hangar_memory::project::list_projects(&root).unwrap();
    assert_eq!(ids.len(), projects.len() - 1);
    // A camada é buscada só por texto: indexá-la pagaria vetores que nenhuma busca usa.
    assert!(!ids.contains(&personal.id().unwrap()));
    // O primeiro pedido só entra com a escolha própria, também única para todos os projetos.
    assert_eq!(body["first_prompt"], false);
    choose(&api, json!({"enabled":true,"first_prompt":true})).await;
    let config = settings::read(&st.hangar_dir).unwrap();
    assert!(config.semantic_grant(&ids[0]).unwrap().first_prompt);
}
