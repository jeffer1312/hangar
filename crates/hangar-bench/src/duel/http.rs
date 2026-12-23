//! As rotas do duelo (`/api/bench/duels`), chamadas pelo `http.rs` da bancada depois de conferir o dono.
use std::sync::Arc;

use axum::extract::Request;
use axum::http::{Method, StatusCode};
use axum::response::Response;
use hangar_core::http::{detail, json_response};
use serde_json::json;

use super::DuelRequest;
use super::asks::{self, OWN_MAX_CHARS};
use crate::http::{body, error};
use crate::service::Service;

/// `segments`: o caminho depois de `duels`.
pub(crate) async fn reply(service: &Arc<Service>, method: Method, segments: &[&str], request: Request) -> Response {
    match (method, segments) {
        (Method::GET, ["asks"]) => json_response(StatusCode::OK, json!({"asks": asks::ready(), "own_max_chars": OWN_MAX_CHARS})),
        (Method::POST, []) => {
            let body: DuelRequest = match body(request).await {
                Ok(body) => body,
                Err(response) => return response,
            };
            match service.start_duel(body).await {
                Ok(run_id) => json_response(StatusCode::ACCEPTED, json!({"run_id": run_id})),
                Err(failure) => error(&failure),
            }
        }
        (_, [] | ["asks"]) => detail(StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed", "método não aceito nesta rota", json!({})),
        _ => detail(StatusCode::NOT_FOUND, "not_found", "rota desconhecida", json!({})),
    }
}

#[cfg(test)]
mod tests {
    use axum::body::{Body, to_bytes};
    use serde_json::Value;

    use super::*;

    async fn ask(service: &Arc<Service>, method: Method, segments: &[&str], body: &str) -> (StatusCode, Value) {
        let request = Request::builder().body(Body::from(body.to_owned())).unwrap();
        let response = reply(service, method, segments, request).await;
        let status = response.status();
        (status, serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await.unwrap()).unwrap())
    }

    #[tokio::test]
    async fn the_routes_list_the_asks_and_refuse_what_does_not_start() {
        let dir = tempfile::tempdir().unwrap();
        let service = Service::new(dir.path().join("bench"));
        let (status, asks) = ask(&service, Method::GET, &["asks"], "").await;
        assert_eq!((status, &asks["own_max_chars"]), (StatusCode::OK, &json!(4000)));
        let ids: Vec<&str> = asks["asks"].as_array().unwrap().iter().map(|ask| ask["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["duel-pricing", "duel-sales", "duel-signup", "duel-festival", "duel-booking", "duel-delivery"]);
        let valid = r#"{"request_id": "r", "competitors": ["a", "b", "c", "d"], "asks": ["duel-sales"]}"#;
        let cases: [(Method, &[&str], &str, StatusCode); 5] = [
            (Method::POST, &[], valid, StatusCode::SERVICE_UNAVAILABLE),
            (Method::POST, &[], r#"{"request_id": "r"}"#, StatusCode::BAD_REQUEST),
            (Method::GET, &[], "", StatusCode::METHOD_NOT_ALLOWED),
            (Method::POST, &["asks"], "", StatusCode::METHOD_NOT_ALLOWED),
            (Method::GET, &["nada"], "", StatusCode::NOT_FOUND),
        ];
        for (method, segments, body, wanted) in cases {
            assert_eq!(ask(&service, method, segments, body).await.0, wanted, "{segments:?} {body}");
        }
    }
}
