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
use chrono::{DateTime, Utc};
use hangar_api::assistant::{
    Card, CardBody, CardState, Integration, IntegrationLogo, IntegrationState, MessageKind, RoundStatus, RoundTrigger, Settings,
    Status,
};
use hangar_assistant::{Error, Next, Store, next_round, stamp};
use hangar_integrations::{DiscoveredTool, IntegrationConfig, IntegrationStatus, Transport, brand_for, config_fingerprint};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::with_store;
use crate::mcp::integrations::{self as checked, SendError};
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
            break 'r failure(&Error::new(403, OWNER_ONLY.0, OWNER_ONLY.1));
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
    let method = req.method().as_str().to_owned();
    let path = req.uri().path().to_owned();
    let query = req.uri().query().unwrap_or_default().to_owned();
    let parts: Vec<&str> = path["/api/assistant".len()..].split('/').filter(|part| !part.is_empty()).collect();
    match (method.as_str(), parts.as_slice()) {
        ("GET", []) => status(st).await,
        ("GET", ["messages"]) => with_store(st, move |store| messages(store, &query)).await,
        ("POST", ["messages"]) => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Post {
                text: String,
            }
            let post: Post = body(req).await?;
            let message = with_store(st, move |store| {
                active(store)?;
                store.add_message(MessageKind::Owner, &post.text, None, None, Utc::now())
            })
            .await?;
            st.assistant.mark_changed();
            match st.assistant.dispatch() {
                Some(dispatch) => dispatch.request(RoundTrigger::Owner),
                // A mensagem fica gravada e entra na próxima rodada.
                None => tracing::warn!(code = "assistant_dispatch_missing", "mensagem do dono sem despachante para acordar"),
            }
            Ok(json!(message))
        }
        ("POST", ["cards", id, "hide"]) => change(st, id, CardState::Hidden).await,
        ("POST", ["cards", id, "start"]) => change(st, id, CardState::Started).await,
        ("POST", ["cards", id, "approve"]) => approve(routes, id).await,
        ("GET", ["rounds", id]) => {
            let id = (*id).to_owned();
            with_store(st, move |store| Ok(json!(store.round(&id)?))).await
        }
        ("PUT", ["settings"]) => {
            // Campo ausente volta ao padrão; `beta` (do `PUT /beta`) e `notes` são ignorados.
            let settings: Settings = body(req).await?;
            let state = st.clone();
            let saved = with_store(st, move |store| super::enable::save(&state, store, settings, Utc::now())).await?;
            Ok(json!(saved))
        }
        ("PUT", ["beta"]) => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Beta {
                beta: bool,
            }
            let Beta { beta } = body(req).await?;
            let state = st.clone();
            with_store(st, move |store| super::enable::set_beta(&state, store, beta, Utc::now())).await?;
            // Ligar o Beta não liga o Assistente: o liga-sozinho confere se pode.
            if beta {
                super::enable::integration_ready(st.clone());
            }
            status(st).await
        }
        ("DELETE", ["notes", id]) => {
            let id = (*id).to_owned();
            with_store(st, move |store| store.delete_note(&id)).await?;
            st.assistant.mark_changed();
            Ok(json!({"ok": true}))
        }
        ("POST", ["run"]) => {
            with_store(st, |store| active(store)).await?;
            let dispatch = st
                .assistant
                .dispatch()
                .ok_or_else(|| Error::new(503, "assistant_unavailable", "O despachante do Assistente não está rodando."))?;
            dispatch.request(RoundTrigger::Manual);
            Ok(json!({"ok": true}))
        }
        _ => Err(Error::new(404, "not_found", "rota do Assistente desconhecida")),
    }
}

/// O `GET /api/assistant`, também a resposta do `PUT /beta`.
async fn status(st: &Arc<AppState>) -> Result<Value, Error> {
    let read = with_store(st, |store| {
        let settings = store.settings()?;
        let running = store.last_round()?.is_some_and(|round| round.status == RoundStatus::Running);
        let next_run_at = next_run_at(store, &settings, Utc::now())?;
        Ok((settings, running, next_run_at))
    });
    let (read, integrations) = tokio::join!(read, integrations(st));
    let (settings, running, next_run_at) = read?;
    Ok(json!(Status { settings, machine: crate::dream::this_machine(st), running, next_run_at, integrations }))
}

/// A próxima rodada agendada, calculada aqui no fuso desta máquina: os clientes não fazem a conta no relógio do
/// aparelho. A que já venceu sai agora; fora de `Settings::active` não há.
fn next_run_at(store: &Store, settings: &Settings, now: DateTime<Utc>) -> Result<Option<String>, Error> {
    if !settings.active() {
        return Ok(None);
    }
    let last_scheduled = store.last_scheduled_round()?;
    let at = match next_round(settings, last_scheduled.as_ref(), now, &super::round::local_zone()) {
        None => None,
        Some(Next::At(at)) => Some(at),
        Some(Next::Now { .. }) => Some(now),
    };
    Ok(at.map(stamp))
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
    let mut rest = Vec::with_capacity(configs.len());
    // ponytail: o cofre de segredos não lê em lote; uma leitura por integração.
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
        let status = match checked::integration_status(st, &config).await {
            Ok(IntegrationStatus::Ready) => IntegrationState::Connected,
            Ok(IntegrationStatus::AuthRequired | IntegrationStatus::AuthExpired) => IntegrationState::AuthRequired,
            Ok(IntegrationStatus::Disabled) => IntegrationState::Disabled,
            Ok(IntegrationStatus::Error) => IntegrationState::Error,
            Err(reason) => {
                tracing::warn!(code = "assistant_integration_secrets_unreadable", "{reason}");
                IntegrationState::Error
            }
        };
        // A restrita a projetos fica fora da rodada (`integrations_list` do MCP): o Assistente não lê por ela.
        let readable = config.projects.is_empty() && checked::has_read_tool(st, &config) == Some(true);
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
    let (mut before, mut after, mut limit) = (None, None, PAGE);
    for (key, value) in form_urlencoded::parse(query.as_bytes()) {
        match key.as_ref() {
            "before" if !value.is_empty() => before = Some(value.into_owned()),
            "after" if !value.is_empty() => after = Some(value.into_owned()),
            "limit" => limit = value.parse().map_err(|_| Error::invalid("limit precisa ser um número"))?,
            _ => {}
        }
    }
    let messages = match (before, after) {
        (Some(_), Some(_)) => return Err(Error::invalid("use before ou after, não os dois")),
        (None, Some(after)) => store.messages_after(&after, limit)?,
        (before, None) => store.messages(before.as_deref(), limit)?,
    };
    Ok(json!({"messages": messages}))
}

async fn change(st: &Arc<AppState>, id: &str, next: CardState) -> Result<Value, Error> {
    let id = id.to_owned();
    let card = with_store(st, move |store| store.set_card_state(&id, next, None)).await?;
    st.assistant.mark_changed();
    Ok(json!(card))
}

/// As conferências que não enviam nada vêm antes de aprovar: a falha nelas dá 409 `assistant_card_stale` (a
/// integração não aceita mais a ação como foi proposta) ou 503 `assistant_unavailable` (registro ilegível,
/// autenticação local ou descoberta das ferramentas), e o cartão continua aberto para outro clique. Depois o cartão
/// vira `approved` (o segundo clique leva 409 e nada sai duas vezes) e só termina em `sent`, `failed` ou
/// `uncertain`; a configuração que muda entre a conferência e o envio dá `failed` e 409 `assistant_card_stale`.
async fn approve(routes: &Routes, id: &str) -> Result<Value, Error> {
    let id = id.to_owned();
    let card = {
        let id = id.clone();
        with_store(&routes.st, move |store| store.card(&id)).await?
    };
    // A conferência pode ir à rede: cartão já usado responde antes dela, como o `set_card_state` responderia.
    if card.state != CardState::Open {
        return Err(Error::new(409, "assistant_card_not_open", "Este cartão já foi usado ou escondido."));
    }
    let CardBody::Action { integration, tool, arguments, config_fingerprint: proposed, .. } = card.body else {
        return Err(Error::invalid("só cartão de ação se aprova"));
    };
    let (config, tool, fingerprint) = admission(&routes.st, &routes.api, &integration, &tool, &proposed).await?;
    let card = with_store(&routes.st, move |store| store.set_card_state(&id, CardState::Approved, None)).await?;
    routes.st.assistant.mark_changed();
    let (st, api) = (routes.st.clone(), routes.api.clone());
    let approved = card.clone();
    // Tarefa própria: o cliente que desiste no meio não deixa o cartão preso em `approved`.
    let sent = tokio::spawn(async move {
        let started = Arc::new(AtomicBool::new(false));
        let sent = checked::admit_and_send(&st, &api, None, config, &tool, arguments, fingerprint, true, false, started.clone()).await;
        let (state, answer) = match sent {
            Ok(output) if !output.is_error => (CardState::Sent, Answer::Card(None)),
            Ok(output) => (CardState::Failed, Answer::Card(Some(format!("o servidor da integração recusou: {}", output.text)))),
            // O pedido saiu: o efeito do outro lado é desconhecido, e o cartão não oferece reenviar.
            Err(error) if started.load(Ordering::SeqCst) => (CardState::Uncertain, Answer::Card(Some(error.into()))),
            // A admissão relê a configuração: o que mudou depois da conferência daqui também é cartão vencido.
            Err(SendError::Stale(reason)) => {
                (CardState::Failed, Answer::Stale(format!("a integração mudou durante o envio; nada foi enviado ({reason})")))
            }
            Err(SendError::Unavailable(reason)) => (CardState::Failed, Answer::Unavailable(reason)),
            Err(SendError::Other(reason)) => (CardState::Failed, Answer::Card(Some(reason))),
        };
        let reason = answer.reason().map(str::to_owned);
        let card = match finish_card(&st, &card, state, reason).await {
            Ok(card) => card,
            // O envio terminou mas o fim não se gravou: nunca "não saiu", que convidaria a repetir.
            Err(uncertain) => return Ok(json!(uncertain)),
        };
        let message = || card.error.clone().unwrap_or_default();
        match answer {
            Answer::Card(_) => Ok(json!(card)),
            Answer::Stale(_) => Err(Error::new(409, "assistant_card_stale", message())),
            Answer::Unavailable(_) => Err(Error::new(503, "assistant_unavailable", message())),
        }
    })
    .await;
    match sent {
        Ok(answer) => answer,
        Err(_) => {
            tracing::warn!(code = "assistant_send_failed", card = %approved.id, "o envio do cartão caiu no meio");
            let reason = "O envio caiu no meio. Confira na integração antes de repetir.".to_owned();
            let card = finish_card(&routes.st, &approved, CardState::Uncertain, Some(reason)).await.unwrap_or_else(|card| card);
            Ok(json!(card))
        }
    }
}

/// Grava o fim do envio, com uma segunda tentativa. Falhando as duas, `Err` traz o cartão como `uncertain`: no banco
/// ele fica `approved`, e a próxima subida o marca `uncertain` (`Store::recover`).
async fn finish_card(st: &Arc<AppState>, approved: &Card, state: CardState, reason: Option<String>) -> Result<Card, Card> {
    let mut last = None;
    for _ in 0..2 {
        let (id, reason) = (approved.id.clone(), reason.clone());
        match with_store(st, move |store| store.set_card_state(&id, state, reason.as_deref())).await {
            Ok(card) => {
                st.assistant.mark_changed();
                return Ok(card);
            }
            Err(error) => last = Some(error),
        }
    }
    let error = last.unwrap_or_else(Error::unavailable);
    tracing::warn!(code = error.code, detail = ?error.detail, card = %approved.id, ?state,
        "fim do envio do cartão do Assistente não gravado; respondido como incerto");
    st.assistant.mark_changed();
    Err(Card {
        state: CardState::Uncertain,
        error: Some("O envio terminou, mas o resultado não foi gravado. Confira antes de repetir.".to_owned()),
        ..approved.clone()
    })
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
    fn reason(&self) -> Option<&str> {
        match self {
            Self::Card(reason) => reason.as_deref(),
            Self::Stale(reason) | Self::Unavailable(reason) => Some(reason),
        }
    }
}

/// O que o `config_fingerprint` não cobre também se confere: ligada, sem restrição de projeto (o Assistente
/// não roda dentro de um), a ferramenta ainda existe e a política ainda deixa escrever. Nada sai daqui.
async fn admission(st: &AppState, api: &Router, integration: &str, tool: &str, proposed: &str)
    -> Result<(IntegrationConfig, DiscoveredTool, [u8; 32]), Error> {
    let stale = |what: &str| Error::new(409, "assistant_card_stale", format!("{what} depois da proposta; nada foi enviado"));
    let unavailable = |reason: String| Error::new(503, "assistant_unavailable", reason);
    let config = match st.integrations.registry.get(integration) {
        Ok(Some(config)) => config,
        Ok(None) => return Err(stale("a integração foi removida")),
        Err(error) => return Err(unavailable(checked::map_registry_error(error))),
    };
    if super::fingerprint_hex(&config) != proposed {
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
            checked::check_local_auth_state(st, &config).await.map_err(unavailable)?;
            let tools = checked::discover_tools_checked(st, api, &config.id, None).await.map_err(unavailable)?;
            tools.into_iter().find(|found| found.name == tool)
        }
    };
    let found = found.ok_or_else(|| stale("a ferramenta saiu da integração"))?;
    if super::mcp::access(&config, &found).is_none() {
        return Err(stale("a integração passou a Somente leitura"));
    }
    let fingerprint = config_fingerprint(&config);
    Ok((config, found, fingerprint))
}

/// Rodada e mensagem do dono só com `Settings::active`.
fn active(store: &Store) -> Result<(), Error> {
    if store.settings()?.active() {
        Ok(())
    } else {
        Err(Error::new(409, "assistant_disabled", "O Assistente está desligado."))
    }
}

async fn body<T: DeserializeOwned>(req: Request) -> Result<T, Error> {
    let raw = axum::body::to_bytes(req.into_body(), BODY_MAX).await.map_err(|_| Error::invalid("corpo grande demais ou ilegível"))?;
    serde_json::from_slice(&raw).map_err(|_| Error::invalid("corpo inválido"))
}

fn failure(error: &Error) -> Response {
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    hangar_core::http::detail(status, error.code, &error.message, json!({}))
}
