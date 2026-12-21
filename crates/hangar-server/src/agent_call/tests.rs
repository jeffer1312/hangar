use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, Request};
use axum::routing::any;
use hangar_mcp_stdio::call::Mode;
use hangar_zap::CallMode;
use serde_json::{Value, json};
use tower::ServiceExt as _;

use super::{AgentCalls, CREDENTIAL, CallGrant, CallStart, Grant, prepare, router};

/// O `/mcp/assistant/` no lugar do de verdade: guarda o que chegou e responde a lista que o teste dá.
#[derive(Clone, Default)]
struct Assistant {
    seen: Arc<Mutex<Vec<(String, Value)>>>,
}

impl Assistant {
    fn router(&self, answer: &'static str) -> Router {
        let seen = self.seen.clone();
        Router::new().route("/mcp/assistant/", any(move |req: Request| {
            let seen = seen.clone();
            async move {
                let auth = req.headers().get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
                let body = to_bytes(req.into_body(), 1 << 20).await.unwrap();
                seen.lock().unwrap().push((auth, serde_json::from_slice(&body).unwrap_or(Value::Null)));
                ([("content-type", "text/event-stream")], answer)
            }
        }))
    }

    fn seen(&self) -> Vec<(String, Value)> { self.seen.lock().unwrap().clone() }
}

fn state(grant: Option<(&str, Mode, Option<&str>)>) -> Arc<crate::routes::AppState> {
    // A casa fica até o fim do processo: o estado de teste a guarda pelo caminho.
    let home = tempfile::tempdir().unwrap().keep();
    let mut st = Arc::try_unwrap(crate::telemetry_hooks::test_state(&home, false)).ok().unwrap();
    let calls = AgentCalls::default();
    *calls.grants() = grant.map(|(token, mode, round)| Grant { token: token.into(), access: CallGrant { mode, round: round.map(str::to_owned) } });
    st.agent_call = Arc::new(calls);
    Arc::new(st)
}

async fn post(app: &Router, token: &str, peer: &str, message: Value) -> (u16, String) {
    let mut req = axum::http::Request::post("/mcp/call/").header("authorization", format!("Bearer {token}"))
        .header("host", "127.0.0.1").header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream").body(Body::from(message.to_string())).unwrap();
    req.extensions_mut().insert(ConnectInfo(peer.parse::<SocketAddr>().unwrap()));
    let response = app.clone().oneshot(req).await.unwrap();
    let status = response.status().as_u16();
    let body = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (status, String::from_utf8_lossy(&body).into_owned())
}

fn call(name: &str, arguments: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": name, "arguments": arguments}})
}

const LOCAL: &str = "127.0.0.1:4000";

#[tokio::test]
async fn call_tool_outside_the_list_is_refused_by_the_server_without_reaching_the_assistant() {
    let assistant = Assistant::default();
    let app = router(state(Some(("call-tok", Mode::Owner, Some("round-1")))), assistant.router(""));
    let (status, body) = post(&app, "call-tok", LOCAL, call("new_session", json!({"cwd": "/"}))).await;
    assert_eq!(status, 200, "{body}");
    let answer: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(answer["result"]["isError"], true, "{answer}");
    assert!(assistant.seen().is_empty(), "a ferramenta fora da lista chegou ao Assistente");
}

#[tokio::test]
async fn call_with_the_owner_reaches_the_round_without_the_owner_order() {
    let assistant = Assistant::default();
    let app = router(state(Some(("call-tok", Mode::Owner, Some("round-1")))), assistant.router(""));
    post(&app, "call-tok", LOCAL, call("assistant_propose_action",
        json!({"integration": "gmail", "tool": "send", "arguments": {}, "owner_request": "manda o e-mail"}))).await;
    let seen = assistant.seen();
    assert_eq!(seen.len(), 1);
    // O motor nunca vê o token da rodada; o servidor troca o da ligação por ele.
    assert_eq!(seen[0].0, "Bearer round-1");
    assert!(seen[0].1["params"]["arguments"].get("owner_request").is_none(), "{}", seen[0].1);
}

#[tokio::test]
async fn call_tokens_other_than_the_open_call_are_refused() {
    let assistant = Assistant::default();
    let app = router(state(Some(("call-tok", Mode::Owner, Some("round-1")))), assistant.router(""));
    let read = call("sessions", json!({}));
    // O bearer do dono e o da rodada não abrem o MCP da ligação.
    for token in ["owner", "round-1", ""] {
        assert_eq!(post(&app, token, LOCAL, read.clone()).await.0, 401, "{token}");
    }
    assert_eq!(post(&app, "call-tok", "10.0.0.5:4000", read).await.0, 403);
    assert!(assistant.seen().is_empty());
    let closed = router(state(None), assistant.router(""));
    assert_eq!(post(&closed, "call-tok", LOCAL, call("sessions", json!({}))).await.0, 401, "ligação fechada");
}

#[tokio::test]
async fn call_with_someone_else_never_reaches_the_assistant() {
    let assistant = Assistant::default();
    // Mesmo com uma rodada, o recado não segue a ela.
    let app = router(state(Some(("call-tok", Mode::Message, Some("round-1")))), assistant.router(""));
    let (_, body) = post(&app, "call-tok", LOCAL, call("assistant_memory_search", json!({"query": ""}))).await;
    assert!(body.contains("\"isError\":true"), "{body}");
    let (status, body) = post(&app, "call-tok", LOCAL, json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "agy", "version": "0"}}})).await;
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("protocolVersion"), "o recado responde o handshake: {body}");
    assert!(assistant.seen().is_empty());
}

#[tokio::test]
async fn call_listing_shows_only_the_tools_of_the_call() {
    let assistant = Assistant::default();
    let answer = "data: {\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{\"tools\":[{\"name\":\"sessions\"},{\"name\":\"new_session\"}]}}\n\n";
    let app = router(state(Some(("call-tok", Mode::Owner, Some("round-1")))), assistant.router(answer));
    let (_, body) = post(&app, "call-tok", LOCAL, json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list", "params": {}})).await;
    assert!(body.contains("\"sessions\"") && !body.contains("new_session"), "{body}");
}

#[test]
fn call_folder_points_the_agent_at_the_limited_mcp_with_a_fresh_token() {
    let dir = tempfile::tempdir().unwrap();
    let call = CallStart { mode: CallMode::Owner, round_token: Some("round-1".into()), mic: "127.0.0.1:4100".into(), instructions: "Oi.".into() };
    let inherited = |name: &str| (name == "HOME").then(|| "/h".to_owned());
    let first = prepare(dir.path(), 8765, std::path::Path::new("/srv/hangar-server"), std::path::Path::new("/usr/bin/agy"), &inherited, &call).unwrap();
    let credential = hangar_mcp_stdio::call::Credential::read(&first.dir.join(CREDENTIAL)).unwrap();
    assert_eq!(credential.token, first.token);
    assert_eq!(credential.url, "http://127.0.0.1:8765/mcp/call/");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(std::fs::metadata(first.dir.join(CREDENTIAL)).unwrap().permissions().mode() & 0o777, 0o600);
    }
    let agent = std::fs::read_to_string(hangar_antigravity::call::agent_path(&first.dir)).unwrap();
    // Sem o --call a ponte leria o token completo do .env.
    let path = first.dir.join(CREDENTIAL).to_string_lossy().into_owned();
    assert!(agent.contains(&format!(r#"["mcp-stdio","--call",{}]"#, serde_json::to_string(&path).unwrap())), "{agent}");
    assert!(first.command.iter().any(|arg| arg == "ANTIGRAVITY_MIC=127.0.0.1:4100"), "{:?}", first.command);
    let second = prepare(dir.path(), 8765, std::path::Path::new("/srv/hangar-server"), std::path::Path::new("/usr/bin/agy"), &inherited, &call).unwrap();
    assert_ne!(first.token, second.token, "cada ligação ganha o seu token");
}
