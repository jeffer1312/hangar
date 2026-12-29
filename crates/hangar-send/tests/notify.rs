//! `--avisar`: o pedido ao dono leva as respostas sugeridas e mostra a dica do servidor quando faltam.

mod common;

use common::{FakeServer, Home, Route, as_session};
use serde_json::{Value, json};

#[test]
fn the_ready_made_replies_go_with_the_request_in_order() {
    let server = FakeServer::start(vec![Route::new("POST", "/api/sessions/", 200, r#"{"ok": true, "owner_view": "here"}"#)]);
    let done = as_session(&Home::new(server.port, ""),
        &["--avisar", "--kind", "needs_you", "--reply", "Não aplica", "--reply", "Pode aplicar", "Posso aplicar?"]);
    assert_eq!(done.code, 0, "{}", done.stderr);
    let requests = server.requests();
    assert_eq!(requests[0].path, "/api/sessions/eu/notify-owner");
    assert_eq!(serde_json::from_slice::<Value>(&requests[0].body).unwrap(),
        json!({"kind": "needs_you", "reason": "Posso aplicar?", "replies": ["Não aplica", "Pode aplicar"]}));
}

#[test]
fn a_reason_that_starts_with_dashes_is_still_a_reason() {
    let server = FakeServer::start(vec![Route::new("POST", "/api/sessions/", 200, r#"{"ok": true}"#)]);
    let done = as_session(&Home::new(server.port, ""), &["--avisar", "--kind", "needs_you", "--force no push, pode?"]);
    assert_eq!(done.code, 0, "{}", done.stderr);
    assert_eq!(serde_json::from_slice::<Value>(&server.requests()[0].body).unwrap(), json!({"kind": "needs_you", "reason": "--force no push, pode?"}));
}

#[test]
fn the_hint_of_the_server_reaches_the_session() {
    let server = FakeServer::start(vec![Route::new("POST", "/api/sessions/", 200, r#"{"ok": true, "hint": "faltam-respostas"}"#)]);
    let done = as_session(&Home::new(server.port, ""), &["--avisar", "--kind", "needs_you", "Posso aplicar?"]);
    assert_eq!(done.code, 0, "{}", done.stderr);
    assert!(done.stdout.lines().any(|line| line == "faltam-respostas"), "{}", done.stdout);
}

#[test]
fn a_result_can_reach_the_phone_with_the_session_still_hidden() {
    let server = FakeServer::start(vec![Route::new("POST", "/api/sessions/", 200, r#"{"ok": true, "kept_hidden": true}"#)]);
    let done = as_session(&Home::new(server.port, ""), &["--avisar", "--kind", "done", "--keep-hidden", "Vídeo pronto"]);
    assert_eq!(done.code, 0, "{}", done.stderr);
    assert_eq!(serde_json::from_slice::<Value>(&server.requests()[0].body).unwrap(), json!({"kind": "done", "reason": "Vídeo pronto", "keep_hidden": true}));
}

#[test]
fn replies_without_a_request_and_loose_arguments_send_nothing() {
    let server = FakeServer::start(vec![]);
    let home = Home::new(server.port, "");
    for args in [&["--avisar", "--reply", "Pode", "Posso?"][..], &["--avisar", "--kind", "done", "--reply", "Pode", "Pronto"],
        &["--avisar", "--kind", "needs_you", "--reply"], &["--avisar", "a", "b"],
        &["--avisar", "--kind", "needs_you", "--keep-hidden", "Posso?"], &["--avisar", "--keep-hidden", "Pronto"]] {
        let done = as_session(&home, args);
        assert_eq!(done.code, 2, "{args:?}");
    }
    assert!(server.requests().is_empty());
}
