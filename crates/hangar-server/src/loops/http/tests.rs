use super::*;
use std::collections::BTreeMap;
use std::sync::Mutex;

struct Fake {
    store: Store,
    rows: Vec<SessionRow>,
    automations: bool,
    config: Option<Arc<AppState>>,
    branch: Option<String>,
    queued: Mutex<BTreeMap<String, Vec<Value>>>,
    pushed: Mutex<Vec<Value>>,
}

impl Backend for Fake {
    fn store(&self) -> Store { self.store.clone() }
    fn now(&self) -> f64 { 1000.0 }
    fn automations(&self) -> Result<bool, &'static str> { self.config.as_ref().map_or(Ok(self.automations), |state| super::super::automations(state)) }
    fn row<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Option<SessionRow>, Reply>> {
        Box::pin(async move { Ok(self.rows.iter().find(|r| r.name == name).cloned()) })
    }
    fn current_row<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Option<SessionRow>, Reply>> { self.row(name) }
    fn exists<'a>(&'a self, name: &'a str) -> BoxFuture<'a, bool> { Box::pin(async move { self.rows.iter().any(|r| r.name == name) }) }
    fn branch(&self, _row: &SessionRow) -> Option<String> { self.branch.clone() }
    fn append<'a>(&'a self, name: &'a str, text: &'a str) -> BoxFuture<'a, Result<String, (String, String)>> {
        Box::pin(async move {
            let mut q = self.queued.lock().unwrap();
            let rows = q.entry(name.to_owned()).or_default();
            let id = format!("q-{name}-{}", rows.len());
            rows.push(json!({"id": id, "text": text, "delivered": false}));
            Ok(id)
        })
    }
    fn drain<'a>(&'a self, _name: &'a str) -> BoxFuture<'a, ()> { Box::pin(async {}) }
    fn notify(&self, name: &str, status: &str, reason: &str) {
        self.pushed.lock().unwrap().push(json!([name, crate::push::send::Notice::Loop { status: status.into(), reason: reason.into() }.body("pt")]));
    }
    fn refine<'a>(&'a self, _goal: &'a str, _check: Option<&'a str>) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async { Err("não chamado".into()) })
    }
}

fn row(v: Value) -> SessionRow { serde_json::from_value(v).unwrap() }

#[test]
fn message_source_loop_owner_requires_proof_for_legacy_clients() {
    use hangar_telemetry::events::MessageSource;
    assert!(!loop_owner(Some(MessageSource::Unknown), || false));
    assert!(loop_owner(Some(MessageSource::Unknown), || true));
    assert!(!loop_owner(None, || true));
    assert!(loop_owner(Some(MessageSource::Person), || false));
}

#[tokio::test]
async fn message_source_automation_loop_counts_goal_and_retry_without_exposing_owner() {
    use hangar_telemetry::events::{Event, MessageSource};
    let home = tempfile::tempdir().unwrap();
    let st = crate::telemetry_hooks::test_state(home.path(), true);
    let fake = Fake {
        store: Store::new(home.path()),
        rows: vec![row(json!({"name":"s","provider":"claude","headless":true,"jsonl":"s.jsonl"}))],
        automations: true, config: None, branch: None, queued: Mutex::default(), pushed: Mutex::default(),
    };
    let source = MessageContext::authorized(&st, MessageSource::Person);
    let goal = br#"{"goal":"[de: outra] oi"}"#;
    let (status, body) = source.scope(handle_request(&fake, "s", Op::Create, goal, Some(&st))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["loop"].get("owner_initiated").is_none());
    let mut saved = fake.store.get("s").unwrap();
    assert_eq!(saved["owner_initiated"], true);
    saved.insert("status".into(), json!("done_claimed"));
    fake.store.set("s", &saved).unwrap();
    let (status, body) = source.scope(handle_request(&fake, "s", Op::Resolve, br#"{"accept":false}"#, Some(&st))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["loop"].get("owner_initiated").is_none());
    let (status, _) = source.scope(handle_request(&fake, "s", Op::Create, goal, Some(&st))).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(fake.queued.lock().unwrap()["s"].len(), 2);
    let mut sent = crate::telemetry_hooks::counted(st.counting().unwrap(), Event::MessageSent, "sent_by");
    sent.sort();
    assert_eq!(sent, [("hangar".into(), 1), ("person".into(), 1)]);
}

#[tokio::test]
async fn routes_match_the_python() {
    for c in crate::loops::tests::golden()["routes"].as_array().unwrap() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake {
            store: Store::new(dir.path()),
            rows: vec![
                row(json!({"name": "cc", "cwd": "/repo", "jsonl": "/repo/t.jsonl", "git_cwd": "/repo-feat", "provider": "claude"})),
                row(json!({"name": "cx", "cwd": "/repo", "jsonl": "/repo/x.jsonl", "provider": "codex"})),
                row(json!({"name": "b", "cwd": "/b", "jsonl": "/b/t.jsonl", "provider": "claude"})),
            ],
            automations: c["automations"].as_bool().unwrap(), config: None,
            branch: c["branch"].as_str().map(str::to_owned),
            queued: Mutex::default(), pushed: Mutex::default(),
        };
        let path = c["path"].as_str().unwrap();
        let (name, op) = op(&Method::from_bytes(c["method"].as_str().unwrap().as_bytes()).unwrap(), path).unwrap();
        if let Some(initial) = c["initial"].as_object() { fake.store.set(&name, initial).unwrap(); }
        let body = if c["body"].is_null() { Vec::new() } else { serde_json::to_vec(&c["body"]).unwrap() };
        let (status, resp) = handle_request(&fake, &name, op, &body, None).await;
        let label = c["label"].as_str().unwrap();
        assert_eq!(status.as_u16() as u64, c["status"].as_u64().unwrap(), "{label}: {resp}");
        // Esta captura histórica só conserva o status; os erros integrais têm corpus próprio.
        if status != StatusCode::UNPROCESSABLE_ENTITY { assert_eq!(resp, c["response"], "{label}"); }
        assert_eq!(Value::Array(fake.pushed.lock().unwrap().clone()), c["pushed"], "{label}");
        assert_eq!(json!(*fake.queued.lock().unwrap()), c["queued"], "{label}");
        assert_eq!(fake.store.get(&name).map(Value::Object).unwrap_or(Value::Null), c["loop_after"], "{label}");
        assert_eq!(fake.store.chain(&name).map(Value::Object).unwrap_or(Value::Null), c["chain_after"], "{label}");
    }
}

#[test]
fn suggestions_match_the_python() {
    for c in crate::loops::tests::golden()["suggestions"].as_array().unwrap() {
        let dir = tempfile::tempdir().unwrap();
        for (file, body) in c["files"].as_object().unwrap() { std::fs::write(dir.path().join(file), body.as_str().unwrap()).unwrap(); }
        let got = suggest_checks(dir.path());
        // `package.json` que é lista derrubava a rota no Python (500); aqui só não sugere npm.
        if c["suggestions"].get("raises").is_some() { assert!(got.is_empty(), "{c}"); continue; }
        assert_eq!(json!(got), c["suggestions"], "{c}");
    }
}

#[test]
fn op_reads_the_routes_and_the_escaped_name() {
    assert_eq!(op(&Method::PUT, "/api/sessions/a%20b/then"), Some(("a b".into(), Op::ThenSet)));
    assert_eq!(op(&Method::POST, "/api/sessions/s/loop/resolve"), Some(("s".into(), Op::Resolve)));
    assert_eq!(op(&Method::GET, "/api/sessions/s/loop"), Some(("s".into(), Op::Get)));
    assert_eq!(op(&Method::GET, "/api/sessions/s/then"), None);
    assert_eq!(op(&Method::POST, "/api/sessions//loop"), None);
    assert_eq!(op(&Method::POST, "/api/sessions/s/loop/x"), None);
    assert_eq!(op(&Method::DELETE, "/api/sessions/s/loop"), Some(("s".into(), Op::Stop)));
}

/// B3: a trava de branch lê a worktree onde o agente trabalha, na criação e em cada volta.
#[test]
fn branch_reads_the_agent_worktree() {
    let dir = tempfile::tempdir().unwrap();
    let (main, feat) = (dir.path().join("repo"), dir.path().join("repo-feat"));
    std::fs::create_dir_all(main.join(".git")).unwrap();
    std::fs::write(main.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::create_dir_all(main.join(".git/worktrees/feat")).unwrap();
    std::fs::write(main.join(".git/worktrees/feat/HEAD"), "ref: refs/heads/feat\n").unwrap();
    std::fs::create_dir_all(feat.join("sub")).unwrap();
    std::fs::write(feat.join(".git"), format!("gitdir: {}\n", main.join(".git/worktrees/feat").display())).unwrap();
    let r = row(json!({"name": "s", "cwd": main, "git_cwd": feat.join("sub"), "provider": "claude"}));
    assert_eq!(crate::loops::branch(&r).as_deref(), Some("feat"));
    let r = row(json!({"name": "s", "cwd": main.join("x"), "provider": "claude"}));
    assert_eq!(crate::loops::branch(&r).as_deref(), Some("main"));
}

#[tokio::test]
async fn guest_loop_invalid_config_refuses_create_and_refine_without_effects() {
    for op in [Op::Create, Op::Refine] {
        let home = tempfile::tempdir().unwrap();
        let fake = Fake {store:Store::new(home.path()),rows:vec![row(json!({"name":"s","provider":"claude"}))],automations:true,
            config:Some(crate::loops::tests::invalid_config_state(home.path())),branch:None,queued:Mutex::default(),pushed:Mutex::default()};
        let (status, body) = handle_request(&fake,"s",op,br#"{"goal":"g"}"#,None).await;
        assert_eq!(status,StatusCode::SERVICE_UNAVAILABLE,"D52 {op:?}: {body}");
        assert_eq!(body["detail"]["code"],"loop_config_invalid");
        assert!(fake.queued.lock().unwrap().is_empty());
        assert!(fake.pushed.lock().unwrap().is_empty());
        assert!(fake.store.get("s").is_none());
    }
}

#[cfg(unix)]
#[tokio::test]
async fn guest_loop_http_reuses_the_pass_while_rename_waits() {
    use crate::runtime::gateway::RuntimeRegistry;
    use std::time::Duration;
    let home = tempfile::tempdir().unwrap();
    let st = super::super::tests::invalid_config_state(home.path());
    let runtime = Arc::new(RuntimeRegistry::new("fixture".into()));
    let program = home.path().join("mux");
    std::fs::write(&program, "#!/bin/sh\nexit 0\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
    runtime.bind_watcher(Arc::new(crate::runtime::codex_terminal::Watcher::new(crate::runtime::codex_terminal::WatchConfig {
        home: home.path().to_owned(), queue_dir: home.path().join("queue"),
        mux: crate::list::mux::Mux::with_program(&program, Duration::from_secs(1)), mux_program: program.into_os_string(),
    }).with_scope_probe(Vec::new)));
    let gates = runtime.ingress().clone();
    assert!(st.state.runtime.set(runtime).is_ok());
    let pass = gates.enter("s", Duration::ZERO).await.unwrap();
    let live = Live { st, pass: Some(&pass), guest: false };
    let close_gates = gates.clone();
    let closing = tokio::spawn(async move { close_gates.close("s", Duration::from_secs(3)).await });
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if gates.enter("s", Duration::ZERO).await.is_err() { break; }
            tokio::task::yield_now().await;
        }
    }).await.unwrap();
    assert!(!closing.is_finished());
    let result = tokio::time::timeout(Duration::from_secs(1), live.append("s", "objetivo")).await;
    assert!(result.is_ok(), "D59: envio HTTP não pode adquirir novamente o ingresso enquanto o rename espera");
    assert_eq!(result.unwrap().unwrap_err().0, "runtime_binding");
    tokio::time::timeout(Duration::from_secs(1), live.drain("s")).await.unwrap();
    drop(live);
    drop(pass);
    closing.await.unwrap().unwrap();
    gates.open("s");
}
