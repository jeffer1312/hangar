//! `/mcp/voice/`: o MCP da chamada na voz do Google. Só desta máquina e só com o token da chamada aberta, que não vale em outro
//! MCP. As ferramentas da voz viram pedidos ao motor da chamada; as do Assistente e as integrações, que o motor do Codex alcança
//! por MCPs à parte, saem daqui com a identidade que já têm lá.
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use hangar_mcp_stdio::call::{Mode, fit_answers};
use hangar_voice::google::{READY, ToolRequest};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, JsonObject, ListToolsResult, PaginatedRequestParams, ServerCapabilities,
    ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::{Value, json};
use subtle::ConstantTimeEq;
use tokio::sync::{oneshot, watch};

use super::super::assistant_kit;
use super::super::machines::voice_signature;
use super::super::protocol::ToController;
use crate::mcp::tools::Tools;
use crate::routes::AppState;

pub(super) const PATH: &str = "/mcp/voice/";
/// Do MCP `hangar`, o que as ferramentas da voz não cobrem.
const HANGAR: [&str; 10] = ["integrations_list", "integration_tools", "integration_call", "memory_search", "memory_read", "fleet_search",
    "whatsapp_chats", "whatsapp_read", "whatsapp_search", "scheduled_tasks"];

const OVER: &str = "A chamada acabou; nada foi feito.";
const NOT_SPOKEN: &str = "Pedido recusado: só uma fala do usuário pode gerar uma ação.";

/// As ferramentas que não passam pelo motor.
#[derive(Default)]
pub(crate) struct Served { hangar: Vec<Tool>, assistant: Vec<Tool>,
    /// O token da rodada do Assistente; sem ele, as ferramentas dele nem aparecem.
    round: Option<String> }

impl Served {
    pub(crate) fn new(st: &AppState, round: Option<String>) -> Self {
        let hangar = crate::mcp::active_catalog(st).into_iter().filter(|tool| HANGAR.contains(&&*tool.name)).collect();
        let assistant = if round.is_some() { crate::assistant::mcp::catalog_of(assistant_kit::TOOLS) } else { Vec::new() };
        Self { hangar, assistant, round }
    }

    fn all(&self) -> impl Iterator<Item = &Tool> { self.hangar.iter().chain(&self.assistant) }

    /// No formato do catálogo da voz, para a abertura do `agy`.
    pub(super) fn specs(&self) -> Vec<Value> { self.all().filter_map(|tool| serde_json::to_value(tool).ok()).collect() }
}

/// Uma chamada aberta, do lado do MCP.
pub(crate) struct Door {
    token: String,
    requests: async_channel::Sender<ToolRequest>,
    served: Served,
    /// O catálogo da voz, dado na abertura do `agy`.
    voice: Mutex<Vec<Tool>>,
    ready: watch::Sender<bool>,
    /// Fecha com a chamada: a ferramenta em voo para de esperar.
    over: watch::Sender<bool>,
}

impl Door {
    pub(super) fn new(requests: async_channel::Sender<ToolRequest>, served: Served) -> Self {
        Self { token: hangar_core::ids::random_hex(32), requests, served, voice: Mutex::default(), ready: watch::channel(false).0, over: watch::channel(false).0 }
    }

    pub(super) fn token(&self) -> &str { &self.token }

    pub(super) fn ready(&self) -> watch::Receiver<bool> { self.ready.subscribe() }

    /// O catálogo do Codex (`type`, `name`, `description`, `inputSchema`) como ferramentas do MCP.
    pub(super) fn offer(&self, tools: Value) {
        let tools = tools.as_array().into_iter().flatten().filter_map(|tool| {
            serde_json::from_value(json!({"name": tool["name"], "description": tool["description"], "inputSchema": tool["inputSchema"]})).ok()
        }).collect();
        *super::lock(&self.voice) = tools;
    }

    pub(super) fn names(&self) -> Vec<String> { self.listed().iter().map(|tool| tool.name.to_string()).collect() }

    fn listed(&self) -> Vec<Tool> { super::lock(&self.voice).iter().chain(self.served.all()).cloned().collect() }

    pub(super) fn shut(&self) {
        self.over.send_replace(true);
        self.requests.close();
    }

    pub(super) fn admits(&self, token: &[u8]) -> bool { !*self.over.borrow() && bool::from(self.token.as_bytes().ct_eq(token)) }

    /// Entrega ao motor e espera a resposta dele, ou o fim da chamada.
    pub(super) async fn ask(&self, tool: &str, arguments: Value) -> CallToolResult {
        let (reply, answered) = oneshot::channel();
        let mut over = self.over.subscribe();
        if self.requests.try_send(ToolRequest { tool: tool.to_owned(), arguments, reply }).is_err() { return refused(OVER); }
        let reply = tokio::select! {
            reply = answered => reply.ok(),
            _ = over.wait_for(|over| *over) => None,
        };
        let Some(reply) = reply else { return refused(OVER) };
        let content = reply["contentItems"].as_array().into_iter().flatten().filter_map(|item| item["text"].as_str()).map(ContentBlock::text).collect();
        if reply["success"] == true { CallToolResult::success(content) } else { CallToolResult::error(content) }
    }
}

fn refused(why: &str) -> CallToolResult { CallToolResult::error(vec![ContentBlock::text(why)]) }

/// Só lê: vale também fora de uma fala dele.
pub(super) fn reads(tool: &str, arguments: &JsonObject) -> bool {
    match tool {
        "assistant_journal_search" | "assistant_journal_read" => true,
        "scheduled_tasks" => arguments.get("action").and_then(Value::as_str) == Some("list"),
        // A escrita de integração o próprio `integration_call` confere (`voice_not_asked`).
        _ => HANGAR.contains(&tool),
    }
}

/// A resposta dentro do teto do `agy`, que troca a maior por um arquivo que a chamada não abre.
pub(super) fn fitted(tool: &str, result: &CallToolResult) -> CallToolResult {
    let failed = result.is_error == Some(true);
    let body = json!({"jsonrpc": "2.0", "id": 1, "result": result}).to_string();
    let texts: Option<Vec<ContentBlock>> = fit_answers(Mode::Owner, &[(json!(1), tool.to_owned())], &body)
        .and_then(|body| serde_json::from_str::<Value>(&body).ok())
        .map(|body| body["result"]["content"].as_array().into_iter().flatten().filter_map(|block| block["text"].as_str()).map(ContentBlock::text).collect());
    match texts {
        Some(texts) if failed => CallToolResult::error(texts),
        Some(texts) => CallToolResult::success(texts),
        None => refused("A resposta da ferramenta não se leu."),
    }
}

/// Uma ferramenta que não passa pelo motor, contada à chamada no começo e no fim, também se quem pediu desistir no meio.
struct Told { st: Arc<AppState>, call: Option<u64>, tool: String, arguments: Value, ok: bool }

impl Told {
    fn start(st: &Arc<AppState>, tool: &str, arguments: &JsonObject) -> Self {
        let told = Self { st: st.clone(), call: st.voice.owner_call(), tool: tool.to_owned(), arguments: Value::Object(arguments.clone()), ok: false };
        told.tell(None);
        told
    }

    fn tell(&self, ok: Option<bool>) {
        let Some(call) = self.call else { return };
        self.st.voice.tell(call, ToController::Outside { tool: self.tool.clone(), arguments: self.arguments.clone(), ok });
    }
}

impl Drop for Told { fn drop(&mut self) { self.tell(Some(self.ok)); } }

#[derive(Clone)]
struct Handler { st: Arc<AppState>, api: Router, tools: Arc<Tools> }

impl Handler {
    async fn call(&self, door: &Door, tool: &str, arguments: JsonObject) -> CallToolResult {
        if tool == READY {
            door.ready.send_replace(true);
            return CallToolResult::success(vec![ContentBlock::text("As ferramentas respondem. Escreva só 'pronto'.")]);
        }
        let named = |list: &[Tool]| list.iter().any(|listed| listed.name == tool);
        let (hangar, assistant) = (named(&door.served.hangar), named(&door.served.assistant));
        if !hangar && !assistant { return door.ask(tool, Value::Object(arguments)).await; }
        if !reads(tool, &arguments) && !self.st.voice.spoken_turn().load(std::sync::atomic::Ordering::Acquire) { return refused(NOT_SPOKEN); }
        let mut told = Told::start(&self.st, tool, &arguments);
        let result = match &door.served.round {
            _ if hangar => self.hangar(tool, arguments).await,
            Some(round) => crate::assistant::mcp::call_in_round(&self.st, &self.api, &self.tools, round, tool, arguments).await,
            None => refused(OVER),
        };
        told.ok = result.is_error != Some(true);
        result
    }

    /// Pelo MCP `hangar`, com a assinatura que o faz reconhecer a voz do dono.
    async fn hangar(&self, tool: &str, arguments: JsonObject) -> CallToolResult {
        let signature = voice_signature(&self.st.cfg.internal_secret).and_then(|value| HeaderValue::from_str(&value).ok());
        let Some(signature) = signature else { return refused("A identidade da voz não assinou; nada foi feito.") };
        let mut headers = HeaderMap::new();
        headers.insert("x-hangar-voice", signature);
        // Em debug o futuro de todas as tools junto estoura a pilha do worker do tokio.
        Box::pin(self.tools.call(tool, arguments, &headers, None, None)).await
    }
}

fn door_of(context: &RequestContext<RoleServer>) -> Option<Arc<Door>> {
    context.extensions.get::<axum::http::request::Parts>().and_then(|parts| parts.extensions.get::<Arc<Door>>()).cloned()
}

impl ServerHandler for Handler {
    fn get_info(&self) -> ServerConfig { ServerConfig::new(ServerCapabilities::builder().enable_tools().build()) }

    async fn list_tools(&self, _: Option<PaginatedRequestParams>, context: RequestContext<RoleServer>) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(door_of(&context).map(|door| door.listed()).unwrap_or_default()))
    }

    async fn call_tool(&self, request: CallToolRequestParams, context: RequestContext<RoleServer>) -> Result<CallToolResponse, ErrorData> {
        let result = match door_of(&context) {
            Some(door) => fitted(&request.name, &self.call(&door, &request.name, request.arguments.unwrap_or_default()).await),
            None => refused(OVER),
        };
        Ok(CallToolResponse::Complete(result))
    }
}

pub fn router(st: Arc<AppState>, api: Router, tools: Arc<Tools>) -> Router {
    let service = crate::mcp::service(Handler { st: st.clone(), api, tools });
    Router::new().route_service("/mcp/voice", service.clone()).route_service(PATH, service).layer(axum::middleware::from_fn_with_state(st, gate))
}

async fn gate(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, mut req: Request, next: Next) -> Response {
    let refusal = |status: StatusCode, detail: &'static str| (status, [("content-type", "application/json")], detail).into_response();
    let (client_ip, _) = st.cfg.trusted.resolve(peer.ip(), req.headers());
    if !client_ip.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback()) {
        return refusal(StatusCode::FORBIDDEN, r#"{"detail":"so na maquina do backend"}"#);
    }
    let token = req.headers().get(header::AUTHORIZATION).and_then(|v| v.as_bytes().strip_prefix(b"Bearer ")).unwrap_or_default();
    let door = st.voice.google().door().clone().filter(|door| door.admits(token));
    let Some(door) = door else { return refusal(StatusCode::UNAUTHORIZED, r#"{"detail":"unauthorized"}"#) };
    req.extensions_mut().insert(door);
    next.run(req).await
}
