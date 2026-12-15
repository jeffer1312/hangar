//! Trava da abertura única: todo campo da tabela de abertura (`hangar_session_open_fields`) tem
//! flag no `--new` e chega ao corpo do `POST /api/sessions` com a chave do pedido.
#![cfg(unix)]

mod common;

use std::collections::BTreeMap;

use common::{Answer, FakeHost, FakeServer, Home, Route};
use hangar_session_open_fields::{Cli, FIELDS};
use serde_json::Value;

#[test]
fn new_says_every_open_field() {
    let server = FakeServer::start(vec![Route::new("POST", "/api/sessions", 200, r#"{"name": "s", "provider": "claude"}"#)]);
    let home = Home::new(server.port, "");
    let prep = BTreeMap::from([("conta --prep".to_owned(), Answer { stdout: "/prep/{2}\n".into(), ..Answer::default() })]);
    let host = FakeHost::new(Some(prep), BTreeMap::from([("*".to_owned(), Answer { rc: 1, ..Answer::default() })]));
    for field in FIELDS {
        let flags: &[&str] = match field.cli { Cli::Positional => &[], Cli::Args(flags) => flags };
        let mut args = vec!["--new", "s", "/p"];
        args.extend_from_slice(flags);
        let done = home.run(&args, &[], &host);
        assert_eq!(done.code, 0, "{flags:?}: {}", done.stderr);
        let post = server.requests().into_iter().rfind(|r| r.method == "POST" && r.path == "/api/sessions")
            .unwrap_or_else(|| panic!("{flags:?}: sem POST /api/sessions"));
        let body: Value = serde_json::from_slice(&post.body).unwrap();
        assert!(body.get(field.body).is_some_and(|v| !v.is_null()), "`{}` não chega ao corpo pelo --new {flags:?}: {body}", field.body);
    }
}

/// Sem servidor:: o `--new` de dentro de uma sessão pede a escolha da máquina; a saída dá o nome com a máquina de
/// lá e onde e por quê.
#[test]
fn new_asks_for_the_machine_and_prints_the_target_and_the_reason() {
    let answer = r#"{"name": "s", "provider": "claude", "target": "nb::s",
        "placement": {"server": "nb", "reason": {"code": "least_loaded", "local_out": "working"}, "text": "nb tem menos sessões trabalhando"}}"#;
    let server = FakeServer::start(vec![Route::new("POST", "/api/sessions", 200, answer)]);
    let home = Home::new(server.port, "");
    // A criadora `eu` é achada pelo carimbo do pane (has-session responde).
    let host = FakeHost::new(None, BTreeMap::from([("*".to_owned(), Answer { rc: 1, ..Answer::default() }),
        ("has-session".to_owned(), Answer::default())]));
    let inside: &[(&str, &str)] = &[("CP_SESSION_NAME", "eu")];
    let done = home.run(&["--new", "s", "/p"], inside, &host);
    assert_eq!(done.code, 0, "{}", done.stderr);
    let post = server.requests().into_iter().rfind(|r| r.path == "/api/sessions").unwrap();
    let body: Value = serde_json::from_slice(&post.body).unwrap();
    assert_eq!((&body["machine"], &body["creator"]), (&Value::from("auto"), &Value::from("eu")), "{body}");
    assert!(done.stdout.contains("sessão criada: nb::s (/p)") && done.stdout.contains("hangar-send nb::s \"msg\""), "{}", done.stdout);
    assert!(done.stdout.contains("máquina: nb — nb tem menos sessões trabalhando"), "{}", done.stdout);
    // Fora do balanceamento nada é dito além da linha de sempre.
    let kept = r#"{"name": "s", "provider": "claude", "target": "s", "placement": {"server": "pc", "reason": {"code": "not_balanced", "why": "link"}, "text": "x"}}"#;
    let server = FakeServer::start(vec![Route::new("POST", "/api/sessions", 200, kept)]);
    let done = Home::new(server.port, "").run(&["--new", "s", "/p"], inside, &host);
    assert_eq!(done.code, 0, "{}", done.stderr);
    assert!(!done.stdout.contains("máquina:"), "{}", done.stdout);
    // Fora de sessão (terminal solto, vigia da orquestração) não há criadora: abre aqui, sem `machine`.
    let server = FakeServer::start(vec![Route::new("POST", "/api/sessions", 200, r#"{"name": "s", "provider": "claude"}"#)]);
    let done = Home::new(server.port, "").run(&["--new", "s", "/p"], &[], &host);
    assert_eq!(done.code, 0, "{}", done.stderr);
    let post = server.requests().into_iter().rfind(|r| r.path == "/api/sessions").unwrap();
    let body: Value = serde_json::from_slice(&post.body).unwrap();
    assert!(body.get("machine").is_none() && body.get("creator").is_none(), "{body}");
    // Servidor e --machine juntos é recusado antes de qualquer pedido.
    let done = home.run(&["--new", "nb::s", "--machine", "vm"], &[], &host);
    assert_eq!(done.code, 2, "{}", done.stderr);
}

/// `servidor::nome --link` vai ao servidor daqui com a máquina fixada: lá a criadora não existe.
#[test]
fn a_linked_child_elsewhere_goes_through_this_server_with_the_machine() {
    let answer = r#"{"name": "s", "provider": "claude", "target": "nb::s"}"#;
    let server = FakeServer::start(vec![Route::new("POST", "/api/sessions", 200, answer)]);
    let home = Home::new(server.port, "");
    let host = FakeHost::new(None, BTreeMap::from([("*".to_owned(), Answer { rc: 1, ..Answer::default() })]));
    let done = home.run(&["--new", "nb::s", "/p", "--link"], &[], &host);
    assert_eq!(done.code, 0, "{}", done.stderr);
    let post = server.requests().into_iter().rfind(|r| r.path == "/api/sessions").expect("POST /api/sessions daqui");
    let body: Value = serde_json::from_slice(&post.body).unwrap();
    assert_eq!((&body["name"], &body["machine"], &body["link"]), (&Value::from("s"), &Value::from("nb"), &Value::Bool(true)), "{body}");
    assert!(done.stdout.contains("hangar-send nb::s \"msg\""), "{}", done.stdout);
}

/// A sessão da bancada abre nesta máquina mesmo de dentro de uma sessão: a cópia de trabalho só existe aqui.
/// O que o ambiente limpo deixou ligado sai como aviso.
#[test]
fn a_bench_session_opens_here_and_tells_what_stayed_on() {
    let answer = r#"{"name": "b", "provider": "codex", "bench_env": "clean", "env_left_on": ["codex_global_instructions"],
        "env_removed": ["codex_project_hooks"]}"#;
    let server = FakeServer::start(vec![Route::new("POST", "/api/sessions", 200, answer)]);
    let home = Home::new(server.port, "");
    let host = FakeHost::new(None, BTreeMap::from([("*".to_owned(), Answer { rc: 1, ..Answer::default() }),
        ("has-session".to_owned(), Answer::default())]));
    let inside: &[(&str, &str)] = &[("CP_SESSION_NAME", "eu")];
    let done = home.run(&["--new", "b", "/p", "--provider", "codex", "--headless", "--bench-env", "clean"], inside, &host);
    assert_eq!(done.code, 0, "{}", done.stderr);
    let post = server.requests().into_iter().rfind(|r| r.path == "/api/sessions").unwrap();
    let body: Value = serde_json::from_slice(&post.body).unwrap();
    assert_eq!(body["bench_env"], Value::from("clean"), "{body}");
    assert!(body.get("machine").is_none(), "a bancada não pede a escolha da máquina: {body}");
    assert!(done.stderr.contains("codex_global_instructions") && done.stderr.contains("codex_project_hooks"), "{}", done.stderr);
    let done = home.run(&["--new", "b", "--provider", "claude", "--resume", "abc", "--bench-env", "user"], &[], &host);
    assert_eq!(done.code, 2, "a retomada não vira sessão da bancada: {}", done.stderr);
}
