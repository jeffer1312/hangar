//! `GET`/`PUT /api/accounts/order`: a ordem das contas escolhida pelo dono, por agente.
//! Somente do dono (`gate` + `not_owner`), nunca montada na porta 8766 do convidado.
use std::net::SocketAddr;
use std::sync::Arc;

use axum::body::to_bytes;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{Method, StatusCode};
use axum::response::Response;
use hangar_limit_switch::{AccountOrderError, AccountOrderStore, Harness};
use serde::Deserialize;
use serde_json::json;

use crate::routes::{AppState, gate};
use crate::session_write::{detail_body, json_response, not_owner};

const BODY_LIMIT: usize = 64 * 1024;

/// A ordem de um agente (ids de `/api/credenciais`); lista vazia volta à escolha automática.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Update { provider: Harness, accounts: Vec<String> }

/// Handler de `GET`/`PUT /api/accounts/order`.
pub async fn order(State(state): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request) -> Response {
    match gate(&state, peer, &request).await {
        Ok((_, true)) => {}
        Ok((_, false)) => return not_owner(&state, peer, request).await,
        Err(error) => return crate::auth::unavailable(error),
    }
    let store = AccountOrderStore::for_home(&state.accounts.env.home);
    let result = if request.method() == Method::PUT {
        let update = to_bytes(request.into_body(), BODY_LIMIT).await.ok()
            .and_then(|raw| serde_json::from_slice::<Update>(&raw).ok());
        let Some(Update { provider, accounts }) = update else {
            return failure(StatusCode::UNPROCESSABLE_ENTITY, "erro_corpo_invalido", "ordem das contas inválida");
        };
        tokio::task::spawn_blocking(move || store.set(provider, accounts)).await
    } else {
        tokio::task::spawn_blocking(move || store.load()).await
    };
    match result {
        Ok(Ok(order)) => json_response(StatusCode::OK, json!(order)),
        Ok(Err(error @ (AccountOrderError::Unsupported | AccountOrderError::WrongProvider(_) | AccountOrderError::Duplicate(_)))) =>
            failure(StatusCode::UNPROCESSABLE_ENTITY, "account_order_invalid", &error.to_string()),
        Ok(Err(error)) => {
            tracing::warn!(code = "account_order_unavailable", error = &error as &dyn std::error::Error, "ordem das contas não lida ou não gravada");
            state.diag.report("rust.account_order", "contas", "account_order_unavailable", "ordem das contas não lida ou não gravada");
            failure(StatusCode::SERVICE_UNAVAILABLE, "account_order_unavailable", &error.to_string())
        }
        Err(error) => {
            tracing::warn!(code = "account_order_unavailable", error = &error as &dyn std::error::Error, "leitura ou gravação da ordem das contas interrompida");
            failure(StatusCode::SERVICE_UNAVAILABLE, "account_order_unavailable", "não foi possível ler ou gravar a ordem das contas")
        }
    }
}

fn failure(status: StatusCode, code: &str, message: &str) -> Response {
    json_response(status, detail_body(code, message, json!({})))
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use serde_json::Value;

    use super::*;
    use crate::accounts::{AccountService, environment::AccountEnvironment};
    use crate::auth::TrustedHosts;
    use crate::config::Config;

    fn test_state(home: &std::path::Path) -> Arc<AppState> {
        let mut state = AppState::new(Config {
            listen: "127.0.0.1:0".parse().expect("listen"),
            internal_secret: "secret".into(),
            auth_token: "owner-token".into(),
            log_path: None,
            trusted: TrustedHosts::parse("127.0.0.1"),
        });
        let home = home.to_string_lossy().into_owned();
        state.accounts = AccountService::new(AccountEnvironment::from_map(
            [("HOME".into(), home.clone()), ("USERPROFILE".into(), home)].into()));
        Arc::new(state)
    }

    async fn call(state: &Arc<AppState>, body: Option<Value>) -> (StatusCode, Value) {
        let request = Request::builder().method(if body.is_some() { Method::PUT } else { Method::GET })
            .uri("/api/accounts/order").header("authorization", "Bearer owner-token")
            .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string()))).expect("request");
        let response = order(State(state.clone()), ConnectInfo("127.0.0.1:43210".parse().expect("peer")), request).await;
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.expect("corpo");
        (status, serde_json::from_slice(&bytes).expect("corpo JSON"))
    }

    #[tokio::test]
    async fn the_order_is_saved_per_provider_and_cleared_with_an_empty_list() {
        let home = tempfile::tempdir().expect("tempdir");
        let state = test_state(home.path());
        assert_eq!(call(&state, None).await.1["claude"], json!([]));

        let (status, saved) = call(&state, Some(json!({"provider": "claude", "accounts": ["claude:/b", "claude:/a"]}))).await;
        assert_eq!((status, &saved["claude"]), (StatusCode::OK, &json!(["claude:/b", "claude:/a"])));
        call(&state, Some(json!({"provider": "codex", "accounts": ["codex:/x"]}))).await;
        call(&state, Some(json!({"provider": "claude", "accounts": []}))).await;
        let (_, read) = call(&state, None).await;
        assert_eq!((&read["claude"], &read["codex"]), (&json!([]), &json!(["codex:/x"])));
    }

    #[tokio::test]
    async fn a_list_that_does_not_fit_the_provider_is_refused() {
        let home = tempfile::tempdir().expect("tempdir");
        let state = test_state(home.path());
        for body in [
            json!({"provider": "claude", "accounts": ["codex:/x"]}),
            json!({"provider": "codex", "accounts": ["codex:/x", "codex:/x"]}),
            json!({"provider": "kimi", "accounts": []}),
        ] {
            let (status, answer) = call(&state, Some(body)).await;
            assert_eq!((status, &answer["detail"]["code"]), (StatusCode::UNPROCESSABLE_ENTITY, &json!("account_order_invalid")));
        }
        assert_eq!(call(&state, Some(json!({"provider": "claude"}))).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    }
}
