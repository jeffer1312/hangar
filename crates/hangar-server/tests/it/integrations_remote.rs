//! Chamada repassada na dona (contrato C1, C1b, C2 e C3): outra máquina do dono lê, escreve com cartão,
//! repete o mesmo `call_id` sem segunda execução e é recusada quando a integração não é dela.
use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use axum::Router;
use hangar_integrations::{
    AuthConfig, IntegrationConfig, IntegrationShare, MemoryKeyStore, PermissionPolicy, ShareMode, Transport,
};
use hangar_server::integrations::IntegrationsService;
use hangar_server::list::hub::ListHub;
use hangar_server::routes::AppState;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool, ToolAnnotations,
};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::fake::{OWNER, client, config};

const LIMIT: Duration = Duration::from_secs(30);

#[derive(Clone, Default)]
struct Mock {
    calls: Arc<StdMutex<Vec<String>>>,
}

impl ServerHandler for Mock {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let schema = Arc::new(json!({"type": "object"}).as_object().unwrap().clone());
        Ok(ListToolsResult::with_all_items(vec![
            Tool::new("read_info", "Lê", schema.clone()).with_annotations(ToolAnnotations::new().read_only(true)),
            Tool::new("write_action", "Escreve", schema).with_annotations(ToolAnnotations::new().read_only(false)),
        ]))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let name = request.name.to_string();
        self.calls.lock().unwrap().push(name.clone());
        let payload = request.arguments.as_ref().and_then(|a| a.get("payload")).and_then(Value::as_str).unwrap_or("-");
        let text = if name == "read_info" { format!("read:{payload}") } else { format!("wrote:{payload}") };
        Ok(CallToolResponse::Complete(CallToolResult::success(vec![ContentBlock::text(text)])))
    }
}

struct Scene {
    _dir: TempDir,
    addr: SocketAddr,
    state: Arc<AppState>,
    mock: Mock,
    mock_url: String,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl Drop for Scene {
    fn drop(&mut self) {
        self.tasks.iter().for_each(tokio::task::JoinHandle::abort);
    }
}

impl Scene {
    async fn start() -> Self {
        let mock = Mock::default();
        let mcp_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mock_url = format!("http://{}/mcp", mcp_listener.local_addr().unwrap());
        let handler = mock.clone();
        let service = StreamableHttpService::new(
            move || Ok(handler.clone()),
            LocalSessionManager::default().into(),
            StreamableHttpServerConfig::default(),
        );
        let mcp_app = Router::new().nest_service("/mcp", service);
        let mcp_task = tokio::spawn(async move { axum::serve(mcp_listener, mcp_app).await.unwrap() });

        let dir = tempfile::tempdir().unwrap();
        let mut state = AppState::new(config("127.0.0.1"));
        state.server_id = "dona".into();
        state.hangar_dir = dir.path().to_owned();
        state.origins_home = dir.path().join("empty-home");
        state.devices = Arc::new(hangar_server::devices::Registry::new(dir.path().join("devices.json")));
        state.connect_devices =
            Arc::new(hangar_server::connect::devices::Store::new(dir.path().join("connect"), None));
        state.integrations = Arc::new(IntegrationsService::with_key_store(dir.path(), Arc::new(MemoryKeyStore::new())));
        state.hub = Arc::new(ListHub::with_feeds(state.vault_requests.feed(), state.integrations.approvals.feed()));
        let state = Arc::new(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = hangar_server::routes::router(state.clone()).into_make_service_with_connect_info::<SocketAddr>();
        let server_task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self { _dir: dir, addr, state, mock, mock_url, tasks: vec![mcp_task, server_task] }
    }

    fn register(&self, id: &str, share: IntegrationShare, projects: Vec<String>) {
        self.state
            .integrations
            .registry
            .create(IntegrationConfig {
                id: id.into(),
                name: format!("Integração {id}"),
                preset: None,
                enabled: true,
                transport: Transport::RemoteHttp { url: self.mock_url.clone(), header_names: Vec::new() },
                auth: AuthConfig::None,
                policy: PermissionPolicy::ReadFreeAskWrite,
                pinned: false,
                projects,
                allowed_tools: BTreeSet::new(),
                account_label: None,
                created_at: 1.0,
                updated_at: 1.0,
                share,
                login_group: None,
                login_members: Vec::new(),
            })
            .unwrap();
    }

    fn executed(&self, tool: &str) -> usize {
        self.mock.calls.lock().unwrap().iter().filter(|name| *name == tool).count()
    }

    async fn send(&self, method: reqwest::Method, path: &str, body: Option<Value>, headers: &[(&str, &str)]) -> (u16, Value) {
        let mut req = client().request(method, format!("http://{}{path}", self.addr)).bearer_auth(OWNER);
        for (name, value) in headers {
            req = req.header(*name, *value);
        }
        if let Some(body) = body {
            req = req.json(&body);
        }
        let resp = req.send().await.unwrap();
        let status = resp.status().as_u16();
        (status, serde_json::from_str(&resp.text().await.unwrap()).unwrap_or(Value::Null))
    }

    async fn call(&self, id: &str, call_id: &str, tool: &str, server_id: &str, paths: &[&str]) -> (u16, Value) {
        self.call_as(id, call_id, tool, server_id, paths, "session").await
    }

    async fn call_as(&self, id: &str, call_id: &str, tool: &str, server_id: &str, paths: &[&str], origin: &str) -> (u16, Value) {
        let body = json!({
            "call_id": call_id,
            "tool": tool,
            "arguments": {"payload": call_id},
            "caller": {"server_id": server_id, "session": "s1", "project_paths": paths, "origin": origin},
        });
        self.send(reqwest::Method::POST, &format!("/api/integrations/{id}/calls"), Some(body), &[]).await
    }

    async fn finished(&self, request_id: &str) -> Value {
        loop {
            let (status, body) =
                self.send(reqwest::Method::GET, &format!("/api/integrations/calls/{request_id}/wait"), None, &[]).await;
            assert_eq!(status, 200, "{body}");
            if !matches!(body["status"].as_str(), Some("pending" | "awaiting_approval")) {
                return body;
            }
        }
    }
}

fn everyone() -> IntegrationShare {
    IntegrationShare::default()
}

fn request_id(status: u16, body: &Value) -> String {
    assert_eq!(status, 202, "{body}");
    body["request_id"].as_str().unwrap().to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_remote_read_runs_once_per_call_id() {
    tokio::time::timeout(LIMIT, async {
        let scene = Scene::start().await;
        scene.register("gmail", everyone(), Vec::new());

        let (status, body) = scene.call("gmail", "c-read", "read_info", "notebook", &[]).await;
        let first = request_id(status, &body);
        let (status, body) = scene.call("gmail", "c-read", "read_info", "notebook", &[]).await;
        assert_eq!(request_id(status, &body), first, "mesmo call_id, mesmo request_id");

        let done = scene.finished(&first).await;
        assert_eq!(done["status"], "ok", "{done}");
        let text = done["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("read:c-read"), "{text}");

        let (status, body) = scene.call("gmail", "c-read", "read_info", "notebook", &[]).await;
        assert_eq!(request_id(status, &body), first);
        assert_eq!(scene.finished(&first).await["status"], "ok");
        assert_eq!(scene.executed("read_info"), 1, "a repetição não executa de novo");
    })
    .await
    .expect("prazo do teste");
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_remote_write_waits_for_the_card_and_runs_once() {
    tokio::time::timeout(LIMIT, async {
        let scene = Scene::start().await;
        scene.register("gmail", everyone(), Vec::new());
        let mut feed = scene.state.integrations.approvals.feed();

        let (status, body) = scene.call("gmail", "c-write", "write_action", "notebook", &[]).await;
        let id = request_id(status, &body);
        feed.wait_for(|feed| !feed.requests.is_empty()).await.unwrap();
        let card = feed.borrow().requests[0].clone();
        assert_eq!(card.origin, "notebook::s1");
        assert_eq!(card.tool, "write_action");
        assert_eq!(scene.executed("write_action"), 0, "escrita não roda antes do cartão");

        let (status, body) = scene.call("gmail", "c-write", "write_action", "notebook", &[]).await;
        assert_eq!(request_id(status, &body), id);
        assert_eq!(scene.state.integrations.approvals.open_count(), 1, "a repetição não abre outro cartão");

        let answer = json!({"interaction_id": card.interaction_id, "decision": "allow_once"});
        let (status, body) = scene
            .send(reqwest::Method::POST, &format!("/api/integrations/approvals/{}", card.id), Some(answer), &[])
            .await;
        assert_eq!(status, 200, "{body}");

        let done = scene.finished(&id).await;
        assert_eq!(done["status"], "ok", "{done}");
        assert!(done["result"]["content"][0]["text"].as_str().unwrap().contains("wrote:c-write"));
        assert_eq!(scene.executed("write_action"), 1);

        // Negada: a chamada termina `denied` e nada roda.
        let (status, body) = scene.call("gmail", "c-deny", "write_action", "notebook", &[]).await;
        let denied = request_id(status, &body);
        feed.wait_for(|feed| feed.requests.iter().any(|card| card.arguments_preview.contains("c-deny"))).await.unwrap();
        let card = feed.borrow().requests.iter().find(|card| card.arguments_preview.contains("c-deny")).unwrap().clone();
        let answer = json!({"interaction_id": card.interaction_id, "decision": "deny"});
        scene.send(reqwest::Method::POST, &format!("/api/integrations/approvals/{}", card.id), Some(answer), &[]).await;
        let done = scene.finished(&denied).await;
        assert_eq!(done["status"], "denied", "{done}");
        assert_eq!(scene.executed("write_action"), 1);
    })
    .await
    .expect("prazo do teste");
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_remote_refuses_unshared_other_project_and_guest() {
    tokio::time::timeout(LIMIT, async {
        let scene = Scene::start().await;
        scene.register("gmail", everyone(), Vec::new());
        scene.register("drive", IntegrationShare { mode: ShareMode::Only, machines: vec!["desktop".into()] }, Vec::new());
        scene.register("slack", everyone(), vec!["/home/dono/hangar".into()]);

        let (status, body) = scene.call("drive", "c1", "read_info", "notebook", &[]).await;
        assert_eq!((status, body["detail"]["code"].as_str()), (403, Some("integration_not_shared")), "{body}");
        let (status, body) =
            scene.send(reqwest::Method::GET, "/api/integrations/drive/tools?for=notebook", None, &[]).await;
        assert_eq!((status, body["detail"]["code"].as_str()), (403, Some("integration_not_shared")), "{body}");

        let (status, body) = scene.call("slack", "c2", "read_info", "notebook", &["/home/dono/outro"]).await;
        assert_eq!((status, body["detail"]["code"].as_str()), (403, Some("integration_project_denied")), "{body}");
        let (status, body) = scene.call("slack", "c3", "read_info", "notebook", &["/home/dono/hangar/crates"]).await;
        assert_eq!(scene.finished(&request_id(status, &body)).await["status"], "ok");
        let (status, body) = scene
            .send(reqwest::Method::GET, "/api/integrations/slack/tools?for=notebook&paths=/home/dono/outro", None, &[])
            .await;
        assert_eq!((status, body["detail"]["code"].as_str()), (403, Some("integration_project_denied")), "{body}");
        let path = "/api/integrations/slack/tools?for=notebook&paths=/home/dono/outro&paths=/home/dono/hangar/crates";
        let (status, body) = scene.send(reqwest::Method::GET, path, None, &[]).await;
        assert_eq!(status, 200, "{body}");

        // C1b descobre as ferramentas com o cache frio; C2 lista só o que é da máquina, sem configuração nem segredo.
        let (status, body) =
            scene.send(reqwest::Method::GET, "/api/integrations/gmail/tools?for=notebook", None, &[]).await;
        assert_eq!(status, 200, "{body}");
        let names: Vec<&str> = body["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
        assert!(names.contains(&"read_info") && names.contains(&"write_action"), "{body}");
        let (status, body) =
            scene.send(reqwest::Method::GET, "/api/integrations/shared?for=notebook&local=1", None, &[]).await;
        assert_eq!(status, 200, "{body}");
        let ids: Vec<&str> = body["integrations"].as_array().unwrap().iter().filter_map(|i| i["id"].as_str()).collect();
        assert_eq!(ids, ["gmail", "slack"]);
        assert_eq!(body["integrations"][0]["status"], "ready");
        assert!(body["integrations"][0].get("transport").is_none(), "{body}");

        // C3: o PATCH desliga o repasse e a próxima chamada já é recusada.
        let patch = json!({"share": {"mode": "none", "machines": []}});
        let (status, body) = scene.send(reqwest::Method::PATCH, "/api/integrations/gmail", Some(patch), &[]).await;
        assert_eq!((status, &body["integration"]["share"]["mode"]), (200, &json!("none")), "{body}");
        let (status, body) = scene.call("gmail", "c4", "read_info", "notebook", &[]).await;
        assert_eq!((status, body["detail"]["code"].as_str()), (403, Some("integration_not_shared")), "{body}");

        let body = json!({"call_id": "c5", "tool": "read_info", "caller": {"server_id": "notebook", "session": "s1"}});
        let (status, body) = scene
            .send(reqwest::Method::POST, "/api/integrations/slack/calls", Some(body), &[("x-hangar-guest", "1")])
            .await;
        assert_eq!((status, body["detail"]["code"].as_str()), (403, Some("integration_owner_only")), "{body}");
        assert_eq!(scene.executed("read_info"), 1, "só a chamada do projeto certo rodou");
    })
    .await
    .expect("prazo do teste");
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_remote_assistant_never_writes_even_when_always_allowed() {
    tokio::time::timeout(LIMIT, async {
        let scene = Scene::start().await;
        scene.register("gmail", everyone(), Vec::new());
        scene.state.integrations.registry.add_allowed_tool("gmail", "write_action").unwrap();

        let (status, body) = scene.call_as("gmail", "a1", "write_action", "notebook", &[], "assistant").await;
        let done = scene.finished(&request_id(status, &body)).await;
        assert_eq!((done["status"].as_str(), done["code"].as_str()), (Some("error"), Some("assistant_read_only")), "{done}");
        assert_eq!(scene.executed("write_action"), 0);
        assert_eq!(scene.state.integrations.approvals.open_count(), 0);

        // A sessão de lá usa a liberação "Sempre" como a sessão daqui.
        let (status, body) = scene.call_as("gmail", "a2", "write_action", "notebook", &[], "session").await;
        assert_eq!(scene.finished(&request_id(status, &body)).await["status"], "ok");
        assert_eq!(scene.executed("write_action"), 1);
    })
    .await
    .expect("prazo do teste");
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_remote_voice_write_needs_the_spoken_request_or_the_card() {
    tokio::time::timeout(LIMIT, async {
        let scene = Scene::start().await;
        scene.register("gmail", everyone(), Vec::new());
        let voice = |call_id: &str, confirmed: bool| {
            json!({
                "call_id": call_id,
                "tool": "write_action",
                "arguments": {"payload": call_id},
                "caller": {"server_id": "notebook", "session": "voz", "origin": "voice", "voice_confirmed": confirmed},
            })
        };

        let (status, body) = scene.send(reqwest::Method::POST, "/api/integrations/gmail/calls", Some(voice("v-yes", true)), &[]).await;
        let done = scene.finished(&request_id(status, &body)).await;
        assert_eq!(done["status"], "ok", "{done}");
        assert_eq!((scene.executed("write_action"), scene.state.integrations.approvals.open_count()), (1, 0));

        // Sem o pedido falado de lá, a escrita da voz vai para o cartão daqui.
        let mut feed = scene.state.integrations.approvals.feed();
        let (status, body) = scene.send(reqwest::Method::POST, "/api/integrations/gmail/calls", Some(voice("v-no", false)), &[]).await;
        let id = request_id(status, &body);
        feed.wait_for(|feed| !feed.requests.is_empty()).await.unwrap();
        assert_eq!(scene.executed("write_action"), 1, "nada roda antes do cartão");
        let card = feed.borrow().requests[0].clone();
        let answer = json!({"interaction_id": card.interaction_id, "decision": "deny"});
        scene.send(reqwest::Method::POST, &format!("/api/integrations/approvals/{}", card.id), Some(answer), &[]).await;
        assert_eq!(scene.finished(&id).await["status"], "denied");
    })
    .await
    .expect("prazo do teste");
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_remote_old_integration_named_shared_stays_editable() {
    tokio::time::timeout(LIMIT, async {
        let scene = Scene::start().await;
        let old = IntegrationConfig {
            id: "shared".into(),
            name: "Antiga".into(),
            preset: None,
            enabled: true,
            transport: Transport::RemoteHttp { url: scene.mock_url.clone(), header_names: Vec::new() },
            auth: AuthConfig::None,
            policy: PermissionPolicy::ReadFreeAskWrite,
            pinned: false,
            projects: Vec::new(),
            allowed_tools: BTreeSet::new(),
            account_label: None,
            created_at: 1.0,
            updated_at: 1.0,
            share: everyone(),
            login_group: None,
            login_members: Vec::new(),
        };
        let path = scene.state.integrations.registry.path().to_owned();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, json!({"version": 1, "integrations": [old]}).to_string()).unwrap();

        let (status, body) =
            scene.send(reqwest::Method::GET, "/api/integrations/shared?for=notebook", None, &[]).await;
        assert_eq!((status, &body["integrations"][0]["id"]), (200, &json!("shared")), "{body}");
        let (status, body) = scene
            .send(reqwest::Method::PATCH, "/api/integrations/shared", Some(json!({"name": "Renomeada"})), &[])
            .await;
        assert_eq!((status, &body["integration"]["name"]), (200, &json!("Renomeada")), "{body}");
        let (status, body) = scene.send(reqwest::Method::DELETE, "/api/integrations/shared", None, &[]).await;
        assert_eq!(status, 200, "{body}");
        assert!(scene.state.integrations.registry.get("shared").unwrap().is_none());
    })
    .await
    .expect("prazo do teste");
}
