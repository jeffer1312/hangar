//! Hooks pessoais do Claude no Codex: a leitura do `settings.json` e a rota. A escolha mora no crate da conta.
use super::{files, stage_sources};
use crate::{orchestration::codec, routes::AppState};
use axum::{extract::Request, http::{Method, StatusCode}, response::Response};
pub use hangar_codex_account_sync::personal_hooks::{filter, path};
use hangar_codex_account_sync::personal_hooks as choice;
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path, sync::Arc};

pub fn enabled(home: &Path) -> Result<BTreeSet<String>, files::Error> { Ok(choice::enabled(home)?) }

/// Os hooks do `settings.json` do Claude, sem os do Hangar.
fn source(home: &Path) -> Result<Value, files::Error> {
    let settings = files::object(&home.join(".claude/settings.json"))?;
    let hooks = stage_sources::without_app_hooks(settings.get("hooks").unwrap_or(&Value::Null));
    codec::discard(settings);
    Ok(hooks)
}

pub fn list(home: &Path) -> Result<Vec<Value>, files::Error> {
    let hooks = source(home)?;
    let on = enabled(home)?;
    let rows = choice::list(&hooks, &on);
    codec::discard(hooks);
    Ok(rows)
}

/// `Ok(false)` = não existe hook com esse id.
pub fn set(home: &Path, id: &str, on: bool) -> Result<bool, files::Error> {
    let hooks = source(home)?;
    let done = choice::set(home, &hooks, id, on)?;
    codec::discard(hooks);
    Ok(done)
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hangar_hooks_never_appear() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path();
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::write(home.join(".claude/settings.json"), json!({"hooks": {
            "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "rtk hook claude"},
                {"type": "command", "command": "\"/h/.hangar/bin/hangar-hooks\" guard-tmux"}]}],
        }}).to_string()).unwrap();
        let hooks = list(home).unwrap();
        assert_eq!(hooks.len(), 1);
        assert!(set(home, hooks[0]["id"].as_str().unwrap(), true).unwrap());
        assert_eq!(list(home).unwrap()[0]["enabled"], true);
    }
}
