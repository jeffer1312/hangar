//! `GET`/`PUT /api/limit-switch/config`: configuração da troca automática por limite.
//! Somente do dono (`gate` + `not_owner`), nunca montada na porta 8766 do convidado.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::body::to_bytes;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{Method, StatusCode};
use axum::response::Response;
use hangar_limit_switch::{LimitSwitchConfig, LimitSwitchError, Store};
use serde_json::json;

use crate::routes::{AppState, gate};
use crate::session_write::{detail_body, json_response, not_owner};

const BODY_LIMIT: usize = 64 * 1024;

/// Handler de `GET`/`PUT /api/limit-switch/config`.
pub async fn config(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
) -> Response {
    let owner = match gate(&state, peer, &request).await {
        Ok((_, owner)) => owner,
        Err(error) => return crate::auth::unavailable(error),
    };
    if !owner {
        return not_owner(&state, peer, request).await;
    }

    let home = state.accounts.env.home.clone();
    if request.method() != Method::PUT {
        return match tokio::task::spawn_blocking(move || Store::for_home(&home).load()).await {
            Ok(Ok(config)) => json_response(StatusCode::OK, json!(config)),
            Ok(Err(LimitSwitchError::Io(error))) => {
                tracing::warn!(
                    code = "limit_switch_config_unreadable",
                    kind = ?error.kind(),
                    "configuração da troca automática inacessível"
                );
                state.diag.report(
                    "session.limit_switch",
                    "limit-switch",
                    "limit_switch_config_unreadable",
                    "não foi possível ler a configuração da troca automática",
                );
                failure(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "limit_switch_config_unavailable",
                    "não foi possível ler a configuração da troca automática",
                    json!({}),
                )
            }
            Ok(Err(error)) => {
                tracing::warn!(
                    code = "limit_switch_config_unreadable",
                    error = &error as &dyn std::error::Error,
                    "configuração da troca automática corrompida ou inválida; usando padrão"
                );
                state.diag.report(
                    "session.limit_switch",
                    "limit-switch",
                    "limit_switch_config_unreadable",
                    "configuração da troca automática corrompida; voltou ao padrão",
                );
                json_response(StatusCode::OK, json!(LimitSwitchConfig::default()))
            }
            Err(_) => failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "limit_switch_config_unavailable",
                "não foi possível ler a configuração da troca automática",
                json!({}),
            ),
        };
    }

    let parsed = to_bytes(request.into_body(), BODY_LIMIT)
        .await
        .ok()
        .and_then(|raw| serde_json::from_slice::<LimitSwitchConfig>(&raw).ok());
    let Some(config) = parsed else {
        return failure(
            StatusCode::UNPROCESSABLE_ENTITY,
            "erro_corpo_invalido",
            "configuração da troca automática inválida",
            json!({}),
        );
    };

    if let Err(error) = hangar_limit_switch::validate(&config) {
        return failure(
            StatusCode::UNPROCESSABLE_ENTITY,
            "limit_switch_config_invalid",
            &error.to_string(),
            json!({}),
        );
    }

    let saved_config = config.clone();
    match tokio::task::spawn_blocking(move || Store::for_home(&home).save(&saved_config)).await {
        Ok(Ok(())) => json_response(StatusCode::OK, json!(config)),
        Ok(Err(
            error @ (LimitSwitchError::DuplicateHarness(_)
            | LimitSwitchError::MissingHarness(_)
            | LimitSwitchError::EmptyDisabledAccount),
        )) => failure(
            StatusCode::UNPROCESSABLE_ENTITY,
            "limit_switch_config_invalid",
            &error.to_string(),
            json!({}),
        ),
        _ => failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "limit_switch_config_unavailable",
            "não foi possível salvar a configuração da troca automática",
            json!({}),
        ),
    }
}

fn failure(
    status: StatusCode,
    code: &str,
    message: &str,
    params: serde_json::Value,
) -> Response {
    json_response(status, detail_body(code, message, params))
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use std::sync::Arc;

    use axum::body::{Body, to_bytes};
    use axum::extract::{ConnectInfo, Request, State};
    use axum::http::{Method, StatusCode};
    use hangar_limit_switch::{DEFAULT_ORDER, Harness, LimitSwitchConfig};
    use serde_json::{Value, json};

    use super::*;
    use crate::accounts::AccountService;
    use crate::accounts::environment::AccountEnvironment;
    use crate::auth::TrustedHosts;
    use crate::config::Config;
    use crate::share::caller::{Caller, GuestGrant};

    fn test_state(home: &std::path::Path) -> Arc<AppState> {
        let mut state = AppState::new(Config {
            listen: "127.0.0.1:0".parse().expect("listen"),
            internal_secret: "secret".into(),
            auth_token: "owner-token".into(),
            log_path: None,
            trusted: TrustedHosts::parse("127.0.0.1"),
        });
        state.accounts = AccountService::new(AccountEnvironment::from_map(
            [
                ("HOME".into(), home.to_string_lossy().into_owned()),
                ("USERPROFILE".into(), home.to_string_lossy().into_owned()),
            ]
            .into(),
        ));
        Arc::new(state)
    }

    fn peer() -> SocketAddr {
        SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 43210)
    }

    fn owner_request(method: Method, body: Option<Value>) -> Request {
        let builder = Request::builder()
            .method(method)
            .uri("/api/limit-switch/config")
            .header("authorization", "Bearer owner-token")
            .header("content-type", "application/json");
        match body {
            Some(v) => builder
                .body(Body::from(v.to_string()))
                .expect("request com corpo"),
            None => builder.body(Body::empty()).expect("request vazio"),
        }
    }

    async fn read_json(response: Response) -> (StatusCode, Value) {
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("ler corpo");
        let body: Value = serde_json::from_slice(&bytes).expect("corpo JSON");
        (status, body)
    }

    #[tokio::test]
    async fn get_returns_default_when_file_is_absent_and_round_trips_put() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let state = test_state(tmp.path());

        let (status, body) = read_json(
            config(
                State(state.clone()),
                ConnectInfo(peer()),
                owner_request(Method::GET, None),
            )
            .await,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let parsed: LimitSwitchConfig = serde_json::from_value(body).expect("config default");
        assert_eq!(parsed, LimitSwitchConfig::default());
        assert_eq!(parsed.harness_order, DEFAULT_ORDER);

        let updated = LimitSwitchConfig {
            enabled: false,
            allow_cross_harness: false,
            harness_order: vec![
                Harness::Codex,
                Harness::Antigravity,
                Harness::Kimi,
                Harness::Claude,
            ],
            disabled_accounts: vec!["claude:/conta-a".into()],
        };
        let (put_status, put_body) = read_json(
            config(
                State(state.clone()),
                ConnectInfo(peer()),
                owner_request(Method::PUT, Some(json!(updated))),
            )
            .await,
        )
        .await;
        assert_eq!(put_status, StatusCode::OK);
        assert_eq!(
            serde_json::from_value::<LimitSwitchConfig>(put_body).expect("put config"),
            updated
        );

        let (get_status, get_body) = read_json(
            config(
                State(state),
                ConnectInfo(peer()),
                owner_request(Method::GET, None),
            )
            .await,
        )
        .await;
        assert_eq!(get_status, StatusCode::OK);
        assert_eq!(
            serde_json::from_value::<LimitSwitchConfig>(get_body).expect("get config"),
            updated
        );
    }

    #[tokio::test]
    async fn put_rejects_invalid_payload_with_422() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let state = test_state(tmp.path());

        // JSON semanticamente inválido (harness faltando).
        let (status, body) = read_json(
            config(
                State(state.clone()),
                ConnectInfo(peer()),
                owner_request(
                    Method::PUT,
                    Some(json!({
                        "enabled": true,
                        "allow_cross_harness": true,
                        "harness_order": ["claude", "codex"],
                        "disabled_accounts": []
                    })),
                ),
            )
            .await,
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["detail"]["code"], "limit_switch_config_invalid");

        // JSON malformado.
        let malformed = Request::builder()
            .method(Method::PUT)
            .uri("/api/limit-switch/config")
            .header("authorization", "Bearer owner-token")
            .body(Body::from("{quebrado"))
            .expect("req");
        let (bad_status, bad_body) =
            read_json(config(State(state), ConnectInfo(peer()), malformed).await).await;
        assert_eq!(bad_status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(bad_body["detail"]["code"], "erro_corpo_invalido");
    }

    #[tokio::test]
    async fn get_falls_back_to_default_when_disk_json_is_corrupt() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join(".hangar").join("limit-switch.json");
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(&path, b"{invalido").expect("write");
        let state = test_state(tmp.path());

        let (status, body) = read_json(
            config(
                State(state),
                ConnectInfo(peer()),
                owner_request(Method::GET, None),
            )
            .await,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            serde_json::from_value::<LimitSwitchConfig>(body).expect("fallback default"),
            LimitSwitchConfig::default()
        );
    }

    #[tokio::test]
    async fn guest_gets_403_and_unauthenticated_gets_401() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let state = test_state(tmp.path());

        let mut guest_req = Request::builder()
            .method(Method::GET)
            .uri("/api/limit-switch/config")
            .body(Body::empty())
            .expect("req");
        guest_req.extensions_mut().insert(Caller::Guest(Arc::new(GuestGrant {
            token: "guest-tok".into(),
            token_hash: "0".repeat(64),
            sessions: std::collections::HashMap::new(),
            pair_roots: vec![],
            invite: false,
        })));
        let (guest_status, guest_body) =
            read_json(config(State(state.clone()), ConnectInfo(peer()), guest_req).await).await;
        assert_eq!(guest_status, StatusCode::FORBIDDEN);
        assert_eq!(guest_body["detail"]["code"], "erro_fora_do_convidado");

        let anon_req = Request::builder()
            .method(Method::GET)
            .uri("/api/limit-switch/config")
            .body(Body::empty())
            .expect("req");
        let (anon_status, _) =
            read_json(config(State(state), ConnectInfo(peer()), anon_req).await).await;
        assert_eq!(anon_status, StatusCode::UNAUTHORIZED);
    }
}
