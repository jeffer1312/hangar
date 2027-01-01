//! `/api/assistant/*`: só o dono, o contrato que as telas leem e o Aprovar, que envia a ação uma vez só e
//! diz quando o efeito do outro lado ficou desconhecido.
use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::Router;
use chrono::{DateTime, Utc};
use hangar_api::assistant::{CardBody, CardState, MessageKind};
use hangar_integrations::{
    AuthConfig, DiscoveredTool, IntegrationConfig, IntegrationUpdate, MemoryKeyStore, PermissionPolicy, Transport,
    config_fingerprint, format_arguments_preview,
};
use hangar_server::integrations::IntegrationsService;
use hangar_server::routes::{AppState, router};
use reqwest::Method;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ListToolsResult, PaginatedRequestParams,
    ServerCapabilities, ServerConfig, Tool, ToolAnnotations,
};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, watch};
use tokio::task::{JoinHandle, JoinSet};

use crate::fake::{OWNER, client, config};

/// O MCP de fora: `create_issue` escreve. Com `hang`, a chamada avisa que chegou e nunca responde. Com
/// `listing`, a lista das ferramentas avisa que chegou e espera o sinal abrir.
#[derive(Clone, Default)]
struct Upstream {
    calls: Arc<Mutex<Vec<String>>>,
    hang: Option<Arc<Notify>>,
    listing: Option<(Arc<Notify>, watch::Receiver<bool>)>,
}

impl ServerHandler for Upstream {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    async fn list_tools(&self, _: Option<PaginatedRequestParams>, _: RequestContext<RoleServer>) -> Result<ListToolsResult, ErrorData> {
        if let Some((entered, open)) = &self.listing {
            entered.notify_one();
            let _ = open.clone().wait_for(|open| *open).await;
        }
        let schema = Arc::new(json!({"type": "object", "properties": {"title": {"type": "string"}}}).as_object().unwrap().clone());
        Ok(ListToolsResult::with_all_items(vec![
            Tool::new("create_issue", "Cria issue", schema).with_annotations(ToolAnnotations::new().read_only(false)),
        ]))
    }

    async fn call_tool(&self, request: CallToolRequestParams, _: RequestContext<RoleServer>) -> Result<CallToolResponse, ErrorData> {
        self.calls.lock().unwrap().push(request.name.to_string());
        if let Some(entered) = &self.hang {
            entered.notify_one();
            std::future::pending::<()>().await;
        }
        Ok(CallToolResponse::Complete(CallToolResult::success(vec![ContentBlock::text("issue 1")])))
    }
}

/// Serve o MCP de fora. `json`: resposta JSON sem sessão, para a queda da conexão não virar retomada do SSE.
async fn serve_upstream(upstream: Upstream, json: bool) -> (SocketAddr, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let config = StreamableHttpServerConfig::default().with_legacy_session_mode(!json).with_json_response(json);
    let service = StreamableHttpService::new(move || Ok(upstream.clone()), LocalSessionManager::default().into(), config);
    let task = tokio::spawn(async move { axum::serve(listener, Router::new().nest_service("/mcp", service)).await.unwrap() });
    (addr, task)
}

/// Repassa as conexões ao MCP de fora; `cut` derruba todas, como a rede caindo no meio da chamada.
struct Proxy {
    addr: SocketAddr,
    accept: JoinHandle<()>,
    conns: Arc<Mutex<JoinSet<()>>>,
}

impl Proxy {
    async fn start(target: SocketAddr) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let conns = Arc::new(Mutex::new(JoinSet::new()));
        let spawned = conns.clone();
        let accept = tokio::spawn(async move {
            while let Ok((mut inbound, _)) = listener.accept().await {
                let Ok(mut outbound) = TcpStream::connect(target).await else { continue };
                spawned.lock().unwrap().spawn(async move {
                    let _ = tokio::io::copy_bidirectional(&mut inbound, &mut outbound).await;
                });
            }
        });
        Self { addr, accept, conns }
    }

    fn cut(&self) {
        self.accept.abort();
        self.conns.lock().unwrap().abort_all();
    }
}

struct Scene {
    _dir: TempDir,
    addr: SocketAddr,
    state: Arc<AppState>,
    calls: Arc<Mutex<Vec<String>>>,
    upstream_url: String,
    tasks: Vec<JoinHandle<()>>,
}

impl Scene {
    async fn new() -> Self {
        Self::with_upstream(Upstream::default(), false).await
    }

    /// `json`: o MCP de fora responde JSON sem sessão (ver `serve_upstream`).
    async fn with_upstream(upstream: Upstream, json: bool) -> Self {
        Self::build(upstream, json, false).await
    }

    /// Com o registro de sessões no ar e a lista sem pane (as pastas dos agentes ficam no teste): a escrita a um nome sem
    /// sessão recebe a recusa real do `/input`.
    async fn with_sessions() -> Self {
        Self::build(Upstream::default(), false, true).await
    }

    async fn build(upstream: Upstream, json: bool, sessions: bool) -> Self {
        let calls = upstream.calls.clone();
        let (upstream_addr, upstream_task) = serve_upstream(upstream, json).await;
        let dir = crate::physical_tempdir();
        let root = dir.path().to_path_buf();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mut cfg = config("127.0.0.1");
        cfg.listen = addr;
        let mut state = AppState::new(cfg);
        state.hangar_dir = root.clone();
        state.devices = Arc::new(hangar_server::devices::Registry::new(root.join("devices.json")));
        state.connect_devices = Arc::new(hangar_server::connect::devices::Store::new(root.join("connect"), None));
        state.integrations = Arc::new(IntegrationsService::with_key_store(&root, Arc::new(MemoryKeyStore::new())));
        if sessions {
            use hangar_server::list::bridge::{ListBridge, ListEnv, parse_dirs};
            let dirs = parse_dirs(&crate::fake::dirs_json(&root.join("home")));
            // O `true` responde vazio ao `list-panes`: nenhuma sessão com pane.
            state.list = Arc::new(ListBridge::new(ListEnv { mux: hangar_server::list::mux::Mux::with_program("true", std::time::Duration::from_secs(60)),
                capture_program: "true".into(), procs: Arc::new(hangar_server::list::procs::SystemProcs::default()), dirs },
                hangar_server::list::facts::FactsClient::new()));
            state.state = Arc::new(hangar_server::state::live::StateEnv::new(state.terminal.clone(), state.list.clone(), state.diag.clone()));
            assert!(state.state.runtime.set(Arc::new(hangar_server::runtime::gateway::RuntimeRegistry::new("instance-test".into()))).is_ok());
        }
        let state = Arc::new(state);
        let app = router(state.clone()).into_make_service_with_connect_info::<SocketAddr>();
        let server_task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self {
            _dir: dir,
            addr,
            state,
            calls,
            upstream_url: format!("http://{upstream_addr}/mcp"),
            tasks: vec![upstream_task, server_task],
        }
    }

    fn register(&self, id: &str, url: &str) -> IntegrationConfig {
        self.state.integrations.registry.create(IntegrationConfig {
            id: id.into(),
            name: format!("Integração {id}"),
            preset: None,
            enabled: true,
            transport: Transport::RemoteHttp { url: url.to_owned(), header_names: Vec::new() },
            auth: AuthConfig::None,
            policy: PermissionPolicy::ReadFreeAskWrite,
            pinned: false,
            projects: Vec::new(),
            allowed_tools: BTreeSet::new(),
            account_label: None,
            created_at: 1.0,
            updated_at: 1.0,
            share: Default::default(),
            login_group: None,
            login_members: Vec::new(),
        }).unwrap()
    }

    /// O cartão que a rodada gravaria por `assistant_propose_action`, com o `config_fingerprint` de agora.
    fn propose(&self, config: &IntegrationConfig) -> String {
        let arguments = json!({"title": "Corrigir login"});
        let card = CardBody::Action {
            integration: config.id.clone(),
            tool: "create_issue".into(),
            preview: format_arguments_preview(&arguments),
            config_fingerprint: config_fingerprint(config).iter().map(|b| format!("{b:02x}")).collect(),
            arguments,
        };
        let store = self.state.assistant.store(&self.state.hangar_dir).unwrap();
        store.add_message(MessageKind::Assistant, "", None, Some(card), at()).unwrap().card.unwrap().id
    }

    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> (u16, Value) {
        self.send(method, path, body, false).await
    }

    async fn send(&self, method: Method, path: &str, body: Option<Value>, guest: bool) -> (u16, Value) {
        let mut req = client().request(method, format!("http://{}{path}", self.addr)).bearer_auth(OWNER);
        if guest {
            req = req.header("x-hangar-guest", "1");
        }
        if let Some(body) = body {
            req = req.header("content-type", "application/json").body(body.to_string());
        }
        let resp = req.send().await.unwrap();
        let status = resp.status().as_u16();
        (status, serde_json::from_slice(&resp.bytes().await.unwrap()).unwrap_or(Value::Null))
    }

    async fn card_state(&self, id: &str) -> Value {
        let (_, body) = self.call(Method::GET, "/api/assistant/messages", None).await;
        body["messages"].as_array().unwrap().iter().find(|m| m["card"]["id"] == id).unwrap()["card"]["state"].clone()
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    async fn shutdown(self) {
        for task in &self.tasks {
            task.abort();
        }
        self.state.integrations.shutdown().await;
    }
}

/// Hora fixa das mensagens gravadas direto no banco: nada aqui depende do relógio.
fn at() -> DateTime<Utc> {
    // Data fixa futura: cartões de ação criados nos testes de rota não vencem contra o relógio da máquina.
    DateTime::parse_from_rfc3339("2099-12-15T12:00:00Z").unwrap().with_timezone(&Utc)
}

fn code(body: &Value) -> &Value {
    &body["detail"]["code"]
}

#[tokio::test(flavor = "multi_thread")]
async fn assistant_routes_refuse_guests() {
    let scene = Scene::new().await;
    let gh = scene.register("gh", &scene.upstream_url);
    let card = scene.propose(&gh);
    let approve = format!("/api/assistant/cards/{card}/approve");
    for (method, path) in [(Method::GET, "/api/assistant"), (Method::GET, "/api/assistant/messages"),
        (Method::PUT, "/api/assistant/settings"), (Method::PUT, "/api/assistant/beta"), (Method::POST, approve.as_str())] {
        let (status, body) = scene.send(method.clone(), path, None, true).await;
        assert_eq!((status, code(&body)), (403, &json!("assistant_owner_only")), "{method} {path}");
    }
    assert!(scene.calls().is_empty(), "o convidado não aprova nada");
    assert_eq!(scene.card_state(&card).await, "open");
    scene.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn assistant_routes_stay_off_outside_the_beta() {
    let scene = Scene::new().await;
    let (_, body) = scene.call(Method::GET, "/api/assistant", None).await;
    assert_eq!(body["settings"]["beta"], json!(false), "o Beta começa desligado");

    let on = json!({"enabled": true, "times": ["09:00"], "weekdays": [1], "model": "sonnet"});
    let (status, saved) = scene.call(Method::PUT, "/api/assistant/settings", Some(on.clone())).await;
    assert_eq!((status, &saved["enabled"], &saved["beta"]), (200, &json!(true), &json!(false)), "{saved}");
    for path in ["/api/assistant/messages", "/api/assistant/run"] {
        let body = (path == "/api/assistant/messages").then(|| json!({"text": "oi"}));
        let (status, reply) = scene.call(Method::POST, path, body).await;
        assert_eq!((status, code(&reply)), (409, &json!("assistant_disabled")), "ligado fora do Beta: {path}");
    }

    // O `PUT /settings` não muda o Beta: só o `PUT /beta`.
    let mut beta = on.clone();
    beta["beta"] = json!(true);
    let (status, saved) = scene.call(Method::PUT, "/api/assistant/settings", Some(beta)).await;
    assert_eq!((status, &saved["beta"]), (200, &json!(false)), "{saved}");

    let (status, body) = scene.call(Method::PUT, "/api/assistant/beta", Some(json!({"beta": true}))).await;
    assert_eq!(status, 200, "{body}");
    assert!(body["machine"].is_string() && body["integrations"].is_array(), "devolve o estado como o GET: {body}");
    assert_eq!((&body["settings"]["beta"], &body["settings"]["enabled"], &body["settings"]["configured"]),
        (&json!(true), &json!(true), &json!(true)), "só o Beta muda: {body}");
    let mut off = on.clone();
    off["beta"] = json!(false);
    let (_, saved) = scene.call(Method::PUT, "/api/assistant/settings", Some(off)).await;
    assert_eq!(saved["beta"], json!(true), "{saved}");
    let (status, _) = scene.call(Method::POST, "/api/assistant/messages", Some(json!({"text": "oi"}))).await;
    assert_eq!(status, 200);

    let (status, body) = scene.call(Method::PUT, "/api/assistant/beta", Some(json!({"beta": false, "enabled": false}))).await;
    assert_eq!((status, code(&body)), (400, &json!("assistant_invalid")), "o corpo só leva o Beta");
    scene.shutdown().await;
}

/// O interruptor do Beta não é o dono mexendo no Assistente: não marca `configured` nem liga.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_beta_route_writes_only_the_beta() {
    let scene = Scene::new().await;
    let (status, body) = scene.call(Method::PUT, "/api/assistant/beta", Some(json!({"beta": true}))).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!((&body["settings"]["beta"], &body["settings"]["enabled"], &body["settings"]["configured"]),
        (&json!(true), &json!(false), &json!(false)), "{body}");
    scene.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn assistant_routes_follow_the_client_contract() {
    let scene = Scene::new().await;
    let (status, body) = scene.call(Method::GET, "/api/assistant", None).await;
    assert_eq!(status, 200);
    assert_eq!((&body["settings"]["enabled"], &body["running"], &body["settings"]["configured"]), (&json!(false), &json!(false), &json!(false)));
    assert!(body.get("enabled").is_none(), "o ligado vem só em settings: {body}");
    assert_eq!(body["next_run_at"], Value::Null, "desligado não tem próxima rodada");
    assert!(body["machine"].is_string(), "{body}");

    for path in ["/api/assistant/messages", "/api/assistant/run"] {
        let body = (path == "/api/assistant/messages").then(|| json!({"text": "oi"}));
        let (status, reply) = scene.call(Method::POST, path, body).await;
        assert_eq!((status, code(&reply)), (409, &json!("assistant_disabled")), "{path}");
    }

    assert_eq!(scene.call(Method::PUT, "/api/assistant/beta", Some(json!({"beta": true}))).await.0, 200);
    let settings = json!({"enabled": true, "times": ["09:00"], "weekdays": [1], "model": "sonnet",
        "notes": [{"id": "n1", "text": "nota inventada pelo corpo", "at": "2026-12-15T10:00:00Z"}]});
    let (status, saved) = scene.call(Method::PUT, "/api/assistant/settings", Some(settings)).await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!((&saved["configured"], &saved["enabled"], &saved["notes"]), (&json!(true), &json!(true), &json!([])));

    let (status, message) = scene.call(Method::POST, "/api/assistant/messages", Some(json!({"text": "oi"}))).await;
    assert_eq!((status, &message["kind"], &message["text"]), (200, &json!("owner"), &json!("oi")));
    let (_, page) = scene.call(Method::GET, "/api/assistant/messages?limit=10", None).await;
    assert_eq!(page["messages"].as_array().unwrap().last().unwrap()["id"], message["id"]);
    let first = page["messages"][0]["id"].as_str().unwrap();
    assert_ne!(first, message["id"], "ligar grava a boas-vindas antes");
    let (_, newer) = scene.call(Method::GET, &format!("/api/assistant/messages?after={first}"), None).await;
    assert_eq!(newer["messages"].as_array().unwrap().iter().map(|m| &m["id"]).collect::<Vec<_>>(), [&message["id"]]);
    let (status, both) = scene.call(Method::GET, &format!("/api/assistant/messages?after={first}&before={first}"), None).await;
    assert_eq!((status, code(&both)), (400, &json!("assistant_invalid")));

    let store = scene.state.assistant.store(&scene.state.hangar_dir).unwrap();
    let task = CardBody::Task { title: "Revisar PR".into(), context: "PR 12".into(), cwd: None, provider: None, links: Vec::new(), machine: None, model: None, effort: None, account: None, send_to: None, reasons: Default::default() };
    let card = store.add_message(MessageKind::Assistant, "", None, Some(task), at()).unwrap().card.unwrap().id;
    let hide = format!("/api/assistant/cards/{card}/hide");
    let (status, hidden) = scene.call(Method::POST, &hide, None).await;
    assert_eq!((status, &hidden["state"]), (200, &json!("hidden")));
    let (status, again) = scene.call(Method::POST, &hide, None).await;
    assert_eq!((status, code(&again)), (409, &json!("assistant_card_not_open")));

    assert_eq!(scene.call(Method::GET, "/api/assistant/rounds/apagada", None).await.0, 404);
    let (status, note) = scene.call(Method::DELETE, "/api/assistant/notes/n1", None).await;
    assert_eq!((status, code(&note)), (404, &json!("assistant_note_not_found")));
    scene.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn assistant_routes_approve_sends_once() {
    let scene = Scene::new().await;
    let gh = scene.register("gh", &scene.upstream_url);
    let card = scene.propose(&gh);
    let approve = format!("/api/assistant/cards/{card}/approve");

    let (status, sent) = scene.call(Method::POST, &approve, None).await;
    assert_eq!((status, &sent["state"]), (200, &json!("sent")), "{sent}");
    assert_eq!(scene.calls(), ["create_issue"]);

    let (status, again) = scene.call(Method::POST, &approve, None).await;
    assert_eq!((status, code(&again)), (409, &json!("assistant_card_not_open")));
    assert_eq!(scene.calls(), ["create_issue"], "o segundo clique não envia de novo");
    scene.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn assistant_routes_refuse_a_card_the_integration_no_longer_accepts() {
    let scene = Scene::new().await;
    let gh = scene.register("gh", &scene.upstream_url);
    let moved = scene.propose(&gh);
    let read_only = scene.propose(&gh);

    // Outro destino depois da proposta: o `config_fingerprint` do cartão não confere mais.
    let other = Transport::RemoteHttp { url: format!("{}/outro", scene.upstream_url), header_names: Vec::new() };
    scene.state.integrations.registry.update("gh", IntegrationUpdate { transport: Some(other), ..Default::default() }).unwrap();
    let (status, body) = scene.call(Method::POST, &format!("/api/assistant/cards/{moved}/approve"), None).await;
    assert_eq!((status, code(&body)), (409, &json!("assistant_card_stale")), "{body}");
    assert_eq!(scene.card_state(&moved).await, "open", "a recusa antes de aprovar deixa o cartão aberto");
    assert!(scene.calls().is_empty(), "nada saiu para fora");

    // De volta ao destino da proposta, o mesmo cartão se aprova.
    let back = Transport::RemoteHttp { url: scene.upstream_url.clone(), header_names: Vec::new() };
    scene.state.integrations.registry.update("gh", IntegrationUpdate { transport: Some(back), ..Default::default() }).unwrap();
    let (status, body) = scene.call(Method::POST, &format!("/api/assistant/cards/{moved}/approve"), None).await;
    assert_eq!((status, &body["state"]), (200, &json!("sent")), "{body}");

    // Somente leitura não muda o fingerprint, e mesmo assim barra o envio.
    scene.state.integrations.registry.update("gh", IntegrationUpdate { policy: Some(PermissionPolicy::ReadOnly), ..Default::default() }).unwrap();
    let (status, body) = scene.call(Method::POST, &format!("/api/assistant/cards/{read_only}/approve"), None).await;
    assert_eq!((status, code(&body)), (409, &json!("assistant_card_stale")), "{body}");
    assert_eq!(scene.card_state(&read_only).await, "open");
    assert_eq!(scene.calls(), ["create_issue"], "só o cartão aprovado saiu");
    scene.shutdown().await;
}

/// A lista das ferramentas que não se lê não envia nada: 503, e o cartão continua aberto para outro clique.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_routes_keep_the_card_open_when_the_tools_cannot_be_listed() {
    let scene = Scene::new().await;
    let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let down = scene.register("down", &format!("http://{}/mcp", closed.local_addr().unwrap()));
    drop(closed);
    let card = scene.propose(&down);
    let (status, body) = scene.call(Method::POST, &format!("/api/assistant/cards/{card}/approve"), None).await;
    assert_eq!((status, code(&body)), (503, &json!("assistant_unavailable")), "{body}");
    assert_eq!(scene.card_state(&card).await, "open");
    scene.shutdown().await;
}

/// A conferência do Aprovar passa e a política muda antes do envio: o cartão venceu, e nada sai.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_routes_refuse_a_card_whose_integration_changed_before_the_send() {
    let entered = Arc::new(Notify::new());
    let (open, listing) = watch::channel(false);
    let scene = Scene::with_upstream(Upstream { listing: Some((entered.clone(), listing)), ..Default::default() }, false).await;
    let gh = scene.register("gh", &scene.upstream_url);
    let card = scene.propose(&gh);

    let approve = {
        let (addr, card) = (scene.addr, card.clone());
        tokio::spawn(async move {
            let resp = client().post(format!("http://{addr}/api/assistant/cards/{card}/approve")).bearer_auth(OWNER).send().await.unwrap();
            (resp.status().as_u16(), resp.json::<Value>().await.unwrap())
        })
    };
    // A conferência já leu a configuração e espera a lista das ferramentas: a integração passa a Somente leitura.
    entered.notified().await;
    scene.state.integrations.registry.update("gh", IntegrationUpdate { policy: Some(PermissionPolicy::ReadOnly), ..Default::default() }).unwrap();
    open.send_replace(true);
    let (status, body) = approve.await.unwrap();
    assert_eq!((status, code(&body)), (409, &json!("assistant_card_stale")), "{body}");
    assert_eq!(scene.card_state(&card).await, "failed");
    assert!(scene.calls().is_empty(), "nada saiu para fora");
    scene.shutdown().await;
}

/// Registro de integrações ilegível não é integração removida: 503, e o cartão continua aberto para outro clique.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_routes_answer_unavailable_when_the_integrations_registry_is_unreadable() {
    let scene = Scene::new().await;
    let gh = scene.register("gh", &scene.upstream_url);
    let card = scene.propose(&gh);
    std::fs::write(scene.state.integrations.registry.path(), b"{").unwrap();
    let (status, body) = scene.call(Method::POST, &format!("/api/assistant/cards/{card}/approve"), None).await;
    assert_eq!((status, code(&body)), (503, &json!("assistant_unavailable")), "{body}");
    assert_eq!(scene.card_state(&card).await, "open");
    assert!(scene.calls().is_empty(), "nada saiu para fora");
    scene.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn assistant_routes_mark_a_send_cut_midway_as_uncertain() {
    let entered = Arc::new(Notify::new());
    let scene = Scene::with_upstream(Upstream { hang: Some(entered.clone()), ..Default::default() }, true).await;
    let upstream: SocketAddr = scene.upstream_url.trim_start_matches("http://").trim_end_matches("/mcp").parse().unwrap();
    let proxy = Proxy::start(upstream).await;
    let gh = scene.register("gh", &format!("http://{}/mcp", proxy.addr));
    let card = scene.propose(&gh);

    let approve = {
        let (addr, card) = (scene.addr, card.clone());
        tokio::spawn(async move {
            let resp = client().post(format!("http://{addr}/api/assistant/cards/{card}/approve")).bearer_auth(OWNER).send().await.unwrap();
            (resp.status().as_u16(), resp.json::<Value>().await.unwrap())
        })
    };
    entered.notified().await;
    proxy.cut();
    let (status, body) = approve.await.unwrap();
    assert_eq!((status, &body["state"]), (200, &json!("uncertain")), "{body}");
    assert!(body["error"].as_str().is_some_and(|e| !e.is_empty()), "{body}");
    assert_eq!(scene.calls(), ["create_issue"]);
    scene.shutdown().await;
}


/// O GET leva a próxima rodada calculada no servidor e as integrações: Gmail, Google Agenda e Slack sempre, as
/// ausentes como `not_connected`, e as outras do servidor depois, sem logo.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_status_sends_the_next_run_and_the_integrations() {
    let scene = Scene::new().await;
    let (status, body) = scene.call(Method::GET, "/api/assistant", None).await;
    assert_eq!(status, 200);
    assert_eq!(body["next_run_at"], Value::Null, "desligado não tem próxima rodada: {body}");
    assert_eq!(body["integrations"], json!([
        {"id": "google-gmail", "name": "Gmail", "logo": "gmail", "status": "not_connected", "readable": false, "used": true},
        {"id": "google-calendar", "name": "Google Agenda", "logo": "googlecalendar", "status": "not_connected", "readable": false, "used": true},
        {"id": "slack", "name": "Slack", "logo": "slack", "status": "not_connected", "readable": false, "used": true},
    ]));

    scene.register("gh", &scene.upstream_url);
    scene.state.integrations.registry.create(IntegrationConfig {
        id: "gmail".into(),
        name: "Gmail pessoal".into(),
        preset: Some("google-gmail".into()),
        enabled: true,
        transport: Transport::RemoteHttp { url: "https://gmailmcp.googleapis.com/mcp/v1self".into(), header_names: Vec::new() },
        auth: AuthConfig::None,
        policy: PermissionPolicy::ReadFreeAskWrite,
        pinned: false,
        projects: Vec::new(),
        allowed_tools: BTreeSet::new(),
        account_label: None,
        created_at: 1.0,
        updated_at: 1.0,
        share: Default::default(),
        login_group: None,
        login_members: Vec::new(),
    }).unwrap();
    let read = DiscoveredTool { name: "search_threads".into(), description: None, input_schema: json!({}), read_only_hint: Some(true) };
    scene.state.integrations.tools_cache.set("gmail", vec![read]);
    assert_eq!(scene.call(Method::PUT, "/api/assistant/beta", Some(json!({"beta": true}))).await.0, 200);
    let settings = json!({"enabled": true, "times": ["09:00"], "weekdays": [0, 1, 2, 3, 4, 5, 6], "model": "sonnet"});
    let (status, saved) = scene.call(Method::PUT, "/api/assistant/settings", Some(settings)).await;
    assert_eq!(status, 200, "{saved}");
    let enabled_at = DateTime::parse_from_rfc3339(saved["enabled_at"].as_str().unwrap()).unwrap();

    let (_, body) = scene.call(Method::GET, "/api/assistant", None).await;
    let raw = body["next_run_at"].as_str().expect("ligado tem próxima rodada");
    assert!(raw.ends_with('Z'), "UTC: {raw}");
    let next = DateTime::parse_from_rfc3339(raw).unwrap();
    // Todo dia às 09:00 no fuso da máquina: o primeiro horário depois do ligar, em até um dia (e a hora da troca de horário).
    assert!(next > enabled_at && next <= enabled_at + chrono::Duration::hours(25), "{next} depois de {enabled_at}");
    assert_eq!(body["integrations"], json!([
        {"id": "gmail", "name": "Gmail pessoal", "logo": "gmail", "status": "connected", "readable": true, "used": true},
        {"id": "google-calendar", "name": "Google Agenda", "logo": "googlecalendar", "status": "not_connected", "readable": false, "used": true},
        {"id": "slack", "name": "Slack", "logo": "slack", "status": "not_connected", "readable": false, "used": true},
        {"id": "gh", "name": "Integração gh", "logo": null, "status": "connected", "readable": false, "used": true},
    ]));
    scene.shutdown().await;
}

/// O resumo da manhã chega marcado; a mensagem comum, não.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_messages_mark_the_morning_summary() {
    let scene = Scene::new().await;
    let store = scene.state.assistant.store(&scene.state.hangar_dir).unwrap();
    let summary = store.add_post("**Bom dia!**\n- [Revisar](assistant-card:abc)", None, true, Vec::new(), Vec::new(), None, at()).unwrap();
    let plain = store.add_message(MessageKind::Assistant, "oi", None, None, at()).unwrap();
    let (status, page) = scene.call(Method::GET, "/api/assistant/messages", None).await;
    assert_eq!(status, 200);
    let summary_of = |id: &str| page["messages"].as_array().unwrap().iter().find(|m| m["id"] == id).unwrap()["summary"].clone();
    assert_eq!((summary_of(&summary.id), summary_of(&plain.id)), (json!(true), json!(false)), "{page}");
    assert_eq!(store.last_summary().unwrap().map(|m| m.id), Some(summary.id));
    scene.shutdown().await;
}

/// Liga o Assistente no Beta, como o dono faria pelas telas.
async fn turn_on(scene: &Scene) {
    let on = json!({"enabled": true, "times": ["09:00"], "weekdays": [1], "model": "sonnet"});
    assert_eq!(scene.call(Method::PUT, "/api/assistant/settings", Some(on)).await.0, 200);
    assert_eq!(scene.call(Method::PUT, "/api/assistant/beta", Some(json!({"beta": true}))).await.0, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn assistant_routes_keep_owner_attachments_in_the_assistant_vault() {
    let scene = Scene::new().await;
    turn_on(&scene).await;
    let png = b"\x89PNG fake".to_vec();
    let uploaded = client().post(format!("http://{}/api/assistant/uploads", scene.addr)).bearer_auth(OWNER)
        .header("x-filename", "print.png").header("content-type", "image/png").body(png.clone()).send().await.unwrap();
    assert_eq!(uploaded.status(), 200);
    let file = uploaded.json::<Value>().await.unwrap()["file"].as_str().unwrap().to_owned();
    assert!(file.ends_with(".png") && !file.contains('/'), "{file}");

    let served = client().get(format!("http://{}/api/assistant/uploads/{file}", scene.addr)).bearer_auth(OWNER).send().await.unwrap();
    assert_eq!(served.status(), 200);
    assert_eq!(served.bytes().await.unwrap().to_vec(), png);
    let guest = client().get(format!("http://{}/api/assistant/uploads/{file}", scene.addr)).bearer_auth(OWNER)
        .header("x-hangar-guest", "1").send().await.unwrap();
    assert_eq!(guest.status(), 403, "anexo do dono não sai para convidado");

    let (status, message) = scene.call(Method::POST, "/api/assistant/messages", Some(json!({"text": "", "attachments": [file]}))).await;
    assert_eq!(status, 200, "{message}");
    assert_eq!(message["attachments"], json!([file]));
    let (_, listed) = scene.call(Method::GET, "/api/assistant/messages", None).await;
    assert_eq!(listed["messages"].as_array().unwrap().last().unwrap()["attachments"], json!([file]));

    for name in ["../../assistant/assistant.sqlite3", "/etc/passwd", "nao-enviado.png"] {
        let (status, body) = scene.call(Method::POST, "/api/assistant/messages", Some(json!({"text": "oi", "attachments": [name]}))).await;
        assert_eq!((status, code(&body)), (400, &json!("assistant_attachment_unknown")), "{name}");
    }
    scene.shutdown().await;
}

/// Anexos demais ou Assistente desligado recusam antes de abrir qualquer arquivo do cofre.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_messages_refuse_attachments_before_opening_the_vault() {
    let scene = Scene::new().await;
    let (status, body) = scene.call(Method::POST, "/api/assistant/messages", Some(json!({"text": "oi", "attachments": ["nao-enviado.png"]}))).await;
    assert_eq!((status, code(&body)), (409, &json!("assistant_disabled")), "desligado não confere o cofre: {body}");
    turn_on(&scene).await;
    let many: Vec<String> = (0..11).map(|n| format!("{n}.png")).collect();
    let (status, body) = scene.call(Method::POST, "/api/assistant/messages", Some(json!({"text": "oi", "attachments": many}))).await;
    assert_eq!((status, code(&body)), (400, &json!("assistant_invalid")), "{body}");
    scene.shutdown().await;
}

/// Corpo declarado acima do teto no anexo do Assistente: a mesma recusa em JSON do anexo de sessão.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_upload_over_the_cap_answers_the_upload_json() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let scene = Scene::new().await;
    let mut stream = TcpStream::connect(scene.addr).await.unwrap();
    stream.write_all(format!("POST /api/assistant/uploads HTTP/1.1\r\nHost: h\r\nAuthorization: Bearer {OWNER}\r\nContent-Length: 104857601\r\n\r\nx").as_bytes())
        .await.unwrap();
    let mut seen = Vec::new();
    let mut chunk = [0u8; 1024];
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while !String::from_utf8_lossy(&seen).contains("erro_arquivo_grande") {
            let n = stream.read(&mut chunk).await.unwrap();
            assert!(n > 0, "a conexão fechou antes da resposta: {}", String::from_utf8_lossy(&seen));
            seen.extend_from_slice(&chunk[..n]);
        }
    }).await.expect("a recusa não chegou");
    let text = String::from_utf8_lossy(&seen).to_lowercase();
    assert!(text.starts_with("http/1.1 413") && text.contains("content-type: application/json"), "{text}");
    scene.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn assistant_routes_start_records_the_session_the_client_opened() {
    let scene = Scene::new().await;
    let store = scene.state.assistant.store(&scene.state.hangar_dir).unwrap();
    let task = |title: &str| CardBody::Task { title: title.into(), context: "Revise o PR".into(), cwd: None, provider: None, links: Vec::new(), machine: None, model: None, effort: None, account: None, send_to: None, reasons: Default::default() };
    let named = store.add_message(MessageKind::Assistant, "", None, Some(task("Revisar 1")), at()).unwrap().card.unwrap().id;
    let bare = store.add_message(MessageKind::Assistant, "", None, Some(task("Revisar 2")), at()).unwrap().card.unwrap().id;

    let (status, card) = scene.call(Method::POST, &format!("/api/assistant/cards/{named}/start"), Some(json!({"session": "revisar"}))).await;
    assert_eq!((status, &card["state"], &card["session"]), (200, &json!("started"), &json!("revisar")), "{card}");
    let (status, card) = scene.call(Method::POST, &format!("/api/assistant/cards/{bare}/start"), None).await;
    assert_eq!((status, &card["state"], &card["session"]), (200, &json!("started"), &Value::Null), "cliente antigo inicia sem corpo: {card}");
    let opened = store.add_message(MessageKind::Assistant, "", None, Some(task("Revisar 3")), at()).unwrap().card.unwrap().id;
    let body = json!({"session": "pmedico", "opened": {"machine": "notebook", "provider": "claude", "account": "/h/.claude"}});
    let (status, card) = scene.call(Method::POST, &format!("/api/assistant/cards/{opened}/start"), Some(body)).await;
    assert_eq!((status, &card["opened"]["account"]), (200, &json!("/h/.claude")), "{card}");
    let remote = store.add_message(MessageKind::Assistant, "", None, Some(task("Revisar 4")), at()).unwrap().card.unwrap().id;
    let (status, card) = scene.call(Method::POST, &format!("/api/assistant/cards/{remote}/start"), Some(json!({"session": "notebook::pmedico"}))).await;
    assert_eq!((status, &card["session"]), (200, &json!("notebook::pmedico")), "aberta noutra máquina: {card}");
    scene.shutdown().await;
}

/// Descartar esconde com o motivo e o Desfazer volta a aberto; o Mandar sem sessão para receber é recusado com o cartão
/// aberto, e o que vai a uma sessão que não está viva volta a `open` com a recusa da tool `send`.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_routes_dismiss_restore_and_fail_a_send_without_a_live_session() {
    let scene = Scene::new().await;
    let store = scene.state.assistant.store(&scene.state.hangar_dir).unwrap();
    let task = CardBody::Task { title: "Revisar".into(), context: "Revise o PR".into(), cwd: None, provider: None, links: Vec::new(), machine: None, model: None, effort: None, account: None, send_to: None, reasons: Default::default() };
    let card = store.add_message(MessageKind::Assistant, "", None, Some(task), at()).unwrap().card.unwrap().id;
    let path = |action: &str| format!("/api/assistant/cards/{card}/{action}");

    let (status, refused) = scene.call(Method::POST, &path("dismiss"), Some(json!({"reason": "talvez"}))).await;
    assert_eq!((status, code(&refused)), (400, &json!("assistant_invalid")));
    let (status, hidden) = scene.call(Method::POST, &path("dismiss"), Some(json!({"reason": "never", "dismissal": "d1"}))).await;
    assert_eq!((status, &hidden["state"], &hidden["dismissed"], &hidden["dismissal"]), (200, &json!("hidden"), &json!("never"), &json!("d1")), "{hidden}");
    assert_eq!(store.never_suggest_titles(30).unwrap(), ["Revisar"]);
    let (status, stale) = scene.call(Method::POST, &path("restore"), Some(json!({"dismissal": "outro"}))).await;
    assert_eq!((status, code(&stale)), (409, &json!("assistant_card_not_dismissed")), "o Desfazer de outro descarte: {stale}");
    let (status, back) = scene.call(Method::POST, &path("restore"), Some(json!({"dismissal": "d1"}))).await;
    assert_eq!((status, &back["state"], back.get("dismissed")), (200, &json!("open"), None), "{back}");
    let (status, again) = scene.call(Method::POST, &path("restore"), Some(json!({"dismissal": "d1"}))).await;
    assert_eq!((status, code(&again)), (409, &json!("assistant_card_not_dismissed")));

    let (status, refused) = scene.call(Method::POST, &path("send"), None).await;
    assert_eq!((status, code(&refused)), (400, &json!("assistant_invalid")), "o Mandar diz a sessão que a tela mostra: {refused}");
    let (status, refused) = scene.call(Method::POST, &path("send"), Some(json!({"session": ""}))).await;
    assert_eq!((status, code(&refused)), (400, &json!("assistant_invalid")), "{refused}");
    assert_eq!(store.card(&card).unwrap().state, CardState::Open, "a recusa não gasta o cartão");
    // Sem o registro de sessões a rota da sessão responde 503, recusa sem a prova de que nada entrou na fila: o cartão
    // fica incerto e não aceita outro Mandar (a sessão inexistente de verdade reabre: `assistant_routes_send_to_a_name_without_session_reopens_the_card`).
    let (status, failed) = scene.call(Method::POST, &path("send"), Some(json!({"session": "nao-existe"}))).await;
    assert_eq!((status, &failed["state"]), (200, &json!("uncertain")), "{failed}");
    assert!(failed["error"].as_str().is_some_and(|error| !error.is_empty()), "{failed}");
    let (status, again) = scene.call(Method::POST, &path("send"), Some(json!({"session": "outra-que-nao-existe"}))).await;
    assert_eq!(status, 409, "o incerto não manda de novo: {again}");
    scene.shutdown().await;
}

/// Com o registro de sessões no ar, o Mandar a um nome sem sessão volta a aberto: o `/input` prova que nada entrou na fila
/// (`erro_sessao_recado_nao_enfileirado`), e o Mandar pode ser repetido.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_routes_send_to_a_name_without_session_reopens_the_card() {
    let scene = Scene::with_sessions().await;
    let store = scene.state.assistant.store(&scene.state.hangar_dir).unwrap();
    let task = CardBody::Task { title: "Revisar".into(), context: "Revise o PR".into(), cwd: None, provider: None, links: Vec::new(), machine: None, model: None, effort: None, account: None, send_to: None, reasons: Default::default() };
    let card = store.add_message(MessageKind::Assistant, "", None, Some(task), at()).unwrap().card.unwrap().id;
    let path = format!("/api/assistant/cards/{card}/send");
    let (status, failed) = scene.call(Method::POST, &path, Some(json!({"session": "ghost"}))).await;
    assert_eq!((status, &failed["state"]), (200, &json!("open")), "{failed}");
    assert!(failed["error"].as_str().is_some_and(|error| !error.is_empty()), "{failed}");
    let (status, again) = scene.call(Method::POST, &path, Some(json!({"session": "ghost"}))).await;
    assert_eq!((status, &again["state"]), (200, &json!("open")), "o Mandar recusado pode ser repetido: {again}");

    let sidecars = scene.state.hangar_dir.join("home/.hangar/claude-headless");
    std::fs::create_dir_all(&sidecars).unwrap();
    std::fs::write(sidecars.join("medida.json"), json!({"name": "medida", "key": "e".repeat(32), "cwd": "/w",
        "session_id": "00000000-0000-4000-8000-000000000004", "bench_env": "clean"}).to_string()).unwrap();
    let (status, refused) = scene.call(Method::POST, &path, Some(json!({"session": "medida"}))).await;
    assert_eq!((status, &refused["state"]), (200, &json!("open")), "a sessão da bancada só se acompanha: {refused}");
    assert!(refused["error"].as_str().is_some_and(|error| error.contains("medida") && !error.contains("assistant_")), "{refused}");
    scene.shutdown().await;
}

/// O PUT grava só o que veio: o cliente que não conhece as instruções não as apaga. A integração tirada do Assistente
/// sai `used: false`, e a visão traz os sete dias.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_settings_keep_what_the_put_left_out_and_overview_has_the_week() {
    let scene = Scene::new().await;
    scene.register("gh", &scene.upstream_url);
    let (status, saved) = scene.call(Method::PUT, "/api/assistant/settings",
        Some(json!({"instructions": "  Seja curto  ", "excluded_integrations": ["gh", "gh"]}))).await;
    assert_eq!(status, 200, "{saved}");
    let (_, saved) = scene.call(Method::PUT, "/api/assistant/settings", Some(json!({"model": "opus"}))).await;
    assert_eq!((&saved["instructions"], &saved["model"], &saved["excluded_integrations"]), (&json!("Seja curto"), &json!("opus"), &json!(["gh"])));
    let (status, refused) = scene.call(Method::PUT, "/api/assistant/settings", Some(json!({"instructions": "x".repeat(2001)}))).await;
    assert_eq!((status, code(&refused)), (400, &json!("assistant_invalid")));
    let (_, status_body) = scene.call(Method::GET, "/api/assistant", None).await;
    let gh = status_body["integrations"].as_array().unwrap().iter().find(|i| i["id"] == "gh").unwrap();
    assert_eq!(gh["used"], false);
    let (status, overview) = scene.call(Method::GET, "/api/assistant/overview", None).await;
    assert_eq!(status, 200, "{overview}");
    let days = overview["days"].as_array().unwrap();
    assert_eq!(days.len(), 7);
    assert!(days.iter().all(|d| d["date"].as_str().is_some_and(|date| date.len() == 10)), "{overview}");
    scene.shutdown().await;
}

/// Ligar para o dono no urgente começa desligado, grava só como verdadeiro ou falso e fica quando o `PUT` não o traz.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_settings_keep_call_owner_urgent_and_refuse_a_non_bool() {
    let scene = Scene::new().await;
    let (_, body) = scene.call(Method::GET, "/api/assistant", None).await;
    assert_eq!(body["settings"]["call_owner_urgent"], json!(false), "{body}");
    let (status, saved) = scene.call(Method::PUT, "/api/assistant/settings", Some(json!({"call_owner_urgent": true}))).await;
    assert_eq!((status, &saved["call_owner_urgent"]), (200, &json!(true)), "{saved}");
    let (_, saved) = scene.call(Method::PUT, "/api/assistant/settings", Some(json!({"whatsapp_notify": true}))).await;
    assert_eq!(saved["call_owner_urgent"], json!(true), "o PUT sem o campo não o desliga: {saved}");
    let (status, refused) = scene.call(Method::PUT, "/api/assistant/settings", Some(json!({"call_owner_urgent": "sim"}))).await;
    assert_eq!((status, code(&refused)), (400, &json!("assistant_invalid")), "{refused}");
    let (_, body) = scene.call(Method::GET, "/api/assistant", None).await;
    assert_eq!(body["settings"]["call_owner_urgent"], json!(true), "a recusa não grava");
    scene.shutdown().await;
}

/// A tela do WhatsApp lê os números da semana e grava os vigiados de um número sem mexer no outro; o convidado não chega.
/// O `number` do topo vale para os contatos: sem ele no contato, o servidor preenche; com outro, recusa.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_whatsapp_routes_keep_each_number_s_watched_contacts() {
    let scene = Scene::new().await;
    let ana = json!({"jid": "5511999990012@s.whatsapp.net", "name": "Ana", "mode": "reply"});
    let (status, saved) = scene.call(Method::PUT, "/api/assistant/whatsapp/watched", Some(json!({"number": "agent", "contacts": [ana]}))).await;
    assert_eq!(status, 200, "{saved}");
    let mae = json!({"jid": "5511999990013@s.whatsapp.net", "name": "Mãe", "mode": "notify"});
    let (_, saved) = scene.call(Method::PUT, "/api/assistant/whatsapp/watched", Some(json!({"number": "personal", "contacts": [mae]}))).await;
    let numbers: Vec<(&Value, &Value)> = saved["watched_contacts"].as_array().unwrap().iter().map(|c| (&c["number"], &c["jid"])).collect();
    assert_eq!(numbers, [(&json!("agent"), &ana["jid"]), (&json!("personal"), &mae["jid"])], "{saved}");
    assert_eq!((&saved["requests_week"], &saved["text_decisions_week"], &saved["calls_week"]), (&json!(0), &json!(0), &json!(0)));
    let reply = json!({"jid": "5511999990013@s.whatsapp.net", "name": "Mãe", "mode": "reply"});
    let (status, refused) = scene.call(Method::PUT, "/api/assistant/whatsapp/watched", Some(json!({"number": "personal", "contacts": [reply]}))).await;
    assert_eq!((status, code(&refused)), (400, &json!("assistant_invalid")), "o pessoal não responde");
    let other = json!({"number": "agent", "jid": "5511999990013@s.whatsapp.net", "name": "Mãe", "mode": "notify"});
    let (status, refused) = scene.call(Method::PUT, "/api/assistant/whatsapp/watched", Some(json!({"number": "personal", "contacts": [other]}))).await;
    assert_eq!((status, code(&refused)), (400, &json!("assistant_invalid")), "contato de outro número não entra: {refused}");
    let same = json!({"number": "personal", "jid": "5511999990013@s.whatsapp.net", "name": "Mãe", "mode": "draft"});
    let (status, saved) = scene.call(Method::PUT, "/api/assistant/whatsapp/watched", Some(json!({"number": "personal", "contacts": [same]}))).await;
    let personal: Vec<&Value> = saved["watched_contacts"].as_array().unwrap().iter().filter(|c| c["number"] == "personal").collect();
    assert_eq!((status, personal.len(), &personal[0]["mode"]), (200, 1, &json!("draft")), "o contato como as telas mandam: {saved}");
    let (status, read) = scene.call(Method::GET, "/api/assistant/whatsapp", None).await;
    assert_eq!((status, &read["watched_contacts"]), (200, &saved["watched_contacts"]));
    let (status, unignored) = scene.call(Method::POST, "/api/assistant/whatsapp/unignore", Some(json!({"jid": "5511999990077@s.whatsapp.net"}))).await;
    assert_eq!((status, &unignored["ignored"]), (200, &json!([])));
    for (method, path) in [(Method::GET, "/api/assistant/whatsapp"), (Method::PUT, "/api/assistant/whatsapp/watched")] {
        let (status, body) = scene.send(method.clone(), path, Some(json!({"number": "agent", "contacts": []})), true).await;
        assert_eq!((status, code(&body)), (403, &json!("assistant_owner_only")), "{method} {path}");
    }
    scene.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn assistant_routes_serve_and_change_pendings() {
    let scene = Scene::with_sessions().await;
    let store = scene.state.assistant.store(&scene.state.hangar_dir).unwrap();
    let gh = scene.register("gh", &scene.upstream_url);
    let draft = |text: &str| json!({"title": "Corrigir login", "text": text});
    let action = |integration: &str, fingerprint: String| CardBody::Action {
        integration: integration.into(),
        tool: "create_issue".into(),
        arguments: draft("Olho às 15h"),
        preview: format_arguments_preview(&draft("Olho às 15h")),
        config_fingerprint: fingerprint,
    };
    let fingerprint = config_fingerprint(&gh).iter().map(|b| format!("{b:02x}")).collect::<String>();
    let reply_card = store.add_message(MessageKind::Assistant, "", None, Some(action("gh", fingerprint)), at()).unwrap().card.unwrap().id;
    let gone = store.add_message(MessageKind::Assistant, "", None, Some(action("removida", "abc".into())), at()).unwrap().card.unwrap().id;
    let task = CardBody::Task { title: "t".into(), context: "c".into(), cwd: None, provider: None, links: Vec::new(), machine: None, model: None, effort: None, account: None, send_to: None, reasons: Default::default() };
    let task_card = store.add_message(MessageKind::Assistant, "", None, Some(task), at()).unwrap().card.unwrap().id;
    let track = |key: &str| hangar_assistant::Track {
        key: key.into(), kind: hangar_api::assistant::PendingKind::Waiting, source: "slack".into(), who: None,
        title: format!("Assunto {key}"), why: "DM há 5 h".into(), quote: None, link: None, at: "2026-12-15T08:00:00Z".into(),
        session: None, reply_card: None, task_card: None, ask: None, stale: None, urgent: false, owed: None,
    };
    let (first, _) = store.track_pending(track("a"), at()).unwrap();
    let (second, _) = store.track_pending(track("b"), at()).unwrap();
    store.add_post("Bom dia", None, true, vec![first.id.clone()], Vec::new(), None, at()).unwrap();

    let (status, body) = scene.call(Method::GET, "/api/assistant/messages", None).await;
    assert_eq!(status, 200);
    let cited: Vec<&str> = body["pendings"].as_array().unwrap().iter().map(|p| p["id"].as_str().unwrap()).collect();
    assert_eq!(cited, [first.id.as_str()], "só as citadas pelas mensagens devolvidas: {body}");
    let (_, body) = scene.call(Method::GET, &format!("/api/assistant/pendings?ids={},nao-existe", second.id), None).await;
    assert_eq!(body["pendings"].as_array().unwrap().len(), 1, "{body}");
    let (status, body) = scene.call(Method::GET, "/api/assistant/pendings", None).await;
    assert_eq!((status, code(&body)), (400, &json!("assistant_invalid")), "sem ids: {body}");
    let (_, body) = scene.call(Method::GET, "/api/assistant/pendings?state=open", None).await;
    let open: Vec<&str> = body["pendings"].as_array().unwrap().iter().map(|p| p["id"].as_str().unwrap()).collect();
    assert_eq!(open, [second.id.as_str(), first.id.as_str()], "{body}");
    let (status, body) = scene.call(Method::GET, "/api/assistant/pendings?state=resolved", None).await;
    assert_eq!((status, code(&body)), (400, &json!("assistant_invalid")), "{body}");
    let answer = format!("/api/assistant/pendings/{}/answer", first.id);
    let (status, body) = scene.call(Method::POST, &answer, Some(json!({"text": "Aprovo", "reply": "10"}))).await;
    assert_eq!((status, code(&body)), (409, &json!("assistant_ask_moved")), "sem pergunta não há a quem responder: {body}");
    let (status, body) = scene.call(Method::POST, &answer, Some(json!({"text": "  ", "reply": "10"}))).await;
    assert_eq!((status, code(&body)), (400, &json!("assistant_invalid")), "{body}");
    let asked = hangar_assistant::Track {
        ask: Some(hangar_api::assistant::PendingAsk { session: "sumiu".into(), question: "Aprova?".into(), answers: vec!["Aprovo".into()], reply: "10".into() }),
        ..track("c")
    };
    let (asked, _) = store.track_pending(asked, at()).unwrap();
    let answer = format!("/api/assistant/pendings/{}/answer", asked.id);
    let (status, body) = scene.call(Method::POST, &answer, Some(json!({"text": "Aprovo", "reply": "9"}))).await;
    assert_eq!((status, code(&body)), (409, &json!("assistant_ask_moved")), "a tela mostrava outra pergunta: {body}");
    let (status, body) = scene.call(Method::POST, &answer, Some(json!({"text": "Aprovo", "reply": "10"}))).await;
    assert_eq!((status, code(&body)), (409, &json!("assistant_ask_gone")), "{body}");
    assert!(store.open_pendings(at()).unwrap().iter().any(|p| p.id == asked.id), "a recusada continua aberta");

    let (status, snoozed) = scene.call(Method::POST, &format!("/api/assistant/pendings/{}/snooze", first.id), Some(json!({"until": "tomorrow"}))).await;
    assert_eq!((status, &snoozed["state"]), (200, &json!("snoozed")), "{snoozed}");
    assert!(snoozed["snooze_until"].is_string(), "{snoozed}");
    let (status, _) = scene.call(Method::POST, &format!("/api/assistant/pendings/{}/snooze", first.id), Some(json!({"until": "never"}))).await;
    assert_eq!(status, 400);
    let (status, resolved) = scene.call(Method::POST, &format!("/api/assistant/pendings/{}/resolve", first.id), None).await;
    assert_eq!((status, &resolved["state"], &resolved["resolved_reason"]), (200, &json!("resolved"), &Value::Null), "{resolved}");
    let (status, muted) = scene.call(Method::POST, &format!("/api/assistant/pendings/{}/mute", second.id), None).await;
    assert_eq!((status, &muted["state"]), (200, &json!("dismissed")), "{muted}");
    assert!(store.settings().unwrap().instructions.is_empty(), "dispensar não escreve nas instruções");
    let (status, body) = scene.call(Method::POST, "/api/assistant/pendings/nao-existe/resolve", None).await;
    assert_eq!((status, code(&body)), (404, &json!("assistant_not_found")));

    let (status, card) = scene.call(Method::POST, &format!("/api/assistant/cards/{reply_card}/edit"), Some(json!({"text": "Olho amanhã"}))).await;
    assert_eq!((status, &card["arguments"]["text"]), (200, &json!("Olho amanhã")), "{card}");
    assert_eq!(card["preview"], json!(format_arguments_preview(&draft("Olho amanhã"))));
    let approve = format!("/api/assistant/cards/{reply_card}/approve");
    let (status, body) = scene.call(Method::POST, &approve, Some(json!({"text": " "}))).await;
    assert_eq!((status, code(&body)), (400, &json!("assistant_invalid")), "sem texto não sai: {body}");
    assert_eq!(scene.card_state(&reply_card).await, "open");
    let (status, card) = scene.call(Method::POST, &approve, Some(json!({"text": "Olho hoje"}))).await;
    assert_eq!((status, &card["arguments"]["text"]), (200, &json!("Olho hoje")), "o texto mudado sai no mesmo pedido: {card}");
    let (status, body) = scene.call(Method::POST, &format!("/api/assistant/cards/{gone}/edit"), Some(json!({"text": "x"}))).await;
    assert_eq!((status, code(&body)), (409, &json!("assistant_card_stale")), "a ferramenta do cartão precisa existir: {body}");
    let (status, body) = scene.call(Method::POST, &format!("/api/assistant/cards/{task_card}/edit"), Some(json!({"text": "x"}))).await;
    assert_eq!((status, code(&body)), (400, &json!("assistant_invalid")), "tarefa não tem rascunho");
    scene.shutdown().await;
}
