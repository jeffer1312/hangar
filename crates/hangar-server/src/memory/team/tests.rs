use std::sync::Mutex;

use axum::{
    body::{Body, to_bytes},
    extract::ConnectInfo,
    http::{Request as Http, StatusCode},
};
use hangar_memory::{
    project, settings,
    store::{Draft as Note, Store},
};
use tower::ServiceExt;

use super::*;
use crate::memory::{
    self,
    tests::{headless, state},
};

struct Machine {
    home: tempfile::TempDir,
    st: Arc<MemoryState>,
    directory: Directory,
    scope: String,
    requests: Arc<Mutex<Vec<Value>>>,
}

impl Machine {
    fn new(account: &str, project_name: &str) -> Self {
        let home = tempfile::tempdir().unwrap();
        headless(home.path(), project_name);
        let st = Arc::new(state(home.path()));
        let scope = project::resolve(
            &st.hangar_dir.join("memory"),
            &home.path().join(project_name),
        )
        .unwrap();
        let directory = Directory {
            org: "empresa".into(),
            account: account.into(),
            address: format!("https://{project_name}--guest.{account}.hangar.dev.br"),
            members: vec!["ana".into(), "bia".into(), "caio".into()],
            memberships: ["ana", "bia", "caio"]
                .into_iter()
                .map(|id| (id.to_owned(), hangar_core::ids::sha256_hex(id.as_bytes())))
                .collect(),
        };
        Self {
            home,
            st,
            directory,
            scope,
            requests: Default::default(),
        }
    }

    fn connect(&self, peer: &Self) {
        let requests = self.requests.clone();
        let expected = peer.directory.address.clone();
        let remote = Arc::downgrade(&peer.st);
        self.st
            .team_transport
            .mock(self.directory.clone(), move |address, path, body| {
                let target = remote.upgrade().unwrap();
                assert_eq!(address, expected);
                requests.lock().unwrap().push(body.clone());
                Box::pin(async move { exchange::dispatch(&target, &path, body).await })
            });
    }

    fn private(&self) -> Store {
        Store::new(
            &self
                .home
                .path()
                .join(".hangar/memory/private")
                .join(&self.scope),
        )
    }

    async fn send(&self, command: Value, expected: StatusCode) -> Value {
        let body = json!({"action":"team","command":command,"session":"tema","lifecycle_id":"k:0123456789abcdef0123456789abcdef","scope_id":self.scope});
        let req = Http::post("/api/memory")
            .extension(ConnectInfo(
                "127.0.0.1:2200".parse::<std::net::SocketAddr>().unwrap(),
            ))
            .body(Body::from(body.to_string()))
            .unwrap();
        let res = memory::router(self.st.clone()).oneshot(req).await.unwrap();
        let status = res.status();
        let data: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 1024 * 1024).await.unwrap()).unwrap();
        assert_eq!(status, expected, "{}", data["code"]);
        data
    }

    async fn ok(&self, command: Value) -> Value {
        self.send(command, StatusCode::OK).await
    }

    /// A página do dono: `POST /api/memory/team`, sem sessão.
    async fn page(&self, body: Value, from: &str, expected: StatusCode) -> Value {
        let req = Http::post(PATH)
            .extension(ConnectInfo(
                from.parse::<std::net::SocketAddr>().unwrap(),
            ))
            .body(Body::from(body.to_string()))
            .unwrap();
        let res = memory::router(self.st.clone()).oneshot(req).await.unwrap();
        let status = res.status();
        let data: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 1024 * 1024).await.unwrap()).unwrap();
        assert_eq!(status, expected, "{}", data["code"]);
        data
    }

    async fn owner(&self, project: &str, command: Value) -> Value {
        self.page(
            json!({"project":project,"command":command}),
            "127.0.0.1:2200",
            StatusCode::OK,
        )
        .await
    }

    /// Outro projeto nesta máquina, com uma nota para existir na lista.
    fn second_project(&self, name: &str) -> String {
        let cwd = self.home.path().join(name);
        std::fs::create_dir_all(&cwd).unwrap();
        let id = project::resolve(&self.st.hangar_dir.join("memory"), &cwd).unwrap();
        Store::new(&self.home.path().join(".hangar/memory/private").join(&id))
            .save(Note {
                title: "Existe".into(),
                body: "Projeto com nota.".into(),
                ..Default::default()
            })
            .unwrap();
        id
    }
}

fn draft() -> Value {
    json!({"id":null,"expected_revision":0,"title":"Entrada","body":"Preferir a porta leste.","rationale":"Evita fila.","applies_to":"Recepção"})
}

async fn start(admin: &Machine, user: &Machine) -> (Value, Value) {
    admin.connect(user);
    user.connect(admin);
    let created = admin
        .ok(json!({"op":"create","org":"empresa","name":"Recepção"}))
        .await;
    let project = &created["binding"]["project"];
    let card = &created["binding"]["card"];
    assert_eq!(created["registry"]["role"], "admin");
    user.send(json!({"op":"join","card":card}), StatusCode::FORBIDDEN)
        .await;
    admin
        .ok(json!({"op":"grant","membership_tag":created["membership_tags"]["bia"],"project":project,"account":"bia","role":"publisher"}))
        .await;
    let joined = user.ok(json!({"op":"join","card":card})).await;
    assert_eq!(joined["registry"]["role"], "publisher");
    assert_eq!(joined["binding"]["project"], *project);
    (project.clone(), card.clone())
}

#[tokio::test]
async fn decisions_are_independent_from_notes_and_only_the_confirmed_text_crosses_the_network() {
    let admin = Machine::new("ana", "portal");
    let user = Machine::new("bia", "atendimento");
    let (project, _) = start(&admin, &user).await;
    let note = user
        .private()
        .save(Note {
            title: "Pessoal".into(),
            body: "Conteúdo reservado.".into(),
            ..Default::default()
        })
        .unwrap();
    let proposal = draft();
    user.ok(json!({"op":"draft","project":project,"draft":proposal}))
        .await;
    let review = user
        .ok(json!({"op":"preview","project":project,"draft":proposal}))
        .await;
    let preview = &review["registry"]["preview"];
    assert_eq!(preview["draft"], proposal);
    let token = &preview["token"];
    assert!(token.is_string());
    let mut changed = proposal.clone();
    changed["body"] = json!("Usar a entrada sul.");
    user.send(
        json!({"op":"publish","project":project,"draft":changed,"token":token}),
        StatusCode::CONFLICT,
    )
    .await;
    {
        let sent = user.requests.lock().unwrap();
        assert!(
            sent.iter()
                .all(|value| !value.to_string().contains("porta leste"))
        );
        assert!(
            sent.iter()
                .all(|value| !value.to_string().contains("entrada sul"))
        );
    }
    let publish = json!({"op":"publish","project":project,"draft":proposal,"token":token});
    let saved = user.ok(publish.clone()).await;
    assert!(saved["draft"].is_null());
    assert_eq!(
        user.ok(publish).await["registry"]["sequence"],
        saved["registry"]["sequence"]
    );
    let decision = &saved["registry"]["decisions"][0];
    assert_eq!(decision["author"], "bia");
    assert_eq!(decision["revision"], 1);
    user.private().delete(&note.id, 1).unwrap();
    let found = admin
        .ok(json!({"op":"search","project":project,"query":"leste"}))
        .await;
    assert_eq!(found["registry"]["decisions"][0]["body"], proposal["body"]);
    assert!(admin.private().current_notes().unwrap().is_empty());
    assert!(user.private().current_notes().unwrap().is_empty());
    assert!(
        user.requests
            .lock()
            .unwrap()
            .iter()
            .all(|input| !input.to_string().contains("reservado"))
    );
    let removed = admin
        .ok(json!({"op":"withdraw","project":project,"id":decision["id"],"expected_revision":1}))
        .await;
    assert_eq!(removed["registry"]["decisions"], json!([]));
    assert_eq!(
        user.ok(json!({"op":"status"})).await["registry"]["decisions"],
        json!([])
    );
}

#[tokio::test]
async fn another_project_a_guest_and_a_removed_member_cannot_access_the_registry() {
    let mut admin = Machine::new("ana", "portal");
    let user = Machine::new("bia", "local");
    let (project, card) = start(&admin, &user).await;
    let other = Machine::new("ana", "outro");
    other.connect(&user);
    let second = other
        .ok(json!({"op":"create","org":"empresa","name":"Outro"}))
        .await;
    let different = second["binding"]["project"].clone();
    user.send(
        json!({"op":"search","project":different,"query":""}),
        StatusCode::CONFLICT,
    )
    .await;
    let outsider = Machine::new("caio", "terceiro");
    outsider.connect(&admin);
    outsider
        .send(json!({"op":"join","card":card}), StatusCode::FORBIDDEN)
        .await;
    let foreign = Machine::new("bia", "outra");
    foreign.connect(&other);
    foreign
        .send(
            json!({"op":"join","card":second["binding"]["card"]}),
            StatusCode::FORBIDDEN,
        )
        .await;
    let preview = user
        .ok(json!({"op":"preview","project":project,"draft":draft()}))
        .await;
    let token = &preview["registry"]["preview"]["token"];
    admin.directory.members.retain(|id| id != "bia");
    admin.directory.memberships.remove("bia");
    admin.connect(&user);
    user.send(
        json!({"op":"publish","project":project,"draft":draft(),"token":token}),
        StatusCode::FORBIDDEN,
    )
    .await;
    assert!(user.ok(json!({"op":"status"})).await["registry"].is_null());
    admin.directory.members.push("bia".into());
    admin
        .directory
        .memberships
        .insert("bia".into(), hangar_core::ids::sha256_hex(b"bia"));
    admin.connect(&user);
    assert!(user.ok(json!({"op":"status"})).await["registry"].is_null());
    for path in [transport::EXCHANGE, transport::PROOF] {
        let req = Http::post(path)
            .header("authorization", "Bearer convidado")
            .body(Body::from("{}"))
            .unwrap();
        assert_eq!(
            guest_router(admin.st.clone())
                .oneshot(req)
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
    }
    let req = Http::post("/api/memory").body(Body::empty()).unwrap();
    assert_eq!(
        guest_router(admin.st.clone())
            .oneshot(req)
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn offline_draft_stays_local_and_beta_off_refuses_all_exchange() {
    let admin = Machine::new("ana", "portal");
    let user = Machine::new("bia", "local");
    let (project, _) = start(&admin, &user).await;
    user.st
        .team_transport
        .mock(user.directory.clone(), |_, _, _| {
            Box::pin(async { Err(Error::Unavailable) })
        });
    user.ok(json!({"op":"draft","project":project,"draft":draft()}))
        .await;
    let local = user.ok(json!({"op":"status"})).await;
    assert_eq!(local["online"], false);
    assert!(local["registry"].is_null());
    assert_eq!(local["draft"], draft());
    assert!(user.private().current_notes().unwrap().is_empty());
    user.send(
        json!({"op":"preview","project":project,"draft":draft()}),
        StatusCode::SERVICE_UNAVAILABLE,
    )
    .await;
    let mut confidential = draft();
    confidential["body"] = json!("Ver [[nota-pessoal]].");
    user.send(
        json!({"op":"preview","project":project,"draft":confidential}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    settings::set(&admin.st.hangar_dir, false).unwrap();
    for path in [transport::EXCHANGE, transport::PROOF] {
        assert!(matches!(
            exchange::dispatch(&admin.st, path, json!({})).await,
            Err(Error::Disabled)
        ));
    }
    user.connect(&admin);
    assert!(user.ok(json!({"op":"status"})).await["registry"].is_null());
    settings::set(&user.st.hangar_dir, false).unwrap();
    user.send(json!({"op":"status"}), StatusCode::FORBIDDEN)
        .await;
}

#[tokio::test]
async fn an_unobserved_reentry_needs_a_new_grant_and_a_new_preview() {
    let mut admin = Machine::new("ana", "portal");
    let mut user = Machine::new("bia", "local");
    let (project, _) = start(&admin, &user).await;
    let review = user
        .ok(json!({"op":"preview","project":project,"draft":draft()}))
        .await;
    let old = &review["registry"]["preview"]["token"];
    let previous = admin.ok(json!({"op":"status"})).await;
    for node in [&mut admin, &mut user] {
        node.directory
            .memberships
            .insert("bia".into(), hangar_core::ids::sha256_hex(b"outro-vinculo"));
    }
    user.connect(&admin);
    admin.connect(&user);
    assert!(user.ok(json!({"op":"status"})).await["registry"].is_null());
    admin.send(
        json!({"op":"grant","membership_tag":previous["membership_tags"]["bia"],"project":project,"account":"bia","role":"publisher"}),
        StatusCode::CONFLICT,
    ).await;
    let current = admin.ok(json!({"op":"status"})).await;
    admin
        .ok(json!({"op":"grant","membership_tag":current["membership_tags"]["bia"],"project":project,"account":"bia","role":"publisher"}))
        .await;
    user.send(
        json!({"op":"publish","project":project,"draft":draft(),"token":old}),
        StatusCode::CONFLICT,
    )
    .await;
    let restored = user.ok(json!({"op":"status"})).await;
    assert_eq!(restored["registry"]["role"], "publisher");
    assert_eq!(restored["registry"]["decisions"], json!([]));
}

#[tokio::test]
async fn only_the_same_administrator_can_recover_the_address() {
    let mut admin = Machine::new("ana", "portal");
    let user = Machine::new("bia", "local");
    let (project, initial) = start(&admin, &user).await;
    admin.directory.address = "https://nova--guest.ana.hangar.dev.br".into();
    admin.connect(&user);
    assert!(admin.ok(json!({"op":"status"})).await["registry"].is_null());
    let recover = json!({"op":"recover","project":project});
    let saved = admin.ok(recover.clone()).await;
    assert_eq!(saved["registry"]["role"], "admin");
    assert_ne!(saved["binding"]["card"], initial);
    assert_eq!(saved["binding"]["project"], project);
    user.send(recover.clone(), StatusCode::FORBIDDEN).await;
    admin
        .directory
        .memberships
        .insert("ana".into(), hangar_core::ids::sha256_hex(b"substituta"));
    admin.connect(&user);
    admin.send(recover, StatusCode::FORBIDDEN).await;
}

#[tokio::test]
async fn offline_status_never_returns_a_binding_removed_during_the_request() {
    let admin = Machine::new("ana", "portal");
    let user = Machine::new("bia", "local");
    let (project, _) = start(&admin, &user).await;
    user.ok(json!({"op":"draft","project":project,"draft":draft()}))
        .await;
    let observed = Arc::new(tokio::sync::Notify::new());
    let resume = Arc::new(tokio::sync::Notify::new());
    let (started, ready) = (observed.clone(), resume.clone());
    user.st
        .team_transport
        .mock(user.directory.clone(), move |_, _, _| {
            let ready = ready.clone();
            started.notify_one();
            Box::pin(async move {
                ready.notified().await;
                Err(Error::Unavailable)
            })
        });
    let status = user.send(json!({"op":"status"}), StatusCode::CONFLICT);
    let leave = async {
        observed.notified().await;
        let saved = user.ok(json!({"op":"leave","project":project})).await;
        assert!(saved["binding"].is_null() && saved["draft"].is_null());
        resume.notify_one();
    };
    let (stale, ()) = tokio::join!(status, leave);
    assert_eq!(stale["code"], "memory_conflict");
    assert!(stale.get("draft").is_none());
}

#[tokio::test]
async fn grant_rechecks_the_membership_after_a_slower_status_request() {
    let admin = Machine::new("ana", "portal");
    let user = Machine::new("bia", "local");
    start(&admin, &user).await;
    let status = admin.ok(json!({"op":"status"})).await;
    let previous = status["membership_tags"]["bia"]
        .as_str()
        .unwrap()
        .to_owned();
    let project = status["binding"]["project"].clone();
    let (began, started) = tokio::sync::oneshot::channel();
    let (resume, release) = tokio::sync::oneshot::channel();
    *admin.st.team_transport.pause_directory.lock().unwrap() = Some((began, release));
    let status = admin.ok(json!({"op":"status"}));
    let change = async {
        started.await.unwrap();
        let mut replacement = admin.directory.clone();
        replacement.memberships.insert("bia".into(), "c".repeat(64));
        admin.st.team_transport.mock(replacement, |_, _, _| {
            Box::pin(async { Err(Error::Unavailable) })
        });
        let grant = admin.send(
            json!({"op":"grant","project":project,"membership_tag":previous,"account":"bia","role":"reader"}),
            StatusCode::CONFLICT,
        );
        tokio::pin!(grant);
        let response = futures_util::poll!(&mut grant);
        resume.send(()).unwrap();
        if let std::task::Poll::Ready(done) = response {
            return done;
        }
        grant.await
    };
    let (seen, changed) = tokio::join!(status, change);
    assert_eq!(seen["registry"]["role"], "admin");
    assert_eq!(changed["code"], "memory_conflict");
    let actual = admin.ok(json!({"op":"status"})).await;
    assert_ne!(actual["membership_tags"]["bia"], previous);
    assert_eq!(
        actual["registry"]["audience"],
        json!([{"account":"ana","role":"admin"}])
    );
}


fn team_draft(title: &str) -> Draft {
    let mut value = draft();
    value["title"] = json!(title);
    serde_json::from_value(value).unwrap()
}

#[tokio::test]
async fn drafts_list_each_project_with_who_prepared_it() {
    let machine = Machine::new("ana", "portal");
    machine
        .private()
        .save(Note {
            title: "Existe".into(),
            body: "Projeto com nota.".into(),
            ..Default::default()
        })
        .unwrap();
    let other = machine.second_project("atendimento");
    let typed = machine
        .owner(&machine.scope, json!({"op":"draft","draft":draft()}))
        .await;
    assert_eq!(typed["draft"], draft());
    assert!(matches!(
        share_draft(&machine.st, &other, team_draft("Da nota"), Some("claude"), false).await,
        Ok(_)
    ));
    assert!(matches!(
        share_draft(&machine.st, &other, team_draft("Outra"), Some("codex"), false).await,
        Err(ShareError::DraftExists)
    ));
    let listed = machine
        .page(json!({"command":"drafts"}), "127.0.0.1:2200", StatusCode::OK)
        .await;
    let drafts = listed["drafts"].as_array().unwrap();
    assert_eq!(drafts.len(), 2);
    let by = |id: &str| drafts.iter().find(|d| d["project"] == id).unwrap().clone();
    let mine = by(&machine.scope);
    assert!(mine["source"].is_null());
    assert_eq!(mine["draft"]["title"], "Entrada");
    let shared = by(&other);
    assert_eq!(shared["source"], "claude");
    assert_eq!(shared["draft"]["title"], "Da nota");
    assert!(matches!(
        share_draft(&machine.st, &other, team_draft("Outra"), Some("codex"), true).await,
        Ok(_)
    ));
    let replaced = machine
        .page(json!({"command":{"op":"drafts"}}), "127.0.0.1:2200", StatusCode::OK)
        .await;
    let shared = replaced["drafts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["project"] == other)
        .unwrap()
        .clone();
    assert_eq!(shared["source"], "codex");
    assert_eq!(shared["draft"]["title"], "Outra");
    machine
        .owner(&other, json!({"op":"draft","draft":null}))
        .await;
    assert!(
        !machine
            .home
            .path()
            .join(".hangar/memory/team-local")
            .join(format!("{other}.source.json"))
            .exists()
    );
}

#[tokio::test]
async fn the_page_publishes_by_project_only_after_preview_and_token() {
    let admin = Machine::new("ana", "portal");
    let user = Machine::new("bia", "atendimento");
    let (project, _) = start(&admin, &user).await;
    let local = user.scope.clone();
    let body = |command: Value| json!({"project":local,"command":command});
    user.page(
        body(json!({"op":"publish","project":project,"draft":draft(),"token":"sem-previa"})),
        "127.0.0.1:2200",
        StatusCode::CONFLICT,
    )
    .await;
    let review = user
        .owner(&local, json!({"op":"preview","project":project,"draft":draft()}))
        .await;
    let token = review["registry"]["preview"]["token"].clone();
    assert!(token.is_string());
    user.page(
        body(json!({"op":"publish","project":project,"draft":draft(),"token":"outro"})),
        "127.0.0.1:2200",
        StatusCode::CONFLICT,
    )
    .await;
    let saved = user
        .owner(&local, json!({"op":"publish","project":project,"draft":draft(),"token":token}))
        .await;
    assert_eq!(saved["registry"]["decisions"][0]["title"], "Entrada");
    let other_card = json!({"op":"search","project":"f".repeat(64),"query":""});
    user.page(body(other_card), "127.0.0.1:2200", StatusCode::CONFLICT)
        .await;
    let published = admin
        .page(json!({"command":"published"}), "127.0.0.1:2200", StatusCode::OK)
        .await;
    let item = &published["items"][0];
    assert_eq!(item["project"], admin.scope);
    assert_eq!(item["org"], "empresa");
    assert_eq!(item["org_name"], "empresa");
    assert_eq!(item["online"], true);
    assert_eq!(item["decisions"][0]["body"], draft()["body"]);
}

#[tokio::test]
async fn the_page_refuses_agents_other_devices_and_unknown_projects() {
    let machine = Machine::new("ana", "portal");
    machine
        .private()
        .save(Note {
            title: "Existe".into(),
            body: "Projeto com nota.".into(),
            ..Default::default()
        })
        .unwrap();
    let status = json!({"project":machine.scope,"command":{"op":"draft","draft":draft()}});
    let req = Http::post(PATH)
        .extension(ConnectInfo(
            "127.0.0.1:2200".parse::<std::net::SocketAddr>().unwrap(),
        ))
        .header("x-hangar-session", "tema")
        .body(Body::from(status.to_string()))
        .unwrap();
    let res = memory::router(machine.st.clone()).oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    let refused = machine
        .page(status.clone(), "192.168.0.20:2200", StatusCode::FORBIDDEN)
        .await;
    assert_eq!(refused["code"], "memory_private");
    machine
        .page(json!({"command":"drafts"}), "192.168.0.20:2200", StatusCode::FORBIDDEN)
        .await;
    let unknown = machine
        .page(
            json!({"project":"e".repeat(64),"command":{"op":"draft","draft":draft()}}),
            "127.0.0.1:2200",
            StatusCode::FORBIDDEN,
        )
        .await;
    assert_eq!(unknown["code"], "memory_unknown_project");
    assert!(
        machine.owner(&machine.scope, json!({"op":"status"})).await["binding"].is_null()
    );
    assert!(
        machine.page(json!({"command":"drafts"}), "127.0.0.1:2200", StatusCode::OK).await
            ["drafts"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

fn source_file(machine: &Machine, id: &str) -> std::path::PathBuf {
    machine
        .home
        .path()
        .join(".hangar/memory/team-local")
        .join(format!("{id}.source.json"))
}

#[tokio::test]
async fn a_new_draft_never_inherits_an_old_source() {
    let machine = Machine::new("ana", "portal");
    let id = machine.second_project("atendimento");
    // Origem que sobrou sem rascunho, como depois de uma falha antiga.
    std::fs::create_dir_all(source_file(&machine, &id).parent().unwrap()).unwrap();
    std::fs::write(source_file(&machine, &id), br#"{"source":"claude"}"#).unwrap();
    machine
        .owner(&id, json!({"op":"draft","draft":draft()}))
        .await;
    assert!(!source_file(&machine, &id).exists());
    assert!(matches!(
        share_draft(&machine.st, &id, team_draft("Da nota"), Some("claude"), true).await,
        Ok(_)
    ));
    assert!(source_file(&machine, &id).exists());
    assert!(matches!(
        share_draft(&machine.st, &id, team_draft("Do dono"), None, true).await,
        Ok(_)
    ));
    assert!(!source_file(&machine, &id).exists());
    let listed = machine
        .page(json!({"command":"drafts"}), "127.0.0.1:2200", StatusCode::OK)
        .await;
    assert_eq!(listed["drafts"][0]["draft"]["title"], "Do dono");
    assert!(listed["drafts"][0]["source"].is_null());
}

#[tokio::test]
async fn an_unreadable_source_keeps_the_draft_in_the_list() {
    let machine = Machine::new("ana", "portal");
    let id = machine.second_project("atendimento");
    assert!(matches!(
        share_draft(&machine.st, &id, team_draft("Da nota"), Some("claude"), false).await,
        Ok(_)
    ));
    std::fs::write(source_file(&machine, &id), b"{quebrado").unwrap();
    let listed = machine
        .page(json!({"command":"drafts"}), "127.0.0.1:2200", StatusCode::OK)
        .await;
    assert_eq!(listed["drafts"][0]["project"], id);
    assert!(listed["drafts"][0]["source"].is_null());
    assert_eq!(listed["unreadable"], json!([id]));
}
