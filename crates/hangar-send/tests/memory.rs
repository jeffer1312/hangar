mod common;

use serde_json::{Value, json};

use common::{FakeServer, Home, Route, plain_host};

#[test]
fn memory_actions_send_only_the_operation_and_use_session_headers() {
    for (args, body, response) in [
        (vec!["brief"], json!({"action":"brief"}), json!({"context":"contexto"})),
        (
            vec!["search", "o índice"],
            json!({"action":"search","query":"o índice"}),
            json!({"notes":[]}),
        ),
        (
            vec!["read", "n1"],
            json!({"action":"read","id":"n1"}),
            json!({"note":{"id":"n1"}}),
        ),
        (
            vec!["history", "n1"],
            json!({"action":"history","id":"n1"}),
            json!({"notes":[{"revision":2}]}),
        ),
        (
            vec!["save", "Índice", "linha 1\nlinha 2"],
            json!({"action":"save","note":{"title":"Índice","body":"linha 1\nlinha 2"}}),
            json!({"note":{"id":"n2"}}),
        ),
        (
            vec!["save", "--kind", "decision", "Regra", "Sempre validar"],
            json!({"action":"save","note":{"kind":"decision","title":"Regra","body":"Sempre validar"}}),
            json!({"note":{"id":"decisions/regra"}}),
        ),
        (
            vec!["edit", "n1", "1", "Índice corrigido", "novo corpo"],
            json!({"action":"save","note":{"id":"n1","expected_revision":1,"title":"Índice corrigido","body":"novo corpo"}}),
            json!({"note":{"id":"n1","revision":2}}),
        ),
        (
            vec!["forget", "n1", "2"],
            json!({"action":"forget","id":"n1","expected_revision":2,"confirm":true}),
            json!({"deleted":true,"id":"n1"}),
        ),
    ] {
        let server = FakeServer::start(vec![Route::new(
            "POST",
            "/api/memory",
            200,
            &response.to_string(),
        )]);
        let args = [&["--memory"][..], &args].concat();
        let done = Home::new(server.port, "").run(
            &args,
            &[
                ("CP_SESSION_KEY", "chave"),
                ("TMUX_PANE", "%7"),
                ("CP_SESSION_NAME", "agente"),
            ],
            &plain_host(),
        );
        assert_eq!(done.code, 0, "{}", done.stderr);
        assert_eq!(
            serde_json::from_str::<Value>(&done.stdout).unwrap(),
            response
        );
        let requests = server.requests();
        assert_eq!(requests.len(), 1);
        let request = &requests[0];
        assert_eq!(request.path, "/api/memory");
        assert_eq!(request.header("x-hangar-key"), Some("chave"));
        assert_eq!(request.header("x-hangar-pane"), Some("%7"));
        assert_eq!(request.header("x-hangar-session"), Some("agente"));
        assert_eq!(
            serde_json::from_slice::<Value>(&request.body).unwrap(),
            body
        );
    }
}

#[test]
fn memory_refuses_unidentified_sessions_and_invalid_requests_before_http() {
    let server = FakeServer::start(vec![Route::new(
        "POST",
        "/api/memory",
        200,
        r#"{"deleted":true}"#,
    )]);
    let home = Home::new(server.port, "");
    for vars in [vec![], vec![("CP_SESSION_NAME", "agente")]] {
        let done = home.run(
            &["--memory", "save", "privado", "corpo"],
            &vars,
            &plain_host(),
        );
        assert_eq!(done.code, 1);
        assert!(!done.stderr.contains("privado"));
    }
    for args in [
        vec!["--memory", "forget", "n1", "2", "--confirm"],
        vec!["--memory", "forget", "n1", "zero"],
        vec!["--memory", "forget", "n1", "0"],
        vec!["--memory", "read", "n1", "--session", "agente"],
        vec!["--memory", "search", "privado", "--cwd", "outra"],
        vec!["--memory", "save", "privado", " "],
        vec!["--memory", "search", "  "],
    ] {
        let done = home.run(&args, &[("TMUX_PANE", "%2")], &plain_host());
        assert_eq!(done.code, 2);
        assert!(!done.stderr.contains("privado"));
    }
    assert!(server.requests().is_empty());
}

#[test]
fn memory_errors_never_print_the_payload() {
    for (status, response) in [
        (403, r#"{"code":"memory_disabled","echo":"privado"}"#),
        (200, "privado"),
        (200, r#"{"notes":["privado"]}"#),
    ] {
        let server = FakeServer::start(vec![Route::new("POST", "/api/memory", status, response)]);
        let done = Home::new(server.port, "").run(
            &["--memory", "save", "título", "privado"],
            &[("HANGAR_CANO_KEY", "chave")],
            &plain_host(),
        );
        assert_eq!(done.code, 1);
        assert!(done.stdout.is_empty());
        assert!(!done.stderr.is_empty());
        assert!(!done.stderr.contains("privado"));
        if status == 403 {
            assert!(done.stderr.contains("403"));
        }
        assert_eq!(server.requests()[0].header("x-hangar-key"), Some("chave"));
    }
}
