//! Testes de integração focados do Bloco 3 (#883): ExitPlanMode com feedback de texto sem terminal e
//! `control_request: reload_plugins` ao vivo com fallback seguro.
use std::sync::Arc;

use hangar_server::interactions::InteractionStore;
use hangar_server::runtime::gateway::RuntimeRegistry;
use hangar_server::runtime::protocol::{CanoBinding, RuntimeTarget};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::session_write_control::{open_headless, send, serve_with_interactions};

async fn cano_with_pending(sink: Arc<std::sync::Mutex<Vec<Value>>>, pendentes: Vec<String>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else { return };
            let (sink, pendentes) = (sink.clone(), pendentes.clone());
            tokio::spawn(async move {
                let (read, mut write) = tokio::io::split(stream);
                let mut reader = BufReader::new(read);
                let mut header = String::new();
                if reader.read_line(&mut header).await.is_err() || header != "secret-test\n" { return; }
                let snapshot = json!({"type":"cano_snapshot","versao":2,"pid":42,"init":null,"aberto":false,
                    "pendentes":pendentes,"ultimo_result":null,"rate_limit":null,"stderr_tail":[],"saiu":null,"inflight":{}});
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
                        let body = if frame["request"]["subtype"] == "reload_plugins" {
                            json!({"commands":[{"name":"reloaded"}],"plugins":[{"name":"hangar"}],"error_count":0})
                        } else {
                            json!({})
                        };
                        let response = json!({"type":"control_response","response":{"subtype":"success",
                            "request_id":frame["request_id"],"response":body}});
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
async fn headless_exit_plan_mode_select_forwards_feedback_text_to_cli() {
    let (dir, interactions) = (tempfile::tempdir().unwrap(), Arc::new(InteractionStore::default()));
    let registry = Arc::new(RuntimeRegistry::new("instance-test".into())
        .with_processes(Arc::new(crate::runtime_open::RecipeProcesses("sid-1")))
        .with_interactions(interactions.clone()));
    let sink = Arc::new(std::sync::Mutex::new(Vec::new()));
    let pending = json!({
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
        binding: CanoBinding { pid: 42, escuta: cano_with_pending(sink.clone(), vec![pending]).await, token: "secret-test".into(), versao: 2 },
        lease_path: dir.path().join("plan.lock"), state_path: dir.path().join("plan.queue-state.json"),
        projection_dir: dir.path().join("plan-projection"), transcript: dir.path().join("plan.jsonl"), created: 0.0,
    }).await.unwrap();
    let id = registry.snapshots().await.unwrap().into_iter()
        .find(|ev| ev.key == "k-plan" && ev.channel == "snapshot")
        .and_then(|ev| ev.data["view"]["public_state"]["interaction_id"].as_str().map(str::to_owned))
        .expect("interaction_id publicado no snapshot");
    let (_, server) = serve_with_interactions(registry, interactions).await;
    let body = json!({"option": 2, "interaction_id": id, "text": "troque o passo 2"}).to_string();
    let (status, reply) = send(server, "POST", "plan/select", &body).await;
    assert_eq!((status, reply), (200, json!({"ok": true})));
    let response = sink.lock().unwrap().iter()
        .filter_map(|e| serde_json::from_str::<Value>(e["frame"].as_str()?).ok())
        .find(|f| f["type"] == "control_response")
        .expect("control_response enviado ao cano");
    assert_eq!(response["response"]["response"]["behavior"], "deny");
    assert!(response["response"]["response"]["message"].as_str().unwrap().contains("troque o passo 2"), "{response}");
}

#[tokio::test]
async fn headless_reload_plugins_uses_live_control_request_and_falls_back_when_unsupported() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(RuntimeRegistry::new("instance-test".into())
        .with_processes(Arc::new(crate::runtime_open::RecipeProcesses("sid-1"))));
    let modern_sink = Arc::new(std::sync::Mutex::new(Vec::new()));
    registry.open(RuntimeTarget {
        key: "k-modern".into(), generation: 1, name: "modern".into(), provider: "claude".into(),
        metadata: json!({"name": "modern", "headless": true, "session_id": "sid-1", "initialized": true, "reload_plugins_supported": true}),
        binding: CanoBinding { pid: 42, escuta: cano_with_pending(modern_sink.clone(), vec![]).await, token: "secret-test".into(), versao: 2 },
        lease_path: dir.path().join("modern.lock"), state_path: dir.path().join("modern.queue-state.json"),
        projection_dir: dir.path().join("modern-projection"), transcript: dir.path().join("modern.jsonl"), created: 0.0,
    }).await.unwrap();
    let legacy_sink = open_headless(&registry, dir.path(), "legacy").await;
    let (_, server) = serve_with_interactions(registry, Arc::new(InteractionStore::default())).await;

    // 1) `/reload-plugins` no `/input` em sessão suportada usa `control_request: reload_plugins` ao vivo.
    let (status, body) = send(server, "POST", "modern/input", r#"{"text":"/reload-plugins"}"#).await;
    assert_eq!((status, body["ok"].clone(), body["reloaded"].clone(), body["consumed"].clone()),
        (200, json!(true), json!(true), json!(true)), "{body}");
    let modern_frames = || modern_sink.lock().unwrap().iter()
        .filter_map(|e| serde_json::from_str::<Value>(e["frame"].as_str()?).ok())
        .collect::<Vec<_>>();
    assert_eq!(modern_frames().iter().filter(|f| f["type"] == "control_request" && f["request"]["subtype"] == "reload_plugins").count(), 1);
    assert!(!modern_frames().iter().any(|f| f["type"] == "user"), "não deve abrir turno de usuário quando reload_plugins funciona ao vivo");

    // 2) `POST /recarregar` com `{"plugins_only": true}` também usa `control_request: reload_plugins` ao vivo.
    let (status, body) = send(server, "POST", "modern/recarregar", r#"{"plugins_only":true}"#).await;
    assert_eq!((status, body["ok"].clone(), body["reloaded"].clone(), body["error_count"].clone()),
        (200, json!(true), json!("plugins"), json!(0)), "{body}");
    assert_eq!(modern_frames().iter().filter(|f| f["type"] == "control_request" && f["request"]["subtype"] == "reload_plugins").count(), 2);

    // 3) Em sessão sem suporte (`reload_plugins_supported: false`), `/reload-plugins` faz fallback para frame `user`.
    let (status, body) = send(server, "POST", "legacy/input", r#"{"text":"/reload-plugins"}"#).await;
    assert_eq!((status, body["delivered"].clone()), (200, json!(true)), "{body}");
    let legacy_frames: Vec<Value> = legacy_sink.lock().unwrap().iter()
        .filter_map(|e| serde_json::from_str::<Value>(e["frame"].as_str()?).ok())
        .collect();
    assert!(!legacy_frames.iter().any(|f| f["request"]["subtype"] == "reload_plugins"));
    assert!(legacy_frames.iter().any(|f| f["type"] == "user" && f["message"]["content"][0]["text"] == "/reload-plugins"));
}
