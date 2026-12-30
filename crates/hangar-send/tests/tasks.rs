//! `--tasks`: cada ação vai à rota de `/api/scheduled-tasks` com o corpo da tarefa, e a resposta sai crua.

mod common;

use common::{FakeServer, Home, Route, as_session, plain_host};
use serde_json::{Value, json};

fn body(server: &FakeServer) -> Value {
    serde_json::from_slice(&server.requests()[0].body).unwrap()
}

#[test]
fn the_list_prints_the_route_answer() {
    let server = FakeServer::start(vec![Route::new("GET", "/api/scheduled-tasks", 200, r#"{"tasks": [], "timezone": "UTC"}"#)]);
    let done = Home::new(server.port, "").run(&["--tasks"], &[], &plain_host());
    assert_eq!((done.code, done.stdout.as_str()), (0, "{\"tasks\": [], \"timezone\": \"UTC\"}\n"), "{}", done.stderr);
    assert_eq!(server.requests()[0].header("authorization"), Some("Bearer tok"));
    assert_eq!(server.requests()[0].header("x-hangar-session"), Some("cli"), "é por ele que o servidor esconde credencial de agente");
}

#[test]
fn the_webhook_actions_reach_their_routes() {
    let server = FakeServer::start(vec![Route::new("*", "/api/scheduled-tasks/", 200, "{}")]);
    let home = Home::new(server.port, "");
    assert_eq!(home.run(&["--tasks", "deliveries", "t1"], &[], &plain_host()).code, 0);
    assert_eq!(home.run(&["--tasks", "connect-github", "t1", "dono/repo"], &[], &plain_host()).code, 0);
    assert_eq!(home.run(&["--tasks", "connect-panel", "t1", "codigo-1"], &[], &plain_host()).code, 0);
    let requests = server.requests();
    assert_eq!((requests[0].method.as_str(), requests[0].path.as_str()), ("GET", "/api/scheduled-tasks/t1/webhook/deliveries"));
    assert_eq!((requests[1].method.as_str(), requests[1].path.as_str()), ("POST", "/api/scheduled-tasks/t1/webhook/github"));
    assert_eq!(serde_json::from_slice::<Value>(&requests[1].body).unwrap(), json!({"repo": "dono/repo"}));
    assert_eq!((requests[2].method.as_str(), requests[2].path.as_str()), ("POST", "/api/scheduled-tasks/t1/webhook/panel"));
    assert_eq!(serde_json::from_slice::<Value>(&requests[2].body).unwrap(), json!({"code": "codigo-1"}));
    assert_eq!(as_session(&home, &["--tasks", "deliveries", "t1"]).code, 0);
    assert_eq!(server.requests()[3].header("x-hangar-session"), Some("eu"), "é por ela que o servidor recusa a sessão compartilhada");
}

#[test]
fn an_update_sends_only_the_changed_fields_with_the_revision() {
    let server = FakeServer::start(vec![Route::new("PUT", "/api/scheduled-tasks/", 200, "{}")]);
    let done = Home::new(server.port, "").run(&["--tasks", "update", "ab c", "7", r#"{"prompt": "Revise de novo."}"#], &[], &plain_host());
    assert_eq!(done.code, 0, "{}", done.stderr);
    assert_eq!(server.requests()[0].path, "/api/scheduled-tasks/ab%20c");
    assert_eq!(body(&server), json!({"prompt": "Revise de novo.", "revision": 7, "creator": null}), "sem sessão conhecida, o servidor ainda cobra o sim do dono");
}

#[test]
fn enable_delete_and_run_reach_their_routes() {
    let server = FakeServer::start(vec![Route::new("*", "/api/scheduled-tasks/", 200, "{\"ok\": true}")]);
    let home = Home::new(server.port, "");
    for args in [["--tasks", "disable", "t1", "3"].as_slice(), &["--tasks", "delete", "t1", "4"], &["--tasks", "run", "t1"]] {
        assert_eq!(home.run(args, &[], &plain_host()).code, 0);
    }
    let seen: Vec<(String, String)> = server.requests().into_iter().map(|r| (r.method, r.path)).collect();
    assert_eq!(seen, [("PATCH".into(), "/api/scheduled-tasks/t1/enabled".into()), ("DELETE".into(), "/api/scheduled-tasks/t1?revision=4".into()),
        ("POST".into(), "/api/scheduled-tasks/t1/run".into())]);
    assert_eq!(serde_json::from_slice::<Value>(&server.requests()[0].body).unwrap(), json!({"enabled": false, "revision": 3, "creator": null}));
}

#[test]
fn a_create_outside_a_session_needs_a_target_and_sends_nothing() {
    let server = FakeServer::start(vec![Route::new("POST", "/api/scheduled-tasks", 201, "{}")]);
    let home = Home::new(server.port, "");
    let task = r#"{"name": "Lembrete", "prompt": "Confira o CI.", "schedule": {"kind": "interval", "minutes": 60}}"#;
    let refused = home.run(&["--tasks", "create", task], &[], &plain_host());
    assert_eq!(refused.code, 2, "{}", refused.stderr);
    assert!(server.requests().is_empty());
    let targeted = r#"{"name": "Lembrete", "prompt": "Confira o CI.", "schedule": {"kind": "interval", "minutes": 60}, "target": {"kind": "session", "name": "s1"}}"#;
    assert_eq!(home.run(&["--tasks", "create", targeted], &[], &plain_host()).code, 0);
    assert_eq!(body(&server)["enabled"], json!(true), "criar sem enabled liga a tarefa");
}

#[test]
fn a_task_from_a_session_says_who_asks() {
    let server = FakeServer::start(vec![Route::new("*", "/api/scheduled-tasks", 200, "{}")]);
    let home = Home::new(server.port, "");
    let task = r#"{"name": "Lembrete", "prompt": "Confira o CI.", "schedule": {"kind": "interval", "minutes": 60}}"#;
    for args in [["--tasks", "create", task].as_slice(), &["--tasks", "update", "t1", "2", r#"{"prompt": "Outro."}"#],
        &["--tasks", "enable", "t1", "2", r#"{"confirm_paid": true}"#]] {
        assert_eq!(as_session(&home, args).code, 0);
    }
    let creators: Vec<Value> = server.requests().iter().map(|r| serde_json::from_slice::<Value>(&r.body).unwrap()["creator"].clone()).collect();
    assert_eq!(creators, [json!("eu"), json!("eu"), json!("eu")]);
    assert_eq!(serde_json::from_slice::<Value>(&server.requests()[2].body).unwrap(), json!({"enabled": true, "revision": 2, "creator": "eu", "confirm_paid": true}));
}

#[test]
fn a_bad_revision_is_a_usage_error() {
    let server = FakeServer::start(vec![]);
    let done = Home::new(server.port, "").run(&["--tasks", "delete", "t1", "x"], &[], &plain_host());
    assert_eq!(done.code, 2);
    assert!(server.requests().is_empty());
}
