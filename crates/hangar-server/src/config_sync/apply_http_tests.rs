use super::*;
use crate::{
    accounts::{AccountService, environment::AccountEnvironment},
    config::test_config,
};
/// A trava das aplicações é do processo: quem a segura numa prova passa por aqui.
pub(crate) static TESTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn state(home: &std::path::Path) -> Arc<AppState> {
    let mut state = AppState::new(test_config("fixture-internal", "fixture-owner"));
    state.accounts = AccountService::new(AccountEnvironment::for_home(home));
    state.hangar_dir = home.join(".hangar");
    state.origins_home = home.to_path_buf();
    Arc::new(state)
}

/// Com o relógio parado, o prazo só vence quando não resta nada a fazer: quem espera a vez já está na fila.
#[tokio::test(start_paused = true)]
async fn a_manual_copy_waits_for_the_automatic_one_to_finish() {
    let _test = TESTS.lock().await;
    let home = tempfile::tempdir().unwrap();
    let mut bundle = Bundle::default();
    bundle.items.insert("engines".into(), json!({"engines": {"example": {"model": "m"}}}));
    let request = Request::builder()
        .method("POST")
        .uri("/api/config-sync/apply?items=engines")
        .header("authorization", "Bearer fixture-owner")
        .body(Body::from(bundle.pack().unwrap()))
        .unwrap();
    let automatic = APPLYING.lock().await;
    let mut copy = std::pin::pin!(handle(State(state(home.path())), ConnectInfo("127.0.0.1:0".parse().unwrap()), request));
    assert!(tokio::time::timeout(PATIENCE / 2, &mut copy).await.is_err(), "a cópia não pode falhar por causa da automática");
    drop(automatic);
    assert_eq!(copy.await.status(), StatusCode::OK);
}

#[tokio::test(start_paused = true)]
async fn apply_reserves_while_reading_and_caps_streamed_bodies() {
    let _test = TESTS.lock().await;
    let home = tempfile::tempdir().unwrap();
    let state = state(home.path());
    let address = "127.0.0.1:0".parse().unwrap();
    let (polled, observed) = tokio::sync::oneshot::channel();
    let body = Body::from_stream(futures_util::stream::once(async move {
        let _ = polled.send(());
        std::future::pending::<Result<axum::body::Bytes, std::io::Error>>().await
    }));
    let request = |body| {
        Request::builder()
            .method("POST")
            .uri("/api/config-sync/apply?items=hangar_prefs")
            .header("authorization", "Bearer fixture-owner")
            .body(body)
            .unwrap()
    };
    let first = tokio::spawn(handle(
        State(state.clone()),
        ConnectInfo(address),
        request(body),
    ));
    observed.await.unwrap();
    let response = handle(
        State(state.clone()),
        ConnectInfo(address),
        request(Body::empty()),
    )
    .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    first.abort();
    let _ = first.await;
    let chunk = axum::body::Bytes::from(vec![0; 1024 * 1024]);
    let stream =
        futures_util::stream::iter((0..91).map(move |_| Ok::<_, std::io::Error>(chunk.clone())));
    let response = handle(
        State(state.clone()),
        ConnectInfo(address),
        request(Body::from_stream(stream)),
    )
    .await;
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let mut declared = request(Body::empty());
    declared.headers_mut().insert(
        "content-length",
        (super::super::bundle::MAX_BUNDLE + 1)
            .to_string()
            .parse()
            .unwrap(),
    );
    assert_eq!(
        handle(State(state), ConnectInfo(address), declared)
            .await
            .status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
    assert!(APPLYING.try_lock().is_ok());
}

#[cfg(unix)]
#[test]
fn application_resolves_all_portable_command_programs() {
    let home = tempfile::tempdir().unwrap();
    for name in ["claude", "codex"]
        .into_iter()
        .chain(super::super::paths::PROGRAMS)
    {
        let path = home.path().join(name);
        crate::write_test_executable(&path, b"#!/bin/sh\nexit 0\n");
    }
    let env = AccountEnvironment::from_map(
        [
            ("HOME".into(), home.path().display().to_string()),
            ("PATH".into(), home.path().display().to_string()),
        ]
        .into(),
    );
    let found = programs(&env);
    for name in ["claude", "codex"]
        .into_iter()
        .chain(super::super::paths::PROGRAMS)
    {
        assert_eq!(
            found.get(name),
            Some(&home.path().join(name).display().to_string())
        );
    }
}

#[tokio::test]
async fn uploaded_package_reaches_the_application_engine_and_local_destination() {
    let _test = TESTS.lock().await;
    let home = tempfile::tempdir().unwrap();
    let state = state(home.path());
    let context = http::context(&state);
    let mut bundle = Bundle::default();
    bundle.items.insert(
        "engines".into(),
        json!({"engines":{"example":{
            "command":"⟦HOME⟧/tools/engine"
        }}}),
    );
    let request = Request::builder()
        .method("POST")
        .uri("/api/config-sync/apply?items=engines")
        .header("authorization", "Bearer fixture-owner")
        .body(Body::from(bundle.pack().unwrap()))
        .unwrap();
    let response = handle(
        State(state),
        ConnectInfo("127.0.0.1:0".parse().unwrap()),
        request,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    let report: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(report["items"]["engines"]["status"], "applied");
    assert!(
        report["items"]["engines"]["changed"]
            .as_array()
            .unwrap()
            .contains(&json!("example"))
    );
    let written = super::super::export::read_json(&context.engines).unwrap();
    assert_eq!(
        written["example"]["command"],
        format!("{}/tools/engine", context.roots.home.replace('\\', "/"))
    );
}
