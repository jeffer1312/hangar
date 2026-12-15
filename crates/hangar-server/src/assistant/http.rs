//! Rotas `/api/assistant/*` das telas: conversa, cartões, rodadas, configuração e notas. Só o dono; o
//! convidado recebe 403 `assistant_owner_only`. O Aprovar de um cartão de ação é a aprovação da escrita: envia
//! pela mesma admissão da `integration_call` (`mcp::integrations::admit_and_send`), sem outro pedido.
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use axum::Router;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::any;
use chrono::Utc;
use hangar_api::assistant::{CardBody, CardState, MessageKind, RoundStatus, RoundTrigger, Settings};
use hangar_assistant::{Error, Store};
use hangar_integrations::{DiscoveredTool, IntegrationConfig, ToolAccess, classify_tool_access, config_fingerprint};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::mcp::integrations as checked;
use crate::routes::AppState;

const OWNER_ONLY: (&str, &str) = ("assistant_owner_only", "só o dono usa o Assistente");
const BODY_MAX: usize = 64 * 1024;
const PAGE: usize = 50;

struct Routes {
    st: Arc<AppState>,
    /// O roteador público: a descoberta de ferramentas e a admissão do envio o recebem.
    api: Router,
}

/// As rotas daqui, para a tabela das rotas do Rust (`owned_routes::rust_route`); o método desconhecido
/// recebe 404 aqui mesmo, sem repasse.
pub fn matches(path: &str) -> bool {
    path == "/api/assistant" || path.strip_prefix("/api/assistant/").is_some_and(|rest| !rest.is_empty())
}

pub fn router(st: Arc<AppState>, api: Router) -> Router {
    Router::new()
        .route("/api/assistant", any(route))
        .route("/api/assistant/{*rest}", any(route))
        .with_state(Arc::new(Routes { st, api }))
}

async fn route(State(routes): State<Arc<Routes>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    if let Some(response) = hangar_core::http_cors::preflight(req.method(), &headers) {
        return response;
    }
    let mut response = 'r: {
        if crate::telemetry_routes::guest(&req) {
            break 'r failure(&Error { status: 403, code: OWNER_ONLY.0, message: OWNER_ONLY.1.into() });
        }
        if let Err(refused) = routes.st.edge().owner_only(peer, &req, OWNER_ONLY).await {
            break 'r refused;
        }
        match handle(&routes, req).await {
            Ok(value) => hangar_core::http::json_response(StatusCode::OK, value),
            Err(error) => failure(&error),
        }
    };
    crate::routes::cors(&headers, response.headers_mut());
    response
}

async fn handle(routes: &Routes, req: Request) -> Result<Value, Error> {
    let st = &routes.st;
    let store = st.assistant.store(&st.hangar_dir)?;
    let method = req.method().as_str().to_owned();
    let path = req.uri().path().to_owned();
    let query = req.uri().query().unwrap_or_default().to_owned();
    let parts: Vec<&str> = path["/api/assistant".len()..].split('/').filter(|part| !part.is_empty()).collect();
    match (method.as_str(), parts.as_slice()) {
        ("GET", []) => {
            let settings = store.settings()?;
            let running = store.last_round()?.is_some_and(|round| round.status == RoundStatus::Running);
            Ok(json!({"enabled": settings.enabled, "settings": settings, "machine": crate::dream::this_machine(st), "running": running}))
        }
        ("GET", ["messages"]) => messages(&store, &query),
        ("POST", ["messages"]) => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Post {
                text: String,
            }
            let post: Post = body(req).await?;
            enabled(&store)?;
            let message = store.add_message(MessageKind::Owner, &post.text, None, None, Utc::now())?;
            st.assistant.mark_changed();
            match st.assistant.dispatch() {
                Some(dispatch) => dispatch.request(RoundTrigger::Owner),
                // A mensagem fica gravada e entra na próxima rodada.
                None => tracing::warn!(code = "assistant_dispatch_missing", "mensagem do dono sem despachante para acordar"),
            }
            Ok(json!(message))
        }
        ("POST", ["cards", id, "hide"]) => change(st, &store, id, CardState::Hidden),
        ("POST", ["cards", id, "start"]) => change(st, &store, id, CardState::Started),
        ("POST", ["cards", id, "approve"]) => approve(routes, store, id).await,
        ("GET", ["rounds", id]) => Ok(json!(store.round(id)?)),
        ("PUT", ["settings"]) => {
            // Campo ausente volta ao padrão; `notes` é ignorado pelo banco.
            let mut settings: Settings = body(req).await?;
            settings.configured = true;
            let saved = store.save_settings(settings, Utc::now())?;
            st.assistant.mark_changed();
            if let Some(dispatch) = st.assistant.dispatch() {
                dispatch.settings_changed();
            }
            Ok(json!(saved))
        }
        ("DELETE", ["notes", id]) => {
            store.delete_note(id)?;
            st.assistant.mark_changed();
            Ok(json!({"ok": true}))
        }
        ("POST", ["run"]) => {
            enabled(&store)?;
            let dispatch = st.assistant.dispatch().ok_or_else(|| {
                Error { status: 503, code: "assistant_unavailable", message: "O despachante do Assistente não está rodando.".into() }
            })?;
            dispatch.request(RoundTrigger::Manual);
            Ok(json!({"ok": true}))
        }
        _ => Err(Error { status: 404, code: "not_found", message: "rota do Assistente desconhecida".into() }),
    }
}

fn messages(store: &Store, query: &str) -> Result<Value, Error> {
    let (mut before, mut limit) = (None, PAGE);
    for (key, value) in form_urlencoded::parse(query.as_bytes()) {
        match key.as_ref() {
            "before" if !value.is_empty() => before = Some(value.into_owned()),
            "limit" => limit = value.parse().map_err(|_| invalid("limit precisa ser um número"))?,
            _ => {}
        }
    }
    Ok(json!({"messages": store.messages(before.as_deref(), limit)?}))
}

fn change(st: &AppState, store: &Store, id: &str, next: CardState) -> Result<Value, Error> {
    let card = store.set_card_state(id, next, None)?;
    st.assistant.mark_changed();
    Ok(json!(card))
}

/// O cartão vira `approved` antes de tudo: o segundo clique leva 409 e nada sai duas vezes. Depois dele o
/// cartão só termina em `sent`, `failed` ou `uncertain`; a configuração que mudou desde a proposta dá
/// `failed` e 409 `assistant_card_stale`, sem envio.
async fn approve(routes: &Routes, store: Arc<Store>, id: &str) -> Result<Value, Error> {
    let card = store.set_card_state(id, CardState::Approved, None)?;
    routes.st.assistant.mark_changed();
    let (st, api) = (routes.st.clone(), routes.api.clone());
    // Tarefa própria: o cliente que desiste no meio não deixa o cartão preso em `approved`.
    let sent = tokio::spawn(async move {
        let CardBody::Action { integration, tool, arguments, config_fingerprint: proposed, .. } = card.body else {
            return Err(invalid("só cartão de ação se aprova"));
        };
        let (state, error, stale) = match admission(&st, &api, &integration, &tool, &proposed).await {
            Err(Refusal::Stale(reason)) => (CardState::Failed, Some(reason), true),
            Err(Refusal::Failed(reason)) => (CardState::Failed, Some(reason), false),
            Ok((config, tool, fingerprint)) => {
                let started = Arc::new(AtomicBool::new(false));
                let sent = checked::admit_and_send(&st, &api, None, config, &tool, arguments, fingerprint, true, false,
                    started.clone()).await;
                match sent {
                    Ok(output) if !output.is_error => (CardState::Sent, None, false),
                    Ok(output) => (CardState::Failed, Some(format!("o servidor da integração recusou: {}", output.text)), false),
                    // O pedido saiu: o efeito do outro lado é desconhecido, e o cartão não oferece reenviar.
                    Err(reason) if started.load(Ordering::SeqCst) => (CardState::Uncertain, Some(reason), false),
                    Err(reason) => (CardState::Failed, Some(reason), false),
                }
            }
        };
        let card = store.set_card_state(&card.id, state, error.as_deref());
        st.assistant.mark_changed();
        let card = card?;
        if stale {
            return Err(Error { status: 409, code: "assistant_card_stale", message: card.error.unwrap_or_default() });
        }
        Ok(json!(card))
    })
    .await;
    sent.unwrap_or_else(|_| Err(Error { status: 500, code: "assistant_send_failed", message: "o envio do cartão caiu".into() }))
}

enum Refusal {
    /// A integração não aceita mais a ação como foi proposta.
    Stale(String),
    /// Nada saiu, por outro motivo (rede, autenticação).
    Failed(String),
}

/// O que o `config_fingerprint` não cobre também se confere: ligada, sem restrição de projeto (o Assistente
/// não roda dentro de um), a ferramenta ainda existe e a política ainda deixa escrever.
async fn admission(st: &AppState, api: &Router, integration: &str, tool: &str, proposed: &str)
    -> Result<(IntegrationConfig, DiscoveredTool, [u8; 32]), Refusal> {
    let stale = |what: &str| Refusal::Stale(format!("{what} depois da proposta; nada foi enviado"));
    let config = checked::load_integration(st, integration).map_err(|_| stale("a integração foi removida"))?;
    let fingerprint = config_fingerprint(&config);
    if fingerprint.iter().map(|b| format!("{b:02x}")).collect::<String>() != proposed {
        return Err(stale("o destino ou a autenticação da integração mudou"));
    }
    if !config.enabled {
        return Err(stale("a integração foi desligada"));
    }
    if !config.projects.is_empty() {
        return Err(stale("a integração ficou restrita a projetos"));
    }
    let found = match st.integrations.tools_cache.get_tool(&config.id, tool) {
        Some(found) => Some(found),
        None => {
            checked::check_local_auth_state(st, &config).await.map_err(Refusal::Failed)?;
            let tools = checked::discover_tools_checked(st, api, &config.id, None).await.map_err(Refusal::Failed)?;
            tools.into_iter().find(|found| found.name == tool)
        }
    };
    let found = found.ok_or_else(|| stale("a ferramenta saiu da integração"))?;
    if classify_tool_access(config.policy, &config.allowed_tools, found.read_only_hint, &found.name) == ToolAccess::Blocked {
        return Err(stale("a integração passou a Somente leitura"));
    }
    Ok((config, found, fingerprint))
}

fn enabled(store: &Store) -> Result<(), Error> {
    if store.settings()?.enabled {
        Ok(())
    } else {
        Err(Error { status: 409, code: "assistant_disabled", message: "O Assistente está desligado.".into() })
    }
}

fn invalid(message: &str) -> Error {
    Error { status: 400, code: "assistant_invalid", message: message.into() }
}

async fn body<T: DeserializeOwned>(req: Request) -> Result<T, Error> {
    let raw = axum::body::to_bytes(req.into_body(), BODY_MAX).await.map_err(|_| invalid("corpo grande demais ou ilegível"))?;
    serde_json::from_slice(&raw).map_err(|_| invalid("corpo inválido"))
}

fn failure(error: &Error) -> Response {
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    hangar_core::http::detail(status, error.code, &error.message, json!({}))
}
