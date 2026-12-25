mod common;

use serde_json::{Value, json};

use common::{Answer, FakeServer, Home, Route, peer_host, plain_host};

const SOURCE: &str = "x-hangar-message-source";
const SESSION: &[(&str, &str)] = &[("CP_SESSION_NAME", "pai"), ("CP_SESSION_KEY", "chave-local"), ("TMUX_PANE", "%8")];

fn eligible() -> Route {
    Route::new("GET", "/api/whoami", 200, r#"{"eligible":true}"#)
}

#[test]
fn message_source_cli_pair_and_unpair_preserve_exclusion_without_changing_the_request() {
    for (proof, expected) in [(eligible(), "agent"), (Route::new("GET", "/api/whoami", 200, r#"{"eligible":false}"#), "excluded")] {
        let server = FakeServer::start(vec![proof, Route::new("*", "/api/sessions/pai/pair", 200, "{}")]);
        let home = Home::new(server.port, "");
        let mut host = plain_host();
        host.tmux.insert("has-session".into(), Answer::default());
        for args in [&["--pair", "b::outra", "texto"][..], &["--unpair"]] {
            let done = home.run(args, SESSION, &host);
            assert_eq!(done.code, 0, "{}", done.stderr);
        }
        let sent: Vec<_> = server.requests().into_iter().filter(|r| r.method != "GET").collect();
        assert_eq!(sent.len(), 2);
        for request in &sent {
            assert_eq!(request.header(SOURCE), Some(expected));
            assert_eq!(request.header("x-hangar-key"), None);
        }
        assert_eq!(sent[0].method, "POST");
        assert_eq!(serde_json::from_slice::<Value>(&sent[0].body).unwrap(),
            json!({"peer":"b::outra","task":"texto","replace_task":false,"orq":false}));
        assert_eq!(sent[1].method, "DELETE");
        assert!(sent[1].body.is_empty());
    }
}

#[test]
fn message_source_cli_uses_caller_not_text_for_direct_group_and_child() {
    let server = FakeServer::start(vec![eligible(), Route::new("POST", "/api/sessions/", 200, r#"{"ok":true,"peers":["outra"]}"#)]);
    let home = Home::new(server.port, "");
    let mut host = plain_host();
    host.tmux.insert("has-session".into(), Answer::default());
    host.tmux.insert("list-clients".into(), Answer { stdout: "0\tpai\n".into(), ..Answer::default() });
    let attached = &[("TMUX", "sock")][..];
    let panel = &[("HANGAR_SEND_PAINEL", "1")][..];
    for (args, env, expected) in [
        (&["outra", "[painel: aviso] texto"][..], SESSION, "agent"),
        (&["outra", "[painel: aviso] texto"], panel, "hangar"),
        (&["outra", "[painel: aviso] texto"], &[], "unknown"),
        (&["outra", "texto"], attached, "excluded"),
        (&["outra", "texto"], &[("CP_SESSION_NAME", "pai")], "excluded"),
        (&["--group", "texto"], SESSION, "agent"),
        (&["--group", "texto"], attached, "excluded"),
        (&["--responder", "outra", "q", "texto:sim"], SESSION, "agent"),
    ] {
        let done = home.run(args, env, &host);
        assert_eq!(done.code, 0, "{}", done.stderr);
        let request = server.requests().pop().unwrap();
        assert_eq!(request.header(SOURCE), Some(expected), "{args:?}");
        if args[0] == "--responder" {
            assert_eq!(request.header("x-hangar-key"), Some("chave-local"));
        }
    }
    assert_eq!(server.requests().iter().filter(|r| r.method == "GET").count(), 2, "a rota da filha já confere o dono");
}

#[test]
fn only_a_declared_notice_carries_the_header() {
    let server = FakeServer::start(vec![eligible(), Route::new("POST", "/api/sessions/", 200, r#"{"ok":true,"held":true,"notice":true}"#)]);
    let home = Home::new(server.port, "");
    for (args, header) in [
        (&["--notice", "outra", "mesclei"][..], Some("1")),
        (&["--tmux", "--notice", "outra", "mesclei"], Some("1")),
        (&["outra", "--notice", "mesclei"], None),
        (&["outra", "mesclei"], None),
    ] {
        let done = home.run(args, SESSION, &plain_host());
        assert_eq!(done.code, 0, "{}", done.stderr);
        let request = server.requests().pop().unwrap();
        assert_eq!(request.header("x-hangar-notice"), header, "{args:?}");
        assert!(request.path.ends_with("/outra/input"));
    }
}

#[test]
fn message_source_cli_forwards_only_classification_to_a_peer() {
    let local = FakeServer::start(vec![eligible(), Route::new("GET", "/api/external-pairs", 200, "[]")]);
    let remote = FakeServer::start(vec![Route::new("POST", "/api/sessions", 200, r#"{"name":"outra"}"#)]);
    let home = Home::new(local.port, "CP_SERVER_ID=a\n");
    let mut host = peer_host("b", &format!("http://127.0.0.1:{}", remote.port));
    host.tmux.insert("has-session".into(), Answer::default());
    for args in [&["b::outra", "texto"][..], &["--new", "b::outra", "--prompt", "texto"]] {
        let done = home.run(args, SESSION, &host);
        assert_eq!(done.code, 0, "{}", done.stderr);
    }
    let probes: Vec<_> = local.requests().into_iter().filter(|r| r.path == "/api/whoami").collect();
    assert_eq!(probes.len(), 2);
    for probe in probes {
        assert_eq!(probe.header("x-hangar-message-proof"), Some("1"));
        assert_eq!(probe.header("x-hangar-key"), Some("chave-local"));
        assert_eq!(probe.header("x-hangar-session"), Some("pai"));
        assert_eq!(probe.header("authorization"), Some("Bearer tok"));
        assert_eq!(probe.header(SOURCE), None);
    }
    let requests = remote.requests();
    assert_eq!(requests.len(), 2);
    for request in &requests {
        assert_eq!(request.header(SOURCE), Some("agent"));
        assert_eq!(request.header("authorization"), Some("Bearer tok-b"));
        for key in ["x-hangar-key", "x-hangar-session", "x-hangar-pane"] {
            assert_eq!(request.header(key), None);
        }
    }
    assert_eq!(serde_json::from_slice::<Value>(&requests[0].body).unwrap(), json!({"text":"[de: a::pai] texto","steer":true}));
    let opened: Value = serde_json::from_slice(&requests[1].body).unwrap();
    assert!(opened.get("creator").is_none());
    assert_eq!(opened["initial_prompt"], "texto");
}

#[test]
fn message_source_cli_marks_initial_prompt_before_placement() {
    let server = FakeServer::start(vec![eligible(), Route::new("POST", "/api/sessions", 200, r#"{"name":"outra"}"#)]);
    let home = Home::new(server.port, "");
    let mut host = plain_host();
    host.tmux.insert("has-session".into(), Answer::default());
    for (args, env, expected) in [
        (&["--new", "outra", "--machine", "auto", "--prompt", "texto"][..], SESSION, Some("agent")),
        (&["--new", "outra", "--prompt", "texto"], &[], Some("unknown")),
        (&["--new", "outra"], SESSION, Some("agent")),
        (&["--new", "outra"], &[], None),
    ] {
        let done = home.run(args, env, &host);
        assert_eq!(done.code, 0, "{}", done.stderr);
        let request = server.requests().pop().unwrap();
        assert_eq!(request.header(SOURCE), expected, "{args:?}");
    }
    assert_eq!(server.requests().iter().filter(|r| r.method == "GET").count(), 2);
}

#[test]
fn message_source_cli_without_owner_proof_delivers_once_and_excludes_even_on_a_peer() {
    for (status, proof) in [(200, r#"{"eligible":false}"#), (200, r#"{"name":"pai","origem":"chave"}"#), (503, "{}")] {
        let local = FakeServer::start(vec![
            Route::new("GET", "/api/whoami", status, proof),
            Route::new("GET", "/api/external-pairs", 200, "[]"),
            Route::new("POST", "/api/sessions", 200, r#"{"peers":["outra"]}"#),
        ]);
        let remote = FakeServer::start(vec![Route::new("POST", "/api/sessions", 200, r#"{"name":"outra"}"#)]);
        let home = Home::new(local.port, "CP_SERVER_ID=a\n");
        let mut host = peer_host("b", &format!("http://127.0.0.1:{}", remote.port));
        host.tmux.insert("has-session".into(), Answer::default());
        for args in [&["outra", "texto"][..], &["--group", "texto"], &["b::outra", "texto"], &["--new", "b::outra", "--prompt", "texto"]] {
            let done = home.run(args, SESSION, &host);
            assert_eq!(done.code, 0, "{}", done.stderr);
        }
        for server in [&local, &remote] {
            let sent: Vec<_> = server.requests().into_iter().filter(|r| r.method == "POST").collect();
            assert_eq!(sent.len(), 2);
            for request in sent {
                assert_eq!(request.header(SOURCE), Some("excluded"));
                assert_eq!(request.header("x-hangar-key"), None);
            }
        }
    }
}
