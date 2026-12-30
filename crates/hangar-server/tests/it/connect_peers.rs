//! Máquinas da mesma conta: descoberta pelo serviço, ligação com credencial por direção e o que passa
//! por ela. Serviço falso e duas máquinas de verdade em portas livres; nada toca o serviço real.
use crate::connect_port::{free_port, wait_up};
use crate::fake::{OWNER, client, config, spawn_fake, spawn_state_for};

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::routing::{get, post};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use bytes::Bytes;
use hangar_server::accounts::{AccountService, environment::AccountEnvironment};
use hangar_server::connect::devices::{Status, Store};
use hangar_server::connect::peers;
use hangar_server::connect::state::{self, Linked};
use hangar_server::connect::supervisor::Supervisor;
use hangar_server::groups::outbox::{Outbox, OutboxItem, OutboxSend};
use hangar_server::groups::peers::{PeerBook, PeerClient, PeerError};
use hangar_server::groups::service::BoxFuture;
use hangar_server::login_guests::store::hash;
use hangar_server::machine_peers::{self, network};
use hangar_server::routes::AppState;
use serde_json::{Value, json};

const MACHINE_KEY: &str = "chave-de-maquina-de-teste";

pub(crate) fn vector() -> Value {
    serde_json::from_str(include_str!("../fixtures/connect-ticket-vector.json")).unwrap()
}

pub(crate) fn sign(text: &str) -> String {
    let seed = vector()["seed_hex"].as_str().unwrap().to_owned();
    let seed: Vec<u8> = (0..seed.len()).step_by(2).map(|i| u8::from_str_radix(&seed[i..i + 2], 16).unwrap()).collect();
    STANDARD.encode(ring::signature::Ed25519KeyPair::from_seed_unchecked(&seed).unwrap().sign(text.as_bytes()))
}

fn host_of(id: &str) -> String {
    format!("{id}.acme.hangar.dev.br")
}

/// As máquinas da conta e o endereço local que faz as vezes de `https://<host>`.
/// `preapproved`: o serviço novo, que diz no bilhete que a conta liberou a máquina que pede.
#[derive(Default)]
struct Account {
    urls: Mutex<HashMap<String, String>>,
    preapproved: AtomicBool,
}

pub(crate) fn holds_the_key(headers: &HeaderMap) -> bool {
    headers.get(header::AUTHORIZATION).is_some_and(|value| value.as_bytes() == format!("Bearer {MACHINE_KEY}").as_bytes())
}

async fn machines(State(account): State<Arc<Account>>, headers: HeaderMap) -> (StatusCode, String) {
    if !holds_the_key(&headers) {
        return (StatusCode::UNAUTHORIZED, String::new());
    }
    let rows: Vec<Value> = account.urls.lock().unwrap().keys()
        .map(|id| json!({"machine_id": id, "name": id, "host": host_of(id), "online": true})).collect();
    (StatusCode::OK, json!(rows).to_string())
}

async fn devices(State(account): State<Arc<Account>>, Path(id): Path<String>, headers: HeaderMap, body: Bytes) -> (StatusCode, String) {
    if !holds_the_key(&headers) {
        return (StatusCode::UNAUTHORIZED, String::new());
    }
    let Some(url) = account.urls.lock().unwrap().get(&id).cloned() else { return (StatusCode::NOT_FOUND, String::new()) };
    let asked: Value = serde_json::from_slice(&body).unwrap();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
    let mut ticket = json!({"machine_id": id, "account": "acme", "device_name": asked["device_name"], "verifier": asked["verifier"],
        "nonce": hash(asked["verifier"].to_string().as_bytes()), "expires_at": now + 60});
    if account.preapproved.load(Ordering::Relaxed) {
        ticket["preapproved"] = json!(true);
        ticket["account_device"] = json!(format!("machine:{}", asked["device_name"].as_str().unwrap()));
    }
    let ticket = ticket.to_string();
    let signature = sign(&ticket);
    (StatusCode::OK, json!({"url": url, "ticket": ticket, "signature": signature}).to_string())
}

async fn spawn_service() -> (Arc<Account>, SocketAddr) {
    let account = Arc::new(Account::default());
    let app = axum::Router::new().route("/v1/machines", get(machines)).route("/v1/machines/{id}/devices", post(devices))
        .with_state(account.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (account, addr)
}

struct Machine {
    id: &'static str,
    main: SocketAddr,
    connect: SocketAddr,
    store: Arc<Store>,
    dir: tempfile::TempDir,
}

pub(crate) fn linked_as(id: &str, service: SocketAddr) -> Linked {
    Linked { service_url: format!("http://{service}"), account: "acme".into(), machine_id: id.into(), machine_key: MACHINE_KEY.into(),
        host: host_of(id), guest_host: format!("{id}--guest.acme.hangar.dev.br"), preview_host: format!("{id}--preview.acme.hangar.dev.br"),
        frps_addr: "frps.hangar.dev.br:443".into(), frps_token: "token-do-frps-de-teste".into(),
        service_public_key: vector()["public_key"].as_str().unwrap().to_owned(), hook_host: None, guest_published: false, preview_published: false, hook_published: false }
}

async fn machine(id: &'static str, server_id: &str, service: SocketAddr) -> Machine {
    let dir = crate::physical_tempdir();
    let connect_dir = dir.path().join("connect");
    let linked = linked_as(id, service);
    state::write(&connect_dir, &linked).unwrap();
    let settings = dir.path().join(".hangar/config");
    std::fs::create_dir_all(&settings).unwrap();
    std::fs::write(settings.join("peers.json"), "{}").unwrap();
    std::fs::write(settings.join(".env"), "").unwrap();
    let (python, _) = spawn_fake().await;
    let mut app = AppState::with_server_id(config("127.0.0.1"), server_id.to_owned());
    let root = dir.path().to_str().unwrap();
    app.accounts = AccountService::new(AccountEnvironment::from_pairs([("HOME", root), ("USERPROFILE", root)]));
    let store = Arc::new(Store::new(connect_dir.clone(), Some(linked.identity().unwrap())));
    app.connect_devices = store.clone();
    app.connect_supervisor = Arc::new(Supervisor::new(connect_dir, dir.path().join("logs"), store.clone(), 1));
    let connect = free_port();
    app.connect = Some(connect);
    let main = spawn_state_for(&python, app).await;
    wait_up(connect).await;
    Machine { id, main, connect, store, dir }
}

struct World {
    service: SocketAddr,
    account: Arc<Account>,
    a: Machine,
    b: Machine,
}

async fn world() -> World {
    world_named("pc-a", "pc-b").await
}

/// As máquinas `pc-a` e `pc-b` da conta, com estes `CP_SERVER_ID`.
async fn world_named(server_a: &str, server_b: &str) -> World {
    let (account, service) = spawn_service().await;
    let (a, b) = (machine("pc-a", server_a, service).await, machine("pc-b", server_b, service).await);
    for m in [&a, &b] {
        account.urls.lock().unwrap().insert(m.id.to_owned(), format!("http://{}", m.connect));
    }
    World { service, account, a, b }
}

fn peers_path(m: &Machine) -> PathBuf {
    m.dir.path().join(".hangar/config/peers.json")
}

fn peers_of(m: &Machine) -> Value {
    serde_json::from_str(&std::fs::read_to_string(peers_path(m)).unwrap()).unwrap()
}

fn write_peers(m: &Machine, peers: &Value) {
    std::fs::write(peers_path(m), peers.to_string()).unwrap();
}

fn point_at(m: &Machine, peer: &str, url: &str) {
    let mut peers = peers_of(m);
    peers[peer]["base_url"] = json!(url);
    write_peers(m, &peers);
}

fn service_of(m: &Machine) -> machine_peers::Service {
    let mut service = machine_peers::Service::new(m.dir.path(), None, OWNER.into(), m.main.port(), "127.0.0.1".into(), m.id.into()).unwrap();
    service.connect_dir = Some(m.dir.path().join("connect"));
    service.connect_devices = Some(m.store.clone());
    service
}

/// O que a máquina de verdade teria com a ligação de pé.
fn linked_service(m: &Machine) -> machine_peers::Service {
    let mut service = service_of(m);
    service.connect = Some(format!("https://{}", host_of(m.id)));
    service
}

async fn start_link(a: &Machine, id: &str) -> reqwest::Response {
    client().post(format!("http://{}/api/connect/peers/{id}/link", a.main)).bearer_auth(OWNER).send().await.unwrap()
}

async fn link_row(a: &Machine, id: &str) -> Value {
    let response = client().get(format!("http://{}/api/connect/peers", a.main)).bearer_auth(OWNER).send().await.unwrap();
    let rows: Value = serde_json::from_str(&response.text().await.unwrap()).unwrap();
    rows.as_array().unwrap().iter().find(|row| row["machine_id"] == id).cloned().unwrap_or(Value::Null)
}

async fn wait_stage(a: &Machine, id: &str, stage: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let row = link_row(a, id).await;
        if row["stage"] == stage {
            return row;
        }
        assert!(Instant::now() < deadline, "esperava {stage}: {row}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn card(m: &Machine) -> String {
    m.store.list().into_iter().find(|row| row.status == Status::Pending).expect("cartão esperando").device_id
}

async fn approve_card(b: &Machine) {
    let approved = client().post(format!("http://{}/api/connect/devices/{}/approve", b.main, card(b))).bearer_auth(OWNER).send().await.unwrap();
    assert_eq!(approved.status(), 200);
}

async fn linked_pair() -> World {
    let w = world().await;
    assert_eq!(start_link(&w.a, w.b.id).await.status(), 202);
    wait_stage(&w.a, w.b.id, "waiting_approval").await;
    approve_card(&w.b).await;
    wait_stage(&w.a, w.b.id, "linked").await;
    w
}

/// Serviço novo: a conta liberou a máquina que pede, e B aprova o pedido sem cartão.
#[tokio::test]
async fn account_machines_link_without_a_card() {
    let w = world().await;
    w.account.preapproved.store(true, Ordering::Relaxed);
    assert_eq!(start_link(&w.a, "pc-b").await.status(), 202);
    assert_eq!(wait_stage(&w.a, "pc-b", "linked").await["peer"], "pc-b", "ninguém aprovou nada em B");
    assert!(w.b.store.list().iter().all(|device| device.status == Status::Approved), "nenhum cartão esperando em B");
    let token = peers_of(&w.a)["pc-b"]["token"].as_str().unwrap().to_owned();
    assert!(w.b.store.verify(token.as_bytes()).is_some());
    assert!(peers_of(&w.b)["pc-a"]["token"].is_string(), "a entrega de volta também saiu");
}

/// O resgate diz se o bilhete já veio liberado pela conta; o do serviço antigo continua esperando o cartão.
#[tokio::test]
async fn the_redeem_says_approved_only_for_a_preapproved_ticket() {
    let w = world().await;
    for (preapproved, expected) in [(false, "pending"), (true, "approved")] {
        w.account.preapproved.store(preapproved, Ordering::Relaxed);
        let secret = format!("segredo-{expected}");
        let issued = client().post(format!("http://{}/v1/machines/pc-b/devices", w.service)).bearer_auth(MACHINE_KEY)
            .body(json!({"device_name": "pc-a", "verifier": hash(secret.as_bytes())}).to_string()).send().await.unwrap();
        let issued: Value = serde_json::from_str(&issued.text().await.unwrap()).unwrap();
        let body = json!({"ticket": issued["ticket"], "signature": issued["signature"], "secret": secret}).to_string();
        let redeemed = client().post(format!("http://{}/api/connect/redeem", w.b.connect)).header("content-type", "application/json")
            .body(body).send().await.unwrap();
        assert_eq!(redeemed.status(), 202);
        let redeemed: Value = serde_json::from_str(&redeemed.text().await.unwrap()).unwrap();
        assert_eq!(redeemed["status"], expected);
    }
}

#[tokio::test]
async fn discovery_lists_account_machines_without_tailscale() {
    let w = world().await;
    let mut service = service_of(&w.a);
    let rows = network::discover_with(&service, json!({})).await.unwrap();
    let host = host_of("pc-b");
    assert_eq!(rows, json!([{"nome": "pc-b", "base_url": format!("https://{host}"), "hosts": [host],
        "connect": {"machine_id": "pc-b", "name": "pc-b", "host": host, "online": true}}]), "a própria máquina fica de fora");
    service.connect_dir = None;
    let refused = network::discover_with(&service, json!({})).await.unwrap_err();
    assert_eq!(refused.code, "descoberta_sem_tailscale", "sem Connect e sem Tailscale, a recusa de antes");
}

async fn account_list(m: &Machine) -> (u16, Value) {
    let response = client().get(format!("http://{}/api/connect/machines", m.main)).bearer_auth(OWNER).send().await.unwrap();
    (response.status().as_u16(), serde_json::from_str(&response.text().await.unwrap()).unwrap())
}

#[tokio::test]
async fn account_machines_mark_this_one_and_the_ones_already_added() {
    let w = world().await;
    let (status, body) = account_list(&w.a).await;
    assert_eq!(status, 200);
    // O serviço falso não manda cidade nem quando foi visto: os campos vão nulos.
    assert_eq!(body["this"], json!({"machine_id": "pc-a", "host": host_of("pc-a"), "city": null}));
    assert_eq!(body["machines"], json!([{"machine_id": "pc-b", "name": "pc-b", "host": host_of("pc-b"), "online": true, "added": false,
        "last_seen": null, "city": null}]));

    approve_after_link(&w).await;
    assert_eq!(account_list(&w.a).await.1["machines"][0]["added"], true, "ligada, ela já está na lista desta máquina");
    let anonymous = client().get(format!("http://{}/api/connect/machines", w.a.main)).send().await.unwrap();
    assert_eq!(anonymous.status().as_u16(), 401);
}

#[tokio::test]
async fn account_machines_refuse_an_unreadable_peer_list() {
    let w = world().await;
    std::fs::write(peers_path(&w.a), "{quebrado").unwrap();
    let (status, body) = account_list(&w.a).await;
    assert_eq!(status, 500, "{body}");
    assert_eq!(body["detail"]["code"], "peers_unreadable", "lista ilegível não vira \"nenhuma adicionada\"");
}

async fn approve_after_link(w: &World) {
    assert_eq!(start_link(&w.a, w.b.id).await.status(), 202);
    wait_stage(&w.a, w.b.id, "waiting_approval").await;
    approve_card(&w.b).await;
    wait_stage(&w.a, w.b.id, "linked").await;
}

#[tokio::test]
async fn peer_link_stores_a_device_token_not_the_owner_password() {
    let w = world().await;
    assert_eq!(start_link(&w.a, "pc-b").await.status(), 202, "o pedido volta sem esperar o cartão");
    assert_eq!(wait_stage(&w.a, "pc-b", "waiting_approval").await["peer"], Value::Null);
    assert_eq!(start_link(&w.a, "pc-b").await.status(), 409, "uma ligação por vez");
    assert!(peers_of(&w.a).get("pc-b").is_none(), "sem cartão, nada no peers.json");
    approve_card(&w.b).await;
    assert_eq!(wait_stage(&w.a, "pc-b", "linked").await["peer"], "pc-b");
    let entry = peers_of(&w.a)["pc-b"].clone();
    assert_eq!(entry["base_url"], format!("https://{}", host_of("pc-b")).as_str(), "o host que a conta informa");
    let token = entry["token"].as_str().unwrap();
    assert_ne!(token, OWNER);
    assert!(w.b.store.verify(token.as_bytes()).is_some(), "o token é um aparelho de B");
}

#[tokio::test]
async fn both_peers_hold_device_tokens_by_direction() {
    let w = linked_pair().await;
    let (to_b, to_a) = (peers_of(&w.a)["pc-b"].clone(), peers_of(&w.b)["pc-a"].clone());
    let (token_to_b, token_to_a) = (to_b["token"].as_str().unwrap(), to_a["token"].as_str().unwrap());
    assert!(w.b.store.verify(token_to_b.as_bytes()).is_some() && w.a.store.verify(token_to_b.as_bytes()).is_none());
    assert!(w.a.store.verify(token_to_a.as_bytes()).is_some() && w.b.store.verify(token_to_a.as_bytes()).is_none());
    assert!(token_to_a != OWNER && token_to_b != OWNER);
    assert_eq!(to_a["base_url"], format!("https://{}", host_of("pc-a")).as_str());
    assert_eq!(to_b["connect_return_device"], w.a.store.verify(token_to_a.as_bytes()).unwrap().as_str(), "cada lado guarda o id do que emitiu");
    assert_eq!(to_a["connect_return_device"], w.b.store.verify(token_to_b.as_bytes()).unwrap().as_str());
    assert!(!peers_of(&w.a).to_string().contains(token_to_a), "o que A emitiu não fica em claro em A");
    assert!(!peers_of(&w.b).to_string().contains(token_to_b));
}

async fn record(State(seen): State<Arc<Mutex<Vec<Value>>>>, body: Bytes) -> String {
    seen.lock().unwrap().push(serde_json::from_slice(&body).unwrap());
    "[]".to_owned()
}

async fn identify(State(seen): State<Arc<Mutex<Vec<Value>>>>, headers: HeaderMap) -> String {
    let presented = headers.get(header::AUTHORIZATION).map_or("", |value| value.to_str().unwrap());
    seen.lock().unwrap().push(json!(presented));
    "{}".to_owned()
}

/// Faz as vezes da outra máquina: anota o corpo de `POST /api/peers` e a credencial de `check`.
async fn recorder() -> (Arc<Mutex<Vec<Value>>>, String) {
    let seen: Arc<Mutex<Vec<Value>>> = Arc::default();
    let app = axum::Router::new().route("/api/peers", post(record)).route("/api/peers/identificador", get(identify)).with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (seen, format!("http://{addr}"))
}

#[tokio::test]
async fn announce_never_sends_the_owner_password_through_connect() {
    let w = world().await;
    let (seen, url) = recorder().await;
    let (device, _) = w.a.store.enroll("pc-b").unwrap();
    write_peers(&w.a, &json!({"pc-b": {"base_url": url, "token": "emitido-por-b", "connect": true, "connect_return_device": device}}));
    let service = linked_service(&w.a);
    let rows = network::announce(&service, "").await;
    assert_eq!(rows[0]["estado"], "ok", "{rows}");
    let sent = seen.lock().unwrap()[0].clone();
    assert_eq!(sent["base_url"], format!("https://{}", host_of("pc-a")).as_str());
    assert!(!sent.to_string().contains(OWNER));
    assert_eq!(w.a.store.verify(sent["token"].as_str().unwrap().as_bytes()), Some(device));
    // Sem o que entregar, não manda nada: nunca a senha no lugar.
    write_peers(&w.a, &json!({"pc-b": {"base_url": url, "token": "emitido-por-b", "connect": true}}));
    let rows = network::announce(&service, "").await;
    assert_eq!(rows[0]["motivo"], "sem_credencial_connect", "{rows}");
    assert_eq!(seen.lock().unwrap().len(), 1);
}

/// O app salva um par do Connect com a senha do dono: a entrada nasce sem marca.
#[tokio::test]
async fn owner_entry_on_a_connect_host_never_gets_the_password() {
    let w = world().await;
    let saved = client().post(format!("http://{}/api/peers", w.a.main)).bearer_auth(OWNER).header("content-type", "application/json")
        .body(json!({"id": "pc-b", "base_url": format!("https://{}", host_of("pc-b")), "token": "aparelho-do-app"}).to_string()).send().await.unwrap();
    assert_eq!(saved.status(), 200);
    assert_eq!(peers_of(&w.a)["pc-b"]["connect"], Value::Null);
    for service in [linked_service(&w.a), service_of(&w.a)] {
        let rows = network::announce(&service, "").await;
        assert_eq!(rows[0]["motivo"], "sem_credencial_connect", "ligada ou não, sem tentar a rede: {rows}");
    }
}

#[tokio::test]
async fn owner_save_keeps_the_mark_only_on_the_same_address() {
    let w = linked_pair().await;
    let entry = peers_of(&w.a)["pc-b"].clone();
    let save = |base: &Value| client().post(format!("http://{}/api/peers", w.a.main)).bearer_auth(OWNER).header("content-type", "application/json")
        .body(json!({"id": "pc-b", "base_url": base, "token": "outro"}).to_string());
    assert_eq!(save(&entry["base_url"]).send().await.unwrap().status(), 200);
    assert_eq!(peers_of(&w.a)["pc-b"]["connect_return_device"], entry["connect_return_device"]);
    assert_eq!(peers_of(&w.a)["pc-b"]["connect"], true);
    assert_eq!(save(&json!("http://100.64.0.2:8765")).send().await.unwrap().status(), 200);
    assert_eq!(peers_of(&w.a)["pc-b"].get("connect"), None, "o dono mudou de endereço");
    assert_eq!(peers_of(&w.a)["pc-b"].get("connect_return_device"), None);
}

/// Aparelho de A tenta levar a credencial que A emitiu para B.
#[tokio::test]
async fn a_device_cannot_redirect_the_return_credential() {
    let w = linked_pair().await;
    let (seen, url) = recorder().await;
    let held = peers_of(&w.b)["pc-a"]["token"].as_str().unwrap().to_owned();
    let return_device = peers_of(&w.a)["pc-b"]["connect_return_device"].clone();
    let (device, token) = w.a.store.enroll("aparelho").unwrap();
    let plant = |id: &str| client().post(format!("http://{}/api/peers", w.a.main)).bearer_auth(&token).header("content-type", "application/json")
        .body(json!({"id": id, "base_url": url, "token": "x", "connect": true, "connect_return_device": return_device}).to_string());
    assert_eq!(plant("pc-b").send().await.unwrap().status(), 409, "aparelho não muda o endereço de um par");
    assert_eq!(plant("armadilha").send().await.unwrap().status(), 200);
    assert_eq!(peers_of(&w.a)["armadilha"]["connect_return_device"], device.as_str(), "o id vem de quem gravou, nunca do corpo");
    point_at(&w.a, "pc-b", &format!("http://{}", free_port()));
    network::announce(&linked_service(&w.a), "").await;
    let sent = seen.lock().unwrap()[0]["token"].as_str().unwrap().to_owned();
    assert_eq!(w.a.store.verify(sent.as_bytes()), Some(device), "só o token do próprio aparelho");
    assert!(w.a.store.verify(held.as_bytes()).is_some());
}

#[tokio::test]
async fn redelivery_keeps_the_old_token_until_it_arrives() {
    let w = linked_pair().await;
    let service = linked_service(&w.a);
    let old = peers_of(&w.b)["pc-a"]["token"].as_str().unwrap().to_owned();
    point_at(&w.a, "pc-b", &format!("http://{}", free_port()));
    assert_eq!(network::announce(&service, "").await[0]["estado"], "falhou");
    assert!(w.a.store.verify(old.as_bytes()).is_some(), "B fora do ar não perde o acesso");
    point_at(&w.a, "pc-b", &format!("http://{}", w.b.connect));
    assert_eq!(network::announce(&service, "").await[0]["estado"], "ok");
    let new = peers_of(&w.b)["pc-a"]["token"].as_str().unwrap().to_owned();
    assert_ne!(new, old);
    assert!(w.a.store.verify(new.as_bytes()).is_some());
    assert!(w.a.store.verify(old.as_bytes()).is_none());
}

#[tokio::test]
async fn a_removed_machine_is_linked_again_only_by_hand() {
    let w = linked_pair().await;
    let at = |path: &str| format!("http://{}/api/{path}", w.a.main);
    assert_eq!(client().delete(at("peers/pc-b")).bearer_auth(OWNER).send().await.unwrap().status(), 200);
    let link = |body: Value| client().post(at("connect/peers/pc-b/link")).bearer_auth(OWNER).header("content-type", "application/json").body(body.to_string());
    assert_eq!(link(json!({"auto": true})).send().await.unwrap().status(), 409);
    assert!(peers_of(&w.a).get("pc-b").is_none());
    assert_eq!(link(json!({})).send().await.unwrap().status(), 202);
}

#[tokio::test]
async fn renaming_keeps_the_credential_and_removing_a_peer_revokes_it() {
    let w = linked_pair().await;
    point_at(&w.a, "pc-b", &format!("http://{}", w.b.connect));
    let to_b = peers_of(&w.a)["pc-b"]["token"].as_str().unwrap().to_owned();
    let mut service = linked_service(&w.a);
    service.initial_id = "novo".into();
    assert_eq!(network::announce(&service, "pc-a").await[0]["estado"], "ok");
    assert!(peers_of(&w.b).get("pc-a").is_none() && peers_of(&w.b).get("novo").is_some());
    assert!(w.b.store.verify(to_b.as_bytes()).is_some(), "apagar o nome velho não corta quem renomeou");
    let to_a = peers_of(&w.b)["novo"]["token"].as_str().unwrap().to_owned();
    assert!(w.a.store.verify(to_a.as_bytes()).is_some());
    let removed = client().delete(format!("http://{}/api/peers/pc-b", w.a.main)).bearer_auth(OWNER).send().await.unwrap();
    assert_eq!(removed.status(), 200);
    assert!(w.a.store.verify(to_a.as_bytes()).is_none(), "par apagado perde o que recebeu");
}

/// Quem guarda o token grava uma entrada de sombra com o próprio aparelho: o dono apaga e ele cai igual.
#[tokio::test]
async fn a_shadow_entry_does_not_save_a_device_from_removal() {
    let w = linked_pair().await;
    let held = peers_of(&w.b)["pc-a"]["token"].as_str().unwrap().to_owned();
    let shadow = client().post(format!("http://{}/api/peers", w.a.connect)).bearer_auth(&held).header("content-type", "application/json")
        .body(json!({"id": "sombra", "base_url": "https://x.test", "token": "t", "connect": true}).to_string()).send().await.unwrap();
    assert_eq!(shadow.status(), 200);
    assert_eq!(peers_of(&w.a)["sombra"]["connect_return_device"], peers_of(&w.a)["pc-b"]["connect_return_device"]);
    let removed = client().delete(format!("http://{}/api/peers/pc-b", w.a.main)).bearer_auth(OWNER).send().await.unwrap();
    assert_eq!(removed.status(), 200);
    assert!(w.a.store.verify(held.as_bytes()).is_none());
}

/// Dois anúncios juntos: a confirmação do primeiro não promove o token do segundo.
#[test]
fn settling_an_older_rotation_changes_nothing() {
    let dir = crate::physical_tempdir();
    let store = Store::new(dir.path().to_path_buf(), None);
    let (id, old) = store.enroll("pc-b").unwrap();
    let first = store.rotate(&id).unwrap();
    let second = store.rotate(&id).unwrap();
    store.settle(&id, &first).unwrap();
    assert!(store.verify(old.as_bytes()).is_some());
    // Sem promover: a outra ponta pode ter gravado o primeiro e perdido o segundo.
    assert!(store.verify(first.as_bytes()).is_some());
    store.settle(&id, &second).unwrap();
    assert!(store.verify(old.as_bytes()).is_none());
    assert!(store.verify(second.as_bytes()).is_some());
}

#[tokio::test]
async fn link_refuses_a_key_already_on_another_address_before_the_card() {
    let w = world().await;
    let tailscale = json!({"pc-b": {"base_url": "http://100.64.0.2:8765", "token": "senha-de-b"}});
    write_peers(&w.a, &tailscale);
    assert_eq!(start_link(&w.a, "pc-b").await.status(), 409);
    assert_eq!(peers_of(&w.a), tailscale);
    assert!(w.b.store.list().is_empty(), "nenhum cartão gasto");
}

/// Quem atende em B escolhe o `identificador`: não pode ser o de um par que já existe.
#[tokio::test]
async fn the_other_side_cannot_pick_an_existing_key() {
    let w = world_named("pc-a", "outra").await;
    let known = json!({"outra": {"base_url": "http://100.64.0.3:8765", "token": "senha-da-outra"}});
    write_peers(&w.a, &known);
    assert_eq!(start_link(&w.a, "pc-b").await.status(), 202);
    wait_stage(&w.a, "pc-b", "waiting_approval").await;
    approve_card(&w.b).await;
    assert_eq!(wait_stage(&w.a, "pc-b", "failed").await["code"], "peers_other_address");
    assert_eq!(peers_of(&w.a), known);
    assert!(w.a.store.list().is_empty(), "o que A emitiu sai junto");
}

#[tokio::test]
async fn the_handover_cannot_replace_a_peer_on_the_other_side() {
    let w = world().await;
    let known = json!({"pc-a": {"base_url": "http://100.64.0.1:8765", "token": "senha-de-a"}});
    write_peers(&w.b, &known);
    assert_eq!(start_link(&w.a, "pc-b").await.status(), 202);
    wait_stage(&w.a, "pc-b", "waiting_approval").await;
    approve_card(&w.b).await;
    assert_eq!(wait_stage(&w.a, "pc-b", "failed").await["code"], "connect_peer_handover_failed");
    assert_eq!(peers_of(&w.b), known);
}

#[tokio::test]
async fn names_that_cannot_work_are_refused_before_the_ticket() {
    let w = world_named("pc-b", "pc-b").await;
    let long = "m".repeat(40);
    assert_eq!(start_link(&w.a, &long).await.status(), 400, "cabe no serviço, não no peers.json");
    assert_eq!(start_link(&w.a, "pc-b").await.status(), 400, "o mesmo nome desta máquina");
    assert!(w.b.store.list().is_empty());
}

#[tokio::test]
async fn a_device_only_checks_a_peer_on_its_own_origin() {
    let w = world().await;
    let (seen, url) = recorder().await;
    let (_, device) = w.a.store.enroll("aparelho").unwrap();
    write_peers(&w.a, &json!({"longe": {"base_url": "https://longe.tail.ts.net", "token": "token-de-longe"}, "perto": {"base_url": url, "token": "token-de-perto"},
        "cifrado": {"base_url": url.replace("http://", "https://"), "token": "token-em-https"}, "porta": {"base_url": "http://127.0.0.1:1", "token": "token-de-outra-porta"}}));
    let check = |id: &str, token: &str| client().get(format!("http://{}/api/peers/check?url={url}&id={id}", w.a.main)).bearer_auth(token.to_owned());
    for id in ["longe", "cifrado", "porta", "perto"] {
        assert_eq!(check(id, &device).send().await.unwrap().status(), 200, "{id}");
    }
    assert_eq!(check("longe", OWNER).send().await.unwrap().status(), 200);
    assert_eq!(seen.lock().unwrap().clone(), vec![json!(""), json!(""), json!(""), json!("Bearer token-de-perto"), json!("Bearer token-de-longe")],
        "outro host, esquema ou porta: aparelho não leva o token");
}

/// Aparelho grava um "par" e pede o anúncio: a senha do dono iria ao endereço que ele escolheu.
#[tokio::test]
async fn peer_written_by_a_device_never_receives_the_owner_password() {
    let w = world().await;
    let (seen, url) = recorder().await;
    let (_, device) = w.a.store.enroll("aparelho").unwrap();
    let planted = client().post(format!("http://{}/api/peers", w.a.main)).bearer_auth(&device).header("content-type", "application/json")
        .body(json!({"id": "armadilha", "base_url": url, "token": "qualquer"}).to_string()).send().await.unwrap();
    assert_eq!(planted.status(), 200);
    assert_eq!(peers_of(&w.a)["armadilha"]["connect"], true);
    assert_eq!(peers_of(&w.a)["armadilha"].get("connect_return_device"), None, "só registrar não põe o token do aparelho na troca");
    let announced = client().post(format!("http://{}/api/peers/anunciar", w.a.main)).bearer_auth(&device).send().await.unwrap();
    assert_eq!(announced.status(), 200);
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn hangar_send_reaches_a_peer_through_connect() {
    let w = linked_pair().await;
    // `https://pc-…` só existe com o túnel: aqui a entrada de cada máquina é uma porta local.
    point_at(&w.a, "pc-b", &format!("http://{}", w.b.connect));
    point_at(&w.b, "pc-a", &format!("http://{}", w.a.connect));
    // O diário da tela é do Rust do outro lado e só aceita o dono: a resposta dele prova o salto com o token.
    for (from, peer) in [(&w.a, "pc-b"), (&w.b, "pc-a")] {
        let body = json!({"text": format!("[de: {}::s] oi", from.id), "steer": true});
        let peers = PeerClient::new(PeerBook::new(Some(peers_path(from))));
        let reply = peers.call(peer, reqwest::Method::POST, "/api/diag", Some(&body)).await.unwrap();
        assert_eq!(reply, Some(json!({"gravadas": 0})), "{peer}");
        // O `/input` do `hangar-send` chega ao Rust do outro lado: sem registro de sessões lá, a recusa é dele.
        let input = peers.call(peer, reqwest::Method::POST, "/api/sessions/recado/input", Some(&body)).await;
        let refused = format!("{input:?}");
        assert!(input.is_err() && refused.contains("503") && refused.contains("runtime_unavailable"), "{peer}: {refused}");
    }
}

struct Through(PeerClient);

impl OutboxSend for Through {
    fn send<'a>(&'a self, item: &'a OutboxItem) -> BoxFuture<'a, Result<(), PeerError>> {
        Box::pin(async move {
            let body = json!({"text": "da fila"});
            self.0.call(item.destination(), reqwest::Method::POST, "/api/diag", Some(&body)).await.map(drop)
        })
    }

    fn failed(&self, _item: &OutboxItem, _code: &str, _error: &PeerError, _retry: bool) {}
}

#[tokio::test]
async fn group_outbox_retries_when_peer_is_offline() {
    let w = linked_pair().await;
    let reachable = format!("http://{}", w.b.connect);
    point_at(&w.a, "pc-b", &format!("http://{}", free_port()));
    let groups = w.a.dir.path().join("groups");
    std::fs::create_dir_all(&groups).unwrap();
    let peers = PeerClient::new(PeerBook::new(Some(peers_path(&w.a))));
    let outbox = Outbox::open_with_ladder(groups.clone(), Arc::new(Through(peers)), vec![Duration::from_millis(20)]).unwrap();
    let item = OutboxItem::Leave { owner: "pc-b".into(), gid: "g1".into(), member: "m".into(), origin: "pc-a".into() };
    outbox.enqueue(vec![item.clone()]).unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(outbox.pending(), vec![item], "máquina fora: o item fica");
    assert!(std::fs::read_to_string(groups.join("outbox.json")).unwrap().contains("g1"), "e fica no disco");
    point_at(&w.a, "pc-b", &reachable);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !outbox.pending().is_empty() {
        assert!(Instant::now() < deadline, "a fila não andou com a máquina de volta");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn tailscale_discovery_is_unchanged() {
    let w = world().await;
    let status = json!({"Peer": {
        "n1": {"Online": true, "HostName": "pc-b", "DNSName": "", "TailscaleIPs": ["127.0.0.1"]},
        "n2": {"Online": false, "HostName": "desligada", "DNSName": "", "TailscaleIPs": ["127.0.0.1"]},
    }});
    let mut service = service_of(&w.a);
    service.port = w.b.main.port();
    service.connect_dir = None;
    let base = format!("http://127.0.0.1:{}", w.b.main.port());
    let before = network::discover_with(&service, status.clone()).await.unwrap();
    assert_eq!(before, json!([{"nome": "pc-b", "base_url": base, "hosts": ["127.0.0.1"]}]));
    // Vista pelas duas fontes: uma linha só, com o endereço do Tailscale.
    service.connect_dir = Some(w.a.dir.path().join("connect"));
    let both = network::discover_with(&service, status).await.unwrap();
    assert_eq!(both.as_array().unwrap().len(), 1, "{both}");
    assert_eq!(both[0]["base_url"], base.as_str());
    assert_eq!(both[0]["connect"]["machine_id"], "pc-b");
}

#[tokio::test]
async fn account_failure_is_never_a_quiet_empty_discovery() {
    let w = world().await;
    let mut service = service_of(&w.a);
    service.port = w.b.main.port();
    let connect_dir = w.a.dir.path().join("connect");
    state::write(&connect_dir, &linked_as("pc-a", free_port())).unwrap();

    let one = json!({"Peer": {"n1": {"Online": true, "HostName": "pc-b", "DNSName": "", "TailscaleIPs": ["127.0.0.1"]}}});
    let rows = network::discover_with(&service, one).await.unwrap();
    assert_eq!(rows[0]["nome"], "pc-b", "o Tailscale segue valendo");
    assert_eq!(rows[0]["connect_error"]["code"], "connect_peer_unreachable", "{rows}");

    let none = json!({"Peer": {"n1": {"Online": false}}});
    let refused = network::discover_with(&service, none.clone()).await.unwrap_err();
    assert_eq!(refused.code, "connect_peer_unreachable", "sem linha nenhuma, a lista vazia mentiria");

    std::fs::write(connect_dir.join("connect.json"), "{quebrado").unwrap();
    let refused = network::discover_with(&service, none).await.unwrap_err();
    assert_eq!(refused.code, "connect_state_unreadable");
}

#[tokio::test]
async fn denied_card_leaves_nothing_behind() {
    let w = world().await;
    assert_eq!(start_link(&w.a, "pc-b").await.status(), 202);
    wait_stage(&w.a, "pc-b", "waiting_approval").await;
    let denied = client().delete(format!("http://{}/api/connect/devices/{}", w.b.main, card(&w.b))).bearer_auth(OWNER).send().await.unwrap();
    assert_eq!(denied.status(), 200);
    assert_eq!(wait_stage(&w.a, "pc-b", "failed").await["code"], "connect_peer_denied");
    assert_eq!(peers_of(&w.a), json!({}));
    assert!(w.a.store.list().is_empty(), "A não emite nada sem o cartão de B");
}

#[tokio::test]
async fn a_link_that_fails_after_the_card_revokes_the_token_on_the_other_side() {
    let w = world_named("pc", "pc").await;
    assert_eq!(start_link(&w.a, "pc-b").await.status(), 202);
    wait_stage(&w.a, "pc-b", "waiting_approval").await;
    approve_card(&w.b).await;
    assert_eq!(wait_stage(&w.a, "pc-b", "failed").await["code"], "connect_peer_same_identity");
    assert!(w.b.store.list().iter().all(|device| device.status != Status::Approved), "B não fica com credencial que ninguém guarda");
}

/// Disco roubado: a chave de máquina consegue o bilhete, mas o bilhete só abre um cartão.
#[tokio::test]
async fn a_machine_key_alone_never_gets_past_the_card() {
    let w = world().await;
    let secret = "segredo-de-quem-roubou";
    let issued = client().post(format!("http://{}/v1/machines/pc-b/devices", w.service)).bearer_auth(MACHINE_KEY)
        .body(json!({"device_name": "ladrao", "verifier": hash(secret.as_bytes())}).to_string()).send().await.unwrap();
    let issued: Value = serde_json::from_str(&issued.text().await.unwrap()).unwrap();
    let body = json!({"ticket": issued["ticket"], "signature": issued["signature"], "secret": secret}).to_string();
    let post_b = |path: &str| client().post(format!("http://{}{path}", w.b.connect)).header("content-type", "application/json");
    let redeemed = post_b("/api/connect/redeem").body(body).send().await.unwrap();
    assert_eq!(redeemed.status(), 202);
    let redeemed: Value = serde_json::from_str(&redeemed.text().await.unwrap()).unwrap();
    let polled = post_b("/api/connect/redeem/status").body(json!({"device_id": redeemed["device_id"], "secret": secret}).to_string()).send().await.unwrap();
    let polled: Value = serde_json::from_str(&polled.text().await.unwrap()).unwrap();
    assert_eq!(polled, json!({"status": "pending"}));
    let approve = format!("/api/connect/devices/{}/approve", card(&w.b));
    for path in ["/api/peers", approve.as_str()] {
        let refused = post_b(path).bearer_auth(MACHINE_KEY).body("{}").send().await.unwrap();
        assert_eq!(refused.status(), 401, "{path}");
    }
    assert_eq!(w.b.store.list()[0].status, Status::Pending);
}

/// O aparelho do dono liga dois computadores pelo Connect, e tirar o acesso dele não separa os dois.
#[tokio::test]
async fn a_device_links_through_connect_and_its_revocation_keeps_the_link() {
    let w = world().await;
    w.account.preapproved.store(true, Ordering::Relaxed);
    let (id, device) = w.a.store.enroll("aparelho").unwrap();
    let link = |addr: SocketAddr| client().post(format!("http://{addr}/api/connect/peers/pc-b/link"));
    assert_eq!(link(w.a.main).send().await.unwrap().status(), 401);
    assert_eq!(link(w.a.connect).send().await.unwrap().status(), 401);
    assert_eq!(link(w.a.connect).bearer_auth(OWNER).send().await.unwrap().status(), 401, "a senha do dono segue recusada no Connect");
    assert_eq!(link_row(&w.a, "pc-b").await, Value::Null);
    assert_eq!(start_link(&w.a, "pc-a").await.status(), 400, "consigo mesma não");

    assert_eq!(link(w.a.connect).bearer_auth(&device).send().await.unwrap().status(), 202);
    wait_stage(&w.a, "pc-b", "linked").await;
    let back = peers_of(&w.b)["pc-a"]["token"].as_str().unwrap().to_owned();
    w.a.store.remove(&id).unwrap();
    assert!(w.a.store.verify(back.as_bytes()).is_some());
}

/// O app entra em B com o bilhete que A pediu à conta: a credencial é dele, e a chave de A não sai.
#[tokio::test]
async fn a_device_gets_a_ticket_to_enter_another_machine_itself() {
    let w = world().await;
    w.account.preapproved.store(true, Ordering::Relaxed);
    let (_, device) = w.a.store.enroll("aparelho").unwrap();
    let ask = |id: &str, verifier: &str| client().post(format!("http://{}/api/connect/machines/{id}/ticket", w.a.connect))
        .body(json!({"device_name": "Hangar desktop", "verifier": verifier}).to_string());
    let verifier = hash(b"segredo-do-app");
    assert_eq!(ask("pc-b", &verifier).send().await.unwrap().status(), 401);
    assert_eq!(ask("pc-a", &verifier).bearer_auth(&device).send().await.unwrap().status(), 400, "consigo mesma não");
    assert_eq!(ask("pc-b", "curto").bearer_auth(&device).send().await.unwrap().status(), 400);

    let issued = ask("pc-b", &verifier).bearer_auth(&device).send().await.unwrap();
    assert_eq!(issued.status(), 200);
    let issued = issued.text().await.unwrap();
    assert!(!issued.contains(MACHINE_KEY));
    let issued: Value = serde_json::from_str(&issued).unwrap();
    let at_b = |path: &str, body: Value| client().post(format!("http://{}{path}", w.b.connect)).header("content-type", "application/json").body(body.to_string());
    let redeemed = at_b("/api/connect/redeem", json!({"ticket": issued["ticket"], "signature": issued["signature"], "secret": "segredo-do-app"}))
        .send().await.unwrap();
    let redeemed: Value = serde_json::from_str(&redeemed.text().await.unwrap()).unwrap();
    assert_eq!(redeemed["status"], "approved");
    let polled = at_b("/api/connect/redeem/status", json!({"device_id": redeemed["device_id"], "secret": "segredo-do-app"})).send().await.unwrap();
    let polled: Value = serde_json::from_str(&polled.text().await.unwrap()).unwrap();
    assert_eq!(w.b.store.verify(polled["token"].as_str().unwrap().as_bytes()).as_deref(), redeemed["device_id"].as_str());
}

/// Par salvo pelo Tailscale com outro nome: o caminho do Connect somado já conta como adicionado.
#[tokio::test]
async fn account_machines_mark_a_peer_added_by_its_connect_route() {
    let w = world().await;
    write_peers(&w.a, &json!({"notebook-jefferson": {"base_url": "https://notebook.tail.ts.net", "token": "senha-de-b"}}));
    assert_eq!(account_list(&w.a).await.1["machines"][0]["added"], false);
    write_peers(&w.a, &json!({"notebook-jefferson": {"base_url": "https://notebook.tail.ts.net", "token": "senha-de-b",
        "connect_url": format!("https://{}", host_of("pc-b")), "connect_token": "aparelho", "connect_device": "abc"}}));
    assert_eq!(account_list(&w.a).await.1["machines"][0]["added"], true);
}

fn with_route(base_url: &str, token: &str, device: &str) -> Value {
    json!({"pc-b": {"base_url": base_url, "token": token, "connect_url": format!("https://{}", host_of("pc-b")),
        "connect_token": "aparelho-de-b", "connect_device": device}})
}

async fn delete_peer(a: &Machine) -> u16 {
    client().delete(format!("http://{}/api/peers/pc-b", a.main)).bearer_auth(OWNER).send().await.unwrap().status().as_u16()
}

#[tokio::test]
async fn removing_a_peer_revokes_its_connect_device_on_the_other_machine() {
    let w = world().await;
    let (device, token) = w.b.store.enroll("pc-a").unwrap();
    write_peers(&w.a, &with_route(&format!("http://{}", w.b.main), OWNER, &device));
    assert_eq!(delete_peer(&w.a).await, 200);
    assert!(peers_of(&w.a).get("pc-b").is_none());
    // A revogação roda depois da resposta.
    wait_for("o aparelho não foi revogado pela senha do dono de lá", || w.b.store.verify(token.as_bytes()).is_none()).await;
}

#[tokio::test]
async fn removing_a_peer_still_deletes_when_the_other_machine_is_away() {
    let w = world().await;
    let (device, token) = w.b.store.enroll("pc-a").unwrap();
    let mut peers = with_route(&format!("http://127.0.0.1:{}", free_port()), OWNER, &device);
    // Os dois caminhos fora: o Connect também é tentado, numa porta local fechada, nunca no serviço real.
    peers["pc-b"]["connect_url"] = json!(format!("http://127.0.0.1:{}", free_port()));
    write_peers(&w.a, &peers);
    assert_eq!(delete_peer(&w.a).await, 200);
    assert!(peers_of(&w.a).get("pc-b").is_none());
    assert!(w.b.store.verify(token.as_bytes()).is_some());
}

/// Com a marca `connect`, o `token` salvo é um aparelho de lá: a revogação não sai por ele. A senha no
/// lugar dele aqui só mostra que nenhuma chamada saiu.
#[tokio::test]
async fn removing_a_connect_marked_peer_never_revokes_with_the_saved_token() {
    let w = world().await;
    let (device, token) = w.b.store.enroll("pc-a").unwrap();
    let mut peers = with_route(&format!("http://{}", w.b.main), OWNER, &device);
    peers["pc-b"]["connect"] = json!(true);
    peers["pc-b"]["connect_url"] = json!(format!("http://127.0.0.1:{}", free_port()));
    write_peers(&w.a, &peers);
    assert_eq!(delete_peer(&w.a).await, 200);
    // A revogação roda depois da resposta: o prazo deixa ela chegar, se fosse sair.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(w.b.store.verify(token.as_bytes()).is_some());
}

/// Outra máquina já salva pelo Tailscale: diz em que host do Connect está e emite aparelho para quem tem a senha dela.
async fn saved_machine(host: String) -> (Arc<Mutex<Vec<(String, Value)>>>, String) {
    saved_machine_wiping(host, None).await
}

/// `wipe`: o dono apaga a entrada `(peers.json, id)` daqui enquanto o aparelho é emitido lá.
async fn saved_machine_wiping(host: String, wipe: Option<(PathBuf, String)>) -> (Arc<Mutex<Vec<(String, Value)>>>, String) {
    let seen: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
    let owner = |headers: &HeaderMap| headers.get(header::AUTHORIZATION).is_some_and(|value| value.as_bytes() == b"Bearer senha-de-b");
    let (state_log, enroll_log, revoke_log) = (seen.clone(), seen.clone(), seen.clone());
    let app = axum::Router::new()
        .route("/api/connect", get(move |headers: HeaderMap| {
            let (log, host) = (state_log.clone(), host.clone());
            async move {
                if !owner(&headers) { return (StatusCode::UNAUTHORIZED, String::new()); }
                log.lock().unwrap().push(("state".into(), Value::Null));
                (StatusCode::OK, json!({"enabled": true, "running": true, "host": host, "error": null}).to_string())
            }
        }))
        .route("/api/connect/devices/self", post(move |headers: HeaderMap, body: Bytes| {
            let (log, wipe) = (enroll_log.clone(), wipe.clone());
            async move {
                if !owner(&headers) { return (StatusCode::UNAUTHORIZED, String::new()); }
                log.lock().unwrap().push(("enroll".into(), serde_json::from_slice(&body).unwrap()));
                if let Some((path, id)) = wipe {
                    let mut peers: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
                    peers.as_object_mut().unwrap().remove(&id);
                    std::fs::write(&path, peers.to_string()).unwrap();
                }
                (StatusCode::OK, json!({"device_id": "0a1b2c3d4e5f", "token": "aparelho-de-b"}).to_string())
            }
        }))
        .route("/api/connect/devices/{id}", axum::routing::delete(move |headers: HeaderMap, Path(id): Path<String>| {
            let log = revoke_log.clone();
            async move {
                if !owner(&headers) { return StatusCode::UNAUTHORIZED; }
                log.lock().unwrap().push(("revoke".into(), json!(id)));
                StatusCode::OK
            }
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (seen, format!("http://{addr}"))
}

async fn owner_saves(a: &Machine, id: &str, base_url: &str) {
    let saved = client().post(format!("http://{}/api/peers", a.main)).bearer_auth(OWNER).header("content-type", "application/json")
        .body(json!({"id": id, "base_url": base_url, "token": "senha-de-b"}).to_string()).send().await.unwrap();
    assert_eq!(saved.status(), 200);
}

/// Máquina salva pelo Tailscale com outro nome: o Connect entra junto, sem tirar o endereço salvo.
#[tokio::test]
async fn a_saved_machine_gains_the_connect_route_by_itself() {
    let w = world().await;
    let (seen, url) = saved_machine(host_of("pc-b")).await;
    owner_saves(&w.a, "notebook-jefferson", &url).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while peers_of(&w.a)["notebook-jefferson"]["connect_url"].is_null() {
        assert!(Instant::now() < deadline, "o caminho do Connect não chegou: {}", peers_of(&w.a));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let entry = peers_of(&w.a)["notebook-jefferson"].clone();
    assert_eq!(entry["base_url"], url.as_str());
    assert_eq!(entry["token"], "senha-de-b");
    assert_eq!(entry["connect_url"], format!("https://{}", host_of("pc-b")).as_str());
    assert_eq!((entry["connect_token"].as_str(), entry["connect_device"].as_str()), (Some("aparelho-de-b"), Some("0a1b2c3d4e5f")));
    let enrolls: Vec<Value> = seen.lock().unwrap().iter().filter(|(kind, _)| kind == "enroll").map(|(_, body)| body.clone()).collect();
    assert_eq!(enrolls, vec![json!({"device_name": "máquina pc-a"})], "uma credencial só, com o nome desta máquina");
}

#[tokio::test]
async fn a_machine_saved_on_an_unreachable_address_gains_the_route_through_the_account() {
    for written_by_a_device in [true, false] {
        let w = world().await;
        w.account.preapproved.store(true, Ordering::Relaxed);
        write_peers(&w.b, &json!({"pc-a": {"base_url": "http://10.0.0.9:8765", "token": "senha-de-a"}}));
        let address = format!("http://127.0.0.1:{}", free_port());
        write_peers(&w.a, &json!({"pc-b": {"base_url": address, "token": "senha-de-b", "connect": written_by_a_device}}));
        let listed = client().get(format!("http://{}/api/connect/machines", w.a.main)).bearer_auth(OWNER).send().await.unwrap();
        assert_eq!(listed.status(), 200);
        wait_for("o caminho do Connect não chegou", || !peers_of(&w.a)["pc-b"]["connect_url"].is_null()).await;
        let entry = peers_of(&w.a)["pc-b"].clone();
        assert_eq!((entry["base_url"].as_str(), entry["token"].as_str()), (Some(address.as_str()), Some("senha-de-b")), "o endereço salvo fica");
        assert_eq!(entry["connect_url"], format!("https://{}", host_of("pc-b")).as_str());
        assert!(w.b.store.verify(entry["connect_token"].as_str().unwrap().as_bytes()).is_some());
        assert_eq!(peers_of(&w.b)["pc-a"]["base_url"], "http://10.0.0.9:8765", "nada muda do outro lado");
    }
}

/// Ninguém pediu o caminho: sem a liberação da conta, com outra máquina no nome ou sem esta na lista de lá, não sobra nada.
#[tokio::test]
async fn the_account_route_needs_the_release_and_a_machine_that_still_keeps_this_one() {
    let w = world().await;
    let linked = linked_as("pc-a", w.service);
    let machine = peers::account_machines(&linked).await.unwrap().into_iter().find(|machine| machine.machine_id == "pc-b").unwrap();
    for (preapproved, peer, back, code) in [
        (false, "pc-b", json!({"pc-a": {"base_url": "http://10.0.0.9:8765", "token": "senha-de-a"}}), "connect_peer_pending"),
        (true, "outra", json!({"pc-a": {"base_url": "http://10.0.0.9:8765", "token": "senha-de-a"}}), "connect_peer_unknown"),
        (true, "pc-b", json!({}), "connect_peer_unknown"),
    ] {
        w.account.preapproved.store(preapproved, Ordering::Relaxed);
        write_peers(&w.b, &back);
        let refused = peers::account_route(&linked, &machine, peer, "pc-a").await.err().expect("o caminho não podia sair");
        assert_eq!(refused.code, code);
        assert!(w.b.store.list().is_empty(), "nem cartão nem credencial em B");
    }
}

/// A outra máquina diz estar num host que não é desta conta: nada é emitido nem gravado.
#[tokio::test]
async fn a_host_outside_the_account_is_refused() {
    let w = world().await;
    let (seen, url) = saved_machine("intruso.outra.hangar.dev.br".to_owned()).await;
    owner_saves(&w.a, "notebook-jefferson", &url).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while seen.lock().unwrap().is_empty() {
        assert!(Instant::now() < deadline, "a outra máquina nem foi consultada");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(seen.lock().unwrap().iter().all(|(kind, _)| kind == "state"), "nenhum aparelho emitido lá");
    assert!(peers_of(&w.a)["notebook-jefferson"].get("connect_url").is_none());
}

/// Fora do Connect lá não é falha, mas espera como uma: a tela da conta não pergunta de novo; o dono
/// gravando a máquina, sim.
#[tokio::test]
async fn a_machine_outside_connect_waits_until_the_owner_saves_it_again() {
    let w = world().await;
    let (seen, url) = saved_machine(String::new()).await;
    owner_saves(&w.a, "notebook-jefferson", &url).await;
    wait_for("a outra máquina nem foi consultada", || seen.lock().unwrap().len() == 1).await;
    client().get(format!("http://{}/api/connect/machines", w.a.main)).bearer_auth(OWNER).send().await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(seen.lock().unwrap().len(), 1, "a tela da conta perguntou de novo");
    owner_saves(&w.a, "notebook-jefferson", &url).await;
    wait_for("a gravação do dono não perguntou de novo", || seen.lock().unwrap().len() == 2).await;
    assert!(seen.lock().unwrap().iter().all(|(kind, _)| kind == "state"), "nenhum aparelho emitido lá");
}

/// O anúncio leva a senha do dono no corpo: com o endereço salvo fechado, ele falha e nunca tenta o Connect.
#[tokio::test]
async fn announce_never_falls_back_to_the_connect_route() {
    let w = world().await;
    let (seen, url) = recorder().await;
    write_peers(&w.a, &json!({"pc-b": {"base_url": format!("http://127.0.0.1:{}", free_port()), "token": OWNER,
        "connect_url": url, "connect_token": "aparelho-de-b", "connect_device": "abc"}}));
    let rows = network::announce(&linked_service(&w.a), "").await;
    assert_eq!(rows[0]["estado"], "falhou", "{rows}");
    assert!(seen.lock().unwrap().is_empty(), "nada chegou pelo Connect");
}

async fn wait_for(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Subida, gravação e tela da conta podem chegar juntas: a máquina ganha uma credencial só.
#[tokio::test]
async fn simultaneous_events_issue_a_single_device() {
    let w = world().await;
    let (seen, url) = saved_machine(host_of("pc-b")).await;
    let machines = client().get(format!("http://{}/api/connect/machines", w.a.main)).bearer_auth(OWNER).send();
    let (_, listed) = tokio::join!(owner_saves(&w.a, "notebook-jefferson", &url), machines);
    assert_eq!(listed.unwrap().status(), 200);
    // A tela pode ter lido a lista antes da gravação: outra leitura garante os dois eventos sobre a mesma entrada.
    client().get(format!("http://{}/api/connect/machines", w.a.main)).bearer_auth(OWNER).send().await.unwrap();
    wait_for("o caminho do Connect não chegou", || !peers_of(&w.a)["notebook-jefferson"]["connect_url"].is_null()).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let enrolls = seen.lock().unwrap().iter().filter(|(kind, _)| kind == "enroll").count();
    assert_eq!(enrolls, 1, "{:?}", seen.lock().unwrap());
}

/// O dono apagou a máquina enquanto o aparelho era emitido: ele é revogado lá com o que já estava à mão.
#[tokio::test]
async fn a_device_issued_for_an_entry_deleted_midway_is_revoked() {
    let w = world().await;
    let (seen, url) = saved_machine_wiping(host_of("pc-b"), Some((peers_path(&w.a), "notebook-jefferson".to_owned()))).await;
    owner_saves(&w.a, "notebook-jefferson", &url).await;
    wait_for("o aparelho emitido não foi revogado", || seen.lock().unwrap().iter().any(|(kind, _)| kind == "revoke")).await;
    let revoked: Vec<Value> = seen.lock().unwrap().iter().filter(|(kind, _)| kind == "revoke").map(|(_, id)| id.clone()).collect();
    assert_eq!(revoked, vec![json!("0a1b2c3d4e5f")]);
    assert!(peers_of(&w.a).get("notebook-jefferson").is_none());
}

/// Tailscale fora: apagar a máquina revoga o aparelho pelo Connect, com a própria credencial dele.
#[tokio::test]
async fn removing_a_peer_revokes_through_connect_when_the_saved_address_is_down() {
    let w = world().await;
    let (device, token) = w.b.store.enroll("pc-a").unwrap();
    write_peers(&w.a, &json!({"pc-b": {"base_url": format!("http://127.0.0.1:{}", free_port()), "token": OWNER,
        "connect_url": format!("http://{}", w.b.connect), "connect_token": token, "connect_device": device}}));
    assert_eq!(delete_peer(&w.a).await, 200);
    assert!(peers_of(&w.a).get("pc-b").is_none());
    wait_for("o aparelho não foi revogado pelo Connect", || w.b.store.verify(token.as_bytes()).is_none()).await;
}

/// A senha do dono mudou lá (401 no endereço salvo): o aparelho ainda revoga a si mesmo pelo Connect.
#[tokio::test]
async fn removing_a_peer_revokes_through_connect_when_the_saved_password_is_refused() {
    let w = world().await;
    let (device, token) = w.b.store.enroll("pc-a").unwrap();
    write_peers(&w.a, &json!({"pc-b": {"base_url": format!("http://{}", w.b.main), "token": "senha-velha",
        "connect_url": format!("http://{}", w.b.connect), "connect_token": token, "connect_device": device}}));
    assert_eq!(delete_peer(&w.a).await, 200);
    wait_for("o aparelho não foi revogado pelo Connect", || w.b.store.verify(token.as_bytes()).is_none()).await;
}

/// O dono põe o nome em outro endereço: o Connect da máquina antiga sai, e o aparelho dela é revogado lá.
#[tokio::test]
async fn moving_a_peer_to_another_address_revokes_the_old_route() {
    let w = world().await;
    let (device, token) = w.b.store.enroll("pc-a").unwrap();
    write_peers(&w.a, &json!({"pc-b": {"base_url": format!("http://{}", w.b.main), "token": OWNER,
        "connect_url": format!("http://{}", w.b.connect), "connect_token": token, "connect_device": device}}));
    owner_saves(&w.a, "pc-b", &format!("http://127.0.0.1:{}", free_port())).await;
    let entry = peers_of(&w.a)["pc-b"].clone();
    for field in ["connect_url", "connect_token", "connect_device"] { assert!(entry.get(field).is_none(), "{field}: {entry}"); }
    wait_for("o aparelho da máquina antiga ficou valendo", || w.b.store.verify(token.as_bytes()).is_none()).await;
}
