use super::super::tests::{headless, post, state};
use super::*;
use axum::http::StatusCode;
use hangar_memory::semantic::DIMENSIONS;
use hangar_memory::{access, store::Draft};
use zeroize::Zeroizing;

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

struct FakeKeyring;

impl vault::KeyStore for FakeKeyring {
    fn read(
        &self,
    ) -> futures_util::future::BoxFuture<'_, Result<Option<vault::Key>, vault::KeyError>> {
        Box::pin(async { Ok(Some(Zeroizing::new([7; 32]))) })
    }

    fn write(
        &self,
        _: vault::Key,
    ) -> futures_util::future::BoxFuture<'_, Result<(), vault::KeyError>> {
        panic!("a leitura não configura o chaveiro")
    }
}

fn credential(st: &AppState, policy: vault::Policy) {
    let entry = vault::Entry {
        id: "test".into(),
        name: CREDENTIAL.into(),
        username: None,
        password: Zeroizing::new("sk-or-TEST-not-a-key".into()),
        url: None,
        notes: None,
        policy,
        created_at: 1.0,
        updated_at: 1.0,
    };
    vault::store::save(
        &vault::store::path(&st.hangar_dir),
        &[7; 32],
        &vault::store::Doc {
            entries: vec![entry],
            revision: 1,
        },
    )
    .unwrap();
}

fn setup(home: &std::path::Path) -> AppState {
    headless(home, "alpha");
    let mut st = state(home);
    st.vault = Arc::new(vault::Vault::new(Arc::new(FakeKeyring)));
    credential(&st, vault::Policy::Free);
    st.embeddings.transport = Some(sample);
    st
}

fn create(st: &AppState, title: &str) -> String {
    let dir = &st.hangar_dir;
    let config = settings::read(dir).unwrap();
    access::in_project(
        dir,
        config.generation,
        &st.accounts.env.home.join("alpha"),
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

async fn switch(st: &Arc<AppState>, active: bool) -> (String, Value) {
    let api = super::super::router(st.clone());
    let before = preview(&api).await;
    let id = before["scope_id"].as_str().unwrap().to_owned();
    let status = post(
        &api,
        json!({"action":"semantic","enabled":active,"scope_id":id,
        "consent_id":before["semantic"]["consent_id"]}),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(status["semantic"]["enabled"], active);
    (id, status)
}

#[tokio::test]
async fn memory_embedding_consent_is_bound_to_snapshot_and_reaches_every_project() {
    let dir = tempfile::tempdir().unwrap();
    let st = Arc::new(setup(dir.path()));
    let api = super::super::router(st.clone());
    let initial = preview(&api).await;
    let stale = json!({"action":"semantic","enabled":true,"scope_id":initial["scope_id"],
        "consent_id":initial["semantic"]["consent_id"]});
    create(&st, "alteração");
    post(&api, stale, None, StatusCode::CONFLICT).await;
    let latest = preview(&api).await;
    assert!(latest["semantic"]["estimated_usd"].as_f64().unwrap() > 0.);
    let approved = json!({"action":"semantic","enabled":true,"scope_id":latest["scope_id"],
        "consent_id":latest["semantic"]["consent_id"]});
    let (id, enabled) = switch(&st, true).await;
    assert_eq!(enabled["semantic"]["state"], "indexing");
    let grant = permission(&st, &id).unwrap();
    let settings = settings::read(&st.hangar_dir).unwrap();
    // A escolha vale para todos os projetos desta máquina.
    headless(dir.path(), "beta");
    let other = post(&api, json!({"action":"search"}), None, StatusCode::OK).await;
    assert_eq!(other["semantic"]["enabled"], true);
    headless(dir.path(), "alpha");
    let previous = enabled["semantic"]["consent_id"].clone();
    post(
        &api,
        json!({"action":"semantic","scope_id":id,"enabled":false,"consent_id":previous}),
        None,
        StatusCode::OK,
    )
    .await;
    headless(dir.path(), "beta");
    let other = post(&api, json!({"action":"search"}), None, StatusCode::OK).await;
    assert_eq!(other["semantic"]["enabled"], false);
    headless(dir.path(), "alpha");
    post(&api, approved, None, StatusCode::CONFLICT).await;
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
    st.embeddings.transport = Some(|_| Err(Failure::Quota));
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
    let mut state = setup(temp.path());
    assert!(available(&state).await);
    state
        .accounts
        .env
        .base
        .insert("OPENROUTER_API_KEY".into(), "sk-or-TEST-other-key".into());
    credential(&state, vault::Policy::Ask);
    assert!(!available(&state).await);
}

#[tokio::test]
async fn memory_embedding_paid_invalid_response_stops_new_attempts() {
    let temp = tempfile::tempdir().unwrap();
    let mut state = setup(temp.path());
    state.embeddings.transport = Some(|_| Err(Failure::Rejected));
    let state = Arc::new(state);
    create(&state, "validar retorno");
    let (id, _) = switch(&state, true).await;
    let grant = permission(&state, &id).unwrap();
    let generation = settings::read(&state.hangar_dir).unwrap().generation;
    assert!(matches!(
        advance(&state, generation, &id, &grant).await,
        Err(Error::Unavailable)
    ));
    assert!(matches!(
        advance(&state, generation, &id, &grant).await,
        Err(Error::Disabled)
    ));
    let restarted = setup(temp.path());
    assert_eq!(blocked(&restarted, &grant), Some(Failure::Unconfirmed));
    let (_, status) = switch(&state, false).await;
    assert_eq!(status["semantic"]["state"], "off");
}

#[tokio::test]
async fn memory_embedding_interrupted_send_requires_another_authorization() {
    let dir = tempfile::tempdir().unwrap();
    let st = Arc::new(setup(dir.path()));
    create(&st, "Decisão");
    let (id, _) = switch(&st, true).await;
    let grant = permission(&st, &id).unwrap();
    let receipt = Receipt::reserve(&st, &grant).unwrap();
    assert!(blocked(&st, &grant).is_none());
    drop(receipt);
    let restarted = Arc::new(setup(dir.path()));
    let generation = settings::read(&restarted.hangar_dir).unwrap().generation;
    assert!(matches!(
        advance(&restarted, generation, &id, &grant).await,
        Err(Error::Disabled)
    ));
    switch(&restarted, false).await;
    switch(&restarted, true).await;
    let fresh = permission(&restarted, &id).unwrap();
    assert!(advance(&restarted, generation, &id, &fresh).await.unwrap());
    assert!(blocked(&restarted, &fresh).is_none());
}

#[tokio::test]
async fn memory_embedding_locks_policy_at_admission_and_recovers_rotated_key() {
    let dir = tempfile::tempdir().unwrap();
    let st = Arc::new(setup(dir.path()));
    create(&st, "origem");
    let (id, _) = switch(&st, true).await;
    let grant = permission(&st, &id).unwrap();
    let generation = settings::read(&st.hangar_dir).unwrap().generation;
    let lease = key(&st).await.unwrap();
    st.embeddings
        .remember(&grant, Failure::InvalidKey, version(&lease));
    let mut patch = Box::pin(st.vault.update(
        &st.hangar_dir,
        "test",
        vault::EntryChange {
            policy: Some(vault::Policy::Ask),
            ..Default::default()
        },
    ));
    assert!(patch.as_mut().now_or_never().is_none());
    drop(lease);
    patch.await.unwrap();
    assert!(!available(&st).await);
    assert!(matches!(
        advance(&st, generation, &id, &grant).await,
        Err(Error::Disabled)
    ));
    st.vault
        .update(
            &st.hangar_dir,
            "test",
            vault::EntryChange {
                password: Some(Zeroizing::new("sk-or-TEST-replacement".into())),
                policy: Some(vault::Policy::Free),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(advance(&st, generation, &id, &grant).await.unwrap());
}

#[tokio::test]
async fn memory_embedding_discards_an_erased_batch_before_dispatch() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = setup(dir.path());
    app.embeddings.transport = Some(|_| panic!("texto esquecido enviado"));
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
    assert!(!suspended(&st, &grant).exists());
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
    app.embeddings.transport = Some(|inputs| {
        if inputs[0].starts_with("Instruct:") {
            assert!(!inputs[0].ends_with("Query: cache"));
            Err(Failure::Rejected)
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
    assert!(!suspended(&st, &grant).exists());
}

#[tokio::test]
async fn memory_first_prompt_only_uses_vectors_with_the_specific_permission() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static QUERIES: AtomicUsize = AtomicUsize::new(0);
    let sid = super::super::tests::SID;
    for enabled in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut app = setup(dir.path());
        app.embeddings.transport = Some(|inputs| {
            if inputs[0].starts_with("Instruct:") {
                QUERIES.fetch_add(1, Ordering::Relaxed);
            }
            sample(inputs)
        });
        let st = Arc::new(app);
        let api = super::super::router(st.clone());
        let note = create(&st, "Acervo da biblioteca");
        let consent = preview(&api).await;
        assert_eq!(consent["semantic"]["first_prompt_supported"], true);
        let id = consent["scope_id"].as_str().unwrap();
        let mut change = json!({"action":"semantic","enabled":true,"scope_id":id,
            "consent_id":consent["semantic"]["consent_id"]});
        if enabled {
            change["first_prompt"] = json!(true);
        }
        let active = post(&api, change, None, StatusCode::OK).await;
        assert_eq!(active["semantic"]["first_prompt"], enabled);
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
    app.embeddings.transport = Some(sample);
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
    app.embeddings.transport = Some(|inputs| {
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
async fn one_settings_choice_turns_on_meaning_search_for_every_project_and_layer() {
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
    let request = axum::http::Request::put("/api/memory/config")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(
            json!({"enabled":true,"semantic":true}).to_string(),
        ))
        .unwrap();
    let response = tower::ServiceExt::oneshot(api, request).await.unwrap();
    let status = response.status();
    let body: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["semantic"], true);
    let config = settings::read(&st.hangar_dir).unwrap();
    let ids: Vec<String> = granted(&st, &config)
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    let projects = hangar_memory::project::list_projects(&root).unwrap();
    assert_eq!(ids.len(), projects.len());
    assert!(ids.contains(&personal.id().unwrap()));
    // O primeiro pedido só entra com a escolha própria, também única para todos os projetos.
    assert_eq!(body["first_prompt"], false);
    let request = axum::http::Request::put("/api/memory/config")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(
            json!({"enabled":true,"first_prompt":true}).to_string(),
        ))
        .unwrap();
    let api = super::super::router(st.clone());
    let response = tower::ServiceExt::oneshot(api, request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let config = settings::read(&st.hangar_dir).unwrap();
    assert!(config.semantic_grant(&personal.id().unwrap()).unwrap().first_prompt);
}
