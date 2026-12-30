//! O cofre pelo roteador do servidor: só o dono alcança as senhas, e o preflight chega ao servidor.
use std::{net::SocketAddr, sync::{Arc, Mutex}};

use futures_util::future::BoxFuture;
use reqwest::Method;
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::{auth::TrustedHosts, config::Config, routes::{AppState, router}, vault::{Key, KeyError, KeyStore, Vault}};

const PASSWORD: &str = "senha-do-cofre-Zq81";
const OWNER: &str = "dono";

#[derive(Default)]
struct Keys(Mutex<Option<[u8; 32]>>);

impl KeyStore for Keys {
    fn read(&self) -> BoxFuture<'_, Result<Option<Key>, KeyError>> {
        let key = self.0.lock().unwrap().map(Zeroizing::new);
        Box::pin(async move { Ok(key) })
    }
    fn write(&self, key: Key) -> BoxFuture<'_, Result<(), KeyError>> {
        *self.0.lock().unwrap() = Some(*key);
        Box::pin(async { Ok(()) })
    }
}

#[test]
fn the_turn_id_follows_the_turn_of_each_kind_of_session() {
    let id = |view: Value| super::turn_id(1, 2, &view);
    let headless = id(json!({"in_progress": true, "turn_id": "a"}));
    assert!(headless.is_some());
    assert_ne!(headless, id(json!({"in_progress": true, "turn_id": "b"})));
    assert_eq!(id(json!({"in_progress": false, "turn_id": "a"})), None);
    let asked = id(json!({"terminal": true, "working_revision": null, "open_turn": 7}));
    assert_eq!(asked, id(json!({"terminal": true, "working_revision": 9, "open_turn": 7})), "a pergunta no meio não troca o turno");
    assert_eq!(id(json!({"terminal": true, "working_revision": 9, "open_turn": null})), None);
    assert_eq!(id(json!({"terminal": true, "in_progress": true, "working_revision": 9})), None, "turno lido da tela não serve");
}

async fn serve() -> (SocketAddr, tempfile::TempDir) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut state = AppState::new(Config { listen: addr, auth_token: OWNER.into(),
        internal_secret: "privado".into(), log_path: None, trusted: TrustedHosts::parse("127.0.0.1") });
    state.hangar_dir = dir.path().to_owned();
    state.vault = Arc::new(Vault::new(Arc::new(Keys::default())));
    let app = router(Arc::new(state)).into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (addr, dir)
}

async fn call(addr: SocketAddr, method: Method, path: &str, token: Option<&str>, guest: bool, body: Option<Value>) -> (u16, String) {
    let mut req = reqwest::Client::new().request(method, format!("http://{addr}{path}"));
    if let Some(token) = token { req = req.bearer_auth(token); }
    if guest { req = req.header("x-hangar-guest", "assinado"); }
    if let Some(body) = body { req = req.header("content-type", "application/json").body(body.to_string()); }
    let resp = req.send().await.unwrap();
    (resp.status().as_u16(), resp.text().await.unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_owner_and_never_a_guest() {
    let (addr, _dir) = serve().await;
    assert_eq!(call(addr, Method::PUT, "/api/vault/config", Some(OWNER), false, Some(json!({"owner": "self"}))).await.0, 200);
    let (status, raw) = call(addr, Method::POST, "/api/vault/entries", Some(OWNER), false, Some(json!({"name": "Banco", "password": PASSWORD}))).await;
    assert_eq!(status, 200);
    let id = serde_json::from_str::<Value>(&raw).unwrap()["id"].as_str().unwrap().to_owned();
    let reveal = format!("/api/vault/entries/{id}/password");
    let (status, raw) = call(addr, Method::GET, &reveal, Some(OWNER), false, None).await;
    assert_eq!((status, raw.contains(PASSWORD)), (200, true));
    let (status, raw) = call(addr, Method::GET, &reveal, Some(OWNER), true, None).await;
    assert_eq!((status, raw.contains(PASSWORD)), (403, false));
    assert_eq!(call(addr, Method::GET, "/api/vault/entries", Some(OWNER), true, None).await.0, 403);
    let (status, raw) = call(addr, Method::GET, &reveal, None, false, None).await;
    assert_eq!((status, raw.contains(PASSWORD)), (401, false));
    assert_eq!(call(addr, Method::GET, &reveal, Some("outro"), false, None).await.0, 401);
    // O `OPTIONS` é do servidor; sem ele o axum responderia 405.
    assert_ne!(call(addr, Method::OPTIONS, "/api/vault/entries", None, false, None).await.0, 405);
}
