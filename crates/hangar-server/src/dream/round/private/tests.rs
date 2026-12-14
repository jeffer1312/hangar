use super::*;
use crate::dream::tests::{TESTS, call, state};
use crate::dream::{Paths, load_state};
use hangar_dream::config::Config;
use hangar_dream::run::{BoxFut, Call, ModelError, Reply};
use hangar_memory::{
    settings,
    store::{Draft, Store},
};
use serde_json::{Value, json};

struct Review;
impl Model for Review {
    fn call<'a>(&'a self, _: Call<'a>) -> BoxFut<'a, Result<Reply, ModelError>> {
        Box::pin(async {
            Ok(Reply {
                cost_usd: 0.1,
                text: r#"[{"kind":"decision","ids":["origin"],"detail":"Conservar o prazo."}]"#
                    .into(),
            })
        })
    }
}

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
        let temp = tempfile::tempdir().unwrap();
        let app = state(temp.path());
        let paths = Paths::of(&app);
        let generation = settings::set(&app.hangar_dir, true).unwrap().generation;
        let key = "a".repeat(64);
        let project = format!("memory:{key}");
        let store = Store::new(&app.hangar_dir.join("memory/private").join(key));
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
        let config = Config {
            api_key: "teste".into(),
            machine: "local".into(),
            ..Config::default()
        };
        let ctx = Ctx {
            st: &app,
            config: &config,
            me: "local",
            run_id: "private-check",
            now: chrono::DateTime::UNIX_EPOCH,
            accounts: &[],
            account_dirs: &[],
            scrub: &str::to_string,
            paths: &paths,
            generation,
        };
        let counts = review(&ctx, &mut saved, &project, generation, 0, &Review)
            .await
            .unwrap();
        assert_eq!(counts.unwrap().new, 1);
        assert!(
            review(&ctx, &mut saved, &project, generation, 0, &Review)
                .await
                .unwrap()
                .is_none()
        );
        saved.save(&paths.state()).unwrap();
        assert!(!saved.cursors.is_empty());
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
        assert_eq!(store.get(&summary.id).is_ok(), edited);
        assert_eq!(store.get("origin").unwrap().revision, 1);
        assert!(!temp.path().join(".claude/projects").exists());
    }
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
    let temp = tempfile::tempdir().unwrap();
    let app = state(temp.path());
    let paths = Paths::of(&app);
    let generation = settings::set(&app.hangar_dir, true).unwrap().generation;
    let key = "a".repeat(64);
    let project = format!("memory:{key}");
    let store = Store::new(&app.hangar_dir.join("memory/private").join(key));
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
    let config = Config {
        api_key: "teste".into(),
        machine: "local".into(),
        ..Config::default()
    };
    let ctx = Ctx {
        st: &app,
        config: &config,
        me: "local",
        run_id: "private-race",
        now: chrono::DateTime::UNIX_EPOCH,
        accounts: &[],
        account_dirs: &[],
        scrub: &str::to_string,
        paths: &paths,
        generation,
    };
    let model = EditingModel(store);
    assert_eq!(
        review(&ctx, &mut saved, &project, generation, 0, &model)
            .await
            .unwrap_err(),
        "dream_memory_changed"
    );
    assert!(saved.cursors.is_empty());
    assert_eq!(model.0.current_notes().unwrap().len(), 1);
    assert_eq!(model.0.get("origin").unwrap().body, "Três dias.");
}

#[tokio::test]
async fn memory_replication_preserves_the_review_without_feeding_it_back_into_dream() {
    let _guard = TESTS.lock().await;
    let root = tempfile::tempdir().unwrap();
    let app = state(root.path());
    let paths = Paths::of(&app);
    let generation = settings::set(&app.hangar_dir, true).unwrap().generation;
    let key = "a".repeat(64);
    let project = format!("memory:{key}");
    let origin = Store::new(&app.hangar_dir.join("memory/private").join(key));
    let destination = Store::new(&root.path().join("notebook"));
    let mut saved = State::default();
    saved.projects.insert(project.clone(), Default::default());
    let config = Config {
        api_key: "teste".into(),
        machine: "local".into(),
        ..Config::default()
    };
    let ctx = Ctx {
        st: &app,
        config: &config,
        me: "local",
        run_id: "private-sync",
        now: chrono::DateTime::UNIX_EPOCH,
        accounts: &[],
        account_dirs: &[],
        scrub: &str::to_string,
        paths: &paths,
        generation,
    };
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
    let counts = review(&ctx, &mut saved, &project, generation, 0, &Review)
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
    assert!(select(candidates).0.is_empty());

    let edited = Store::new(&root.path().join("outro"));
    replica::apply(&edited, &channel, copy).unwrap();
    edited
        .save(Draft {
            expected_revision: 1,
            body: "Prazo alterado".into(),
            ..draft
        })
        .unwrap();
    let (sources, _) = select(inputs(&edited, &foreign, notebook).unwrap());
    assert_eq!(sources["origin"].body, "Prazo alterado");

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
    let (sources, pending) = select(inputs(&destination, &foreign, notebook).unwrap());
    assert_eq!(sources.len(), 1);
    assert!(pending.contains("origin"));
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
