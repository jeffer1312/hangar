//! `--continuar-em`: pede pela rota `POST /move` que esta sessão continue noutra máquina do dono.

mod common;

use common::{FakeServer, Home, Outcome, Route, plain_host};
use serde_json::{Value, json};

/// Uma sessão sem terminal chamada `eu`, achada pelo sidecar.
fn as_session(home: &Home, args: &[&str]) -> Outcome {
    let dir = home.dir.path().join("headless");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("eu.json"), "{\n  \"name\": \"eu\",\n  \"key\": \"k1\"\n}\n").unwrap();
    let dir = dir.to_string_lossy().into_owned();
    home.run(args, &[("HANGAR_HEADLESS_DIR", dir.as_str()), ("CP_SESSION_KEY", "k1"), ("TMUX_PANE", "%3"), ("CP_SESSION_NAME", "eu")], &plain_host())
}

#[test]
fn this_session_asks_the_move_route_and_hears_it_runs_after_the_turn() {
    let server = FakeServer::start(vec![Route::new("POST", "/api/sessions/", 202, r#"{"id": "m1"}"#)]);
    let done = as_session(&Home::new(server.port, ""), &["--continuar-em", "lab"]);
    assert_eq!(done.code, 0, "{}", done.stderr);
    assert_eq!(done.stdout, "mudança m1 pedida: quando o turno atual terminar, a sessão eu continua em lab (lab::eu)\n");
    let requests = server.requests();
    assert_eq!((requests[0].method.as_str(), requests[0].path.as_str()), ("POST", "/api/sessions/eu/move"));
    assert_eq!(requests[0].header("authorization"), Some("Bearer tok"));
    assert_eq!(serde_json::from_slice::<Value>(&requests[0].body).unwrap(), json!({"machine": "lab"}));
    // A rota confere se a sessão é compartilhada para quem pede pelo agente: a identidade dela vai junto.
    assert_eq!((requests[0].header("x-hangar-key"), requests[0].header("x-hangar-pane"), requests[0].header("x-hangar-session")),
        (Some("k1"), Some("%3"), Some("eu")));
    assert!(requests[0].header("user-agent").is_some_and(|agent| agent.starts_with("hangar-send")), "{:?}", requests[0].header("user-agent"));
}

#[test]
fn the_refusal_of_the_route_is_shown_and_exits_1() {
    let body = r#"{"detail": {"code": "machine_move_orq", "msg": "sessão de orquestração não muda de máquina", "params": {}}}"#;
    let server = FakeServer::start(vec![Route::new("POST", "/api/sessions/", 409, body)]);
    let done = as_session(&Home::new(server.port, ""), &["--continuar-em", "lab"]);
    assert_eq!(done.code, 1);
    assert!(done.stderr.starts_with("erro HTTP 409: ") && done.stderr.contains("machine_move_orq"), "{}", done.stderr);
}

#[test]
fn outside_a_session_or_without_one_machine_nothing_is_sent() {
    let server = FakeServer::start(vec![]);
    let home = Home::new(server.port, "");
    let outside = home.run(&["--continuar-em", "lab"], &[], &plain_host());
    assert_eq!(outside.code, 2);
    assert!(outside.stderr.starts_with("erro: fora de uma sessão"), "{}", outside.stderr);
    for args in [&["--continuar-em"][..], &["--continuar-em", "lab", "outra"], &["--continuar-em", " "], &["--continuar-em", "lab::eu"]] {
        let done = as_session(&home, args);
        assert_eq!(done.code, 2, "{args:?}");
        assert!(done.stderr.starts_with("uso: hangar-send --continuar-em "), "{args:?}: {}", done.stderr);
    }
    assert!(server.requests().is_empty());
}
