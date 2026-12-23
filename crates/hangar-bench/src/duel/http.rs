//! As rotas do duelo (`/api/bench/duels`) e do pedido livre (`/api/bench/requests`), chamadas pelo `http.rs` da bancada depois de conferir o dono.
use std::sync::Arc;

use axum::extract::Request;
use axum::http::{Method, StatusCode, header};
use axum::response::{IntoResponse as _, Response};
use hangar_core::http::{detail, json_response};
use hangar_pages::chrome;
use serde::Deserialize;
use serde_json::{Value, json};

use super::asks::{self, OWN_MAX_CHARS};
use super::ballot::{Choice, Favorite};
use super::request::FreeRequest;
use super::{DuelRequest, Refusal, ranking, shot};
use crate::http::{body, error, on_disk, query_param, read};
use crate::service::Service;

/// Corpo do `PUT votes/{match_id}`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VoteRequest {
    choice: Choice,
}

/// Corpo do `POST restart`: a revisão que a tela mostrava.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RestartRequest {
    revision: u64,
}

/// `segments`: o caminho depois de `duels`.
pub(crate) async fn reply(service: &Arc<Service>, method: Method, segments: &[&str], request: Request) -> Response {
    match (method, segments) {
        (Method::GET, ["asks"]) => json_response(StatusCode::OK, json!({"asks": asks::ready(), "own_max_chars": OWN_MAX_CHARS})),
        (Method::GET, ["ranking"]) => read(service, |service| Ok(ranking::ranking(&service.root))).await,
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
        (Method::GET, [run_id]) => {
            let run_id = (*run_id).to_owned();
            read(service, move |service| service.duel(&run_id)).await
        }
        (Method::PUT, [run_id, "votes", match_id]) => {
            let vote: VoteRequest = match body(request).await {
                Ok(body) => body,
                Err(response) => return response,
            };
            let (run_id, match_id) = ((*run_id).to_owned(), (*match_id).to_owned());
            read(service, move |service| service.duel_vote(&run_id, &match_id, vote.choice)).await
        }
        (Method::DELETE, [run_id, "votes", match_id]) => {
            let (run_id, match_id) = ((*run_id).to_owned(), (*match_id).to_owned());
            read(service, move |service| service.duel_undo(&run_id, &match_id)).await
        }
        (Method::POST, [run_id, "reveal"]) => {
            let run_id = (*run_id).to_owned();
            read(service, move |service| service.duel_reveal(&run_id)).await
        }
        (Method::POST, [run_id, "restart"]) => {
            let restart: RestartRequest = match body(request).await {
                Ok(body) => body,
                Err(response) => return response,
            };
            let run_id = (*run_id).to_owned();
            read(service, move |service| service.duel_restart(&run_id, restart.revision)).await
        }
        (Method::GET, [run_id, "pages", page_id]) => {
            let raw = query_param(request.uri().query(), "raw").as_deref() == Some("1");
            let (service, run_id, page_id) = (service.clone(), (*run_id).to_owned(), (*page_id).to_owned());
            match on_disk(move || service.duel_html(&run_id, &page_id, raw)).await {
                Ok(html) => page_reply(html),
                Err(failure) => error(&failure),
            }
        }
        (Method::GET, [run_id, "pages", page_id, "shot"]) => {
            let query = request.uri().query();
            let (width, top) = (query_param(query, "width"), query_param(query, "top"));
            match shot::png(service, run_id, page_id, width.as_deref(), top.as_deref(), chrome::find).await {
                Ok(png) => shot_reply(png),
                Err(failure) => error(&failure),
            }
        }
        (_, [] | [_] | [_, "votes" | "pages", _] | [_, "reveal" | "restart"] | [_, "pages", _, "shot"]) => {
            detail(StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed", "método não aceito nesta rota", json!({}))
        }
        _ => detail(StatusCode::NOT_FOUND, "not_found", "rota desconhecida", json!({})),
    }
}

/// `segments`: o caminho depois de `requests`. As páginas saem pelas rotas do duelo.
pub(crate) async fn requests(service: &Arc<Service>, method: Method, segments: &[&str], request: Request) -> Response {
    match (method, segments) {
        (Method::POST, []) => {
            let body: FreeRequest = match body(request).await {
                Ok(body) => body,
                Err(response) => return response,
            };
            match service.start_request(body).await {
                Ok(run_id) => json_response(StatusCode::ACCEPTED, json!({"run_id": run_id})),
                Err(failure) => error(&failure),
            }
        }
        (Method::GET, [run_id]) => {
            let run_id = (*run_id).to_owned();
            read(service, move |service| service.request(&run_id)).await
        }
        (Method::POST, [run_id, "pick"]) => {
            let favorite: Favorite = match body(request).await {
                Ok(body) => body,
                Err(response) => return response,
            };
            let run_id = (*run_id).to_owned();
            read(service, move |service| service.request_pick(&run_id, favorite)).await
        }
        (Method::POST, [run_id, "restart"]) => {
            let restart: RestartRequest = match body(request).await {
                Ok(body) => body,
                Err(response) => return response,
            };
            let run_id = (*run_id).to_owned();
            read(service, move |service| service.request_restart(&run_id, restart.revision)).await
        }
        (Method::GET, [run_id, "answers", answer, "chat"]) => {
            let (run_id, answer) = ((*run_id).to_owned(), (*answer).to_owned());
            read(service, move |service| service.request_chat(&run_id, &answer)).await
        }
        (_, [] | [_] | [_, "pick" | "restart"] | [_, "answers", _, "chat"]) => {
            detail(StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed", "método não aceito nesta rota", json!({}))
        }
        _ => detail(StatusCode::NOT_FOUND, "not_found", "rota desconhecida", json!({})),
    }
}

/// Como texto: o endereço aberto num navegador mostra o código, e só o app, que a isola, o roda.
fn page_reply(html: String) -> Response {
    let headers = [
        (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
        (header::CONTENT_SECURITY_POLICY, "sandbox"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CACHE_CONTROL, "private, no-store"),
    ];
    (headers, html).into_response()
}

/// O id da página vale para uma cédula só, e a página não muda depois da rodada.
fn shot_reply(png: Vec<u8>) -> Response {
    let headers = [(header::CONTENT_TYPE, "image/png"), (header::X_CONTENT_TYPE_OPTIONS, "nosniff"), (header::CACHE_CONTROL, "private, max-age=31536000, immutable")];
    (headers, png).into_response()
}

/// A recusa da votação; `duel` vai onde a tela precisa adotar o que o outro aparelho fez.
pub(crate) fn refused(refusal: Refusal, duel: &Value) -> Response {
    let conflict = |code: &str, message: &str, params: Value| detail(StatusCode::CONFLICT, code, message, params);
    match refusal {
        Refusal::Unknown => detail(StatusCode::NOT_FOUND, "bench_not_found", "duelo desconhecido nesta votação", json!({})),
        Refusal::NotReady => conflict("bench_duel_not_ready", "as páginas deste duelo ainda não ficaram prontas", json!({})),
        Refusal::VoteConflict => conflict("bench_duel_vote_conflict", "outro aparelho já votou neste duelo", json!({"duel": duel})),
        Refusal::Revealed => conflict("bench_duel_revealed", "os nomes já foram revelados; os votos não mudam mais", json!({})),
        Refusal::NotLastVote => conflict("bench_duel_not_last_vote", "só o último voto pode ser desfeito", json!({"duel": duel})),
        Refusal::VotesMissing(missing) => conflict("bench_duel_votes_missing", "ainda faltam votos para revelar", json!({"missing": missing})),
        Refusal::Stale => conflict("bench_duel_stale", "a votação mudou; releia antes de votar de novo", json!({})),
        Refusal::NotRevealed => conflict("bench_duel_not_revealed", "revele os nomes antes de votar de novo", json!({})),
    }
}

#[cfg(test)]
mod tests {
    use axum::body::{Body, to_bytes};

    use super::*;
    use crate::duel::store::fixture::{Disk, secret_agents};
    use crate::service::ServiceError;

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

    /// A votação inteira pelas rotas, com o código de cada recusa.
    #[tokio::test]
    async fn the_vote_routes_answer_with_the_duel_or_the_code_of_the_refusal() {
        let disk = Disk::new();
        disk.duel("r1", 1.0, "done", &["duel-sales"], &secret_agents(), &[("duel-sales__segredo-id-1", "page_error", Some("page_missing"))]);
        disk.duel("r2", 2.0, "running", &["duel-sales"], &secret_agents(), &[]);
        let service = disk.service();
        let refusal = |answer: (StatusCode, Value)| (answer.0.as_u16(), answer.1["detail"]["code"].as_str().unwrap_or_default().to_owned());
        let (status, duel) = ask(&service, Method::GET, &["r1"], "").await;
        assert_eq!((status, &duel["total"], &duel["again"]), (StatusCode::OK, &json!(3), &json!(false)));
        let ids: Vec<&str> = duel["matches"].as_array().unwrap().iter().map(|pair| pair["id"].as_str().unwrap()).collect();
        let (first, second) = (["r1", "votes", ids[0]], ["r1", "votes", ids[1]]);

        let (status, voted) = ask(&service, Method::PUT, &first, r#"{"choice": "tie"}"#).await;
        assert_eq!((status, &voted["matches"][0]["vote"], &voted["voted"]), (StatusCode::OK, &json!("tie"), &json!(1)));
        assert_eq!(ask(&service, Method::PUT, &first, r#"{"choice": "tie"}"#).await, (StatusCode::OK, voted.clone()));
        let conflict = ask(&service, Method::PUT, &first, r#"{"choice": "a"}"#).await;
        assert_eq!(conflict.1["detail"]["params"]["duel"], voted);
        assert_eq!(refusal(conflict), (409, "bench_duel_vote_conflict".into()));
        assert_eq!(ask(&service, Method::PUT, &second, r#"{"choice": "b"}"#).await.0, StatusCode::OK);
        let not_last = ask(&service, Method::DELETE, &first, "").await;
        assert_eq!(not_last.1["detail"]["params"]["duel"]["voted"], 2);
        assert_eq!(refusal(not_last), (409, "bench_duel_not_last_vote".into()));
        let missing = ask(&service, Method::POST, &["r1", "reveal"], "").await;
        assert_eq!(missing.1["detail"]["params"], json!({"missing": 1}));
        assert_eq!(refusal(missing), (409, "bench_duel_votes_missing".into()));
        for _ in 0..2 {
            assert_eq!(ask(&service, Method::DELETE, &second, "").await.1["voted"], 1, "desfazer de novo devolve o mesmo");
        }

        let cases: [(Method, &[&str], &str, u16, &str); 11] = [
            (Method::PUT, &["r1", "votes", "mt-nada"], r#"{"choice": "a"}"#, 404, "bench_not_found"),
            (Method::PUT, &["r1", "votes", ids[1]], r#"{"choice": "c"}"#, 400, "bench_invalid_request"),
            (Method::GET, &["r1", "pages", "pg-nada"], "", 404, "bench_not_found"),
            (Method::GET, &["r1", "pages", "pg-nada", "shot"], "", 400, "bench_invalid_request"),
            (Method::GET, &["r-nada"], "", 404, "bench_run_not_found"),
            (Method::GET, &["../r1"], "", 404, "bench_run_not_found"),
            (Method::PUT, &["r2", "votes", ids[1]], r#"{"choice": "a"}"#, 409, "bench_duel_not_ready"),
            (Method::POST, &["r2", "reveal"], "", 409, "bench_duel_not_ready"),
            (Method::POST, &["r1", "restart"], r#"{"revision": 0}"#, 409, "bench_duel_stale"),
            (Method::GET, &["r1", "reveal"], "", 405, "method_not_allowed"),
            (Method::GET, &["r1", "nada"], "", 404, "not_found"),
        ];
        for (method, segments, body, status, code) in cases {
            assert_eq!(refusal(ask(&service, method, segments, body).await), (status, code.to_owned()), "{segments:?} {body}");
        }

        for &id in &ids[1..] {
            assert_eq!(ask(&service, Method::PUT, &["r1", "votes", id], r#"{"choice": "a"}"#).await.0, StatusCode::OK);
        }
        let revision = ask(&service, Method::GET, &["r1"], "").await.1["revision"].clone();
        let restart = json!({"revision": revision}).to_string();
        assert_eq!(refusal(ask(&service, Method::POST, &["r1", "restart"], &restart).await), (409, "bench_duel_not_revealed".into()));
        let (status, revealed) = ask(&service, Method::POST, &["r1", "reveal"], "").await;
        assert_eq!((status, &revealed["stage"], revealed["results"].as_array().map(Vec::len)), (StatusCode::OK, &json!("revealed"), Some(4)));
        assert_eq!(refusal(ask(&service, Method::PUT, &first, r#"{"choice": "a"}"#).await), (409, "bench_duel_revealed".into()));
        assert_eq!(refusal(ask(&service, Method::DELETE, &first, "").await), (409, "bench_duel_revealed".into()));
        let (status, ranking) = ask(&service, Method::GET, &["ranking"], "").await;
        assert_eq!((status, &ranking["votes"]), (StatusCode::OK, &json!(3)));
        let restart = json!({"revision": revealed["revision"]}).to_string();
        let (status, again) = ask(&service, Method::POST, &["r1", "restart"], &restart).await;
        assert_eq!((status, &again["stage"], &again["voted"], &again["again"]), (StatusCode::OK, &json!("voting"), &json!(0), &json!(true)));
    }

    #[tokio::test]
    async fn the_request_routes_refuse_what_they_do_not_know() {
        let disk = Disk::new();
        disk.duel("r1", 1.0, "done", &["duel-sales"], &secret_agents(), &[]);
        let service = disk.service();
        let cases: [(Method, &[&str], &str, u16, &str); 8] = [
            (Method::POST, &[], r#"{"request_id": "r", "competitors": ["a", "b"], "text": "oi"}"#, 503, "bench_unavailable"),
            (Method::POST, &[], r#"{"request_id": "r"}"#, 400, "bench_invalid_request"),
            (Method::GET, &["r1"], "", 404, "bench_run_not_found"),
            (Method::POST, &["r1", "pick"], r#"{"choice": "tie"}"#, 404, "bench_run_not_found"),
            (Method::POST, &["r1", "pick"], r#"{"choice": "answer"}"#, 400, "bench_invalid_request"),
            (Method::POST, &["r1", "restart"], "{}", 400, "bench_invalid_request"),
            (Method::GET, &["r1", "pick"], "", 405, "method_not_allowed"),
            (Method::GET, &["r1", "answers", "pg", "nada"], "", 404, "not_found"),
        ];
        for (method, segments, text, status, code) in cases {
            let response = requests(&service, method, segments, Request::builder().body(Body::from(text.to_owned())).unwrap()).await;
            assert_eq!(response.status().as_u16(), status, "{segments:?} {text}");
            let body: Value = serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await.unwrap()).unwrap();
            assert_eq!(body["detail"]["code"], code, "{segments:?} {text}");
        }
    }

    /// O HTML do agente sai como texto isolado, e o print guardado sai como imagem.
    #[tokio::test]
    async fn a_page_is_served_isolated_and_its_shot_as_an_image() {
        let disk = Disk::new();
        disk.duel("r1", 1.0, "done", &["duel-sales"], &secret_agents(), &[]);
        let service = disk.service();
        let page = service.duel("r1").unwrap()["asks"][0]["pages"][0].as_str().unwrap().to_owned();
        let dir = service.duel_page_dir("r1", &page).unwrap();
        std::fs::write(dir.join("shot-390.png"), b"imagem").unwrap();
        std::fs::write(dir.join("shot-1280-top.png"), b"topo").unwrap();
        let get = async |segments: &[&str], uri: &str| {
            let response = reply(&service, Method::GET, segments, Request::builder().uri(uri).body(Body::empty()).unwrap()).await;
            let headers = [header::CONTENT_TYPE, header::CONTENT_SECURITY_POLICY, header::X_CONTENT_TYPE_OPTIONS, header::CACHE_CONTROL]
                .map(|name| response.headers().get(name).map(|value| value.to_str().unwrap().to_owned()).unwrap_or_default());
            assert_eq!(response.status(), StatusCode::OK, "{uri}");
            (headers, to_bytes(response.into_body(), usize::MAX).await.unwrap())
        };
        let page = page.as_str();
        let (headers, html) = get(&["r1", "pages", page], "/").await;
        assert_eq!(headers, ["text/plain; charset=utf-8", "sandbox", "nosniff", "private, no-store"]);
        let html = String::from_utf8(html.to_vec()).unwrap();
        assert!(html.starts_with("<!doctype html>") && html.contains("Content-Security-Policy") && html.contains("<p>duel-sales "), "{html}");
        let (headers, png) = get(&["r1", "pages", page, "shot"], "/?width=390").await;
        assert_eq!(headers, ["image/png", "", "nosniff", "private, max-age=31536000, immutable"]);
        assert_eq!(&png[..], b"imagem");
        let (_, top) = get(&["r1", "pages", page, "shot"], "/?width=1280&top=1").await;
        assert_eq!(&top[..], b"topo");
    }

    #[tokio::test]
    async fn without_a_browser_is_not_the_same_as_a_shot_that_failed() {
        for (failure, status, code) in [(ServiceError::NoImage, 404, "bench_duel_no_image"), (ServiceError::ImageFailed("fila".into()), 503, "bench_duel_image_failed")] {
            let response = error(&failure);
            assert_eq!(response.status().as_u16(), status);
            let body: Value = serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await.unwrap()).unwrap();
            assert_eq!(body["detail"]["code"], code);
        }
    }
}
