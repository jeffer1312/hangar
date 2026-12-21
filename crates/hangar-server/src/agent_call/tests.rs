use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, Request};
use axum::routing::any;
use hangar_antigravity::call::agent_path;
use hangar_mcp_stdio::call::Mode;
use hangar_zap::CallMode;
use serde_json::{Value, json};
use tower::ServiceExt as _;

use super::{AgentCalls, CallStart, Grant, Prepared, SECRET, WORKSPACE, credential_path, prepare, router};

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

fn state_with(calls: AgentCalls) -> Arc<crate::routes::AppState> {
    // A casa fica até o fim do processo: o estado de teste a guarda pelo caminho.
    let home = tempfile::tempdir().unwrap().keep();
    let mut st = Arc::try_unwrap(crate::telemetry_hooks::test_state(&home, false)).ok().unwrap();
    st.agent_call = Arc::new(calls);
    Arc::new(st)
}

fn state(grant: Option<(&str, Mode, Option<&str>)>) -> Arc<crate::routes::AppState> {
    let calls = AgentCalls::default();
    *calls.grants() = grant.map(|(token, mode, round)| Grant::new(token.into(), mode, round.map(str::to_owned)).0);
    state_with(calls)
}

async fn post_to(app: &Router, path: &str, token: &str, peer: &str, message: Value) -> (u16, String) {
    let mut req = axum::http::Request::post(path).header("authorization", format!("Bearer {token}"))
        .header("host", "127.0.0.1").header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream").body(Body::from(message.to_string())).unwrap();
    req.extensions_mut().insert(ConnectInfo(peer.parse::<SocketAddr>().unwrap()));
    let response = app.clone().oneshot(req).await.unwrap();
    let status = response.status().as_u16();
    let body = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (status, String::from_utf8_lossy(&body).into_owned())
}

async fn post(app: &Router, token: &str, peer: &str, message: Value) -> (u16, String) {
    post_to(app, "/mcp/call/", token, peer, message).await
}

fn call(name: &str, arguments: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": name, "arguments": arguments}})
}

fn initialize() -> Value {
    json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "agy", "version": "0"}}})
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

/// O token da ligação vale só no `/mcp/call/`: nem o MCP inteiro do dono nem o da rodada o aceitam.
#[tokio::test]
async fn call_token_opens_neither_the_owner_mcp_nor_the_round_mcp() {
    let st = state(Some(("call-tok", Mode::Owner, Some("round-1"))));
    let api = Router::new();
    let tools = Arc::new(crate::mcp::tools::Tools::new(st.clone(), api.clone()));
    let app = crate::mcp::router(st.clone(), api.clone()).merge(crate::assistant::mcp::router(st, api, tools));
    for path in ["/mcp/", "/mcp/assistant/"] {
        assert_eq!(post_to(&app, path, "call-tok", LOCAL, initialize()).await.0, 401, "{path}");
    }
    // O bearer do dono abre o `/mcp/`: a recusa acima é do token, não da rota.
    assert_ne!(post_to(&app, "/mcp/", "owner", LOCAL, initialize()).await.0, 401);
}

#[tokio::test]
async fn call_with_someone_else_never_reaches_the_assistant() {
    let assistant = Assistant::default();
    // Mesmo com uma rodada, o recado não segue a ela.
    let app = router(state(Some(("call-tok", Mode::Message, Some("round-1")))), assistant.router(""));
    let (_, body) = post(&app, "call-tok", LOCAL, call("assistant_memory_search", json!({"query": ""}))).await;
    assert!(body.contains("\"isError\":true"), "{body}");
    let (status, body) = post(&app, "call-tok", LOCAL, initialize()).await;
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("protocolVersion"), "o recado responde o handshake: {body}");
    // Notificação recusada não ganha resposta: um `null` no corpo seria JSON-RPC inválido para o motor.
    let (status, body) = post(&app, "call-tok", LOCAL, json!({"jsonrpc": "2.0", "method": "resources/read", "params": {}})).await;
    assert_eq!((status, body.as_str()), (202, ""));
    assert!(assistant.seen().is_empty());
}

#[tokio::test]
async fn call_listing_shows_only_the_tools_of_the_call() {
    let listing = json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list", "params": {}});
    let assistant = Assistant::default();
    let answer = "data: {\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{\"tools\":[{\"name\":\"sessions\"},{\"name\":\"new_session\"}]}}\n\n";
    let app = router(state(Some(("call-tok", Mode::Owner, Some("round-1")))), assistant.router(answer));
    let (_, body) = post(&app, "call-tok", LOCAL, listing.clone()).await;
    assert!(body.contains("\"sessions\"") && !body.contains("new_session"), "{body}");
    // A lista que não se lê vira erro, nunca a lista inteira.
    let broken = "data: {\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{\"tools\":[{\"name\":\"new_session\"}\n\n";
    let app = router(state(Some(("call-tok", Mode::Owner, Some("round-1")))), assistant.router(broken));
    let (status, body) = post(&app, "call-tok", LOCAL, listing).await;
    assert_eq!(status, 502, "{body}");
    assert!(!body.contains("new_session"), "{body}");
}

/// O Assistente que recebe o pedido e não responde (antes do cabeçalho) ou não termina o corpo (o SSE da tool em
/// curso); avisa o teste quando o pedido chega.
fn stalled(reached: tokio::sync::mpsc::UnboundedSender<()>, before_headers: bool) -> Router {
    use futures_util::StreamExt as _;
    Router::new().route("/mcp/assistant/", any(move || {
        let reached = reached.clone();
        async move {
            let _ = reached.send(());
            if before_headers {
                std::future::pending::<()>().await;
            }
            let events = futures_util::stream::once(async { Ok::<_, std::convert::Infallible>("data: \n\n") })
                .chain(futures_util::stream::pending());
            ([("content-type", "text/event-stream")], Body::from_stream(events))
        }
    }))
}

#[tokio::test]
async fn call_stop_cuts_the_request_in_flight() {
    for before_headers in [true, false] {
        let (reached, mut seen) = tokio::sync::mpsc::unbounded_channel();
        let st = state(Some(("call-tok", Mode::Owner, Some("round-1"))));
        let app = router(st.clone(), stalled(reached, before_headers));
        let root = tempfile::tempdir().unwrap();
        let end = async {
            seen.recv().await.expect("o pedido não chegou ao Assistente");
            st.agent_call.revoke(root.path());
        };
        let ((status, body), ()) = tokio::time::timeout(Duration::from_secs(20),
            async { tokio::join!(post(&app, "call-tok", LOCAL, call("sessions", json!({}))), end) })
            .await.expect("o fim da ligação não cortou o pedido em voo");
        assert!(!body.contains("result"), "{body}");
        if before_headers {
            assert_eq!(status, 401, "{body}");
        }
    }
}

fn owner_call() -> CallStart {
    CallStart { mode: CallMode::Owner, round_token: Some("round-1".into()), mic: "127.0.0.1:4100".into(), instructions: "Oi.".into() }
}

fn prepared(hangar_dir: &Path, call: &CallStart) -> Prepared {
    let inherited = |name: &str| (name == "HOME").then(|| "/h".to_owned());
    prepare(hangar_dir, 8765, Path::new("/srv/hangar-server"), Path::new("/usr/bin/agy"), &inherited, call).unwrap()
}

#[test]
fn call_folder_points_the_agent_at_the_limited_mcp_with_a_fresh_token() {
    let dir = tempfile::tempdir().unwrap();
    let call = CallStart { mode: CallMode::Owner, ..owner_call() };
    let first = prepared(dir.path(), &call);
    let credential_file = credential_path(&first.root);
    let credential = hangar_mcp_stdio::call::Credential::read(&credential_file).unwrap();
    assert_eq!(credential.token, first.token);
    assert_eq!(credential.url, "http://127.0.0.1:8765/mcp/call/");
    // O agy trabalha na pasta dele; o token mora fora dela, numa pasta só do dono.
    assert_eq!(first.workspace, first.root.join(WORKSPACE));
    assert!(!credential_file.starts_with(&first.workspace), "{}", credential_file.display());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(std::fs::metadata(&credential_file).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(first.root.join(SECRET)).unwrap().permissions().mode() & 0o777, 0o700);
    }
    let agent = std::fs::read_to_string(agent_path(&first.workspace)).unwrap();
    // Sem o --call a ponte leria o token completo do .env.
    let path = credential_file.to_string_lossy().into_owned();
    assert!(agent.contains(&format!(r#"["mcp-stdio","--call",{}]"#, serde_json::to_string(&path).unwrap())), "{agent}");
    assert!(first.command.iter().any(|arg| arg == "ANTIGRAVITY_MIC=127.0.0.1:4100"), "{:?}", first.command);
    let second = prepared(dir.path(), &call);
    assert_ne!(first.token, second.token, "cada ligação ganha o seu token");
}

/// Dois servidores da mesma pessoa têm cada um o seu tmux da ligação.
#[test]
fn call_tmux_socket_is_per_server() {
    let calls = AgentCalls::default();
    assert_ne!(calls.tmux_for(8765).socket, calls.tmux_for(8766).socket);
}

/// Um tmux falso: anota cada chamada em `tmux.log` e a conta ao teste pela porta (os argumentos numa conexão), e diz
/// que não há sessão.
#[cfg(unix)]
fn fake_tmux(dir: &Path, port: u16) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt as _;
    let program = dir.join("tmux");
    let staged = dir.join("tmux.tmp");
    let log = dir.join("tmux.log");
    std::fs::write(&staged, format!("#!/bin/bash\nprintf '%s\\n' \"$*\" >> '{}'\nprintf '%s' \"$*\" > /dev/tcp/127.0.0.1/{port}\n\
case \"$*\" in *has-session*) exit 1;; esac\n", log.display())).unwrap();
    std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755)).unwrap();
    // Renomeado depois de fechado: o exec de arquivo aberto para escrita dá ETXTBSY.
    std::fs::rename(&staged, &program).unwrap();
    program
}

/// Espera a chamada do tmux falso que traz `verb`, pulando as outras.
#[cfg(unix)]
async fn tmux_called(listener: &tokio::net::TcpListener, verb: &str) {
    use tokio::io::AsyncReadExt as _;
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut args = String::new();
            stream.read_to_string(&mut args).await.unwrap();
            if args.contains(verb) {
                return;
            }
        }
    }).await.unwrap_or_else(|_| panic!("o tmux não recebeu {verb}"));
}

#[cfg(unix)]
async fn calls_with_fake_tmux(dir: &Path) -> (AgentCalls, tokio::net::TcpListener) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let program = fake_tmux(dir, listener.local_addr().unwrap().port());
    let calls = AgentCalls { tmux: hangar_antigravity::call::CallTmux { program, ..Default::default() }, ..AgentCalls::default() };
    (calls, listener)
}

/// O `start` só termina quando o agy chega ao MCP da ligação, não quando o tmux sobe.
#[cfg(unix)]
#[tokio::test]
async fn call_start_waits_for_the_agy_to_open_the_call_mcp() {
    let dir = tempfile::tempdir().unwrap();
    let (calls, listener) = calls_with_fake_tmux(dir.path()).await;
    let st = state_with(calls);
    let app = router(st.clone(), Assistant::default().router(""));
    let call = CallStart { mode: CallMode::Message, ..owner_call() };
    let prepared = prepared(dir.path(), &call);
    let token = prepared.token.clone();
    let agy = async {
        tmux_called(&listener, "new-session").await;
        post(&app, &token, LOCAL, initialize()).await
    };
    let (opened, (status, body)) = tokio::join!(st.agent_call.launch(prepared, call.mode, None, st.agent_call.tmux_for(8765)), agy);
    assert_eq!(status, 200, "{body}");
    assert!(opened.is_ok(), "o start não viu o agy abrir o MCP");
    assert!(st.agent_call.grant_for(token.as_bytes()).is_some());
}

/// O agy que não chega ao MCP no prazo: o `start` falha e não deixa token, agente nem tmux.
#[cfg(unix)]
#[tokio::test(start_paused = true)]
async fn call_start_that_never_reaches_the_mcp_fails_and_closes_everything() {
    let dir = tempfile::tempdir().unwrap();
    let (calls, listener) = calls_with_fake_tmux(dir.path()).await;
    let call = owner_call();
    let prepared = prepared(dir.path(), &call);
    let (root, token) = (prepared.root.clone(), prepared.token.clone());
    let tmux = calls.tmux_for(8765);
    // O relógio do teste anda sozinho até o prazo enquanto ninguém chama o MCP.
    let opened = calls.launch(prepared, call.mode, call.round_token.clone(), tmux).await;
    assert_eq!(opened.err(), Some(super::CallError::NotReady));
    assert!(calls.grant_for(token.as_bytes()).is_none(), "o token ficou valendo");
    assert!(!credential_path(&root).exists() && !agent_path(&root.join(WORKSPACE)).exists());
    // O fechamento terminou antes de o erro voltar: o tmux falso já anotou o kill-server depois da abertura.
    let log = std::fs::read_to_string(dir.path().join("tmux.log")).unwrap();
    let lines: Vec<&str> = log.lines().collect();
    let opened_at = lines.iter().position(|line| line.contains("new-session")).expect("o tmux não abriu");
    assert!(lines[opened_at..].iter().any(|line| line.contains("kill-server")), "o agy ficou aberto: {lines:?}");
    drop(listener);
}

/// O chamador que desiste do `start` no meio (a ligação acabou) não deixa o token valendo nem o agy aberto.
#[cfg(unix)]
#[tokio::test]
async fn call_start_given_up_midway_revokes_the_token_and_closes_the_agy() {
    let dir = tempfile::tempdir().unwrap();
    let (calls, listener) = calls_with_fake_tmux(dir.path()).await;
    let call = owner_call();
    let prepared = prepared(dir.path(), &call);
    let (root, token) = (prepared.root.clone(), prepared.token.clone());
    let tmux = calls.tmux_for(8765);
    tokio::select! {
        _ = calls.launch(prepared, call.mode, call.round_token.clone(), tmux) => panic!("o start terminou sem o agy abrir o MCP"),
        () = tmux_called(&listener, "new-session") => {}
    }
    assert!(calls.grant_for(token.as_bytes()).is_none(), "o token ficou valendo");
    assert!(!credential_path(&root).exists());
    tmux_called(&listener, "kill-server").await;
}
