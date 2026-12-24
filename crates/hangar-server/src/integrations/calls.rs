//! Chamadas repassadas por outra máquina do dono (contrato C1): `POST /api/integrations/{id}/calls` abre a
//! chamada numa tarefa daqui, com cartão quando é escrita, e `GET /api/integrations/calls/{request_id}/wait`
//! devolve o andamento. Repetir o mesmo `call_id` devolve o mesmo `request_id` e nunca executa de novo.

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::Router;
use axum::http::StatusCode;
use axum::response::Response;
use hangar_core::http::{detail, json_response};
use hangar_integrations::{IntegrationConfig, ToolAccess, classify_tool_access};
use rmcp::model::CallToolResult;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tokio::sync::watch;

use crate::mcp::integrations::{
    Caller, PeerCaller, check_local_auth_state, checked_call, ensure_peer_allowed, load_integration,
};
use super::host::Host;

/// Mais que a espera máxima de quem chama (prazo do cartão + chamada externa + folga).
const KEEP_DONE: Duration = Duration::from_secs(15 * 60);
/// Quanto o `wait` segura sem novidade; menor que o prazo longo de quem pergunta.
const WAIT_HOLD: Duration = Duration::from_secs(25);
const _: () = assert!(WAIT_HOLD.as_secs() < hangar_peer_store::client::LONG_POLL_TIMEOUT.as_secs());
const MAX_ID_BYTES: usize = 128;
const MAX_SESSION_BYTES: usize = 256;
const MAX_PROJECT_PATHS: usize = 64;
const MAX_PATH_BYTES: usize = 4096;

/// Corpo do `POST …/calls`. `reason` é opcional e só aparece no cartão.
#[derive(Deserialize)]
pub(crate) struct CallRequest {
    call_id: String,
    tool: String,
    #[serde(default)]
    arguments: Value,
    #[serde(default)]
    reason: Option<String>,
    caller: PeerCaller,
}

impl CallRequest {
    fn is_valid(&self) -> bool {
        let text = |value: &str, max: usize| !value.trim().is_empty() && value.len() <= max && !value.contains('\0');
        text(&self.call_id, MAX_ID_BYTES)
            && text(&self.tool, MAX_ID_BYTES * 2)
            && matches!(self.arguments, Value::Null | Value::Object(_))
            && text(&self.caller.server_id, MAX_ID_BYTES)
            && self.caller.session.len() <= MAX_SESSION_BYTES
            && self.caller.project_paths.len() <= MAX_PROJECT_PATHS
            && self.caller.project_paths.iter().all(|path| path.len() <= MAX_PATH_BYTES)
    }
}

#[derive(Clone)]
enum Phase {
    Pending,
    AwaitingApproval,
    Done { reply: Value, at: Instant },
}

impl Phase {
    fn reply(&self) -> Value {
        match self {
            Self::Pending => json!({"status": "pending"}),
            Self::AwaitingApproval => json!({"status": "awaiting_approval"}),
            Self::Done { reply, .. } => reply.clone(),
        }
    }
}

/// Chamadas repassadas em andamento e as encerradas há menos de `KEEP_DONE`, só em memória.
#[derive(Default)]
pub struct RemoteCalls {
    inner: Mutex<Calls>,
}

#[derive(Default)]
struct Calls {
    /// `request_id` → (chave do `call_id`, andamento).
    by_request: HashMap<String, (String, Arc<watch::Sender<Phase>>)>,
    /// `server_id` + `call_id` → `request_id`.
    by_call: HashMap<String, String>,
}

impl RemoteCalls {
    fn lock(&self) -> std::sync::MutexGuard<'_, Calls> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn existing(&self, key: &str) -> Option<String> {
        self.lock().by_call.get(key).cloned()
    }

    /// `Err` traz o `request_id` de quem chegou antes com o mesmo `call_id`.
    fn start(&self, key: String) -> Result<(String, Arc<watch::Sender<Phase>>), String> {
        let mut calls = self.lock();
        let now = Instant::now();
        let expired: Vec<(String, String)> = calls
            .by_request
            .iter()
            .filter(|(_, (_, phase))| matches!(&*phase.borrow(), Phase::Done { at, .. } if now.duration_since(*at) >= KEEP_DONE))
            .map(|(request_id, (key, _))| (request_id.clone(), key.clone()))
            .collect();
        for (request_id, key) in expired {
            calls.by_request.remove(&request_id);
            calls.by_call.remove(&key);
        }
        if let Some(request_id) = calls.by_call.get(&key) {
            return Err(request_id.clone());
        }
        let request_id = hangar_core::ids::random_hex(16);
        let phase = Arc::new(watch::channel(Phase::Pending).0);
        calls.by_request.insert(request_id.clone(), (key.clone(), phase.clone()));
        calls.by_call.insert(key, request_id.clone());
        Ok((request_id, phase))
    }

    fn subscribe(&self, request_id: &str) -> Option<watch::Receiver<Phase>> {
        self.lock().by_request.get(request_id).map(|(_, phase)| phase.subscribe())
    }
}

/// Erro imediato do C1, com o código do contrato.
pub(crate) fn refusal(message: &str) -> Response {
    let (code, text) = message.split_once(':').map_or((message, message), |(code, text)| (code.trim(), text.trim()));
    let code = contract_code(code);
    let status = match code {
        "integration_not_found" => StatusCode::NOT_FOUND,
        "integration_not_shared" | "integration_project_denied" | "integration_blocked" => StatusCode::FORBIDDEN,
        "auth_required" | "auth_expired" | "integration_missing_variable" => StatusCode::FAILED_DEPENDENCY,
        "integration_timeout" => StatusCode::GATEWAY_TIMEOUT,
        "integration_upstream_error" | "integration_tool_not_found" => StatusCode::BAD_GATEWAY,
        code if code.starts_with("integration_secrets") || code.starts_with("integration_registry") => {
            StatusCode::SERVICE_UNAVAILABLE
        }
        _ => StatusCode::CONFLICT,
    };
    detail(status, code, text, json!({}))
}

fn contract_code(code: &str) -> &str {
    match code {
        "integration_auth_required" => "auth_required",
        "integration_auth_expired" => "auth_expired",
        "integration_read_only" => "integration_blocked",
        other => other,
    }
}

fn accepted(request_id: &str) -> Response {
    json_response(StatusCode::ACCEPTED, json!({"request_id": request_id}))
}

/// O repasse a `caller` e a integração ligada, conferidos antes de abrir chamada ou listar ferramentas.
pub(super) fn admit_peer(config: &IntegrationConfig, caller: &PeerCaller) -> Result<(), Response> {
    if let Err(error) = ensure_peer_allowed(config, caller) {
        return Err(refusal(error.message()));
    }
    if !config.enabled {
        return Err(refusal(&format!("integration_disabled: integração '{}' está desabilitada", config.id)));
    }
    Ok(())
}

/// `POST /api/integrations/{id}/calls`: confere o que dá para recusar já e abre a chamada numa tarefa daqui.
pub(crate) async fn open(state: &Arc<dyn Host>, id: &str, request: CallRequest) -> Response {
    if !request.is_valid() {
        return super::http::invalid_body();
    }
    let key = format!("{}\n{}", request.caller.server_id, request.call_id);
    if let Some(request_id) = state.integrations().calls.existing(&key) {
        return accepted(&request_id);
    }
    let config = match load_integration(state, id) {
        Ok(config) => config,
        Err(error) => return refusal(error.message()),
    };
    if let Err(response) = admit_peer(&config, &request.caller) {
        return response;
    }
    if let Err(error) = check_local_auth_state(state, &config).await {
        return refusal(&error);
    }
    // Sem a ferramenta no cache, a recusa por somente leitura chega pelo `wait`.
    if let Some(tool) = state.integrations().tools_cache.get_tool(&config.id, &request.tool)
        && classify_tool_access(config.policy, &config.allowed_tools, tool.read_only_hint, &tool.name) == ToolAccess::Blocked
    {
        return refusal(&format!(
            "integration_read_only: a integração '{id}' está em modo somente leitura e bloqueia a ferramenta '{}'",
            tool.name
        ));
    }
    let (request_id, phase) = match state.integrations().calls.start(key) {
        Ok(started) => started,
        Err(request_id) => return accepted(&request_id),
    };
    tokio::spawn(run(state.clone(), config, request, phase));
    accepted(&request_id)
}

async fn run(st: Arc<dyn Host>, config: IntegrationConfig, request: CallRequest, phase: Arc<watch::Sender<Phase>>) {
    // A chamada de outra máquina não tem sessão daqui: o roteador interno só serve à trava de sessão compartilhada.
    let api = Router::new();
    let notify = {
        let phase = phase.clone();
        move |open: bool| {
            phase.send_replace(if open { Phase::AwaitingApproval } else { Phase::Pending });
        }
    };
    let arguments = match request.arguments {
        Value::Object(map) => Value::Object(map),
        _ => Value::Object(Map::new()),
    };
    let caller = Caller::Peer { caller: &request.caller, awaiting: &notify };
    let started = Arc::new(AtomicBool::new(false));
    let unfinished = Unfinished(phase.clone());
    let result = checked_call(&st, &api, caller, config, &request.tool, arguments, request.reason, None, false, started).await;
    phase.send_replace(Phase::Done { reply: done_reply(result), at: Instant::now() });
    drop(unfinished);
}

/// A tarefa que entra em pânico encerra a chamada como erro: o `wait` não fica em `pending` até quem chama desistir.
struct Unfinished(Arc<watch::Sender<Phase>>);

impl Drop for Unfinished {
    fn drop(&mut self) {
        if !matches!(&*self.0.borrow(), Phase::Done { .. }) {
            let reply = json!({"status": "error", "code": "integration_internal", "message": "integration_internal: a chamada parou no meio, sem resultado"});
            self.0.send_replace(Phase::Done { reply, at: Instant::now() });
        }
    }
}

fn done_reply(result: Result<CallToolResult, String>) -> Value {
    match result {
        Ok(result) => json!({"status": "ok", "result": result}),
        Err(message) => {
            let code = contract_code(message.split_once(':').map_or("integration_error", |(code, _)| code.trim()));
            let status = match code {
                "integration_denied" => "denied",
                "integration_approval_timeout" => "timed_out",
                _ => "error",
            };
            json!({"status": status, "code": code, "message": message})
        }
    }
}

/// `GET /api/integrations/calls/{request_id}/wait`: segura até `WAIT_HOLD` esperando novidade.
pub(crate) async fn wait(state: &dyn Host, request_id: &str) -> Response {
    let Some(mut phase) = state.integrations().calls.subscribe(request_id) else {
        return detail(StatusCode::NOT_FOUND, "call_not_found", "a dona não conhece esta chamada", json!({}));
    };
    if !matches!(*phase.borrow_and_update(), Phase::Done { .. }) {
        let _ = tokio::time::timeout(WAIT_HOLD, phase.changed()).await;
    }
    let reply = phase.borrow().reply();
    json_response(StatusCode::OK, reply)
}
