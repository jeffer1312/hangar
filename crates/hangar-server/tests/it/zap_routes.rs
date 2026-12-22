//! As rotas `/api/zap*` montadas no servidor: só o dono na porta principal, e a porta do convidado sem elas.
use std::net::SocketAddr;
use std::sync::Arc;

use hangar_server::routes::{AppState, guest_router, router};
use hangar_server::share::gate::GuestConn;
use hangar_zap::ZapManager;
use hangar_zap::install::Context;
use serde_json::Value;

use crate::fake::{self, OWNER, client};

async fn get(addr: SocketAddr, token: Option<&str>) -> (u16, Value) {
    let mut request = client().get(format!("http://{addr}/api/zap"));
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    (status, serde_json::from_str(&response.text().await.unwrap()).unwrap_or(Value::Null))
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_owner_reads_the_zap_and_the_guest_port_has_no_zap() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::new(fake::config(""));
    let ctx = Context::new(dir.path());
    assert!(state.zap.set(ZapManager::with_context(ctx, Arc::new(|| Box::pin(async { true })))).is_ok());
    let app = Arc::new(state);
    let bind = || async { tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap() };
    let (public, guest) = (bind().await, bind().await);
    let (public_addr, guest_addr) = (public.local_addr().unwrap(), guest.local_addr().unwrap());
    let (owner_app, guest_app) = (router(app.clone()), guest_router(app));
    let owner_server = tokio::spawn(async move { axum::serve(public, owner_app.into_make_service_with_connect_info::<SocketAddr>()).await.unwrap() });
    let guest_server = tokio::spawn(async move { axum::serve(guest, guest_app.into_make_service_with_connect_info::<GuestConn>()).await.unwrap() });

    let (status, state) = get(public_addr, Some(OWNER)).await;
    assert_eq!(status, 200, "{state}");
    assert!(state["supported"].is_boolean() && state["installed"] == false, "{state}");
    let (status, _) = get(public_addr, Some("errado")).await;
    assert_eq!(status, 401, "quem não é o dono");
    let (status, body) = get(guest_addr, Some(OWNER)).await;
    assert_ne!(status, 200, "a 8766 não monta o zap: {body}");
    assert!(body.get("supported").is_none(), "{body}");

    owner_server.abort();
    guest_server.abort();
}
