//! As rotas do navegador do login Claude: os destinos desta máquina e das outras, a janela transmitida e o link.
use super::login_browser::{OpenRequest, Target, merge_targets};
use super::login_view::DeskInput;
use std::sync::Arc;

const LOGIN_TARGETS_PREFIX: &str = "/api/conta-estado/";
const LOGIN_TARGETS_SUFFIX: &str = "/login/targets";
const PEER_WAIT: std::time::Duration = std::time::Duration::from_secs(4);

fn account_of_targets_path(path: &str) -> Option<&str> {
    path.strip_prefix(LOGIN_TARGETS_PREFIX)?
        .strip_suffix(LOGIN_TARGETS_SUFFIX)
        .filter(|label| !label.is_empty() && !label.contains('/'))
}

/// `/api/conta-estado/<conta>/login/view[/input|/activate]`: o cliente só fala com a máquina da conta.
fn account_view_path(path: &str) -> Option<(&str, &str)> {
    let (label, action) = path.strip_prefix(LOGIN_TARGETS_PREFIX)?.split_once("/login/view")?;
    (!label.is_empty() && !label.contains('/') && matches!(action, "" | "/input" | "/activate")).then_some((label, action))
}

pub(crate) fn matches(method: &axum::http::Method, path: &str) -> bool {
    use axum::http::Method;
    match path {
        "/api/login-browser/targets" | "/api/login-browser/result" | "/api/login-browser/view" => *method == Method::GET,
        "/api/login-browser/open" | "/api/login-browser/input" | "/api/login-browser/close" | "/api/login-browser/activate" => {
            *method == Method::POST
        }
        _ => {
            if let Some((_, action)) = account_view_path(path) {
                return if action.is_empty() { *method == Method::GET } else { *method == Method::POST };
            }
            *method == Method::GET && account_of_targets_path(path).is_some()
        }
    }
}

fn operation_of(uri: &axum::http::Uri) -> String {
    form_urlencoded::parse(uri.query().unwrap_or("").as_bytes())
        .find(|(key, _)| key == "operation")
        .map(|(_, value)| value.into_owned())
        .unwrap_or_default()
}

async fn account_view(state: Arc<crate::routes::AppState>, request: axum::extract::Request, label: &str, action: &str) -> axum::response::Response {
    use super::http::Json;
    use axum::{http::StatusCode, response::IntoResponse};
    use serde_json::json;
    let Ok(label) = percent_encoding::percent_decode_str(label).decode_utf8() else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Some((machine, operation, channel)) = state.accounts.login_view_route(&label).await else {
        return Json(json!({"available": false})).into_response();
    };
    match action {
        "" => match channel.view(&machine, &operation).await {
            Ok(frame) => Json(frame).into_response(),
            Err(()) => Json(json!({"available": true, "error": "erro_login_machine_unreachable"})).into_response(),
        },
        "/input" => {
            let Ok(bytes) = axum::body::to_bytes(request.into_body(), 16384).await else {
                return StatusCode::PAYLOAD_TOO_LARGE.into_response();
            };
            let Ok(input) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
                return StatusCode::UNPROCESSABLE_ENTITY.into_response();
            };
            match channel.input(&machine, &operation, input).await {
                Ok(()) => Json(json!({"ok": true})).into_response(),
                Err(code) => (StatusCode::CONFLICT, Json(json!({"code": code}))).into_response(),
            }
        }
        _ => match channel.activate(&machine, &operation).await {
            Ok(ok) => Json(json!({"ok": ok})).into_response(),
            Err(()) => (StatusCode::BAD_GATEWAY, Json(json!({"code": "erro_login_machine_unreachable"}))).into_response(),
        },
    }
}

async fn peer_targets(state: &crate::routes::AppState) -> Vec<(String, Option<Vec<Target>>)> {
    let mut ids = state.peers.enabled_ids();
    ids.retain(|id| *id != state.server_id);
    ids.sort();
    let mut asking = tokio::task::JoinSet::new();
    for (index, id) in ids.iter().cloned().enumerate() {
        let peers = state.peers.clone();
        asking.spawn(async move {
            let call = peers.call(&id, reqwest::Method::GET, "/api/login-browser/targets", None);
            let reply = tokio::time::timeout(PEER_WAIT, call).await;
            let offered = match reply {
                Ok(Ok(Some(value))) => serde_json::from_value(value["targets"].clone()).ok(),
                _ => None,
            };
            (index, id, offered)
        });
    }
    let mut answers: Vec<(usize, String, Option<Vec<Target>>)> = asking.join_all().await;
    answers.sort_by_key(|(index, ..)| *index);
    answers.into_iter().map(|(_, id, offered)| (id, offered)).collect()
}

pub(crate) async fn public(state: Arc<crate::routes::AppState>, request: axum::extract::Request) -> axum::response::Response {
    use super::http::Json;
    use axum::{http::StatusCode, response::IntoResponse};
    use serde_json::json;
    let path = request.uri().path().to_owned();
    match path.as_str() {
        "/api/login-browser/targets" => {
            let targets = state.login_browser.targets(&state.server_id).await;
            Json(json!({"machine": state.server_id, "targets": targets})).into_response()
        }
        "/api/login-browser/result" => {
            Json(json!({"query": state.login_browser.result(&operation_of(request.uri()))})).into_response()
        }
        "/api/login-browser/view" => Json(state.login_browser.view(&operation_of(request.uri())).await).into_response(),
        "/api/login-browser/input" => {
            let operation = operation_of(request.uri());
            let Ok(bytes) = axum::body::to_bytes(request.into_body(), 16384).await else {
                return StatusCode::PAYLOAD_TOO_LARGE.into_response();
            };
            let Ok(input) = serde_json::from_slice::<DeskInput>(&bytes) else {
                return StatusCode::UNPROCESSABLE_ENTITY.into_response();
            };
            match state.login_browser.input(&operation, input).await {
                Ok(()) => Json(json!({"ok": true})).into_response(),
                Err(error) => super::http::error(error),
            }
        }
        "/api/login-browser/close" => {
            state.login_browser.close_view(&operation_of(request.uri())).await;
            Json(json!({"ok": true})).into_response()
        }
        "/api/login-browser/activate" => {
            Json(json!({"ok": state.login_browser.activate(&operation_of(request.uri())).await})).into_response()
        }
        "/api/login-browser/open" => {
            let Ok(bytes) = axum::body::to_bytes(request.into_body(), 16384).await else {
                return StatusCode::PAYLOAD_TOO_LARGE.into_response();
            };
            let Ok(open) = serde_json::from_slice::<OpenRequest>(&bytes) else {
                return StatusCode::UNPROCESSABLE_ENTITY.into_response();
            };
            match state.login_browser.open(open).await {
                Ok(()) => Json(json!({"ok": true})).into_response(),
                Err(error) => super::http::error(error),
            }
        }
        _ => {
            if let Some((label, action)) = account_view_path(&path) {
                return account_view(state, request, label, action).await;
            }
            let Some(label) = account_of_targets_path(&path) else {
                return StatusCode::NOT_FOUND.into_response();
            };
            let Ok(label) = percent_encoding::percent_decode_str(label).decode_utf8() else {
                return StatusCode::BAD_REQUEST.into_response();
            };
            let local = state.login_browser.targets(&state.server_id).await;
            let last = state.accounts.last_login_target(&label);
            let peers = peer_targets(&state).await;
            // Quem não respondeu continua na lista: a pessoa precisa ver a máquina e saber por que não dá.
            let machines: Vec<_> = std::iter::once(json!({"id": state.server_id, "answered": true}))
                .chain(peers.iter().map(|(id, offered)| json!({"id": id, "answered": offered.is_some()})))
                .collect();
            let (targets, last) = merge_targets(local, peers, last);
            Json(json!({"targets": targets, "last": last, "machines": machines})).into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_routes_are_recognized_only_with_the_right_method() {
        use axum::http::Method;
        assert!(matches(&Method::GET, "/api/conta-estado/work/login/view"));
        assert!(!matches(&Method::POST, "/api/conta-estado/work/login/view"));
        assert!(matches(&Method::POST, "/api/conta-estado/work/login/view/input"));
        assert!(matches(&Method::POST, "/api/conta-estado/work/login/view/activate"));
        assert!(!matches(&Method::POST, "/api/conta-estado/work/login/view/other"));
        assert!(matches(&Method::GET, "/api/login-browser/view"));
        assert!(matches(&Method::POST, "/api/login-browser/input"));
    }

    #[test]
    fn only_the_contract_routes_match() {
        use axum::http::Method;
        for (method, path) in [
            (Method::GET, "/api/login-browser/targets"),
            (Method::GET, "/api/login-browser/result"),
            (Method::POST, "/api/login-browser/open"),
            (Method::GET, "/api/conta-estado/conta1/login/targets"),
        ] {
            assert!(matches(&method, path), "{method} {path}");
        }
        for (method, path) in [
            (Method::POST, "/api/login-browser/targets"),
            (Method::GET, "/api/login-browser/open"),
            (Method::GET, "/api/login-browser/other"),
            (Method::POST, "/api/conta-estado/conta1/login/targets"),
            (Method::GET, "/api/conta-estado//login/targets"),
            (Method::GET, "/api/conta-estado/a/b/login/targets"),
            (Method::GET, "/api/conta-estado/conta1/login/passo"),
        ] {
            assert!(!matches(&method, path), "{method} {path}");
        }
    }
}
