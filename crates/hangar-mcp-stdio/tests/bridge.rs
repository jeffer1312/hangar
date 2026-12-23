//! A ponte contra um servidor MCP de verdade (o mesmo SDK e transporte do `/mcp/` do Hangar).
use std::sync::Arc;

use hangar_mcp_stdio::call::Credential;
use hangar_mcp_stdio::{Config, TokenSource, run};
use rmcp::model::{CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ServerCapabilities, ServerConfig};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines};

/// Devolve o que o servidor viu: token, identidade e o nome da tool.
#[derive(Clone)]
struct Echo;

impl ServerHandler for Echo {
    fn get_info(&self) -> ServerConfig { ServerConfig::new(ServerCapabilities::builder().enable_tools().build()) }

    async fn call_tool(&self, request: CallToolRequestParams, context: RequestContext<RoleServer>) -> Result<CallToolResponse, ErrorData> {
        let headers = context.extensions.get::<axum::http::request::Parts>().map(|p| p.headers.clone()).unwrap_or_default();
        let seen = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
        let text = format!("{}|{}|{}|{}", seen("authorization"), seen("x-hangar-key"), seen("x-hangar-pane"), request.name);
        Ok(CallToolResponse::Complete(CallToolResult::success(vec![ContentBlock::text(text)])))
    }
}

async fn serve(listener: tokio::net::TcpListener) -> tokio::task::JoinHandle<()> {
    let config = StreamableHttpServerConfig::default().with_allowed_origins(["http://127.0.0.1:*"]);
    let service = StreamableHttpService::new(|| Ok(Echo), Arc::new(LocalSessionManager::default()), config);
    let router = axum::Router::new().route_service("/mcp/", service);
    tokio::spawn(async move { let _ = axum::serve(listener, router).await; })
}

struct Agent { input: DuplexStream, output: Lines<BufReader<DuplexStream>>, _env: tempfile::TempDir }

impl Agent {
    async fn send(&mut self, message: Value) {
        self.input.write_all(format!("{message}\n").as_bytes()).await.unwrap();
    }

    async fn read(&mut self) -> Value {
        let line = tokio::time::timeout(std::time::Duration::from_secs(20), self.output.next_line()).await
            .expect("a ponte não respondeu").unwrap().expect("a ponte fechou a saída");
        serde_json::from_str(&line).unwrap()
    }
}

fn attach(config: Config, env: tempfile::TempDir) -> Agent {
    let (input, bridge_in) = tokio::io::duplex(1 << 16);
    let (bridge_out, output) = tokio::io::duplex(1 << 16);
    tokio::spawn(run(config, bridge_in, bridge_out));
    Agent { input, output: BufReader::new(output).lines(), _env: env }
}

fn start(port: u16) -> Agent {
    let env = tempfile::tempdir().unwrap();
    let env_file = env.path().join(".env");
    std::fs::write(&env_file, format!("CP_AUTH_TOKEN=tok\nCP_PORT={port}\n")).unwrap();
    let config = Config {
        url: format!("http://127.0.0.1:{port}/mcp/"),
        token: TokenSource::Env(env_file),
        identity: vec![("X-Hangar-Key", "chave-1".into()), ("X-Hangar-Pane", "%3".into())],
    };
    let (input, bridge_in) = tokio::io::duplex(1 << 16);
    let (bridge_out, output) = tokio::io::duplex(1 << 16);
    tokio::spawn(run(config, bridge_in, bridge_out));
    Agent { input, output: BufReader::new(output).lines(), _env: env }
}

fn initialize(id: u64) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "agy", "version": "0"}}})
}

fn call(id: u64) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": "who_am_i", "arguments": {}}})
}

#[tokio::test]
async fn the_session_identity_and_the_token_reach_the_server() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let _server = serve(listener).await;
    let mut agent = start(port);
    agent.send(initialize(1)).await;
    let init = agent.read().await;
    assert_eq!(init["id"], 1);
    assert!(init["result"]["protocolVersion"].is_string(), "{init}");
    // A notificação não tem resposta: a linha seguinte já é a da tool.
    agent.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await;
    agent.send(call(2)).await;
    let answer = agent.read().await;
    assert_eq!(answer["id"], 2, "{answer}");
    assert_eq!(answer["result"]["content"][0]["text"], "Bearer tok|chave-1|%3|who_am_i");
}

#[tokio::test]
async fn a_server_restart_opens_a_new_mcp_session_and_repeats_the_call() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = serve(listener).await;
    let mut agent = start(addr.port());
    agent.send(initialize(1)).await;
    agent.read().await;
    agent.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await;
    agent.send(call(2)).await;
    assert_eq!(agent.read().await["id"], 2);
    // Outro servidor na mesma porta não conhece a sessão de antes (404).
    server.abort();
    let _ = server.await;
    let _again = serve(tokio::net::TcpListener::bind(addr).await.unwrap()).await;
    agent.send(call(3)).await;
    let answer = agent.read().await;
    assert_eq!(answer["id"], 3, "{answer}");
    assert_eq!(answer["result"]["content"][0]["text"], "Bearer tok|chave-1|%3|who_am_i");
}

#[tokio::test]
async fn a_request_without_a_server_gets_an_error_instead_of_silence() {
    // Presa e sem escutar: solta, o servidor de outro teste pegaria a porta.
    let closed = tokio::net::TcpSocket::new_v4().unwrap();
    closed.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let mut agent = start(closed.local_addr().unwrap().port());
    agent.send(initialize(7)).await;
    let answer = agent.read().await;
    assert_eq!(answer["id"], 7);
    assert_eq!(answer["error"]["code"], -32000);
    assert!(answer["error"]["message"].as_str().unwrap().contains("não respondeu"), "{answer}");
}

/// A ponte da ligação: o token é o do arquivo dela e nenhuma identidade de sessão vai junto.
#[tokio::test]
async fn call_bridge_sends_only_the_call_token() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let _server = serve(listener).await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("mcp-call.json");
    Credential { url: format!("http://127.0.0.1:{port}/mcp/"), token: "call-1".into() }.write(&file).unwrap();
    let mut agent = attach(Config::call(&file).unwrap(), dir);
    agent.send(initialize(1)).await;
    agent.read().await;
    agent.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await;
    agent.send(call(2)).await;
    let answer = agent.read().await;
    assert_eq!(answer["result"]["content"][0]["text"], "Bearer call-1|||who_am_i", "{answer}");
}

/// O 401 relê o arquivo da ligação, e só ele: o token completo do `.env` nunca vai.
#[tokio::test]
async fn call_bridge_rereads_the_call_file_after_401() {
    let seen = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let router = {
        let seen = seen.clone();
        axum::Router::new().route("/mcp/", axum::routing::post(move |headers: axum::http::HeaderMap| {
            let seen = seen.clone();
            async move {
                let auth = headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
                let first = { let mut seen = seen.lock().unwrap(); seen.push(auth.clone()); seen.len() == 1 };
                // O primeiro pedido cai como se o token tivesse mudado com o servidor de pé.
                if first || auth != "Bearer call-2" {
                    return (axum::http::StatusCode::UNAUTHORIZED, [("content-type", "application/json")], "{}".to_owned());
                }
                let body = json!({"jsonrpc": "2.0", "id": 1, "result": {"protocolVersion": "2025-06-18", "capabilities": {},
                    "serverInfo": {"name": "t", "version": "0"}}});
                (axum::http::StatusCode::OK, [("content-type", "application/json")], body.to_string())
            }
        }))
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move { let _ = axum::serve(listener, router).await; });
    let dir = tempfile::tempdir().unwrap();
    // Um .env com o token completo ao lado: a ponte da ligação não o lê.
    std::fs::write(dir.path().join(".env"), format!("CP_AUTH_TOKEN=full\nCP_PORT={port}\n")).unwrap();
    let file = dir.path().join("mcp-call.json");
    Credential { url: format!("http://127.0.0.1:{port}/mcp/"), token: "call-2".into() }.write(&file).unwrap();
    let mut agent = attach(Config::call(&file).unwrap(), dir);
    agent.send(initialize(1)).await;
    let answer = agent.read().await;
    assert_eq!(answer["id"], 1, "{answer}");
    assert!(answer["result"]["protocolVersion"].is_string(), "{answer}");
    assert_eq!(*seen.lock().unwrap(), ["Bearer call-2", "Bearer call-2"]);
    server.abort();
}
