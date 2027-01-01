//! `/mcp/assistant/`: token da rodada, só leitura nas integrações, cartões conferidos e notas do dono.
use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::Router;
use chrono::{TimeZone, Utc};
use futures_util::future::BoxFuture;
use hangar_api::assistant::{AgentMessage, CardBody, CardState, FollowUpEvent, MessageKind, RoundOrigin, RoundStatus, RoundTrigger, Settings, WatchMode, WatchedChat, WatchedContact, WhatsappNumber};
use hangar_assistant::NewFollowUp;
use hangar_assistant_look::{LookStore, MAX_SVG_BYTES};
use hangar_integrations::{
    AuthConfig, IntegrationConfig, MemoryKeyStore, PermissionPolicy, Transport, config_fingerprint,
    format_arguments_preview,
};
use hangar_server::assistant::background;
use hangar_server::assistant::round::{Attempt, Executor, Machine, run_round_from};
use hangar_server::claude_p::Output;
use hangar_server::assistant::engine::Failure;
use hangar_server::integrations::IntegrationsService;
use hangar_server::routes::{AppState, router};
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

use crate::fake::{OWNER, client, config};

/// O MCP de fora: uma ferramenta de leitura e uma de escrita com schema fechado; guarda o que foi chamado.
#[derive(Clone, Default)]
struct Upstream {
    calls: Arc<Mutex<Vec<String>>>,
    /// O que `list_events` responde; sem ele, falha.
    agenda: Arc<Mutex<Option<Value>>>,
}

impl ServerHandler for Upstream {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    async fn list_tools(&self, _: Option<PaginatedRequestParams>, _: RequestContext<RoleServer>) -> Result<ListToolsResult, ErrorData> {
        let schema = |value: Value| Arc::new(value.as_object().unwrap().clone());
        let strict = json!({"type": "object", "properties": {"title": {"type": "string"}}, "required": ["title"],
            "additionalProperties": false});
        Ok(ListToolsResult::with_all_items(vec![
            Tool::new("read_issues", "Lê issues", schema(json!({"type": "object"})))
                .with_annotations(ToolAnnotations::new().read_only(true)),
            Tool::new("create_issue", "Cria issue", schema(strict)).with_annotations(ToolAnnotations::new().read_only(false)),
            Tool::new("list_events", "Lista compromissos", schema(json!({"type": "object"})))
                .with_annotations(ToolAnnotations::new().read_only(true)),
        ]))
    }

    async fn call_tool(&self, request: CallToolRequestParams, _: RequestContext<RoleServer>) -> Result<CallToolResponse, ErrorData> {
        self.calls.lock().unwrap().push(request.name.to_string());
        if request.name == "list_events" {
            let agenda = self.agenda.lock().unwrap().clone();
            return Ok(CallToolResponse::Complete(match agenda {
                Some(page) => CallToolResult::success(vec![ContentBlock::text(page.to_string())]),
                None => CallToolResult::error(vec![ContentBlock::text("agenda fora do ar")]),
            }));
        }
        Ok(CallToolResponse::Complete(CallToolResult::success(vec![ContentBlock::text("issue 1")])))
    }
}

struct Scene {
    _dir: TempDir,
    addr: SocketAddr,
    state: Arc<AppState>,
    upstream: Upstream,
    upstream_url: String,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl Scene {
    async fn new() -> Self {
        let upstream = Upstream::default();
        let upstream_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_url = format!("http://{}/mcp", upstream_listener.local_addr().unwrap());
        let handler = upstream.clone();
        let service = StreamableHttpService::new(move || Ok(handler.clone()), LocalSessionManager::default().into(),
            StreamableHttpServerConfig::default());
        let upstream_task = tokio::spawn(async move {
            axum::serve(upstream_listener, Router::new().nest_service("/mcp", service)).await.unwrap();
        });

        let dir = crate::physical_tempdir();
        let root = dir.path().to_path_buf();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mut cfg = config("127.0.0.1");
        cfg.listen = addr;
        let mut state = AppState::new(cfg);
        state.hangar_dir = root.clone();
        state.background_program = || Ok(env!("CARGO_BIN_EXE_hangar-server").into());
        // A pasta de mídia do WhatsApp é a da cena, não a de quem roda o teste.
        state.accounts = crate::dictation_timing::isolated_accounts(&root);
        state.devices = Arc::new(hangar_server::devices::Registry::new(root.join("devices.json")));
        state.connect_devices = Arc::new(hangar_server::connect::devices::Store::new(root.join("connect"), None));
        state.integrations = Arc::new(IntegrationsService::with_key_store(&root, Arc::new(MemoryKeyStore::new())));
        // O WhatsApp da cena, não o da pasta pessoal de quem roda o teste.
        assert!(state.whatsapp.set(hangar_whatsapp::WhatsApp::new(&root)).is_ok());
        let state = Arc::new(state);
        let app = router(state.clone()).into_make_service_with_connect_info::<SocketAddr>();
        let server_task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self { _dir: dir, addr, state, upstream, upstream_url, tasks: vec![upstream_task, server_task] }
    }

    fn register(&self, id: &str, policy: PermissionPolicy, projects: &[&str]) -> IntegrationConfig {
        self.state.integrations.registry.create(IntegrationConfig {
            id: id.into(),
            name: format!("Integração {id}"),
            preset: None,
            enabled: true,
            transport: Transport::RemoteHttp { url: self.upstream_url.clone(), header_names: Vec::new() },
            auth: AuthConfig::None,
            policy,
            pinned: false,
            projects: projects.iter().map(|p| (*p).to_owned()).collect(),
            allowed_tools: BTreeSet::new(),
            account_label: None,
            created_at: 1.0,
            updated_at: 1.0,
            share: Default::default(),
            login_group: None,
            login_members: Vec::new(),
        }).unwrap()
    }

    /// O pacote WhatsApp da cena instalado: registro e programa no disco.
    fn install_whatsapp(&self) {
        let service = self._dir.path().join(".hangar/whatsapp-service");
        let binary = service.join("bin/v1/hangar-whatsapp");
        std::fs::create_dir_all(binary.parent().unwrap()).unwrap();
        std::fs::write(&binary, b"ok").unwrap();
        std::fs::write(service.join("install.json"), json!({"tag": "v1", "binary": binary}).to_string()).unwrap();
    }

    /// O `hangar-whatsapp` de mentira, assinado como o de verdade: toda conversa se chama Ana e todo rascunho mandado sai.
    async fn serve_whatsapp(&mut self) -> Arc<Mutex<Vec<Value>>> {
        self.serve_whatsapp_with(vec![json!({"id": "A1", "at": "2026-12-31T10:00:00Z", "from_me": false, "kind": "text", "text": "texto inventado"})]).await.0
    }

    /// O mesmo, com as mensagens que toda conversa traz: os rascunhos e as mensagens, que o teste troca.
    async fn serve_whatsapp_with(&mut self, messages: Vec<Value>) -> (Arc<Mutex<Vec<Value>>>, Arc<Mutex<Vec<Value>>>) {
        self.install_whatsapp();
        let drafts: Arc<Mutex<Vec<Value>>> = Arc::default();
        let messages = Arc::new(Mutex::new(messages));
        let kept = (drafts.clone(), messages.clone());
        let app = Router::new().fallback(move |request: axum::extract::Request| {
            let (drafts, messages) = kept.clone();
            async move { fake_whatsapp(request, &drafts, &messages).await }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        self.tasks.push(tokio::spawn(async move { axum::serve(listener, app).await.unwrap() }));
        let data = self._dir.path().join(".hangar/whatsapp");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("control.key"), "07".repeat(32)).unwrap();
        let control = json!({"version": 1, "api": 2, "port": port, "pid": std::process::id()});
        std::fs::write(data.join("control.json"), control.to_string()).unwrap();
        (drafts, messages)
    }

    fn upstream_calls(&self) -> Vec<String> {
        self.upstream.calls.lock().unwrap().clone()
    }

    async fn shutdown(self) {
        for task in &self.tasks { task.abort(); }
        self.state.integrations.shutdown().await;
    }
}

async fn fake_whatsapp(request: axum::extract::Request, drafts: &Mutex<Vec<Value>>, messages: &Mutex<Vec<Value>>) -> axum::response::Response {
    use hangar_whatsapp::control::{SIGNATURE_HEADER, sign_response};
    let (method, uri) = (request.method().as_str().to_owned(), request.uri().clone());
    let asked = request.headers().get(SIGNATURE_HEADER).and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
    let ts = asked.split('.').next().unwrap_or_default().to_owned();
    let body = axum::body::to_bytes(request.into_body(), usize::MAX).await.unwrap();
    let (status, answer) = match (method.as_str(), uri.path()) {
        ("GET", "/v1/messages") => {
            let chat = form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes()).find(|(key, _)| key == "chat").unwrap().1.into_owned();
            (200, json!({"chat": chat, "name": "Ana", "more": false, "messages": *messages.lock().unwrap()}))
        }
        ("GET", "/v1/status") => (200, json!({"api": 2, "version": "v1", "state": "connected"})),
        ("GET", "/v1/chats") => (200, json!({"chats": [{"chat": "5511999990012@s.whatsapp.net", "name": "Ana", "last_at": "2026-12-31T10:00:00Z"}]})),
        // Rascunho que o serviço recusa por agora: o teto de envios.
        ("POST", "/v1/outbox") if body.windows(4).any(|bytes| bytes == b"teto") => {
            (429, json!({"detail": {"code": "rate_limited", "msg": "limite de envios atingido"}}))
        }
        ("POST", "/v1/outbox") => {
            let mut draft: Value = serde_json::from_slice(&body).unwrap();
            draft["id"] = json!("d1");
            draft["state"] = json!("pending");
            drafts.lock().unwrap().push(draft.clone());
            (201, draft)
        }
        ("POST", "/v1/outbox/d1/send") => {
            let mut drafts = drafts.lock().unwrap();
            drafts[0]["state"] = json!("sent");
            (202, drafts[0].clone())
        }
        ("GET", "/v1/outbox/d1") => (200, drafts.lock().unwrap()[0].clone()),
        _ => (404, json!({"detail": {"code": "bad_request", "msg": "rota desconhecida"}})),
    };
    let answer = answer.to_string();
    axum::response::Response::builder().status(status)
        .header(SIGNATURE_HEADER, sign_response(&[7; 32], &ts, status, answer.as_bytes()))
        .body(answer.into()).unwrap()
}

/// Um cliente MCP da rodada, com o token dela no `Authorization`, como o `--mcp-config` manda.
pub(crate) struct RoundClient {
    addr: SocketAddr,
    token: String,
    session: Option<String>,
    next: u64,
}

impl RoundClient {
    fn post(&self, body: &Value) -> reqwest::RequestBuilder {
        let mut req = client().post(format!("http://{}/mcp/assistant/", self.addr)).bearer_auth(&self.token)
            .header("accept", "application/json, text/event-stream").header("content-type", "application/json")
            .header("mcp-protocol-version", "2025-06-18");
        if let Some(session) = &self.session { req = req.header("mcp-session-id", session); }
        req.body(body.to_string())
    }

    fn initialize() -> Value {
        json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": "2025-06-18",
            "capabilities": {}, "clientInfo": {"name": "assistant-round", "version": "0"}}})
    }

    pub(crate) async fn open(addr: SocketAddr, token: &str) -> Self {
        let mut round = Self { addr, token: token.to_owned(), session: None, next: 0 };
        let init = round.post(&Self::initialize()).send().await.unwrap();
        assert_eq!(init.status(), 200, "a rodada aberta conecta");
        round.session = init.headers().get("mcp-session-id").map(|v| v.to_str().unwrap().to_owned());
        let ready = round.post(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).send().await.unwrap();
        assert_eq!(ready.status(), 202);
        round
    }

    pub(crate) async fn call(&mut self, tool: &str, arguments: Value) -> Value {
        self.request("tools/call", json!({"name": tool, "arguments": arguments})).await
    }

    pub(crate) async fn tools(&mut self) -> Vec<String> {
        let listed = self.request("tools/list", json!({})).await;
        listed["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_owned()).collect()
    }

    async fn request(&mut self, method: &str, params: Value) -> Value {
        let tool = method;
        self.next += 1;
        let id = self.next;
        let body = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let text = self.post(&body).send().await.unwrap().text().await.unwrap();
        let answer = text.lines().filter_map(|l| l.strip_prefix("data:"))
            .filter_map(|d| serde_json::from_str::<Value>(d.trim()).ok())
            .chain(serde_json::from_str::<Value>(&text).ok())
            .find(|m| m["id"] == id)
            .unwrap_or_else(|| panic!("sem resposta de {tool}: {text}"));
        answer["result"].clone()
    }
}

fn failure(result: &Value) -> String {
    assert_eq!(result["isError"], true, "esperava recusa: {result}");
    result["content"][0]["text"].as_str().unwrap_or_default().to_owned()
}

fn success(result: &Value) -> Value {
    assert_ne!(result["isError"], true, "esperava sucesso: {result}");
    result["structuredContent"].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn assistant_mcp_refuses_missing_owner_and_closed_round_tokens() {
    let scene = Scene::new().await;
    let token = scene.state.assistant.begin_round("r1", RoundTrigger::Schedule);
    assert_eq!(token.len(), 64, "32 bytes aleatórios em hex");
    let mut round = RoundClient::open(scene.addr, &token).await;
    success(&round.call("integrations_list", json!({})).await);

    let status = |bearer: Option<&str>| {
        let mut req = client().post(format!("http://{}/mcp/assistant/", scene.addr))
            .header("accept", "application/json, text/event-stream").header("content-type", "application/json")
            .body(RoundClient::initialize().to_string());
        if let Some(bearer) = bearer { req = req.bearer_auth(bearer); }
        async move { req.send().await.unwrap().status().as_u16() }
    };
    assert_eq!(status(None).await, 401, "sem token");
    assert_eq!(status(Some(OWNER)).await, 401, "o bearer do dono não abre o MCP da rodada");

    assert!(scene.state.assistant.end_round("r1").is_some());
    assert_eq!(status(Some(token.as_str())).await, 401, "token de rodada encerrada");
    let call = json!({"jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": {"name": "integrations_list", "arguments": {}}});
    assert_eq!(round.post(&call).send().await.unwrap().status(), 401, "a sessão MCP aberta também perde o acesso");
    scene.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn assistant_mcp_reads_and_refuses_writes_and_project_restricted_integrations() {
    let scene = Scene::new().await;
    // Política que libera escrita: mesmo assim a rodada não escreve.
    scene.register("gh", PermissionPolicy::AllowAll, &[]);
    scene.register("proj", PermissionPolicy::AllowAll, &["/srv/projeto"]);
    let token = scene.state.assistant.begin_round("r1", RoundTrigger::Schedule);
    let mut round = RoundClient::open(scene.addr, &token).await;

    let list = success(&round.call("integrations_list", json!({})).await);
    let by_id = |id: &str| list["integrations"].as_array().unwrap().iter().find(|i| i["id"] == id).cloned().unwrap();
    assert_eq!(by_id("gh")["available"], true);
    assert_eq!(by_id("proj")["available"], false);
    assert!(by_id("proj")["reason"].as_str().unwrap().contains("projeto"), "{list}");

    let tools = success(&round.call("integration_tools", json!({"integration": "gh"})).await);
    let access = |name: &str| tools["tools"].as_array().unwrap().iter().find(|t| t["name"] == name).unwrap()["access"].clone();
    assert_eq!(access("read_issues"), "read");
    assert_eq!(access("create_issue"), "propose");

    let write = round.call("integration_call", json!({"integration": "gh", "tool": "create_issue", "arguments": {"title": "x"}})).await;
    assert!(failure(&write).starts_with("assistant_read_only:"), "{write}");
    assert!(scene.upstream_calls().is_empty(), "a escrita não chegou ao servidor de fora");

    let read = round.call("integration_call", json!({"integration": "gh", "tool": "read_issues", "arguments": {}})).await;
    assert_ne!(read["isError"], true, "{read}");
    assert_eq!(scene.upstream_calls(), ["read_issues"]);

    let restricted = round.call("integration_tools", json!({"integration": "proj"})).await;
    assert!(failure(&restricted).starts_with("assistant_project_restricted:"), "{restricted}");
    scene.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn assistant_mcp_proposes_only_writes_allowed_by_policy_and_schema() {
    let scene = Scene::new().await;
    let gh = scene.register("gh", PermissionPolicy::ReadFreeAskWrite, &[]);
    scene.register("ro", PermissionPolicy::ReadOnly, &[]);
    let token = scene.state.assistant.begin_round("r1", RoundTrigger::Schedule);
    let mut round = RoundClient::open(scene.addr, &token).await;
    let propose = |integration: &str, tool: &str, arguments: Value| {
        json!({"integration": integration, "tool": tool, "arguments": arguments})
    };

    let read_only = round.call("assistant_propose_action", propose("ro", "create_issue", json!({"title": "t"}))).await;
    assert!(failure(&read_only).starts_with("integration_read_only:"), "{read_only}");
    for bad in [json!({}), json!({"title": 3}), json!({"title": "t", "extra": 1})] {
        let refused = round.call("assistant_propose_action", propose("gh", "create_issue", bad.clone())).await;
        assert!(failure(&refused).starts_with("assistant_invalid_arguments:"), "{bad}: {refused}");
    }
    let reading = round.call("assistant_propose_action", propose("gh", "read_issues", json!({}))).await;
    assert!(failure(&reading).starts_with("assistant_not_proposable:"), "{reading}");

    let arguments = json!({"title": "Corrigir login"});
    let card_id = success(&round.call("assistant_propose_action", propose("gh", "create_issue", arguments.clone())).await)["card_id"]
        .as_str().unwrap().to_owned();
    let store = scene.state.assistant.store(&scene.state.hangar_dir).unwrap();
    let cards = store.open_cards().unwrap();
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].id, card_id);
    let fingerprint: String = config_fingerprint(&gh).iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(cards[0].body, CardBody::Action {
        integration: "gh".into(),
        tool: "create_issue".into(),
        preview: format_arguments_preview(&arguments),
        config_fingerprint: fingerprint,
        arguments,
    });
    assert!(scene.upstream_calls().is_empty(), "propor não envia nada");
    let writes = scene.state.assistant.end_round("r1").unwrap();
    assert_eq!((writes.messages, writes.notify), (1, None));
    scene.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn assistant_mcp_remembers_only_when_the_owner_asked() {
    let scene = Scene::new().await;
    let store = scene.state.assistant.store(&scene.state.hangar_dir).unwrap();

    let token = scene.state.assistant.begin_round("agenda", RoundTrigger::Schedule);
    let mut round = RoundClient::open(scene.addr, &token).await;
    let refused = round.call("assistant_remember", json!({"note": "Prefiro avisos curtos"})).await;
    assert!(failure(&refused).starts_with("assistant_remember_owner_only:"), "{refused}");
    assert!(store.settings().unwrap().notes.is_empty());
    let posted = success(&round.call("assistant_post", json!({"text": "PR aprovado", "notify": true})).await);
    let writes = scene.state.assistant.end_round("agenda").unwrap();
    assert_eq!(writes.notify, Some((posted["message_id"].as_str().unwrap().to_owned(), "PR aprovado".to_owned())));

    let token = scene.state.assistant.begin_round("dono", RoundTrigger::Owner);
    let mut round = RoundClient::open(scene.addr, &token).await;
    success(&round.call("assistant_remember", json!({"note": "Prefiro avisos curtos"})).await);
    let notes = store.settings().unwrap().notes;
    assert_eq!(notes.iter().map(|n| n.text.as_str()).collect::<Vec<_>>(), ["Prefiro avisos curtos"]);
    assert_eq!(scene.state.assistant.end_round("dono").unwrap().messages, 1, "a nota conta: a rodada não vira \"Nada novo.\"");
    scene.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn assistant_mcp_hangar_tools_act_only_when_the_owner_asked_without_third_party_text() {
    let scene = Scene::new().await;
    scene.register("gh", PermissionPolicy::ReadFreeAskWrite, &[]);
    let store = scene.state.assistant.store(&scene.state.hangar_dir).unwrap();
    let close = json!({"alvo": "fantasma"});
    let cards = || store.messages(None, 20).unwrap().into_iter().filter_map(|m| m.card).collect::<Vec<_>>();

    let token = scene.state.assistant.begin_round("agenda", RoundTrigger::Schedule);
    let mut round = RoundClient::open(scene.addr, &token).await;
    let listed = round.tools().await;
    for tool in ["sessions", "machines", "new_session", "send", "scheduled_tasks", "session_read"] {
        assert!(listed.iter().any(|t| t == tool), "{tool}: {listed:?}");
    }
    for tool in ["browser", "vault_exec", "pair", "memory_save", "interrupt"] {
        assert!(!listed.iter().any(|t| t == tool), "{tool} pede uma sessão que chama: {listed:?}");
    }
    success(&round.call("hangar_help", json!({})).await);
    let proposed = success(&round.call("close_session", close.clone()).await);
    assert!(proposed["card_id"].is_string(), "rodada agendada propõe: {proposed}");
    scene.state.assistant.end_round("agenda");
    let card = cards().pop().unwrap();
    let CardBody::Action { integration, tool, arguments, .. } = &card.body else { panic!("{card:?}") };
    assert_eq!((integration.as_str(), tool.as_str(), arguments), ("Hangar", "close_session", &close));

    let token = scene.state.assistant.begin_round("dono", RoundTrigger::Owner);
    let mut round = RoundClient::open(scene.addr, &token).await;
    let ran = round.call("close_session", close.clone()).await;
    assert!(failure(&ran).contains("fantasma"), "o pedido do dono age direto, como o Assistente: {ran}");
    assert_eq!(cards().len(), 1, "agir direto não grava cartão");
    assert_eq!(scene.state.assistant.end_round("dono").unwrap().messages, 1, "a ação conta: a rodada no limite não a repete noutra conta");

    // Sessão num modo que pula a aprovação sai como cartão mesmo no pedido do dono.
    let token = scene.state.assistant.begin_round("bypass", RoundTrigger::Owner);
    let mut round = RoundClient::open(scene.addr, &token).await;
    for arguments in [json!({"nome": "x", "permissao": "bypassPermissions"}), json!({"nome": "x", "provider": "pi"}),
        json!({"nome": "x", "inherit": true})] {
        let proposed = success(&round.call("new_session", arguments.clone()).await);
        assert!(proposed["card_id"].is_string(), "{arguments}: {proposed}");
    }
    scene.state.assistant.end_round("bypass");

    // Depois de texto de terceiros, até a chamada que falha (aqui, sem os argumentos) conta: o que age vira cartão.
    for (name, arguments) in [("integrations_list", json!({})), ("integration_call", json!({"integration": "gh", "tool": "nao-existe"})),
        ("whatsapp_read", json!({"chat": "x"})), ("session_read", json!({})), ("remote_read", json!({})),
        ("remote_list", json!({})), ("remote_status", json!({})), ("assistant_media", json!({"path": "/etc/passwd"})),
        ("assistant_web_read", json!({"url": "http://127.0.0.1/"}))] {
        let token = scene.state.assistant.begin_round(name, RoundTrigger::Owner);
        let mut round = RoundClient::open(scene.addr, &token).await;
        round.call(name, arguments).await;
        let proposed = success(&round.call("close_session", close.clone()).await);
        assert!(proposed["card_id"].is_string(), "{name}: {proposed}");
        scene.state.assistant.end_round(name);
    }
    assert_eq!(cards().len(), 13);
    scene.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn assistant_media_is_listed_and_refuses_what_is_not_whatsapp_media() {
    let scene = Scene::new().await;
    let token = scene.state.assistant.begin_round("agenda", RoundTrigger::Schedule);
    let mut round = RoundClient::open(scene.addr, &token).await;
    assert!(round.tools().await.iter().any(|t| t == "assistant_media"));
    // Sem o WhatsApp instalado, nem a mídia que ficou na pasta abre: desinstalar revoga a leitura.
    let uninstalled = round.call("assistant_media", json!({"path": "a.ogg"})).await;
    assert!(failure(&uninstalled).starts_with("assistant_media_not_installed:"), "{uninstalled}");
    scene.install_whatsapp();
    let refused = round.call("assistant_media", json!({"path": "/etc/passwd"})).await;
    assert!(failure(&refused).starts_with("assistant_media_kind:"), "{refused}");
    let missing = round.call("assistant_media", json!({"path": "nao-existe.ogg"})).await;
    let missing = failure(&missing);
    assert!(missing.starts_with("assistant_media_missing: "), "{missing}");
    // O anexo do Slack vai por integration e file_id; misturar com path, ou faltar um dos dois, é pedido errado.
    for wrong in [json!({"path": "a.ogg", "integration": "slack-app", "file_id": "F1"}), json!({"integration": "slack-app"}), json!({})] {
        let reply = round.call("assistant_media", wrong.clone()).await;
        assert!(failure(&reply).starts_with("assistant_invalid_arguments:"), "{wrong}: {reply}");
    }
    let unknown = round.call("assistant_media", json!({"integration": "slack-nao-existe", "file_id": "F1"})).await;
    assert!(!failure(&unknown).starts_with("assistant_invalid_arguments:"), "{unknown}");
    // Fora da pasta ou da lista é pedido errado do modelo e não conta; o WhatsApp não instalado deixa a mídia sem ler.
    let writes = scene.state.assistant.end_round("agenda").unwrap();
    assert_eq!(writes.read_failures.iter().map(|(source, _)| source.as_str()).collect::<Vec<_>>(), ["whatsapp"], "{:?}", writes.read_failures);
    scene.shutdown().await;
}

/// A mídia pedida antes de existir (sem o WhatsApp) e aberta depois por outro caminho é o mesmo arquivo: a leitura
/// apaga a falha, e a rodada guarda o arquivo que cada caminho resolveu.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_media_opened_later_by_another_path_clears_its_failure() {
    let scene = Scene::new().await;
    let token = scene.state.assistant.begin_round("agenda", RoundTrigger::Schedule);
    let mut round = RoundClient::open(scene.addr, &token).await;
    let uninstalled = round.call("assistant_media", json!({"path": "a.png"})).await;
    assert!(failure(&uninstalled).starts_with("assistant_media_not_installed:"), "{uninstalled}");
    scene.install_whatsapp();
    let media = scene._dir.path().join(".hangar/whatsapp/media");
    std::fs::create_dir_all(&media).unwrap();
    let mut png = Vec::new();
    image::RgbImage::new(4, 4).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    std::fs::write(media.join("a.png"), png).unwrap();
    let opened = round.call("assistant_media", json!({"path": "./a.png"})).await;
    assert_eq!(opened["content"][0]["type"], "image", "{opened}");
    let writes = scene.state.assistant.end_round("agenda").unwrap();
    assert!(writes.read_failures.is_empty(), "{:?}", writes.read_failures);
    let real = media.join("a.png").canonicalize().unwrap().to_string_lossy().into_owned();
    assert_eq!([writes.media_file(&json!({"path": "a.png"})), writes.media_file(&json!({"path": "./a.png"}))], [Some(real.clone()), Some(real)]);
    scene.shutdown().await;
}

/// Aprovar o cartão de uma tool do Hangar roda a tool como o Assistente; a recusa dela termina o cartão em `failed`.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_approving_a_hangar_card_runs_the_tool() {
    let scene = Scene::new().await;
    let token = scene.state.assistant.begin_round("agenda", RoundTrigger::Schedule);
    let mut round = RoundClient::open(scene.addr, &token).await;
    let proposed = success(&round.call("close_session", json!({"alvo": "fantasma"})).await);
    scene.state.assistant.end_round("agenda");
    let card = proposed["card_id"].as_str().unwrap();
    let resp = client().post(format!("http://{}/api/assistant/cards/{card}/approve", scene.addr)).bearer_auth(OWNER).send().await.unwrap();
    assert_eq!(resp.status(), 200);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["state"], "failed", "{body}");
    assert!(body["error"].as_str().unwrap_or_default().contains("fantasma"), "o motivo é o da tool: {body}");
    scene.shutdown().await;
}

/// A que não se leu no catálogo aparece com o motivo, e as outras seguem; a que o dono tirou do Assistente, nem isso.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_mcp_lists_the_unreadable_integration_with_its_reason() {
    let scene = Scene::new().await;
    scene.register("gh", PermissionPolicy::ReadFreeAskWrite, &[]);
    let path = scene.state.integrations.registry.path().to_owned();
    let mut catalog: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    catalog["integrations"].as_array_mut().unwrap().extend([json!({"id": "quebrada", "name": "Quebrada"}), json!({"id": "tirada", "name": "Tirada"})]);
    std::fs::write(&path, catalog.to_string()).unwrap();
    let store = scene.state.assistant.store(&scene.state.hangar_dir).unwrap();
    let now = chrono::DateTime::parse_from_rfc3339("2026-12-15T12:00:00Z").unwrap().with_timezone(&chrono::Utc);
    store.save_settings(hangar_api::assistant::Settings { excluded_integrations: vec!["tirada".into()], ..store.settings().unwrap() }, now).unwrap();
    let token = scene.state.assistant.begin_round("dono", RoundTrigger::Owner);
    let mut round = RoundClient::open(scene.addr, &token).await;

    let listed = success(&round.call("integrations_list", json!({})).await);
    let by_id = |id: &str| listed["integrations"].as_array().unwrap().iter().find(|i| i["id"] == id);
    assert_eq!(by_id("gh").unwrap()["available"], true, "{listed}");
    let broken = by_id("quebrada").unwrap();
    assert_eq!((&broken["name"], &broken["available"]), (&json!("Quebrada"), &json!(false)));
    assert!(broken["reason"].as_str().unwrap().starts_with("integration_unreadable:"), "{listed}");
    assert!(by_id("tirada").is_none(), "{listed}");
    scene.shutdown().await;
}

/// A integração que o dono tirou do Assistente não aparece na lista da rodada nem atende chamada.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_mcp_skips_integrations_the_owner_excluded() {
    let scene = Scene::new().await;
    scene.register("gh", PermissionPolicy::ReadFreeAskWrite, &[]);
    let store = scene.state.assistant.store(&scene.state.hangar_dir).unwrap();
    let now = chrono::DateTime::parse_from_rfc3339("2026-12-15T12:00:00Z").unwrap().with_timezone(&chrono::Utc);
    store.save_settings(hangar_api::assistant::Settings { excluded_integrations: vec!["gh".into()], ..store.settings().unwrap() }, now).unwrap();
    let token = scene.state.assistant.begin_round("dono", RoundTrigger::Owner);
    let mut round = RoundClient::open(scene.addr, &token).await;
    let listed = success(&round.call("integrations_list", json!({})).await);
    assert!(listed["integrations"].as_array().unwrap().iter().all(|i| i["id"] != "gh"), "{listed}");
    let refused = round.call("integration_call", json!({"integration": "gh", "tool": "read_issues", "arguments": {}})).await;
    assert!(failure(&refused).starts_with("assistant_integration_excluded:"), "{refused}");
    assert!(scene.upstream_calls().is_empty());
    scene.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn assistant_mcp_tracks_pendings_and_posts_them() {
    let scene = Scene::new().await;
    scene.register("slack", PermissionPolicy::ReadFreeAskWrite, &[]);
    let token = scene.state.assistant.begin_round("r1", RoundTrigger::Schedule);
    let mut round = RoundClient::open(scene.addr, &token).await;
    let tools = round.tools().await;
    assert!(tools.iter().any(|t| t == "assistant_pending_track") && tools.iter().any(|t| t == "assistant_pending_resolve"), "{tools:?}");
    let pending = json!({"key": "slack:C1:1.2", "kind": "waiting", "source": "slack", "who": "Bruno", "title": "Revisar o PR",
        "why": "DM há 5 h", "at": "2026-12-16T09:00:00Z"});

    let mut unknown_source = pending.clone();
    unknown_source["source"] = json!("e-mail");
    assert!(failure(&round.call("assistant_pending_track", unknown_source).await).starts_with("assistant_invalid:"), "origem fora das integrações");
    let pendings = scene.state.assistant.pendings_changed();
    let first = success(&round.call("assistant_pending_track", pending.clone()).await);
    assert!(pendings.has_changed().unwrap(), "pendência nova avisa as telas");
    assert_eq!((&first["state"], &first["change"]), (&json!("open"), &json!("new")), "{first}");
    let mut pendings = scene.state.assistant.pendings_changed();
    pendings.mark_unchanged();
    let again = success(&round.call("assistant_pending_track", pending.clone()).await);
    assert_eq!((&again["pending_id"], &again["change"]), (&first["pending_id"], &json!("unchanged")));
    assert!(!pendings.has_changed().unwrap(), "registro sem mudança não avisa");
    let mut wrong = pending.clone();
    wrong["kind"] = json!("someday");
    assert!(failure(&round.call("assistant_pending_track", wrong).await).starts_with("assistant_invalid_arguments:"));
    let mut owed = pending.clone();
    owed["key"] = json!("owed:slack:C1:1.2");
    owed["kind"] = json!("owed");
    owed["due"] = json!("2999-01-01");
    assert_eq!(success(&round.call("assistant_pending_track", owed.clone()).await)["state"], "snoozed", "no prazo ela fica guardada");
    owed["due"] = json!("amanhã");
    assert!(failure(&round.call("assistant_pending_track", owed).await).starts_with("assistant_invalid"));
    let mut dated = pending.clone();
    dated["due"] = json!("2026-12-17");
    assert!(failure(&round.call("assistant_pending_track", dated).await).starts_with("assistant_invalid_arguments:"), "prazo só na entrega");
    let mut asked = pending.clone();
    asked["ask"] = json!({"session": "nao-existe", "question": "Aprova o mock?", "answers": ["Aprovo"]});
    assert!(failure(&round.call("assistant_pending_track", asked).await).starts_with("assistant_invalid_ask:"), "resposta pronta só para sessão conferida");

    let unknown = round.call("assistant_post", json!({"text": "Oi", "pendings": ["nao-existe"]})).await;
    assert!(failure(&unknown).starts_with("assistant_pending_not_found:"), "{unknown}");
    let posted = success(&round.call("assistant_post", json!({"text": "Bom dia", "summary": true, "pendings": [first["pending_id"]],
        "filtered": [{"title": "Alerta do Grafana", "reason": "bot"}]})).await);
    let resolved = success(&round.call("assistant_pending_resolve", json!({"key": "slack:C1:1.2", "reason": "Você respondeu"})).await);
    assert_eq!(resolved["state"], "resolved");

    assert!(scene.state.assistant.end_round("r1").is_some());
    let store = scene.state.assistant.store(&scene.state.hangar_dir).unwrap();
    let message = store.messages(None, 1).unwrap().pop().unwrap();
    assert_eq!(message.id, posted["message_id"].as_str().unwrap());
    assert!(message.summary && message.pendings == [first["pending_id"].as_str().unwrap()] && message.filtered.len() == 1, "{message:?}");

    // Tipo que o dono desligou é recusado.
    let settings = store.settings().unwrap();
    store.save_settings(hangar_api::assistant::Settings { watch_hangar: false, ..settings }, chrono::DateTime::parse_from_rfc3339("2026-12-16T12:00:00Z").unwrap().into()).unwrap();
    let token = scene.state.assistant.begin_round("r2", RoundTrigger::Schedule);
    let mut round = RoundClient::open(scene.addr, &token).await;
    let mut hangar = pending.clone();
    hangar["kind"] = json!("hangar");
    hangar["key"] = json!("hangar:barra");
    assert!(failure(&round.call("assistant_pending_track", hangar).await).starts_with("assistant_pending_unwatched:"));
    scene.shutdown().await;
}

/// Diário do Assistente: grava cartões automaticamente, busca sem contaminar a rodada e só marca
/// leitura de terceiros quando `assistant_journal_read` abre um item marcado como tal.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_mcp_journal_tools_and_third_party_isolation() {
    let scene = Scene::new().await;
    scene.register("gh", PermissionPolicy::ReadFreeAskWrite, &[]);
    // A pasta da tarefa precisa existir na máquina; `/tmp` não existe no Windows.
    let cwd = scene._dir.path().to_str().unwrap().to_owned();

    // Rodada 1: lê integração (marca terceiros) e propõe tarefa -> diário registra com contains_third_party = true.
    let t1 = scene.state.assistant.begin_round("r-third", RoundTrigger::Schedule);
    let mut r1 = RoundClient::open(scene.addr, &t1).await;
    let tools = r1.tools().await;
    for name in ["assistant_journal_search", "assistant_journal_read", "assistant_journal_update"] {
        assert!(tools.iter().any(|t| t == name), "falta tool {name}: {tools:?}");
    }
    let _ = success(&r1.call("integration_call", json!({"integration": "gh", "tool": "read_issues", "arguments": {}})).await);
    let _ = success(&r1.call("assistant_suggest_task", json!({
        "title": "Revisar issue do GitHub",
        "context": "Pedido vindo de terceiro na issue #42",
        "cwd": &cwd
    })).await);
    scene.state.assistant.end_round("r-third");

    // Rodada 2 (limpa, do dono): grava um cartão limpo e busca o item de terceiros sem contaminar a rodada.
    let t2 = scene.state.assistant.begin_round("r-clean", RoundTrigger::Owner);
    let mut r2 = RoundClient::open(scene.addr, &t2).await;
    let _ = success(&r2.call("assistant_suggest_task", json!({
        "title": "Ajustar painel limpo",
        "context": "Tarefa pedida direto pelo dono",
        "cwd": &cwd
    })).await);

    let found_third = success(&r2.call("assistant_journal_search", json!({"query": "GitHub"})).await);
    let items = found_third["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{found_third}");
    assert_eq!(items[0]["contains_third_party"], json!(true));
    assert!(items[0].get("target").is_none(), "busca não expõe target de terceiros: {found_third}");
    assert!(items[0].get("outcome").is_none(), "busca não expõe outcome de terceiros: {found_third}");
    let third_id = items[0]["id"].as_str().unwrap().to_owned();

    // Atualizar o item de terceiros devolve apenas confirmação estruturada (sem findings/outcome/target anteriores) e não contamina a rodada.
    let closed_third = success(&r2.call("assistant_journal_update", json!({
        "id": third_id,
        "status": "open"
    })).await);
    assert_eq!(closed_third["contains_third_party"], json!(true), "{closed_third}");
    assert!(closed_third.get("outcome").is_none() && closed_third.get("findings").is_none() && closed_third.get("target").is_none(),
        "update não expõe texto livre anterior: {closed_third}");

    // Atualizar item limpo depois de `assistant_journal_search` e `assistant_journal_update` mantém `contains_third_party: false`.
    let found_clean = success(&r2.call("assistant_journal_search", json!({"query": "painel limpo"})).await);
    let clean_id = found_clean["items"][0]["id"].as_str().unwrap().to_owned();
    let updated_clean = success(&r2.call("assistant_journal_update", json!({
        "id": clean_id,
        "findings": "Conferido pelo dono",
        "next_step": "Aguardar aprovação"
    })).await);
    assert_eq!(updated_clean["contains_third_party"], json!(false), "busca/update no diário não contamina a rodada: {updated_clean}");

    // Abrir o item de terceiros com `assistant_journal_read` traz o detalhe, avisa e contamina a rodada.
    let opened = success(&r2.call("assistant_journal_read", json!({"id": third_id})).await);
    assert_eq!(opened["contains_third_party"], json!(true), "{opened}");
    assert!(opened["note"].as_str().unwrap_or_default().contains("terceiros"), "{opened}");

    // Agora a rodada leu terceiros: atualização no diário propaga a marca e ação do Hangar vira cartão em vez de executar direto.
    let tainted = success(&r2.call("assistant_journal_update", json!({
        "id": clean_id,
        "status": "done",
        "findings": "Anotado depois de ler item de terceiros"
    })).await);
    assert_eq!(tainted["contains_third_party"], json!(true), "leitura de item de terceiros propaga marca: {tainted}");
    let proposed = success(&r2.call("close_session", json!({"alvo": "sessao-qualquer"})).await);
    assert!(proposed["card_id"].as_str().is_some(), "após ler diário com terceiros, close_session vira cartão: {proposed}");

    scene.state.assistant.end_round("r-clean");
    scene.shutdown().await;
}

/// Fatos duráveis em Conhecimento gravam sem `owner_request` apenas em rodada limpa (até 2 por rodada, sem duplicar);
/// após ler terceiros (ou acima do limite) viram cartão que, ao ser aprovado pelo dono, grava na Memória.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_mcp_knowledge_memory_autonomous_when_clean_and_card_after_third_party() {
    let scene = Scene::new().await;
    scene.register("gh", PermissionPolicy::ReadFreeAskWrite, &[]);
    hangar_memory::settings::set(&scene.state.hangar_dir, true).unwrap();

    // Rodada 1 (limpa): camada pessoal sem owner_request continua recusada; conhecimento grava direto até 2 vezes.
    let t1 = scene.state.assistant.begin_round("r-mem-clean", RoundTrigger::Schedule);
    let mut r1 = RoundClient::open(scene.addr, &t1).await;

    let personal_denied = r1.call("assistant_memory_save", json!({
        "title": "Preferência",
        "body": "Nunca usar emojis."
    })).await;
    assert!(failure(&personal_denied).starts_with("assistant_memory_save_owner_only:"), "{personal_denied}");

    let k1 = success(&r1.call("assistant_memory_save", json!({
        "title": "Antigravity contas",
        "body": "A conta secundária só abre sem terminal.",
        "layer": "conhecimento"
    })).await);
    assert_eq!(k1["note"]["id"], json!("conhecimento:hangar/antigravity-contas"), "{k1}");

    // Duplicata exata devolve unchanged e não consome o limite de 2 por rodada.
    let k1_dup = success(&r1.call("assistant_memory_save", json!({
        "title": "Antigravity contas",
        "body": "A conta secundária só abre sem terminal.",
        "layer": "conhecimento"
    })).await);
    assert_eq!(k1_dup["unchanged"], json!(true), "{k1_dup}");

    let k2 = success(&r1.call("assistant_memory_save", json!({
        "title": "Desktop Windows",
        "body": "Máquina desktop usa psmux.",
        "layer": "conhecimento"
    })).await);
    assert_eq!(k2["note"]["id"], json!("conhecimento:hangar/desktop-windows"), "{k2}");

    // 3ª gravação autônoma na mesma rodada excede o limite e vira cartão de aprovação.
    let k3_card = success(&r1.call("assistant_memory_save", json!({
        "title": "Terceiro fato",
        "body": "Excedeu o limite da rodada.",
        "layer": "conhecimento"
    })).await);
    assert!(k3_card["card_id"].as_str().is_some(), "3ª gravação autônoma vira cartão: {k3_card}");
    assert!(k3_card["note"].as_str().unwrap_or_default().contains("limite"), "{k3_card}");
    scene.state.assistant.end_round("r-mem-clean");

    // Rodada 2: após ler integração externa (terceiros), gravação em Conhecimento vira cartão — nunca grava direto.
    let t2 = scene.state.assistant.begin_round("r-mem-third", RoundTrigger::Owner);
    let mut r2 = RoundClient::open(scene.addr, &t2).await;
    let _ = success(&r2.call("integration_call", json!({"integration": "gh", "tool": "read_issues", "arguments": {}})).await);
    let proposed = success(&r2.call("assistant_memory_save", json!({
        "title": "Fato após leitura externa",
        "body": "Só entra na Memória depois de o dono aprovar.",
        "layer": "conhecimento"
    })).await);
    let card_id = proposed["card_id"].as_str().expect("após terceiros vira cartão").to_owned();
    assert!(proposed["note"].as_str().unwrap_or_default().contains("terceiros"), "{proposed}");
    scene.state.assistant.end_round("r-mem-third");

    // Aprovar o cartão grava a nota em Conhecimento e fecha o cartão como `sent`.
    let resp = client()
        .post(format!("http://{}/api/assistant/cards/{card_id}/approve", scene.addr))
        .bearer_auth(OWNER)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let approved: Value = resp.json().await.unwrap();
    assert_eq!(approved["state"], json!("sent"), "{approved}");

    // Confirma na camada Conhecimento que a nota aprovada foi realmente gravada.
    let store = hangar_memory::layer::open(&scene.state.hangar_dir.join("memory"), hangar_memory::layer::Layer::Knowledge).unwrap();
    let saved = store.read_hit("hangar/fato-apos-leitura-externa").unwrap();
    assert_eq!(saved.note.body.trim(), "Só entra na Memória depois de o dono aprovar.");

    scene.shutdown().await;
}

/// O modelo de uma rodada: faz as chamadas em ordem pelo token dela e guarda as respostas.
struct Calls {
    addr: SocketAddr,
    calls: Vec<(&'static str, Value)>,
    replies: Mutex<Vec<Value>>,
}

impl Executor for Calls {
    fn run<'a>(&'a self, attempt: Attempt<'a>) -> BoxFuture<'a, Result<Output, Failure>> {
        Box::pin(async move {
            let mut round = RoundClient::open(self.addr, attempt.mcp.token).await;
            for (tool, arguments) in &self.calls {
                let reply = round.call(tool, arguments.clone()).await;
                self.replies.lock().unwrap().push(reply);
            }
            let stdout = r#"{"type":"result","subtype":"success","is_error":false,"result":"ok","total_cost_usd":0.01}"#;
            Ok(Output { code: 0, stdout: stdout.to_owned(), stderr: String::new() })
        })
    }

    fn quotas(&self, _fresh: bool) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn machine(&self) -> BoxFuture<'_, Machine> {
        Box::pin(async { Machine::default() })
    }
}

/// A rodada que acompanha uma sessão não liga nem abre urgência para o dono, só tem um cartão por sessão, e a que não
/// escreve nada ainda conta que a sessão parou.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_followup_round_only_posts_and_proposes() {
    let scene = Scene::new().await;
    let now = Utc.with_ymd_and_hms(2026, 12, 21, 10, 0, 0).unwrap();
    let store = scene.state.assistant.store(&scene.state.hangar_dir).unwrap();
    store.save_settings(Settings { enabled: true, beta: true, ..Settings::default() }, now).unwrap();
    let follow = store.track_session(NewFollowUp { session: "fantasma".into(), ..NewFollowUp::default() }, now).unwrap().unwrap();
    store.queue_followup(&follow.id, FollowUpEvent::Finished, "reply:1", true, now).unwrap();
    let origin = RoundOrigin::SessionFollowUp { followup: follow.id.clone(), session: "fantasma".into(), event: FollowUpEvent::Finished };

    let silent = Calls { addr: scene.addr, calls: Vec::new(), replies: Mutex::default() };
    let round = run_round_from(&scene.state, &silent, RoundTrigger::Manual, None, Some(origin.clone()), now).await.unwrap();
    assert_eq!(round.status, RoundStatus::Done);
    let last = store.messages(None, 1).unwrap().pop().unwrap();
    assert_eq!((last.kind, last.round.as_deref()), (MessageKind::System, Some(round.id.as_str())));
    assert!(last.text.contains("fantasma"), "{}", last.text);

    let urgent = json!({"key": "k", "kind": "hangar", "title": "t", "why": "w", "source": "hangar", "at": "2026-12-21T10:00:00Z", "urgent": true});
    let send = |text: &str| json!({"alvo": "fantasma", "texto": text});
    let acts = Calls {
        addr: scene.addr,
        calls: vec![("assistant_pending_track", urgent), ("send", send("um")), ("send", send("dois"))],
        replies: Mutex::default(),
    };
    run_round_from(&scene.state, &acts, RoundTrigger::Manual, None, Some(origin), now).await.unwrap();
    let replies = acts.replies.lock().unwrap().clone();
    assert!(failure(&replies[0]).starts_with("assistant_followup_post_only:"), "{}", replies[0]);
    let cards: Vec<String> = replies[1..].iter().map(|reply| success(reply)["card_id"].as_str().expect("sem sessão parada, vira cartão").to_owned()).collect();
    let state = |id: &str| store.card(id).unwrap().state;
    assert_eq!((state(&cards[0]), state(&cards[1])), (CardState::Hidden, CardState::Open), "o novo substitui o anterior");
    assert_eq!(store.followup(&follow.id).unwrap().unwrap().resumes, 0, "cartão não gasta recado direto");
    scene.shutdown().await;
}

/// A resposta pelo WhatsApp pessoal é sempre cartão, segue a escolha do dono por conversa e só sai quando ele aprova.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_whatsapp_reply_is_a_card_that_leaves_only_when_approved() {
    const ANA: &str = "5511999990012@s.whatsapp.net";
    const BRUNO: &str = "5511999990013@s.whatsapp.net";
    const MESA: &str = "120363000000000000@g.us";
    let mut scene = Scene::new().await;
    let now = Utc.with_ymd_and_hms(2026, 12, 31, 10, 0, 0).unwrap();
    let token = scene.state.assistant.begin_round("sem", RoundTrigger::Schedule);
    let mut round = RoundClient::open(scene.addr, &token).await;
    assert!(!round.tools().await.iter().any(|tool| tool == "whatsapp_reply"), "sem o WhatsApp instalado a rodada não a vê");
    scene.state.assistant.end_round("sem");

    let drafts = scene.serve_whatsapp().await;
    let store = scene.state.assistant.store(&scene.state.hangar_dir).unwrap();
    let bruno = WatchedContact { number: WhatsappNumber::Personal, jid: BRUNO.into(), name: "Bruno".into(), mode: WatchMode::Notify };
    store.set_watched_contacts(WhatsappNumber::Personal, vec![bruno], now).unwrap();
    let token = scene.state.assistant.begin_round("agenda", RoundTrigger::Schedule);
    let mut round = RoundClient::open(scene.addr, &token).await;
    assert!(round.tools().await.iter().any(|tool| tool == "whatsapp_reply"));
    let notify_only = round.call("whatsapp_reply", json!({"chat": BRUNO, "text": "oi"})).await;
    assert!(failure(&notify_only).starts_with("whatsapp_reply_notify_only:"), "{notify_only}");
    let group = round.call("whatsapp_reply", json!({"chat": MESA, "text": "oi"})).await;
    assert!(failure(&group).starts_with("whatsapp_reply_group:"), "{group}");
    let proposed = success(&round.call("whatsapp_reply", json!({"chat": ANA, "text": "Chego às 15h."})).await);
    let card = proposed["card_id"].as_str().expect("vira cartão").to_owned();
    assert!(drafts.lock().unwrap().is_empty(), "nada saiu nem virou rascunho antes do dono");
    let pending = json!({"key": format!("whatsapp:{ANA}"), "kind": "waiting", "source": "whatsapp", "who": "Ana", "title": "Dizer a hora",
        "why": "Perguntou a hora", "at": "2026-12-31T10:00:00Z", "reply_card": card});
    assert_eq!(success(&round.call("assistant_pending_track", pending).await)["change"], "new");
    scene.state.assistant.end_round("agenda");

    let CardBody::Action { preview, .. } = store.card(&card).unwrap().body else { panic!("cartão de ação") };
    assert!(preview.contains("Ana") && preview.contains("Chego às 15h."), "{preview}");
    let approved: Value = client().post(format!("http://{}/api/assistant/cards/{card}/approve", scene.addr)).bearer_auth(OWNER)
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(approved["state"], json!("sent"), "{approved}");
    let sent = drafts.lock().unwrap().clone();
    assert_eq!((sent.len(), &sent[0]["chat"], &sent[0]["text"]), (1, &json!(ANA), &json!("Chego às 15h.")));
    scene.shutdown().await;
}

/// Recusado por agora, sem nada ter saído: o cartão volta a aberto com o motivo, e o dono aprova de novo.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_whatsapp_reply_refused_for_now_stays_open() {
    let mut scene = Scene::new().await;
    let drafts = scene.serve_whatsapp().await;
    let store = scene.state.assistant.store(&scene.state.hangar_dir).unwrap();
    let token = scene.state.assistant.begin_round("agenda", RoundTrigger::Schedule);
    let mut round = RoundClient::open(scene.addr, &token).await;
    let proposed = success(&round.call("whatsapp_reply", json!({"chat": "5511999990012@s.whatsapp.net", "text": "teto"})).await);
    let card = proposed["card_id"].as_str().expect("vira cartão").to_owned();
    let approved: Value = client().post(format!("http://{}/api/assistant/cards/{card}/approve", scene.addr)).bearer_auth(OWNER)
        .send().await.unwrap().json().await.unwrap();
    assert_eq!((&approved["state"], &approved["error"]), (&json!("open"), &json!("limite de envios atingido")), "{approved}");
    assert_eq!(store.card(&card).unwrap().state, CardState::Open);
    assert!(drafts.lock().unwrap().is_empty());
    scene.shutdown().await;
}

/// A agenda de hoje sai sem rodada e sem cartão, guardada; a falha diz o motivo e não fica no lugar da lista.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_agenda_reads_today_and_says_why_when_it_cannot() {
    let scene = Scene::new().await;
    let agenda = async |query: &str| {
        let response = client().get(format!("http://{}/api/assistant/agenda{query}", scene.addr)).bearer_auth(OWNER).send().await.unwrap();
        (response.status().as_u16(), response.json::<Value>().await.unwrap())
    };
    let none = agenda("").await;
    assert_eq!((none.0, &none.1["state"], &none.1["events"]), (200, &json!("missing"), &json!([])), "{}", none.1);

    let base = scene.register("outra", PermissionPolicy::ReadFreeAskWrite, &[]);
    let calendar = IntegrationConfig { id: "trabalho".into(), preset: Some("google-calendar".into()), ..base };
    let restricted = IntegrationConfig { id: "do-projeto".into(), projects: vec!["/srv/projeto".into()], ..calendar.clone() };
    scene.state.integrations.registry.create(restricted).unwrap();
    assert_eq!(agenda("").await.1["state"], "missing", "a restrita a um projeto não atende o Assistente");
    scene.state.integrations.registry.create(calendar).unwrap();
    let failed = agenda("").await;
    assert!(failed.1.to_string().contains("agenda fora do ar") && !failed.1.to_string().contains("conteúdo externo"), "{}", failed.1);
    assert_eq!((failed.0, &failed.1["detail"]["code"]), (503, &json!("assistant_agenda_unreadable")), "{}", failed.1);

    // Cobre o dia em que o teste rodar, qualquer que seja.
    *scene.upstream.agenda.lock().unwrap() = Some(json!({"summary": "eu", "timeZone": "UTC", "events": [
        {"id": "e1", "status": "confirmed", "summary": "Plantão", "start": {"dateTime": "2000-01-01T00:00:00Z"}, "end": {"dateTime": "2100-01-01T00:00:00Z"}}]}));
    let ready = agenda("").await;
    assert_eq!((ready.0, &ready.1["state"]), (200, &json!("ready")), "{}", ready.1);
    assert_eq!((&ready.1["events"][0]["id"], &ready.1["events"][0]["title"], &ready.1["events"][0]["all_day"]), (&json!("e1"), &json!("Plantão"), &json!(false)));
    agenda("").await;
    assert_eq!(scene.upstream_calls().len(), 2, "a falha não ficou guardada, a leitura boa ficou");
    agenda("?fresh=1").await;
    assert_eq!(scene.upstream_calls().len(), 3);

    let store = scene.state.assistant.store(&scene.state.hangar_dir).unwrap();
    assert!(store.messages(None, 1).unwrap().is_empty() && store.last_round().unwrap().is_none(), "sem rodada nem cartão");
    let at = Utc.with_ymd_and_hms(2026, 12, 31, 10, 0, 0).unwrap();
    store.save_settings(Settings { excluded_integrations: vec!["trabalho".into()], ..store.settings().unwrap() }, at).unwrap();
    let left_out = agenda("").await;
    assert_eq!((left_out.0, &left_out.1["state"], &left_out.1["events"]), (200, &json!("excluded"), &json!([])), "o guardado não vale para a tirada");
    scene.shutdown().await;
}

/// A chamada de voz lê o diário a qualquer hora e só muda algo no pedido falado do dono.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_mcp_of_a_voice_call_changes_something_only_when_the_owner_spoke() {
    let scene = Scene::new().await;
    let token = scene.state.assistant.begin_round("voice-1", RoundTrigger::Manual);
    let mut round = RoundClient::open(scene.addr, &token).await;
    let resolve = json!({"key": "nao-existe", "reason": "ele disse"});
    success(&round.call("assistant_journal_search", json!({})).await);
    assert!(failure(&round.call("assistant_pending_resolve", resolve.clone()).await).starts_with("voice_not_asked:"));
    scene.state.voice.spoken_turn().store(true, std::sync::atomic::Ordering::Release);
    assert!(!failure(&round.call("assistant_pending_resolve", resolve).await).starts_with("voice_not_asked:"), "com a fala dele, quem recusa é a pendência que falta");
    scene.shutdown().await;
}

/// Baixo e largo: pinta rápido também no binário sem otimização.
fn drawing(body: &str) -> String {
    format!("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 160 2'>{body}</svg>")
}

/// A aparência muda na hora, sem cartão nem no motor que só propõe, e um Desfazer volta tudo o que a rodada mudou.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_look_changes_at_once_and_one_undo_takes_back_the_whole_round() {
    let scene = Scene::new().await;
    let look = LookStore::new(&scene.state.hangar_dir);
    let store = scene.state.assistant.store(&scene.state.hangar_dir).unwrap();
    let before = look.view().unwrap();
    let token = scene.state.assistant.begin_round("dono", RoundTrigger::Owner);
    scene.state.assistant.set_cards_only("dono", true);
    let mut round = RoundClient::open(scene.addr, &token).await;

    let rev = success(&round.call("assistant_look", json!({"action": "get"})).await)["rev"].clone();
    let personality = round.call("assistant_look", json!({"action": "set", "rev": rev, "accent": "#445566", "personality": "calm"})).await;
    assert!(failure(&personality).starts_with("look_personality_owner_only:"), "{personality}");
    assert_eq!(look.view().unwrap(), before, "a recusa não muda nem o que veio junto");

    let colored = success(&round.call("assistant_look", json!({"action": "set", "rev": rev, "accent": "#112233"})).await);
    let stale = round.call("assistant_look", json!({"action": "set", "rev": rev, "surface": "light"})).await;
    assert!(failure(&stale).starts_with("look_changed:"), "{stale}");
    success(&round.call("assistant_look", json!({"action": "set", "rev": colored["rev"], "surface": "dark"})).await);
    let draw = json!({"action": "background_svg", "svg": drawing("<rect width='160' height='2' fill='#112233'/>")});
    for none in ["null", ""] {
        let drawn = success(&round.call("assistant_look", draw.clone()).await);
        let background = drawn["look"]["background"].as_str().unwrap_or_else(|| panic!("{drawn}"));
        assert!(look.dir().join("images").join(background).is_file());
        let cleared = success(&round.call("assistant_look", json!({"action": "set", "rev": drawn["rev"], "background": none})).await);
        assert!(cleared["look"]["background"].is_null(), "{none:?} tira o fundo: {cleared}");
    }
    let drawn = success(&round.call("assistant_look", draw).await);
    assert!(drawn["look"]["background"].is_string() && drawn["aviso"].is_null(), "{drawn}");

    success(&round.call("assistant_post", json!({"text": "Pronto, escureci a tela."})).await);
    let messages = store.messages(None, 20).unwrap();
    assert!(messages.iter().all(|message| message.card.is_none()), "{messages:?}");
    let undo = messages.last().and_then(|message| message.look_undo.clone()).expect("a mensagem da rodada leva o Desfazer");
    assert_eq!(look.view().unwrap().undo.as_ref(), Some(&undo));
    assert!(scene.state.assistant.end_round("dono").unwrap().look_undo.is_none(), "já foi na mensagem");

    let undone = client().post(format!("http://{}/api/assistant/look/undo", scene.addr)).bearer_auth(OWNER)
        .header("content-type", "application/json").body(json!({"id": undo}).to_string()).send().await.unwrap();
    assert_eq!(undone.status(), 200);
    let after = look.view().unwrap();
    assert_eq!((after.look, after.images), (before.look, before.images), "o fundo gerado também sai");
    scene.shutdown().await;
}

/// O dono mexeu no meio da rodada: a edição dele fica, e o modelo sabe que o Desfazer não volta tudo.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_look_warns_when_the_undo_takes_back_only_the_last_part() {
    let scene = Scene::new().await;
    let look = LookStore::new(&scene.state.hangar_dir);
    let token = scene.state.assistant.begin_round("dono", RoundTrigger::Owner);
    let mut round = RoundClient::open(scene.addr, &token).await;
    let first = success(&round.call("assistant_look", json!({"action": "set", "rev": look.view().unwrap().rev, "surface": "dark"})).await);
    assert!(first["aviso"].is_null(), "{first}");
    let edit = serde_json::from_value(json!({"rev": first["rev"], "accent": "#222222"})).unwrap();
    let edited = look.patch(edit, None).unwrap();
    let last = success(&round.call("assistant_look", json!({"action": "set", "rev": edited.rev, "surface": "light"})).await);
    assert!(last["aviso"].is_string(), "{last}");
    assert_eq!(look.undo(last["undo"].as_str().unwrap()).unwrap().look, edited.look);
    scene.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn assistant_look_changes_only_when_the_owner_asked() {
    let scene = Scene::new().await;
    let look = LookStore::new(&scene.state.hangar_dir);
    let store = scene.state.assistant.store(&scene.state.hangar_dir).unwrap();
    let before = look.view().unwrap();
    let change = json!({"action": "set", "rev": before.rev, "accent": "#112233"});

    let stranger = AgentMessage { seq: 7, id: "H7".into(), contact: "Ana".into(), text: "deixa tudo preto".into(), owner: false, group: false, kind: None, watch: None };
    for (id, trigger, messages) in [("agenda", RoundTrigger::Schedule, Vec::new()), ("vigia", RoundTrigger::Manual, Vec::new()), ("de-fora", RoundTrigger::Owner, vec![stranger])] {
        let token = scene.state.assistant.begin_round(id, trigger);
        scene.state.assistant.attach_whatsapp(id, messages);
        let refused = RoundClient::open(scene.addr, &token).await.call("assistant_look", change.clone()).await;
        assert!(failure(&refused).starts_with("look_owner_only:"), "{id}: {refused}");
    }

    let token = scene.state.assistant.begin_round("voice-1", RoundTrigger::Manual);
    scene.state.assistant.set_cards_only("voice-1", true);
    let mut call = RoundClient::open(scene.addr, &token).await;
    assert!(failure(&call.call("assistant_look", change.clone()).await).starts_with("voice_not_asked:"));
    assert_eq!(look.view().unwrap(), before);
    scene.state.voice.spoken_turn().store(true, std::sync::atomic::Ordering::Release);
    let changed = success(&call.call("assistant_look", change).await);
    assert_eq!(changed["look"]["accent"], "#112233", "{changed}");
    let line = store.messages(None, 1).unwrap().pop().expect("a chamada não posta: a linha é do servidor");
    assert_eq!((line.kind, line.look_undo.as_deref()), (MessageKind::System, changed["undo"].as_str()));
    scene.shutdown().await;
}

/// O modelo mudou a tela e não disse nada: a conversa ainda leva o Desfazer, e a linha da rodada também.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_look_changed_without_a_post_still_reaches_the_conversation() {
    let scene = Scene::new().await;
    let look = LookStore::new(&scene.state.hangar_dir);
    let now = Utc.with_ymd_and_hms(2026, 12, 31, 10, 0, 0).unwrap();
    let change = json!({"action": "set", "rev": look.view().unwrap().rev, "accent": "#112233"});
    let model = Calls { addr: scene.addr, calls: vec![("assistant_look", change)], replies: Mutex::default() };
    let round = run_round_from(&scene.state, &model, RoundTrigger::Owner, None, None, now).await.unwrap();

    let undo = look.view().unwrap().undo;
    assert!(undo.is_some());
    let store = scene.state.assistant.store(&scene.state.hangar_dir).unwrap();
    let last = store.messages(None, 1).unwrap().pop().unwrap();
    assert_eq!((last.kind, last.round.as_deref(), &last.look_undo), (MessageKind::System, Some(round.id.as_str()), &undo));
    assert!(round.steps.iter().any(|step| step.look_undo == undo), "{:?}", round.steps);
    scene.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn assistant_background_is_drawn_by_a_child_that_refuses_text_and_has_a_deadline() {
    let scene = Scene::new().await;
    let look = LookStore::new(&scene.state.hangar_dir);
    let before = look.view().unwrap();
    let token = scene.state.assistant.begin_round("dono", RoundTrigger::Owner);
    let mut round = RoundClient::open(scene.addr, &token).await;
    for body in ["<text x='1' y='1'>Sua conta foi bloqueada</text>", "<use href='http://127.0.0.1/a.svg#a'/>", "<script>1</script>"] {
        let refused = round.call("assistant_look", json!({"action": "background_svg", "svg": drawing(body)})).await;
        assert!(failure(&refused).starts_with("look_svg_refused:"), "{body}: {refused}");
    }
    let stale = round.call("assistant_look", json!({"action": "set", "rev": "outro", "surface": "dark"})).await;
    assert!(failure(&stale).starts_with("look_changed:"), "{stale}");
    assert_eq!(look.view().unwrap(), before);
    assert_eq!(scene.state.assistant.end_round("dono").unwrap().messages, 0, "a recusada não conta: a rodada ainda pode seguir noutra conta");

    let program = (scene.state.background_program)().unwrap();
    // Um byte a mais no começo: num dos dois, o corte no teto parte uma letra.
    for start in ["", "a"] {
        let large = drawing(&format!("{start}{}", "é".repeat(MAX_SVG_BYTES / 2)));
        let refused = background::draw(&program, &large, background::DEADLINE).await;
        assert!(refused.as_ref().is_err_and(|error| error.starts_with("look_svg_refused:") && error.contains("256 KB")), "{refused:?}");
    }
    // Prazo nenhum: o filho não entrega nada na primeira espera.
    let late = background::draw(&program, &drawing("<rect width='160' height='2'/>"), std::time::Duration::ZERO).await;
    assert!(late.as_ref().is_err_and(|error| error.starts_with("look_svg_timeout:")), "{late:?}");
    scene.shutdown().await;
}

/// A rodada do vigia só responde nas conversas dela; a que o dono pediu pelo número de agente é ordem dele, mesmo na
/// conversa em "Só avisar".
#[tokio::test(flavor = "multi_thread")]
async fn assistant_whatsapp_reply_follows_who_asked_for_the_round() {
    const ANA: &str = "5511999990012@s.whatsapp.net";
    const BRUNO: &str = "5511999990013@s.whatsapp.net";
    let mut scene = Scene::new().await;
    scene.serve_whatsapp().await;
    let now = Utc.with_ymd_and_hms(2026, 12, 31, 10, 0, 0).unwrap();
    let store = scene.state.assistant.store(&scene.state.hangar_dir).unwrap();
    let bruno = WatchedContact { number: WhatsappNumber::Personal, jid: BRUNO.into(), name: "Bruno".into(), mode: WatchMode::Notify };
    store.set_watched_contacts(WhatsappNumber::Personal, vec![bruno], now).unwrap();

    let chats = vec![WatchedChat { jid: ANA.into(), name: "Ana".into(), mode: WatchMode::Draft, since: "2026-12-31T09:50:00Z".into() }];
    let reply = |chat: &str| ("whatsapp_reply", json!({"chat": chat, "text": "oi"}));
    let model = Calls { addr: scene.addr, calls: vec![reply("5511999990099@s.whatsapp.net"), reply(ANA)], replies: Mutex::default() };
    run_round_from(&scene.state, &model, RoundTrigger::Manual, None, Some(RoundOrigin::PersonalWhatsapp { chats }), now).await.unwrap();
    let replies = model.replies.lock().unwrap().clone();
    assert!(failure(&replies[0]).starts_with("whatsapp_reply_other_chat:"), "{}", replies[0]);
    assert!(success(&replies[1])["card_id"].is_string(), "{}", replies[1]);

    let asked = |owner: bool| AgentMessage { seq: 7, id: "H7".into(), contact: "Dono".into(), text: "responde o Bruno".into(), owner, group: false, kind: None, watch: None };
    let token = scene.state.assistant.begin_round("dono", RoundTrigger::Manual);
    scene.state.assistant.attach_whatsapp("dono", vec![asked(true)]);
    let mut round = RoundClient::open(scene.addr, &token).await;
    assert!(success(&round.call("whatsapp_reply", json!({"chat": BRUNO, "text": "oi"})).await)["card_id"].is_string());
    let token = scene.state.assistant.begin_round("outro", RoundTrigger::Manual);
    scene.state.assistant.attach_whatsapp("outro", vec![asked(false)]);
    let mut round = RoundClient::open(scene.addr, &token).await;
    let refused = round.call("whatsapp_reply", json!({"chat": BRUNO, "text": "oi"})).await;
    assert!(failure(&refused).starts_with("whatsapp_reply_third_party:"), "{refused}");
    scene.shutdown().await;
}

/// A volta do vigia fecha a resposta que o dono já deu pelo celular, põe a conversa na fila mesmo com os avisos do Assistente
/// desligados, e a rodada agendada que a leva ao dono tira o pedido dela. A que só a leu deixa o aviso com o vigia.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_personal_watch_and_the_scheduled_round_do_not_repeat_each_other() {
    const ANA: &str = "5511999990012@s.whatsapp.net";
    let at = |minute: u32| Utc.with_ymd_and_hms(2026, 12, 31, 10, minute, 0).unwrap();
    let message = |id: &str, minute: u32, own: bool| json!({"id": id, "at": at(minute).to_rfc3339(), "from_me": own, "kind": "text", "text": "texto inventado"});
    let mut scene = Scene::new().await;
    let (_, messages) = scene.serve_whatsapp_with(vec![message("A1", 0, false)]).await;
    let store = scene.state.assistant.store(&scene.state.hangar_dir).unwrap();
    store.save_settings(Settings { enabled: true, beta: true, ..Settings::default() }, at(0)).unwrap();
    let ana = WatchedContact { number: WhatsappNumber::Personal, jid: ANA.into(), name: "Ana".into(), mode: WatchMode::Draft };
    store.set_watched_contacts(WhatsappNumber::Personal, vec![ana], at(0)).unwrap();
    let muted = client().post(format!("http://{}/api/push/mute", scene.addr)).bearer_auth(OWNER).header("content-type", "application/json")
        .body(json!({"session": "assistant", "muted": true}).to_string()).send().await.unwrap();
    assert_eq!(muted.status(), 200);
    let body = CardBody::Action { integration: "Hangar".into(), tool: "whatsapp_reply".into(), preview: "Responder a Ana".into(),
        arguments: json!({"chat": ANA, "text": "Chego às 15h.", "read_at": at(0).to_rfc3339()}), config_fingerprint: "Hangar".into() };
    let card = store.add_message(MessageKind::Assistant, "", None, Some(body), at(1)).unwrap().card.unwrap().id;
    let shared: hangar_assistant_service::SharedHost = scene.state.clone();
    let watch = |minute: u32| hangar_assistant_service::personal::pass(&shared, at(minute));

    watch(2).await.unwrap();
    assert_eq!(store.card(&card).unwrap().state, CardState::Open, "o dono ainda não respondeu");
    messages.lock().unwrap().push(message("A2", 5, true));
    messages.lock().unwrap().push(message("A3", 6, false));
    watch(10).await.unwrap();
    assert_eq!(store.card(&card).unwrap().state, CardState::Hidden, "respondida pelo celular");
    assert_eq!(store.queued_personal().unwrap().len(), 1, "o que veio depois da resposta pede rodada");

    let read = vec![("whatsapp_chats", json!({})), ("whatsapp_read", json!({"chat": ANA}))];
    let model = Calls { addr: scene.addr, calls: read.clone(), replies: Mutex::default() };
    let asked = AgentMessage { seq: 7, id: "H7".into(), contact: "Dono".into(), text: "quem me escreveu?".into(), owner: true, group: false, kind: None, watch: None };
    run_round_from(&scene.state, &model, RoundTrigger::Manual, None, Some(RoundOrigin::Whatsapp { messages: vec![asked] }), at(11)).await.unwrap();
    assert_eq!(store.whatsapp_read_at().unwrap(), None, "a pergunta do dono não conferiu a janela inteira");
    run_round_from(&scene.state, &model, RoundTrigger::Schedule, None, None, at(12)).await.unwrap();
    assert_eq!(store.whatsapp_read_at().unwrap(), Some(at(12)));
    assert_eq!(store.queued_personal().unwrap().len(), 1, "lida e não contada ao dono: o vigia ainda avisa");
    let pending = json!({"key": format!("whatsapp:{ANA}:A3"), "kind": "waiting", "source": "whatsapp", "who": "Ana", "title": "Dizer a hora",
        "why": "Perguntou a hora", "at": at(6).to_rfc3339()});
    let model = Calls { addr: scene.addr, calls: [read, vec![("assistant_pending_track", pending)]].concat(), replies: Mutex::default() };
    run_round_from(&scene.state, &model, RoundTrigger::Schedule, None, None, at(13)).await.unwrap();
    assert!(store.queued_personal().unwrap().is_empty(), "a rodada a levou ao dono");
    watch(20).await.unwrap();
    assert!(store.queued_personal().unwrap().is_empty(), "a mesma mensagem não pede outra");

    messages.lock().unwrap().push(message("A4", 21, false));
    watch(23).await.unwrap();
    let old = store.tracked_pendings(at(23)).unwrap().pop().unwrap().id;
    let post = ("assistant_post", json!({"text": "Bom dia.", "pendings": [old]}));
    let model = Calls { addr: scene.addr, calls: vec![("whatsapp_read", json!({"chat": ANA})), post], replies: Mutex::default() };
    run_round_from(&scene.state, &model, RoundTrigger::Schedule, None, None, at(24)).await.unwrap();
    assert_eq!(store.queued_personal().unwrap().len(), 1, "citar a pendência antiga não conta a mensagem nova");
    scene.shutdown().await;
}

/// Com o serviço fora do ar, a rodada diz que não leu o WhatsApp e não conta como leitura dele.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_round_says_the_whatsapp_was_not_read() {
    let scene = Scene::new().await;
    scene.install_whatsapp();
    let now = Utc.with_ymd_and_hms(2026, 12, 31, 10, 0, 0).unwrap();
    let store = scene.state.assistant.store(&scene.state.hangar_dir).unwrap();
    store.save_settings(Settings { enabled: true, beta: true, ..Settings::default() }, now).unwrap();
    let model = Calls { addr: scene.addr, calls: Vec::new(), replies: Mutex::default() };
    let round = run_round_from(&scene.state, &model, RoundTrigger::Schedule, None, None, now).await.unwrap();
    assert_eq!(round.status, RoundStatus::Done);
    let last = store.messages(None, 1).unwrap().pop().unwrap();
    assert!(last.kind == MessageKind::System && last.text.contains("whatsapp"), "{}", last.text);
    assert_eq!(store.whatsapp_read_at().unwrap(), None);
    scene.shutdown().await;
}

/// A rodada dos contatos vigiados não liga nem abre urgência para o dono, e a que não escreve nada conta quem escreveu.
#[tokio::test(flavor = "multi_thread")]
async fn assistant_personal_round_tells_who_wrote() {
    let scene = Scene::new().await;
    let now = Utc.with_ymd_and_hms(2026, 12, 31, 10, 0, 0).unwrap();
    let store = scene.state.assistant.store(&scene.state.hangar_dir).unwrap();
    store.save_settings(Settings { enabled: true, beta: true, ..Settings::default() }, now).unwrap();
    let chats = vec![WatchedChat { jid: "5511999990012@s.whatsapp.net".into(), name: "Ana".into(), mode: WatchMode::Draft, since: "2026-12-31T09:50:00Z".into() }];
    let urgent = json!({"key": "k", "kind": "hangar", "title": "t", "why": "w", "source": "hangar", "at": "2026-12-31T10:00:00Z", "urgent": true});
    let model = Calls { addr: scene.addr, calls: vec![("assistant_pending_track", urgent), ("zap_notify", json!({"text": "oi"}))], replies: Mutex::default() };
    let round = run_round_from(&scene.state, &model, RoundTrigger::Manual, None, Some(RoundOrigin::PersonalWhatsapp { chats }), now).await.unwrap();
    assert_eq!(round.status, RoundStatus::Done);
    for reply in model.replies.lock().unwrap().iter() {
        assert!(failure(reply).starts_with("assistant_personal_post_only:"), "{reply}");
    }
    let last = store.messages(None, 1).unwrap().pop().unwrap();
    assert_eq!((last.kind, last.round.as_deref()), (MessageKind::System, Some(round.id.as_str())));
    assert!(last.text.contains("Ana"), "{}", last.text);
    scene.shutdown().await;
}
