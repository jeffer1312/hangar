use super::*;
use crate::dream::tests::{TESTS, call, state};
use crate::dream::{Paths, load_state};
use hangar_dream::run::{BoxFut, Call, ModelError, Reply};

/// Sem camadas no caminho: as ações destes testes ficam no projeto.
fn layers_at(root: &std::path::Path) -> Layers<'_> {
    Layers {
        root,
        me: "local",
        label: "Projeto".into(),
        reviewing: None,
        changes: BTreeMap::new(),
        opened: BTreeMap::new(),
    }
}

fn config() -> Config {
    Config { api_key: "teste".into(), machine: "local".into(), ..Config::default() }
}

fn ctx<'a>(app: &'a Arc<MemoryState>, config: &'a Config, paths: &'a Paths, run_id: &'a str, generation: u64) -> Ctx<'a> {
    Ctx {
        st: app,
        config,
        me: "local",
        run_id,
        now: chrono::DateTime::UNIX_EPOCH,
        accounts: &[],
        fallback: &[],
        account_dirs: &[],
        scrub: &str::to_string,
        paths,
        generation,
    }
}

/// Memória privada ligada, com a geração, o projeto `aaa…` e o acervo dele.
fn private_app() -> (tempfile::TempDir, Arc<MemoryState>, Paths, u64, String, Store) {
    let temp = tempfile::tempdir().unwrap();
    let app = state(temp.path());
    let paths = Paths::of(&app);
    let generation = settings::set(&app.hangar_dir, true).unwrap().generation;
    let key = "a".repeat(64);
    let project = format!("memory:{key}");
    let store = Store::new(&app.hangar_dir.join("memory/private").join(key));
    (temp, app, paths, generation, project, store)
}

async fn once(
    ctx: &Ctx<'_>,
    state: &mut State,
    pid: &str,
    listed: &Listed,
    generation: u64,
    idx: usize,
    model: &dyn Model,
) -> Result<Option<NoteCounts>, String> {
    Ok(review(ctx, state, pid, listed, generation, idx, model, &mut night_record(ctx, state, pid), &held_by_projects(ctx, generation, pid)).await?.map(|round| round.counts))
}

const REVIEW: &str = r#"[{"kind":"decision","ids":["origin"],"detail":"Conservar o prazo."}]"#;

#[tokio::test]
async fn dream_private_status_requires_project_consent_and_refuses_legacy_peer_writes() {
    let _guard = TESTS.lock().await;
    let temp = tempfile::tempdir().unwrap();
    let app = state(temp.path());
    let paths = Paths::of(&app);
    Config {
        machine: "vps".into(),
        ..Config::default()
    }
    .save(&paths.config())
    .unwrap();
    settings::set(&app.hangar_dir, true).unwrap();
    let key = "a".repeat(64);
    let project = format!("memory:{key}");
    let store = Store::new(&app.hangar_dir.join("memory/private").join(key));
    store
        .save(Draft {
            title: "privada".into(),
            body: "conteúdo privado".into(),
            ..Draft::default()
        })
        .unwrap();
    let (status, result) = call(&app, "GET", "/api/dream/status", Value::Null).await;
    assert_eq!(status, 200);
    assert_eq!(result["private_memory"], true);
    assert_eq!(result["projects"][0]["id"], project);
    assert_eq!(result["projects"][0]["enabled"], false);
    assert!(!result.to_string().contains("privada"));
    let path = format!("/api/dream/project?id={project}");
    assert_eq!(
        call(&app, "PUT", &path, json!({"enabled":true})).await.0,
        200
    );
    assert!(load_state(&app).unwrap().projects[&project].enabled);
    let root = app.hangar_dir.join("memory");
    settings::pause(&root, project_id(&project).unwrap(), true).unwrap();
    let (_, paused) = call(&app, "GET", "/api/dream/status", Value::Null).await;
    assert_eq!(paused["projects"], json!([]));
    assert_eq!(paused["private_memory"], true);
    let body = json!({"root":temp.path(),"files":{"MEMORY.md":"legado"},"expect_digest":hangar_dream::memory::digest(&Default::default()),"from_machine":"vps"});
    assert_eq!(
        call(&app, "PUT", "/api/dream/memory", body.clone()).await.0,
        409
    );
    settings::set(&app.hangar_dir, false).unwrap();
    assert_eq!(call(&app, "PUT", "/api/dream/memory", body).await.0, 200);
}

#[tokio::test]
async fn dream_private_review_is_conditional_and_never_undoes_later_edits() {
    let _guard = TESTS.lock().await;
    for edited in [false, true] {
        let (temp, app, paths, generation, project, store) = private_app();
        store
            .save(Draft {
                id: Some("origin".into()),
                title: "Prazo".into(),
                body: "Dois dias.".into(),
                pinned: true,
                ..Draft::default()
            })
            .unwrap();
        let mut saved = State::default();
        // Na versão atual, a marca sai pela poda, e não pela troca de critérios.
        saved.projects.insert(project.clone(), ProjectState { criteria_version: CRITERIA_VERSION, ..Default::default() });
        // Marca de faxina de uma nota que já saiu do acervo.
        saved.swept.insert(cursor(&project, "sumida"), 4);
        let config = config();
        let ctx = ctx(&app, &config, &paths, "private-check", generation);
        let counts = once(&ctx, &mut saved, &project, &Listed::new(), generation, 0, &Says(REVIEW))
            .await
            .unwrap();
        assert_eq!(counts.unwrap().new, 1);
        assert!(
            once(&ctx, &mut saved, &project, &Listed::new(), generation, 0, &Says(REVIEW))
                .await
                .unwrap()
                .is_none()
        );
        saved.save(&paths.state()).unwrap();
        assert!(!saved.cursors.is_empty());
        // O que a rodada leu fica marcado como varrido na revisão lida.
        assert_eq!(saved.swept.get(&cursor(&project, "origin")), Some(&1));
        assert!(!saved.swept.contains_key(&cursor(&project, "sumida")));
        let summary = store
            .current_notes()
            .unwrap()
            .into_iter()
            .find(|n| n.id != "origin")
            .unwrap();
        assert!(summary.body.contains("[origin](/origin.md)"));
        if edited {
            store
                .save(Draft {
                    id: Some(summary.id.clone()),
                    expected_revision: summary.revision,
                    title: "Depois".into(),
                    body: "Edição".into(),
                    ..Draft::default()
                })
                .unwrap();
        }
        let (_, history) = call(&app, "GET", "/api/dream/runs/private-check", Value::Null).await;
        assert!(history.to_string().contains("Conservar o prazo."));
        let (status, result) = call(
            &app,
            "POST",
            "/api/dream/runs/private-check/undo",
            Value::Null,
        )
        .await;
        assert_eq!(status, 200, "{result}");
        assert_eq!(result["results"][0]["ok"], !edited);
        assert_eq!(load_state(&app).unwrap().cursors.is_empty(), !edited);
        // Desfeita a rodada, a faxina relê o que ela tinha lido.
        assert_eq!(load_state(&app).unwrap().swept.is_empty(), !edited);
        assert_eq!(store.get(&summary.id).is_ok(), edited);
        assert_eq!(store.get("origin").unwrap().revision, 1);
        assert!(!temp.path().join(".claude/projects").exists());
    }
}

#[tokio::test]
async fn dream_private_a_broken_note_or_layer_never_stops_the_review_of_the_project() {
    let _guard = TESTS.lock().await;
    let (_temp, app, paths, generation, project, store) = private_app();
    store
        .save(Draft { id: Some("origin".into()), title: "Prazo".into(), body: "Dois dias.".into(), ..Draft::default() })
        .unwrap();
    store
        .save(Draft { id: Some("quebrada".into()), title: "Quebrada".into(), body: "Já varrida.".into(), ..Draft::default() })
        .unwrap();
    std::fs::write(store.path().join("quebrada.md"), "sem cabeçalho").unwrap();
    let broken = layer::open(&app.hangar_dir.join("memory"), Layer::Personal).unwrap();
    std::fs::create_dir_all(broken.path()).unwrap();
    std::fs::write(broken.path().join(".hangar"), "no lugar da pasta").unwrap();
    let mut saved = State::default();
    saved.projects.insert(project.clone(), ProjectState { criteria_version: CRITERIA_VERSION, ..Default::default() });
    saved.swept.insert(cursor(&project, "quebrada"), 4);
    let config = config();
    let ctx = ctx(&app, &config, &paths, "private-broken", generation);
    let counts = once(&ctx, &mut saved, &project, &Listed::new(), generation, 0, &Says(REVIEW)).await.unwrap();
    assert_eq!(counts.unwrap().new, 1);
    assert_eq!(saved.cursors.get(&cursor(&project, "origin")), Some(&1));
    // Consertada, a nota volta com a marca da faxina que já tinha.
    assert_eq!(saved.swept.get(&cursor(&project, "quebrada")), Some(&4));
}

#[test]
fn dream_private_the_stored_error_keeps_why_the_memory_ai_failed_first() {
    let cut = Some(memory_ai_failure(CallError::Cut));
    let stored = after_memory_ai("dream_no_budget".into(), cut);
    // Só código: quem escreve a frase é o app, no idioma dele.
    assert_eq!(stored, "dream_no_budget: memory_ai: cut");
    let refused = after_memory_ai("dream_rejected: sem JSON".into(), cut);
    assert_eq!(refused, "dream_rejected: sem JSON; memory_ai: cut");
    assert_eq!([CallError::Provider, CallError::Refused].map(memory_ai_failure), ["provider", "refused"]);
    // Guardar o erro não pode cortar nenhum dos dois motivos.
    for error in [&stored, &refused] {
        assert_eq!(crate::dream::code_of(error), *error);
    }
    assert_eq!(crate::dream::code_of("dream_io: texto da conversa"), "dream_io");
    // A marca no meio do texto do modelo não leva o texto junto.
    for leaked in ["dream_model_failed: conversa memory_ai: cut", "dream_model_failed: memory_ai: conversa"] {
        assert_eq!(crate::dream::code_of(leaked), "dream_model_failed");
    }
    assert_eq!(after_memory_ai("dream_stopped".into(), cut), "dream_stopped");
    assert_eq!(after_memory_ai("dream_no_budget".into(), None), "dream_no_budget");
}

#[tokio::test]
async fn dream_private_reply_over_the_cap_leaves_the_notes_it_dropped_pending() {
    struct Long;
    impl Model for Long {
        fn call<'a>(&'a self, _: Call<'a>) -> BoxFut<'a, Result<Reply, ModelError>> {
            let findings: Vec<Value> = (0..33)
                .map(|n| json!({"kind":"decision","ids":[format!("notes/n{n:02}")],"detail":"Conservar."}))
                .collect();
            let text = Value::Array(findings).to_string();
            Box::pin(async move { Ok(Reply { cost_usd: 0.1, text }) })
        }
    }
    let _guard = TESTS.lock().await;
    let (_temp, app, paths, generation, project, store) = private_app();
    for n in 0..33 {
        store
            .save(Draft {
                id: Some(format!("notes/n{n:02}")),
                title: format!("Nota {n}"),
                body: format!("Corpo {n}."),
                ..Draft::default()
            })
            .unwrap();
    }
    let mut saved = State::default();
    saved.projects.insert(project.clone(), Default::default());
    let config = config();
    let ctx = ctx(&app, &config, &paths, "private-cap", generation);
    let counts = once(&ctx, &mut saved, &project, &Listed::new(), generation, 0, &Long)
        .await
        .unwrap();
    assert_eq!(counts.unwrap().new, 1);
    let first = cursor(&project, "notes/n00");
    assert!(saved.cursors.contains_key(&first) && saved.swept.contains_key(&first));
    // Só o achado descartado pelo teto cita a n32: ela continua pendente.
    let dropped = cursor(&project, "notes/n32");
    assert!(!saved.cursors.contains_key(&dropped) && !saved.swept.contains_key(&dropped));
    assert!(inputs(&store, &saved, &project).unwrap().pending.contains("notes/n32"));
    // Passar do teto não é erro do modelo: não conta para desistir da nota.
    assert!(saved.dropped.is_empty());
}

#[tokio::test]
async fn dream_private_generation_invalidates_work_even_after_switching_back() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let initial = settings::read(dir).unwrap();
    let active = settings::set(dir, true).unwrap();
    assert!(
        crate::dream::native_guard(dir, Some(initial.generation))
            .await
            .is_err()
    );
    settings::set(dir, false).unwrap();
    assert!(
        crate::dream::native_guard(dir, Some(initial.generation))
            .await
            .is_err()
    );
    assert!(with_store(dir, active.generation, "invalid", false, |_| Ok(())).is_err());
}

#[tokio::test]
async fn dream_private_rejects_a_changed_source_without_advancing_the_cursor() {
    struct EditingModel(Store);
    impl Model for EditingModel {
        fn call<'a>(&'a self, _: Call<'a>) -> BoxFut<'a, Result<Reply, ModelError>> {
            self.0
                .save(Draft {
                    id: Some("origin".into()),
                    expected_revision: 1,
                    title: "Novo prazo".into(),
                    body: "Três dias.".into(),
                    ..Draft::default()
                })
                .unwrap();
            Box::pin(async {
                Ok(Reply {
                    cost_usd: 0.1,
                    text: r#"[{"kind":"decision","ids":["origin"],"detail":"Prazo anterior."}]"#
                        .into(),
                })
            })
        }
    }
    let _guard = TESTS.lock().await;
    let (_temp, app, paths, generation, project, store) = private_app();
    store
        .save(Draft {
            id: Some("origin".into()),
            title: "Prazo".into(),
            body: "Dois dias.".into(),
            ..Draft::default()
        })
        .unwrap();
    let mut saved = State::default();
    saved.projects.insert(project.clone(), Default::default());
    let config = config();
    let ctx = ctx(&app, &config, &paths, "private-race", generation);
    let model = EditingModel(store);
    assert_eq!(
        once(&ctx, &mut saved, &project, &Listed::new(), generation, 0, &model)
            .await
            .unwrap_err(),
        "dream_memory_changed"
    );
    assert!(saved.cursors.is_empty());
    assert_eq!(model.0.current_notes().unwrap().len(), 1);
    assert_eq!(model.0.get("origin").unwrap().body, "Três dias.");
}

#[tokio::test]
async fn dream_private_applies_the_rest_when_one_source_changed_and_one_item_was_bad() {
    /// Edita a `notes/mudou` e apaga a `notes/sumiu` enquanto "pensa".
    struct EditsAndErrs(Store);
    impl Model for EditsAndErrs {
        fn call<'a>(&'a self, _: Call<'a>) -> BoxFut<'a, Result<Reply, ModelError>> {
            self.0
                .save(Draft {
                    id: Some("notes/mudou".into()),
                    expected_revision: 1,
                    title: "Mudou".into(),
                    body: "Texto novo.".into(),
                    ..Draft::default()
                })
                .unwrap();
            self.0.delete("notes/sumiu", 1).unwrap();
            let text = json!({
                "actions": [
                    {"op":"retire","id":"notes/pronta","reason":"Tarefa encerrada"},
                    {"op":"retire","id":"notes/mudou","reason":"Texto antigo"},
                    {"op":"link","from_id":"notes/vizinha","to_id":"notes/sumiu","reason":"Mesmo assunto"},
                    {"op":"retire","id":"notes/inventada","reason":"Não existe"}
                ],
                "findings": [{"kind":"decision","ids":["notes/livre"],"detail":"Conservar o prazo."}]
            })
            .to_string();
            Box::pin(async move { Ok(Reply { cost_usd: 0.1, text }) })
        }
    }
    let _guard = TESTS.lock().await;
    let (_temp, app, paths, generation, project, store) = private_app();
    for id in ["pronta", "mudou", "vizinha", "sumiu", "livre"] {
        store
            .save(Draft {
                id: Some(format!("notes/{id}")),
                title: id.into(),
                body: format!("Corpo de {id}."),
                ..Draft::default()
            })
            .unwrap();
    }
    let mut saved = State::default();
    saved.projects.insert(project.clone(), Default::default());
    let config = config();
    let ctx = ctx(&app, &config, &paths, "partial-1", generation);
    let model = EditsAndErrs(Store::new(store.path()));
    let counts = once(&ctx, &mut saved, &project, &Listed::new(), generation, 0, &model).await.unwrap().unwrap();
    // A síntese e a nota apagada; a mudada fica como a pessoa deixou.
    assert_eq!(counts, NoteCounts { new: 1, changed: 0, removed: 1 });
    assert!(archived(&store, "notes/pronta"));
    let edited = store.get("notes/mudou").unwrap();
    assert_eq!((edited.body.as_str(), edited.validity), ("Texto novo.", Validity::Current));
    assert_eq!(store.get("notes/vizinha").unwrap().revision, 1);

    let summary = store.current_notes().unwrap().into_iter().find(|n| is_dream_note(&n.id)).unwrap().body;
    assert!(summary.contains("- Apagada — Tarefa encerrada") && summary.contains("Conservar o prazo."), "{summary}");
    // O que não foi feito aparece só como descartado, com a nota e o motivo.
    assert!(!summary.contains("Texto antigo") && !summary.contains("- Ligação"), "{summary}");
    assert!(summary.contains("- Descartada (retire) — cita nota que não está na leitura (`notes/inventada`)"), "{summary}");
    assert!(summary.contains("- Descartada (retire) — a nota mudou ou ficou indisponível durante a revisão (`notes/mudou`)"), "{summary}");

    // As citadas só no descartado voltam na próxima rodada; as revistas, não.
    let pending = inputs(&store, &saved, &project).unwrap().pending;
    assert_eq!(pending.iter().collect::<Vec<_>>(), ["notes/mudou", "notes/vizinha"]);
    assert!(!saved.cursors.contains_key(&cursor(&project, "notes/sumiu")));
    assert_eq!(saved.projects[&project].last_error, None);

    saved.save(&paths.state()).unwrap();
    let (code, undone) = call(&app, "POST", "/api/dream/runs/partial-1/undo", Value::Null).await;
    assert_eq!(code, 200, "{undone}");
    assert_eq!(undone["results"][0]["ok"], true, "{undone}");
    assert_eq!(store.get("notes/pronta").unwrap().validity, Validity::Current);
    assert_eq!(store.get("notes/mudou").unwrap().body, "Texto novo.");
    assert!(load_state(&app).unwrap().cursors.is_empty());
}

/// Responde sempre o mesmo texto.
struct Says<T>(T);
impl<T: AsRef<str> + Send + Sync> Model for Says<T> {
    fn call<'a>(&'a self, _: Call<'a>) -> BoxFut<'a, Result<Reply, ModelError>> {
        Box::pin(async move { Ok(Reply { cost_usd: 0.1, text: self.0.as_ref().to_owned() }) })
    }
}

/// `notes/errada` só aparece numa ação que a conferência recusa.
const ALWAYS_WRONG: &str = r#"{"actions":[{"op":"apagar","id":"notes/errada"}],"findings":[]}"#;

#[tokio::test]
async fn dream_private_a_note_the_model_always_gets_wrong_stops_being_paid_after_three_rounds() {
    let _guard = TESTS.lock().await;
    let (_temp, app, paths, generation, project, store) = private_app();
    let save = |revision: u64, body: &str| {
        store
            .save(Draft {
                id: Some("notes/errada".into()),
                expected_revision: revision,
                title: "Errada".into(),
                body: body.into(),
                ..Draft::default()
            })
            .unwrap()
    };
    save(0, "Corpo.");
    let mut saved = State::default();
    saved.projects.insert(project.clone(), Default::default());
    let config = config();
    let ctx = ctx(&app, &config, &paths, "always-wrong", generation);
    let note = cursor(&project, "notes/errada");
    let model = Says(ALWAYS_WRONG);
    let error = once(&ctx, &mut saved, &project, &Listed::new(), generation, 0, &model).await.unwrap_err();
    assert!(error.starts_with("dream_rejected: "), "{error}");
    assert_eq!(saved.dropped[&note], Drops { revision: 1, rounds: 1 });
    // A noite recusada inteira também mostra o que ficou de fora.
    let refused = &super::super::load_records(&paths, "always-wrong", None).unwrap().0[0];
    assert!(refused.places.is_empty() && refused.dropped[0].contains("notes/errada"), "{:?}", refused.dropped);
    // Editada, a nota é outra: a conta recomeça.
    save(1, "Corpo novo.");
    for rounds in 1..DROP_ROUNDS {
        once(&ctx, &mut saved, &project, &Listed::new(), generation, 0, &model).await.unwrap_err();
        assert_eq!(saved.dropped[&note], Drops { revision: 2, rounds });
        assert!(!saved.cursors.contains_key(&note));
    }
    let counts = once(&ctx, &mut saved, &project, &Listed::new(), generation, 0, &model).await.unwrap().unwrap();
    assert_eq!(counts.new, 0);
    assert_eq!(saved.cursors[&note], 2);
    assert!(saved.dropped.is_empty());
    // Nenhuma noite deixou nota de revisão, e o motivo ficou no registro da rodada.
    assert_eq!(store.current_notes().unwrap().len(), 1);
    let record = &super::super::load_records(&paths, "always-wrong", None).unwrap().0[0];
    assert!(record.places.is_empty() && record.dropped[0].contains("notes/errada"), "{:?}", record.dropped);
    assert_eq!(record.dropped_before[&note], Some(Drops { revision: 2, rounds: DROP_ROUNDS - 1 }));
    // E a noite seguinte não chama o modelo.
    assert!(once(&ctx, &mut saved, &project, &Listed::new(), generation, 0, &model).await.unwrap().is_none());
}

#[test]
fn dream_private_a_refused_reply_that_names_no_read_note_counts_for_the_whole_batch() {
    let source = |revision| Source { revision, title: "Nota".into(), body: "Corpo.".into(), kind: "note".into(), ..Source::default() };
    let sources = BTreeMap::from([("notes/a".to_owned(), source(1)), ("notes/b".to_owned(), source(2))]);
    let refused = || {
        let mut analysis = Analysis::default();
        analysis.refused = Some("nenhum item serve".into());
        analysis
    };
    let mut state = State::default();
    for rounds in 1..DROP_ROUNDS {
        let mut analysis = refused();
        let (drops, given_up) = count_drops(&state, "p", &sources, &BTreeSet::new(), &mut analysis);
        assert!(given_up.is_empty() && analysis.refused.is_some());
        keep_drops(&mut state, drops);
        assert_eq!(state.dropped[&cursor("p", "notes/b")], Drops { revision: 2, rounds });
    }
    // A nota que chegou depois não vira lida na primeira falha dela.
    let mut later = sources;
    later.insert("notes/c".to_owned(), source(1));
    let mut analysis = refused();
    let (drops, given_up) = count_drops(&state, "p", &later, &BTreeSet::new(), &mut analysis);
    assert_eq!(given_up, ["notes/a", "notes/b"]);
    assert!(analysis.refused.is_none());
    assert_eq!(analysis.cut, BTreeSet::from(["notes/c".to_owned()]));
    keep_drops(&mut state, drops);
    assert_eq!(state.dropped, BTreeMap::from([(cursor("p", "notes/c"), Drops { revision: 1, rounds: 1 })]));
}

#[tokio::test]
async fn dream_private_undo_gives_the_dropped_count_back_with_the_cursors() {
    let _guard = TESTS.lock().await;
    let (_temp, app, paths, generation, project, store) = private_app();
    for id in ["errada", "pronta"] {
        store
            .save(Draft { id: Some(format!("notes/{id}")), title: id.into(), body: format!("Corpo de {id}."), ..Draft::default() })
            .unwrap();
    }
    let note = cursor(&project, "notes/errada");
    let before = Drops { revision: 1, rounds: DROP_ROUNDS - 1 };
    let mut saved = State::default();
    saved.projects.insert(project.clone(), ProjectState { criteria_version: CRITERIA_VERSION, ..Default::default() });
    saved.dropped.insert(note.clone(), before);
    let config = config();
    let ctx = ctx(&app, &config, &paths, "gave-up", generation);
    let model = Says(
        r#"{"actions":[{"op":"apagar","id":"notes/errada"},{"op":"retire","id":"notes/pronta","reason":"Encerrada"}],"findings":[]}"#,
    );
    once(&ctx, &mut saved, &project, &Listed::new(), generation, 0, &model).await.unwrap().unwrap();
    assert!(saved.cursors.contains_key(&note) && saved.dropped.is_empty());
    saved.save(&paths.state()).unwrap();
    let (code, undone) = call(&app, "POST", "/api/dream/runs/gave-up/undo", Value::Null).await;
    assert_eq!(code, 200, "{undone}");
    let after = load_state(&app).unwrap();
    assert!(after.cursors.is_empty());
    assert_eq!(after.dropped, BTreeMap::from([(note, before)]));
}

/// Lê e não propõe nada.
const NOTHING: &str = r#"{"actions":[],"findings":[]}"#;

#[tokio::test]
async fn dream_private_new_criteria_reread_the_marked_notes_night_by_night_and_then_stop() {
    let _guard = TESTS.lock().await;
    let (_temp, app, paths, generation, project, store) = private_app();
    let mut marks: BTreeMap<String, usize> = BTreeMap::new();
    for n in 0..40 {
        let id = format!("notes/antiga-{n:02}");
        marks.insert(cursor(&project, &id), 1);
        store
            .save(Draft { id: Some(id), title: format!("Assunto antigo {n}"), body: "x".repeat(20 * 1024), ..Draft::default() })
            .unwrap();
    }
    let mut swept = marks.clone();
    // Marca de outro projeto fica como está.
    swept.insert(cursor(&format!("memory:{}", "b".repeat(64)), "notes/x"), 7);
    // Estado gravado antes da versão dos critérios: tudo lido e nada pendente.
    let mut saved: State = serde_json::from_value(json!({
        "projects": {(project.clone()): {"enabled": true}},
        "cursors": marks,
        "swept": swept,
        "dropped": {(cursor(&project, "notes/antiga-00")): {"revision": 1, "rounds": 2}},
    }))
    .unwrap();
    let config = config();
    let ctx = ctx(&app, &config, &paths, "new-criteria", generation);
    let model = Says(NOTHING);
    let (mut nights, mut read) = (0, 0);
    while once(&ctx, &mut saved, &project, &Listed::new(), generation, 0, &model).await.unwrap().is_some() {
        nights += 1;
        let now = saved.swept.keys().filter(|key| marks.contains_key(*key)).count();
        assert!(now > read, "a noite {nights} não avançou");
        read = now;
    }
    // O teto da rodada vale: a releitura leva várias noites, alcança todas e acaba.
    assert!(nights > 1);
    assert_eq!(saved.swept, swept);
    assert!(saved.dropped.is_empty());
    let entry = &saved.projects[&project];
    assert_eq!((entry.criteria_version, entry.sweep.as_deref()), (CRITERIA_VERSION, None));
    assert!(once(&ctx, &mut saved, &project, &Listed::new(), generation, 0, &model).await.unwrap().is_none());
}

#[tokio::test]
async fn dream_private_a_run_from_before_the_new_criteria_is_still_undoable() {
    let _guard = TESTS.lock().await;
    let (_temp, app, paths, generation, project, store) = private_app();
    store
        .save(Draft { id: Some("origin".into()), title: "Prazo".into(), body: "Dois dias.".into(), ..Draft::default() })
        .unwrap();
    let mut saved = State::default();
    saved.projects.insert(project.clone(), ProjectState { criteria_version: CRITERIA_VERSION, ..Default::default() });
    saved.dropped.insert(cursor(&project, "origin"), Drops { revision: 1, rounds: 2 });
    let config = config();
    let old = ctx(&app, &config, &paths, "old-criteria", generation);
    let new = Ctx { run_id: "new-criteria", ..old };
    once(&old, &mut saved, &project, &Listed::new(), generation, 0, &Says(REVIEW)).await.unwrap().unwrap();
    // A rodada acima passa a ser a de um critério anterior.
    saved.projects.get_mut(&project).unwrap().criteria_version = 0;
    let mut record = super::super::load_records(&paths, "old-criteria", None).unwrap().0.remove(0);
    assert_eq!((record.criteria_version, record.dropped_before.len()), (CRITERIA_VERSION, 1));
    record.criteria_version = 0;
    super::super::save_record(&paths, &record).unwrap();
    assert!(once(&new, &mut saved, &project, &Listed::new(), generation, 0, &Says(NOTHING)).await.unwrap().is_some());
    saved.save(&paths.state()).unwrap();

    let (code, undone) = call(&app, "POST", "/api/dream/runs/old-criteria/undo", Value::Null).await;
    assert_eq!(code, 200, "{undone}");
    assert_eq!(undone["results"][0]["ok"], true, "{undone}");
    let mut after = load_state(&app).unwrap();
    assert!(after.cursors.is_empty() && after.swept.is_empty());
    // A recusa contada com o critério anterior não volta.
    assert!(after.dropped.is_empty());
    assert_eq!(after.projects[&project].criteria_version, CRITERIA_VERSION);
    // O que foi desfeito é relido uma vez, e a faxina para de novo.
    assert!(once(&new, &mut after, &project, &Listed::new(), generation, 0, &Says(NOTHING)).await.unwrap().is_some());
    assert!(once(&new, &mut after, &project, &Listed::new(), generation, 0, &Says(NOTHING)).await.unwrap().is_none());
}

/// Saiu da busca e do mapa, e o Desfazer ainda a alcança.
fn archived(store: &Store, id: &str) -> bool {
    store.get(id).unwrap().validity == Validity::Superseded
}

#[tokio::test]
async fn dream_private_trims_one_note_records_the_retired_one_and_undoes_both() {
    let _guard = TESTS.lock().await;
    let (_temp, app, paths, generation, project, store) = private_app();
    for (id, body) in [("mista", "Regra útil. Falta o build."), ("encerrada", "Entregue.")] {
        store
            .save(Draft { id: Some(format!("notes/{id}")), title: id.into(), body: body.into(), ..Draft::default() })
            .unwrap();
    }
    let mut saved = State::default();
    saved.projects.insert(project.clone(), Default::default());
    let config = config();
    let ctx = ctx(&app, &config, &paths, "trim-check", generation);
    let model = Says(
        r#"{"actions":[
            {"op":"merge","keep_id":"notes/mista","absorb_ids":[],"title":"mista","body":"Regra útil."},
            {"op":"retire","id":"notes/encerrada","reason":"Encerrada"}
        ],"findings":[]}"#,
    );
    let counts = once(&ctx, &mut saved, &project, &Listed::new(), generation, 0, &model).await.unwrap().unwrap();
    assert_eq!((counts.changed, counts.removed), (1, 1));
    saved.save(&paths.state()).unwrap();
    let trimmed = store.get("notes/mista").unwrap();
    assert_eq!((trimmed.body.as_str(), trimmed.validity), ("Regra útil.", Validity::Current));

    // O histórico conta como o andamento, e o detalhe diz qual saiu.
    let (_, runs) = call(&app, "GET", "/api/dream/runs", Value::Null).await;
    assert_eq!((&runs["runs"][0]["notes"]["changed"], &runs["runs"][0]["notes"]["removed"]), (&json!(1), &json!(1)), "{runs}");
    let (_, detail) = call(&app, "GET", "/api/dream/runs/trim-check", Value::Null).await;
    let place = &detail["projects"][0]["places"][0];
    assert_eq!(place["retired"], json!(["notes/encerrada"]), "{detail}");
    assert_eq!(place["before"]["notes/mista"], "Regra útil. Falta o build.");

    let (code, undone) = call(&app, "POST", "/api/dream/runs/trim-check/undo", Value::Null).await;
    assert_eq!((code, &undone["results"][0]["ok"]), (200, &json!(true)), "{undone}");
    assert_eq!(store.get("notes/mista").unwrap().body, "Regra útil. Falta o build.");
    let back = store.get("notes/encerrada").unwrap();
    assert_eq!((back.body.as_str(), back.validity), ("Entregue.", Validity::Current));
}

#[tokio::test]
async fn dream_private_a_layer_that_does_not_open_loses_only_what_would_go_to_it() {
    let _guard = TESTS.lock().await;
    let (_temp, app, paths, generation, project, store) = private_app();
    for id in ["regra", "vizinha"] {
        store
            .save(Draft { id: Some(format!("notes/{id}")), title: id.into(), body: format!("Corpo de {id}."), ..Draft::default() })
            .unwrap();
    }
    let broken = layer::open(&app.hangar_dir.join("memory"), Layer::Personal).unwrap();
    std::fs::create_dir_all(broken.path()).unwrap();
    std::fs::write(broken.path().join(".hangar"), "no lugar da pasta").unwrap();
    let mut saved = State::default();
    saved.projects.insert(project.clone(), Default::default());
    let config = config();
    let ctx = ctx(&app, &config, &paths, "closed-layer", generation);
    let model = Says(
        r#"{"actions":[
            {"op":"elevate","id":"notes/regra","layer":"pessoal"},
            {"op":"link","from_id":"notes/vizinha","to_id":"notes/regra","reason":"Mesmo assunto"}
        ],"findings":[]}"#,
    );
    let counts = once(&ctx, &mut saved, &project, &Listed::new(), generation, 0, &model).await.unwrap().unwrap();
    assert_eq!((counts.new, counts.changed), (1, 1));
    assert!(store.get("notes/vizinha").unwrap().links.contains(&"notes/regra".to_owned()));
    assert_eq!(store.get("notes/regra").unwrap().validity, Validity::Current);
}

#[test]
fn dream_private_an_unreadable_note_only_takes_its_own_id() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store.save(Draft { title: "Outra".into(), body: "Corpo.".into(), ..Draft::default() }).unwrap();
    let taken = store.path().join("decisions/prazo.md");
    std::fs::create_dir_all(taken.parent().unwrap()).unwrap();
    std::fs::write(&taken, "sem cabeçalho").unwrap();
    assert_eq!(free_id(&store, Kind::Decision, "prazo"), "decisions/prazo-2");
    assert_eq!(std::fs::read_to_string(&taken).unwrap(), "sem cabeçalho");
}

#[tokio::test]
async fn memory_replication_preserves_the_review_without_feeding_it_back_into_dream() {
    let _guard = TESTS.lock().await;
    let (root, app, paths, generation, project, origin) = private_app();
    let destination = Store::new(&root.path().join("notebook"));
    let mut saved = State::default();
    saved.projects.insert(project.clone(), Default::default());
    let config = config();
    let ctx = ctx(&app, &config, &paths, "private-sync", generation);
    let draft = Draft {
        id: Some("origin".into()),
        title: "Prazo".into(),
        body: "Um dia".into(),
        kind: Kind::Decision,
        ..Draft::default()
    };
    origin.save(draft.clone()).unwrap();
    origin
        .save(Draft {
            expected_revision: 1,
            body: "Dois dias em /home/exemplo/src".into(),
            ..draft.clone()
        })
        .unwrap();
    let counts = once(&ctx, &mut saved, &project, &Listed::new(), generation, 0, &Says(REVIEW))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(counts.new, 1);
    saved.save(&paths.state()).unwrap();
    let copy = replica::batch(&origin, &replica::Cursor::default(), 180 * 1024).unwrap();
    let channel = "f".repeat(64);
    let end = replica::apply(&destination, &channel, copy.clone()).unwrap();
    replica::apply(&destination, &channel, copy.clone()).unwrap();
    let foreign = State::default();
    let notebook = "memory:outro";
    assert_eq!(destination.get("origin").unwrap().revision, 1);
    assert_eq!(destination.current_notes().unwrap().len(), 2);
    let candidates = inputs(&destination, &foreign, notebook).unwrap();
    assert_eq!(candidates.notes.len(), 1);
    assert_eq!(candidates.notes[0].id, "origin");
    assert!(candidates.pending.is_empty());
    assert!(select(&destination, candidates, None).unwrap().sources.is_empty());

    let edited = Store::new(&root.path().join("outro"));
    replica::apply(&edited, &channel, copy).unwrap();
    edited
        .save(Draft {
            expected_revision: 1,
            body: "Prazo alterado".into(),
            ..draft
        })
        .unwrap();
    let picked = select(&edited, inputs(&edited, &foreign, notebook).unwrap(), None).unwrap();
    assert_eq!(picked.sources["origin"].body, "Prazo alterado");

    let (status, result) = call(
        &app,
        "POST",
        "/api/dream/runs/private-sync/undo",
        Value::Null,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(result["results"][0]["ok"], true);
    let undo = replica::batch(&origin, &end, 180 * 1024).unwrap();
    replica::apply(&destination, &channel, undo).unwrap();
    let picked = select(&destination, inputs(&destination, &foreign, notebook).unwrap(), None).unwrap();
    assert_eq!(picked.sources.len(), 1);
    assert!(picked.pending.contains("origin"));
}

#[test]
fn dream_private_uses_only_bounded_review_metadata_and_drops_it_on_manual_edit() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let source = store
        .save(Draft {
            title: "Nota".into(),
            body: "Fonte".into(),
            ..Draft::default()
        })
        .unwrap();
    let version = replica::version_hash(&source).unwrap();
    let review = Draft {
        id: Some("dream-resumo".into()),
        title: "Revisão".into(),
        body: "Conservar o prazo.".into(),
        kind: Kind::Summary,
        evidence: Some("Sonho 12".into()),
        ..Draft::default()
    };
    let mut versions: Vec<_> = (0..REVIEW_SOURCES).map(|n| format!("{n:064x}")).collect();
    versions.push(version.clone());
    assert!(matches!(
        store.save_review(review.clone(), versions),
        Err(Error::Invalid)
    ));
    assert!(matches!(
        store.save_review(review.clone(), vec!["inválido".into()]),
        Err(Error::Invalid)
    ));
    store
        .save_review(review.clone(), vec![version.clone()])
        .unwrap();
    let state = State::default();
    assert!(inputs(&store, &state, "p").unwrap().pending.is_empty());
    store
        .save(Draft {
            expected_revision: 1,
            pinned: true,
            ..review.clone()
        })
        .unwrap();
    assert!(inputs(&store, &state, "p").unwrap().pending.is_empty());
    store
        .save(Draft {
            expected_revision: 2,
            pinned: true,
            evidence: Some(format!("Sonho 12 {version}")),
            ..review
        })
        .unwrap();
    assert!(
        store
            .get("dream-resumo")
            .unwrap()
            .reviewed_versions()
            .is_empty()
    );
    assert!(
        inputs(&store, &state, "p")
            .unwrap()
            .pending
            .contains(&source.id)
    );
}

#[tokio::test]
async fn dream_private_consolidates_inbox_merges_links_shows_real_name_and_undoes() {
    let model = Says(
        json!({
            "actions": [
                {
                    "op": "promote",
                    "source_id": "inbox/ideia-cache",
                    "target_kind": "decision",
                    "topic": "cache-local",
                    "title": "Usar cache local",
                    "body": "Manter cache local com invalidação por mtime."
                },
                {
                    "op": "merge",
                    "keep_id": "solutions/probe-k8s",
                    "absorb_ids": ["notes/probe-duplicada"],
                    "title": "StartupProbe de 90s no Kubernetes",
                    "body": "Configurar startupProbe com 90s para o worker PDF."
                },
                {
                    "op": "link",
                    "from_id": "solutions/probe-k8s",
                    "to_id": "decisions/fixada",
                    "reason": "Regra operacional relacionada"
                }
            ],
            "findings": []
        })
        .to_string(),
    );

    let _guard = TESTS.lock().await;
    let temp = tempfile::tempdir().unwrap();
    let app = state(temp.path());
    let paths = Paths::of(&app);
    let config = config();
    config.save(&paths.config()).unwrap();
    let generation = settings::set(&app.hangar_dir, true).unwrap().generation;

    let repo = temp.path().join("hangar-dev");
    std::fs::create_dir_all(&repo).unwrap();
    let memory_root = app.hangar_dir.join("memory");
    let key = hangar_memory::project::resolve(&memory_root, &repo).unwrap();
    let project = format!("memory:{key}");
    let store = hangar_memory::project::open_store(&memory_root, &key, Some(&repo)).unwrap();

    store
        .save(Draft {
            id: Some("decisions/fixada".into()),
            title: "Nunca mexer em prod".into(),
            body: "Não alterar produção sem pedido.".into(),
            kind: Kind::Decision,
            pinned: true,
            ..Draft::default()
        })
        .unwrap();
    store
        .save(Draft {
            id: Some("solutions/probe-k8s".into()),
            title: "Probe k8s".into(),
            body: "Aumentar startupProbe.".into(),
            kind: Kind::Solution,
            ..Draft::default()
        })
        .unwrap();
    store
        .save(Draft {
            id: Some("notes/probe-duplicada".into()),
            title: "Probe duplicada".into(),
            body: "Worker PDF precisa de 90s.".into(),
            kind: Kind::Note,
            ..Draft::default()
        })
        .unwrap();
    // Arquivo solto em inbox/ é ingerido automaticamente pelo Sonho antes da consolidação.
    std::fs::create_dir_all(store.path().join("inbox")).unwrap();
    std::fs::write(
        store.path().join("inbox/ideia-cache.md"),
        "# Ideia cache\n\nUsar cache local por mtime.\n",
    )
    .unwrap();

    // Status do Sonho exibe o nome real do projeto (`hangar-dev`) em vez de `Projeto <hash>`.
    let (status_code, status_json) = call(&app, "GET", "/api/dream/status", Value::Null).await;
    assert_eq!(status_code, 200);
    assert_eq!(status_json["projects"][0]["name"], "hangar-dev");

    let mut saved = State::default();
    saved.projects.insert(project.clone(), Default::default());
    let ctx = ctx(&app, &config, &paths, "consolidate-1", generation);
    let counts = once(&ctx, &mut saved, &project, &Listed::new(), generation, 0, &model)
        .await
        .unwrap()
        .unwrap();
    saved.save(&paths.state()).unwrap();
    // 2 novas (decisions/cache-local + sessions/dream-...), 2 edições (merge keep, link) e 2 que saíram
    // (inbox promovida, merge absorb).
    assert_eq!(counts, NoteCounts { new: 2, changed: 2, removed: 2 });

    // Verifica resultado consolidado no OKF.
    let promoted = store.get("decisions/cache-local").unwrap();
    assert_eq!(promoted.kind, Kind::Decision);
    assert!(archived(&store, "inbox/ideia-cache"));
    assert!(archived(&store, "notes/probe-duplicada"));
    let merged = store.get("solutions/probe-k8s").unwrap();
    assert!(merged.body.contains("90s"));
    assert!(merged.links.contains(&"decisions/fixada".to_owned()));

    // Undo reverte todas as ações e restaura notas anteriores intactas.
    let (undo_status, undo_json) = call(
        &app,
        "POST",
        "/api/dream/runs/consolidate-1/undo",
        Value::Null,
    )
    .await;
    assert_eq!(undo_status, 200, "{undo_json}");
    assert_eq!(undo_json["results"][0]["ok"], true);
    assert!(store.get("decisions/cache-local").is_err());
    assert!(store.get("inbox/ideia-cache").unwrap().body.contains("cache local por mtime"));
    assert_eq!(store.get("notes/probe-duplicada").unwrap().body, "Worker PDF precisa de 90s.");
    assert_eq!(store.get("solutions/probe-k8s").unwrap().body, "Aumentar startupProbe.");
}

#[tokio::test]
async fn dream_private_promotion_never_overwrites_and_detail_hides_forgotten_notes() {
    let model = Says(
        json!({
            "actions": [{
                "op": "promote",
                "source_id": "inbox/ideia-cache",
                "target_kind": "decision",
                "topic": "cache-local",
                "title": "Usar cache local",
                "body": "Manter cache local com invalidação por mtime."
            }],
            "findings": []
        })
        .to_string(),
    );

    let _guard = TESTS.lock().await;
    let (_temp, app, paths, generation, project, store) = private_app();
    store
        .save(Draft {
            id: Some("decisions/cache-local".into()),
            title: "Cache antigo".into(),
            body: "Sem cache.".into(),
            kind: Kind::Decision,
            ..Draft::default()
        })
        .unwrap();
    std::fs::create_dir_all(store.path().join("inbox")).unwrap();
    std::fs::write(
        store.path().join("inbox/ideia-cache.md"),
        "# Ideia cache\n\nSegredo da inbox.\n",
    )
    .unwrap();
    let mut saved = State::default();
    saved.projects.insert(project.clone(), Default::default());
    let config = config();
    let ctx = ctx(&app, &config, &paths, "promote-1", generation);
    let counts = once(&ctx, &mut saved, &project, &Listed::new(), generation, 0, &model)
        .await
        .unwrap()
        .unwrap();
    saved.save(&paths.state()).unwrap();
    assert_eq!(counts.new, 2);
    // O ID ocupado ganha sufixo: a decisão que já existia continua intacta.
    assert_eq!(store.get("decisions/cache-local").unwrap().body, "Sem cache.");
    assert!(
        store
            .get("decisions/cache-local-2")
            .unwrap()
            .body
            .contains("invalidação por mtime")
    );

    // O que o Sonho apagou aparece no detalhe; o que a pessoa esqueceu depois, não.
    store.delete("decisions/cache-local-2", 1).unwrap();
    let (status, detail) = call(&app, "GET", "/api/dream/runs/promote-1", Value::Null).await;
    assert_eq!(status, 200, "{detail}");
    let place = &detail["projects"][0]["places"][0];
    assert!(place["before"]["inbox/ideia-cache"].as_str().unwrap().contains("Segredo da inbox"), "{detail}");
    assert!(!detail.to_string().contains("Manter cache local com invalidação"), "{detail}");
}

#[test]
fn dream_private_promotion_reuses_only_a_dream_revision_the_model_read() {
    let promote = [ConsolidationAction::Promote {
        source_id: "inbox/ideia".into(),
        target_kind: "decision".into(),
        topic: "cache-local".into(),
        title: "Usar cache local".into(),
        body: "Manter cache local com invalidação por mtime.".into(),
    }];
    // (destino lido pelo modelo, destino corrigido na tela, versão anterior dele ilegível, promoção
    // reaproveita o destino)
    for (read, corrected, broken, reused) in
        [(false, false, false, false), (true, false, false, true), (true, true, false, false), (true, true, true, false)]
    {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let inbox = store
            .save(Draft {
                id: Some("inbox/ideia".into()),
                title: "Ideia".into(),
                body: "Cache local.".into(),
                kind: Kind::Inbox,
                ..Draft::default()
            })
            .unwrap();
        let written = Draft {
            id: Some("decisions/cache-local".into()),
            title: "Cache".into(),
            body: "Escrita pelo Sonho.".into(),
            kind: Kind::Decision,
            evidence: Some("Sonho antigo".into()),
            ..Draft::default()
        };
        let mut target = store.save(written.clone()).unwrap();
        if corrected {
            // A correção pela tela preserva a evidência da nota.
            target = store
                .save(Draft {
                    expected_revision: target.revision,
                    body: "Corrigida à mão.".into(),
                    ..written
                })
                .unwrap();
        }
        if broken {
            std::fs::write(dir.path().join(".git/refs/hangar/notes/decisions/cache-local/rev/1"), "1".repeat(40)).unwrap();
        }
        let mut sources = BTreeMap::from([(inbox.id.clone(), source_of(&inbox))]);
        if read {
            sources.insert(target.id.clone(), source_of(&target));
        }
        let mut live: BTreeMap<String, Note> = [inbox, target.clone()]
            .into_iter()
            .map(|note| (note.id.clone(), note))
            .collect();
        let mut change = super::super::place("local", "p", None, BTreeMap::new());
        apply_actions(
            &store,
            &promote,
            &sources,
            "Sonho novo",
            &mut live,
            &mut change,
            &mut layers_at(store.path()),
            &mut NoteCounts::default(),
            &mut BTreeMap::new(),
            &mut BTreeMap::new(),
            &mut |_, _| Ok(()),
        )
        .unwrap();
        let kept = store.get("decisions/cache-local").unwrap();
        if reused {
            assert!(kept.body.contains("invalidação por mtime"));
            assert!(store.get("decisions/cache-local-2").is_err());
        } else {
            assert_eq!(kept.body, target.body);
            assert!(
                store
                    .get("decisions/cache-local-2")
                    .unwrap()
                    .body
                    .contains("invalidação por mtime")
            );
        }
    }
}

#[test]
fn dream_private_promotes_a_source_that_fills_the_store_limit() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let inbox = store
        .save(Draft {
            id: Some("inbox/longa".into()),
            title: "Longa".into(),
            body: "a".repeat(NOTE_BODY_BYTES),
            kind: Kind::Inbox,
            ..Draft::default()
        })
        .unwrap();
    let sources = BTreeMap::from([(inbox.id.clone(), source_of(&inbox))]);
    let mut live = BTreeMap::from([(inbox.id.clone(), inbox.clone())]);
    let mut change = super::super::place("local", "p", None, BTreeMap::new());
    let mut counts = NoteCounts::default();
    let refused = apply_actions(
        &store,
        &[ConsolidationAction::Promote {
            source_id: inbox.id.clone(),
            target_kind: "note".into(),
            topic: "longa".into(),
            title: "Longa".into(),
            body: "Resumo.".into(),
        }],
        &sources,
        "Sonho teto",
        &mut live,
        &mut change,
        &mut layers_at(store.path()),
        &mut counts,
        &mut BTreeMap::new(),
        &mut BTreeMap::new(),
        &mut |_, _| Ok(()),
    )
    .unwrap();
    // A fonte sai inteira, sem anotação que precise caber nela.
    assert!(refused.is_empty());
    assert_eq!(counts, NoteCounts { new: 1, changed: 0, removed: 1 });
    assert_eq!(store.get(&slug_id(Kind::Note, "longa", None)).unwrap().body, "Resumo.");
    assert!(archived(&store, "inbox/longa"));
}

#[test]
fn dream_private_keeps_the_undo_reference_when_a_failed_write_cannot_be_reread() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let note = store
        .save(Draft {
            id: Some("notes/a".into()),
            title: "A".into(),
            body: "Antes.".into(),
            kind: Kind::Note,
            ..Draft::default()
        })
        .unwrap();
    let draft = |expected_revision| Draft {
        id: Some(note.id.clone()),
        expected_revision,
        title: "A".into(),
        body: "Depois.".into(),
        kind: Kind::Note,
        evidence: Some("Sonho incerto".into()),
        ..Draft::default()
    };
    let mut change = super::super::place("local", "p", None, BTreeMap::new());
    // A releitura mostra que a revisão não saiu: nada entra no registro.
    assert!(save_recorded(&store, &mut change, Some(&note), draft(5)).is_err());
    assert!(change.after.is_empty() && change.before.is_empty());

    // Sem releitura possível, a revisão pode sair na recuperação: o Desfazer precisa alcançá-la.
    let blocked = dir.path().join("arquivo");
    std::fs::write(&blocked, "").unwrap();
    let unreadable = Store::new(&blocked);
    let saved = save_recorded(
        &unreadable,
        &mut change,
        Some(&note),
        draft(note.revision),
    );
    assert!(saved.is_err());
    assert_eq!(change.after.get("notes/a").map(String::as_str), Some("v2?"));
    assert!(change.before.contains_key("notes/a"));
}

#[tokio::test]
async fn dream_private_empty_review_keeps_the_previous_run_undoable() {
    let _guard = TESTS.lock().await;
    let (_temp, app, paths, generation, project, store) = private_app();
    store
        .save(Draft {
            id: Some("origin".into()),
            title: "Prazo".into(),
            body: "Dois dias.".into(),
            pinned: true,
            ..Draft::default()
        })
        .unwrap();
    let mut saved = State::default();
    saved.projects.insert(project.clone(), Default::default());
    let config = config();
    let first = ctx(&app, &config, &paths, "changed-1", generation);
    let second = Ctx {
        run_id: "empty-2",
        ..first
    };
    assert_eq!(
        once(&first, &mut saved, &project, &Listed::new(), generation, 0, &Says(REVIEW))
            .await
            .unwrap()
            .unwrap()
            .new,
        1
    );
    store
        .save(Draft {
            id: Some("outra".into()),
            title: "Outra".into(),
            body: "Nova.".into(),
            ..Draft::default()
        })
        .unwrap();
    // A segunda rodada lê a nota nova e não muda nada: o Desfazer continua na primeira.
    assert_eq!(
        once(&second, &mut saved, &project, &Listed::new(), generation, 0, &Says(NOTHING))
            .await
            .unwrap()
            .unwrap(),
        NoteCounts::default()
    );
    assert!(saved.cursors.contains_key(&cursor(&project, "outra")));
    assert_eq!(
        saved.projects[&project].last_run_id.as_deref(),
        Some("changed-1")
    );
    saved.save(&paths.state()).unwrap();
    let (status, result) = call(&app, "POST", "/api/dream/runs/changed-1/undo", Value::Null).await;
    assert_eq!(status, 200, "{result}");
    assert_eq!(result["results"][0]["ok"], true, "{result}");
}

#[test]
fn dream_private_undo_resumes_after_restoring_an_intermediate_revision() {
    let dir = tempfile::tempdir().unwrap();
    let generation = settings::set(dir.path(), true).unwrap().generation;
    let key = "b".repeat(64);
    let project = format!("memory:{key}");
    let store = Store::new(&dir.path().join("memory/private").join(key));
    let run_id = "incerto-1";
    let evidence = format!("Sonho {run_id}");
    let original = Draft {
        id: Some("notes/a".into()),
        title: "A".into(),
        body: "Antes.".into(),
        kind: Kind::Note,
        ..Draft::default()
    };
    store.save(original.clone()).unwrap();
    // A rodada publicou v2; a gravação seguinte ficou incerta e o registro guardou `v3?`.
    store
        .save(Draft {
            expected_revision: 1,
            body: "Do Sonho.".into(),
            evidence: Some(evidence.clone()),
            ..original.clone()
        })
        .unwrap();
    store
        .save(Draft {
            id: Some("notes/b".into()),
            title: "B".into(),
            body: "Criada pelo Sonho.".into(),
            kind: Kind::Note,
            evidence: Some(evidence.clone()),
            ..Draft::default()
        })
        .unwrap();
    let mut change = super::super::place("local", &project, None, BTreeMap::new());
    change.after.insert("notes/a".into(), "v3?".into());
    change.after.insert("notes/b".into(), "v1".into());
    change.before.insert(
        "notes/a".into(),
        serde_json::to_string(&UndoSnapshot {
            expected_after_revision: 3,
            before_revision: 1,
        })
        .unwrap(),
    );
    change.written = true;
    let record = RunRecord {
        run_id: run_id.into(),
        project: project.clone(),
        at: chrono::DateTime::UNIX_EPOCH,
        cost_usd: 0.0,
        places: vec![change],
        cursors_before: Default::default(),
        last_dream_before: None,
        deferred_before: Default::default(),
        swept: Vec::new(),
        dropped_before: Default::default(),
        dropped: Vec::new(),
        criteria_version: CRITERIA_VERSION,
    };
    let mut saved = State::default();
    saved.projects.entry(project.clone()).or_default().last_run_id = Some(run_id.into());

    // Um Desfazer interrompido já devolveu `notes/a` sobre a v2, ocupando a v3 incerta.
    store
        .save(Draft {
            expected_revision: 2,
            ..original
        })
        .unwrap();
    let mut shown = record.clone();
    show_review(dir.path(), generation, &mut shown);
    // A v3 é a restauração, não a gravação da rodada: o detalhe não a mostra como resultado.
    assert!(!shown.places[0].after.contains_key("notes/a"));
    assert!(shown.places[0].after.contains_key("notes/b"));

    undo(dir.path(), generation, &record, &saved).unwrap();
    let restored = store.get("notes/a").unwrap();
    assert_eq!((restored.revision, restored.body.as_str()), (3, "Antes."));
    assert!(store.get("notes/b").is_err());
}

#[test]
fn dream_private_merge_keeps_links_added_earlier_in_the_batch() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let note = |id: &str, title: &str| {
        store
            .save(Draft {
                id: Some(id.into()),
                title: title.into(),
                body: "Corpo.".into(),
                kind: Kind::Note,
                ..Draft::default()
            })
            .unwrap()
    };
    let mut live: BTreeMap<String, Note> = [note("notes/a", "A"), note("notes/b", "Regra [2026]"), note("notes/c", "C")]
        .into_iter()
        .map(|n| (n.id.clone(), n))
        .collect();
    let mut change = super::super::place("local", "p", None, BTreeMap::new());
    apply_actions(
        &store,
        &[
            ConsolidationAction::Link {
                from_id: "notes/a".into(),
                to_id: "notes/b".into(),
                reason: "Mesmo assunto".into(),
            },
            ConsolidationAction::Merge {
                keep_id: "notes/a".into(),
                absorb_ids: vec!["notes/c".into()],
                title: "A".into(),
                body: "A e C.".into(),
            },
        ],
        &BTreeMap::new(),
        "Sonho links",
        &mut live,
        &mut change,
        &mut layers_at(store.path()),
        &mut NoteCounts::default(),
        &mut BTreeMap::new(),
        &mut BTreeMap::new(),
        &mut |_, _| Ok(()),
    )
    .unwrap();
    // O corpo da mesclagem não repetia o link: ele volta, com rótulo que o Store reconhece.
    let merged = store.get("notes/a").unwrap();
    assert!(merged.body.starts_with("A e C."));
    assert!(merged.body.contains("Relacionado: [Regra 2026](./b.md)"));
    assert!(merged.links.contains(&"notes/b".to_owned()));
}

#[tokio::test]
async fn dream_private_elevates_to_the_layers_links_the_catalog_and_undoes_every_store() {
    let elevate = |id: &str, layer: &str, topic: Option<&str>| {
        json!({"op":"elevate","id":id,"layer":layer,"topic":topic})
    };
    let model = Says(
        json!({
            "actions": [
                elevate("decisions/emojis", "pessoal", None),
                elevate("notes/xwin", "conhecimento", Some("rust")),
                elevate("notes/sem-tema", "conhecimento", None),
                elevate("notes/repetida", "pessoal", None),
                {"op":"link","from_id":"solutions/k","to_id":"pessoal:decisions/regra-existente","reason":"Mesma regra"}
            ],
            "findings": []
        })
        .to_string(),
    );

    let _guard = TESTS.lock().await;
    let temp = tempfile::tempdir().unwrap();
    let app = state(temp.path());
    let paths = Paths::of(&app);
    let config = config();
    config.save(&paths.config()).unwrap();
    let generation = settings::set(&app.hangar_dir, true).unwrap().generation;
    let repo = temp.path().join("hangar-dev");
    std::fs::create_dir_all(&repo).unwrap();
    let memory_root = app.hangar_dir.join("memory");
    let key = hangar_memory::project::resolve(&memory_root, &repo).unwrap();
    let project = format!("memory:{key}");
    let store = hangar_memory::project::open_store(&memory_root, &key, Some(&repo)).unwrap();
    let save = |store: &Store, id: &str, title: &str, body: &str, kind: Kind| {
        store
            .save(Draft {
                id: Some(id.into()),
                title: title.into(),
                body: body.into(),
                kind,
                ..Draft::default()
            })
            .unwrap()
    };
    save(&store, "decisions/emojis", "Sem emojis", "Nunca usar emojis.", Kind::Decision);
    save(&store, "notes/xwin", "cargo xwin", "Compila para Windows.", Kind::Note);
    save(&store, "notes/sem-tema", "Sem tema", "Fica no projeto.", Kind::Note);
    save(&store, "notes/repetida", "Regra existente", "Já está na Pessoal.", Kind::Note);
    save(&store, "solutions/k", "Probe", "Aumentar o startupProbe.", Kind::Solution);
    let personal = layer::open(&memory_root, Layer::Personal).unwrap();
    save(&personal, "decisions/regra-existente", "Regra existente", "Regra antiga.", Kind::Decision);
    let knowledge = layer::open(&memory_root, Layer::Knowledge).unwrap();

    let mut saved = State::default();
    saved.projects.insert(project.clone(), Default::default());
    let ctx = ctx(&app, &config, &paths, "elevate-1", generation);
    let counts = once(&ctx, &mut saved, &project, &Listed::new(), generation, 0, &model).await.unwrap().unwrap();
    // As duas elevadas saem do projeto; a repetida e a ligada só ganham o link.
    assert_eq!(counts, NoteCounts { new: 3, changed: 2, removed: 2 });
    saved.save(&paths.state()).unwrap();

    let moved = personal.get("decisions/sem-emojis").unwrap();
    assert_eq!(moved.body, "Nunca usar emojis.");
    assert!(moved.evidence.unwrap().contains("decisions/emojis"));
    assert!(archived(&store, "decisions/emojis"));
    assert_eq!(knowledge.get("rust/cargo-xwin").unwrap().title, "cargo xwin");
    assert!(archived(&store, "notes/xwin"));
    assert_eq!(store.get("notes/sem-tema").unwrap().validity, Validity::Current);
    let rule = "pessoal:decisions/regra-existente".to_owned();
    let repeated = store.get("notes/repetida").unwrap();
    assert_eq!(repeated.validity, Validity::Current);
    assert!(repeated.links.contains(&rule));
    assert!(store.get("solutions/k").unwrap().links.contains(&rule));
    assert_eq!(personal.current_notes().unwrap().len(), 2);

    let (code, status) = call(&app, "GET", "/api/dream/status", Value::Null).await;
    assert_eq!(code, 200);
    let layer_row = status["projects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "Pessoal")
        .cloned()
        .unwrap();
    assert_eq!(layer_row["enabled"], true);

    let (code, undone) = call(&app, "POST", "/api/dream/runs/elevate-1/undo", Value::Null).await;
    assert_eq!(code, 200, "{undone}");
    assert_eq!(undone["results"][0]["ok"], true, "{undone}");
    assert!(personal.get("decisions/sem-emojis").is_err());
    assert!(knowledge.get("rust/cargo-xwin").is_err());
    assert_eq!(store.get("decisions/emojis").unwrap().body, "Nunca usar emojis.");
    assert_eq!(store.get("notes/xwin").unwrap().validity, Validity::Current);
    assert!(!store.get("solutions/k").unwrap().links.contains(&rule));
}

#[tokio::test]
async fn dream_private_undoes_a_run_that_wrote_only_in_a_layer() {
    let _guard = TESTS.lock().await;
    let temp = tempfile::tempdir().unwrap();
    let app = state(temp.path());
    let generation = settings::set(&app.hangar_dir, true).unwrap().generation;
    let personal = layer::open(&app.hangar_dir.join("memory"), Layer::Personal).unwrap();
    // A elevação gravou na camada e a gravação no projeto falhou: o registro só tem a camada.
    let note = personal
        .save(Draft {
            id: Some("decisions/sem-emojis".into()),
            title: "Sem emojis".into(),
            body: "Nunca usar emojis.".into(),
            kind: Kind::Decision,
            evidence: Some("Sonho r1 (de App: decisions/emojis)".into()),
            ..Draft::default()
        })
        .unwrap();
    let project = format!("{PREFIX}{}", "a".repeat(64));
    let mut written = super::super::place("local", &format!("{PREFIX}{}", Layer::Personal.id().unwrap()), None, BTreeMap::new());
    written.after.insert(note.id.clone(), format!("v{}", note.revision));
    written.written = true;
    let record = RunRecord {
        run_id: "r1".into(),
        project: project.clone(),
        at: chrono::DateTime::UNIX_EPOCH,
        cost_usd: 0.0,
        places: vec![super::super::place("local", &project, None, BTreeMap::new()), written],
        cursors_before: BTreeMap::new(),
        last_dream_before: None,
        deferred_before: BTreeMap::new(),
        swept: Vec::new(),
        dropped_before: BTreeMap::new(),
        dropped: Vec::new(),
        criteria_version: CRITERIA_VERSION,
    };
    let mut saved = State::default();
    saved.projects.entry(project).or_default().last_run_id = Some("r1".into());
    let removed = undo(&app.hangar_dir, generation, &record, &saved).unwrap();
    assert!(matches!(personal.get("decisions/sem-emojis"), Err(Error::NotFound)));
    // O lugar e a nota apagada voltam para quem desfaz apagar o uso dela.
    assert_eq!(removed, [(Layer::Personal.id().unwrap(), vec![note.id.clone()])]);
}

#[tokio::test]
async fn dream_private_detail_keeps_the_night_when_a_project_a_note_or_a_record_cannot_be_read() {
    let _guard = TESTS.lock().await;
    let temp = tempfile::tempdir().unwrap();
    let app = state(temp.path());
    let paths = Paths::of(&app);
    settings::set(&app.hangar_dir, true).unwrap();
    let private = app.hangar_dir.join("memory/private");
    let run_id = "20261222-030000-abcd";
    let [good, gone, unread] = ["a", "b", "c"].map(|c| format!("{PREFIX}{}", c.repeat(64)));
    let store = Store::new(&private.join("a".repeat(64)));
    for id in ["notes/boa", "notes/ruim"] {
        for (expected_revision, body) in [(0, "Antes."), (1, "Depois.")] {
            store
                .save(Draft {
                    id: Some(id.into()),
                    expected_revision,
                    title: "Nota".into(),
                    body: body.into(),
                    evidence: (expected_revision == 1).then(|| format!("Sonho {run_id}")),
                    ..Draft::default()
                })
                .unwrap();
        }
    }
    // O texto de antes de uma nota se perdeu no Git.
    std::fs::write(store.path().join(".git/refs/hangar/notes/notes/ruim/rev/1"), "1".repeat(40)).unwrap();
    let snapshot = serde_json::to_string(&UndoSnapshot { expected_after_revision: 2, before_revision: 1 }).unwrap();
    for project in [&good, &gone] {
        let mut place = super::super::place("local", project, None, BTreeMap::new());
        for id in ["notes/boa", "notes/ruim"] {
            place.before.insert(id.into(), snapshot.clone());
            place.after.insert(id.into(), "v2".into());
        }
        place.written = true;
        super::super::save_record(
            &paths,
            &RunRecord {
                run_id: run_id.into(),
                project: project.clone(),
                at: chrono::DateTime::UNIX_EPOCH,
                cost_usd: 0.0,
                places: vec![place],
                cursors_before: BTreeMap::new(),
                last_dream_before: None,
                deferred_before: BTreeMap::new(),
                swept: Vec::new(),
                dropped_before: BTreeMap::new(),
                dropped: Vec::new(),
                criteria_version: 0,
            },
        )
        .unwrap();
    }
    let broken = super::super::record_dir(&paths, run_id).join(format!("{}.json", super::super::project_stem(&unread)));
    std::fs::write(&broken, "{").unwrap();

    let (status, detail) = call(&app, "GET", &format!("/api/dream/runs/{run_id}"), Value::Null).await;
    assert_eq!(status, 200, "{detail}");
    let place = |project: &str| {
        let shown = detail["projects"].as_array().unwrap().iter().find(|p| p["project"] == project).unwrap();
        shown["places"][0].clone()
    };
    let shown = place(&good);
    assert_eq!((&shown["before"], &shown["after"]), (&json!({"notes/boa": "Antes."}), &json!({"notes/boa": "Depois."})));
    assert_eq!((&shown["written"], &shown["error"]), (&json!(true), &json!("dream_note_unreadable")));
    for (project, code) in [(&gone, "dream_project_gone"), (&unread, "dream_record_unreadable")] {
        let shown = place(project);
        assert_eq!((&shown["before"], &shown["after"]), (&json!({}), &json!({})), "{shown}");
        assert_eq!((&shown["written"], &shown["error"]), (&json!(false), &json!(code)));
    }
    let (_, list) = call(&app, "GET", "/api/dream/runs", Value::Null).await;
    assert_eq!(list["runs"][0]["projects"], 3, "{list}");
}

#[tokio::test]
async fn dream_private_detail_tells_a_passing_failure_from_a_lost_note() {
    let _guard = TESTS.lock().await;
    let temp = tempfile::tempdir().unwrap();
    let app = state(temp.path());
    let generation = settings::set(&app.hangar_dir, true).unwrap().generation;
    let project = format!("{PREFIX}{}", "a".repeat(64));
    let store = Store::new(&app.hangar_dir.join("memory/private").join("a".repeat(64)));
    let mut place = super::super::place("local", &project, None, BTreeMap::new());
    for id in ["notes/boa", "notes/perdida", "notes/presa"] {
        store
            .save(Draft { id: Some(id.into()), title: "Nota".into(), body: "Texto.".into(), evidence: Some("Sonho r1".into()), ..Draft::default() })
            .unwrap();
        place.after.insert(id.into(), "v1".into());
    }
    place.written = true;
    let refs = store.path().join(".git/refs/hangar/notes/notes");
    // O único texto de uma se perdeu; o Git não responde sobre a outra.
    std::fs::write(refs.join("perdida/rev/1"), "1".repeat(40)).unwrap();
    std::fs::write(store.note_path("notes/perdida").unwrap(), [0xff, 0xfe]).unwrap();
    let stuck = refs.join("presa/undone");
    std::fs::create_dir_all(&stuck).unwrap();
    std::fs::write(stuck.join("1"), "incompleto").unwrap();
    let mut record = RunRecord {
        run_id: "r1".into(),
        project,
        at: chrono::DateTime::UNIX_EPOCH,
        cost_usd: 0.0,
        places: vec![place],
        cursors_before: BTreeMap::new(),
        last_dream_before: None,
        deferred_before: BTreeMap::new(),
        swept: Vec::new(),
        dropped_before: BTreeMap::new(),
        dropped: Vec::new(),
        criteria_version: 0,
    };
    let (recorded, readable) = (record.places.clone(), BTreeMap::from([("notes/boa".to_owned(), "Texto.".to_owned())]));
    show_review(&app.hangar_dir, generation, &mut record);
    assert_eq!((&record.places[0].after, record.places[0].error.as_deref()), (&readable, Some("dream_io")));
    assert!(record.places[0].written);

    // Passada a falha, sobra só a que se perdeu.
    std::fs::remove_file(stuck.join("1")).unwrap();
    record.places = recorded;
    show_review(&app.hangar_dir, generation, &mut record);
    let place = &record.places[0];
    assert!(place.after.contains_key("notes/presa") && !place.after.contains_key("notes/perdida"));
    assert_eq!(place.error.as_deref(), Some("dream_note_unreadable"));
}

#[test]
fn dream_private_reviews_the_layers_before_the_projects() {
    let layer = |which: Layer| (format!("{PREFIX}{}", which.id().unwrap()), which.label().to_owned());
    let project = |name: &str, key: char| (format!("{PREFIX}{}", key.to_string().repeat(64)), name.to_owned());
    let mut list = vec![project("App", 'a'), layer(Layer::Knowledge), project("Zeta", 'b'), layer(Layer::Personal)];
    layers_first(&mut list);
    let names: Vec<&str> = list.iter().map(|(_, name)| name.as_str()).collect();
    assert_eq!(names, ["Conhecimento", "Pessoal", "App", "Zeta"]);
}

#[tokio::test]
async fn dream_private_refuses_a_layer_target_changed_while_the_model_worked() {
    /// O dono edita a regra Pessoal enquanto o modelo propõe ligar a ela.
    struct EditsTheRule(std::path::PathBuf);
    impl Model for EditsTheRule {
        fn call<'a>(&'a self, _: Call<'a>) -> BoxFut<'a, Result<Reply, ModelError>> {
            Box::pin(async move {
                layer::open(&self.0, Layer::Personal)
                    .unwrap()
                    .save(Draft {
                        id: Some("decisions/regra".into()),
                        expected_revision: 1,
                        title: "Regra".into(),
                        body: "Regra nova.".into(),
                        kind: Kind::Decision,
                        ..Draft::default()
                    })
                    .unwrap();
                Ok(Reply {
                    cost_usd: 0.1,
                    text: json!({"actions":[{"op":"supersede","old_id":"notes/regra","new_id":"pessoal:decisions/regra","reason":"Mesma regra"}],"findings":[]}).to_string(),
                })
            })
        }
    }

    let _guard = TESTS.lock().await;
    let temp = tempfile::tempdir().unwrap();
    let app = state(temp.path());
    let paths = Paths::of(&app);
    let config = config();
    config.save(&paths.config()).unwrap();
    let generation = settings::set(&app.hangar_dir, true).unwrap().generation;
    let repo = temp.path().join("app");
    std::fs::create_dir_all(&repo).unwrap();
    let memory_root = app.hangar_dir.join("memory");
    let key = hangar_memory::project::resolve(&memory_root, &repo).unwrap();
    let project = format!("memory:{key}");
    let store = hangar_memory::project::open_store(&memory_root, &key, Some(&repo)).unwrap();
    let draft = |id: &str, title: &str, body: &str| Draft {
        id: Some(id.into()),
        title: title.into(),
        body: body.into(),
        kind: Kind::Decision,
        ..Draft::default()
    };
    store.save(draft("notes/regra", "Regra", "Regra antiga.")).unwrap();
    layer::open(&memory_root, Layer::Personal).unwrap().save(draft("decisions/regra", "Regra", "Regra antiga.")).unwrap();

    let mut saved = State::default();
    saved.projects.insert(project.clone(), Default::default());
    let ctx = ctx(&app, &config, &paths, "edited-1", generation);
    let model = EditsTheRule(memory_root.clone());
    assert!(once(&ctx, &mut saved, &project, &Listed::new(), generation, 0, &model).await.is_err());
    assert_eq!(store.get("notes/regra").unwrap().validity, Validity::Current);
}

#[test]
fn dream_private_promotion_in_the_knowledge_layer_stays_in_the_source_topic() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let entry = store
        .save(Draft {
            id: Some("geral/ideia".into()),
            title: "Ideia".into(),
            body: "Cache local.".into(),
            kind: Kind::Inbox,
            ..Draft::default()
        })
        .unwrap();
    let sources = BTreeMap::from([(entry.id.clone(), source_of(&entry))]);
    let mut live = BTreeMap::from([(entry.id.clone(), entry)]);
    let mut change = super::super::place("local", "p", None, BTreeMap::new());
    let mut layers = layers_at(dir.path());
    layers.reviewing = Some(hangar_memory::layer::Layer::Knowledge);
    let promote = [ConsolidationAction::Promote {
        source_id: "geral/ideia".into(),
        target_kind: "decision".into(),
        topic: "cache-local".into(),
        title: "Usar cache local".into(),
        body: "Manter cache local com invalidação por mtime.".into(),
    }];
    apply_actions(
        &store,
        &promote,
        &sources,
        "Sonho r1",
        &mut live,
        &mut change,
        &mut layers,
        &mut NoteCounts::default(),
        &mut BTreeMap::new(),
        &mut BTreeMap::new(),
        &mut |_, _| Ok(()),
    )
    .unwrap();
    assert_eq!(store.get("geral/cache-local").unwrap().title, "Usar cache local");
    assert!(matches!(store.get("decisions/cache-local"), Err(Error::NotFound)));
}


/// Projeto da memória privada com uma nota, pelo caminho que a sessão usa (o registro lembra a pasta).
fn private_project(app: &crate::host::MemoryState, name: &str) -> (String, std::path::PathBuf) {
    let memory_root = app.hangar_dir.join("memory");
    let repo = app.hangar_dir.parent().unwrap().join(name);
    std::fs::create_dir_all(&repo).unwrap();
    let key = hangar_memory::project::resolve(&memory_root, &repo).unwrap();
    let store = hangar_memory::project::open_store(&memory_root, &key, Some(&repo)).unwrap();
    store
        .save(Draft {
            title: "nota".into(),
            body: "corpo".into(),
            ..Draft::default()
        })
        .unwrap();
    (format!("{PREFIX}{key}"), repo)
}

#[tokio::test]
async fn dream_private_bulk_route_changes_many_projects_in_one_write() {
    let _guard = TESTS.lock().await;
    let temp = tempfile::tempdir().unwrap();
    let app = state(temp.path());
    settings::set(&app.hangar_dir, true).unwrap();
    let (a, _) = private_project(&app, "app");
    let (b, _) = private_project(&app, "loja");
    let ids = json!([a, b, a]);

    let (code, body) = call(&app, "PUT", "/api/dream/projects", json!({"ids": ids, "enabled": true})).await;
    assert_eq!((code, &body), (200, &json!({"ok": true, "changed": 2})));
    // Só o modo: quem já sonha continua sonhando.
    let (code, body) = call(&app, "PUT", "/api/dream/projects", json!({"ids": [a], "mode": "account"})).await;
    assert_eq!((code, body["changed"].clone()), (200, json!(1)));
    let saved = load_state(&app).unwrap();
    assert!(saved.projects[&a].enabled && saved.projects[&b].enabled);
    assert_eq!(saved.projects[&a].mode, hangar_dream::state::Mode::Account);
    assert_eq!(saved.projects[&b].mode, hangar_dream::state::Mode::Key);

    let many: Vec<String> = (0..1001).map(|i| format!("{PREFIX}{:064x}", i)).collect();
    for invalid in [json!({"ids": [], "enabled": true}), json!({"ids": [a]}), json!({"ids": many, "enabled": false}), json!({"enabled": true})] {
        let (code, body) = call(&app, "PUT", "/api/dream/projects", invalid).await;
        assert_eq!(code, 422, "{body}");
        assert_eq!(body["detail"]["code"], "erro_corpo_invalido", "{body}");
    }
    // Um ID do acervo antigo recusa o lote inteiro, sem gravar nada.
    let (code, body) = call(&app, "PUT", "/api/dream/projects", json!({"ids": [b, "git:x/y"], "enabled": false})).await;
    assert_eq!(code, 409, "{body}");
    assert_eq!(body["detail"]["code"], "dream_memory_changed", "{body}");
    assert!(load_state(&app).unwrap().projects[&b].enabled);
}

#[tokio::test]
async fn dream_private_project_routes_refuse_ids_outside_the_collection_and_keep_layers_following() {
    let _guard = TESTS.lock().await;
    let temp = tempfile::tempdir().unwrap();
    let app = state(temp.path());
    settings::set(&app.hangar_dir, true).unwrap();
    let (a, _) = private_project(&app, "app");
    layer::open(&app.hangar_dir.join("memory"), Layer::Personal)
        .unwrap()
        .save(Draft {
            title: "regra".into(),
            body: "corpo".into(),
            ..Draft::default()
        })
        .unwrap();
    let personal = format!("{PREFIX}{}", Layer::Personal.id().unwrap());
    let knowledge = format!("{PREFIX}{}", Layer::Knowledge.id().unwrap());

    // Formato certo, fora do acervo: nada é gravado.
    let ghost = format!("{PREFIX}{}", "f".repeat(64));
    let (code, body) = call(&app, "PUT", "/api/dream/projects", json!({"ids": [a, ghost], "enabled": true})).await;
    assert_eq!((code, body["detail"]["code"].clone()), (422, json!("erro_corpo_invalido")), "{body}");
    let (code, body) = call(&app, "PUT", &format!("/api/dream/project?id={ghost}"), json!({"enabled": true})).await;
    assert_eq!((code, body["detail"]["code"].clone()), (422, json!("erro_corpo_invalido")), "{body}");
    assert!(!load_state(&app).unwrap().projects.contains_key(&a));

    // Só o modo não grava a camada desligada: ela continua seguindo os projetos.
    let (code, body) = call(&app, "PUT", "/api/dream/projects", json!({"ids": [a, personal, knowledge], "mode": "account"})).await;
    assert_eq!(code, 200, "{body}");
    let saved = load_state(&app).unwrap();
    assert!(saved.projects[&personal].enabled && saved.projects[&knowledge].enabled);
    assert!(!saved.projects[&a].enabled);
    assert_eq!(call(&app, "PUT", "/api/dream/projects", json!({"ids": [a], "enabled": true})).await.0, 200);
    let (code, status) = call(&app, "GET", "/api/dream/status", Value::Null).await;
    assert_eq!(code, 200, "{status}");
    let row = status["projects"].as_array().unwrap().iter().find(|p| p["id"] == personal.as_str()).cloned().unwrap();
    assert_eq!(row["enabled"], true, "{status}");

    // Configuração ilegível: a tela segue pelo padrão, a gravação continua recusada.
    std::fs::write(Paths::of(&app).config(), "{").unwrap();
    let (code, status) = call(&app, "GET", "/api/dream/status", Value::Null).await;
    assert_eq!(code, 200, "{status}");
    assert_eq!(status["private_memory"], true);
    let (code, body) = call(&app, "PUT", "/api/dream/config", json!({"hour": "03:00"})).await;
    assert_eq!(body["detail"]["code"], "dream_config_unreadable", "{code} {body}");
}

#[tokio::test]
async fn dream_private_new_projects_choice_freezes_the_listed_ones_and_rules_the_rest() {
    let _guard = TESTS.lock().await;
    let temp = tempfile::tempdir().unwrap();
    let app = state(temp.path());
    settings::set(&app.hangar_dir, true).unwrap();
    let (old, repo) = private_project(&app, "antigo");

    let (code, config) = call(&app, "PUT", "/api/dream/config", json!({"new_projects_enabled": true, "new_projects_mode": "account"})).await;
    assert_eq!(code, 200, "{config}");
    assert_eq!((config["new_projects_enabled"].clone(), config["new_projects_mode"].clone()), (json!(true), json!("account")));
    // O que já estava listado fica com a escolha de antes: desligado, pela chave.
    let frozen = load_state(&app).unwrap().projects[&old].clone();
    assert!(!frozen.enabled);
    assert_eq!(frozen.mode, hangar_dream::state::Mode::Key);

    let (new, _) = private_project(&app, "novo");
    let (code, status) = call(&app, "GET", "/api/dream/status", Value::Null).await;
    assert_eq!(code, 200, "{status}");
    let row = |id: &str| status["projects"].as_array().unwrap().iter().find(|p| p["id"] == id).cloned().unwrap();
    assert_eq!((row(&old)["enabled"].clone(), row(&old)["mode"].clone()), (json!(false), json!("key")));
    assert_eq!((row(&new)["enabled"].clone(), row(&new)["mode"].clone()), (json!(true), json!("account")));
    assert!(row(&old)["path"].as_str().is_some_and(|p| p.ends_with(repo.file_name().unwrap().to_str().unwrap())), "{status}");
    assert!(!load_state(&app).unwrap().projects.contains_key(&new));

    // Mudar só o modo do projeto que sonha pela escolha dos novos não o desliga.
    let (code, _) = call(&app, "PUT", &format!("/api/dream/project?id={new}"), json!({"mode": "key"})).await;
    assert_eq!(code, 200);
    assert!(load_state(&app).unwrap().projects[&new].enabled);

    // Gravar o mesmo valor não congela nada.
    let (_, _) = private_project(&app, "terceiro");
    let before = load_state(&app).unwrap().projects.len();
    assert_eq!(call(&app, "PUT", "/api/dream/config", json!({"new_projects_enabled": true})).await.0, 200);
    assert_eq!(load_state(&app).unwrap().projects.len(), before);
}

#[tokio::test]
async fn dream_new_projects_choice_needs_private_memory_and_freezes_paused_projects() {
    let _guard = TESTS.lock().await;
    let temp = tempfile::tempdir().unwrap();
    let app = state(temp.path());
    // Sem a memória privada a escolha não vale e não é gravada.
    let (code, body) = call(&app, "PUT", "/api/dream/config", json!({"new_projects_enabled": true})).await;
    assert_eq!(code, 409, "{body}");
    assert_eq!(body["detail"]["code"], "dream_memory_changed", "{body}");
    assert!(!Config::load(&Paths::of(&app).config()).unwrap().new_projects_enabled);
    // O mesmo valor continua aceito.
    assert_eq!(call(&app, "PUT", "/api/dream/config", json!({"new_projects_enabled": false})).await.0, 200);

    settings::set(&app.hangar_dir, true).unwrap();
    let (paused, _) = private_project(&app, "pausado");
    settings::pause(&app.hangar_dir.join("memory"), project_id(&paused).unwrap(), true).unwrap();
    let (code, body) = call(&app, "PUT", "/api/dream/config", json!({"new_projects_enabled": true})).await;
    assert_eq!(code, 200, "{body}");
    // Ao sair da pausa ele não sonha pela escolha nova.
    assert!(!load_state(&app).unwrap().projects[&paused].enabled);
}

#[test]
fn dream_private_layers_follow_projects_that_dream_by_the_new_projects_choice() {
    let layer = format!("{PREFIX}{}", Layer::Personal.id().unwrap());
    let project = format!("{PREFIX}{}", "a".repeat(64));
    let listed = Listed::from([(layer.clone(), None), (project.clone(), None)]);
    let state = State::default();
    let off = Config::default();
    let on = Config { new_projects_enabled: true, new_projects_mode: hangar_dream::state::Mode::Account, ..Config::default() };
    assert!(!dreaming(&state, &off, &project, &listed));
    assert!(!dreaming(&state, &off, &layer, &listed));
    assert!(dreaming(&state, &on, &project, &listed));
    assert!(dreaming(&state, &on, &layer, &listed));
    // A camada sem escolha não herda o pagamento dos projetos novos.
    assert_eq!(unsaved(&on, &layer, &listed).mode, hangar_dream::state::Mode::Key);
    // Pausado congelado ligado fica fora da lista e não liga as camadas.
    let paused = format!("{PREFIX}{}", "b".repeat(64));
    let mut frozen = State::default();
    frozen.projects.insert(paused, hangar_dream::state::ProjectState { enabled: true, ..Default::default() });
    assert!(!dreaming(&frozen, &off, &layer, &Listed::from([(layer.clone(), None)])));
    assert_eq!(unsaved(&on, &project, &listed).mode, hangar_dream::state::Mode::Account);
}

#[test]
fn dream_private_new_projects_start_only_inside_the_chosen_folders() {
    let id = |c: &str| format!("{PREFIX}{}", c.repeat(64));
    let (inside, outside, unknown) = (id("a"), id("b"), id("c"));
    let layer = format!("{PREFIX}{}", Layer::Personal.id().unwrap());
    let listed = Listed::from([
        (inside.clone(), Some("/w/proj/app".into())),
        (outside.clone(), Some("/w/proj2".into())),
        (unknown.clone(), None),
        (layer.clone(), None),
    ]);
    let config = Config { new_projects_enabled: true, project_folders: vec!["/w/proj".into()], ..Config::default() };
    let mut state = State::default();
    assert!(dreaming(&state, &config, &inside, &listed));
    assert!(dreaming(&state, &config, &layer, &listed));
    for id in [&outside, &unknown] {
        assert!(!dreaming(&state, &config, id, &listed));
        assert!(!unsaved(&config, id, &listed).enabled);
    }
    // O erro de uma rodada grava a entrada: ela não pode ligar o projeto de fora.
    assert!(!entry_for(&mut state, &outside, &unsaved(&config, &outside, &listed)).enabled);
    // Ligado à mão, sonha mesmo fora, e as camadas o acompanham.
    let only_outside = Listed::from([(outside.clone(), Some("/w/proj2".into())), (layer.clone(), None)]);
    assert!(!dreaming(&state, &config, &layer, &only_outside));
    state.projects.get_mut(&outside).unwrap().enabled = true;
    assert!(dreaming(&state, &config, &outside, &only_outside));
    assert!(dreaming(&state, &config, &layer, &only_outside));
}

/// Sem um projeto a procurar, a rodada nem abriria as pastas.
fn old_record_without_repo(memory_root: &std::path::Path) {
    hangar_memory::project::open_store_with_label(memory_root, &"d".repeat(64), Some("perdido")).unwrap();
}

fn shown(dir: &std::path::Path) -> String {
    hangar_core::account_env::display_account_path(&dir.canonicalize().unwrap())
}

async fn status_row(app: &std::sync::Arc<crate::host::MemoryState>, id: &str) -> Value {
    let (code, status) = call(app, "GET", "/api/dream/status", Value::Null).await;
    assert_eq!(code, 200, "{status}");
    status["projects"].as_array().unwrap().iter().find(|p| p["id"] == id).cloned().unwrap()
}

/// Registro sem pasta de um repositório, como o antigo ou o que veio de outra máquina.
fn pathless_project(app: &crate::host::MemoryState, repo: &std::path::Path) -> String {
    let memory_root = app.hangar_dir.join("memory");
    std::fs::create_dir_all(repo).unwrap();
    let git = std::process::Command::new("git")
        .current_dir(repo)
        .args(["init", "--template="])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" })
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .unwrap();
    assert!(git.status.success(), "Git de teste");
    let key = hangar_memory::project::resolve(&memory_root, repo).unwrap();
    hangar_memory::project::open_store_with_label(&memory_root, &key, repo.file_name().and_then(|name| name.to_str()))
        .unwrap()
        .save(Draft { title: "nota".into(), body: "corpo".into(), ..Draft::default() })
        .unwrap();
    format!("{PREFIX}{key}")
}

#[tokio::test]
async fn dream_project_folders_search_the_lost_projects_before_saving_their_first_choice() {
    let _guard = TESTS.lock().await;
    let temp = tempfile::tempdir().unwrap();
    let app = state(temp.path());
    settings::set(&app.hangar_dir, true).unwrap();
    let folder = temp.path().join("projetos");
    std::fs::create_dir(&folder).unwrap();
    // `~` é a pasta pessoal do dono, como ao abrir uma sessão.
    let (code, body) = call(&app, "PUT", "/api/dream/config", json!({"new_projects_enabled": true, "project_folders": ["~/projetos"]})).await;
    assert_eq!((code, &body["project_folders"], &body["project_folders_scan"]), (200, &json!([shown(&folder)]), &json!("done")), "{body}");

    // Trocar só quem paga grava a escolha de partida: a pasta é procurada antes.
    let one = pathless_project(&app, &folder.join("um"));
    assert_eq!(call(&app, "PUT", &format!("/api/dream/project?id={one}"), json!({"mode": "account"})).await.0, 200);
    assert!(load_state(&app).unwrap().projects[&one].enabled);
    let many = pathless_project(&app, &folder.join("lote"));
    assert_eq!(call(&app, "PUT", "/api/dream/projects", json!({"ids": [many], "mode": "account"})).await.0, 200);
    assert!(load_state(&app).unwrap().projects[&many].enabled);

    // Tirar as pastas congela o de dentro ligado e o de fora desligado.
    let (inside, outside) = (pathless_project(&app, &folder.join("dentro")), pathless_project(&app, &temp.path().join("fora")));
    let (code, body) = call(&app, "PUT", "/api/dream/config", json!({"project_folders": []})).await;
    assert_eq!(code, 200, "{body}");
    assert!(body.get("project_folders_scan").is_none(), "nenhuma pasta acrescentada: {body}");
    let saved = load_state(&app).unwrap();
    assert!(saved.projects[&inside].enabled && !saved.projects[&outside].enabled);
}

#[tokio::test(start_paused = true)]
async fn dream_project_folders_answer_while_the_search_is_still_waiting() {
    let _guard = TESTS.lock().await;
    let temp = tempfile::tempdir().unwrap();
    let app = state(temp.path());
    settings::set(&app.hangar_dir, true).unwrap();
    // Outra varredura segura a vez: o prazo do `PUT` vence no relógio parado do teste.
    let _turn = FOLDER_SCAN.lock().await;
    let (code, body) = call(&app, "PUT", "/api/dream/config", json!({"project_folders": [temp.path()]})).await;
    assert_eq!((code, &body["project_folders_scan"]), (200, &json!("running")), "{body}");
    assert!(call(&app, "GET", "/api/dream/config", Value::Null).await.1.get("project_folders_scan").is_none());
}

#[tokio::test]
async fn dream_project_folders_scope_new_projects_and_freeze_the_listed_ones() {
    let _guard = TESTS.lock().await;
    let temp = tempfile::tempdir().unwrap();
    let app = state(temp.path());
    let folder = temp.path().join("projetos");
    std::fs::create_dir(&folder).unwrap();
    // Sem a memória privada a escolha não teria efeito.
    let (code, body) = call(&app, "PUT", "/api/dream/config", json!({"project_folders": [folder]})).await;
    assert_eq!((code, body["detail"]["code"].clone()), (409, json!("dream_memory_changed")), "{body}");

    assert!(call(&app, "GET", "/api/dream/config", Value::Null).await.1.get("project_folders").is_none());

    settings::set(&app.hangar_dir, true).unwrap();
    assert_eq!(call(&app, "GET", "/api/dream/config", Value::Null).await.1["project_folders"], json!([]));
    assert_eq!(call(&app, "PUT", "/api/dream/config", json!({"new_projects_enabled": true})).await.0, 200);
    layer::open(&app.hangar_dir.join("memory"), Layer::Personal)
        .unwrap()
        .save(Draft { title: "regra".into(), body: "corpo".into(), ..Draft::default() })
        .unwrap();
    let personal = format!("{PREFIX}{}", Layer::Personal.id().unwrap());
    let (old_in, _) = private_project(&app, "projetos/antigo");
    let (old_out, _) = private_project(&app, "projetos2/vizinho");
    let row = status_row(&app, &old_out).await;
    assert_eq!((&row["folder"], &row["outside"], &row["enabled"]), (&Value::Null, &json!(false), &json!(true)));

    for invalid in [json!(["projetos"]), json!([temp.path().join("ausente")])] {
        let (code, body) = call(&app, "PUT", "/api/dream/config", json!({"project_folders": invalid})).await;
        assert_eq!((code, body["detail"]["code"].clone(), body["detail"]["params"]["field"].clone()), (422, json!("dream_invalid_config"), json!("project_folders")), "{body}");
    }
    *crate::dream::RUNNING.lock().unwrap() = Some("20261222-010000-abcd".into());
    let (code, body) = call(&app, "PUT", "/api/dream/config", json!({"project_folders": [folder]})).await;
    *crate::dream::RUNNING.lock().unwrap() = None;
    assert_eq!((code, body["detail"]["code"].clone()), (409, json!("dream_running")), "{body}");
    assert!(!load_state(&app).unwrap().projects.contains_key(&old_out));

    let (code, body) = call(&app, "PUT", "/api/dream/config", json!({"project_folders": [folder, folder]})).await;
    assert_eq!((code, &body["project_folders"]), (200, &json!([shown(&folder)])), "{body}");
    // Os dois de antes seguem ligados; o de fora só muda de lista.
    let row = status_row(&app, &old_in).await;
    assert_eq!((&row["folder"], &row["outside"], &row["enabled"]), (&json!(shown(&folder)), &json!(false), &json!(true)));
    let row = status_row(&app, &old_out).await;
    assert_eq!((&row["folder"], &row["outside"], &row["enabled"]), (&Value::Null, &json!(true), &json!(true)));
    let row = status_row(&app, &personal).await;
    assert_eq!((&row["folder"], &row["outside"]), (&Value::Null, &json!(false)));

    let (new_in, _) = private_project(&app, "projetos/novo");
    let (new_out, _) = private_project(&app, "solto");
    assert_eq!(status_row(&app, &new_in).await["enabled"], true);
    assert_eq!(status_row(&app, &new_out).await["enabled"], false);
    // Mudar só quem paga o de fora não o liga.
    assert_eq!(call(&app, "PUT", &format!("/api/dream/project?id={new_out}"), json!({"mode": "account"})).await.0, 200);
    assert!(!load_state(&app).unwrap().projects[&new_out].enabled);

    // Sem pastas de novo, quem nasceu fora continua desligado e quem nasceu dentro, ligado.
    let (late_out, _) = private_project(&app, "outro");
    let (code, body) = call(&app, "PUT", "/api/dream/config", json!({"project_folders": []})).await;
    assert_eq!((code, &body["project_folders"]), (200, &json!([])), "{body}");
    let saved = load_state(&app).unwrap();
    assert!(saved.projects[&new_in].enabled && !saved.projects[&late_out].enabled);
    let row = status_row(&app, &late_out).await;
    assert_eq!((&row["outside"], &row["enabled"]), (&json!(false), &json!(false)));
}

#[tokio::test]
async fn dream_project_folders_find_old_records_on_save_and_at_the_start_of_a_round() {
    let _guard = TESTS.lock().await;
    let temp = tempfile::tempdir().unwrap();
    let app = state(temp.path());
    settings::set(&app.hangar_dir, true).unwrap();
    let memory_root = app.hangar_dir.join("memory");
    let folder = temp.path().join("projetos");
    let old_record = |name: &str| {
        let repo = folder.join(name);
        (pathless_project(&app, &repo), repo)
    };
    let (first, first_repo) = old_record("antigo");
    assert_eq!(status_row(&app, &first).await["path"], Value::Null);
    let me = crate::dream::this_machine(&app);
    let (code, body) = call(&app, "PUT", "/api/dream/config", json!({"machine": me, "project_folders": [folder]})).await;
    assert_eq!((code, &body["project_folders_scan"]), (200, &json!("done")), "{body}");
    let row = status_row(&app, &first).await;
    assert_eq!((&row["path"], &row["folder"], &row["outside"]), (&json!(shown(&first_repo)), &json!(shown(&folder)), &json!(false)));

    // Nenhum projeto ligado: a rodada só procura as pastas, sem chamar modelo.
    let (second, second_repo) = old_record("sincronizado");
    assert_eq!(status_row(&app, &second).await["outside"], true);
    // Acrescentar ou tirar outra pasta não relê a que já estava na lista.
    let other = temp.path().join("outra");
    std::fs::create_dir_all(other.join("quebrado")).unwrap();
    std::fs::write(other.join("quebrado/.git"), "gitdir: ausente").unwrap();
    for (folders, scan) in [(json!([folder, other]), json!("partial")), (json!([folder]), Value::Null)] {
        let (code, body) = call(&app, "PUT", "/api/dream/config", json!({"project_folders": folders})).await;
        assert_eq!((code, &body["project_folders_scan"]), (200, &scan), "{body}");
        assert_eq!(status_row(&app, &second).await["path"], Value::Null);
    }
    crate::dream::round::run(&app, crate::dream::round::Options::nightly()).await.unwrap();
    let row = status_row(&app, &second).await;
    assert_eq!((&row["path"], &row["outside"]), (&json!(shown(&second_repo)), &json!(false)));

    // A pasta que sumiu não derruba a rodada nem a leitura.
    let chosen = json!([shown(&folder)]);
    std::fs::remove_dir_all(&folder).unwrap();
    old_record_without_repo(&memory_root);
    crate::dream::round::run(&app, crate::dream::round::Options::nightly()).await.unwrap();
    assert_eq!(call(&app, "GET", "/api/dream/config", Value::Null).await.1["project_folders"], chosen);
}

#[test]
fn dream_private_selection_pulls_the_old_lookalike_of_a_pending_note() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let save = |id: &str, title: &str| {
        store
            .save(Draft {
                id: Some(id.into()),
                title: title.into(),
                body: format!("{title}."),
                kind: Kind::Decision,
                ..Draft::default()
            })
            .unwrap()
    };
    let old = save("decisions/index-lock-antigo", "Index lock do git: avisar e não apagar");
    let other = save("decisions/outro-assunto", "Cor do botão de enviar");
    let new = save("decisions/index-lock-novo", "Index lock do git avisa em vez de apagar");
    let mut state = State::default();
    for note in [&old, &other] {
        state.cursors.insert(cursor("p", &note.id), note.revision as usize);
    }
    // A faxina já passou das duas antigas: só a busca pela pendente traz a parecida.
    let picked = select(&store, inputs(&store, &state, "p").unwrap(), Some("zzz")).unwrap();
    assert!(picked.sources.contains_key(&new.id));
    assert!(picked.sources.contains_key(&old.id));
    assert!(!picked.sources.contains_key(&other.id));
    assert_eq!(picked.pending, BTreeSet::from([new.id.clone()]));
    assert_eq!(picked.sweep, None);
}

#[test]
fn dream_private_sweep_covers_the_old_collection_over_consecutive_rounds() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let mut state = State::default();
    let mut old = BTreeSet::new();
    for n in 0..40 {
        let note = store
            .save(Draft {
                id: Some(format!("notes/antiga-{n:02}")),
                title: format!("Assunto antigo {n}"),
                body: "x".repeat(20 * 1024),
                kind: Kind::Note,
                ..Draft::default()
            })
            .unwrap();
        state.cursors.insert(cursor("p", &note.id), note.revision as usize);
        old.insert(note.id);
    }
    store
        .save(Draft {
            id: Some("decisions/regra-nova".into()),
            title: "Regra nova de deploy".into(),
            body: "Deploy só com pedido.".into(),
            kind: Kind::Decision,
            ..Draft::default()
        })
        .unwrap();
    let mut seen = BTreeSet::new();
    let mut sweep: Option<String> = None;
    let mut rounds = 0;
    loop {
        rounds += 1;
        assert!(rounds <= 20, "a faxina não terminou");
        let picked = select(&store, inputs(&store, &state, "p").unwrap(), sweep.as_deref()).unwrap();
        assert!(picked.sources.contains_key("decisions/regra-nova"));
        assert!(picked.sources.values().map(weight).sum::<usize>() <= INPUT_BYTES);
        seen.extend(picked.sources.into_keys());
        sweep = picked.sweep;
        if sweep.is_none() {
            break;
        }
    }
    // Uma rodada só não cabia o acervo: a passada levou várias e alcançou todas as antigas.
    assert!(rounds > 1);
    assert!(old.is_subset(&seen));

    // A passada seguinte pula as antigas que não mudaram desde que foram varridas.
    for id in &old {
        let note = store.get(id).unwrap();
        state.swept.insert(cursor("p", id), note.revision as usize);
    }
    let changed = store.get("notes/antiga-07").unwrap();
    store
        .save(Draft {
            id: Some(changed.id.clone()),
            expected_revision: changed.revision,
            title: changed.title.clone(),
            body: "y".repeat(20 * 1024),
            kind: Kind::Note,
            ..Draft::default()
        })
        .unwrap();
    let picked = select(&store, inputs(&store, &state, "p").unwrap(), None).unwrap();
    assert!(picked.sources.contains_key("notes/antiga-07"));
    assert_eq!(picked.sweep, None);
    // Além da pendente, da alterada e das parecidas delas, nenhuma antiga volta a ser paga.
    assert!(picked.sources.len() <= 2 + 2 * NEIGHBORS);
}

#[test]
fn dream_private_pending_session_summary_enters_whole_or_waits() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let summary = |id: &str, bytes: usize| {
        store
            .save(Draft {
                id: Some(id.into()),
                title: "Resumo da sessão".into(),
                body: "r".repeat(bytes),
                kind: Kind::Summary,
                ..Draft::default()
            })
            .unwrap()
    };
    let long = summary("sessions/longo", 30 * 1024);
    let picked = select(&store, inputs(&store, &State::default(), "p").unwrap(), None).unwrap();
    let read = &picked.sources[&long.id];
    assert_eq!(read.body.len(), long.body.len());
    assert!(picked.pending.contains(&long.id));
    // Os que não cabem na rodada ficam pendentes para a próxima, sem cursor.
    for n in 0..5 {
        summary(&format!("sessions/outro-{n}"), 30 * 1024);
    }
    let picked = select(&store, inputs(&store, &State::default(), "p").unwrap(), None).unwrap();
    assert!(picked.sources.values().map(weight).sum::<usize>() <= INPUT_BYTES - SWEEP_BYTES);
    assert!(picked.pending.len() < 6);
    assert!(picked.pending.iter().all(|id| picked.sources[id].body.len() == 30 * 1024));
}

#[test]
fn dream_private_retire_archives_skips_pinned_and_is_undoable() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let note = |id: &str, pinned: bool| {
        store
            .save(Draft {
                id: Some(id.into()),
                title: "PR #1120 mesclado".into(),
                body: "Mesclado na main.".into(),
                kind: Kind::Note,
                pinned,
                ..Draft::default()
            })
            .unwrap()
    };
    let mut live: BTreeMap<String, Note> = [note("notes/andamento", false), note("notes/fixada", true)]
        .into_iter()
        .map(|n| (n.id.clone(), n))
        .collect();
    let mut change = super::super::place("local", "p", None, BTreeMap::new());
    let mut counts = NoteCounts::default();
    let retire = |id: &str| ConsolidationAction::Retire {
        id: id.into(),
        reason: "Andamento encerrado".into(),
    };
    apply_actions(
        &store,
        &[retire("notes/andamento"), retire("notes/fixada")],
        &BTreeMap::new(),
        "Sonho aposentar",
        &mut live,
        &mut change,
        &mut layers_at(store.path()),
        &mut counts,
        &mut BTreeMap::new(),
        &mut BTreeMap::new(),
        &mut |_, _| Ok(()),
    )
    .unwrap();
    assert!(archived(&store, "notes/andamento"));
    assert_eq!(counts, NoteCounts { new: 0, changed: 0, removed: 1 });
    // A fixada nunca é apagada, nem que o modelo insista.
    let pinned = store.get("notes/fixada").unwrap();
    assert_eq!((pinned.revision, pinned.validity), (1, Validity::Current));
    assert!(!change.after.contains_key("notes/fixada"));
    // O Desfazer da rodada devolve a nota como estava.
    let plan = undo_plan(&store, &change, "Sonho aposentar").unwrap();
    assert!(plan.to_delete.is_empty());
    let [(id, expected, before)] = &plan.to_restore[..] else {
        panic!("uma restauração");
    };
    assert_eq!((id.as_str(), *expected), ("notes/andamento", 2));
    assert_eq!((before.validity, before.body.as_str()), (Validity::Current, "Mesclado na main."));
}

#[test]
fn dream_private_undo_needs_only_the_version_it_gives_back() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let mark = "Sonho r1";
    for (expected_revision, body) in ["Primeira.", "Antes.", "Do Sonho."].into_iter().enumerate() {
        store
            .save(Draft {
                id: Some("notes/a".into()),
                expected_revision: expected_revision as u64,
                title: "A".into(),
                body: body.into(),
                kind: Kind::Note,
                evidence: (expected_revision == 2).then(|| mark.to_owned()),
                ..Draft::default()
            })
            .unwrap();
    }
    let mut change = super::super::place("local", "p", None, BTreeMap::new());
    change.after.insert("notes/a".into(), "v3".into());
    let snapshot = UndoSnapshot { expected_after_revision: 3, before_revision: 2 };
    change.before.insert("notes/a".into(), serde_json::to_string(&snapshot).unwrap());
    let lose = |revision: u64| {
        let version = store.path().join(format!(".git/refs/hangar/notes/notes/a/rev/{revision}"));
        std::fs::write(version, "1".repeat(40)).unwrap();
    };

    lose(1);
    let restore = undo_plan(&store, &change, mark).unwrap().to_restore;
    assert_eq!((restore[0].0.as_str(), restore[0].2.body.as_str()), ("notes/a", "Antes."));

    // Sem o texto de antes não há o que devolver: o projeto inteiro fica como está.
    lose(2);
    assert!(matches!(undo_plan(&store, &change, mark), Err(Error::Unavailable)));
}

/// Conta as chamadas e nunca muda nada.
struct Counts(std::sync::atomic::AtomicUsize);
impl Model for Counts {
    fn call<'a>(&'a self, _: Call<'a>) -> BoxFut<'a, Result<Reply, ModelError>> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Box::pin(async { Ok(Reply { cost_usd: 0.1, text: NOTHING.to_owned() }) })
    }
}

#[tokio::test]
async fn dream_private_a_night_goes_on_until_the_notes_or_the_limit_run_out() {
    let _guard = TESTS.lock().await;
    let (_temp, app, paths, generation, project, store) = private_app();
    // Cada rodada lê no máximo 128 notas: estas pedem duas.
    for n in 0..130 {
        store
            .save(Draft { id: Some(format!("notes/n{n:03}")), title: format!("n{n:03}"), body: "Regra.".into(), ..Draft::default() })
            .unwrap();
    }
    for (limit, calls) in [(Some(1), 1), (None, 2)] {
        let config = Config { rounds_per_night: limit, ..config() };
        let ctx = ctx(&app, &config, &paths, "night-1", generation);
        let mut saved = State::default();
        saved.projects.insert(project.clone(), Default::default());
        let model = Counts(Default::default());
        assert!(night(&ctx, &[], &mut saved, &project, &Listed::new(), generation, 0, &model).await.unwrap());
        assert_eq!(model.0.into_inner(), calls, "{limit:?}");
        assert_eq!(inputs(&store, &saved, &project).unwrap().pending.is_empty(), limit.is_none());
    }
}

#[tokio::test]
async fn dream_private_a_note_that_cited_several_deleted_ones_is_rewritten_once_and_stays_read() {
    let _guard = TESTS.lock().await;
    let (_temp, app, paths, generation, project, store) = private_app();
    for (id, body) in [
        ("a", "Prazo: dois dias."),
        ("b", "Prazo: dois dias, sempre."),
        ("c", "PR mesclado."),
        ("cita", "Ver [b](b.md) e [[c]]."),
    ] {
        store
            .save(Draft { id: Some(format!("notes/{id}")), title: id.into(), body: body.into(), evidence: Some("conversa/1".into()), ..Draft::default() })
            .unwrap();
    }
    let config = config();
    let ctx = ctx(&app, &config, &paths, "relink-1", generation);
    let mut saved = State::default();
    saved.projects.insert(project.clone(), Default::default());
    let model = Says(
        r#"{"actions":[
            {"op":"merge","keep_id":"notes/a","absorb_ids":["notes/b"],"title":"a","body":"Prazo: dois dias."},
            {"op":"retire","id":"notes/c","reason":"Encerrada"}
        ],"findings":[]}"#,
    );
    let counts = once(&ctx, &mut saved, &project, &Listed::new(), generation, 0, &model).await.unwrap().unwrap();
    assert_eq!(counts, NoteCounts { new: 1, changed: 1, removed: 2 });
    let citing = store.get("notes/cita").unwrap();
    assert_eq!((citing.revision, citing.body.as_str()), (2, "Ver [b](./a.md) e c."));
    // Só o link mudou: a nota continua de quem a escreveu, e o Desfazer a reconhece pelo registro.
    assert_eq!(citing.evidence.as_deref(), Some("conversa/1"));
    // Trocar o link não faz pagar a leitura dela de novo.
    assert!(inputs(&store, &saved, &project).unwrap().pending.is_empty());

    saved.save(&paths.state()).unwrap();
    let (code, undone) = call(&app, "POST", "/api/dream/runs/relink-1/undo", Value::Null).await;
    assert_eq!((code, &undone["results"][0]["ok"]), (200, &json!(true)), "{undone}");
    assert_eq!(store.current_notes().unwrap().iter().filter(|n| n.title == "b").count(), 1);
    assert_eq!(store.get("notes/b").unwrap().validity, Validity::Current);
    assert_eq!(store.get("notes/cita").unwrap().body, "Ver [b](b.md) e [[c]].");
}

#[tokio::test]
async fn dream_private_undo_gives_back_what_someone_wrote_between_two_rounds() {
    let _guard = TESTS.lock().await;
    let (_temp, app, paths, generation, project, store) = private_app();
    let write = |revision: u64, body: &str| {
        store
            .save(Draft { id: Some("notes/a".into()), expected_revision: revision, title: "a".into(), body: body.into(), ..Draft::default() })
            .unwrap();
    };
    write(0, "Antes da noite.");
    let config = config();
    let ctx = ctx(&app, &config, &paths, "between-1", generation);
    let mut saved = State::default();
    saved.projects.insert(project.clone(), Default::default());
    let mut record = night_record(&ctx, &saved, &project);
    let trim = |body: &str| {
        Says(json!({"actions": [{"op":"merge","keep_id":"notes/a","absorb_ids":[],"title":"a","body":body}], "findings": []}).to_string())
    };
    review(&ctx, &mut saved, &project, &Listed::new(), generation, 0, &trim("Rodada um."), &mut record, &Held(Some(BTreeSet::new()))).await.unwrap().unwrap();
    write(2, "Da pessoa.");
    review(&ctx, &mut saved, &project, &Listed::new(), generation, 0, &trim("Rodada dois."), &mut record, &Held(Some(BTreeSet::new()))).await.unwrap().unwrap();
    assert_eq!(store.get("notes/a").unwrap().body, "Rodada dois.");

    undo(&app.hangar_dir, generation, &record, &saved).unwrap();
    assert_eq!(store.get("notes/a").unwrap().body, "Da pessoa.");
}

#[test]
fn dream_private_a_round_that_stops_before_archiving_is_undoable() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let mut live = BTreeMap::new();
    for id in ["notes/fica", "notes/sai"] {
        let note = store
            .save(Draft { id: Some(id.into()), title: id.into(), body: format!("Corpo de {id}."), ..Draft::default() })
            .unwrap();
        live.insert(note.id.clone(), note);
    }
    let mut change = super::super::place("local", "p", None, BTreeMap::new());
    let actions = [
        ConsolidationAction::Merge {
            keep_id: "notes/fica".into(),
            absorb_ids: vec!["notes/sai".into()],
            title: "notes/fica".into(),
            body: "Juntas.".into(),
        },
        // A que recebeu a outra também sai: a marca de arquivada cobre a da gravação.
        ConsolidationAction::Retire { id: "notes/fica".into(), reason: "Encerrada".into() },
    ];
    let stopped = apply_actions(
        &store,
        &actions,
        &BTreeMap::new(),
        "Sonho parou",
        &mut live,
        &mut change,
        &mut layers_at(store.path()),
        &mut NoteCounts::default(),
        &mut BTreeMap::new(),
        &mut BTreeMap::new(),
        &mut |_, _| Err(Error::Unavailable),
    );
    assert!(stopped.is_err());
    assert!(store.get("notes/sai").is_ok() && store.get("notes/fica").is_ok());
    let plan = undo_plan(&store, &change, "Sonho parou").unwrap();
    assert!(plan.to_delete.is_empty());
    let [(id, _, before)] = &plan.to_restore[..] else { panic!("só a gravada volta") };
    assert_eq!((id.as_str(), before.body.as_str()), ("notes/fica", "Corpo de notes/fica."));
}

#[tokio::test]
async fn dream_private_a_session_summary_only_leaves_after_what_it_teaches_is_kept() {
    let _guard = TESTS.lock().await;
    let (_temp, _app, _paths, _generation, _project, store) = private_app();
    let mut live = BTreeMap::new();
    let mut old = store
        .save(Draft { id: Some("sessions/velha".into()), title: "Velha".into(), body: "Ensina.".into(), kind: Kind::Summary, ..Draft::default() })
        .unwrap();
    old.updated_at = chrono::DateTime::UNIX_EPOCH;
    live.insert(old.id.clone(), old);
    let retire = ConsolidationAction::Retire { id: "sessions/velha".into(), reason: "Aproveitado".into() };
    let promote = |body: String| ConsolidationAction::Promote {
        source_id: "sessions/velha".into(),
        target_kind: "note".into(),
        topic: "regra".into(),
        title: "Regra".into(),
        body,
    };
    let apply = |live: &mut BTreeMap<String, Note>, actions: &[ConsolidationAction]| {
        apply_actions(
            &store,
            actions,
            &BTreeMap::new(),
            "Sonho ordem",
            live,
            &mut super::super::place("local", "p", None, BTreeMap::new()),
            &mut layers_at(store.path()),
            &mut NoteCounts::default(),
            &mut BTreeMap::new(),
            &mut BTreeMap::new(),
            &mut |_, _| Ok(()),
        )
        .unwrap()
    };
    // A promoção que não coube segura o resumo.
    assert_eq!(apply(&mut live, &[retire.clone(), promote("x".repeat(NOTE_BODY_BYTES))]), ["sessions/velha"]);
    assert!(store.get("sessions/velha").is_ok());
    // A ordem da resposta não importa.
    assert!(apply(&mut live, &[retire, promote("Regra.".into())]).is_empty());
    assert!(archived(&store, "sessions/velha"));
    assert!(store.get("notes/regra").unwrap().body.starts_with("Regra."));
}

#[tokio::test]
async fn dream_private_what_a_pinned_note_cites_stays() {
    let _guard = TESTS.lock().await;
    let (_temp, app, paths, generation, project, store) = private_app();
    for (id, body, pinned) in [("citada", "Passos.", false), ("solta", "Passos.", false), ("guia", "Ver [[citada]].", true)] {
        store
            .save(Draft { id: Some(format!("notes/{id}")), title: id.into(), body: body.into(), pinned, ..Draft::default() })
            .unwrap();
    }
    let config = config();
    let ctx = ctx(&app, &config, &paths, "pinned-1", generation);
    let mut saved = State::default();
    saved.projects.insert(project.clone(), Default::default());
    let model = Says(
        r#"{"actions":[
            {"op":"retire","id":"notes/citada","reason":"Encerrada"},
            {"op":"retire","id":"notes/solta","reason":"Encerrada"}
        ],"findings":[]}"#,
    );
    let counts = once(&ctx, &mut saved, &project, &Listed::new(), generation, 0, &model).await.unwrap().unwrap();
    assert_eq!(counts.removed, 1);
    assert!(store.get("notes/citada").is_ok() && archived(&store, "notes/solta"));
}

/// Responde a primeira chamada e depois estoura o teto.
struct RunsOut(std::sync::atomic::AtomicUsize);
impl Model for RunsOut {
    fn call<'a>(&'a self, _: Call<'a>) -> BoxFut<'a, Result<Reply, ModelError>> {
        let first = self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0;
        Box::pin(async move {
            if first { Ok(Reply { cost_usd: 0.1, text: NOTHING.to_owned() }) } else { Err(ModelError::Budget { cost_usd: 0.1 }) }
        })
    }
}

#[tokio::test]
async fn dream_private_a_night_that_runs_out_of_budget_after_useful_rounds_is_not_a_failure() {
    let _guard = TESTS.lock().await;
    let (_temp, app, paths, generation, project, store) = private_app();
    for n in 0..130 {
        store
            .save(Draft { id: Some(format!("notes/n{n:03}")), title: format!("n{n:03}"), body: "Regra.".into(), ..Draft::default() })
            .unwrap();
    }
    let config = config();
    let ctx = ctx(&app, &config, &paths, "budget-1", generation);
    let mut saved = State::default();
    saved.projects.insert(project.clone(), Default::default());
    let model = RunsOut(Default::default());
    assert!(night(&ctx, &[], &mut saved, &project, &Listed::new(), generation, 0, &model).await.unwrap());
    assert!(model.0.into_inner() > 1);
}

#[tokio::test]
async fn dream_private_the_archive_is_deleted_when_its_time_is_up_and_the_run_no_longer_undoes() {
    let _guard = TESTS.lock().await;
    let (_temp, app, paths, generation, project, store) = private_app();
    for id in ["sai", "fica"] {
        store.save(Draft { id: Some(format!("notes/{id}")), title: id.into(), body: "Passos.".into(), ..Draft::default() }).unwrap();
    }
    let config = config();
    let ctx = ctx(&app, &config, &paths, "prazo-1", generation);
    let mut saved = State::default();
    saved.projects.insert(project.clone(), Default::default());
    let mut record = night_record(&ctx, &saved, &project);
    let model = Says(r#"{"actions":[{"op":"retire","id":"notes/sai","reason":"Encerrada"}],"findings":[]}"#);
    review(&ctx, &mut saved, &project, &Listed::new(), generation, 0, &model, &mut record, &Held(Some(BTreeSet::new()))).await.unwrap().unwrap();
    drop_archived(&ctx, generation, &project, chrono::DateTime::UNIX_EPOCH).unwrap();
    assert!(archived(&store, "notes/sai"));
    drop_archived(&ctx, generation, &project, chrono::DateTime::<chrono::Utc>::MAX_UTC).unwrap();
    assert!(store.is_deleted("notes/sai").unwrap());
    assert_eq!(store.get("notes/fica").unwrap().validity, Validity::Current);
    assert_eq!(undo(&app.hangar_dir, generation, &record, &saved), Err("dream_memory_changed".into()));
    // O detalhe da noite continua mostrando o que saiu.
    show_review(&app.hangar_dir, generation, &mut record);
    let place = &record.places[0];
    assert_eq!((place.before["notes/sai"].as_str(), place.after["notes/sai"].as_str()), ("Passos.", ""));
}

/// As ações de um lote sobre `live`, com o que a rodada recusou.
fn applied(store: &Store, live: &mut BTreeMap<String, Note>, sources: &BTreeMap<String, Source>, actions: &[ConsolidationAction]) -> Vec<String> {
    apply_actions(
        store,
        actions,
        sources,
        "Sonho lote",
        live,
        &mut super::super::place("local", "p", None, BTreeMap::new()),
        &mut layers_at(store.path()),
        &mut NoteCounts::default(),
        &mut BTreeMap::new(),
        &mut BTreeMap::new(),
        &mut |_, _| Ok(()),
    )
    .unwrap()
}

#[test]
fn dream_private_a_superseded_source_leaves_after_its_promotion() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let mut live = BTreeMap::new();
    for (id, kind) in [("sessions/velha", Kind::Summary), ("notes/nova", Kind::Note), ("notes/final", Kind::Note)] {
        let note = store.save(Draft { id: Some(id.into()), title: id.into(), body: "Ensina.".into(), kind, ..Draft::default() }).unwrap();
        live.insert(note.id.clone(), note);
    }
    let actions = [
        ConsolidationAction::Supersede { old_id: "sessions/velha".into(), new_id: "notes/nova".into(), reason: "Superada".into() },
        ConsolidationAction::Promote {
            source_id: "sessions/velha".into(),
            target_kind: "note".into(),
            topic: "regra".into(),
            title: "Regra".into(),
            body: "Regra.".into(),
        },
        // A substituta também sai, antes: vale a que ficou no lugar dela.
        ConsolidationAction::Merge { keep_id: "notes/final".into(), absorb_ids: vec!["notes/nova".into()], title: "Final".into(), body: "Juntas.".into() },
    ];
    assert!(applied(&store, &mut live, &BTreeMap::new(), &actions).is_empty());
    assert_eq!(store.get("notes/regra").unwrap().body, "Regra.\n\nOrigem: [sessions/velha](./final.md)");
    assert!(archived(&store, "sessions/velha"));
}

#[test]
fn dream_private_a_promotion_never_lands_on_a_note_leaving_in_the_same_batch() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let mut live = BTreeMap::new();
    for (id, evidence) in [("notes/regra", Some("Sonho antes")), ("notes/junta", None), ("inbox/ideia", None)] {
        let kind = if id.starts_with("inbox/") { Kind::Inbox } else { Kind::Note };
        let note = store
            .save(Draft { id: Some(id.into()), title: id.into(), body: "Corpo.".into(), kind, evidence: evidence.map(str::to_owned), ..Draft::default() })
            .unwrap();
        live.insert(note.id.clone(), note);
    }
    let sources = live.iter().map(|(id, note)| (id.clone(), source_of(note))).collect();
    let actions = [
        ConsolidationAction::Merge { keep_id: "notes/junta".into(), absorb_ids: vec!["notes/regra".into()], title: "Junta".into(), body: "Juntas.".into() },
        ConsolidationAction::Promote {
            source_id: "inbox/ideia".into(),
            target_kind: "note".into(),
            topic: "regra".into(),
            title: "Regra".into(),
            body: "Nova regra.".into(),
        },
    ];
    applied(&store, &mut live, &sources, &actions);
    assert!(archived(&store, "notes/regra"));
    assert_eq!(store.get("notes/regra-2").unwrap().body, "Nova regra.");
}

#[test]
fn dream_private_a_summary_that_went_idle_reopens_the_sweep_once() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    store
        .save(Draft { id: Some("sessions/parada".into()), title: "Parada".into(), body: "Ensina.".into(), kind: Kind::Summary, ..Draft::default() })
        .unwrap();
    let mut state = State::default();
    let key = cursor("p", "sessions/parada");
    state.cursors.insert(key.clone(), 1);
    let read = |state: &State| {
        let mut inputs = inputs(&store, state, "p").unwrap();
        inputs.notes[0].updated_at = chrono::DateTime::UNIX_EPOCH;
        select(&store, inputs, None).unwrap().sources.len()
    };
    assert_eq!(read(&state), 1);
    state.swept.insert(key, 1);
    assert_eq!(read(&state), 0);
}

#[test]
fn dream_private_what_a_pinned_report_cites_counts_as_pinned() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let report = format!("{SESSION_DREAM_PREFIX}aa");
    store
        .save(Draft {
            id: Some(report.clone()),
            title: "Relatório".into(),
            body: "Ver [a](/notes/a.md).".into(),
            kind: Kind::Summary,
            pinned: true,
            evidence: Some("Sonho x".into()),
            ..Draft::default()
        })
        .unwrap();
    let read = inputs(&store, &State::default(), "p").unwrap();
    assert!(read.notes.is_empty());
    assert_eq!(read.pinned, [report]);
}
