//! Servidor da lista do dono com sessões Claude de mentira, para os testes das rotas e do acordar
//! por arquivo. O multiplexador é um script que conta as chamadas e recusa enquanto existir `fail`.
#![allow(dead_code)]
use crate::fake::{self, OWNER, client, config, next_named, sse, Events};
use hangar_server::list::bridge::{ListBridge, ListEnv, parse_dirs};
use hangar_server::list::facts::FactsClient;
use hangar_server::list::mux::Mux;
use hangar_server::routes::{AppState, router};
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

pub fn now() -> f64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64() }

struct FixtureProcesses;
impl hangar_server::list::procs::ProcessView for FixtureProcesses {
    fn children(&self,_age: Duration) -> std::io::Result<Arc<hangar_server::list::procs::ChildrenMap>> {Ok(Arc::default())}
    fn argv(&self,_pid: i64) -> Vec<String> {Vec::new()}
    fn cwd(&self,_pid: i64) -> Option<std::path::PathBuf> {None}
    fn env_var(&self,_pid: i64,_name: &str) -> std::io::Result<Option<std::ffi::OsString>> {Ok(None)}
    fn start_time(&self,_pid: i64) -> Option<f64> {None}
    fn fds(&self,_pid: i64) -> Vec<std::path::PathBuf> {Vec::new()}
}

/// `n` sessões Claude paradas (`s0`..), marcador `idle`, pane pronto; `fail` presente = recusa,
/// `slow` presente = o `list-panes` demora 0,8 s.
pub fn sessions(root: &Path, n: usize) -> std::path::PathBuf {
    let home = root.join("home");
    let mut panes = String::new();
    for i in 0..n {
        let cwd = root.join(format!("w{i}"));
        let sid = format!("00000000-0000-0000-0000-{i:012}");
        let proj = home.join(".claude/projects").join(hangar_workspace::worktrees::sanitize_cwd(cwd.to_str().unwrap()));
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::create_dir_all(&cwd).unwrap();
        std::fs::write(proj.join(format!("{sid}.jsonl")), fake::claude_line(0)).unwrap();
        std::fs::create_dir_all(home.join(".claude/.hangar-state")).unwrap();
        std::fs::write(home.join(format!(".claude/.hangar-state/{sid}.json")), format!(r#"{{"state":"idle","ts":{}}}"#, now() + 60.0)).unwrap();
        panes.push_str(&format!("s{i}\\t1\\t\\t{}\\t%%{i}\\t\\t\\t\\t0\\t0\\n", cwd.display()));
    }
    let script = root.join("tmux");
    crate::write_executable(&script, format!(
        // `kill-session` derruba de fato: o `has-session` seguinte não acha mais o nome.
        "#!/bin/sh\necho \"$1\" >> '{log}'\n[ -e '{fail}' ] && exit 2\n[ \"$1\" = kill-session ] && {{ echo \"${{3#=}}\" >> '{killed}'; exit 0; }}\n[ \"$1\" = has-session ] && grep -qx -- \"${{3#=}}\" '{killed}' 2>/dev/null && exit 1\n[ \"$1\" = list-panes ] || {{ printf '● pronto\\n❯\\n'; exit 0; }}\n[ -e '{slow}' ] && sleep 0.8\nprintf '{panes}'\n",
        log = root.join("calls.log").display(), fail = root.join("fail").display(), slow = root.join("slow").display(), killed = root.join("killed").display()));
    script
}

pub fn calls(root: &Path, sub: &str) -> usize {
    std::fs::read_to_string(root.join("calls.log")).unwrap_or_default().lines().filter(|l| *l == sub).count()
}

/// `private`: a porta privada do mesmo estado, a das pontes que o Python chama.
pub struct Server { pub addr: SocketAddr, pub python: Arc<fake::Fake>, pub list: Arc<ListBridge>,
    pub hub: Arc<hangar_server::list::hub::ListHub>, pub devices: Arc<hangar_server::connect::devices::Store> }

pub async fn server(root: &Path, n: usize) -> Server { server_trusting(root, n, "").await }

/// `trusted`: vizinhos cujo `X-Forwarded-For` vale (o Python na frente, como a porta do Connect).
pub async fn server_trusting(root: &Path, n: usize, trusted: &str) -> Server {
    let script = sessions(root, n);
    let home = root.join("home");
    let dirs = parse_dirs(&json!({"home": home, "claude": home.join(".claude"), "codex_home": home.join(".codex"),
        "pi_sessions": home.join(".pi/agent/sessions"), "omp_config": home.join(".omp"),
        "omp_agent": home.join(".omp/agent"), "kimi_home": home.join(".kimi-code")}).to_string());
    let (python, _) = fake::spawn_fake().await;
    let mut state = AppState::new(config(trusted));
    state.diag = python.bind_diary(state.diag.clone());
    // Nunca o `~/.hangar` de quem roda os testes.
    state.devices = Arc::new(hangar_server::devices::Registry::new(home.join(".hangar/devices.json")));
    let devices = Arc::new(hangar_server::connect::devices::Store::new(home.join(".hangar/connect"), None));
    state.connect_devices = devices.clone();
    let list = Arc::new(ListBridge::new(ListEnv { mux: Mux::with_program(&script, Duration::from_secs(5)),
        // Os PIDs dos panes são sintéticos; descendentes do PID 1 real pertencem a outros testes.
        capture_program: script.into_os_string(), procs: Arc::new(FixtureProcesses), dirs },
        { let facts = FactsClient::new(); python.bind_diary(facts.diag.clone()); facts }));
    // Estes testes provam quem produz o problema da linha; o prazo do portão tem teste próprio.
    list.set_problem_hold(Duration::ZERO);
    // Como a subida do servidor: a lista lê a pergunta segurada do plugin pelo registro.
    list.set_plugin_runtime(Arc::new(hangar_server::runtime::gateway::RuntimeRegistry::new("instance-test".into())
        .with_plugin(state.plugin.clone()).with_diagnostics(python.diagnostics())));
    state.list = list.clone();
    state.side.locate = Arc::new(hangar_server::locate::ListLocate { list: list.clone() });
    let state = Arc::new(state);
    let hub = state.hub.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = router(state).into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Server { addr, python, list, hub, devices }
}

pub async fn get(addr: SocketAddr, token: &str) -> (u16, Value) {
    let resp = client().get(format!("http://{addr}/api/sessions")).bearer_auth(token).send().await.unwrap();
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

pub async fn open(addr: SocketAddr) -> Events {
    let resp = client().get(format!("http://{addr}/api/sessions/events?token={OWNER}")).send().await.unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.headers()["cache-control"], "no-store");
    sse(resp)
}

pub fn names(v: &Value) -> Vec<&str> { v.as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap()).collect() }


fn marker(root: &Path, i: usize, state: &str) -> (std::path::PathBuf, String) {
    let sid = format!("00000000-0000-0000-0000-{i:012}");
    (root.join(format!("home/.claude/.hangar-state/{sid}.json")), format!(r#"{{"state":"{state}","ts":{}}}"#, now() + 60.0))
}

pub fn write_marker(root: &Path, i: usize, state: &str) {
    let (path, body) = marker(root, i, state);
    // Escrita atômica para o watcher não acordar sobre arquivo truncado a meio caminho.
    hangar_core::fs::atomic_write(&path, body.as_bytes()).unwrap();
}

/// Marcadores `0..n` numa rajada de verdade: grava todos os temporários e só então renomeia. Com o
/// `fsync` de cada `atomic_write`, disco lento espalhava a rajada por várias janelas do observador.
pub fn write_markers(root: &Path, n: usize, state: &str) {
    let staged: Vec<_> = (0..n).map(|i| {
        let (path, body) = marker(root, i, state);
        let temp = path.with_extension("tmp");
        std::fs::write(&temp, body).unwrap();
        (temp, path)
    }).collect();
    for (temp, path) in staged {
        std::fs::rename(temp, path).unwrap();
    }
}

/// Próximo `sessions` em que a sessão `i` está em `state`, e quanto demorou desde `since`.
pub async fn until_state(es: &mut Events, i: usize, state: &str, since: std::time::Instant) -> (Value, Duration) {
    loop {
        let rows: Value = serde_json::from_str(&next_named(es, "sessions").await.data).unwrap();
        if rows.as_array().unwrap().iter().any(|r| r["name"] == format!("s{i}") && r["state"] == state) {
            return (rows, since.elapsed());
        }
    }
}

