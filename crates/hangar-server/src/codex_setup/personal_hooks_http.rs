//! Rota dos hooks pessoais do Claude no Codex.
use super::personal_hooks::{list, set};
use crate::routes::AppState;
use axum::{extract::Request, http::{Method, StatusCode}, response::Response};
use serde_json::{Value, json};
use std::sync::Arc;

fn refused(status: StatusCode, code: &str, message: &str) -> Response {
    crate::provider_models::ModelError::coded(status.as_u16(), code, message, json!({})).response()
}

/// A porta do dono já passou em `routing`.
pub async fn handle(state: Arc<AppState>, mut request: Request) -> Response {
    let home = state.accounts.env.home.clone();
    if request.method() == Method::POST {
        let body = std::mem::replace(request.body_mut(), axum::body::Body::empty());
        let bytes = match crate::http_body_limit::read(body).await {
            Ok(bytes) => bytes,
            Err(error) if crate::http_body_limit::is_limit(&error) => return crate::http_body_limit::rejected(),
            Err(_) => return crate::http_cors::internal_error(),
        };
        let value = serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
        let (Some(id), Some(on)) = (value["id"].as_str().map(str::to_owned), value["enabled"].as_bool()) else {
            return refused(StatusCode::UNPROCESSABLE_ENTITY, "erro_corpo_invalido", "corpo inválido");
        };
        let directory = home.clone();
        match tokio::task::spawn_blocking(move || set(&directory, &id, on)).await {
            Ok(Ok(true)) => {}
            Ok(Ok(false)) => return refused(StatusCode::UNPROCESSABLE_ENTITY, "erro_codex_hook_unknown", "o hook não existe mais no Claude"),
            failed => {
                tracing::warn!(code = "codex_personal_hooks_write", ?failed, "a escolha do hook não foi gravada");
                return crate::http_cors::internal_error();
            }
        }
        match state.codex_setup_service() {
            // A rodada em curso pode ter lido a escolha anterior, e as adicionais são da manutenção.
            Ok(service) => {
                service.hooks_changed.store(true, std::sync::atomic::Ordering::SeqCst);
                service.wake.notify_one();
                if let Err(error) = service.start_again("personal_hooks").await {
                    tracing::warn!(code = "codex_personal_hooks_round", %error, "a escolha foi gravada, mas a integração não começou");
                }
            }
            // A escolha já está gravada: a próxima rodada a aplica.
            Err(error) => tracing::warn!(code = "codex_personal_hooks_round", %error, "a escolha foi gravada, mas a integração não começou"),
        }
    }
    match tokio::task::spawn_blocking(move || list(&home)).await {
        Ok(Ok(hooks)) => crate::session_write::json_response(StatusCode::OK, json!({"hooks": hooks})),
        failed => {
            tracing::warn!(code = "codex_personal_hooks_read", failed = ?failed.map(|read| read.map(|hooks| hooks.len())), "hooks pessoais ilegíveis");
            crate::http_cors::internal_error()
        }
    }
}
