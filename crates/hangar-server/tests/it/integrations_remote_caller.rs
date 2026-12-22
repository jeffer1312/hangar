//! Quem chama uma integração de outra máquina do dono (C1, C1b, C2, C3b e C7): o agente daqui vê
//! `id@apelido`, lê e escreve pela dona, e recebe erro claro quando ela está fora do ar ou é antiga.
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::Router;
use axum::routing::get;
use hangar_server::voice::machines::voice_signature;
use serde_json::{Value, json};

use crate::fake::{OWNER, SECRET, client};
use crate::mcp_integrations::{
    McpClient, MockMcpHooks, MockMcpServer, SceneBuilder, TestScene, first_text, is_error, pane_key, spawn_call,
    structured,
};

const LIMIT: Duration = Duration::from_secs(60);

pub(crate) struct Pair {
    pub(crate) owner: TestScene,
    pub(crate) caller: TestScene,
    pub(crate) mock: MockMcpServer,
    pub(crate) peers: PathBuf,
    _peers_dir: tempfile::TempDir,
}

pub(crate) fn write_peers(path: &Path, entries: &[(&str, String)]) {
    let map: serde_json::Map<String, Value> = entries
        .iter()
        .map(|(key, url)| ((*key).to_owned(), json!({"base_url": url, "token": OWNER})))
        .collect();
    std::fs::write(path, Value::Object(map).to_string()).unwrap();
}

/// A dona ("dona", apelido `notebook` no `peers.json` de quem chama) tem o Gmail; quem chama não tem nada.
pub(crate) async fn pair() -> Pair {
    let mock = MockMcpServer::start(MockMcpHooks::default()).await;
    let owner = SceneBuilder::new().build().await;
    owner.state.set_server_id("dona".into());
    owner.register_http("gmail", &mock.url());
    let peers_dir = tempfile::tempdir().unwrap();
    let peers = peers_dir.path().join("peers.json");
    write_peers(&peers, &[("notebook", format!("http://{}", owner.addr))]);
    let caller = SceneBuilder::new().peers(peers.clone()).build().await;
    caller.state.fleet.refresh(&caller.state).await;
    Pair { owner, caller, mock, peers, _peers_dir: peers_dir }
}

async fn get_json(scene: &TestScene, path: &str) -> (u16, Value) {
    let resp = client().get(format!("http://{}{path}", scene.addr)).bearer_auth(OWNER).send().await.unwrap();
    let status = resp.status().as_u16();
    (status, serde_json::from_str(&resp.text().await.unwrap()).unwrap_or(Value::Null))
}

pub(crate) async fn hide(scene: &TestScene, key: &str, hidden: bool) -> (u16, Value) {
    let resp = client()
        .put(format!("http://{}/api/integrations/remote/hidden", scene.addr))
        .bearer_auth(OWNER)
        .json(&json!({"key": key, "hidden": hidden}))
        .send()
        .await
        .unwrap();
    let status = resp.status().as_u16();
    (status, serde_json::from_str(&resp.text().await.unwrap()).unwrap_or(Value::Null))
}

async fn listed(mcp: &mut McpClient) -> Vec<Value> {
    structured(&mcp.call("integrations_list", json!({})).await)["integrations"].as_array().unwrap().clone()
}

fn find<'a>(items: &'a [Value], id: &str) -> Option<&'a Value> {
    items.iter().find(|item| item["id"] == id)
}

/// Porta que ninguém escuta: conexão recusada na hora.
pub(crate) async fn closed_port() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    format!("http://{addr}")
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_remote_caller_reads_and_writes_through_the_owner() {
    tokio::time::timeout(LIMIT, async {
        let pair = pair().await;
        let mut mcp = McpClient::open(pair.caller.addr, &[("x-hangar-key", &pane_key("s1"))]).await;

        let items = listed(&mut mcp).await;
        let gmail = find(&items, "gmail@notebook").unwrap_or_else(|| panic!("sem gmail@notebook: {items:?}"));
        assert_eq!((&gmail["status"], &gmail["where"]), (&json!("ready"), &json!("notebook")), "{gmail}");

        let tools = structured(&mcp.call("integration_tools", json!({"integration": "gmail@notebook"})).await);
        let names: Vec<&str> = tools["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
        assert!(names.contains(&"read_info") && names.contains(&"write_action"), "{tools}");

        let read = mcp
            .call("integration_call", json!({"integration": "gmail@notebook", "tool": "read_info", "arguments": {"payload": "r1"}}))
            .await;
        assert!(!is_error(&read) && first_text(&read).contains("read:r1"), "{read}");

        let mut feed = pair.owner.state.integrations.approvals.feed();
        let write = spawn_call(
            &mcp,
            90,
            "integration_call",
            json!({"integration": "gmail@notebook", "tool": "write_action", "arguments": {"payload": "w1"}}),
        );
        feed.wait_for(|feed| !feed.requests.is_empty()).await.unwrap();
        let card = feed.borrow().requests[0].clone();
        assert_eq!((card.origin.as_str(), card.tool.as_str()), ("local-test::s1", "write_action"));
        assert!(pair.mock.tool_calls().iter().all(|(name, _)| name != "write_action"), "escrita antes do cartão");
        pair.owner.answer_approval(&card.id, &card.interaction_id, "allow_once").await;

        let wrote = write.await.unwrap();
        assert!(!is_error(&wrote) && first_text(&wrote).contains("wrote:w1"), "{wrote}");
        assert_eq!(pair.mock.tool_calls().iter().filter(|(name, _)| name == "write_action").count(), 1);
    })
    .await
    .expect("prazo do teste");
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_remote_caller_voice_confirms_before_forwarding() {
    tokio::time::timeout(LIMIT, async {
        let pair = pair().await;
        let voice = voice_signature(SECRET).unwrap();
        let mut mcp = McpClient::open(pair.caller.addr, &[("x-hangar-voice", &voice)]).await;
        let args = json!({"integration": "gmail@notebook", "tool": "write_action", "arguments": {"payload": "v1"}});

        let first = structured(&mcp.call("integration_call", args.clone()).await);
        assert_eq!(first["status"], "voice_confirmation_required", "{first}");
        assert_eq!(pair.owner.state.integrations.approvals.open_count(), 0, "nada vai à dona antes do sim falado");

        // O sim falado daqui vale lá: uma confirmação só, sem cartão na dona.
        let mut confirmed = args;
        confirmed["confirmed"] = json!(true);
        let wrote = mcp.call("integration_call", confirmed).await;
        assert!(!is_error(&wrote) && first_text(&wrote).contains("wrote:v1"), "{wrote}");
        assert_eq!(pair.owner.state.integrations.approvals.open_count(), 0);
        assert_eq!(pair.mock.tool_calls().iter().filter(|(name, _)| name == "write_action").count(), 1);
    })
    .await
    .expect("prazo do teste");
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_remote_caller_owner_offline_and_outdated() {
    tokio::time::timeout(LIMIT, async {
        let pair = pair().await;
        // Hangar antigo: responde quem é, e nenhuma rota de integração entre máquinas.
        let old = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let old_url = format!("http://{}", old.local_addr().unwrap());
        let json_type = || [(axum::http::header::CONTENT_TYPE, "application/json")];
        let old_app = Router::new()
            .route("/api/peers/identificador", get(move || async move { (json_type(), r#"{"id": "antiga"}"#) }))
            .fallback(move || async move { (axum::http::StatusCode::NOT_FOUND, json_type(), r#"{"detail": "Not Found"}"#) });
        let old_task = tokio::spawn(async move { axum::serve(old, old_app).await.unwrap() });

        write_peers(&pair.peers, &[("notebook", closed_port().await), ("velho", old_url)]);
        pair.caller.state.fleet.refresh(&pair.caller.state).await;

        let (status, body) = get_json(&pair.caller, "/api/integrations/remote").await;
        assert_eq!(status, 200, "{body}");
        let machines = body.as_array().unwrap();
        let dona = machines.iter().find(|m| m["server_id"] == "dona").unwrap_or_else(|| panic!("{body}"));
        assert_eq!((&dona["name"], &dona["online"], &dona["outdated"]), (&json!("notebook"), &json!(false), &json!(false)));
        assert!(dona["last_seen"].as_str().is_some_and(|at| at.ends_with('Z')), "{dona}");
        assert_eq!((&dona["integrations"][0]["id"], &dona["integrations"][0]["hidden_here"]), (&json!("gmail"), &json!(false)));
        let antiga = machines.iter().find(|m| m["server_id"] == "antiga").unwrap_or_else(|| panic!("{body}"));
        assert_eq!((&antiga["name"], &antiga["online"], &antiga["outdated"]), (&json!("velho"), &json!(true), &json!(true)));

        let mut mcp = McpClient::open(pair.caller.addr, &[("x-hangar-key", &pane_key("s1"))]).await;
        let items = listed(&mut mcp).await;
        assert_eq!(find(&items, "gmail@notebook").map(|item| &item["status"]), Some(&json!("offline")), "{items:?}");

        let call = mcp.call("integration_call", json!({"integration": "gmail@notebook", "tool": "read_info"})).await;
        assert!(is_error(&call) && first_text(&call).starts_with("integration_owner_offline"), "{call}");
        let call = mcp.call("integration_tools", json!({"integration": "gmail@velho"})).await;
        assert!(is_error(&call) && first_text(&call).starts_with("integration_owner_outdated"), "{call}");
        let call = mcp.call("integration_call", json!({"integration": "gmail@velho", "tool": "read_info"})).await;
        assert!(is_error(&call) && first_text(&call).starts_with("integration_owner_outdated"), "{call}");
        assert!(pair.mock.tool_calls().is_empty());
        old_task.abort();
    })
    .await
    .expect("prazo do teste");
}

/// Hangar de antes das rotas entre máquinas: o roteador de integrações existe e recusa com o código dele.
async fn old_router() -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let json_type = || [(axum::http::header::CONTENT_TYPE, "application/json")];
    let app = Router::new()
        .route("/api/peers/identificador", get(move || async move { (json_type(), r#"{"id": "antiga"}"#) }))
        .route(
            "/api/integrations/{*rest}",
            axum::routing::any(move |method: axum::http::Method| async move {
                // O antigo toma `shared` por id de integração (só PATCH/DELETE) e não conhece `…/calls`.
                if method == axum::http::Method::GET {
                    (axum::http::StatusCode::METHOD_NOT_ALLOWED, json_type(), r#"{"detail": {"code": "method_not_allowed", "params": {}, "msg": "método não aceito nesta rota"}}"#)
                } else {
                    (axum::http::StatusCode::NOT_FOUND, json_type(), r#"{"detail": {"code": "not_found", "params": {}, "msg": "rota desconhecida"}}"#)
                }
            }),
        )
        .fallback(move || async move { (axum::http::StatusCode::NOT_FOUND, json_type(), r#"{"detail": "Not Found"}"#) });
    (url, tokio::spawn(async move { axum::serve(listener, app).await.unwrap() }))
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_remote_caller_old_router_is_outdated() {
    tokio::time::timeout(LIMIT, async {
        let pair = pair().await;
        let (old_url, old_task) = old_router().await;
        write_peers(&pair.peers, &[("velho", old_url)]);
        pair.caller.state.fleet.refresh(&pair.caller.state).await;

        let (_, body) = get_json(&pair.caller, "/api/integrations/remote").await;
        let antiga = body.as_array().unwrap().iter().find(|m| m["server_id"] == "antiga").unwrap_or_else(|| panic!("{body}"));
        assert_eq!((&antiga["online"], &antiga["outdated"]), (&json!(true), &json!(true)), "{antiga}");

        let mut mcp = McpClient::open(pair.caller.addr, &[("x-hangar-key", &pane_key("s1"))]).await;
        let call = mcp.call("integration_call", json!({"integration": "gmail@velho", "tool": "read_info"})).await;
        assert!(is_error(&call) && first_text(&call).starts_with("integration_owner_outdated"), "{call}");
        old_task.abort();
    })
    .await
    .expect("prazo do teste");
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_remote_caller_keeps_unreadable_cache_and_needs_server_id() {
    tokio::time::timeout(LIMIT, async {
        let pair = pair().await;
        let cache = pair.caller.state.hangar_dir.join("integrations/remote-cache.json");
        std::fs::write(&cache, "{torto").unwrap();
        pair.caller.state.fleet.refresh(&pair.caller.state).await;
        assert_eq!(std::fs::read_to_string(&cache).unwrap(), "{torto", "a volta da frota não apaga o que não leu");

        pair.caller.state.set_server_id(String::new());
        let mut mcp = McpClient::open(pair.caller.addr, &[("x-hangar-key", &pane_key("s1"))]).await;
        let call = mcp.call("integration_call", json!({"integration": "gmail@notebook", "tool": "read_info"})).await;
        assert!(is_error(&call) && first_text(&call).starts_with("integration_no_server_id"), "{call}");
        assert!(pair.mock.tool_calls().is_empty());
    })
    .await
    .expect("prazo do teste");
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_remote_caller_hidden_here_leaves_the_agent_list() {
    tokio::time::timeout(LIMIT, async {
        let pair = pair().await;
        let mut mcp = McpClient::open(pair.caller.addr, &[("x-hangar-key", &pane_key("s1"))]).await;

        let (status, body) = hide(&pair.caller, "gmail@dona", true).await;
        assert_eq!((status, &body["remote_hidden"]), (200, &json!(["gmail@dona"])), "{body}");
        assert!(find(&listed(&mut mcp).await, "gmail@notebook").is_none());
        // Escondida também não se chama: nem pelo id que o agente já tinha.
        let call = mcp.call("integration_tools", json!({"integration": "gmail@notebook"})).await;
        assert!(is_error(&call) && first_text(&call).starts_with("integration_hidden_here"), "{call}");
        let call = mcp.call("integration_call", json!({"integration": "gmail@notebook", "tool": "read_info"})).await;
        assert!(is_error(&call) && first_text(&call).starts_with("integration_hidden_here"), "{call}");
        assert!(pair.mock.tool_calls().is_empty());
        let (_, body) = get_json(&pair.caller, "/api/integrations/remote").await;
        assert_eq!(body[0]["integrations"][0]["hidden_here"], true, "{body}");

        let (status, _) = hide(&pair.caller, "sem-maquina", true).await;
        assert_eq!(status, 422);
        let (status, body) = hide(&pair.caller, "gmail@dona", false).await;
        assert_eq!((status, &body["remote_hidden"]), (200, &json!([])), "{body}");
        assert!(find(&listed(&mut mcp).await, "gmail@notebook").is_some());
    })
    .await
    .expect("prazo do teste");
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_remote_caller_unreadable_hidden_list_frees_nothing_and_recovers_alone() {
    tokio::time::timeout(LIMIT, async {
        let pair = pair().await;
        let mut mcp = McpClient::open(pair.caller.addr, &[("x-hangar-key", &pane_key("s1"))]).await;
        let file = pair.caller.state.hangar_dir.join("integrations/remote-hidden.json");
        std::fs::write(&file, "{torto").unwrap();

        // Não dá para saber se o dono a desligou aqui: não é chamada, e o agente vê o motivo.
        let call = mcp.call("integration_call", json!({"integration": "gmail@notebook", "tool": "read_info"})).await;
        assert!(is_error(&call) && first_text(&call).starts_with("integration_hidden_unreadable"), "{call}");
        assert!(pair.mock.tool_calls().is_empty());
        let items = listed(&mut mcp).await;
        let gmail = find(&items, "gmail@notebook").unwrap_or_else(|| panic!("sem gmail@notebook: {items:?}"));
        assert_eq!(gmail["status"], "error", "{gmail}");
        assert!(gmail["last_error"].as_str().is_some_and(|reason| reason.contains("remote-hidden.json")), "{gmail}");
        let (_, body) = get_json(&pair.caller, "/api/integrations/remote").await;
        assert_eq!(body[0]["integrations"][0]["hidden_here"], true, "{body}");

        // Ligar na tela responde o motivo e não grava por cima.
        let (status, body) = hide(&pair.caller, "gmail@dona", false).await;
        assert_eq!((status, &body["detail"]["code"]), (503, &json!("integration_remote_hidden_io")), "{body}");
        assert!(body["detail"]["msg"].as_str().is_some_and(|msg| msg.contains("remote-hidden.json")), "{body}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{torto");

        std::fs::write(&file, r#"{"remote_hidden": []}"#).unwrap();
        let call = mcp.call("integration_call", json!({"integration": "gmail@notebook", "tool": "read_info", "arguments": {"payload": "r1"}})).await;
        assert!(!is_error(&call), "{call}");
    })
    .await
    .expect("prazo do teste");
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_remote_caller_project_bound_follows_the_session_folder() {
    tokio::time::timeout(LIMIT, async {
        let pair = pair().await;
        pair.owner.register_http("docs", &pair.mock.url());
        pair.owner.register_http("fora", &pair.mock.url());
        // Projeto gravado com o caminho da dona; a sessão daqui (`s1`) fica numa pasta de mesmo nome noutra casa.
        for (id, project) in [("docs", "/home/outro/proj-default"), ("fora", "/home/outro/outra-coisa")] {
            let resp = client()
                .patch(format!("http://{}/api/integrations/{id}", pair.owner.addr))
                .bearer_auth(OWNER)
                .json(&json!({"projects": [project]}))
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), 200, "{}", resp.text().await.unwrap());
        }
        pair.caller.state.fleet.refresh(&pair.caller.state).await;
        let mut mcp = McpClient::open(pair.caller.addr, &[("x-hangar-key", &pane_key("s1"))]).await;

        let items = listed(&mut mcp).await;
        assert!(find(&items, "docs@notebook").is_some(), "{items:?}");
        assert!(find(&items, "fora@notebook").is_none(), "{items:?}");

        let read = mcp
            .call("integration_call", json!({"integration": "docs@notebook", "tool": "read_info", "arguments": {"payload": "p1"}}))
            .await;
        assert!(!is_error(&read) && first_text(&read).contains("read:p1"), "{read}");
        let denied = mcp.call("integration_call", json!({"integration": "fora@notebook", "tool": "read_info"})).await;
        assert!(is_error(&denied) && first_text(&denied).starts_with("integration_project_denied"), "{denied}");
    })
    .await
    .expect("prazo do teste");
}

/// Dona que recebe o POST da chamada e cai sem responder: o pedido chegou, o efeito lá é desconhecido.
async fn owner_that_drops_the_call() -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>, tokio::task::JoinHandle<()>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let posts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = posts.clone();
    let task = tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let seen = seen.clone();
            tokio::spawn(async move {
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
                    match socket.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => raw.extend_from_slice(&buf[..n]),
                    }
                }
                let head = String::from_utf8_lossy(&raw).into_owned();
                if head.starts_with("POST ") && head.contains("/calls ") {
                    seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    return;
                }
                let body = if head.contains("/api/peers/identificador") { r#"{"id": "dona"}"# } else { r#"{"integrations": []}"# };
                let reply = format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
                let _ = socket.write_all(reply.as_bytes()).await;
            });
        }
    });
    (url, posts, task)
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_remote_caller_lost_answer_is_unknown_effect_not_offline() {
    tokio::time::timeout(LIMIT, async {
        let pair = pair().await;
        let (url, posts, task) = owner_that_drops_the_call().await;
        write_peers(&pair.peers, &[("notebook", url)]);
        pair.caller.state.fleet.refresh(&pair.caller.state).await;

        let mut mcp = McpClient::open(pair.caller.addr, &[("x-hangar-key", &pane_key("s1"))]).await;
        let call = mcp.call("integration_call", json!({"integration": "gmail@notebook", "tool": "read_info"})).await;
        let text = first_text(&call);
        assert!(is_error(&call) && text.contains("confira antes de repetir") && !text.contains("não atendeu"), "{call}");
        assert!(posts.load(std::sync::atomic::Ordering::SeqCst) >= 1, "o POST chegou à dona");
        task.abort();
    })
    .await
    .expect("prazo do teste");
}
