//! `--descricao`: o texto vai à rota `PUT /description` da sessão dita ou desta, e a resposta diz o que ficou.

mod common;

use common::{FakeServer, Home, Outcome, Route, plain_host};
use serde_json::{Value, json};

/// Uma sessão sem terminal chamada `eu`, achada pelo sidecar.
fn as_session(home: &Home, args: &[&str]) -> Outcome {
    let dir = home.dir.path().join("headless");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("eu.json"), "{\n  \"name\": \"eu\",\n  \"key\": \"k1\"\n}\n").unwrap();
    let dir = dir.to_string_lossy().into_owned();
    home.run(args, &[("HANGAR_HEADLESS_DIR", dir.as_str()), ("CP_SESSION_KEY", "k1")], &plain_host())
}

#[test]
fn without_a_session_the_text_goes_to_this_one() {
    let server = FakeServer::start(vec![Route::new("PUT", "/api/sessions/", 200, r#"{"description": "Tela de login"}"#)]);
    let done = as_session(&Home::new(server.port, ""), &["--descricao", "Tela de login"]);
    assert_eq!((done.code, done.stdout.as_str()), (0, "descrição de eu: Tela de login\n"), "{}", done.stderr);
    let requests = server.requests();
    assert_eq!(requests[0].path, "/api/sessions/eu/description");
    assert_eq!(requests[0].header("authorization"), Some("Bearer tok"));
    assert_eq!(serde_json::from_slice::<Value>(&requests[0].body).unwrap(), json!({"text": "Tela de login"}));
}

#[test]
fn a_named_session_is_reached_from_outside_one_and_empty_text_clears() {
    let server = FakeServer::start(vec![Route::new("PUT", "/api/sessions/", 200, r#"{"description": null}"#)]);
    let done = Home::new(server.port, "").run(&["--descricao", "", "outra sessão"], &[], &plain_host());
    assert_eq!((done.code, done.stdout.as_str()), (0, "descrição apagada: outra sessão\n"), "{}", done.stderr);
    assert_eq!(server.requests()[0].path, "/api/sessions/outra%20sess%C3%A3o/description");
    assert_eq!(serde_json::from_slice::<Value>(&server.requests()[0].body).unwrap(), json!({"text": ""}));
}

#[test]
fn the_refusal_of_the_route_is_shown_and_exits_1() {
    let body = r#"{"detail": {"code": "description_too_long", "msg": "a descrição passa de 160 caracteres", "params": {}}}"#;
    let server = FakeServer::start(vec![Route::new("PUT", "/api/sessions/", 422, body)]);
    let done = as_session(&Home::new(server.port, ""), &["--descricao", &"a".repeat(200)]);
    assert_eq!(done.code, 1);
    assert!(done.stderr.starts_with("erro HTTP 422: ") && done.stderr.contains("description_too_long"), "{}", done.stderr);
}

#[test]
fn outside_a_session_without_a_name_and_a_remote_name_send_nothing() {
    let server = FakeServer::start(vec![]);
    let home = Home::new(server.port, "");
    let outside = home.run(&["--descricao", "x"], &[], &plain_host());
    assert_eq!(outside.code, 2);
    assert!(outside.stderr.starts_with("erro: fora de uma sessão, informe a sessão"), "{}", outside.stderr);
    let remote = home.run(&["--descricao", "x", "lab::s1"], &[], &plain_host());
    assert_eq!((remote.code, remote.stderr.as_str()), (2, "erro: --descricao só alcança sessão desta máquina\n"));
    for args in [&["--descricao"][..], &["--descricao", "a", "b", "c"]] {
        let done = home.run(args, &[], &plain_host());
        assert_eq!(done.code, 2);
        assert!(done.stderr.starts_with("uso: hangar-send --descricao "), "{}", done.stderr);
    }
    assert!(server.requests().is_empty());
}
