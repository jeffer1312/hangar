//! Rotas `/api/assistant/*` das telas: conversa, cartões, rodadas, configuração e notas. Só o dono; o
//! convidado recebe 403 `assistant_owner_only`. O Aprovar de um cartão de ação é a aprovação da escrita: envia
//! pela mesma admissão da `integration_call` (`mcp::integrations::admit_and_send`), sem outro pedido. O cartão de uma
//! tool do Hangar (`mcp::HANGAR`) roda a tool como o Assistente. `/whatsapp` traz os números da semana do WhatsApp do
//! agente, grava os contatos vigiados de cada número e tira alguém dos recusados.
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

use axum::Router;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::any;
use chrono::{DateTime, Utc};
use hangar_api::assistant::{
    Card, CardBody, CardState, DismissReason, Integration, Opened, IntegrationLogo, IntegrationState, MAX_ATTACHMENTS, MAX_MENTIONS, PENDING_ANSWER_MAX, PendingState,
    RoundStatus,
    RoundTrigger, SessionMention, Settings, Status, WatchMode, WatchedContact, WhatsappNumber,
};
use hangar_assistant::{Error, HostFuture, Next, Store, next_round, stamp};
use hangar_integrations::{DiscoveredTool, IntegrationConfig, IntegrationStatus, config_fingerprint};
use hangar_whatsapp::ApprovedEnd;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::service::CardDesk;
use super::service::steps::{logo_of, with_steps};
use super::{shared, with_store};
use crate::mcp::integrations::{self as checked, SendError};
use crate::routes::AppState;

const OWNER_ONLY: (&str, &str) = ("assistant_owner_only", "só o dono usa o Assistente");
const BODY_MAX: usize = 64 * 1024;
const PAGE: usize = 50;
const PENDING_IDS_MAX: usize = 1000;

struct Routes {
    st: Arc<AppState>,
    /// O roteador público: a descoberta de ferramentas e a admissão do envio o recebem.
    api: Router,
    /// As tools do Hangar que o cartão `HANGAR` aprovado roda.
    tools: Arc<crate::mcp::tools::Tools>,
}

pub fn router(st: Arc<AppState>, api: Router, tools: Arc<crate::mcp::tools::Tools>) -> Router {
    let routes = Arc::new(Routes { st: st.clone(), api, tools });
    st.assistant.set_cards(Arc::new(RouteDesk(Arc::downgrade(&routes))));
    Router::new()
        .route("/api/assistant", any(route))
        .route("/api/assistant/{*rest}", any(route))
        .with_state(routes)
}

/// O Aprovar e o Descartar destas rotas. Fraco: o roteador é quem guarda as rotas.
struct RouteDesk(Weak<Routes>);

impl CardDesk for RouteDesk {
    fn approve<'a>(&'a self, id: &'a str) -> HostFuture<'a, Result<Value, Error>> {
        Box::pin(async move {
            let routes = self.0.upgrade().ok_or_else(Error::unavailable)?;
            approve_detached(&routes, id.to_owned(), None).await
        })
    }

    fn dismiss<'a>(&'a self, id: &'a str) -> HostFuture<'a, Result<Value, Error>> {
        Box::pin(async move {
            let routes = self.0.upgrade().ok_or_else(Error::unavailable)?;
            dismiss_card(&routes.st, id.to_owned(), DismissReason::Later, None).await
        })
    }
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
        if let Some(rest) = req.uri().path().strip_prefix("/api/assistant/uploads").map(str::to_owned) {
            break 'r uploads(&routes.st, &rest, req).await;
        }
        if let Some(rest) = req.uri().path().strip_prefix("/api/assistant/look").filter(|rest| rest.is_empty() || rest.starts_with('/')).map(str::to_owned) {
            break 'r super::look::handle(&routes.st, &rest, req).await;
        }
        match handle(&routes, req).await {
            Ok(value) => hangar_core::http::json_response(StatusCode::OK, value),
            Err(error) => failure(&error),
        }
    };
    crate::routes::cors(&headers, response.headers_mut());
    response
}

async fn handle(routes: &Arc<Routes>, req: Request) -> Result<Value, Error> {
    let st = &routes.st;
    let method = req.method().as_str().to_owned();
    let path = req.uri().path().to_owned();
    let query = req.uri().query().unwrap_or_default().to_owned();
    let parts: Vec<&str> = path["/api/assistant".len()..].split('/').filter(|part| !part.is_empty()).collect();
    match (method.as_str(), parts.as_slice()) {
        ("GET", []) => status(st).await,
        ("GET", ["messages"]) => {
            let tasks = st.scheduled_tasks.published();
            let (value, expired) = with_store(st, move |store| messages(store, &query, tasks.as_deref().map(Vec::as_slice))).await?;
            if expired > 0 {
                st.assistant.mark_changed();
            }
            Ok(value)
        }
        ("GET", ["slack", "channels"]) => slack_channels(routes).await,
        ("POST", ["messages"]) => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Post {
                #[serde(default)]
                text: String,
                /// Nomes devolvidos por `POST /uploads`; só os que estão no cofre do Assistente.
                #[serde(default)]
                attachments: Vec<String>,
                /// Sessões mencionadas com `@` pelo dono, com o alvo canônico delas.
                #[serde(default)]
                mentions: Vec<SessionMention>,
            }
            let post: Post = body(req).await?;
            check_attachments(st, &post.attachments).await?;
            let mentions = normalize_mentions(st, post.mentions).await?;
            let message = with_store(st, move |store| {
                active(store)?;
                store.add_owner_message_with_mentions(&post.text, post.attachments, mentions, Utc::now())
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
        ("POST", ["seen"]) => {
            #[derive(Default, Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Seen {
                #[serde(default)]
                up_to_seq: Option<i64>,
            }
            let Seen { up_to_seq } = optional_body(req).await?;
            let (seen_seq, open_cards, unseen_cards, expired) = with_store(st, move |store| {
                let expired = store.expire_due_cards(Utc::now())?;
                let seen_seq = store.mark_seen(up_to_seq)?;
                Ok((seen_seq, store.open_card_count()?, store.unseen_count()?, expired))
            })
            .await?;
            if expired > 0 {
                st.assistant.mark_changed();
            } else {
                st.assistant.mark_counts_changed();
            }
            Ok(json!({"seen_seq": seen_seq, "open_cards": open_cards, "unseen_cards": unseen_cards}))
        }
        ("GET", ["cards"]) => {
            let state = form_urlencoded::parse(query.as_bytes())
                .find(|(k, _)| k == "state")
                .map(|(_, v)| v.into_owned());
            if let Some(state) = state.as_deref().filter(|s| !s.is_empty() && *s != "open") {
                return Err(Error::invalid(format!("filtro state='{state}' inválido; use state=open")));
            }
            let tasks = st.scheduled_tasks.published();
            let (value, expired) = with_store(st, move |store| open_cards_list(store, tasks.as_deref().map(Vec::as_slice))).await?;
            if expired > 0 {
                st.assistant.mark_changed();
            }
            Ok(value)
        }
        ("POST", ["cards", "dismiss-batch"]) => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct DismissBatch {
                ids: Vec<String>,
                #[serde(default)]
                reason: Option<DismissReason>,
                #[serde(default)]
                dismissal: Option<String>,
            }
            let DismissBatch { ids, reason, dismissal } = body(req).await?;
            let (dismissal, cards, open_cards, unseen_cards) = with_store(st, move |store| {
                let (dismissal, cards) = store.dismiss_cards_batch(&ids, reason, dismissal.as_deref(), Utc::now())?;
                Ok((dismissal, cards, store.open_card_count()?, store.unseen_count()?))
            })
            .await?;
            st.assistant.mark_changed();
            Ok(json!({"dismissal": dismissal, "cards": cards, "open_cards": open_cards, "unseen_cards": unseen_cards}))
        }
        ("POST", ["cards", "restore-batch"]) => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct RestoreBatch {
                ids: Vec<String>,
                dismissal: String,
            }
            let RestoreBatch { ids, dismissal } = body(req).await?;
            let (cards, open_cards, unseen_cards) = with_store(st, move |store| {
                let cards = store.restore_cards_batch(&ids, &dismissal, Utc::now())?;
                Ok((cards, store.open_card_count()?, store.unseen_count()?))
            })
            .await?;
            st.assistant.mark_changed();
            Ok(json!({"cards": cards, "open_cards": open_cards, "unseen_cards": unseen_cards}))
        }
        ("POST", ["cards", id, "hide"]) => {
            #[derive(Default, Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Hide {
                #[serde(default)]
                dismissal: Option<String>,
            }
            let Hide { dismissal } = optional_body(req).await?;
            let id = (*id).to_owned();
            let result = with_store(st, move |store| store.hide_card(&id, dismissal.as_deref(), Utc::now())).await;
            match result {
                Ok(card) => {
                    st.assistant.mark_changed();
                    Ok(json!(card))
                }
                Err(err) => {
                    if err.code == "assistant_card_expired" {
                        st.assistant.mark_changed();
                    }
                    Err(err)
                }
            }
        }
        ("POST", ["cards", id, "start"]) => {
            // Corpo opcional: cliente antigo inicia sem dizer a sessão.
            #[derive(Default, Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Start {
                #[serde(default)]
                session: Option<String>,
                /// O que abriu de fato; cliente antigo não manda.
                #[serde(default)]
                opened: Option<Opened>,
            }
            let id = (*id).to_owned();
            let start: Start = optional_body(req).await?;
            let card = with_store(st, move |store| store.start_task(&id, start.session.as_deref(), start.opened)).await?;
            st.assistant.mark_changed();
            follow_started(st, &card);
            Ok(json!(card))
        }
        ("POST", ["cards", id, "dismiss"]) => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Dismiss {
                reason: DismissReason,
                /// O id que o cliente dá a este descarte, para achar o próprio descarte quando a resposta se perde.
                #[serde(default)]
                dismissal: Option<String>,
            }
            let Dismiss { reason, dismissal } = body(req).await?;
            dismiss_card(st, (*id).to_owned(), reason, dismissal).await
        }
        ("POST", ["cards", id, "restore"]) => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Restore {
                /// O descarte que este Desfazer desfaz (`Card::dismissal`).
                dismissal: String,
            }
            let Restore { dismissal } = body(req).await?;
            let id = (*id).to_owned();
            let result = with_store(st, move |store| store.restore_card(&id, &dismissal, Utc::now())).await;
            match result {
                Ok(card) => {
                    st.assistant.mark_changed();
                    Ok(json!(card))
                }
                Err(err) => {
                    if err.code == "assistant_card_expired" {
                        st.assistant.mark_changed();
                    }
                    Err(err)
                }
            }
        }
        ("POST", ["cards", id, "send"]) => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Send {
                /// A sessão que a tela mostrava no clique: a entrega vai a ela, nunca a um `send_to` que outra tela trocou.
                session: String,
            }
            let Send { session } = body(req).await?;
            let id = (*id).to_owned();
            detached(routes, id.clone(), move |routes| async move { send_card(&routes, &id, &session).await }).await
        }
        ("POST", ["cards", id, "approve"]) => {
            // Corpo opcional: só a cobrança manda o texto da tela.
            #[derive(Default, Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Approve {
                #[serde(default)]
                text: Option<String>,
            }
            let Approve { text } = optional_body(req).await?;
            approve_detached(routes, (*id).to_owned(), text).await
        }
        ("POST", ["cards", id, "edit"]) => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Edit {
                text: String,
                /// O título novo da PM do Help; os outros cartões não têm.
                #[serde(default)]
                title: Option<String>,
            }
            let Edit { text, title } = body(req).await?;
            Ok(json!(edit_card(routes, (*id).to_owned(), text, title).await?))
        }
        ("GET", ["pendings"]) => with_store(st, move |store| pendings(store, &query)).await,
        ("POST", ["pendings", id, "answer"]) => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Answer {
                text: String,
                /// O `PendingAsk::reply` da pergunta que o dono viu.
                reply: String,
            }
            let from = (req.headers().clone(), req.extensions().get::<ConnectInfo<SocketAddr>>().map(|info| info.0));
            let Answer { text, reply } = body(req).await?;
            let text = text.trim().to_owned();
            if text.is_empty() || text.chars().count() > PENDING_ANSWER_MAX {
                return Err(Error::invalid(format!("A resposta precisa ter de 1 a {PENDING_ANSWER_MAX} caracteres.")));
            }
            let (st, id) = (st.clone(), (*id).to_owned());
            // Tarefa própria: a tela que desiste no meio não deixa a resposta entregue com a pendência aberta.
            match tokio::spawn(async move { answer_pending(&st, id, &text, &reply, from).await }).await {
                Ok(answer) => answer,
                Err(error) => {
                    tracing::error!(code = "assistant_answer_failed", reason = %join_failure(error), "a resposta à sessão caiu no meio");
                    Err(Error::unavailable())
                }
            }
        }
        ("POST", ["pendings", id, action @ ("resolve" | "snooze" | "mute")]) => {
            let (id, action) = ((*id).to_owned(), (*action).to_owned());
            let until = if action == "snooze" {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Snooze {
                    until: SnoozeFor,
                }
                let Snooze { until } = body(req).await?;
                Some(snooze_until(until, Utc::now(), &super::round::local_zone()))
            } else {
                None
            };
            let pending = with_store(st, move |store| {
                let now = Utc::now();
                match until {
                    Some(until) => store.snooze_pending(&id, until, now),
                    None if action == "mute" => store.mute_pending(&id, now),
                    None => store.resolve_pending(&id, now),
                }
            })
            .await?;
            st.assistant.mark_pendings_changed();
            Ok(json!(pending))
        }
        ("GET", ["whatsapp"]) => with_store(st, |store| store.whatsapp_overview(Utc::now())).await.map(|overview| json!(overview)),
        ("PUT", ["whatsapp", "watched"]) => {
            // O número do topo vale para todos: o do contato é opcional e, vindo, tem de ser o mesmo.
            #[derive(Deserialize)]
            struct Contact {
                #[serde(default)]
                number: Option<WhatsappNumber>,
                jid: String,
                #[serde(default)]
                name: String,
                mode: WatchMode,
            }
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Watched {
                number: WhatsappNumber,
                contacts: Vec<Contact>,
            }
            let Watched { number, contacts } = body(req).await?;
            if contacts.iter().any(|contact| contact.number.is_some_and(|own| own != number)) {
                return Err(Error::invalid("Os contatos vigiados vão no número do pedido."));
            }
            let contacts: Vec<WatchedContact> =
                contacts.into_iter().map(|contact| WatchedContact { number, jid: contact.jid, name: contact.name, mode: contact.mode }).collect();
            let overview = with_store(st, move |store| {
                let now = Utc::now();
                store.set_watched_contacts(number, contacts, now)?;
                store.whatsapp_overview(now)
            })
            .await?;
            Ok(json!(overview))
        }
        ("POST", ["whatsapp", "unignore"]) => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Unignore {
                jid: String,
            }
            let Unignore { jid } = body(req).await?;
            let overview = with_store(st, move |store| {
                store.unignore_contact(&jid)?;
                store.whatsapp_overview(Utc::now())
            })
            .await?;
            Ok(json!(overview))
        }
        ("GET", ["rounds", id]) => {
            let id = (*id).to_owned();
            let round = with_store(st, move |store| store.round(&id)).await?;
            Ok(json!(with_steps(&**st, round)))
        }
        ("PUT", ["settings"]) => {
            // Campo ausente fica como está gravado: o cliente manda só o que mudou, e o antigo não apaga o que não conhece.
            // `beta` (do `PUT /beta`) e `notes` são ignorados.
            let patch: serde_json::Map<String, Value> = body(req).await?;
            let state = st.clone();
            let saved = with_store(st, move |store| super::enable::save_patch(&state, store, &patch, Utc::now())).await?;
            Ok(with_legacy_budget(json!(saved)))
        }
        ("GET", ["overview"]) => {
            let now = Utc::now();
            with_store(st, move |store| {
                let since = now - chrono::Duration::days(8);
                let (rounds, messages) = (store.rounds_since(since)?, store.messages_since(since)?);
                Ok(json!(hangar_assistant::overview(&rounds, &messages, now.with_timezone(&super::round::local_zone()))))
            })
            .await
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
                super::enable::integrations_changed(st.clone());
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

/// As sessões com resposta a caminho: duas telas não respondem à mesma pergunta, e uma máquina lenta não segura as outras.
static ANSWERING: std::sync::Mutex<std::collections::BTreeSet<String>> = std::sync::Mutex::new(std::collections::BTreeSet::new());
/// A última resposta já respondida de cada sessão: a lista demora a ver o turno novo, e duas pendências da mesma resposta
/// mandariam dois textos. Junto, a pendência que pode repetir: a que ficou sem confirmação.
static ANSWERED: std::sync::Mutex<std::collections::BTreeMap<String, (String, Option<String>)>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

struct Answering(String);

impl Answering {
    fn start(session: &str) -> Option<Self> {
        let mut open = ANSWERING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        open.insert(session.to_owned()).then(|| Self(session.to_owned()))
    }
}

impl Drop for Answering {
    fn drop(&mut self) {
        ANSWERING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&self.0);
    }
}

/// A resposta do dono à sessão de `Pending::ask`, como mensagem dele. Só sai se ela ainda está parada na mesma pergunta: a
/// resposta pronta de uma pergunta antiga autorizaria outra coisa.
async fn answer_pending(st: &Arc<AppState>, id: String, text: &str, seen: &str, from: (axum::http::HeaderMap, Option<SocketAddr>)) -> Result<Value, Error> {
    use super::followup::NotAsking;
    let moved = || Error::new(409, "assistant_ask_moved", "A sessão já andou depois dessa pergunta. Abra a conversa antes de responder.");
    let closed = || Error::new(409, "assistant_pending_closed", "Esta pendência já foi fechada.");
    let wanted = id.clone();
    let pending = with_store(st, move |store| store.pendings(&[wanted], Utc::now())).await?.pop().ok_or_else(|| Error::missing("A pendência"))?;
    if pending.state != PendingState::Open {
        return Err(closed());
    }
    let ask = pending.ask.ok_or_else(moved)?;
    let _one = Answering::start(&ask.session).ok_or_else(moved)?;
    let answered = || ANSWERED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // A rodada pode ter trocado a pergunta entre o toque e a chegada, sem a tela saber.
    let taken = answered().get(&ask.session).is_some_and(|(reply, retry)| *reply == ask.reply && retry.as_deref() != Some(id.as_str()));
    if ask.reply != seen || taken {
        return Err(moved());
    }
    match super::followup::asking(&shared(st), &ask.session).await {
        Ok(reply) if reply == ask.reply => {}
        Ok(_) | Err(NotAsking::Busy) => return Err(moved()),
        Err(NotAsking::Gone) => return Err(Error::new(409, "assistant_ask_gone", "A sessão foi fechada ou mudou de nome.")),
        Err(NotAsking::Bench) => return Err(Error::new(409, "assistant_ask_refused", "Um recado mudaria o que a bancada mede nesta sessão.")),
        Err(NotAsking::Subagent) => return Err(Error::new(409, "assistant_ask_refused", "Quem responde a este subagente é a sessão que o abriu.")),
        Err(NotAsking::Unreadable) => return Err(Error::new(503, "assistant_ask_unreadable", "Não deu para conferir a sessão agora. Tente de novo.")),
    }
    let refused = |code: &str| Error::new(409, "assistant_ask_refused", format!("A sessão não aceitou a mensagem agora ({code})."));
    let uncertain = || {
        answered().insert(ask.session.clone(), (ask.reply.clone(), Some(id.clone())));
        Error::new(503, "assistant_ask_uncertain", "A sessão não confirmou. Confira nela antes de repetir.")
    };
    match ask.session.split_once("::") {
        None => {
            use crate::session_write::input::OwnerSend;
            crate::session_write::input::send_as_owner(st, &ask.session, text, &from.0, from.1).await.map_err(|error| match error {
                OwnerSend::Refused(code) => refused(&code),
                OwnerSend::Uncertain => uncertain(),
            })?;
        }
        Some((server, name)) => {
            let path = format!("/api/sessions/{}/input", crate::groups::exit::segment(name));
            st.peers.call(server, reqwest::Method::POST, &path, Some(&json!({"text": text}))).await.map_err(|error| {
                if error.is_transport() { uncertain() } else { refused(error.code()) }
            })?;
        }
    }
    answered().insert(ask.session.clone(), (ask.reply.clone(), None));
    let answer = text.to_owned();
    let saved = with_store(st, move |store| match store.answered_pending(&id, &ask, &answer, Utc::now()) {
        // Fechada por outra tela, ou já com outra pergunta, enquanto a resposta saía: ela saiu, e a pergunta nova segue aberta.
        Err(error) if error.code == "assistant_pending_closed" => store.pendings(&[id], Utc::now())?.pop().ok_or_else(|| Error::missing("A pendência")),
        saved => saved,
    })
    .await;
    st.assistant.mark_pendings_changed();
    saved.map(|pending| json!(pending)).map_err(|error| {
        tracing::error!(code = "assistant_answer_unsaved", reason = %error.code, "resposta entregue à sessão, pendência não fechada");
        Error::new(503, "assistant_ask_unsaved", "A resposta foi enviada, mas a pendência não fechou. Confira na sessão antes de repetir.")
    })
}

/// O Descartar de um cartão: o da tela e o "2 <código>" do dono no WhatsApp do agente.
async fn dismiss_card(st: &Arc<AppState>, id: String, reason: DismissReason, dismissal: Option<String>) -> Result<Value, Error> {
    let card = with_store(st, move |store| store.dismiss_card(&id, reason, dismissal.as_deref(), Utc::now())).await?;
    st.assistant.mark_changed();
    Ok(json!(card))
}

/// O Aprovar de um cartão: o da tela e o "1 <código>" do dono no WhatsApp do agente.
/// `text`: o texto que o dono mudou, gravado antes no mesmo pedido, para o app que fecha no meio não deixar a mensagem editada e parada.
async fn approve_detached(routes: &Arc<Routes>, id: String, text: Option<String>) -> Result<Value, Error> {
    detached(routes, id.clone(), move |routes| async move {
        if let Some(text) = text {
            edit_card(&routes, id.clone(), text, None).await?;
        }
        approve(&routes, &id).await
    })
    .await
}

/// O Editar do rascunho, com a mesma conferência da proposta: o texto precisa caber na ferramenta.
async fn edit_card(routes: &Routes, id: String, text: String, title: Option<String>) -> Result<Card, Error> {
    let (schema, hangar_tool) = edit_schema(routes, &id).await?;
    let card = with_store(&routes.st, move |store| {
        store.edit_action_card(&id, &text, title.as_deref(), |arguments| {
            if let (Some(schema), Some(fields)) = (&schema, arguments.as_object()) {
                super::mcp::check_schema(schema, fields).map_err(|e| Error::invalid(format!("O texto não serve para a ferramenta: {e}")))?;
            }
            let preview = super::mcp::checked_preview(arguments).map_err(|()| Error::invalid("O texto ficou grande demais para a prévia do cartão."))?;
            // A ação do Hangar segue como frase depois de editada, como na proposta.
            Ok(hangar_tool.as_deref().and_then(|tool| hangar_assistant::proposal_preview(tool, arguments, None)).unwrap_or(preview))
        })
    })
    .await?;
    routes.st.assistant.mark_changed();
    Ok(card)
}

/// O `GET /api/assistant`, também a resposta do `PUT /beta`.
/// O app do celular de antes do teto de uso formata `settings.budget_usd` e quebra sem ele: vai o freio de segurança da rodada.
fn with_legacy_budget(mut settings: Value) -> Value {
    if let Some(fields) = settings.as_object_mut() {
        fields.entry("budget_usd").or_insert(json!(super::round::ROUND_SAFETY_USD));
    }
    settings
}

async fn status(st: &Arc<AppState>) -> Result<Value, Error> {
    let read = with_store(st, |store| {
        let settings = store.settings()?;
        let running = store.last_round()?.is_some_and(|round| round.status == RoundStatus::Running);
        let next_run_at = next_run_at(store, &settings, Utc::now())?;
        Ok((settings, running, next_run_at))
    });
    let (read, mut integrations) = tokio::join!(read, integrations(st));
    let (settings, running, next_run_at) = read?;
    for integration in &mut integrations {
        integration.used = !settings.excluded_integrations.contains(&integration.id);
    }
    let mut status = json!(Status { settings, machine: crate::dream::this_machine(&st.memory_state()), running, next_run_at, integrations });
    status["settings"] = with_legacy_budget(status["settings"].take());
    Ok(status)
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
/// Gmail, Google Agenda e Slack aparecem sempre, nesta ordem; as outras integrações do servidor vêm depois. O atalho
/// de um Google aponta para o preset de um clique quando o catálogo servido o tem (build com o segredo do cliente),
/// senão para o do projeto próprio.
const FEATURED: [(&str, Option<&str>, &str, IntegrationLogo); 3] = [
    ("google-gmail", Some("google-gmail-app"), "Gmail", IntegrationLogo::Gmail),
    ("google-calendar", Some("google-calendar-app"), "Google Agenda", IntegrationLogo::GoogleCalendar),
    ("slack", None, "Slack", IntegrationLogo::Slack),
];

fn featured(status: IntegrationState, served: impl Fn(&str) -> bool) -> Vec<Integration> {
    FEATURED.iter().map(|(manual, app, name, logo)| {
        let id = app.filter(|app| served(app)).unwrap_or(manual);
        Integration { id: id.to_owned(), name: (*name).to_owned(), logo: Some(*logo), status, readable: false, used: true }
    }).collect()
}

/// Páginas de `conversations.list` lidas para a lista dos canais.
const SLACK_CHANNEL_PAGES: usize = 20;
/// Canais por página: a resposta da integração é cortada em 64 KiB, e um JSON cortado não se lê.
const SLACK_CHANNEL_PAGE_SIZE: u64 = 300;

/// Os canais do Slack que o dono pode marcar para o Assistente acompanhar, pela integração do Slack que ele usa: só os
/// canais em que ele está, sem arquivados, por nome. Sem Slack ligado, 404 `assistant_slack_missing`; a leitura que falha, 503 com o motivo.
async fn slack_channels(routes: &Routes) -> Result<Value, Error> {
    let st = &*routes.st;
    let excluded = {
        let st = routes.st.clone();
        with_store(&st, |store| store.settings()).await?.excluded_integrations
    };
    let configs = st.integrations.registry.list().map_err(|error| Error::new(503, "assistant_unavailable", checked::map_registry_error(error)))?;
    let slack: Vec<IntegrationConfig> = configs.into_iter().filter(|config| config.enabled && logo_of(config) == Some(IntegrationLogo::Slack)).collect();
    let Some(config) = slack.iter().find(|config| !excluded.contains(&config.id)).cloned() else {
        return Err(if slack.is_empty() {
            Error::new(404, "assistant_slack_missing", "Nenhum Slack ligado nesta máquina.")
        } else {
            Error::new(409, "assistant_slack_excluded", "O Slack está fora do Assistente: ligue-o em \"Ele usa\".")
        });
    };
    let mut channels: Vec<hangar_api::assistant::SlackChannel> = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..SLACK_CHANNEL_PAGES {
        let args = cursor.as_ref().map_or_else(|| json!({"limit": SLACK_CHANNEL_PAGE_SIZE}), |cursor| json!({"limit": SLACK_CHANNEL_PAGE_SIZE, "cursor": cursor}));
        let result = checked::execute_checked_call(st, &routes.api, &st.current_server_id(), &axum::http::HeaderMap::new(),
            crate::mcp::identity::Origin::Assistant.as_str(), crate::mcp::identity::Origin::Assistant, None, config.clone(), "list_channels", args, None, false, Arc::new(AtomicBool::new(false))).await
            .map_err(|reason| Error::new(503, "assistant_slack_unreadable", reason))?;
        let text = result.content.first().and_then(|c| c.as_text()).map(|t| t.text.clone()).unwrap_or_default();
        if result.is_error == Some(true) {
            return Err(Error::new(503, "assistant_slack_unreadable", text));
        }
        let page = match result.structured_content { Some(page) => page, None => slack_page(&config.id, &text)? };
        let Some(listed) = page["channels"].as_array() else {
            return Err(Error::new(503, "assistant_slack_unreadable", "o Slack respondeu fora do formato: sem a lista de canais"));
        };
        let unreadable = listed_channels(listed, &mut channels);
        if unreadable > 0 {
            tracing::warn!(code = "assistant_slack_channel_unreadable", count = unreadable, "canais do Slack sem id ou nome ficaram fora da lista");
        }
        cursor = page["next_cursor"].as_str().filter(|c| !c.is_empty()).map(str::to_owned);
        if cursor.is_none() {
            break;
        }
    }
    channels.sort_by_key(|channel| channel.name.to_lowercase());
    // Canal renomeado no Slack: o nome gravado acompanha, para o "Não leia" e a busca por nome valerem.
    let names: HashMap<String, String> = channels.iter().map(|channel| (channel.id.clone(), channel.name.clone())).collect();
    let integration = config.id.clone();
    if let Err(error) = with_store(&routes.st, move |store| store.rename_watched_channels(&integration, &names, Utc::now())).await {
        tracing::warn!(code = "assistant_watched_rename_failed", detail = ?error.detail, "nome novo dos canais acompanhados não gravou");
    }
    Ok(json!({"integration": config.id, "channels": channels, "complete": cursor.is_none()}))
}

fn listed_channels(listed: &[Value], channels: &mut Vec<hangar_api::assistant::SlackChannel>) -> usize {
    let mut unreadable = 0usize;
    // Só o falso explícito sai: integração de Slack que não manda `is_member` não pode esvaziar a lista.
    for channel in listed.iter().filter(|channel| channel["is_archived"] != true && channel["is_member"] != false) {
        match hangar_api::assistant::SlackChannel::deserialize(channel) {
            Ok(channel) => channels.push(channel),
            Err(_) => unreadable += 1,
        }
    }
    unreadable
}

/// Uma página de `list_channels` lida do texto que a chamada devolve, que vem com o aviso de conteúdo externo na frente.
/// Página cortada ou fora do formato é falha, não "nenhum canal": o dono veria a lista vazia sem saber por quê.
fn slack_page(integration: &str, text: &str) -> Result<Value, Error> {
    let unreadable = |why: String| Error::new(503, "assistant_slack_unreadable", why);
    if text.ends_with(hangar_integrations::TRUNCATION_NOTICE) {
        return Err(unreadable("a página de canais do Slack passou do tamanho que a integração devolve".into()));
    }
    let body = hangar_integrations::unwrap_external_result(integration, text).unwrap_or(text);
    match serde_json::from_str::<Value>(body) {
        Ok(page) if page["channels"].is_array() => Ok(page),
        _ => Err(unreadable(format!("o Slack respondeu fora do formato: {}", body.chars().take(200).collect::<String>()))),
    }
}

async fn integrations(st: &AppState) -> Vec<Integration> {
    let (configs, unread) = match st.integrations.registry.load_with_unread() {
        Ok(lists) => lists,
        Err(error) => {
            tracing::warn!(code = "assistant_integrations_unreadable", "registro de integrações ilegível: {}", checked::map_registry_error(error));
            return featured(IntegrationState::Error, hangar_integrations::serves_preset);
        }
    };
    // O cofre de segredos não lê em lote: uma leitura por integração, todas juntas.
    let rows = configs.into_iter().map(|config| async move {
        let logo = logo_of(&config);
        // O ✓ é o mesmo teste do liga-sozinho: a integração que a rodada lê.
        let (status, reads) = checked::assistant_reads(st, &config, false).await;
        let status = match status {
            Ok(IntegrationStatus::Ready) => IntegrationState::Connected,
            Ok(IntegrationStatus::AuthRequired | IntegrationStatus::AuthExpired) => IntegrationState::AuthRequired,
            Ok(IntegrationStatus::Disabled) => IntegrationState::Disabled,
            Ok(IntegrationStatus::Error) | Err(_) => IntegrationState::Error,
        };
        Integration { id: config.id, name: config.name, logo, status, readable: reads == Ok(true), used: true }
    });
    let mut rest = futures_util::future::join_all(rows).await;
    let mut out = Vec::with_capacity(rest.len() + FEATURED.len());
    for placeholder in featured(IntegrationState::NotConnected, hangar_integrations::serves_preset) {
        let (found, others): (Vec<_>, Vec<_>) = rest.into_iter().partition(|row| row.logo == placeholder.logo);
        rest = others;
        if found.is_empty() {
            out.push(placeholder);
        } else {
            out.extend(found);
        }
    }
    out.extend(rest);
    out.extend(unread.into_iter().map(|entry| Integration {
        id: entry.id, name: entry.name, logo: None, status: IntegrationState::Error, readable: false, used: true,
    }));
    out
}

fn refresh_hangar_preview(card: &mut Card, tasks: Option<&[hangar_scheduled_tasks::Task]>) {
    if card.state != CardState::Open {
        return;
    }
    if let CardBody::Action { integration, tool, preview, arguments, .. } = &mut card.body
        && integration == super::mcp::HANGAR
    {
        let current = super::mcp::current_task_name(tasks, tool, arguments);
        match hangar_assistant::proposal_preview(tool, arguments, current.as_deref()) {
            Some(text) => *preview = text,
            // Fica a prévia crua (os clientes a mostram como código); o registro diz qual ferramenta ficou sem frase.
            None => tracing::info!(code = "assistant_hangar_preview_raw", tool = %tool, card = %card.id, "cartão do Hangar sem frase na prévia"),
        }
    }
}

fn open_cards_list(store: &Store, tasks: Option<&[hangar_scheduled_tasks::Task]>) -> Result<(Value, usize), Error> {
    let now = Utc::now();
    let expired = store.expire_due_cards(now)?;
    let mut items = store.open_card_items(now)?;
    for item in &mut items {
        refresh_hangar_preview(&mut item.card, tasks);
    }
    let open_cards = items.len();
    let unseen_cards = store.unseen_count()?;
    Ok((json!({"cards": items, "open_cards": open_cards, "unseen_cards": unseen_cards}), expired))
}

fn messages(store: &Store, query: &str, tasks: Option<&[hangar_scheduled_tasks::Task]>) -> Result<(Value, usize), Error> {
    let (mut before, mut after, mut limit) = (None, None, PAGE);
    for (key, value) in form_urlencoded::parse(query.as_bytes()) {
        match key.as_ref() {
            "before" if !value.is_empty() => before = Some(value.into_owned()),
            "after" if !value.is_empty() => after = Some(value.into_owned()),
            "limit" => limit = value.parse().map_err(|_| Error::invalid("limit precisa ser um número"))?,
            _ => {}
        }
    }
    if before.is_some() && after.is_some() {
        return Err(Error::invalid("use before ou after, não os dois"));
    }
    let expired = store.expire_due_cards(Utc::now())?;
    let mut messages = match (before, after) {
        (None, Some(after)) => store.messages_after(&after, limit)?,
        (before, None) => store.messages(before.as_deref(), limit)?,
        (Some(_), Some(_)) => unreachable!(),
    };
    // O cartão de ação do Hangar gravado antes da prévia em frase traz os argumentos crus: a frase vem na leitura. Só o
    // aberto: o já resolvido guarda a prévia que o dono viu, e a tarefa dele pode nem existir mais.
    for card in messages.iter_mut().filter_map(|message| message.card.as_mut()) {
        refresh_hangar_preview(card, tasks);
    }
    let cited: Vec<String> = messages.iter().flat_map(|message| message.pendings.iter().cloned()).collect();
    let pendings = store.pendings(&cited, Utc::now())?;
    Ok((json!({"messages": messages, "pendings": pendings}), expired))
}

/// `GET /pendings?ids=a,b`: as destes ids, no estado de agora (o id que não existe fica de fora). `?state=open`: todas as
/// abertas, com os cartões que não contam como soltos (`Store::held_cards`).
fn pendings(store: &Store, query: &str) -> Result<Value, Error> {
    if let Some((_, state)) = form_urlencoded::parse(query.as_bytes()).find(|(key, _)| key == "state") {
        if state != "open" {
            return Err(Error::invalid(format!("filtro state='{state}' inválido; use state=open")));
        }
        return Ok(json!({"pendings": store.open_pendings(Utc::now())?, "held_cards": store.held_cards()?}));
    }
    let ids: Vec<String> = form_urlencoded::parse(query.as_bytes())
        .find(|(key, _)| key == "ids")
        .map(|(_, ids)| ids.split(',').map(str::trim).filter(|id| !id.is_empty()).map(str::to_owned).collect())
        .unwrap_or_default();
    if ids.is_empty() || ids.len() > PENDING_IDS_MAX {
        return Err(Error::invalid(format!("Informe ids com 1 a {PENDING_IDS_MAX} pendências.")));
    }
    Ok(json!({"pendings": store.pendings(&ids, Utc::now())?}))
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum SnoozeFor {
    Tomorrow,
    Week,
}

/// Amanhã às 09:00 no fuso da máquina, ou daqui a 7 dias. A hora que não existe no fuso (mudança de horário) vira 24 h.
fn snooze_until(until: SnoozeFor, now: DateTime<Utc>, zone: &chrono_tz::Tz) -> DateTime<Utc> {
    match until {
        SnoozeFor::Week => now + chrono::Duration::days(7),
        SnoozeFor::Tomorrow => {
            let morning = now.with_timezone(zone).date_naive().succ_opt().and_then(|day| day.and_hms_opt(9, 0, 0));
            morning
                .and_then(|at| at.and_local_timezone(*zone).earliest())
                .map_or_else(|| now + chrono::Duration::days(1), |at| at.with_timezone(&Utc))
        }
    }
}

/// As conferências que não enviam nada vêm antes de aprovar: a falha nelas dá 409 `assistant_card_stale` (a
/// integração não aceita mais a ação como foi proposta) ou 503 `assistant_unavailable` (registro ilegível,
/// autenticação local ou descoberta das ferramentas), e o cartão continua aberto para outro clique. Depois o cartão
/// vira `approved` (o segundo clique leva 409 e nada sai duas vezes) e só termina em `sent`, `failed` ou
/// `uncertain`; a configuração que muda entre a conferência e o envio dá `failed` e 409 `assistant_card_stale`.
async fn approve(routes: &Routes, id: &str) -> Result<Value, Error> {
    let id = id.to_owned();
    let (card, expired) = {
        let id = id.clone();
        with_store(&routes.st, move |store| {
            let expired = store.expire_due_cards(Utc::now())?;
            Ok((store.card(&id)?, expired))
        })
        .await?
    };
    if expired > 0 {
        routes.st.assistant.mark_changed();
    }
    // A conferência pode ir à rede: cartão já usado, vencido ou substituído responde antes dela.
    if card.is_expired() {
        return Err(Error::new(409, "assistant_card_expired", "Este cartão venceu sem aprovação."));
    }
    if card.is_superseded() {
        return Err(Error::new(
            409,
            "assistant_card_superseded",
            "Este cartão já foi substituído por outro mais recente ou concluído por outro caminho.",
        ));
    }
    if card.state != CardState::Open {
        return Err(Error::new(409, "assistant_card_not_open", "Este cartão já foi usado ou escondido."));
    }
    let CardBody::Action { integration, tool, arguments, config_fingerprint: proposed, .. } = card.body else {
        return Err(Error::invalid("só cartão de ação se aprova"));
    };
    if integration == super::mcp::HANGAR {
        if !super::mcp::hangar_action(&tool) {
            return Err(Error::invalid(format!("'{tool}' não é uma ação do Hangar que o cartão roda")));
        }
        return approve_hangar(routes, id, tool, arguments).await;
    }
    let (config, tool, fingerprint) = admission(&routes.st, &routes.api, &integration, &tool, &proposed).await?;
    let card = match with_store(&routes.st, move |store| store.set_card_state_at(&id, CardState::Approved, None, Utc::now())).await {
        Ok(card) => card,
        Err(err) => {
            if err.code == "assistant_card_expired" {
                routes.st.assistant.mark_changed();
            }
            return Err(err);
        }
    };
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
        Err(error) => {
            tracing::warn!(code = "assistant_send_failed", card = %approved.id, %error, "o envio do cartão caiu no meio");
            let reason = "O envio caiu no meio. Confira na integração antes de repetir.".to_owned();
            let card = finish_card(&routes.st, &approved, CardState::Uncertain, Some(reason)).await.unwrap_or_else(|card| card);
            Ok(json!(card))
        }
    }
}

/// O Aprovar e o Mandar gravam `approved` e depois rodam o envio: numa tarefa própria, o cliente que desiste entre as duas
/// coisas não deixa o cartão preso em `approved` até a próxima subida. A pane da tarefa também não: o envio dela roda
/// noutra tarefa, que grava o próprio fim, então o cartão ainda `approved` não mandou nada e volta (tarefa a `open`, ação
/// a `failed`) com o motivo.
async fn detached<F>(routes: &Arc<Routes>, id: String, run: impl FnOnce(Arc<Routes>) -> F) -> Result<Value, Error>
where
    F: std::future::Future<Output = Result<Value, Error>> + Send + 'static,
{
    let error = match tokio::spawn(run(routes.clone())).await {
        Ok(answer) => return answer,
        Err(error) => error,
    };
    let panicked = error.is_panic();
    let reason = join_failure(error);
    tracing::error!(code = "assistant_send_failed", card = %id, %reason, "o Aprovar ou o Mandar do cartão caiu no meio");
    // Cancelada (o servidor parando), a tarefa do envio pode seguir: quem marca é a próxima subida (`Store::recover`).
    if panicked {
        release_approved(&routes.st, id, &reason).await;
    }
    Err(Error::unavailable())
}

/// O motivo da tarefa que não terminou: a mensagem da pane (`&str` ou `String`), ou o erro do cancelamento.
fn join_failure(error: tokio::task::JoinError) -> String {
    if !error.is_panic() {
        return error.to_string();
    }
    let panic = error.into_panic();
    panic.downcast_ref::<&str>().map(|text| (*text).to_owned()).or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "pane sem mensagem".to_owned())
}

/// Devolve o cartão que a pane deixou `approved`; o que já terminou (ou nem chegou a `approved`) fica como está.
async fn release_approved(st: &Arc<AppState>, id: String, reason: &str) {
    let card = match with_store(st, move |store| store.card(&id)).await {
        Ok(card) => card,
        Err(error) => {
            tracing::error!(code = error.code, detail = ?error.detail, "cartão da pane não relido; fica para a próxima subida");
            return;
        }
    };
    if card.state != CardState::Approved {
        return;
    }
    let next = if matches!(card.body, CardBody::Task { .. }) { CardState::Open } else { CardState::Failed };
    let _ = finish_card(st, &card, next, Some(format!("O envio caiu antes de sair: {reason}"))).await;
}

/// O Mandar do cartão de tarefa: o pedido (`CardBody::task_prompt`) vai à sessão pela tool `send` do MCP, como o
/// Assistente; o fluxo é o do Aprovar da ação do Hangar. Quem confere se a sessão está viva é a própria tool.
async fn send_card(routes: &Routes, id: &str, session: &str) -> Result<Value, Error> {
    let st = &routes.st;
    let target = super::suggest::session_target(st, session).await.map_err(Error::invalid)?;
    // Antes de o cartão virar `approved`: a consulta interrompida não o deixa incerto sem nada ter saído.
    let refused = super::suggest::refuse_bench(st, &target).await;
    let id = id.to_owned();
    let card = with_store(st, move |store| store.begin_send(&id, Some(&target))).await?;
    st.assistant.mark_changed();
    // Nada saiu: o cartão volta a aberto com o motivo, que num erro da rota viraria "dados inválidos".
    if let Err(refusal) = refused {
        let reason = refusal.split_once(": ").map_or(refusal.as_str(), |(_, reason)| reason).to_owned();
        return Ok(json!(finish_card(st, &card, CardState::Open, Some(reason)).await.unwrap_or_else(|card| card)));
    }
    let mut raw = serde_json::Map::new();
    raw.insert("alvo".into(), json!(card.session));
    raw.insert("texto".into(), json!(card.body.task_prompt()));
    let dropped = "O envio caiu no meio. Confira na sessão antes de repetir.";
    Ok(json!(run_approved(routes, card, "send".to_owned(), raw, "a sessão recusou", dropped).await))
}

/// Roda a tool do Hangar do cartão como o Assistente. A recusa dela termina o cartão em `failed` com o motivo.
async fn approve_hangar(routes: &Routes, id: String, tool: String, arguments: Value) -> Result<Value, Error> {
    let card = match with_store(&routes.st, move |store| store.set_card_state_at(&id, CardState::Approved, None, Utc::now())).await {
        Ok(card) => card,
        Err(err) => {
            if err.code == "assistant_card_expired" {
                routes.st.assistant.mark_changed();
            }
            return Err(err);
        }
    };
    routes.st.assistant.mark_changed();
    let Value::Object(raw) = arguments else {
        let card = finish_card(&routes.st, &card, CardState::Failed, Some("argumentos inválidos".into())).await;
        return Ok(json!(card.unwrap_or_else(|card| card)));
    };
    if super::help::is_help(&tool) {
        return Ok(json!(run_help(routes, card, tool, raw).await));
    }
    if tool == "assistant_memory_save" {
        return Ok(json!(run_memory_save(routes, card, raw).await));
    }
    if tool == hangar_assistant::zap::ZAP_REPLY {
        return Ok(json!(run_zap_reply(routes, card, raw).await));
    }
    if tool == hangar_assistant::personal::WHATSAPP_REPLY {
        return Ok(json!(run_whatsapp_reply(routes, card, raw).await));
    }
    if tool == hangar_assistant::zap::NEWCOMER {
        return Ok(json!(run_zap_allow(routes, card, raw).await));
    }
    let dropped = "A ação caiu no meio. Confira no Hangar antes de repetir.";
    Ok(json!(run_approved(routes, card, tool, raw, "a tool recusou", dropped).await))
}

/// O cartão do Help aprovado roda o `ppc help-pm` desta máquina e grava o registro do que fez ("PM criada: PM-…", com o
/// endereço para abrir), que os clientes mostram no lugar do cartão enviado. O prazo que estoura deixa o cartão incerto, porque
/// o Help pode ter criado.
async fn run_help(routes: &Routes, approved: Card, tool: String, raw: serde_json::Map<String, Value>) -> Card {
    let (st, card) = (routes.st.clone(), approved.clone());
    let ran = tokio::spawn(async move {
        let call = hangar_api::assistant::RoundCall { tool: tool.clone(), arguments: Value::Object(raw.clone()), failed: false, unread: false, file: None };
        let result = super::help::call(&st.accounts.env.home, &tool, raw).await;
        let text = result.content.first().and_then(|c| c.as_text()).map(|t| t.text.clone()).unwrap_or_default();
        let failed = (result.is_error == Some(true)).then_some(text);
        // O prazo que estoura não é falha: o Help pode ter criado. O registro diz "não confirmado", como o envio sem resposta.
        let unsure = failed.as_deref().and_then(super::help::timed_out);
        if unsure.is_some() {
            tracing::warn!(code = "assistant_send_uncertain", card = %card.id, "o pedido ao Help ficou sem resposta");
        }
        let done_failed = failed.as_deref().filter(|_| unsure.is_none());
        if let Some(mut done) = hangar_assistant::done_action(&call, result.structured_content.as_ref(), done_failed) {
            done.uncertain.clone_from(&unsure);
            let saved = with_store(&st, move |store| store.add_done(None, done, Utc::now())).await;
            if let Err(error) = saved {
                tracing::warn!(code = "assistant_action_note_unsaved", card = %card.id, %error, "a PM do Help ficou sem linha na conversa");
            }
            st.assistant.mark_changed();
        }
        let state = match (&failed, &unsure) {
            (None, _) => CardState::Sent,
            (Some(_), Some(_)) => CardState::Uncertain,
            (Some(_), None) => CardState::Failed,
        };
        finish_card(&st, &card, state, unsure.or(failed)).await
    })
    .await;
    match ran {
        Ok(Ok(card) | Err(card)) => card,
        Err(error) => {
            tracing::warn!(code = "assistant_send_failed", card = %approved.id, %error, "o cartão do Help caiu no meio");
            let reason = "O pedido ao Help caiu no meio. Confira no Help antes de repetir.".to_owned();
            finish_card(&routes.st, &approved, CardState::Uncertain, Some(reason)).await.unwrap_or_else(|card| card)
        }
    }
}

/// A pessoa nova que o dono aprovou entra na lista do número de agente (`/conta` do zap): só o `jid` do cartão, que é
/// quem escreveu.
async fn run_zap_allow(routes: &Routes, approved: Card, raw: serde_json::Map<String, Value>) -> Card {
    let jid = raw.get("jid").and_then(Value::as_str).unwrap_or_default().to_owned();
    let dropped = "A gravação da lista caiu no meio. Confira em Configurações › WhatsApp antes de repetir.";
    run_zap_card(routes, approved, "a lista do WhatsApp do agente caiu no meio", dropped, move |bridge, _| async move {
        bridge.allow_contact(&jid).await
    })
    .await
}

/// A resposta do WhatsApp do agente que o dono aprovou sai pelo número de agente. O que pode ter saído fica incerto, e o
/// cartão não oferece mandar de novo.
async fn run_zap_reply(routes: &Routes, approved: Card, raw: serde_json::Map<String, Value>) -> Card {
    let dropped = "O envio caiu no meio. Confira no WhatsApp antes de repetir.";
    run_zap_card(routes, approved, "a resposta do WhatsApp do agente caiu no meio", dropped, move |bridge, card| async move {
        bridge.send_approved(&card, &Value::Object(raw)).await
    })
    .await
}

/// Roda `op` com a ponte do zap e fecha o cartão pelo desfecho: o que pode ter saído fica incerto.
async fn run_zap_card<F, Fut>(routes: &Routes, approved: Card, dropped_log: &'static str, dropped: &str, op: F) -> Card
where
    F: FnOnce(Arc<super::zap::ZapBridge>, String) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<(), super::zap::ReplyFailure>> + Send + 'static,
{
    let (st, card) = (routes.st.clone(), approved.id.clone());
    run_sending_card(routes, approved, dropped_log, dropped, async move {
        let done = match st.assistant.zap() {
            Some(bridge) => op(bridge, card).await,
            None => Err(super::zap::ReplyFailure::NotSent(super::zap::ZAP_OFF.to_owned())),
        };
        match done {
            Ok(()) => (CardState::Sent, None),
            Err(failure) => (if failure.uncertain() { CardState::Uncertain } else { CardState::Failed }, Some(failure.reason().to_owned())),
        }
    })
    .await
}

/// A resposta pelo WhatsApp pessoal que o dono aprovou no cartão: sai pelo rascunho do `hangar-whatsapp`, com os tetos dele.
async fn run_whatsapp_reply(routes: &Routes, approved: Card, raw: serde_json::Map<String, Value>) -> Card {
    let st = routes.st.clone();
    let dropped = "O envio caiu no meio. Confira no WhatsApp antes de repetir.";
    run_sending_card(routes, approved, "a resposta pelo WhatsApp pessoal caiu no meio", dropped, async move {
        let field = |key: &str| raw.get(key).and_then(Value::as_str).unwrap_or_default();
        let Some(whatsapp) = st.whatsapp.get().filter(|whatsapp| whatsapp.is_installed()) else {
            return (CardState::Failed, Some("o WhatsApp não está mais instalado nesta máquina".to_owned()));
        };
        let origin = format!("{}::assistente", st.current_server_id());
        match whatsapp.send_approved(field("chat"), field("text"), &origin).await {
            ApprovedEnd::Sent => (CardState::Sent, None),
            ApprovedEnd::NotSent(reason) => (CardState::Failed, Some(reason)),
            // Nada saiu: o cartão volta a aberto com o motivo.
            ApprovedEnd::Retry(reason) => (CardState::Open, Some(reason)),
            ApprovedEnd::Uncertain(reason) => (CardState::Uncertain, Some(reason)),
        }
    })
    .await
}

/// Roda o envio do cartão em tarefa própria, que o cliente que desiste não corta, e grava o fim dele.
async fn run_sending_card<Fut>(routes: &Routes, approved: Card, dropped_log: &'static str, dropped: &str, send: Fut) -> Card
where
    Fut: std::future::Future<Output = (CardState, Option<String>)> + Send + 'static,
{
    let (st, card) = (routes.st.clone(), approved.clone());
    let ran = tokio::spawn(async move {
        let (state, reason) = send.await;
        finish_card(&st, &card, state, reason).await
    })
    .await;
    match ran {
        Ok(Ok(card) | Err(card)) => card,
        Err(error) => {
            tracing::warn!(code = "assistant_send_failed", card = %approved.id, %error, "{dropped_log}");
            finish_card(&routes.st, &approved, CardState::Uncertain, Some(dropped.to_owned())).await.unwrap_or_else(|card| card)
        }
    }
}

/// Grava na Memória do Hangar a nota aprovada em cartão (`assistant_memory_save`) e registra a linha na conversa.
async fn run_memory_save(routes: &Routes, approved: Card, raw: serde_json::Map<String, Value>) -> Card {
    let (st, card) = (routes.st.clone(), approved.clone());
    let ran = tokio::spawn(async move {
        let title = raw.get("title").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
        let body = raw.get("body").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
        let layer_str = raw.get("layer").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
        let layer = match layer_str {
            None | Some("pessoal") => Ok(hangar_memory::layer::Layer::Personal),
            Some("conhecimento") => Ok(hangar_memory::layer::Layer::Knowledge),
            Some(other) => Err(format!("camada '{other}' inválida")),
        };
        let (Some(title), Some(body), Ok(which)) = (title, body, layer) else {
            return finish_card(&st, &card, CardState::Failed, Some("argumentos inválidos para salvar na Memória".into())).await;
        };
        let layer_name = if which == hangar_memory::layer::Layer::Knowledge { "conhecimento" } else { "pessoal" };
        let call = hangar_api::assistant::RoundCall {
            tool: "assistant_memory_save".to_owned(),
            arguments: json!({"title": title, "layer": layer_name}),
            failed: false,
            unread: false,
            file: None,
        };
        match super::memory::save_in_layer(st.hangar_dir.clone(), which, title, body).await {
            Ok(saved) => {
                if saved.get("unchanged").and_then(Value::as_bool) != Some(true)
                    && let Some(done) = hangar_assistant::done_action(&call, Some(&saved), None)
                {
                    if let Err(error) = with_store(&st, move |store| store.add_done(None, done, Utc::now())).await {
                        tracing::warn!(code = "assistant_action_note_unsaved", card = %card.id, %error, "a nota salva na Memória ficou sem linha na conversa");
                    }
                    st.assistant.mark_changed();
                }
                finish_card(&st, &card, CardState::Sent, None).await
            }
            Err(error) => {
                if let Some(done) = hangar_assistant::done_action(&call, None, Some(&error)) {
                    let _ = with_store(&st, move |store| store.add_done(None, done, Utc::now())).await;
                    st.assistant.mark_changed();
                }
                finish_card(&st, &card, CardState::Failed, Some(error)).await
            }
        }
    })
    .await;
    match ran {
        Ok(Ok(card) | Err(card)) => card,
        Err(error) => {
            tracing::warn!(code = "assistant_send_failed", card = %approved.id, %error, "o cartão de Memória caiu no meio");
            let reason = "A gravação na Memória caiu no meio. Confira na Memória antes de repetir.".to_owned();
            finish_card(&routes.st, &approved, CardState::Uncertain, Some(reason)).await.unwrap_or_else(|card| card)
        }
    }
}

/// A sessão que o Iniciar abriu passa a ser acompanhada. À parte: a outra máquina pode demorar, e o cartão já está gravado.
fn follow_started(st: &Arc<AppState>, card: &Card) {
    let Some(session) = card.session.clone() else { return };
    let machine = card.opened.as_ref().and_then(|opened| opened.machine.clone()).filter(|machine| !machine.is_empty());
    let target = match machine {
        Some(machine) if !session.contains("::") => format!("{machine}::{session}"),
        _ => session,
    };
    let (st, card_id) = (st.clone(), card.id.clone());
    tokio::spawn(async move {
        super::followup::Order::Opens.done(&shared(&st), Some(&target), None, Some(card_id)).await;
    });
}

/// Roda `tool` como o Assistente para o cartão já `approved` e grava o fim (`ended`), com a recusa (`refused` quando a
/// tool não diz o motivo) ou `dropped` quando a tarefa cai no meio ou a outra máquina não confirma. Tarefa própria, como
/// no envio da integração: o clique que desiste no meio não deixa o cartão em `approved`.
async fn run_approved(routes: &Routes, approved: Card, tool: String, raw: serde_json::Map<String, Value>, refused: &'static str,
    dropped: &str) -> Card {
    let (st, tools, card, cut) = (routes.st.clone(), routes.tools.clone(), approved.clone(), dropped.to_owned());
    let ran = tokio::spawn(async move {
        let order = super::followup::Order::before(&shared(&st), &tool, &raw, true).await;
        let (result, _, failure, _) = crate::mcp::tools::observed(tools.call_as_assistant(&tool, raw)).await;
        let opened = result.structured_content.as_ref().and_then(|answer| answer["target"].as_str()).map(str::to_owned);
        let reason = (result.is_error == Some(true)).then(|| result.content.first().and_then(|c| c.as_text())
            .map_or_else(|| refused.to_owned(), |t| t.text.clone()));
        let state = ended(&card.body, reason.is_some(), failure);
        let reason = if state == CardState::Uncertain { reason.map(|reason| format!("{cut} ({reason})")) } else { reason };
        let finished = finish_card(&st, &card, state, reason).await;
        if state == CardState::Sent {
            order.done(&shared(&st), opened.as_deref(), None, Some(card.id.clone())).await;
        }
        finished
    })
    .await;
    match ran {
        Ok(Ok(card) | Err(card)) => card,
        Err(error) => {
            tracing::warn!(code = "assistant_send_failed", card = %approved.id, %error, "a tool do Hangar do cartão caiu no meio");
            finish_card(&routes.st, &approved, CardState::Uncertain, Some(dropped.to_owned())).await.unwrap_or_else(|card| card)
        }
    }
}

/// O fim do cartão pela resposta da tool. A rede que cai com a outra máquina (`peer_transport`) pode ter entregado:
/// incerto, nunca de volta a aberto, que convidaria a mandar de novo. A tarefa volta a `open` só com a recusa que prova que
/// nada ficou na sessão: a escrita que falha depois de pôr o pedido na fila também é recusa, e repetir duplicaria.
fn ended(body: &CardBody, refused: bool, failure: Option<&str>) -> CardState {
    match (refused, failure) {
        (false, _) => CardState::Sent,
        (true, Some("peer_transport")) => CardState::Uncertain,
        (true, failure) if matches!(body, CardBody::Task { .. }) => {
            if nothing_queued(failure) { CardState::Open } else { CardState::Uncertain }
        }
        (true, _) => CardState::Failed,
    }
}

/// As recusas do envio que vêm antes de qualquer linha entrar na fila da sessão. Recusa sem código fica incerta: nada
/// prova que a fila não recebeu a linha, e reabrir convidaria a mandar de novo.
fn nothing_queued(failure: Option<&str>) -> bool {
    matches!(failure, Some("self_target" | "server_id_missing" | "erro_sessao_inexistente" | "erro_sessao_recado_nao_enfileirado"
        | "erro_aguarde_clear" | "peer_unknown" | "peer_old_version" | "peer_identity_mismatch"))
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

/// O `input_schema` da ferramenta do cartão de ação aberto, pela mesma admissão do Aprovar (`assistant_card_stale` ou
/// `assistant_unavailable` quando não dá), e o nome da ferramenta do cartão do Hangar, que refaz a prévia como frase.
/// Cartão de tarefa ou já usado: os dois `None`, e o banco decide.
async fn edit_schema(routes: &Routes, id: &str) -> Result<(Option<Value>, Option<String>), Error> {
    let card = {
        let id = id.to_owned();
        with_store(&routes.st, move |store| store.card(&id)).await?
    };
    match card.body {
        CardBody::Action { integration, tool, config_fingerprint, .. } if card.state == CardState::Open && integration != super::mcp::HANGAR => {
            let (_, tool, _) = admission(&routes.st, &routes.api, &integration, &tool, &config_fingerprint).await?;
            Ok((Some(tool.input_schema), None))
        }
        CardBody::Action { integration, tool, .. } if integration == super::mcp::HANGAR => Ok((None, Some(tool))),
        _ => Ok((None, None)),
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

/// Normaliza o `target` de cada menção de sessão contra a frota desta máquina (`nome` local ou `<peer_id>::<nome>`).
/// Não exige que a sessão ainda esteja viva no instante do POST: se acabou de fechar, o Assistente vê o alvo exato e avisa.
async fn normalize_mentions(st: &Arc<AppState>, mentions: Vec<SessionMention>) -> Result<Vec<SessionMention>, Error> {
    if mentions.len() > MAX_MENTIONS {
        return Err(Error::invalid(format!("A mensagem leva até {MAX_MENTIONS} menções de sessão.")));
    }
    let mut out = Vec::with_capacity(mentions.len());
    for mut mention in mentions {
        let target = super::suggest::session_target(st, &mention.target).await.map_err(Error::invalid)?;
        let (machine, name) = match target.split_once("::") {
            Some((peer, name)) => (Some(peer.to_owned()), name.to_owned()),
            None => (mention.machine.take(), target.clone()),
        };
        mention.target = target;
        mention.machine = machine;
        mention.name = name;
        out.push(mention);
    }
    Ok(out)
}

/// `POST /api/assistant/uploads` (o arquivo cru no corpo, o nome em `X-Filename` ou `?name=`) e
/// `GET|HEAD /api/assistant/uploads/{nome}` (`?w=` miniatura, `?download=1`). O cofre, o nome publicado e a
/// poda são os do anexo de sessão, e o teto é o comum, também para vídeo; o anexo do Assistente não tem sessão, por isso a rota é outra.
async fn uploads(st: &Arc<AppState>, rest: &str, req: Request) -> Response {
    let query: std::collections::HashMap<String, String> =
        form_urlencoded::parse(req.uri().query().unwrap_or_default().as_bytes()).into_owned().collect();
    let file = rest.strip_prefix('/').filter(|name| !name.is_empty() && !name.contains('/'));
    match (req.method().as_str(), rest, file) {
        ("POST", "" | "/", _) => upload(st, query, req).await,
        ("GET" | "HEAD", _, Some(file)) => match percent_encoding::percent_decode_str(file).decode_utf8() {
            Ok(file) => serve_upload(st, &file, &query, req).await,
            Err(_) => failure(&Error::invalid("nome de anexo inválido")),
        },
        _ => failure(&Error::new(404, "not_found", "rota do Assistente desconhecida")),
    }
}

async fn upload(st: &Arc<AppState>, query: std::collections::HashMap<String, String>, req: Request) -> Response {
    use crate::uploads::http::{applied_cap, publish, retention, storage_error, upload_body, upload_name};
    let filename = upload_name(&req, &query);
    let store = match super::uploads(st) {
        Ok(store) => store,
        Err(error) => return storage_error(error, false),
    };
    let retention = retention(st).await;
    let cap = applied_cap(&req);
    let (length, stream) = upload_body(req);
    match publish(st, &store, super::UPLOADS_PROJECT, super::UPLOADS_FOLDER, retention, &filename, cap, length, stream).await {
        Ok(path) => {
            let file = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
            hangar_core::http::json_response(StatusCode::OK, json!({"file": file}))
        }
        Err(response) => response,
    }
}

async fn serve_upload(st: &Arc<AppState>, file: &str, query: &std::collections::HashMap<String, String>, req: Request) -> Response {
    let media = mime_guess::from_path(file).first_or_octet_stream().to_string();
    let (st, name) = (st.clone(), file.to_owned());
    crate::uploads::http::serve(req, query, &media, move || super::uploads(&st)?.open(super::UPLOADS_PROJECT, super::UPLOADS_FOLDER, &name))
        .await
}

/// Cada anexo precisa estar no cofre do Assistente: o nome publicado, nunca um caminho.
async fn check_attachments(st: &Arc<AppState>, names: &[String]) -> Result<(), Error> {
    if names.is_empty() {
        return Ok(());
    }
    // Antes de abrir arquivo do cofre: lista enorme ou Assistente desligado não custam uma leitura por nome.
    if names.len() > MAX_ATTACHMENTS {
        return Err(Error::invalid(format!("A mensagem leva até {MAX_ATTACHMENTS} anexos.")));
    }
    with_store(st, |store| active(store)).await?;
    let (st, names) = (st.clone(), names.to_vec());
    super::blocking(move || {
        let store = super::uploads(&st).map_err(|_| Error::unavailable())?;
        for name in &names {
            store.open(super::UPLOADS_PROJECT, super::UPLOADS_FOLDER, name).map_err(|error| match error.kind() {
                std::io::ErrorKind::NotFound | std::io::ErrorKind::InvalidInput | std::io::ErrorKind::PermissionDenied => {
                    Error::new(400, "assistant_attachment_unknown", format!("O anexo '{name}' não foi enviado ao Assistente."))
                }
                _ => Error::unavailable(),
            })?;
        }
        Ok(())
    })
    .await
}

/// Corpo JSON que pode faltar: vazio vale o padrão.
async fn optional_body<T: DeserializeOwned + Default>(req: Request) -> Result<T, Error> {
    let raw = axum::body::to_bytes(req.into_body(), BODY_MAX).await.map_err(|_| Error::invalid("corpo grande demais ou ilegível"))?;
    if raw.iter().all(u8::is_ascii_whitespace) {
        return Ok(T::default());
    }
    serde_json::from_slice(&raw).map_err(|_| Error::invalid("corpo inválido"))
}

pub(super) async fn body<T: DeserializeOwned>(req: Request) -> Result<T, Error> {
    let raw = axum::body::to_bytes(req.into_body(), BODY_MAX).await.map_err(|_| Error::invalid("corpo grande demais ou ilegível"))?;
    serde_json::from_slice(&raw).map_err(|error| Error::invalid(format!("corpo inválido: {error}")))
}

pub(super) fn failure(error: &Error) -> Response {
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    hangar_core::http::detail(status, error.code, &error.message, json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(apps: &[Integration]) -> Vec<&str> {
        apps.iter().map(|app| app.id.as_str()).collect()
    }

    #[test]
    fn a_slack_page_is_read_through_the_external_content_envelope() {
        let raw = json!({"channels": [{"id": "C1", "name": "geral", "is_private": false}], "next_cursor": ""}).to_string();
        let wrapped = hangar_integrations::wrap_external_result("slack-1", &raw);
        assert!(serde_json::from_str::<Value>(&wrapped).is_err(), "o envelope real não é JSON: sem tirar o aviso, a rota falhava sempre");
        let page = slack_page("slack-1", &wrapped).expect("a página embrulhada se lê");
        assert_eq!(page["channels"][0]["name"], "geral");
        let cut = hangar_integrations::wrap_external_result("slack-1", &"x".repeat(hangar_integrations::MAX_RESPONSE_BYTES + 1));
        assert_eq!(slack_page("slack-1", &cut).map_err(|e| e.code), Err("assistant_slack_unreadable"), "página cortada é falha");
        assert!(slack_page("slack-1", &hangar_integrations::wrap_external_result("slack-1", "{}")).is_err(), "sem channels é falha");
    }

    #[test]
    fn the_channel_list_keeps_only_the_channels_the_owner_is_in() {
        let listed = [
            json!({"id": "C1", "name": "geral", "is_private": false, "is_member": true, "num_members": 40}),
            json!({"id": "C2", "name": "alheio", "is_private": false, "is_member": false}),
            json!({"id": "C3", "name": "antigo", "is_private": false, "is_member": true, "is_archived": true}),
            json!({"id": "G4", "name": "lideres", "is_private": true}),
            json!({"id": "C5", "is_member": true}),
        ];
        let mut channels = Vec::new();
        let unreadable = listed_channels(&listed, &mut channels);
        let ids: Vec<&str> = channels.iter().map(|channel| channel.id.as_str()).collect();
        assert_eq!(ids, ["C1", "G4"], "fora: canal em que ele não está e arquivado; privado sem o campo fica");
        assert_eq!(unreadable, 1);
    }

    #[test]
    fn google_shortcuts_point_to_the_one_click_preset_only_when_it_is_served() {
        assert_eq!(ids(&featured(IntegrationState::NotConnected, |_| false)), ["google-gmail", "google-calendar", "slack"]);
        assert_eq!(
            ids(&featured(IntegrationState::NotConnected, |_| true)),
            ["google-gmail-app", "google-calendar-app", "slack"]
        );
    }

    #[test]
    fn a_send_cut_on_the_way_to_another_machine_is_uncertain_not_open() {
        let task = CardBody::Task { title: "t".into(), context: "c".into(), cwd: None, provider: None, links: Vec::new(), machine: None,
            model: None, effort: None, account: None, send_to: Some("notebook::x".into()), reasons: Default::default() };
        let action = CardBody::Action { integration: "hangar".into(), tool: "send".into(), arguments: Value::Null, preview: String::new(),
            config_fingerprint: String::new() };
        assert_eq!(ended(&task, false, None), CardState::Sent);
        assert_eq!(ended(&task, true, Some("erro_sessao_inexistente")), CardState::Open, "a sessão não existe: nada chegou");
        assert_eq!(ended(&task, true, Some("erro_sessao_recado_nao_enfileirado")), CardState::Open, "o `/input` sem a sessão não enfileirou");
        assert_eq!(ended(&task, true, None), CardState::Uncertain, "recusa sem código não prova que nada entrou na fila");
        assert_eq!(ended(&task, true, Some("erro_envio_falhou")), CardState::Uncertain, "a escrita pode ter caído com a linha na fila");
        assert_eq!(ended(&task, true, Some("peer_refused")), CardState::Uncertain, "recusa de lá sem código conhecido");
        assert_eq!(ended(&task, true, Some("peer_transport")), CardState::Uncertain, "a outra máquina pode ter gravado");
        assert_eq!(ended(&action, true, Some("peer_transport")), CardState::Uncertain);
        assert_eq!(ended(&action, true, Some("peer_unknown")), CardState::Failed);
    }

    #[tokio::test]
    async fn a_panicked_send_task_reports_the_panic_message() {
        let text = tokio::spawn(async { panic!("quebrou") }).await.expect_err("pane");
        assert_eq!(join_failure(text), "quebrou");
        let owned = tokio::spawn(async { std::panic::panic_any(String::from("quebrou de novo")) }).await.expect_err("pane");
        assert_eq!(join_failure(owned), "quebrou de novo");
        let other = tokio::spawn(async { std::panic::panic_any(7_u8) }).await.expect_err("pane");
        assert_eq!(join_failure(other), "pane sem mensagem");
    }
}
