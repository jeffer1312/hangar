//! Aviso de grupo pelo mesmo caminho do `/input` (`deliver_text`), texto do protocolo e fatos da
//! orquestração lidos no cofre isolado.
use crate::fake;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use fake::*;
use hangar_server::groups::text::{ContractLine, Kind, TextArgs, protocol_text};
use hangar_server::groups::orq::{OrqVault, is_orchestrator};
use hangar_server::groups::service::{OrqFacts, OrqPhase, PromoteError};
use hangar_server::routes::AppState;
use hangar_server::runtime::gateway::RuntimeRegistry;
use hangar_server::runtime::protocol::{CanoBinding, RuntimeTarget};
use hangar_server::runtime::terminal::TerminalTarget;
use hangar_server::session_write::input::deliver_text;
use hangar_server::terminal_input::TerminalBinding;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// Cano Claude falso que confirma toda entrada como escrita.
async fn cano() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else { return };
            tokio::spawn(async move {
                let (read, mut write) = tokio::io::split(stream);
                let mut reader = BufReader::new(read);
                let mut header = String::new();
                if reader.read_line(&mut header).await.is_err() || header != "secret-test\n" { return; }
                let snapshot = json!({"type":"cano_snapshot","versao":2,"pid":42,"init":null,"aberto":false,
                    "pendentes":[],"ultimo_result":null,"rate_limit":null,"stderr_tail":[],"saiu":null,"inflight":{}});
                write.write_all(format!("{snapshot}\n").as_bytes()).await.unwrap();
                loop {
                    let mut raw = String::new();
                    if reader.read_line(&mut raw).await.unwrap_or(0) == 0 { return; }
                    let envelope: Value = serde_json::from_str(&raw).unwrap();
                    let ack = json!({"type":"cano_input_ack","operation_id":envelope["operation_id"],"outcome":"written"});
                    let _ = write.write_all(format!("{ack}\n").as_bytes()).await;
                }
            });
        }
    });
    format!("tcp:{address}")
}

async fn registry() -> Arc<RuntimeRegistry> {
    Arc::new(RuntimeRegistry::new("instance-test".into()).with_processes(Arc::new(crate::runtime_open::RecipeProcesses("sid-1"))))
}

async fn open_headless(registry: &RuntimeRegistry, dir: &Path, name: &str) {
    registry.open(RuntimeTarget { key: format!("k-{name}"), generation: 1, name: name.into(), provider: "claude".into(),
        metadata: json!({"name": name, "headless": true, "session_id": "sid-1", "initialized": true}),
        binding: CanoBinding { pid: 42, escuta: cano().await, token: "secret-test".into(), versao: 2 },
        lease_path: dir.join(format!("{name}.lock")), state_path: dir.join(format!("{name}.queue-state.json")),
        projection_dir: dir.join(format!("{name}-projection")), transcript: dir.join(format!("{name}.jsonl")), created: 0.0 }).await.unwrap();
}

/// Cano Codex falso: confirma cada escrita, responde cada pedido (o `turn/start` abre o turno) e anota
/// o método de cada um.
async fn codex_cano(methods: Arc<std::sync::Mutex<Vec<String>>>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let Ok((stream, _)) = listener.accept().await else { return };
        let mut reader = BufReader::new(stream);
        let mut header = String::new();
        if reader.read_line(&mut header).await.is_err() || header != "secret-test\n" { return; }
        let snapshot = json!({"type":"cano_snapshot","versao":2,"pid":42,"init":null,"aberto":false,
            "pendentes":[],"ultimo_result":null,"rate_limit":null,"stderr_tail":[],"saiu":null,"inflight":{}});
        reader.get_mut().write_all(format!("{snapshot}\n").as_bytes()).await.unwrap();
        loop {
            let mut raw = String::new();
            if reader.read_line(&mut raw).await.unwrap_or(0) == 0 { return; }
            let envelope: Value = serde_json::from_str(&raw).unwrap();
            let ack = json!({"type":"cano_input_ack","operation_id":envelope["operation_id"],"outcome":"written"});
            reader.get_mut().write_all(format!("{ack}\n").as_bytes()).await.unwrap();
            let frame: Value = serde_json::from_str(envelope["frame"].as_str().unwrap_or("{}")).unwrap();
            methods.lock().unwrap().push(frame["method"].as_str().unwrap_or("").to_owned());
            if frame["id"].is_null() { continue; }
            let result = match frame["method"].as_str() {
                Some("turn/start") => json!({"turn":{"id":"turn-1","status":"inProgress"}}),
                Some("thread/goal/get") => json!({"goal":null}),
                Some("thread/read") => json!({"thread":{"id":"thread-1","cwd":"/projeto","status":{"type":"idle"},"model":"gpt-6"}}),
                _ => json!({"data":[]}),
            };
            let out = json!({"type":"cano_output","frame":json!({"id":frame["id"],"result":result}).to_string()});
            reader.get_mut().write_all(format!("{out}\n").as_bytes()).await.unwrap();
        }
    });
    format!("tcp:{address}")
}

pub(crate) async fn open_codex_headless(registry: &RuntimeRegistry, dir: &Path, name: &str, methods: Arc<std::sync::Mutex<Vec<String>>>) {
    registry.open(codex_target(dir, name, methods).await).await.unwrap();
}

async fn codex_target(dir: &Path, name: &str, methods: Arc<std::sync::Mutex<Vec<String>>>) -> RuntimeTarget {
    RuntimeTarget { key: format!("k-{name}"), generation: 1, name: name.into(), provider: "codex".into(),
        metadata: json!({"name": name, "headless": true, "thread_id": "thread-1", "initialized": true, "ready": true}),
        binding: CanoBinding { pid: 42, escuta: codex_cano(methods).await, token: "secret-test".into(), versao: 2 },
        lease_path: dir.join(format!("{name}.lock")), state_path: dir.join(format!("{name}.queue-state.json")),
        projection_dir: dir.join(format!("{name}-projection")), transcript: dir.join(format!("{name}.jsonl")), created: 0.0 }
}

/// Entrada com terminal sobre um tmux falso que aceita tudo e anota cada chamada.
#[cfg(unix)]
async fn open_terminal(registry: &RuntimeRegistry, dir: &Path, name: &str) {
    
    let (script, log) = (dir.join("tmux"), dir.join("tmux.log"));
    crate::write_executable(&script, format!(
        "#!/bin/sh\nif [ \"$1\" = display-message ]; then printf '{name}\\t%%1\\t1\\n'; exit 0; fi\necho \"$@\" >> '{}'\n", log.display()));
    let (state_path, projection_dir) = (dir.join(format!("{name}.state")), dir.join(format!("{name}.projection")));
    let binding = TerminalBinding { name: name.into(), pane: "%1".into(), conversation: "sid".into(), generation: 1, created: 1,
        mux_argv: vec![script.to_str().unwrap().to_owned()], windows: false, clipboard_lock_path: None };
    let transcript = dir.join(format!("{name}.jsonl"));
    std::fs::write(&transcript, "").unwrap();
    registry.open_terminal(TerminalTarget { key: format!("k-{name}"), generation: 1, name: name.into(), binding,
        lease_path: dir.join(format!("{name}.lease")), state_path, projection_dir, transcript, created: 0.0, plugin_key: None,
        metadata: hangar_server::terminal_facts::TerminalMetadata { config_dir:dir.into(),agent_pid:std::process::id(),agent_birth:hangar_server::terminal_facts::agent_birth(std::process::id()).unwrap(),legacy_import_after:None,fingerprint:"fixture".into(),origin:"uds:fixture".into() } }).await.unwrap();
    let target = registry.writable(name).await.unwrap();
    assert!(target.terminal && target.healthy, "entrada de terminal saudável");
}

async fn state(registry: Option<Arc<RuntimeRegistry>>, wait: Duration) -> AppState {
    let mut state = AppState::new(config("127.0.0.1"));
    state.write_gate_wait = wait;
    if let Some(registry) = registry { assert!(state.state.runtime.set(registry).is_ok()); }
    state
}

#[tokio::test]
async fn notice_to_a_headless_claude_session_goes_through_rust() {
    let (dir, registry) = (tempfile::tempdir().unwrap(), registry().await);
    open_headless(&registry, dir.path(), "s").await;
    let st = state(Some(registry), Duration::from_secs(5)).await;
    assert_eq!(deliver_text(&st, "s", "aviso").await, Ok(()));
}

#[cfg(unix)]
#[tokio::test]
async fn notice_to_a_claude_terminal_session_goes_through_rust() {
    let (dir, registry) = (tempfile::tempdir().unwrap(), registry().await);
    open_terminal(&registry, dir.path(), "t").await;
    let st = state(Some(registry), Duration::from_secs(5)).await;
    assert_eq!(deliver_text(&st, "t", "aviso").await, Ok(()));
    // Sem pane de verdade o ator deixa o recado na fila dele: a prova de que foi o Rust que recebeu.
    let queued = hangar_server::runtime::queue::read_replaced_to_string(&dir.path().join("t.projection").join("t.jsonl")).unwrap();
    assert!(queued.contains("\"aviso\""), "{queued}");
}

#[tokio::test]
async fn notice_to_a_headless_codex_session_goes_through_rust() {
    let (dir, registry) = (tempfile::tempdir().unwrap(), registry().await);
    let methods = Arc::new(std::sync::Mutex::new(Vec::new()));
    open_codex_headless(&registry, dir.path(), "c", methods.clone()).await;
    let st = state(Some(registry), Duration::from_secs(5)).await;
    assert_eq!(deliver_text(&st, "c", "aviso").await, Ok(()));
    assert!(methods.lock().unwrap().iter().any(|m| m == "turn/start"), "{:?}", methods.lock().unwrap());
}

/// O `/compact` do Codex sem terminal é controle do motor, como com terminal: nunca vai ao Python.
#[tokio::test]
async fn codex_compact_notice_is_an_engine_control_in_rust() {
    let (dir, registry) = (tempfile::tempdir().unwrap(), registry().await);
    let methods = Arc::new(std::sync::Mutex::new(Vec::new()));
    open_codex_headless(&registry, dir.path(), "c", methods.clone()).await;
    let st = state(Some(registry.clone()), Duration::from_secs(5)).await;
    assert_eq!(deliver_text(&st, "c", "/compact").await, Ok(()));
    let seen = methods.lock().unwrap().clone();
    assert!(seen.iter().any(|m| m == "thread/compact/start") && !seen.iter().any(|m| m == "turn/start"), "{seen:?}");
    assert!(registry.ingress().enter("c", Duration::ZERO).await.is_ok(), "o passe foi solto");
}

#[tokio::test]
async fn codex_slash_catalog_and_input_use_controls_without_starting_a_prompt() {
    let (dir, registry) = (tempfile::tempdir().unwrap(), registry().await);
    let methods = Arc::new(std::sync::Mutex::new(Vec::new()));
    let target = codex_target(dir.path(), "c", methods.clone()).await;
    let sidecars = dir.path().join("sidecars");
    std::fs::create_dir(&sidecars).unwrap();
    std::fs::write(sidecars.join("c.json"), json!({
        "key":target.key, "name":"c", "headless":true, "thread_id":"thread-1",
    }).to_string()).unwrap();
    registry.open_managed(target, sidecars).await.unwrap();
    let addr = spawn_state(state(Some(registry), Duration::from_secs(5)).await).await;
    let url = format!("http://{addr}/api/sessions/c");
    let http = client();
    let commands: Value = http.get(format!("{url}/commands")).bearer_auth(OWNER)
        .send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
    for name in ["goal", "plan", "pwd", "cwd"] {
        assert!(commands.as_array().unwrap().iter().any(|command| command["name"] == name && command["source"] == "builtin"), "{commands}");
    }

    let refused = http.post(format!("{url}/input")).bearer_auth(OWNER).json(&json!({"text":"/plan tarefa"}))
        .send().await.unwrap();
    assert_eq!(refused.status(), reqwest::StatusCode::BAD_REQUEST);
    for (route, payload) in [
        ("input", json!({"text":"/goal","delivery":"conversation"})),
        ("steer", json!({"text":"/cwd"})),
        ("input", json!({"text":"/plan"})),
    ] {
        let reply: Value = http.post(format!("{url}/{route}")).bearer_auth(OWNER).json(&payload)
            .send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
        assert_eq!(reply["consumed"], true, "{payload}: {reply}");
        if payload["delivery"] == "conversation" { assert_eq!(reply["conversation"], false); }
    }
    let seen = methods.lock().unwrap();
    assert!(seen.iter().any(|method| method == "thread/goal/get"));
    assert!(seen.iter().any(|method| method == "thread/settings/update"));
    assert!(!seen.iter().any(|method| matches!(method.as_str(), "turn/start" | "turn/steer")));
}

#[tokio::test]
async fn notice_waits_the_ingress_gate_and_answers_busy() {
    let (dir, registry) = (tempfile::tempdir().unwrap(), registry().await);
    open_headless(&registry, dir.path(), "s").await;
    registry.ingress().close("s", Duration::from_secs(1)).await.unwrap();
    let st = state(Some(registry), Duration::from_millis(100)).await;
    let err = deliver_text(&st, "s", "aviso").await.unwrap_err();
    assert_eq!(err["code"], "session_transfer_busy");
}

#[test]
fn protocol_text_is_rendered_in_process_and_group_needs_another_member() {
    let args = TextArgs { me: "a".into(), others: vec!["b".into()], task: "t".into(),
        contract: ContractLine { path: Some("/c.md".into()), remote_owner: None }, ..Default::default() };
    let text = protocol_text(Kind::Group, &args).unwrap();
    assert!(text.starts_with("[painel: grupo de trabalho] Você, 'a', está num grupo de trabalho na tarefa: t."), "{text}");
    assert!(text.contains("vão em /c.md "), "{text}");
    let alone = TextArgs { others: Vec::new(), ..args };
    let err = protocol_text(Kind::Group, &alone).unwrap_err();
    assert_eq!((&err["code"], &err["params"]["erro"]), (&json!("erro_envio_falhou"), &json!("groups_pair_text_no_others")));
}

fn isolated_accounts(st: &mut AppState, home: &Path) {
    st.accounts = hangar_server::accounts::AccountService::new(
        hangar_server::accounts::environment::AccountEnvironment::from_map(
            [("HOME".into(),home.to_string_lossy().into_owned()),
             ("USERPROFILE".into(),home.to_string_lossy().into_owned())].into()));
}
fn native_run(home: &Path, ended: bool) {
    let root = hangar_server::orchestration::runs::root(home).join("one");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("orq.json"),"{\"auto\":true}").unwrap();
    let mut events = "{\"tipo\":\"execucao_inicio\",\"gid\":\"g1\"}\n".to_owned();
    if ended {events += "{\"tipo\":\"execucao_fim\"}\n";}
    std::fs::write(root.join("eventos.jsonl"),events).unwrap();
    std::fs::write(root.join("vigia.json"),json!({"ts":chrono::Utc::now().to_rfc3339(),"pid":std::process::id()}).to_string()).unwrap();
}

#[tokio::test]
async fn orq_phase_maps_every_answer_and_failure_is_unknown() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let mut st = state(None, Duration::from_secs(5)).await;
    isolated_accounts(&mut st,&home);
    let orq = OrqVault::from_state(&st).with_paths(home.clone(),dir.path().join("pair"));
    assert_eq!(orq.phase("g1").await,OrqPhase::NotStarted);
    native_run(&home,false);
    assert_eq!(orq.phase("g1").await,OrqPhase::Live);
    native_run(&home,true);
    assert_eq!(orq.phase("g1").await,OrqPhase::Ended);
    let cfg = home.join(".hangar/orq/one/orq.json");
    std::fs::write(&cfg,"{").unwrap();
    assert_eq!(orq.phase("g1").await,OrqPhase::NotStarted,"JSON inválido não é uma execução");
    native_run(&home,true);
    let events = home.join(".hangar/orq/one/eventos.jsonl");
    std::fs::remove_file(&events).unwrap();
    std::fs::create_dir(&events).unwrap();
    assert_eq!(orq.phase("g1").await,OrqPhase::Unknown,"leitura falhou: não decide no escuro");
    std::fs::remove_dir_all(home.join(".hangar/orq")).unwrap();
    std::fs::write(home.join(".hangar/orq"),"ilegível").unwrap();
    assert_eq!(orq.phase("g1").await,OrqPhase::Unknown);
}

#[tokio::test]
async fn orq_promote_ok_and_conflict_text() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let pair = dir.path().join("pair");
    let mut st = state(None, Duration::from_secs(5)).await;
    isolated_accounts(&mut st,&home);
    let root = home.join(".hangar/claude-headless");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&pair).unwrap();
    std::fs::write(root.join("a.json"),"{\"key\":\"life-a\"}").unwrap();
    let orq = OrqVault::from_state(&st).with_paths(home.clone(),pair.clone());
    assert_eq!(orq.promote("a","g1").await,Ok(()));
    let gid = hangar_server::orchestration::context::draft(&home,"a","unused").unwrap();
    let source = pair.join(format!("regras-{gid}.md"));
    std::fs::write(&source,"<!-- hangar-orq-group: other -->\n").unwrap();
    assert_eq!(orq.promote("a","g1").await,Err(PromoteError::Conflict("o time já pertence a outro grupo".into())));
    std::fs::remove_file(&source).unwrap();
    std::fs::create_dir(&source).unwrap();
    assert!(matches!(orq.promote("a","g1").await,Err(PromoteError::Conflict(_))),"falha local de disco é conflito com restauração");
}

#[tokio::test]
async fn orchestrator_names_come_from_the_native_vault() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let mut st = state(None, Duration::from_secs(5)).await;
    isolated_accounts(&mut st,&home);
    let names = ["a", "g1-orq", "b", "unrelated-orq"].map(str::to_owned);
    assert_eq!(is_orchestrator(&st,&names).await,Ok(Vec::new()),"sem execução ninguém é orquestrador");
    native_run(&home,false);
    assert_eq!(is_orchestrator(&st,&names).await,Ok(vec!["g1-orq".into()]),"o sufixo sozinho não basta");
    native_run(&home,true);
    assert_eq!(is_orchestrator(&st,&names).await,Ok(Vec::new()),"execução encerrada sai da lista");
    std::fs::remove_dir_all(home.join(".hangar/orq")).unwrap();
    std::fs::write(home.join(".hangar/orq"),"ilegível").unwrap();
    assert!(is_orchestrator(&st,&names).await.is_err());
}
