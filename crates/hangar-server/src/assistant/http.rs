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
use chrono::{DateTime, SecondsFormat, Utc};
use hangar_api::assistant::{
    CardBody, CardState, Integration, IntegrationLogo, IntegrationState, MessageKind, Round, RoundStatus, RoundTrigger, Settings,
};
use hangar_assistant::{Error, Next, Store, next_round};
use hangar_integrations::{
    DiscoveredTool, IntegrationConfig, IntegrationStatus, ToolAccess, Transport, brand_for, classify_tool_access, compute_status,
    config_fingerprint,
};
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
            let last = store.last_round()?;
            let running = last.as_ref().is_some_and(|round| round.status == RoundStatus::Running);
            let next_run_at = next_run_at(&store, &settings, last.as_ref(), Utc::now())?;
            Ok(json!({"enabled": settings.enabled, "settings": settings, "machine": crate::dream::this_machine(st), "running": running,
                "next_run_at": next_run_at, "integrations": integrations(st).await}))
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
            // Campo ausente volta ao padrão, menos o `beta`, que só o interruptor do Beta manda; `notes` é ignorado
            // pelo banco.
            let raw: Value = body(req).await?;
            let sent_beta = raw.get("beta").is_some();
            let mut settings: Settings = serde_json::from_value(raw).map_err(|_| invalid("corpo inválido"))?;
            let before = store.settings()?;
            if !sent_beta {
                settings.beta = before.beta;
            }
            let saved = super::enable::save(st, &store, settings, Utc::now())?;
            // Ligar o Beta não liga o Assistente: o liga-sozinho confere de novo se pode.
            if saved.beta && !before.beta {
                super::enable::integration_ready(st.clone());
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
            let dispatch = st.assistant.dispatch().ok_or_else(|| unavailable("O despachante do Assistente não está rodando.".into()))?;
            dispatch.request(RoundTrigger::Manual);
            Ok(json!({"ok": true}))
        }
        _ => Err(Error { status: 404, code: "not_found", message: "rota do Assistente desconhecida".into() }),
    }
}

/// A próxima rodada agendada, calculada aqui no fuso desta máquina: os clientes não fazem a conta no relógio do
/// aparelho. A que já venceu sai agora.
fn next_run_at(store: &Store, settings: &Settings, last: Option<&Round>, now: DateTime<Utc>) -> Result<Option<String>, Error> {
    let last_scheduled = store.last_scheduled_round()?;
    let at = match next_round(settings, last, last_scheduled.as_ref(), now, &super::round::local_zone()) {
        None => None,
        Some(Next::At(at)) => Some(at),
        Some(Next::Now { .. }) => Some(now),
    };
    Ok(at.map(|at| at.to_rfc3339_opts(SecondsFormat::Secs, true)))
}

/// Gmail, Google Agenda e Slack aparecem sempre, nesta ordem; as outras integrações do servidor vêm depois.
const FEATURED: [(&str, &str, IntegrationLogo); 3] = [
    ("google-gmail", "Gmail", IntegrationLogo::Gmail),
    ("google-calendar", "Google Agenda", IntegrationLogo::GoogleCalendar),
    ("slack", "Slack", IntegrationLogo::Slack),
];

fn featured(status: IntegrationState) -> Vec<Integration> {
    FEATURED.iter().map(|(id, name, logo)| Integration {
        id: (*id).to_owned(), name: (*name).to_owned(), logo: Some(*logo), status, readable: false,
    }).collect()
}

async fn integrations(st: &AppState) -> Vec<Integration> {
    let configs = match st.integrations.registry.list() {
        Ok(configs) => configs,
        Err(error) => {
            tracing::warn!(code = "assistant_integrations_unreadable", "registro de integrações ilegível: {}", checked::map_registry_error(error));
            return featured(IntegrationState::Error);
        }
    };
    let last_errors = st.integrations.last_errors_snapshot();
    let mut rest = Vec::with_capacity(configs.len());
    for config in configs {
        let url = match &config.transport {
            Transport::RemoteHttp { url, .. } => Some(url.as_str()),
            Transport::LocalStdio { .. } | Transport::Builtin { .. } => None,
        };
        let logo = brand_for(config.preset.as_deref(), url).and_then(|brand| match brand.icon.as_str() {
            "gmail" => Some(IntegrationLogo::Gmail),
            "googlecalendar" => Some(IntegrationLogo::GoogleCalendar),
            "slack" => Some(IntegrationLogo::Slack),
            _ => None,
        });
        let status = match st.integrations.secrets.get(&config.id).await {
            Ok(secrets) => match compute_status(&config, secrets.as_ref()) {
                IntegrationStatus::Ready if last_errors.contains_key(&config.id) => IntegrationState::Error,
                IntegrationStatus::Ready => IntegrationState::Connected,
                IntegrationStatus::AuthRequired | IntegrationStatus::AuthExpired => IntegrationState::AuthRequired,
                IntegrationStatus::Disabled => IntegrationState::Disabled,
                IntegrationStatus::Error => IntegrationState::Error,
            },
            Err(error) => {
                tracing::warn!(code = "assistant_integration_secrets_unreadable", "{}", checked::map_secret_store_error(error));
                IntegrationState::Error
            }
        };
        // A restrita a projetos fica fora da rodada (`integrations_list` do MCP): o Assistente não lê por ela.
        let readable = config.projects.is_empty()
            && st.integrations.tools_cache.get(&config.id).is_some_and(|tools| tools.iter().any(|tool| tool.read_only_hint == Some(true)));
        rest.push(Integration { id: config.id, name: config.name, logo, status, readable });
    }
    let mut out = Vec::with_capacity(rest.len() + FEATURED.len());
    for placeholder in featured(IntegrationState::NotConnected) {
        let (found, others): (Vec<_>, Vec<_>) = rest.into_iter().partition(|row| row.logo == placeholder.logo);
        rest = others;
        if found.is_empty() {
            out.push(placeholder);
        } else {
            out.extend(found);
        }
    }
    out.extend(rest);
    out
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
/// cartão só termina em `sent`, `failed` ou `uncertain`. Sem envio, a configuração que mudou desde a
/// proposta (também entre a conferência e o envio) dá `failed` e 409 `assistant_card_stale`, e o registro de
/// integrações ilegível dá `failed` e 503 `assistant_unavailable`.
async fn approve(routes: &Routes, store: Arc<Store>, id: &str) -> Result<Value, Error> {
    // Registro ilegível antes de aprovar: o cartão fica aberto para outro clique.
    routes.st.integrations.registry.load().map_err(|error| unavailable(checked::map_registry_error(error)))?;
    let card = store.set_card_state(id, CardState::Approved, None)?;
    routes.st.assistant.mark_changed();
    let (st, api) = (routes.st.clone(), routes.api.clone());
    // Tarefa própria: o cliente que desiste no meio não deixa o cartão preso em `approved`.
    let sent = tokio::spawn(async move {
        let CardBody::Action { integration, tool, arguments, config_fingerprint: proposed, .. } = card.body else {
            return Err(invalid("só cartão de ação se aprova"));
        };
        let (state, answer) = match admission(&st, &api, &integration, &tool, &proposed).await {
            Err(answer) => (CardState::Failed, answer),
            Ok((config, tool, fingerprint)) => {
                let started = Arc::new(AtomicBool::new(false));
                let sent = checked::admit_and_send(&st, &api, None, config, &tool, arguments, fingerprint, true, false,
                    started.clone()).await;
                match sent {
                    Ok(output) if !output.is_error => (CardState::Sent, Answer::Card(None)),
                    Ok(output) => (CardState::Failed, Answer::Card(Some(format!("o servidor da integração recusou: {}", output.text)))),
                    // O pedido saiu: o efeito do outro lado é desconhecido, e o cartão não oferece reenviar.
                    Err(reason) if started.load(Ordering::SeqCst) => (CardState::Uncertain, Answer::Card(Some(reason))),
                    Err(reason) => (CardState::Failed, Answer::before_send(reason)),
                }
            }
        };
        let card = store.set_card_state(&card.id, state, answer.reason());
        st.assistant.mark_changed();
        let card = card?;
        let message = || card.error.clone().unwrap_or_default();
        match answer {
            Answer::Card(_) => Ok(json!(card)),
            Answer::Stale(_) => Err(Error { status: 409, code: "assistant_card_stale", message: message() }),
            Answer::Unavailable(_) => Err(unavailable(message())),
        }
    })
    .await;
    sent.unwrap_or_else(|_| Err(Error { status: 500, code: "assistant_send_failed", message: "o envio do cartão caiu".into() }))
}

/// Como a rota responde ao fim do Aprovar.
enum Answer {
    /// 200 com o cartão e o erro dele: enviado, recusado do outro lado, nada saiu (rede, autenticação) ou incerto.
    Card(Option<String>),
    /// 409: a integração não aceita mais a ação como foi proposta.
    Stale(String),
    /// 503: o registro de integrações não se leu; nada saiu.
    Unavailable(String),
}

impl Answer {
    /// A recusa da admissão do envio (`admit_and_send`), que relê a configuração: o que mudou depois da
    /// conferência daqui também é cartão vencido.
    fn before_send(reason: String) -> Self {
        let code = reason.split(':').next().unwrap_or_default();
        match code {
            "integration_not_found" | "integration_disabled" | "integration_config_changed" | "integration_project_denied"
            | "integration_read_only" => Self::Stale(format!("a integração mudou durante o envio; nada foi enviado ({reason})")),
            "integration_registry_io" | "integration_registry_corrupted" => Self::Unavailable(reason),
            _ => Self::Card(Some(reason)),
        }
    }

    fn reason(&self) -> Option<&str> {
        match self {
            Self::Card(reason) => reason.as_deref(),
            Self::Stale(reason) | Self::Unavailable(reason) => Some(reason),
        }
    }
}

/// O que o `config_fingerprint` não cobre também se confere: ligada, sem restrição de projeto (o Assistente
/// não roda dentro de um), a ferramenta ainda existe e a política ainda deixa escrever.
async fn admission(st: &AppState, api: &Router, integration: &str, tool: &str, proposed: &str)
    -> Result<(IntegrationConfig, DiscoveredTool, [u8; 32]), Answer> {
    let stale = |what: &str| Answer::Stale(format!("{what} depois da proposta; nada foi enviado"));
    let config = match st.integrations.registry.get(integration) {
        Ok(Some(config)) => config,
        Ok(None) => return Err(stale("a integração foi removida")),
        Err(error) => return Err(Answer::Unavailable(checked::map_registry_error(error))),
    };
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
            checked::check_local_auth_state(st, &config).await.map_err(|reason| Answer::Card(Some(reason)))?;
            let tools = checked::discover_tools_checked(st, api, &config.id, None).await.map_err(|reason| Answer::Card(Some(reason)))?;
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
    let settings = store.settings()?;
    if settings.enabled && settings.beta {
        Ok(())
    } else {
        Err(Error { status: 409, code: "assistant_disabled", message: "O Assistente está desligado.".into() })
    }
}

fn unavailable(message: String) -> Error {
    Error { status: 503, code: "assistant_unavailable", message }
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
