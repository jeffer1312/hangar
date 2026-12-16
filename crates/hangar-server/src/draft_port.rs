//! Porta local só da página de rascunho, aberta na primeira vez que o navegador da sessão está no app de outra
//! máquina. Esse app chega ao loopback daqui pelo túnel de portas, que recusa as portas do próprio servidor; aqui só
//! a rota da página responde, e só com o bilhete daquela página.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Router, routing::get};

use crate::routes::AppState;

// ponytail: a porta não se refaz se o `serve` cair; refazer quando isso aparecer no diário.
pub(crate) async fn addr(st: &Arc<AppState>) -> std::io::Result<SocketAddr> {
    st.draft_port.get_or_try_init(|| async {
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let addr = listener.local_addr()?;
        let app = Router::new().route("/api/sessions/{name}/pages/{id}", get(page)).with_state(st.clone());
        tokio::spawn(async move {
            if let Err(e) = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await {
                tracing::warn!(code = "draft_port_stopped", listen = %addr, "porta do rascunho parou: {e}");
            }
        });
        Ok(addr)
    }).await.copied()
}

/// Sem bilhete, nem passa pela conferência do token: a falha contaria contra o 127.0.0.1, que o dono usa.
async fn page(st: State<Arc<AppState>>, peer: ConnectInfo<SocketAddr>,
    path: Result<Path<(String, String)>, axum::extract::rejection::PathRejection>, req: Request) -> Response {
    if !path.as_ref().is_ok_and(|Path((name, id))| crate::pages::routes::ticket_opens(&st, &req, name, id)) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    crate::pages::routes::page(st, peer, path, req).await
}
