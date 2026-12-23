//! O `hangar-server preview` contra um app desktop e um servidor falsos: os casos não-Jev do
//! `shell/hangar-preview-cli.test.cjs` e dos `scripts/test-hangar-preview-{cdp,headless,host,identidade}.mjs`.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use hangar_preview::{Captured, Host, Invocation, run};
use serde_json::{Value, json};

/// Um pedido que o falso recebeu: caminho, `Authorization` e corpo.
type Seen = Arc<Mutex<Vec<(String, Option<String>, Value)>>>;

struct Fake {
    port: u16,
    seen: Seen,
}

impl Fake {
    fn bodies(&self) -> Vec<Value> { self.seen.lock().unwrap().iter().map(|(_, _, body)| body.clone()).collect() }
    fn verbs(&self) -> Vec<String> { self.bodies().iter().map(|b| b["verbo"].as_str().unwrap_or_default().to_owned()).collect() }
}

/// Servidor HTTP falso numa thread própria: `answer(caminho, corpo)` devolve status e texto.
fn serve(answer: impl Fn(&str, &Value) -> (u16, String) + Send + Sync + 'static) -> Fake {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen: Seen = Arc::default();
    let (record, answer) = (seen.clone(), Arc::new(answer));
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async move {
            let app = axum::Router::new().fallback(move |headers: axum::http::HeaderMap, uri: axum::http::Uri, body: String| {
                let (record, answer) = (record.clone(), answer.clone());
                async move {
                    let value: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                    let auth = headers.get("authorization").and_then(|v| v.to_str().ok()).map(str::to_owned);
                    record.lock().unwrap().push((uri.path().to_owned(), auth, value.clone()));
                    let (status, text) = answer(uri.path(), &value);
                    let kind = if text.starts_with('{') { "application/json" } else { "text/plain; charset=utf-8" };
                    (axum::http::StatusCode::from_u16(status).unwrap(), [(axum::http::header::CONTENT_TYPE, kind)], text)
                }
            });
            axum::serve(tokio::net::TcpListener::from_std(listener).unwrap(), app).await.unwrap();
        });
    });
    Fake { port, seen }
}

#[derive(Default)]
struct FakeHost {
    clients: Option<String>,
    node: Mutex<Vec<(PathBuf, Vec<String>)>>,
}

impl Host for FakeHost {
    fn tmux(&self, args: &[&str]) -> Option<Captured> {
        match args.first() {
            Some(&"list-clients") => self.clients.as_ref().map(|out| Captured { code: 0, stdout: out.clone().into_bytes() }),
            _ => None,
        }
    }

    fn node(&self, script: &Path, args: &[String]) -> std::io::Result<i32> {
        self.node.lock().unwrap().push((script.to_owned(), args.to_vec()));
        Ok(3)
    }
}

struct Ran {
    code: u8,
    out: String,
    err: String,
}

fn invocation(home: &Path, args: &[&str], vars: &[(&str, &str)]) -> Invocation {
    Invocation {
        args: args.iter().map(|a| (*a).to_owned()).collect(),
        root: None,
        home: home.to_owned(),
        vars: vars.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect::<BTreeMap<_, _>>(),
        cwd: home.to_owned(),
    }
}

fn run_with(inv: &Invocation, host: &FakeHost, input: &str) -> Ran {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run(inv, host, &mut input.as_bytes(), &mut out, &mut err);
    Ran { code, out: String::from_utf8(out).unwrap(), err: String::from_utf8(err).unwrap() }
}

fn cli(home: &Path, args: &[&str], vars: &[(&str, &str)], input: &str) -> Ran {
    run_with(&invocation(home, args, vars), &FakeHost::default(), input)
}

fn nav(home: &Path) -> PathBuf {
    let dir = home.join(".hangar/nav");
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A casa com o app desta máquina no ar e o navegador da sessão `sessaoteste`.
fn home_with_app(port: u16) -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    let dir = nav(home.path());
    std::fs::write(dir.join("_srv.json"), json!({"porta": port, "token": "tok", "pid": std::process::id()}).to_string()).unwrap();
    std::fs::write(dir.join("srv-sessaoteste.json"), json!({"chave": "srv::sessaoteste", "url": "http://x.test", "ts": 1}).to_string()).unwrap();
    home
}

const SESSION: [&str; 2] = ["--sessao", "sessaoteste"];

#[test]
fn batch_stops_at_the_first_failing_line_and_never_runs_the_rest() {
    let app = serve(|_, body| {
        let arg = body["args"][0].as_str().unwrap_or_default().to_owned();
        (200, if arg == "FAIL" { "erro: falhou de proposito".into() } else { format!("ok: {arg}") })
    });
    let home = home_with_app(app.port);
    let ran = cli(home.path(), &["batch", "--sessao", "sessaoteste"], &[], "eval OK1\neval FAIL\neval OK2\n");
    assert_eq!(ran.code, 1);
    assert_eq!(ran.out, "ok: OK1\nerro: falhou de proposito\n");
    assert_eq!(app.bodies().iter().map(|b| b["args"][0].clone()).collect::<Vec<_>>(), [json!("OK1"), json!("FAIL")]);
    assert!(ran.err.contains("batch parou na linha 2 (eval)"), "{}", ran.err);
}

#[test]
fn an_app_refusal_is_printed_as_is_and_exits_one() {
    let app = serve(|_, _| (200, "erro: a pagina caiu".into()));
    let home = home_with_app(app.port);
    let ran = cli(home.path(), &["click", "Salvar", "--sessao", "sessaoteste"], &[], "");
    assert_eq!((ran.code, ran.out.as_str()), (1, "erro: a pagina caiu\n"));
    assert_eq!(app.bodies()[0], json!({"chave": "srv::sessaoteste", "verbo": "click", "args": ["Salvar"], "changes": true}));
    assert_eq!(app.seen.lock().unwrap()[0].1.as_deref(), Some("Bearer tok"));
}

#[test]
fn the_tab_flag_goes_in_the_body_and_tab_becomes_a_tab_verb() {
    let app = serve(|_, _| (200, "ok".into()));
    let home = home_with_app(app.port);
    assert_eq!(cli(home.path(), &["url", "--aba", "3", "--sessao", "sessaoteste"], &[], "").code, 0);
    assert_eq!(cli(home.path(), &["tab", "2", "--sessao", "sessaoteste"], &[], "").code, 0);
    let bodies = app.bodies();
    assert_eq!(bodies[0]["aba"], json!(3));
    assert_eq!((bodies[1]["verbo"].clone(), bodies[1]["args"].clone()), (json!("tab-switch"), json!(["2"])));
    assert!(bodies[1].get("aba").is_none());
}

#[test]
fn layout_sends_width_and_height_together() {
    let app = serve(|_, body| (200, format!("layout: {}", body["args"].as_array().unwrap().iter().map(|a| a.as_str().unwrap()).collect::<Vec<_>>().join("x"))));
    let home = home_with_app(app.port);
    let ran = cli(home.path(), &["layout", "1366", "768", "--sessao", "sessaoteste"], &[], "");
    assert_eq!((ran.code, ran.out.as_str()), (0, "layout: 1366x768\n"));
}

#[cfg(target_os = "linux")]
#[test]
fn list_shows_the_active_tab_and_reads_an_old_sidecar_as_one_tab() {
    let home = home_with_app(1);
    let dir = nav(home.path());
    std::fs::remove_file(dir.join("srv-sessaoteste.json")).unwrap();
    let me = std::process::id();
    std::fs::write(dir.join("a-nova.json"), json!({"chave": "srv::nova", "url": "http://dois.test/?token=segredo", "pid": me, "ativa": 2,
        "abas": [{"id": 1, "url": "http://um.test"}, {"id": 2, "url": "http://dois.test"}]}).to_string()).unwrap();
    std::fs::write(dir.join("b-velha.json"), json!({"chave": "srv::velha", "url": "http://tres.test", "pid": me}).to_string()).unwrap();
    std::fs::write(dir.join("c-morta.json"), json!({"chave": "srv::morta", "url": "http://quatro.test", "pid": 999_999_999}).to_string()).unwrap();
    let ran = cli(home.path(), &["list"], &[], "");
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(ran.out, "srv::nova  http://dois.test/?token=…  vivo  (aba 2 de 2)\nsrv::velha  http://tres.test  vivo\n\
        srv::morta  http://quatro.test  MORTO (reabra com: hangar-preview open http://quatro.test)\n");
}

#[cfg(target_os = "linux")]
#[test]
fn a_dead_app_pid_is_refused_as_the_app_not_running() {
    let home = home_with_app(1);
    std::fs::write(nav(home.path()).join("_srv.json"), json!({"porta": 1, "token": "x", "pid": 999_999_999}).to_string()).unwrap();
    let ran = cli(home.path(), &["url", "--sessao", "sessaoteste"], &[], "");
    assert_eq!(ran.code, 1);
    assert!(ran.err.contains("nao esta rodando nesta maquina"), "{}", ran.err);
}

#[test]
fn shot_with_max_and_no_path_writes_to_the_default_place() {
    let app = serve(|_, body| (200, format!("ok: shot {}", body["args"][0].as_str().unwrap())));
    let home = home_with_app(app.port);
    let ran = cli(home.path(), &["shot", "--max", "1568", "--sessao", "sessaoteste"], &[], "");
    assert_eq!(ran.code, 0, "{}", ran.err);
    let written = PathBuf::from(ran.out.trim().strip_prefix("ok: shot ").unwrap());
    assert_eq!(written.parent().unwrap(), home.path().join(".hangar/nav/shots/sessaoteste"));
    assert!(written.parent().unwrap().is_dir());
    assert_eq!(app.bodies()[0]["args"].as_array().unwrap()[1..], [json!("--max"), json!("1568")]);
    assert!(!home.path().join("--max").exists());
}

#[cfg(unix)]
#[test]
fn shot_and_upload_paths_resolve_against_the_caller() {
    let app = serve(|_, _| (200, "ok".into()));
    let home = home_with_app(app.port);
    let mut inv = invocation(home.path(), &["shot", "sub/../a.png", "--sessao", "sessaoteste"], &[]);
    inv.cwd = PathBuf::from("/agente");
    let host = FakeHost::default();
    assert_eq!(run_with(&inv, &host, "").code, 0);
    for (args, expected) in [
        (vec!["upload", "@e1", "a.txt", "b/c.txt"], json!(["@e1", "/agente/a.txt", "/agente/b/c.txt"])),
        (vec!["upload", "doc.pdf"], json!(["/agente/doc.pdf"])),
        (vec!["upload", "css=input", "~/x.pdf"], json!(["css=input", "~/x.pdf"])),
        (vec!["upload", "/tmp/a.pdf", "b.pdf"], json!(["/tmp/a.pdf", "/agente/b.pdf"])),
        (vec!["upload", "Anexar", "b.pdf"], json!(["Anexar", "/agente/b.pdf"])),
    ] {
        inv.args = args.iter().chain(SESSION.iter()).map(|a| (*a).to_owned()).collect();
        assert_eq!(run_with(&inv, &host, "").code, 0);
        assert_eq!(app.bodies().last().unwrap()["args"], expected, "{args:?}");
    }
    assert_eq!(app.bodies()[0]["args"], json!(["/agente/a.png"]));
}

#[test]
fn cdp_and_target_go_to_the_local_app_without_a_session() {
    let app = serve(|_, _| (200, r#"ok: "http://app.local/agenda""#.into()));
    let home = tempfile::tempdir().unwrap();
    std::fs::write(nav(home.path()).join("_srv.json"), json!({"pid": std::process::id(), "porta": app.port, "token": "tok"}).to_string()).unwrap();
    let ran = cli(home.path(), &["--cdp", "http://127.0.0.1:9222", "--alvo", "/agenda", "url"], &[], "");
    assert_eq!((ran.code, ran.out.as_str()), (0, "ok: \"http://app.local/agenda\"\n"), "{}", ran.err);
    assert_eq!(app.bodies()[0], json!({"cdp": "http://127.0.0.1:9222", "alvo": "/agenda", "verbo": "url", "args": [], "changes": true}));
    assert_eq!(app.seen.lock().unwrap()[0].1.as_deref(), Some("Bearer tok"));
    let ran = cli(home.path(), &["snapshot"], &[("HANGAR_PREVIEW_CDP", "http://127.0.0.1:9222")], "");
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(app.bodies()[1], json!({"cdp": "http://127.0.0.1:9222", "verbo": "snapshot", "args": [], "changes": true}));
}

#[test]
fn open_with_cdp_and_target_alone_are_refused() {
    let home = tempfile::tempdir().unwrap();
    assert!(cli(home.path(), &["--cdp", "http://127.0.0.1:9222", "open", "x"], &[], "").err.contains("open nao vale com --cdp"));
    assert!(cli(home.path(), &["--alvo", "/x", "url"], &[], "").err.contains("--alvo só vale com --cdp"));
    let ran = cli(home.path(), &["--cdp", "http://127.0.0.1:9222", "url"], &[], "");
    assert_eq!(ran.code, 1);
    assert!(ran.err.contains("erro: --cdp roda dentro do app desktop"), "{}", ran.err);
}

#[cfg(target_os = "linux")]
#[test]
fn a_headless_session_finds_its_browser_by_the_sidecar_key() {
    let home = tempfile::tempdir().unwrap();
    let sessions = home.path().join(".hangar/codex-sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    std::fs::write(sessions.join("cx.json"), json!({"name": "cx-sem-terminal", "provider": "codex", "headless": true, "key": "chave-cx"}).to_string()).unwrap();
    let dir = nav(home.path());
    std::fs::write(dir.join("cx.json"), json!({"chave": "cx-sem-terminal", "url": "http://localhost:3000"}).to_string()).unwrap();
    std::fs::write(dir.join("_srv.json"), json!({"pid": 999_999_999, "porta": 1, "token": "teste"}).to_string()).unwrap();
    let ran = cli(home.path(), &["url"], &[("HANGAR_CANO_KEY", "chave-cx")], "");
    assert_eq!(ran.code, 1);
    assert!(ran.err.contains("app desktop do Hangar nao esta rodando"), "{}", ran.err);
    assert!(!ran.err.contains("identificar esta sessão"), "{}", ran.err);
}

#[test]
fn the_attached_human_client_names_the_session() {
    let app = serve(|_, _| (200, "ok".into()));
    let home = home_with_app(app.port);
    let host = FakeHost { clients: Some("1\tobservada\n0\tsessaoteste\n".into()), ..FakeHost::default() };
    let ran = run_with(&invocation(home.path(), &["url"], &[("TMUX", "/tmp/tmux,1,0")]), &host, "");
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(app.bodies()[0]["chave"], json!("srv::sessaoteste"));
}

/// O servidor desta máquina: `answer(verbo)` dá status e corpo da `browser-cmd`.
fn host_case(record: Value, answer: impl Fn(&str) -> (u16, String) + Send + Sync + 'static) -> (Fake, tempfile::TempDir, Ran) {
    let server = serve(move |_, body| answer(body["verbo"].as_str().unwrap_or_default()));
    let home = tempfile::tempdir().unwrap();
    let dir = nav(home.path());
    std::fs::create_dir_all(home.path().join(".hangar/config")).unwrap();
    std::fs::write(home.path().join(".hangar/config/.env"), "CP_AUTH_TOKEN=teste\n").unwrap();
    std::fs::write(dir.join("_srv.json"), record.to_string()).unwrap();
    // O caído deixou o sidecar e o foco dele, mais novos que qualquer hora de lá.
    std::fs::write(dir.join("srv-sessaoteste.json"), json!({"chave": "srv::sessaoteste", "url": "http://localhost:3000/"}).to_string()).unwrap();
    std::fs::write(dir.join("_focus.json"), json!({"sessaoteste": 1_000_000_000_000_u64}).to_string()).unwrap();
    let port = server.port.to_string();
    let ran = cli(home.path(), &["url", "--sessao", "sessaoteste"], &[("PORT", port.as_str())], "");
    (server, home, ran)
}

const NONE: &str = r#"{"detail":{"code":"browser_host_none","msg":"nenhum app","params":{}}}"#;

#[cfg(target_os = "linux")]
#[test]
fn a_dead_local_app_and_another_attached_one_sends_the_verb_there() {
    let dead = json!({"pid": 999_999_999, "porta": 1, "token": "x"});
    let (server, _home, ran) = host_case(dead, |verb| (200, if verb == "host" { "ok: host 0".into() } else { r#"ok: "http://localhost:3000/""#.into() }));
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert!(ran.out.contains("http://localhost:3000/"));
    assert!(ran.err.contains("usando o navegador do app desktop de outra máquina"));
    assert_eq!(server.verbs(), ["host", "url"]);
    assert_eq!(server.seen.lock().unwrap()[1].1.as_deref(), Some("Bearer teste"));
}

#[cfg(target_os = "linux")]
#[test]
fn a_dead_local_app_with_nobody_or_a_detached_app_elsewhere_says_it_restarts() {
    let dead = || json!({"pid": 999_999_999, "porta": 1, "token": "x"});
    let future = format!("ok: host {} detached", 4_000_000_000_000_u64);
    for host in [None, Some("ok: host 1 detached".to_owned()), Some(future)] {
        let (server, _home, ran) = host_case(dead(), move |verb| match (&host, verb) {
            (Some(text), "host") => (200, text.clone()),
            _ => (409, NONE.into()),
        });
        assert_eq!(ran.code, 1);
        assert!(ran.err.contains("reiniciando"), "{}", ran.err);
        assert_eq!(server.verbs(), ["host"], "nada vai ao app que desligou");
    }
}

#[test]
fn a_registration_without_pid_keeps_the_verb_here() {
    let (server, _home, ran) = host_case(json!({"porta": 1, "token": "x"}),
        |verb| (200, if verb == "host" { "ok: host 0".into() } else { "ok".into() }));
    assert_ne!(ran.code, 0);
    assert!(!ran.err.contains("outra máquina"), "{}", ran.err);
    assert!(!ran.err.contains("nao esta rodando nesta maquina") && !ran.err.contains("estava reiniciando"), "{}", ran.err);
    assert_eq!(server.verbs(), ["host"]);
}

#[test]
fn objetivo_and_confere_go_to_node_with_the_same_arguments_and_exit_code() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("scripts")).unwrap();
    std::fs::write(root.path().join("scripts/hangar-preview-jev.cjs"), "").unwrap();
    let host = FakeHost::default();
    let mut inv = invocation(root.path(), &["confere", "a lista mostra o item", "--sessao", "s"], &[]);
    inv.root = Some(root.path().to_owned());
    assert_eq!(run_with(&inv, &host, "").code, 3);
    let calls = host.node.lock().unwrap();
    assert_eq!(calls[0].0, root.path().join("scripts/hangar-preview-jev.cjs"));
    assert_eq!(calls[0].1, ["confere", "a lista mostra o item", "--sessao", "s"]);
    drop(calls);
    inv.root = None;
    let ran = run_with(&inv, &host, "");
    assert_eq!(ran.code, 1);
    assert!(ran.err.contains("--root"));
}

#[test]
fn help_prints_the_usage_and_unknown_verbs_are_refused() {
    let home = tempfile::tempdir().unwrap();
    let ran = cli(home.path(), &[], &[], "");
    assert_eq!((ran.code, ran.out.as_str()), (0, hangar_preview::HELP));
    assert_eq!(cli(home.path(), &["--help"], &[], "").out, hangar_preview::HELP);
    let ran = cli(home.path(), &["tab-list"], &[], "");
    assert_eq!(ran.code, 1);
    assert!(ran.err.starts_with("hangar-preview: comando desconhecido: tab-list"), "{}", ran.err);
}
