//! O cofre sem o servidor: um [`Host`] vazio e as rotas numa porta de loopback.
use super::*;
use axum::routing::MethodRouter;
use futures_util::future::BoxFuture;
use hangar_api::session::SessionRow;
use hangar_core::{auth::{Auth, TrustedHosts}, diag::DiagClient, edge::Edge};
use hangar_peer_store::client::{PeerBook, PeerClient};
use std::{net::SocketAddr, path::PathBuf};

/// Nenhuma sessão na lista e nenhum aviso no celular.
struct NoServer;

impl Host for NoServer {
    fn home(&self) -> PathBuf { PathBuf::new() }
    fn session<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<Option<(SessionRow, Option<u32>)>, ListUnavailable>> {
        Box::pin(async { Ok(None) })
    }
    fn live_rows(&self) -> BoxFuture<'_, Option<Arc<Vec<SessionRow>>>> { Box::pin(async { None }) }
    fn sidecar(&self, _: &str, _: &str) -> Option<serde_json::Value> { None }
    fn launch_env(&self, _: &str, _: &str, _: &serde_json::Value) -> Option<Env> { None }
    fn announce(&self, _: &str, _: &requests::Card, _: String) {}
}

/// `token` é o do dono; o resto o teste troca antes de servir.
pub(super) fn service(token: &str, hangar_dir: &Path, vault: Vault) -> Service {
    Service {
        edge: Edge { trusted: TrustedHosts::parse("127.0.0.1"), auth: Auth::new(token), diag: DiagClient::new().with_diary(None) },
        vault: Arc::new(vault),
        vault_requests: Arc::default(),
        peers: Arc::new(PeerClient::new(PeerBook::new(None))),
        hangar_dir: hangar_dir.to_owned(),
        server_id: String::new(),
        host: Arc::new(NoServer),
    }
}

pub(super) async fn serve(service: Arc<Service>) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = http::router::<()>(service, MethodRouter::new()).into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    addr
}
