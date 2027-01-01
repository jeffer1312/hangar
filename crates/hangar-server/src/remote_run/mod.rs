//! Comando de uma sessão rodando em outra máquina do dono: as rotas de quem roda (`executor`), as de quem pede
//! (`origin`) e o comando (`cli`). As regras e a execução ficam no crate `hangar-remote-run`.
use crate::session_open::OpenError;

pub mod cli;
pub mod executor;
pub mod origin;

fn io(error: std::io::Error) -> OpenError { OpenError::new(500, "remote_run_io", format!("a pasta dos comandos falhou: {error}")) }

async fn body<T: serde::de::DeserializeOwned>(request: axum::extract::Request) -> Result<T, OpenError> {
    let raw = axum::body::to_bytes(request.into_body(), 1024 * 1024).await.unwrap_or_default();
    serde_json::from_slice(&raw).map_err(|_| OpenError::new(422, "remote_run_invalid", "pedido inválido"))
}
