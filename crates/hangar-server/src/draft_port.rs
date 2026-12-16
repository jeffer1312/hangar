//! Porta local só da página de rascunho, aberta na primeira vez que o navegador da sessão está no app de outra
//! máquina. Esse app chega ao loopback daqui pelo túnel de portas, que recusa as portas do próprio servidor; aqui só
//! a rota da página responde, e ela só abre com o bilhete daquela página.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

use axum::{Router, routing::get};

use crate::routes::AppState;

pub(crate) async fn addr(st: &Arc<AppState>) -> std::io::Result<SocketAddr> {
    st.draft_port.get_or_try_init(|| async {
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let addr = listener.local_addr()?;
        let app = Router::new().route("/api/sessions/{name}/pages/{id}", get(crate::pages::routes::page)).with_state(st.clone());
        tokio::spawn(async move {
            if let Err(e) = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await {
                tracing::warn!(code = "draft_port_stopped", listen = %addr, "porta do rascunho parou: {e}");
            }
        });
        Ok(addr)
    }).await.copied()
}
