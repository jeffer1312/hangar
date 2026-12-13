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
        assert!(summary.body.contains("[[origin]]"));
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

#[test]
fn memory_replication_preserves_the_review_without_feeding_it_back_into_dream() {
    use hangar_memory::replica::{self, Cursor};

    let root = tempfile::tempdir().unwrap();
    let origin = Store::new(&root.path().join("desktop"));
    let destination = Store::new(&root.path().join("notebook"));
    for (id, kind, evidence) in [
        ("fonte", Kind::Decision, None),
        ("dream-resumo", Kind::Summary, Some("Sonho 12".to_owned())),
    ] {
        origin.save(Draft {
            id: Some(id.into()),
            title: "Prazo".into(),
            body: "Conservar o prazo.".into(),
            kind,
            evidence,
            ..Draft::default()
        }).unwrap();
    }
    let copy = replica::batch(&origin, &Cursor::default(), 180 * 1024).unwrap();
    let channel = "f".repeat(64);
    replica::apply(&destination, &channel, copy.clone()).unwrap();
    replica::apply(&destination, &channel, copy).unwrap();
    assert_eq!(destination.current_notes().unwrap().len(), 2);
    let sources = inputs(&destination).unwrap();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].id, "fonte");
}
