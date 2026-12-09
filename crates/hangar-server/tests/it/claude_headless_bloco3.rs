//! Testes de integração focados do Bloco 3 (#883): ExitPlanMode com feedback de texto sem terminal e
//! `control_request: reload_plugins` ao vivo com fallback seguro e travas de ciclo de vida.
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};

use hangar_api::session::{Handoff, HandoffState};
use hangar_server::interactions::{InteractionKind, InteractionStore, plugin_target};
use hangar_server::runtime::gateway::RuntimeRegistry;
use hangar_server::runtime::protocol::{CanoBinding, RuntimeTarget};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::session_write_control::{open_headless, send, serve_with_interactions};

struct FakeCanoOptions {
    init: Option<String>,
    pendentes: Vec<String>,
    reload_busy: Arc<AtomicBool>,
}

async fn cano_with(sink: Arc<std::sync::Mutex<Vec<Value>>>, opts: FakeCanoOptions) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let init = Arc::new(opts.init);
    let pendentes = Arc::new(opts.pendentes);
    let reload_busy = opts.reload_busy;
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else { return };
            let (sink, init, pendentes, reload_busy) = (sink.clone(), init.clone(), pendentes.clone(), reload_busy.clone());
            tokio::spawn(async move {
                let (read, mut write) = tokio::io::split(stream);
                let mut reader = BufReader::new(read);
                let mut header = String::new();
                if reader.read_line(&mut header).await.is_err() || header != "secret-test\n" { return; }
                let snapshot = json!({"type":"cano_snapshot","versao":2,"pid":42,"init":*init,"aberto":false,
                    "pendentes":*pendentes,"ultimo_result":null,"rate_limit":null,"stderr_tail":[],"saiu":null,"inflight":{}});
                write.write_all(format!("{snapshot}\n").as_bytes()).await.unwrap();
                loop {
                    let mut raw = String::new();
                    if reader.read_line(&mut raw).await.unwrap_or(0) == 0 { return; }
                    let envelope: Value = serde_json::from_str(&raw).unwrap();
                    sink.lock().unwrap().push(envelope.clone());
                    let ack = json!({"type":"cano_input_ack","operation_id":envelope["operation_id"],"outcome":"written"});
                    let _ = write.write_all(format!("{ack}\n").as_bytes()).await;
                    let frame: Value = serde_json::from_str(envelope["frame"].as_str().unwrap_or("{}")).unwrap_or(Value::Null);
                    if frame["type"] == "control_request" {
                        let response = if frame["request"]["subtype"] == "reload_plugins" && reload_busy.load(Ordering::Acquire) {
                            json!({"type":"control_response","response":{"subtype":"error",
                                "request_id":frame["request_id"],"error_code":"reload_plugins_busy","error":"Session is busy"}})
                        } else {
                            let body = if frame["request"]["subtype"] == "reload_plugins" {
                                json!({"commands":[{"name":"reloaded"}],"plugins":[{"name":"hangar"}],"error_count":0})
                            } else {
                                json!({})
                            };
                            json!({"type":"control_response","response":{"subtype":"success",
                                "request_id":frame["request_id"],"response":body}})
                        };
                        let output = json!({"type":"cano_output","frame":response.to_string()});
                        let _ = write.write_all(format!("{output}\n").as_bytes()).await;
                    }
                }
            });
        }
    });
    format!("tcp:{address}")
}

#[tokio::test]
async fn headless_exit_plan_mode_select_forwards_feedback_text_and_refuses_non_plan() {
    let (dir, interactions) = (tempfile::tempdir().unwrap(), Arc::new(InteractionStore::default()));
    let registry = Arc::new(RuntimeRegistry::new("instance-test".into())
        .with_processes(Arc::new(crate::runtime_open::RecipeProcesses("sid-1")))
        .with_interactions(interactions.clone()));

    // 1) ExitPlanMode sem terminal: aceita `text` na opção 2 e repassa no `control_response` deny.
    let plan_sink = Arc::new(std::sync::Mutex::new(Vec::new()));
    let pending_plan = json!({
        "type": "control_request",
        "request_id": "plan-req-1",
        "request": {
            "subtype": "can_use_tool",
            "tool_name": "ExitPlanMode",
            "tool_use_id": "toolu_plan_1",
            "input": {"plan": "# Plano"}
        }
    }).to_string();
    registry.open(RuntimeTarget {
        key: "k-plan".into(), generation: 1, name: "plan".into(), provider: "claude".into(),
        metadata: json!({"name": "plan", "headless": true, "session_id": "sid-1", "initialized": true}),
        binding: CanoBinding {
            pid: 42,
            escuta: cano_with(plan_sink.clone(), FakeCanoOptions { init: None, pendentes: vec![pending_plan], reload_busy: Arc::new(AtomicBool::new(false)) }).await,
            token: "secret-test".into(),
            versao: 2,
        },
        lease_path: dir.path().join("plan.lock"), state_path: dir.path().join("plan.queue-state.json"),
        projection_dir: dir.path().join("plan-projection"), transcript: dir.path().join("plan.jsonl"), created: 0.0,
    }).await.unwrap();

    // 2) Aprovação comum (`Bash`) sem terminal: `text` deve ser recusado com 422.
    let bash_sink = Arc::new(std::sync::Mutex::new(Vec::new()));
    let pending_bash = json!({
        "type": "control_request",
        "request_id": "bash-req-1",
        "request": {
            "subtype": "can_use_tool",
            "tool_name": "Bash",
            "tool_use_id": "toolu_bash_1",
            "input": {"command": "ls"}
        }
    }).to_string();
    registry.open(RuntimeTarget {
        key: "k-bash".into(), generation: 1, name: "bash".into(), provider: "claude".into(),
        metadata: json!({"name": "bash", "headless": true, "session_id": "sid-1", "initialized": true}),
        binding: CanoBinding {
            pid: 42,
            escuta: cano_with(bash_sink.clone(), FakeCanoOptions { init: None, pendentes: vec![pending_bash], reload_busy: Arc::new(AtomicBool::new(false)) }).await,
            token: "secret-test".into(),
            versao: 2,
        },
        lease_path: dir.path().join("bash.lock"), state_path: dir.path().join("bash.queue-state.json"),
        projection_dir: dir.path().join("bash-projection"), transcript: dir.path().join("bash.jsonl"), created: 0.0,
    }).await.unwrap();

    let snaps = registry.snapshots().await.unwrap();
    let plan_id = snaps.iter()
        .find(|ev| ev.key == "k-plan" && ev.channel == "snapshot")
        .and_then(|ev| ev.data["view"]["public_state"]["interaction_id"].as_str().map(str::to_owned))
        .expect("interaction_id do ExitPlanMode");
    let bash_id = snaps.iter()
        .find(|ev| ev.key == "k-bash" && ev.channel == "snapshot")
        .and_then(|ev| ev.data["view"]["public_state"]["interaction_id"].as_str().map(str::to_owned))
        .expect("interaction_id do Bash");

    // 3) No terminal (Unix), plano com opção 2 + `text` segue recusado com 422 (lá opção 2 aprova manual).
    #[cfg(unix)]
    let term_plan_id = {
        crate::session_write_control::open_terminal(&registry, dir.path(), "term").await;
        let binding = registry.interaction_binding("term").await.unwrap();
        interactions.bind(&binding).unwrap();
        interactions.observe(&binding, &plugin_target(InteractionKind::Approval, "plan:toolu_t1"), Some(json!({}))).unwrap().unwrap()
    };

    let (_, server) = serve_with_interactions(registry, interactions).await;

    let body = json!({"option": 2, "interaction_id": plan_id, "text": "troque o passo 2"}).to_string();
    let (status, reply) = send(server, "POST", "plan/select", &body).await;
    assert_eq!((status, reply), (200, json!({"ok": true})));
    let response = plan_sink.lock().unwrap().iter()
        .filter_map(|e| serde_json::from_str::<Value>(e["frame"].as_str()?).ok())
        .find(|f| f["type"] == "control_response")
        .expect("control_response enviado ao cano");
    assert_eq!(response["response"]["response"]["behavior"], "deny");
    assert!(response["response"]["response"]["message"].as_str().unwrap().contains("troque o passo 2"), "{response}");

    let bash_body = json!({"option": 2, "interaction_id": bash_id, "text": "nao rode"}).to_string();
    let (status, reply) = send(server, "POST", "bash/select", &bash_body).await;
    assert_eq!((status, reply["detail"]["code"].as_str()), (422, Some("erro_corpo_invalido")), "{reply}");
    assert!(!bash_sink.lock().unwrap().iter().any(|e| e.to_string().contains("control_response")));

    #[cfg(unix)]
    {
        let term_body = json!({"option": 2, "interaction_id": term_plan_id, "text": "troque"}).to_string();
        let (status, reply) = send(server, "POST", "term/select", &term_body).await;
        assert_eq!((status, reply["detail"]["code"].as_str()), (422, Some("erro_corpo_invalido")), "{reply}");
    }
}

#[tokio::test]
async fn headless_reload_plugins_negotiates_via_system_init_and_respects_busy_and_handoff() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(RuntimeRegistry::new("instance-test".into())
        .with_processes(Arc::new(crate::runtime_open::RecipeProcesses("sid-1"))));
    let modern_sink = Arc::new(std::sync::Mutex::new(Vec::new()));
    let reload_busy = Arc::new(AtomicBool::new(false));
    // Sem `reload_plugins_supported` no metadata: a capability vem do `system/init` reidratado no `hydrate()`.
    let init_line = json!({
        "type": "system",
        "subtype": "init",
        "session_id": "sid-1",
        "capabilities": ["reload_plugins_refuse_if_busy_v1"]
    }).to_string();
    registry.open(RuntimeTarget {
        key: "k-modern".into(), generation: 1, name: "modern".into(), provider: "claude".into(),
        metadata: json!({"name": "modern", "headless": true, "session_id": "sid-1", "initialized": true}),
        binding: CanoBinding {
            pid: 42,
            escuta: cano_with(modern_sink.clone(), FakeCanoOptions { init: Some(init_line), pendentes: vec![], reload_busy: reload_busy.clone() }).await,
            token: "secret-test".into(),
            versao: 2,
        },
        lease_path: dir.path().join("modern.lock"), state_path: dir.path().join("modern.queue-state.json"),
        projection_dir: dir.path().join("modern-projection"), transcript: dir.path().join("modern.jsonl"), created: 0.0,
    }).await.unwrap();
    let legacy_sink = open_headless(&registry, dir.path(), "legacy").await;
    let (_, server) = serve_with_interactions(registry.clone(), Arc::new(InteractionStore::default())).await;

    // 1) `/reload-plugins` no `/input` em sessão negociada via `system/init` usa `control_request: reload_plugins` com `refuse_if_busy: true`.
    let (status, body) = send(server, "POST", "modern/input", r#"{"text":"/reload-plugins"}"#).await;
    assert_eq!((status, body["ok"].clone(), body["reloaded"].clone(), body["consumed"].clone()),
        (200, json!(true), json!(true), json!(true)), "{body}");
    let modern_frames = || modern_sink.lock().unwrap().iter()
        .filter_map(|e| serde_json::from_str::<Value>(e["frame"].as_str()?).ok())
        .collect::<Vec<_>>();
    let rp_frames: Vec<Value> = modern_frames().into_iter()
        .filter(|f| f["type"] == "control_request" && f["request"]["subtype"] == "reload_plugins")
        .collect();
    assert_eq!(rp_frames.len(), 1);
    assert_eq!(rp_frames[0]["request"]["refuse_if_busy"], true, "control_request deve enviar refuse_if_busy=true");
    assert!(!modern_frames().iter().any(|f| f["type"] == "user"));

    // 2) `POST /recarregar` com `{"plugins_only": true}` usa `control_request: reload_plugins` ao vivo.
    let (status, body) = send(server, "POST", "modern/recarregar", r#"{"plugins_only":true}"#).await;
    assert_eq!((status, body["ok"].clone(), body["reloaded"].clone(), body["error_count"].clone()),
        (200, json!(true), json!("plugins"), json!(0)), "{body}");

    // 3) Quando a CLI devolve `error_code: reload_plugins_busy`, `POST /recarregar {"plugins_only": true}` responde 409.
    reload_busy.store(true, Ordering::Release);
    let (status, body) = send(server, "POST", "modern/recarregar", r#"{"plugins_only":true}"#).await;
    assert_eq!((status, body["detail"]["code"].as_str()), (409, Some("erro_sessao_trabalhando")), "{body}");
    reload_busy.store(false, Ordering::Release);

    // 4) Sob `handoff_held`, `POST /recarregar {"plugins_only": true}` recusa com 409 `session_transfer_busy` antes de escrever no cano.
    let frames_before = modern_frames().len();
    let handoff_gen = registry.hold_handoff("modern", Handoff {
        state: HandoffState::Waiting, provider: "codex".into(), model: None, effort: None, account: "codex:a".into(), code: None, ..Default::default()
    }).unwrap();
    let (status, body) = send(server, "POST", "modern/recarregar", r#"{"plugins_only":true}"#).await;
    assert_eq!((status, body["detail"]["code"].as_str()), (409, Some("session_transfer_busy")), "{body}");
    assert_eq!(modern_frames().len(), frames_before, "sob handoff_held nada deve chegar ao cano");
    registry.release_handoff("modern", handoff_gen, true);

    // 5) Em sessão sem capability anunciada, `/reload-plugins` cai no fallback seguro de frame `user`.
    let (status, body) = send(server, "POST", "legacy/input", r#"{"text":"/reload-plugins"}"#).await;
    assert_eq!((status, body["delivered"].clone()), (200, json!(true)), "{body}");
    let legacy_frames: Vec<Value> = legacy_sink.lock().unwrap().iter()
        .filter_map(|e| serde_json::from_str::<Value>(e["frame"].as_str()?).ok())
        .collect();
    assert!(!legacy_frames.iter().any(|f| f["request"]["subtype"] == "reload_plugins"));
    assert!(legacy_frames.iter().any(|f| f["type"] == "user" && f["message"]["content"][0]["text"] == "/reload-plugins"));
}
