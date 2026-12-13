use std::fs;

use axum::{
    body::{Body, to_bytes},
    extract::ConnectInfo,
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
    tests::{headless, state},
};

struct Machine {
    home: tempfile::TempDir,
    st: Arc<AppState>,
    scope: String,
    address: std::net::SocketAddr,
    _listener: crate::AbortOnDrop,
}

impl Machine {
    async fn new(id: &str) -> Self {
        let home = tempfile::tempdir().unwrap();
        headless(home.path(), id);
        let mut st = state(home.path());
        st.set_server_id(id.into());
        st.memory_sync.key = Some(Arc::new(Identity::generate().unwrap()));
        let mut peers = json!({});
        for remote in ["desktop", "notebook", "relay"] {
            if remote != id {
                peers[remote] = json!({"base_url":"http://127.0.0.1:0","token":"dono"});
            }
        }
        fs::write(home.path().join("peers.json"), peers.to_string()).unwrap();
        let scope = project::resolve(&st.hangar_dir.join("memory"), &home.path().join(id)).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let st = Arc::new(st);
        let service = memory::router(st.clone()).layer(axum::middleware::from_fn_with_state(
            st.clone(),
            crate::routes::owner_only,
        ));
        let listener = crate::AbortOnDrop(tokio::spawn(async move {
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
        Store::new(
            &self
                .home
                .path()
                .join(".hangar/memory/private")
                .join(&self.scope),
        )
    }

    fn link(&self) -> Link {
        Book::read(&self.st.hangar_dir.join("memory"), self.generation())
            .unwrap()
            .links
            .remove(0)
    }

    async fn tick(&self) -> Result<bool, &'static str> {
        run(&self.st, self.generation(), self.key(), &self.link()).await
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

async fn pair(a: &Machine, b: &Machine, relay: Option<&str>) {
    let first = a.command(json!({"op":"offer","peer":"notebook"})).await;
    let second = b.command(json!({"op":"offer","peer":"desktop"})).await;
    let acard = &first["links"][0]["card"];
    let bcard = &second["links"][0]["card"];
    let view = a
        .command(json!({"op":"inspect","peer":"notebook","card":bcard}))
        .await;
    assert_eq!(view["preview"]["scope"], b.scope);
    assert_ne!(a.scope, b.scope);
    for (machine, peer, local, remote) in
        [(a, "notebook", acard, bcard), (b, "desktop", bcard, acard)]
    {
        let approved = machine
            .command(
                json!({"op":"approve","local_card":local,"card":remote,"peer":peer,"relay":relay}),
            )
            .await;
        assert_eq!(approved["links"][0]["approved"], true);
    }
}

#[tokio::test]
async fn direct_machines_require_approval_and_reject_old_envelopes() {
    let a = Machine::new("desktop").await;
    let b = Machine::new("notebook").await;
    a.connect(&b);
    b.connect(&a);
    a.send(
        json!({"op":"offer","peer":"notebook"}),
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
    let file = b.st.hangar_dir.join("memory/sync.json");
    let backup = fs::read(&file).unwrap();
    let card = b.link().local.encode().unwrap();
    b.command(json!({"op":"pause","peer":"desktop","local_card":card,"paused":true}))
        .await;
    assert!(protocol::receive(&b.st, old.clone(), None).await.is_err());
    b.command(json!({"op":"revoke","peer":"desktop","local_card":card}))
        .await;
    fs::write(file, backup).unwrap();
    assert!(
        b.command(json!({"op":"status"})).await["links"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(protocol::receive(&b.st, old, None).await.is_err());
    assert_eq!(b.store().get(&id).unwrap().revision, 1);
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
    let ack = protocol::receive(&b.st, data.clone(), None).await.unwrap();
    let (next, _, _) = pair_before
        .prepare(&a.st, a.generation(), a.key(), false)
        .await
        .unwrap();
    assert!(
        pair_before
            .receipt(a.key(), &ticket(&next).unwrap(), ack.clone())
            .is_err()
    );
    for node in [&a, &b] {
        let local = node.link().local;
        node.command(
            json!({"op":"revoke","local_card":local.encode().unwrap(),"peer":local.peer()}),
        )
        .await;
    }
    pair(&a, &b, None).await;
    assert_ne!(pair_before.channel().unwrap(), a.link().channel().unwrap());
    assert!(
        a.link()
            .receipt(a.key(), &ticket(&data).unwrap(), ack)
            .is_err()
    );
    assert!(protocol::receive(&b.st, data, None).await.is_err());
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
async fn revoking_a_restored_offer_also_invalidates_its_approved_backup() {
    let a = Machine::new("desktop").await;
    let b = Machine::new("notebook").await;
    let file = a.st.hangar_dir.join("memory/sync.json");
    let offer = a.command(json!({"op":"offer","peer":"notebook"})).await;
    let local = &offer["links"][0]["card"];
    let pending = fs::read(&file).unwrap();
    let remote = b.command(json!({"op":"offer","peer":"desktop"})).await;
    a.command(json!({"op":"approve","peer":"notebook","local_card":local,"card":remote["links"][0]["card"]})).await;
    let approved = fs::read(&file).unwrap();
    fs::write(&file, pending).unwrap();
    a.command(json!({"op":"revoke","peer":"notebook","local_card":local}))
        .await;
    fs::write(&file, approved).unwrap();
    assert_eq!(a.command(json!({"op":"status"})).await["links"], json!([]));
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
