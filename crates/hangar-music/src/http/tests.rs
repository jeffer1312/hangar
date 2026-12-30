use std::net::SocketAddr;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, Method};
use axum::response::Response;
use hangar_core::auth::{Auth, TrustedHosts};
use hangar_core::diag::DiagClient;
use hangar_core::edge::Edge;
use hangar_core::guest::{Caller, GuestGrant};
use serde_json::Value;

use super::{handle, owner_reply, owns_path, Ctx};
use crate::model::{Art, MusicError, Playback};
use crate::service::fixtures::{player, rig};
use crate::system::art::PNG;

const OWNER: &str = "dono-musica";

fn edge() -> Edge {
    // Diário desligado: a prova não escreve no da máquina.
    Edge { trusted: TrustedHosts::parse("127.0.0.1"), auth: Auth::new(OWNER), diag: DiagClient::new().with_diary(None) }
}

async fn body(response: Response) -> (u16, Value) {
    let status = response.status().as_u16();
    let raw = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

async fn call(service: &Arc<crate::service::MusicService>, method: Method, route: &str, query: &str, payload: &str) -> (u16, Value) {
    body(handle(service, &method, &format!("/api/music{route}"), query, payload.as_bytes()).await).await
}

fn code(body: &Value) -> &str {
    body["detail"]["code"].as_str().unwrap_or_default()
}

#[tokio::test]
async fn http_guest_is_refused_even_with_the_owner_token() {
    let rig = rig(vec![player("a", Playback::Playing)]).await;
    let ctx = Ctx { edge: edge(), service: rig.service.clone() };
    let guest = Caller::Guest(Arc::new(GuestGrant {
        token: "convidado".into(),
        token_hash: String::new(),
        sessions: Default::default(),
        pair_roots: vec![],
        invite: true,
    }));
    let request = |owner: bool, guest: Option<Caller>| {
        let mut builder = axum::http::Request::builder().method(Method::POST).uri("/api/music/command");
        if owner {
            builder = builder.header(header::AUTHORIZATION, format!("Bearer {OWNER}"));
        }
        let mut request = builder.body(Body::from(r#"{"action":"pause"}"#)).unwrap();
        if let Some(guest) = guest {
            request.extensions_mut().insert(guest);
        }
        request
    };
    let peer = Some(SocketAddr::from(([127, 0, 0, 1], 40_000)));
    let (status, refused) = body(owner_reply(&ctx, peer, request(true, Some(guest))).await).await;
    assert_eq!((status, code(&refused)), (403, "music_owner_only"));
    let (status, _) = body(owner_reply(&ctx, peer, request(false, None)).await).await;
    assert_eq!(status, 401, "sem o token do dono");
    assert_eq!((rig.system.lists(), rig.system.sent().len()), (0, 0), "nada chegou ao sistema");

    let (status, state) = body(owner_reply(&ctx, peer, request(true, None)).await).await;
    assert_eq!((status, state["players"][0]["playback"].as_str()), (200, Some("paused")), "o dono comanda");
}

#[test]
fn http_owns_only_the_music_routes() {
    for path in ["/api/music/state", "/api/music/command", "/api/music/active", "/api/music/art"] {
        assert!(owns_path(path), "{path}");
        assert!(owns_path(&format!("{path}/")), "{path}/");
    }
    assert!(!owns_path("/api/music"));
    assert!(!owns_path("/api/music/state/outra"));
    assert!(!owns_path("/api/desktop/palette"));
}

#[tokio::test]
async fn http_wrong_method_and_trailing_slash_follow_the_common_routing() {
    let rig = rig(vec![player("a", Playback::Playing)]).await;
    let ctx = Ctx { edge: edge(), service: rig.service.clone() };
    let peer = Some(SocketAddr::from(([127, 0, 0, 1], 40_000)));
    let request = |method: Method, uri: &str| {
        axum::http::Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {OWNER}"))
            .body(Body::empty())
            .unwrap()
    };
    let refused = owner_reply(&ctx, peer, request(Method::DELETE, "/api/music/state")).await;
    assert_eq!(refused.status().as_u16(), 405);
    assert_eq!(refused.headers()[header::ALLOW], "GET");
    let (_, error) = body(refused).await;
    assert_eq!(error["detail"], "Method Not Allowed");

    let moved = owner_reply(&ctx, peer, request(Method::GET, "/api/music/state/?x=1")).await;
    assert_eq!(moved.status().as_u16(), 307);
    assert!(moved.headers()[header::LOCATION].to_str().unwrap().ends_with("/api/music/state?x=1"));
    assert_eq!((rig.system.lists(), rig.system.sent().len()), (0, 0), "nada chegou ao sistema");
}

#[tokio::test]
async fn http_seek_without_position_is_422() {
    let rig = rig(vec![player("a", Playback::Playing)]).await;
    let (status, error) = call(&rig.service, Method::POST, "/command", "", r#"{"action":"seek"}"#).await;
    assert_eq!((status, code(&error)), (422, "music_invalid_command"));
    let (status, _) = call(&rig.service, Method::POST, "/command", "", r#"{"player":"a","action":"seek","position_ms":30000}"#).await;
    assert_eq!(status, 200);
    assert_eq!(rig.system.sent().len(), 1, "só o seek completo chegou ao player");
}

#[tokio::test]
async fn http_volume_over_100_is_422() {
    let rig = rig(vec![player("a", Playback::Playing)]).await;
    for payload in [r#"{"action":"volume","percent":101}"#, r#"{"action":"volume","percent":300}"#, r#"{"action":"volume"}"#] {
        let (status, error) = call(&rig.service, Method::POST, "/command", "", payload).await;
        assert_eq!((status, code(&error)), (422, "music_invalid_command"), "{payload}");
    }
    assert!(rig.system.sent().is_empty());
}

#[tokio::test]
async fn http_art_of_a_player_that_is_not_in_the_last_reading_is_404() {
    let rig = rig(vec![player("a", Playback::Playing)]).await;
    rig.system.set_art(Ok(Some(Art { mime: "image/png", bytes: PNG.into() })));
    call(&rig.service, Method::GET, "/state", "", "").await;
    let (status, _) = call(&rig.service, Method::GET, "/art", "player=sumiu&v=1", "").await;
    assert_eq!(status, 404);
    assert_eq!(rig.system.arts.load(std::sync::atomic::Ordering::SeqCst), 0, "o leitor não foi chamado");
}

#[tokio::test]
async fn http_art_is_served_with_the_mime_the_reader_gave_and_cached_by_art_key() {
    let rig = rig(vec![player("a", Playback::Playing)]).await;
    rig.system.set_art(Ok(Some(Art { mime: "image/png", bytes: PNG.into() })));
    call(&rig.service, Method::GET, "/state", "", "").await;
    for (query, cache) in [("player=a&v=capa-a", "private, max-age=86400"), ("player=a", "private, no-store")] {
        let response = handle(&rig.service, &Method::GET, "/api/music/art", query, b"").await;
        assert_eq!(response.status().as_u16(), 200);
        let headers = response.headers().clone();
        assert_eq!(headers[header::CONTENT_TYPE], "image/png");
        assert_eq!(headers[header::CACHE_CONTROL], cache);
        let raw = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&raw[..], PNG);
    }
    assert_eq!(rig.system.arts.load(std::sync::atomic::Ordering::SeqCst), 1, "a mesma capa foi lida duas vezes");
    let (status, _) = call(&rig.service, Method::GET, "/art", "player=a&v=capa-velha", "").await;
    assert_eq!(status, 404, "a capa de outra versão saiu pela chave pedida");

    rig.system.update("a", |p| p.art_key = Some("capa-nova".into()));
    call(&rig.service, Method::GET, "/state", "", "").await;
    let (status, _) = call(&rig.service, Method::GET, "/art", "player=a", "").await;
    assert_eq!(status, 200);
    assert_eq!(rig.system.arts.load(std::sync::atomic::Ordering::SeqCst), 2, "outra capa veio do cache");
}

#[tokio::test]
async fn http_art_maps_the_reader_answer_to_404_or_503() {
    let rig = rig(vec![player("a", Playback::Playing)]).await;
    call(&rig.service, Method::GET, "/state", "", "").await;
    let cases = [
        (Ok(None), 404),
        (Err(MusicError::no_player("fechou")), 404),
        (Err(MusicError::unavailable("barramento fora")), 503),
    ];
    for (answer, expected) in cases {
        rig.system.set_art(answer.clone());
        let (status, _) = call(&rig.service, Method::GET, "/art", "player=a", "").await;
        assert_eq!(status, expected, "{answer:?}");
    }
}

#[tokio::test]
async fn http_active_round_trip() {
    let rig = rig(vec![player("a", Playback::Playing), player("b", Playback::Paused)]).await;
    let (status, state) = call(&rig.service, Method::PUT, "/active", "", r#"{"player":"b"}"#).await;
    assert_eq!((status, state["active"].as_str()), (200, Some("b")));
    let (status, error) = call(&rig.service, Method::PUT, "/active", "", r#"{"player":"sumiu"}"#).await;
    assert_eq!((status, code(&error)), (409, "music_no_player"));
}
