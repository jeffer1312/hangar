use std::fs;

use axum::{
    body::{Body, to_bytes},
    extract::{ConnectInfo, State},
    http::{Request, StatusCode},
};
use hangar_memory::{
    project,
    store::{Draft, Store},
};
use serde_json::{Value, json};
use tower::ServiceExt;

use super::*;
use crate::memory::{
    self,
    replication::Book,
    tests::{headless, state_with},
};
use crate::host::testing::TestHost;

/// O portão do dono que o servidor põe na frente destas rotas.
async fn owner_only(
    State(st): State<Arc<MemoryState>>,
    ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    match st.edge.owner_gate(peer, &req).await {
        Ok(_) => next.run(req).await,
        Err(refused) => refused,
    }
}

struct Machine {
    home: tempfile::TempDir,
    st: Arc<MemoryState>,
    scope: String,
    address: std::net::SocketAddr,
    _listener: hangar_core::net::AbortOnDrop,
}

impl Machine {
    async fn new(id: &str) -> Self {
        let home = tempfile::tempdir().unwrap();
        headless(home.path(), id);
        let mut st = state_with(home.path(), TestHost { server_id: id.into(), ..TestHost::new(home.path()) });
        Arc::get_mut(&mut st.memory_sync).unwrap().key = Some(Arc::new(Identity::generate().unwrap()));
        let mut peers = json!({});
        for remote in ["desktop", "notebook", "relay"] {
            if remote != id {
                peers[remote] = json!({"base_url":"http://127.0.0.1:0","token":"dono"});
            }
        }
        fs::write(home.path().join("peers.json"), peers.to_string()).unwrap();
        // O mesmo repositório nas duas máquinas, em pastas diferentes: o escopo vem do remoto.
        let repo = home.path().join(id);
        for args in [
            &["init", "-q"][..],
            &[
                "config",
                "remote.origin.url",
                "https://example.com/dono/tema.git",
            ],
        ] {
            let status = std::process::Command::new("git")
                .args(args)
                .current_dir(&repo)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .status()
                .unwrap();
            assert!(status.success());
        }
        let scope = project::resolve(&st.hangar_dir.join("memory"), &repo).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let st = Arc::new(st);
        let service = memory::router(st.clone()).layer(axum::middleware::from_fn_with_state(
            st.clone(),
            owner_only,
        ));
        let listener = hangar_core::net::AbortOnDrop(tokio::spawn(async move {
            axum::serve(
                listener,
                service.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .await
            .unwrap();
        }));
        Self {
            home,
            address,
            _listener: listener,
            st,
            scope,
        }
    }

    fn generation(&self) -> u64 {
        settings::read(&self.st.hangar_dir).unwrap().generation
    }

    fn key(&self) -> &Identity {
        self.st.memory_sync.key.as_deref().unwrap()
    }

    fn connect(&self, other: &Self) {
        self.set_route(other, format!("http://{}", other.address));
    }

    fn set_route(&self, other: &Self, url: String) {
        let path = self.home.path().join("peers.json");
        let mut peers: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        peers[other.st.current_server_id()]["base_url"] = json!(url);
        fs::write(path, peers.to_string()).unwrap();
    }

    fn store(&self) -> Store {
        hangar_memory::project::open_store(&self.st.hangar_dir.join("memory"), &self.scope, None)
            .unwrap()
    }

    fn link(&self) -> Link {
        Book::read(&self.st.hangar_dir.join("memory"), self.generation())
            .unwrap()
            .links
            .into_iter()
            .find(|link| link.remote.is_some())
            .unwrap()
    }

    fn root(&self) -> std::path::PathBuf {
        self.st.hangar_dir.join("memory")
    }

    async fn tick(&self) -> Result<bool, &'static str> {
        let (more, problem) = run(&self.st, self.generation(), self.key(), &self.link()).await?;
        problem.map_or(Ok(more), Err)
    }

    async fn command(&self, command: Value) -> Value {
        self.send(command, "127.0.0.1:12345", StatusCode::OK).await
    }

    async fn send(&self, command: Value, from: &str, expected: StatusCode) -> Value {
        let input = json!({"action":"sync","session":"tema","lifecycle_id":"k:0123456789abcdef0123456789abcdef","scope_id":self.scope,"command":command});
        let request = Request::post("/api/memory")
            .extension(ConnectInfo(from.parse::<std::net::SocketAddr>().unwrap()))
            .body(Body::from(input.to_string()))
            .unwrap();
        let response = memory::router(self.st.clone())
            .oneshot(request)
            .await
            .unwrap();
        let status = response.status();
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap();
        assert_eq!(status, expected, "{}", body["code"]);
        body
    }

    fn save(&self) -> String {
        self.store()
            .save(Draft {
                title: "Entrega".into(),
                body: "Conferir a impressão do lacre.".into(),
                ..Default::default()
            })
            .unwrap()
            .id
    }
}

/// Duas máquinas com a rota de cada uma para a outra.
async fn fleet() -> (Machine, Machine) {
    let a = Machine::new("desktop").await;
    let b = Machine::new("notebook").await;
    a.connect(&b);
    b.connect(&a);
    (a, b)
}

async fn pair(a: &Machine, b: &Machine, relay: Option<&str>) {
    // O vínculo nasce pela frota; depois cada teste volta às rotas que tinha.
    let routes = [
        a.home.path().join("peers.json"),
        b.home.path().join("peers.json"),
    ];
    let saved: Vec<_> = routes.iter().map(|path| fs::read(path).unwrap()).collect();
    // Escopo sem pasta ainda não tem o que sincronizar; o teste liga antes da primeira nota.
    fs::create_dir_all(a.store().path()).unwrap();
    a.connect(b);
    b.connect(a);
    link_fleet(&a.st, a.generation()).await.unwrap();
    assert_eq!(a.link().channel().unwrap(), b.link().channel().unwrap());
    for (path, data) in routes.iter().zip(saved) {
        fs::write(path, data).unwrap();
    }
    if let Some(relay) = relay {
        for (machine, peer) in [(a, "notebook"), (b, "desktop")] {
            let card = machine.link().local.encode().unwrap();
            machine
                .command(json!({"op":"relay","peer":peer,"local_card":card,"relay":relay}))
                .await;
        }
    }
}

#[tokio::test]
async fn only_fleet_machines_link_and_exchange() {
    let (a, b) = fleet().await;
    a.send(
        json!({"op":"status"}),
        "192.0.2.5:8811",
        StatusCode::FORBIDDEN,
    )
    .await;
    assert!(!a.st.hangar_dir.join("memory/sync.json").exists());
    let id = a.save();
    pair(&a, &b, None).await;
    settings::configure(&a.st.hangar_dir, true, Some(settings::SummaryMode::Session)).unwrap();
    let (old, _, _) = a
        .link()
        .prepare(&a.st, a.generation(), a.key(), false)
        .await
        .unwrap();
    a.tick().await.unwrap();
    assert_eq!(b.store().search("lacre", 3).unwrap()[0].id, id);
    assert_eq!(a.link().confirmed.seq, 1);
    b.tick().await.unwrap();
    assert_eq!(a.store().history(&id).unwrap().len(), 1);
    // Uma máquina que saiu da frota não entrega mais nem vincula de novo.
    let path = b.home.path().join("peers.json");
    let mut peers: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    peers.as_object_mut().unwrap().remove("desktop");
    fs::write(&path, peers.to_string()).unwrap();
    assert!(protocol::receive(&b.st, old, None, false).await.is_err());
    let card = a.key().card("desktop", "notebook", &a.scope).unwrap();
    let offer = protocol::Offer {
        card: card.encode().unwrap(),
        label: "tema".into(),
    };
    assert!(matches!(
        protocol::accept(&b.st, offer).await,
        Err(Error::Invalid)
    ));
    assert_eq!(b.store().get(&id).unwrap().revision, 1);
}

#[tokio::test]
async fn only_a_batch_with_changes_wakes_the_semantic_index() {
    let (a, b) = fleet().await;
    pair(&a, &b, None).await;
    let id = a.save();
    b.st.embeddings.take_wake();
    a.tick().await.unwrap();
    assert!(b.store().get(&id).is_ok());
    assert!(b.st.embeddings.take_wake());
    a.tick().await.unwrap();
    assert!(!b.st.embeddings.take_wake());
    a.save();
    a.tick().await.unwrap();
    assert!(b.st.embeddings.take_wake());
}

#[tokio::test]
async fn relay_hands_over_without_simultaneous_connections_and_acknowledges_only_after_apply() {
    let a = Machine::new("desktop").await;
    let b = Machine::new("notebook").await;
    let relay = Machine::new("relay").await;
    pair(&a, &b, Some("relay")).await;
    let id = a.save();
    assert_eq!(a.tick().await, Err("relay"));
    assert_eq!(a.link().confirmed.seq, 0);
    a.connect(&relay);
    assert_eq!(a.tick().await, Err("relay"));
    relay.command(json!({"op":"host","enabled":true})).await;
    a.tick().await.unwrap();
    let pending = a.link();
    a.command(json!({"op":"retry","peer":"notebook","local_card":pending.local.encode().unwrap()}))
        .await;
    a.tick().await.unwrap();
    assert_eq!(a.link().pending.len(), 1);
    assert_eq!(
        fs::read_dir(relay.st.hangar_dir.join("memory/depot"))
            .unwrap()
            .count(),
        1
    );
    let status = a.command(json!({"op":"status"})).await;
    let link = &status["links"][0];
    assert_eq!(link["confirmed"], 0);
    assert_eq!(link["deposited"], 1);
    assert_eq!(link["pending"], 1);
    assert!(b.store().get(&id).is_err());
    let dir = relay.st.hangar_dir.join("memory/depot");
    let file = fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
    let data = fs::read_to_string(file).unwrap();
    assert!(!data.contains("lacre") && !data.contains(&id) && !data.contains(&a.scope));
    a.set_route(&relay, "http://127.0.0.1:0".to_owned());
    b.connect(&relay);
    b.tick().await.unwrap();
    assert_eq!(b.store().search("lacre", 1).unwrap()[0].id, id);
    assert_eq!(a.link().confirmed.seq, 0);
    a.connect(&relay);
    a.tick().await.unwrap();
    assert_eq!(a.link().confirmed.seq, 1);
    assert!(a.link().pending.is_empty());
    relay.command(json!({"op":"host","enabled":false})).await;
    assert!(!dir.exists());
    assert!(b.store().get(&id).is_ok());
}

#[tokio::test]
async fn missing_deposit_restarts_from_last_confirmed_cursor() {
    let a = Machine::new("desktop").await;
    let b = Machine::new("notebook").await;
    let relay = Machine::new("relay").await;
    pair(&a, &b, Some("relay")).await;
    let id = a.save();
    a.connect(&relay);
    b.connect(&relay);
    relay.command(json!({"op":"host","enabled":true})).await;
    a.tick().await.unwrap();
    relay.command(json!({"op":"host","enabled":false})).await;
    relay.command(json!({"op":"host","enabled":true})).await;
    assert_eq!(a.tick().await, Err("gap"));
    assert_eq!(a.link().confirmed.seq, 0);
    a.tick().await.unwrap();
    b.tick().await.unwrap();
    assert_eq!(b.store().get(&id).unwrap().revision, 1);
    let before = b.link();
    settings::set(&b.st.hangar_dir, false).unwrap();
    assert!(
        before
            .prepare(&b.st, b.generation(), b.key(), false)
            .await
            .is_err()
    );
    settings::set(&b.st.hangar_dir, true).unwrap();
    assert!(
        b.command(json!({"op":"status"})).await["links"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn receipt_cannot_be_replayed_for_another_deposit_or_a_new_pair() {
    let a = Machine::new("desktop").await;
    let b = Machine::new("notebook").await;
    pair(&a, &b, None).await;
    a.save();
    let pair_before = a.link();
    let (data, _, _) = pair_before
        .prepare(&a.st, a.generation(), a.key(), false)
        .await
        .unwrap();
    let ack = protocol::receive(&b.st, data.clone(), None, false).await.unwrap();
    let (next, _, _) = pair_before
        .prepare(&a.st, a.generation(), a.key(), false)
        .await
        .unwrap();
    assert!(
        pair_before
            .receipt(a.key(), &ticket(&next).unwrap(), ack.clone())
            .is_err()
    );
    // As duas perderam os vínculos (restauração sem o estado da sincronização) e se ligam de novo.
    for node in [&a, &b] {
        fs::remove_file(node.root().join("sync.json")).unwrap();
        fs::remove_dir_all(node.st.hangar_dir.join("memory-approvals")).unwrap();
    }
    pair(&a, &b, None).await;
    assert_ne!(pair_before.channel().unwrap(), a.link().channel().unwrap());
    assert!(
        a.link()
            .receipt(a.key(), &ticket(&data).unwrap(), ack)
            .is_err()
    );
    assert!(protocol::receive(&b.st, data, None, false).await.is_err());
    assert_eq!(a.link().confirmed.seq, 0);
}

#[tokio::test]
async fn direct_contact_does_not_erase_later_deposits_and_a_one_way_route_still_pulls() {
    let a = Machine::new("desktop").await;
    let b = Machine::new("notebook").await;
    let relay = Machine::new("relay").await;
    pair(&a, &b, Some("relay")).await;
    relay.command(json!({"op":"host","enabled":true})).await;
    a.connect(&relay);
    b.connect(&relay);
    for index in 0..3 {
        a.store()
            .save(Draft {
                title: format!("Página {index}"),
                body: "a".repeat(64 * 1024),
                ..Default::default()
            })
            .unwrap();
    }
    assert!(a.tick().await.unwrap());
    a.tick().await.unwrap();
    assert_eq!(a.link().pending.len(), 2);
    a.connect(&b);
    a.tick().await.unwrap();
    assert_eq!(a.link().pending.len(), 1);
    assert_eq!(b.store().current_notes().unwrap().len(), 2);
    a.set_route(&b, "http://127.0.0.1:0".into());
    b.connect(&a);
    b.tick().await.unwrap();
    assert_eq!(b.store().current_notes().unwrap().len(), 3);
    a.tick().await.unwrap();
    assert_eq!(a.link().confirmed.seq, 3);
}

#[tokio::test]
async fn a_revoked_approval_stops_the_exchange_on_both_machines() {
    let a = Machine::new("desktop").await;
    let b = Machine::new("notebook").await;
    pair(&a, &b, None).await;
    a.save();
    let link = a.link();
    let (data, _, _) = link
        .prepare(&a.st, a.generation(), a.key(), false)
        .await
        .unwrap();
    fs::remove_dir_all(b.st.hangar_dir.join("memory-approvals")).unwrap();
    assert!(matches!(
        protocol::receive(&b.st, data, None, false).await,
        Err(Error::UnknownProject)
    ));
    fs::remove_dir_all(a.st.hangar_dir.join("memory-approvals")).unwrap();
    assert!(matches!(
        link.prepare(&a.st, a.generation(), a.key(), false).await,
        Err(Error::Disabled)
    ));
}

#[tokio::test]
async fn capture_pause_disables_recovery_and_keeps_the_last_receipt() {
    let a = Machine::new("desktop").await;
    let b = Machine::new("notebook").await;
    a.connect(&b);
    pair(&a, &b, None).await;
    a.save();
    a.tick().await.unwrap();
    let card = a.link().local.encode().unwrap();
    settings::with_enabled(&a.st.hangar_dir, a.generation(), |root| {
        settings::pause(root, &a.scope, true)
    })
    .unwrap();
    let status = a.command(json!({"op":"status"})).await;
    assert_eq!(status["links"][0]["blocked"], "capture");
    a.send(
        json!({"op":"retry","local_card":card,"peer":"notebook"}),
        "127.0.0.1:10041",
        StatusCode::FORBIDDEN,
    )
    .await;
    assert_eq!(a.link().confirmed.seq, 1);
}

#[tokio::test]
async fn retry_replaces_pre_restore_receipts_and_cleans_up_after_an_outage() {
    let a = Machine::new("desktop").await;
    let b = Machine::new("notebook").await;
    let relay = Machine::new("relay").await;
    pair(&a, &b, Some("relay")).await;
    relay.command(json!({"op":"host","enabled":true})).await;
    a.connect(&relay);
    b.connect(&relay);
    a.save();
    a.tick().await.unwrap();
    let old = a.link();
    b.tick().await.unwrap();
    a.command(json!({"op":"retry","peer":"notebook","local_card":old.local.encode().unwrap()}))
        .await;
    a.tick().await.unwrap();
    assert_eq!(a.link().confirmed.seq, 0);
    assert_ne!(a.link().pending[0].ticket, old.pending[0].ticket);
    a.connect(&b);
    a.set_route(&relay, "http://127.0.0.1:0".to_owned());
    assert_eq!(a.tick().await, Err("relay"));
    assert_eq!(a.link().confirmed.seq, 1);
    assert_eq!(a.link().cleanup.len(), 1);
    a.connect(&relay);
    a.tick().await.unwrap();
    assert!(a.link().cleanup.is_empty());
    assert!(a.link().pending.is_empty());
}

#[tokio::test]
async fn uncertain_put_reuses_the_saved_envelope_after_a_restart() {
    let a = Machine::new("desktop").await;
    let b = Machine::new("notebook").await;
    let relay = Machine::new("relay").await;
    pair(&a, &b, Some("relay")).await;
    a.save();
    assert_eq!(a.tick().await, Err("relay"));
    let waiting = a.link();
    let first = &waiting.pending[0];
    let envelope = first.attempt.as_ref().unwrap().envelope.clone();
    let status = a.command(json!({"op":"status"})).await;
    assert_eq!(status["links"][0]["deposited"], 0);
    assert_eq!(status["links"][0]["confirmed"], 0);
    a.connect(&relay);
    relay.command(json!({"op":"host","enabled":true})).await;
    // O depósito gravou. A origem caiu antes de saber o resultado.
    mailbox(
        &a.st,
        a.generation(),
        &waiting,
        a.key(),
        true,
        Operation::Put { envelope },
    )
    .await
    .unwrap();
    a.tick().await.unwrap();
    let sent = a.link();
    assert_eq!(sent.pending.len(), 1);
    assert_eq!(sent.pending[0].ticket, first.ticket);
    assert!(sent.pending[0].attempt.is_none());
    assert_eq!(
        fs::read_dir(relay.st.hangar_dir.join("memory/depot"))
            .unwrap()
            .count(),
        1
    );
    b.connect(&relay);
    b.tick().await.unwrap();
    a.tick().await.unwrap();
    assert_eq!(a.link().confirmed.seq, 1);
}

#[tokio::test]
async fn failed_cleanup_leaves_the_depot_off_and_can_be_retried() {
    let relay = Machine::new("relay").await;
    relay.command(json!({"op":"host","enabled":true})).await;
    let root = relay.st.hangar_dir.join("memory");
    let obstacle = root.join("depot");
    fs::write(&obstacle, "não é uma pasta").unwrap();
    relay
        .send(
            json!({"op":"host","enabled":false}),
            "127.0.0.1:5252",
            StatusCode::SERVICE_UNAVAILABLE,
        )
        .await;
    assert!(!Book::read(&root, relay.generation()).unwrap().hosting);
    fs::rename(&obstacle, root.join("obstacle")).unwrap();
    fs::create_dir(&obstacle).unwrap();
    fs::write(obstacle.join("old"), "pendente").unwrap();
    relay.command(json!({"op":"host","enabled":false})).await;
    assert!(!obstacle.exists());
}

#[tokio::test]
async fn missing_ticket_rebuilds_the_batch_without_forgotten_content() {
    let a = Machine::new("desktop").await;
    let b = Machine::new("notebook").await;
    let relay = Machine::new("relay").await;
    pair(&a, &b, Some("relay")).await;
    let id = a.save();
    assert_eq!(a.tick().await, Err("relay"));
    assert!(a.link().pending[0].attempt.is_some());
    a.store().delete(&id, 1).unwrap();
    a.connect(&relay);
    b.connect(&relay);
    relay.command(json!({"op":"host","enabled":true})).await;
    a.tick().await.unwrap();
    b.tick().await.unwrap();
    assert!(b.store().is_deleted(&id).unwrap());
    assert!(b.store().search("lacre", 1).unwrap().is_empty());
}

#[tokio::test]
async fn fleet_machines_link_every_scope_without_approval() {
    let (a, b) = fleet().await;
    let id = a.save();
    let personal = hangar_memory::layer::open(&a.root(), hangar_memory::layer::Layer::Personal)
        .unwrap()
        .save(Draft {
            title: "Resposta direta".into(),
            body: "Responder primeiro o que foi perguntado.".into(),
            ..Default::default()
        })
        .unwrap()
        .id;
    // Um projeto que só existe nesta máquina nasce na outra com o mesmo nome.
    let only_here = project::open_store_with_label(
        &a.root(),
        &hangar_core::ids::sha256_hex(b"so-aqui"),
        Some("so-aqui"),
    )
    .unwrap();
    let lonely = only_here
        .save(Draft {
            title: "Só aqui".into(),
            body: "Nota de um projeto sem par.".into(),
            ..Default::default()
        })
        .unwrap()
        .id;
    link_fleet(&a.st, a.generation()).await.unwrap();
    let book = Book::read(&a.root(), a.generation()).unwrap();
    let approved: Vec<_> = book
        .links
        .iter()
        .filter(|link| link.remote.is_some() && link.local.peer() == "notebook")
        .collect();
    assert_eq!(approved.len(), 3);
    for link in approved {
        run(&a.st, a.generation(), a.key(), link).await.unwrap();
    }
    assert_eq!(a.scope, b.scope);
    assert_eq!(b.store().get(&id).unwrap().title, "Entrega");
    let layer =
        hangar_memory::layer::open(&b.root(), hangar_memory::layer::Layer::Personal).unwrap();
    assert_eq!(layer.get(&personal).unwrap().title, "Resposta direta");
    let copy =
        project::open_store(&b.root(), &hangar_core::ids::sha256_hex(b"so-aqui"), None).unwrap();
    assert_eq!(copy.get(&lonely).unwrap().title, "Só aqui");
    assert_eq!(
        project::label(&b.root(), &hangar_core::ids::sha256_hex(b"so-aqui")),
        "so-aqui"
    );
}

#[tokio::test]
async fn an_unreadable_approval_of_another_link_does_not_undo_a_delivered_batch() {
    let (a, _b) = fleet().await;
    a.save();
    hangar_memory::layer::open(&a.root(), hangar_memory::layer::Layer::Personal)
        .unwrap()
        .save(Draft {
            title: "Resposta direta".into(),
            body: "Responder primeiro o que foi perguntado.".into(),
            ..Default::default()
        })
        .unwrap();
    link_fleet(&a.st, a.generation()).await.unwrap();
    let links: Vec<Link> = Book::read(&a.root(), a.generation())
        .unwrap()
        .links
        .into_iter()
        .filter(|link| link.remote.is_some() && link.local.peer() == "notebook")
        .collect();
    let project = links.iter().find(|link| link.local.scope() == a.scope).unwrap();
    let other = links.iter().find(|link| link.local.scope() != a.scope).unwrap();
    let approval = crate::memory::replication::authorization(&a.root(), other).unwrap();
    fs::remove_file(&approval).unwrap();
    fs::create_dir(&approval).unwrap();
    run(&a.st, a.generation(), a.key(), project).await.unwrap();
    let book = Book::read_all(&a.root(), a.generation()).unwrap();
    let live = book.links.iter().find(|link| link.local == project.local).unwrap();
    assert!(live.confirmed.seq > project.confirmed.seq);
    assert!(book.links.iter().any(|link| link.local == other.local));
}

#[tokio::test]
async fn an_unreadable_approval_stops_only_its_link_and_is_neither_dropped_nor_rewritten() {
    let (a, b) = fleet().await;
    a.save();
    link_fleet(&a.st, a.generation()).await.unwrap();
    let stopped = a.link();
    let approval = crate::memory::replication::authorization(&a.root(), &stopped).unwrap();
    fs::remove_file(&approval).unwrap();
    fs::create_dir(&approval).unwrap();
    let later = agent_project(&a, "outro");
    link_fleet(&a.st, a.generation()).await.unwrap();

    let links = Book::read(&a.root(), a.generation()).unwrap().links;
    let of = |scope: &str| links.iter().find(|link| link.local.scope() == scope).unwrap();
    assert!(of(&a.scope).local == stopped.local && approval.is_dir());
    run(&a.st, a.generation(), a.key(), of(&later)).await.unwrap();
    // Sem a aprovação lida, nada sai nem entra por ele.
    assert!(run(&a.st, a.generation(), a.key(), &stopped).await.is_err());
    let back = b.link();
    let (data, _, _) = back.prepare(&b.st, b.generation(), b.key(), false).await.unwrap();
    assert_eq!(back.local.scope(), a.scope);
    assert!(protocol::receive(&a.st, data, None, false).await.is_err());
    let status = a.command(json!({"op":"status"})).await;
    assert_eq!(status["links"][0]["approved"], false);
    assert_eq!(status["links"][0]["problem"], "approval");
}

#[tokio::test]
async fn a_scope_that_cannot_be_linked_does_not_hold_back_the_others() {
    let (a, _b) = fleet().await;
    agent_project(&a, "um");
    agent_project(&a, "outro");
    let projects = project::list_projects(&a.root()).unwrap();
    // A aprovação ilegível é do primeiro da lista: o outro vem depois dele.
    let card = a.key().card("desktop", "notebook", &projects[0].id).unwrap();
    let approval = crate::memory::replication::authorization(&a.root(), &Link::new(card, None)).unwrap();
    fs::create_dir_all(&approval).unwrap();
    link_fleet(&a.st, a.generation()).await.unwrap();
    let book = Book::read(&a.root(), a.generation()).unwrap();
    let linked: Vec<_> = book.links.iter().filter(|link| link.remote.is_some()).map(|link| link.local.scope()).collect();
    assert_eq!(linked, [projects[1].id.as_str()]);
    assert!(approval.is_dir());
}

#[tokio::test]
async fn a_machine_that_answers_and_refuses_is_not_reported_as_offline() {
    let a = Machine::new("desktop").await;
    let b = Machine::new("notebook").await;
    pair(&a, &b, None).await;
    a.save();
    assert_eq!(a.tick().await, Err("unreachable"));
    a.connect(&b);
    settings::pause(&b.root(), &b.scope, true).unwrap();
    assert_eq!(a.tick().await, Err("refused"));
    // Só o proxy na frente do Hangar respondeu: a máquina segue fora do ar.
    let proxy = axum::Router::new().fallback(|| async { (StatusCode::SERVICE_UNAVAILABLE, "fora do ar") });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    a.set_route(&b, format!("http://{}", listener.local_addr().unwrap()));
    let _proxy = hangar_core::net::AbortOnDrop(tokio::spawn(async move {
        axum::serve(listener, proxy).await.unwrap();
    }));
    assert_eq!(a.tick().await, Err("unreachable"));
}

#[tokio::test]
async fn a_note_refused_by_the_other_machine_arrives_once_it_can_and_both_converge() {
    let a = Machine::new("desktop").await;
    let b = Machine::new("notebook").await;
    pair(&a, &b, None).await;
    a.connect(&b);
    b.connect(&a);
    let blocked = a.save();
    let free = a
        .store()
        .save(Draft {
            title: "Rota".into(),
            body: "Conferir a rota do caminhão.".into(),
            ..Default::default()
        })
        .unwrap()
        .id;
    let obstacle = b.store().path().join(format!("{blocked}.md"));
    fs::create_dir_all(&obstacle).unwrap();
    a.tick().await.unwrap();
    assert!(b.store().get(&free).is_ok());
    assert_eq!(a.link().confirmed.seq, 2);
    let status = a.command(json!({"op":"status"})).await;
    assert_eq!((&status["links"][0]["pending"], &status["links"][0]["refused"]), (&json!(0), &json!(1)));
    // Quem não diz que entende a contagem recebe o recibo de sempre.
    let (data, _, _) = a.link().prepare(&a.st, a.generation(), a.key(), false).await.unwrap();
    let id = ticket(&data).unwrap();
    for (route, count) in [(crate::memory::replication::EXCHANGE, 0), (COUNTED_EXCHANGE, 1)] {
        let ack = protocol::call::<Envelope>(&a.st, "notebook", route, &data).await.unwrap();
        assert_eq!(a.link().receipt(a.key(), &id, ack).unwrap().1, count, "{route}");
    }

    fs::remove_dir(&obstacle).unwrap();
    assert!(a.tick().await.unwrap(), "o recibo menor pede outra volta logo");
    a.tick().await.unwrap();
    b.tick().await.unwrap();
    for machine in [&a, &b] {
        assert_eq!(machine.store().current_notes().unwrap().len(), 2);
        assert_eq!(machine.store().history(&blocked).unwrap().len(), 1);
    }
    assert_eq!(a.link().refused, 0);
}

#[tokio::test]
async fn only_through_the_depot_a_refused_note_is_asked_again_when_the_probe_is_due() {
    let a = Machine::new("desktop").await;
    let b = Machine::new("notebook").await;
    let relay = Machine::new("relay").await;
    pair(&a, &b, Some("relay")).await;
    relay.command(json!({"op":"host","enabled":true})).await;
    a.connect(&relay);
    b.connect(&relay);
    let id = a.save();
    let obstacle = b.store().path().join(format!("{id}.md"));
    fs::create_dir_all(&obstacle).unwrap();
    a.tick().await.unwrap();
    b.tick().await.unwrap();
    a.tick().await.unwrap();
    let link = a.link();
    // O recibo do depósito não leva a contagem: a versão anterior, se voltar aqui, ainda o lê.
    assert_eq!((link.confirmed.seq, link.refused), (1, 0));

    fs::remove_dir(&obstacle).unwrap();
    a.tick().await.unwrap();
    assert!(a.link().pending.is_empty(), "sem nada novo e sem a hora, nada é depositado");
    let file = a.root().join("sync.json");
    let mut book: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    for link in book["links"].as_array_mut().unwrap() {
        link["probed"] = json!(0);
        link["refused"] = json!(1);
    }
    fs::write(&file, book.to_string()).unwrap();
    a.tick().await.unwrap();
    assert_eq!(a.link().pending.len(), 1);
    b.tick().await.unwrap();
    assert!(a.tick().await.unwrap(), "o recibo menor pede outra volta logo");
    a.tick().await.unwrap();
    b.tick().await.unwrap();
    assert_eq!(b.store().search("lacre", 1).unwrap()[0].id, id);
    a.tick().await.unwrap();
    a.tick().await.unwrap();
    let link = a.link();
    assert!(link.pending.is_empty(), "atendido o pedido, o lote vazio não se repete");
    assert_eq!(link.refused, 1, "sem a contagem, vale a do último contato direto");
}

#[tokio::test]
async fn pages_keep_flowing_through_the_depot_while_the_other_machine_refuses_directly() {
    let a = Machine::new("desktop").await;
    let b = Machine::new("notebook").await;
    let relay = Machine::new("relay").await;
    pair(&a, &b, Some("relay")).await;
    relay.command(json!({"op":"host","enabled":true})).await;
    a.connect(&relay);
    a.connect(&b);
    settings::pause(&b.root(), &b.scope, true).unwrap();
    for index in 0..3 {
        a.store()
            .save(Draft {
                title: format!("Página {index}"),
                body: "a".repeat(64 * 1024),
                ..Default::default()
            })
            .unwrap();
    }
    let turn = run(&a.st, a.generation(), a.key(), &a.link()).await;
    assert_eq!(turn, Ok((true, Some("refused"))));
}

#[tokio::test]
async fn a_passing_failure_in_the_depot_holds_back_nothing_that_came_after_it() {
    let a = Machine::new("desktop").await;
    let b = Machine::new("notebook").await;
    let relay = Machine::new("relay").await;
    pair(&a, &b, Some("relay")).await;
    let import = |machine: &Machine| {
        let preview = hangar_memory::portable::preview("# Origem\nTexto").unwrap();
        let (digest, id) = (preview.digest.clone(), preview.entries[0].id.clone());
        let batch = hangar_memory::portable::import_notes(&machine.store(), preview, &digest, vec![id.clone()]).unwrap().batch;
        (batch, id)
    };
    let (first, _) = import(&a);
    let (other, id) = import(&b);
    // O Git não devolve a versão de B, a que sobra quando A desfizer a dela.
    let version = b.store().path().join(format!(".git/refs/hangar/notes/{id}/rev/1"));
    let good = fs::read(&version).unwrap();
    fs::write(&version, "1".repeat(40)).unwrap();
    a.connect(&b);
    assert_eq!(a.tick().await, Err("relay"), "a entrega é direta; só o depósito está fora");
    assert_eq!(a.link().confirmed.seq, 1);

    a.set_route(&b, "http://127.0.0.1:0".into());
    a.connect(&relay);
    b.connect(&relay);
    relay.command(json!({"op":"host","enabled":true})).await;
    hangar_memory::portable::undo(&a.store(), &first).unwrap();
    a.tick().await.unwrap();
    let later = a.save();
    a.tick().await.unwrap();
    assert_eq!(a.link().pending.len(), 2);
    // A não volta a falar enquanto B recebe os dois lotes: o segundo não depende dela.
    b.tick().await.unwrap();
    b.tick().await.unwrap();
    assert!(b.store().get(&later).is_ok());
    assert_eq!(hangar_memory::replica::refused(&b.store(), None).unwrap()[0].reason, "io");

    fs::write(&version, good).unwrap();
    assert!(a.tick().await.unwrap(), "o recibo menor pede outra volta logo");
    let link = a.link();
    assert_eq!((link.pending.len(), link.confirmed.seq), (0, 1));
    a.tick().await.unwrap();
    b.tick().await.unwrap();
    a.tick().await.unwrap();
    assert!(a.link().confirmed.seq >= 3);
    assert!(hangar_memory::replica::refused(&b.store(), None).unwrap().is_empty());
    assert_eq!(b.store().get(&id).unwrap().evidence, Some(format!("Importação {other}")));
}

/// As recusas que `places` mostra para o projeto do teste.
async fn listed_refusals(machine: &Machine) -> Value {
    let request = Request::get("/api/memory/places").body(Body::empty()).unwrap();
    let response = memory::router(machine.st.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap();
    let project = body["projects"].as_array().unwrap().iter().find(|project| project["id"] == machine.scope).unwrap();
    assert!(project.get("unreadable").is_none(), "{project}");
    project["refused"].clone()
}

#[tokio::test]
async fn places_names_the_note_refused_only_while_its_link_exists() {
    let a = Machine::new("desktop").await;
    let b = Machine::new("notebook").await;
    pair(&a, &b, None).await;
    let id = a.save();
    let mut batch = json!(hangar_memory::replica::batch(&a.store(), &Cursor::default(), 180 * 1024).unwrap());
    batch["frames"][0]["content"]["title"] = json!("Outro");
    let channel = b.link().channel().unwrap();
    hangar_memory::replica::apply(&b.store(), &channel, serde_json::from_value(batch).unwrap()).unwrap();
    assert_eq!(listed_refusals(&b).await, json!([{"id": id, "reason": "bad_content"}]));

    // A máquina saiu da frota: ninguém mais vai mandar a versão de novo.
    let path = b.home.path().join("peers.json");
    let mut peers: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    peers.as_object_mut().unwrap().remove("desktop");
    fs::write(&path, peers.to_string()).unwrap();
    assert_eq!(listed_refusals(&b).await, Value::Null);
}

#[tokio::test]
async fn a_scope_paused_on_the_other_machine_does_not_hold_back_the_rest() {
    let (a, b) = fleet().await;
    a.save();
    for name in ["outro", "mais-um"] {
        let id = hangar_core::ids::sha256_hex(name.as_bytes());
        project::open_store_with_label(&a.root(), &id, Some(name))
            .unwrap()
            .save(Draft {
                title: name.into(),
                body: "Nota de outro projeto.".into(),
                ..Default::default()
            })
            .unwrap();
    }
    let projects = project::list_projects(&a.root()).unwrap();
    // Só o último da lista fica livre na outra máquina: os recusados vêm antes dele.
    let (wanted, refused) = projects.split_last().unwrap();
    assert!(!refused.is_empty());
    for project in refused {
        settings::pause(&b.root(), &project.id, true).unwrap();
    }
    link_fleet(&a.st, a.generation()).await.unwrap();
    let book = Book::read(&a.root(), a.generation()).unwrap();
    let approved: Vec<_> = book
        .links
        .iter()
        .filter(|link| link.remote.is_some())
        .map(|link| link.local.scope().to_owned())
        .collect();
    assert_eq!(approved, vec![wanted.id.clone()]);
}

#[tokio::test]
async fn machines_offering_the_same_scope_at_once_end_on_one_channel() {
    let (a, b) = fleet().await;
    a.save();
    b.store()
        .save(Draft {
            title: "Rota".into(),
            body: "Conferir a rota do caminhão.".into(),
            ..Default::default()
        })
        .unwrap();
    let (first, second) = tokio::join!(
        link_fleet(&a.st, a.generation()),
        link_fleet(&b.st, b.generation())
    );
    first.unwrap();
    second.unwrap();
    assert_eq!(a.link().channel().unwrap(), b.link().channel().unwrap());
    a.tick().await.unwrap();
    b.tick().await.unwrap();
    assert_eq!(a.store().current_notes().unwrap().len(), 2);
    assert_eq!(b.store().current_notes().unwrap().len(), 2);
}

#[tokio::test]
async fn the_relay_chosen_for_a_machine_reaches_every_scope_linked_to_it() {
    let (a, _b) = fleet().await;
    a.save();
    let lote = |name: &str| {
        let id = hangar_core::ids::sha256_hex(name.as_bytes());
        project::open_store_with_label(&a.root(), &id, Some(name))
            .unwrap()
            .save(Draft {
                title: name.into(),
                body: "Nota de outro projeto.".into(),
                ..Default::default()
            })
            .unwrap();
        id
    };
    lote("outro");
    link_fleet(&a.st, a.generation()).await.unwrap();
    let card = Book::read(&a.root(), a.generation())
        .unwrap()
        .links
        .into_iter()
        .find(|link| link.local.scope() == a.scope)
        .unwrap()
        .local
        .encode()
        .unwrap();
    a.command(json!({"op":"relay","peer":"notebook","local_card":card,"relay":"relay"}))
        .await;
    // O projeto que aparece depois já nasce com o mesmo depósito.
    let later = lote("depois");
    link_fleet(&a.st, a.generation()).await.unwrap();
    let book = Book::read(&a.root(), a.generation()).unwrap();
    let scopes: Vec<_> = book
        .links
        .iter()
        .filter(|link| link.local.peer() == "notebook")
        .map(|link| (link.local.scope().to_owned(), link.relay.clone()))
        .collect();
    assert_eq!(scopes.len(), 3);
    assert!(scopes.iter().any(|(scope, _)| *scope == later));
    assert!(
        scopes
            .iter()
            .all(|(_, relay)| relay.as_deref() == Some("relay"))
    );
}

#[tokio::test]
async fn after_the_update_a_machine_with_the_memory_on_sends_its_choices() {
    let (a, b) = fleet().await;
    configure(&a, json!({"enabled":true,"summary":"manual"})).await;
    configure(&b, json!({"enabled":true,"summary":"session"})).await;
    // Como na primeira volta depois da atualização: ninguém tem carimbo ainda.
    for machine in [&a, &b] {
        fs::remove_file(machine.st.hangar_dir.join("memory/settings-sync.json")).unwrap();
    }
    crate::memory::shared::push(&a.st).await.unwrap();
    assert_eq!(
        settings::read(&b.st.hangar_dir).unwrap().summary,
        settings::SummaryMode::Manual
    );
}

#[tokio::test]
async fn a_choice_made_before_the_update_loses_to_one_made_after_it() {
    let (a, b) = fleet().await;
    configure(&a, json!({"enabled":true,"summary":"manual"})).await;
    configure(&b, json!({"enabled":true,"summary":"session"})).await;
    // A outra máquina volta da atualização sem carimbo, depois da escolha feita aqui.
    fs::remove_file(b.st.hangar_dir.join("memory/settings-sync.json")).unwrap();
    crate::memory::shared::push(&b.st).await.unwrap();
    crate::memory::shared::push(&a.st).await.unwrap();
    for machine in [&a, &b] {
        assert_eq!(
            settings::read(&machine.st.hangar_dir).unwrap().summary,
            settings::SummaryMode::Manual
        );
    }
}

#[tokio::test]
async fn a_choice_received_from_one_machine_goes_on_unchanged_to_the_next() {
    let a = Machine::new("desktop").await;
    let b = Machine::new("notebook").await;
    let c = Machine::new("relay").await;
    // A primeira máquina não alcança a terceira: só a do meio a entrega.
    a.connect(&b);
    b.connect(&a);
    b.connect(&c);
    c.connect(&b);
    for machine in [&a, &b, &c] {
        configure(machine, json!({"enabled":true,"summary":"session"})).await;
    }
    configure(
        &a,
        json!({"enabled":true,"summary":"manual",
        "summary_fallback":{"provider":"claude","model":"haiku"}}),
    )
    .await;
    crate::memory::shared::push(&a.st).await.unwrap();
    crate::memory::shared::push(&b.st).await.unwrap();
    assert_eq!(
        settings::read(&c.st.hangar_dir).unwrap().summary,
        settings::SummaryMode::Manual
    );
    // A do meio não tem a CLI do Claude e não aplicou a reserva, mas a repassa como chegou.
    let relayed: Value = serde_json::from_slice(
        &fs::read(c.st.hangar_dir.join("memory/settings-sync.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(relayed["choices"]["summary_fallback"]["provider"], "claude");
}

#[tokio::test]
async fn a_choice_made_where_the_reserve_did_not_apply_keeps_it_on_the_other_machine() {
    let (a, b) = fleet().await;
    configure(
        &a,
        json!({"enabled":true,"summary":"manual",
        "summary_fallback":{"provider":"claude","model":"haiku"}}),
    )
    .await;
    crate::memory::shared::push(&a.st).await.unwrap();
    assert!(
        settings::read(&b.st.hangar_dir)
            .unwrap()
            .summary_fallback
            .is_none()
    );
    // A outra máquina, sem a CLI, muda só o primeiro pedido.
    configure(&b, json!({"enabled":true,"first_prompt":true})).await;
    crate::memory::shared::push(&b.st).await.unwrap();
    let here = settings::read(&a.st.hangar_dir).unwrap();
    assert_eq!(
        here.summary_fallback.map(|fb| fb.provider).as_deref(),
        Some("claude")
    );
}

#[tokio::test]
async fn a_renamed_machine_offers_a_new_card_and_clears_what_the_old_one_left() {
    let a = Machine::new("desktop").await;
    let mut book = Book::default();
    let (old, created) = book.offer(a.key(), "desktop", "notebook", &a.scope).unwrap();
    assert!(created);
    // O vínculo antigo estava aprovado e com lotes num depósito.
    book.links[0].remote = Some(old.clone());
    book.links[0].relay = Some("relay".into());
    let (new, created) = book.offer(a.key(), "desktop2", "notebook", &a.scope).unwrap();
    assert!(created && new != old);
    assert_eq!(book.links.len(), 1);
    assert_eq!(book.links[0].relay.as_deref(), Some("relay"));
    assert_eq!(book.take_retired().len(), 1);
    let (again, created) = book.offer(a.key(), "desktop2", "notebook", &a.scope).unwrap();
    assert!(!created && again == new);
}

#[test]
fn the_label_offered_fits_what_the_other_machine_accepts() {
    assert_eq!(super::offer_label("um\nprojeto"), "um projeto");
    let long = "ç".repeat(200);
    let offered = super::offer_label(&long);
    assert!(offered.len() <= 256 && long.starts_with(&offered));
}

async fn configure(machine: &Machine, change: Value) {
    let app = memory::router(machine.st.clone());
    memory::tests::config_request(&app, Some(change), StatusCode::OK).await;
}

#[tokio::test]
async fn memory_choices_made_on_one_machine_reach_the_other() {
    let (a, b) = fleet().await;
    configure(
        &a,
        json!({"enabled":true,"summary":"manual","summary_model":"haiku",
        "summary_fallback":{"provider":"claude","model":"haiku"}}),
    )
    .await;
    crate::memory::shared::push(&a.st).await.unwrap();
    let there = settings::read(&b.st.hangar_dir).unwrap();
    assert_eq!(there.summary, settings::SummaryMode::Manual);
    assert_eq!(there.summary_model.as_deref(), Some("haiku"));
    // A outra máquina não tem a CLI do Claude: a reserva dela fica como estava.
    assert!(there.summary_fallback.is_none());
    // A pasta é de cada máquina.
    configure(&b, json!({"enabled":true,"storage_dir":"~/Outra"})).await;
    crate::memory::shared::push(&b.st).await.unwrap();
    assert!(
        settings::read(&a.st.hangar_dir)
            .unwrap()
            .storage_dir
            .is_none()
    );
    // Desligar numa máquina desliga na outra, e a escolha anterior não volta.
    configure(&b, json!({"enabled":true,"summary":"session"})).await;
    crate::memory::shared::push(&b.st).await.unwrap();
    configure(&a, json!({"enabled":false})).await;
    crate::memory::shared::push(&a.st).await.unwrap();
    crate::memory::shared::push(&b.st).await.unwrap();
    assert!(!settings::read(&b.st.hangar_dir).unwrap().enabled);
    assert!(!settings::read(&a.st.hangar_dir).unwrap().enabled);
}

#[tokio::test]
async fn the_effort_travels_and_a_machine_that_does_not_know_it_does_not_erase_it() {
    let (a, b) = fleet().await;
    let effort = |m: &Machine| settings::read(&m.st.hangar_dir).unwrap().summary_effort;
    configure(&a, json!({"enabled":true,"summary":"manual","summary_effort":"high"})).await;
    crate::memory::shared::push(&a.st).await.unwrap();
    assert_eq!(effort(&b).as_deref(), Some("high"));
    // A versão anterior do Hangar lê este arquivo e recusa campo que não conhece.
    let stamp: serde_json::Value = serde_json::from_slice(
        &fs::read(b.st.hangar_dir.join("memory/settings-sync.json")).unwrap(),
    )
    .unwrap();
    assert!(stamp["choices"].get("summary_effort").is_none());

    let newer = stamp["stamp"].as_i64().unwrap() + 1;
    let sent = |effort: Option<&str>| {
        let mut body = json!({"stamp":newer,"origin":"antiga","choices":{"enabled":true,"summary":"manual",
            "summary_model":null,"summary_fallback":null,"semantic":false,"first_prompt":false}});
        if let Some(effort) = effort {
            body["summary_effort"] = json!(effort);
        }
        serde_json::from_value(body).unwrap()
    };
    assert!(crate::memory::shared::receive(&b.st, sent(None)).await.unwrap());
    assert_eq!(effort(&b).as_deref(), Some("high"));
    // A mesma escolha, agora por quem conhece o esforço, completa a que veio sem ele.
    assert!(crate::memory::shared::receive(&b.st, sent(Some("low"))).await.unwrap());
    assert_eq!(effort(&b).as_deref(), Some("low"));
    assert!(!crate::memory::shared::receive(&b.st, sent(Some("low"))).await.unwrap());
}

#[tokio::test]
async fn the_search_on_each_message_travels_and_survives_a_machine_that_does_not_know_it() {
    let (a, b) = fleet().await;
    let on = |m: &Machine| settings::read(&m.st.hangar_dir).unwrap().each_message;
    configure(&a, json!({"enabled":true,"summary":"manual"})).await;
    settings::set_each_message(&a.st.hangar_dir, true).unwrap();
    let touched = crate::memory::shared::Touched { each_message: true, ..Default::default() };
    crate::memory::shared::changed(&a.st.hangar_dir, "desktop", touched).unwrap();
    crate::memory::shared::push(&a.st).await.unwrap();
    assert!(on(&b));
    let read = fs::read(b.st.hangar_dir.join("memory/settings-sync.json")).unwrap();
    let stamp: serde_json::Value = serde_json::from_slice(&read).unwrap();
    assert!(!stamp.to_string().contains("each_message"));
    // Desligada em A sem B saber; uma versão mais nova, de quem não conhece a opção, chega às duas.
    settings::set_each_message(&a.st.hangar_dir, false).unwrap();
    crate::memory::shared::changed(&a.st.hangar_dir, "desktop", touched).unwrap();
    let newer = json!({"stamp":i64::MAX - 1,"origin":"antiga","choices":stamp["choices"]});
    for machine in [&a, &b] {
        let sent = serde_json::from_value(newer.clone()).unwrap();
        assert!(crate::memory::shared::receive(&machine.st, sent).await.unwrap());
    }
    assert!(on(&b));
    crate::memory::shared::push(&a.st).await.unwrap();
    assert!(!on(&b));
    // Uma máquina que nunca teve a memória recebe as escolhas mesmo sem a pasta dela.
    fs::remove_dir_all(b.st.hangar_dir.join("memory")).unwrap();
    let mut first = json!({"stamp":1,"origin":"antiga","choices":stamp["choices"],"each_message":{"on":true,"at":1}});
    assert!(crate::memory::shared::receive(&b.st, serde_json::from_value(first.clone()).unwrap()).await.unwrap());
    assert!(on(&b) && settings::read(&b.st.hangar_dir).unwrap().enabled);
    // Duas escolhas no mesmo instante terminam desligadas dos dois lados.
    first["each_message"]["on"] = json!(false);
    assert!(crate::memory::shared::receive(&b.st, serde_json::from_value(first).unwrap()).await.unwrap());
    assert!(!on(&b));
}

#[tokio::test]
async fn a_machine_updated_later_still_receives_the_effort() {
    let a = Machine::new("desktop").await;
    let b = Machine::new("notebook").await;
    // A versão anterior recusa o campo que não conhece.
    let st = b.st.clone();
    let older = axum::Router::new().fallback(move |body: axum::body::Bytes| {
        let st = st.clone();
        async move {
            let sent: Value = serde_json::from_slice(&body).unwrap();
            if sent.get("summary_effort").is_some() || sent.get("each_message").is_some() {
                return hangar_core::http::json_response(StatusCode::BAD_REQUEST, json!({"code":"memory_invalid"}));
            }
            let sent = serde_json::from_value(sent).unwrap();
            let applied = crate::memory::shared::receive(&st, sent).await.unwrap();
            hangar_core::http::json_response(StatusCode::OK, json!({"applied":applied}))
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    a.set_route(&b, format!("http://{}", listener.local_addr().unwrap()));
    let _older = hangar_core::net::AbortOnDrop(tokio::spawn(async move {
        axum::serve(listener, older).await.unwrap();
    }));
    let there = || settings::read(&b.st.hangar_dir).unwrap();
    configure(&a, json!({"enabled":true,"summary":"manual","summary_effort":"high"})).await;
    crate::memory::shared::push(&a.st).await.unwrap();
    assert!(there().enabled);
    assert!(there().summary_effort.is_none());

    a.connect(&b);
    crate::memory::shared::push(&a.st).await.unwrap();
    assert_eq!(there().summary_effort.as_deref(), Some("high"));
}

#[tokio::test]
async fn a_change_cut_before_its_stamp_leaves_the_effort_of_the_current_one() {
    let (a, b) = fleet().await;
    let stamp = a.st.hangar_dir.join("memory/settings-sync.json");
    configure(&a, json!({"enabled":true,"summary":"manual","summary_effort":"high"})).await;
    let before = fs::read(&stamp).unwrap();
    configure(&a, json!({"enabled":true,"summary_effort":"low"})).await;
    fs::write(&stamp, before).unwrap();
    crate::memory::shared::push(&a.st).await.unwrap();
    let there = settings::read(&b.st.hangar_dir).unwrap();
    assert_eq!(there.summary_effort.as_deref(), Some("high"));
}

#[tokio::test]
async fn choices_made_in_the_same_millisecond_end_equal_on_both_machines() {
    let (a, b) = fleet().await;
    configure(&a, json!({"enabled":true,"summary":"manual"})).await;
    configure(&b, json!({"enabled":true,"summary":"session"})).await;
    for machine in [&a, &b] {
        let origin = machine.st.current_server_id();
        fs::write(
            machine.st.hangar_dir.join("memory/settings-sync.json"),
            json!({"stamp":1_000,"origin":origin,"pushed":{}}).to_string(),
        )
        .unwrap();
    }
    crate::memory::shared::push(&a.st).await.unwrap();
    crate::memory::shared::push(&b.st).await.unwrap();
    assert_eq!(
        settings::read(&a.st.hangar_dir).unwrap().summary,
        settings::read(&b.st.hangar_dir).unwrap().summary
    );
}

#[tokio::test]
async fn meaning_search_chosen_on_one_machine_waits_for_the_key_on_the_other() {
    let (a, b) = fleet().await;
    configure(&a, json!({"enabled":true})).await;
    // A outra máquina não tem a chave do OpenRouter: a escolha fica guardada para quando tiver.
    settings::set_semantic_all(&a.st.hangar_dir, true, true).unwrap();
    let semantic = crate::memory::shared::Touched {
        semantic: true,
        ..Default::default()
    };
    crate::memory::shared::changed(&a.st.hangar_dir, "desktop", semantic).unwrap();
    crate::memory::shared::push(&a.st).await.unwrap();
    let there = settings::read(&b.st.hangar_dir).unwrap();
    assert!(there.enabled);
    assert!(there.semantic_all.is_some());
}

#[test]
fn unavailable_gate_reports_once_per_window_and_resets_when_peer_recovers() {
    let mut gate = UnavailableGate::default();
    let t = Duration::ZERO;
    assert!(gate.should_report("notebook", "memory_sync_unavailable", t));
    assert!(!gate.should_report("notebook", "memory_sync_unavailable", t + Duration::from_secs(45)));
    assert!(!gate.should_report("notebook", "memory_sync_unavailable", t + UNAVAILABLE_REPEAT - Duration::from_secs(1)));
    // Outro peer ou outro código reporta de forma independente.
    assert!(gate.should_report("desktop", "memory_sync_unavailable", t + Duration::from_secs(45)));
    assert!(gate.should_report("notebook", "memory_depot_unavailable", t + Duration::from_secs(45)));
    // Rodada mista no mesmo peer (1 vínculo Ok e 1 ainda falhando no mesmo código) mantém o freio.
    let ok = HashSet::from(["notebook".to_owned()]);
    let failed = HashSet::from([("notebook".to_owned(), "memory_sync_unavailable")]);
    gate.clear_recovered(&ok, &failed);
    assert!(!gate.should_report("notebook", "memory_sync_unavailable", t + Duration::from_secs(90)));
    // Já o código sem falha nessa rodada (`memory_depot_unavailable`) foi limpo e volta a avisar se cair.
    assert!(gate.should_report("notebook", "memory_depot_unavailable", t + Duration::from_secs(90)));
    // Depois da janela longa volta a avisar.
    assert!(gate.should_report("notebook", "memory_sync_unavailable", t + UNAVAILABLE_REPEAT));
    assert!(!gate.should_report("notebook", "memory_sync_unavailable", t + UNAVAILABLE_REPEAT + Duration::from_secs(45)));
    // Recuperação completa do peer limpa o estado: nova queda avisa na hora.
    gate.clear_recovered(&ok, &HashSet::new());
    assert!(gate.should_report("notebook", "memory_sync_unavailable", t + UNAVAILABLE_REPEAT + Duration::from_secs(46)));
    assert!(!gate.should_report("desktop", "memory_sync_unavailable", t + Duration::from_secs(90)));
}

fn approvals(m: &Machine) -> usize {
    fs::read_dir(m.st.hangar_dir.join("memory-approvals")).map_or(0, |dir| dir.count())
}

fn listed(m: &Machine, scope: &str) -> bool {
    project::list_projects(&m.root()).unwrap().iter().any(|p| p.id == scope)
}

#[tokio::test]
async fn a_forgotten_scope_is_not_recreated_by_a_batch_from_the_other_machine() {
    let a = Machine::new("desktop").await;
    let b = Machine::new("notebook").await;
    pair(&a, &b, None).await;
    a.connect(&b);
    b.connect(&a);
    a.save();
    a.tick().await.unwrap();
    assert!(listed(&b, &b.scope));
    hangar_memory::forget::add(&b.root(), &[b.scope.clone()]).unwrap();
    hangar_memory::forget::forget_local(&b.root(), &b.scope).unwrap();
    a.save();
    let _ = a.tick().await;
    assert!(!listed(&b, &b.scope), "o lote da outra máquina não recria a pasta");
}

#[tokio::test]
async fn an_offer_for_a_forgotten_scope_is_refused_and_registers_nothing() {
    let (a, b) = fleet().await;
    a.save();
    hangar_memory::forget::add(&b.root(), &[a.scope.clone()]).unwrap();
    link_fleet(&a.st, a.generation()).await.unwrap();
    assert!(!listed(&b, &a.scope));
    let registry = fs::read_to_string(b.root().join("private/.hangar-projects.json")).unwrap_or_default();
    assert!(!registry.contains(&a.scope), "a oferta recusada não grava o registro");
    let book = Book::read(&a.root(), a.generation()).unwrap();
    assert!(!book.links.iter().any(|link| link.local.scope() == a.scope && link.remote.is_some()));
}

#[tokio::test]
async fn the_fleet_loop_does_not_offer_a_forgotten_scope() {
    let (a, b) = fleet().await;
    a.save();
    hangar_memory::forget::add(&a.root(), &[a.scope.clone()]).unwrap();
    link_fleet(&a.st, a.generation()).await.unwrap();
    let book = Book::read(&a.root(), a.generation()).unwrap();
    assert!(!book.links.iter().any(|link| link.local.scope() == a.scope));
    assert!(!listed(&b, &a.scope));
}

#[tokio::test]
async fn forgetting_removes_the_links_and_their_approvals() {
    let a = Machine::new("desktop").await;
    let b = Machine::new("notebook").await;
    pair(&a, &b, None).await;
    a.save();
    assert!(approvals(&a) > 0);
    hangar_memory::forget::add(&a.root(), &[a.scope.clone()]).unwrap();
    assert_eq!(super::super::forget(&a.st, a.generation()).await.unwrap(), 0, "nenhum id falhou");
    let book = Book::read(&a.root(), a.generation()).unwrap();
    assert!(!book.links.iter().any(|link| link.local.scope() == a.scope));
    assert_eq!(approvals(&a), 0);
    assert!(!listed(&a, &a.scope));
}

fn agent_project(m: &Machine, name: &str) -> String {
    let id = hangar_core::ids::sha256_hex(name.as_bytes());
    project::open_store_with_label(&m.root(), &id, Some("agent"))
        .unwrap()
        .save(Draft {
            title: "Rodada".into(),
            body: "Nota da bancada.".into(),
            ..Default::default()
        })
        .unwrap();
    id
}

#[tokio::test]
async fn forgetting_on_one_machine_reaches_and_cleans_the_other() {
    let a = Machine::new("desktop").await;
    let b = Machine::new("notebook").await;
    pair(&a, &b, None).await;
    a.connect(&b);
    b.connect(&a);
    a.save();
    a.tick().await.unwrap();
    assert!(listed(&b, &b.scope));
    crate::memory::forget::learn(&a.st, vec![a.scope.clone()]).await.unwrap();
    crate::memory::forget::sweep(&a.st, a.generation()).await.unwrap();
    assert!(!listed(&a, &a.scope));
    crate::memory::forget::push(&a.st).await.unwrap();
    crate::memory::forget::sweep(&b.st, b.generation()).await.unwrap();
    assert!(!listed(&b, &b.scope), "a outra máquina apagou a pasta");
    assert!(hangar_memory::forget::forgotten(&b.root(), &b.scope).unwrap());
    let book = Book::read(&b.root(), b.generation()).unwrap();
    assert!(!book.links.iter().any(|link| link.local.scope() == b.scope));
    assert_eq!(approvals(&b), 0);
    let sent = hangar_memory::forget::read(&a.root()).unwrap().pushed;
    assert_eq!(sent.get("notebook"), Some(&1));
}

#[tokio::test]
async fn a_machine_that_was_offline_gets_the_list_on_a_later_round() {
    let a = Machine::new("desktop").await;
    let b = Machine::new("notebook").await;
    let id = agent_project(&b, "rodada-1");
    a.set_route(&b, "http://127.0.0.1:1".into());
    crate::memory::forget::learn(&a.st, vec![id.clone()]).await.unwrap();
    crate::memory::forget::push(&a.st).await.unwrap();
    assert!(listed(&b, &id));
    assert!(!hangar_memory::forget::read(&a.root()).unwrap().pushed.contains_key("notebook"));
    a.connect(&b);
    crate::memory::forget::push(&a.st).await.unwrap();
    crate::memory::forget::sweep(&b.st, b.generation()).await.unwrap();
    assert!(!listed(&b, &id));
}

#[tokio::test]
async fn a_list_bigger_than_one_request_arrives_whole() {
    let a = Machine::new("desktop").await;
    let b = Machine::new("notebook").await;
    a.connect(&b);
    let ids: Vec<String> = (1..=8000u32).map(|i| format!("{i:064x}")).collect();
    crate::memory::forget::learn(&a.st, ids.clone()).await.unwrap();
    crate::memory::forget::push(&a.st).await.unwrap();
    assert_eq!(hangar_memory::forget::read(&b.root()).unwrap().ids.len(), ids.len());
    let sent = hangar_memory::forget::read(&a.root()).unwrap().pushed;
    assert_eq!(sent.get("notebook"), Some(&ids.len()));
}

#[tokio::test]
async fn a_list_with_a_layer_or_a_bad_id_is_refused_whole() {
    let b = Machine::new("notebook").await;
    let good = hangar_core::ids::sha256_hex(b"rodada-1");
    let personal = hangar_memory::layer::Layer::Personal.id().unwrap();
    for bad in [personal, "curto".to_owned()] {
        let request = Request::post("/api/memory/forget/peer")
            .extension(ConnectInfo("127.0.0.1:12345".parse::<std::net::SocketAddr>().unwrap()))
            .body(Body::from(json!({"ids": [good.clone(), bad]}).to_string()))
            .unwrap();
        let response = memory::router(b.st.clone()).oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }
    assert!(hangar_memory::forget::read(&b.root()).unwrap().ids.is_empty());
}

#[tokio::test]
async fn with_memory_off_the_list_is_kept_and_cleaned_when_it_turns_on() {
    let b = Machine::new("notebook").await;
    let id = agent_project(&b, "rodada-1");
    settings::set(&b.st.hangar_dir, false).unwrap();
    crate::memory::forget::learn(&b.st, vec![id.clone()]).await.unwrap();
    assert!(hangar_memory::forget::forgotten(&b.root(), &id).unwrap());
    assert!(listed(&b, &id), "desligada, a memória não mexe nas notas");
    settings::set(&b.st.hangar_dir, true).unwrap();
    crate::memory::forget::sweep(&b.st, b.generation()).await.unwrap();
    assert!(!listed(&b, &id));
}

#[tokio::test]
async fn a_forgotten_project_cannot_be_reopened_and_a_leftover_folder_is_cleaned() {
    let b = Machine::new("notebook").await;
    let id = hangar_core::ids::sha256_hex(b"rodada-1");
    crate::memory::forget::learn(&b.st, vec![id.clone()]).await.unwrap();
    assert!(matches!(project::open_store_with_label(&b.root(), &id, Some("agent")), Err(Error::Disabled)));
    // A pasta que uma remoção anterior não conseguiu tirar continua sendo limpa.
    let leftover = b.root().join("private").join(&id).join(".hangar");
    fs::create_dir_all(&leftover).unwrap();
    fs::write(leftover.join("project.json"), json!({"id": id}).to_string()).unwrap();
    assert!(listed(&b, &id));
    crate::memory::forget::sweep(&b.st, b.generation()).await.unwrap();
    assert!(!listed(&b, &id));
}

#[tokio::test]
async fn a_project_that_cannot_be_removed_does_not_hold_back_the_others() {
    let b = Machine::new("notebook").await;
    let stuck = agent_project(&b, "rodada-torta");
    let fine = agent_project(&b, "rodada-boa");
    let path = b.root().join("private/.hangar-projects.json");
    let mut registry: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    registry[&stuck]["dir"] = json!("fora/do/lugar");
    fs::write(&path, registry.to_string()).unwrap();
    crate::memory::forget::learn(&b.st, vec![stuck.clone(), fine.clone()]).await.unwrap();
    crate::memory::forget::sweep(&b.st, b.generation()).await.unwrap();
    assert!(!listed(&b, &fine), "o projeto que dá para apagar sai mesmo com o outro falhando");
}
