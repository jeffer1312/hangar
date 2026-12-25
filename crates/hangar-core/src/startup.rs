//! Barreira da subida, compartilhada pelas rotas, pelo runtime e pelos serviços que esperam a preparação.
use axum::response::{IntoResponse, Response};

#[derive(Clone, Debug)]
pub struct Readiness(tokio::sync::watch::Sender<bool>, bool);
impl Default for Readiness { fn default() -> Self { Self(tokio::sync::watch::channel(true).0, false) } }
impl Readiness {
    pub fn pending() -> Self { Self(tokio::sync::watch::channel(false).0, true) }
    pub fn prepares(&self) -> bool { self.1 }
    pub fn is_ready(&self) -> bool { *self.0.borrow() }
    pub fn finish(&self) { self.0.send_replace(true); }
    pub async fn wait(&self) {
        let mut receiver = self.0.subscribe();
        let _ = receiver.wait_for(|ready| *ready).await;
    }
}

/// A resposta enquanto a preparação inicial não termina.
pub fn unavailable() -> Response {
    (axum::http::StatusCode::SERVICE_UNAVAILABLE, [(axum::http::header::CONTENT_TYPE, "application/json")], "{\"detail\":\"server_starting\"}").into_response()
}
