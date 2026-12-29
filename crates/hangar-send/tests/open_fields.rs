//! Trava da abertura única: todo campo da tabela de abertura (`hangar_session_open_fields`) tem
//! flag no `--new` e chega ao corpo do `POST /api/sessions` com a chave do pedido.
#![cfg(unix)]

mod common;

use std::collections::BTreeMap;

use common::{Answer, FakeHost, FakeServer, Home, Route, peer_host};
use hangar_session_open_fields::{CLI_OFF, Cli, FIELDS};
use serde_json::Value;

#[test]
fn new_says_every_open_field() {
    let server = FakeServer::start(vec![Route::new("POST", "/api/sessions", 200, r#"{"name": "s", "provider": "claude"}"#)]);
    let home = Home::new(server.port, "");
    let prep = BTreeMap::from([("conta --prep".to_owned(), Answer { stdout: "/prep/{2}\n".into(), ..Answer::default() })]);
    let host = FakeHost::new(Some(prep), BTreeMap::from([("*".to_owned(), Answer { rc: 1, ..Answer::default() })]));
    for field in FIELDS {
        let flags: &[&str] = match field.cli { Cli::Positional => &[], Cli::Args(flags) => flags };
        // A pasta do assistente entra no lugar do cwd.
        let mut args = if field.body == "assistant_folder" { vec!["--new", "s"] } else { vec!["--new", "s", "/p"] };
        args.extend_from_slice(flags);
        let done = home.run(&args, &[], &host);
        assert_eq!(done.code, 0, "{flags:?}: {}", done.stderr);
        let post = server.requests().into_iter().rfind(|r| r.method == "POST" && r.path == "/api/sessions")
            .unwrap_or_else(|| panic!("{flags:?}: sem POST /api/sessions"));
        let body: Value = serde_json::from_slice(&post.body).unwrap();
        assert!(body.get(field.body).is_some_and(|v| !v.is_null()), "`{}` não chega ao corpo pelo --new {flags:?}: {body}", field.body);
    }
}

/// A pasta do assistente no lugar do cwd: nenhum `cwd` no corpo, e os dois juntos não chegam ao servidor.
#[test]
fn the_assistant_folder_replaces_the_cwd() {
    let server = FakeServer::start(vec![Route::new("POST", "/api/sessions", 200, r#"{"name": "s", "provider": "claude", "cwd": "/w/Jarvis/s"}"#)]);
    let home = Home::new(server.port, "");
    let host = FakeHost::new(None, BTreeMap::from([("*".to_owned(), Answer { rc: 1, ..Answer::default() })]));
    assert_eq!(home.run(&["--new", "s", "/p", "--assistant-folder"], &[], &host).code, 2);
    let done = home.run(&["--new", "s", "--assistant-folder"], &[], &host);
    assert_eq!(done.code, 0, "{}", done.stderr);
    assert!(done.stdout.contains("/w/Jarvis/s"), "a linha diz a pasta que o servidor criou: {}", done.stdout);
    let posts: Vec<_> = server.requests().into_iter().filter(|r| r.path == "/api/sessions").collect();
    let body: Value = serde_json::from_slice(&posts[0].body).unwrap();
    assert_eq!((posts.len(), &body["assistant_folder"], body.get("cwd")), (1, &Value::Bool(true), None));
}

/// O `false` explícito dos campos cujo omitido o servidor decide chega ao corpo como `false`, nunca ausente.
#[test]
fn new_says_the_explicit_off_of_a_server_default() {
    let server = FakeServer::start(vec![Route::new("POST", "/api/sessions", 200, r#"{"name": "s", "provider": "claude"}"#)]);
    let home = Home::new(server.port, "");
    let host = FakeHost::new(None, BTreeMap::from([("*".to_owned(), Answer { rc: 1, ..Answer::default() })]));
    for (key, flags) in CLI_OFF {
        let mut args = vec!["--new", "s", "/p"];
        args.extend_from_slice(flags);
        let done = home.run(&args, &[], &host);
        assert_eq!(done.code, 0, "{flags:?}: {}", done.stderr);
        let post = server.requests().into_iter().rfind(|r| r.path == "/api/sessions").unwrap();
        let body: Value = serde_json::from_slice(&post.body).unwrap();
        assert_eq!(body.get(*key), Some(&Value::Bool(false)), "{flags:?}: {body}");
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

/// Com --machine a conta é a de lá: vai o nome, sem preparar nada aqui; `auto` leria a cota desta máquina e é recusado.
#[test]
fn the_account_with_a_machine_goes_by_name_and_auto_is_refused() {
    let server = FakeServer::start(vec![Route::new("POST", "/api/sessions", 200, r#"{"name": "s", "provider": "claude"}"#)]);
    let home = Home::new(server.port, "");
    let host = FakeHost::new(None, BTreeMap::from([("*".to_owned(), Answer { rc: 1, ..Answer::default() })]));
    let done = home.run(&["--new", "s", "/p", "--machine", "nb", "--conta", "work"], &[], &host);
    assert_eq!(done.code, 0, "{}", done.stderr);
    let post = server.requests().into_iter().rfind(|r| r.path == "/api/sessions").expect("POST /api/sessions");
    let body: Value = serde_json::from_slice(&post.body).unwrap();
    assert_eq!((&body["machine"], &body["config_dir"]), (&Value::from("nb"), &Value::from("work")), "{body}");
    let opened = |server: &FakeServer| server.requests().into_iter().filter(|r| r.path == "/api/sessions").count();
    let before = opened(&server);
    let done = home.run(&["--new", "s", "/p", "--machine", "nb", "--conta", "auto"], &[], &host);
    assert_eq!(done.code, 2, "{}", done.stderr);
    assert_eq!(opened(&server), before, "nenhuma sessão é pedida");
}

/// O id que o Connect deu a esta máquina não está no `.env`: `--conta auto` continua valendo com ele.
#[test]
fn auto_still_works_with_the_connect_id_of_this_machine() {
    let server = FakeServer::start(vec![Route::new("GET", "/api/placement/facts", 200, r#"{"server_id": "pc"}"#),
        Route::new("GET", "/api/cotas/sugestao", 200, r#"{"path": "/r/.claude-work", "label": "work"}"#),
        Route::new("POST", "/api/sessions", 200, r#"{"name": "s", "provider": "claude"}"#)]);
    let home = Home::new(server.port, "");
    let host = FakeHost::new(None, BTreeMap::from([("*".to_owned(), Answer { rc: 1, ..Answer::default() })]));
    let done = home.run(&["--new", "s", "/p", "--machine", "pc", "--conta", "auto"], &[], &host);
    assert_eq!(done.code, 0, "{}", done.stderr);
    let post = server.requests().into_iter().rfind(|r| r.path == "/api/sessions").expect("POST /api/sessions");
    let body: Value = serde_json::from_slice(&post.body).unwrap();
    assert_eq!(body["config_dir"], Value::from("/r/.claude-work"), "{body}");
}

/// `link` no corpo: ausente sem flag (o servidor liga pelo padrão quando há criadora), `false` com --no-link e `true`
/// com --link; as duas juntas são erro de uso. Só a ligação pedida que falhou é erro de saída.
#[test]
fn new_sends_the_link_as_asked() {
    let server = FakeServer::start(vec![Route::new("POST", "/api/sessions", 200, r#"{"name": "s", "provider": "claude"}"#)]);
    let home = Home::new(server.port, "");
    let host = FakeHost::new(None, BTreeMap::from([("*".to_owned(), Answer { rc: 1, ..Answer::default() }),
        ("has-session".to_owned(), Answer::default())]));
    let inside: &[(&str, &str)] = &[("CP_SESSION_NAME", "eu")];
    let sent = |args: &[&str]| {
        let done = home.run(args, inside, &host);
        assert_eq!(done.code, 0, "{args:?}: {}", done.stderr);
        let post = server.requests().into_iter().rfind(|r| r.path == "/api/sessions").unwrap();
        serde_json::from_slice::<Value>(&post.body).unwrap()
    };
    let plain = sent(&["--new", "s", "/p"]);
    assert!(plain.get("link").is_none() && plain["creator"] == "eu", "{plain}");
    assert_eq!(sent(&["--new", "s", "/p", "--no-link"])["link"], Value::Bool(false));
    assert_eq!(sent(&["--new", "s", "/p", "--link"])["link"], Value::Bool(true));
    let before = server.requests().len();
    let both = home.run(&["--new", "s", "/p", "--link", "--no-link"], inside, &host);
    assert_eq!(both.code, 2, "{}", both.stderr);
    assert!(both.stderr.contains("use só um entre --link e --no-link"), "{}", both.stderr);
    assert_eq!(server.requests().len(), before, "erro de uso não chega ao servidor");
    // A retomada não liga nem solta: as duas flags são recusadas.
    for flag in ["--link", "--no-link"] {
        let resumed = home.run(&["--new", "s", "--resume", "abc", "--provider", "claude", flag], inside, &host);
        assert_eq!(resumed.code, 2, "{flag}: {}", resumed.stderr);
        assert!(resumed.stderr.contains(&format!("erro: {flag} não combina com --resume")), "{}", resumed.stderr);
    }
    assert_eq!(server.requests().len(), before, "a recusa não chega ao servidor");

    // Só com --link a falha da ligação é erro e saída 1.
    let answer = r#"{"name": "s", "provider": "claude", "link_error": {"code": "erro_link_grupo", "detail": "x"}}"#;
    let server = FakeServer::start(vec![Route::new("POST", "/api/sessions", 200, answer)]);
    let home = Home::new(server.port, "");
    let loose = home.run(&["--new", "s", "/p"], inside, &host);
    assert_eq!(loose.code, 0, "{}", loose.stderr);
    assert!(!loose.stderr.contains("erro:"), "{}", loose.stderr);
    let asked = home.run(&["--new", "s", "/p", "--link"], inside, &host);
    assert_eq!(asked.code, 1, "{}", asked.stderr);
    assert!(asked.stderr.contains("abriu SEM a ligação"), "{}", asked.stderr);
}

/// O cliente tmux anexado é palpite: sem flag, a sessão vai com `link: false` (a criadora segue para a herança, como
/// antes); com --link, é recusado antes de qualquer pedido, como no `--pair --link`.
#[test]
fn the_attached_client_guess_never_becomes_a_parent() {
    let server = FakeServer::start(vec![Route::new("POST", "/api/sessions", 200, r#"{"name": "s", "provider": "claude"}"#)]);
    let home = Home::new(server.port, "");
    let host = FakeHost::new(None, BTreeMap::from([("*".to_owned(), Answer { rc: 1, ..Answer::default() }),
        ("list-clients".to_owned(), Answer { stdout: "0\tvista\n".into(), ..Answer::default() })]));
    let attached: &[(&str, &str)] = &[("TMUX", "/tmp/tmux-1000/default,1,0")];
    let done = home.run(&["--new", "s", "/p"], attached, &host);
    assert_eq!(done.code, 0, "{}", done.stderr);
    let post = server.requests().into_iter().rfind(|r| r.path == "/api/sessions").unwrap();
    let body: Value = serde_json::from_slice(&post.body).unwrap();
    assert_eq!((&body["creator"], &body["link"]), (&Value::from("vista"), &Value::Bool(false)), "{body}");

    let before = server.requests().len();
    let refused = home.run(&["--new", "s", "/p", "--link"], attached, &host);
    assert_eq!(refused.code, 2, "{}", refused.stderr);
    assert!(refused.stderr.contains("erro: --link não usa a identidade do cliente tmux anexado ('vista')"), "{}", refused.stderr);
    assert_eq!(server.requests().len(), before, "a recusa não chega ao servidor");
}

/// `servidor::nome` só passa pelo servidor daqui com --link, para nascer filha; sem flag ou com --no-link vai direto
/// para lá, solta, mesmo de dentro de uma sessão (pelo servidor daqui, sessão em grupo `orq` seria recusada).
#[test]
fn a_session_elsewhere_goes_through_this_server_only_with_link() {
    let here = FakeServer::start(vec![Route::new("POST", "/api/sessions", 200, r#"{"name": "s", "provider": "claude", "target": "nb::s"}"#)]);
    let there = FakeServer::start(vec![Route::new("POST", "/api/sessions", 200, r#"{"name": "s", "provider": "claude"}"#)]);
    let home = Home::new(here.port, "");
    let mut host = peer_host("nb", &format!("http://127.0.0.1:{}", there.port));
    host.tmux.insert("has-session".to_owned(), Answer::default());
    let inside: &[(&str, &str)] = &[("CP_SESSION_NAME", "eu")];
    let posted = |server: &FakeServer| server.requests().into_iter().filter(|r| r.path == "/api/sessions")
        .map(|r| serde_json::from_slice::<Value>(&r.body).unwrap()).collect::<Vec<_>>();

    for args in [&["--new", "nb::s", "/p"][..], &["--new", "nb::s", "/p", "--no-link"]] {
        let done = home.run(args, inside, &host);
        assert_eq!(done.code, 0, "{args:?}: {}", done.stderr);
        assert!(posted(&here).is_empty(), "{args:?}: nada pelo servidor daqui");
        let remote = posted(&there).pop().unwrap();
        assert!(remote.get("creator").is_none() && remote.get("machine").is_none(), "{args:?}: {remote}");
        let link = if args.contains(&"--no-link") { Some(&Value::Bool(false)) } else { None };
        assert_eq!(remote.get("link"), link, "{args:?}: {remote}");
        assert!(done.stdout.contains("hangar-send nb::s \"msg\""), "{}", done.stdout);
    }

    let done = home.run(&["--new", "nb::s", "/p", "--link"], inside, &host);
    assert_eq!(done.code, 0, "{}", done.stderr);
    let local = posted(&here);
    assert_eq!(local.len(), 1, "{local:?}");
    assert_eq!((&local[0]["machine"], &local[0]["creator"], &local[0]["link"]), (&Value::from("nb"), &Value::from("eu"), &Value::Bool(true)));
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

/// `--link` que ficou ligado sem o registro do retorno sai com erro, sem dizer que a sessão ficou sem a ligação.
#[test]
fn an_unconfirmed_link_is_an_error_that_does_not_claim_no_link() {
    let answer = r#"{"name": "s", "provider": "claude",
        "link_error": {"code": "erro_link_grupo", "detail": "erro_link_registro", "uncertain": true}}"#;
    let server = FakeServer::start(vec![Route::new("POST", "/api/sessions", 200, answer)]);
    let home = Home::new(server.port, "");
    let host = FakeHost::new(None, BTreeMap::from([("*".to_owned(), Answer { rc: 1, ..Answer::default() }),
        ("has-session".to_owned(), Answer::default())]));
    let done = home.run(&["--new", "s", "/p", "--link"], &[("CP_SESSION_NAME", "eu")], &host);
    assert_eq!(done.code, 1, "{}", done.stderr);
    assert!(done.stderr.contains("não se confirmou") && !done.stderr.contains("SEM a ligação"), "{}", done.stderr);
}
