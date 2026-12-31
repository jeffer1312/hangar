//! A resposta do dono ao pedido de uma sessão para ligar o assistente próprio. O aceite emite uma credencial de aparelho
//! só da página, que volta apenas a quem respondeu: a sessão que pediu recebe o desfecho, nunca a credencial.
use axum::{body::to_bytes, extract::{ConnectInfo, Path, Request, State}, http::{HeaderValue, StatusCode, header}, response::Response};
use hangar_own_assistant::{AnswerError, Outcome};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{net::SocketAddr, sync::Arc};
use crate::{connect::{devices::Refusal, routes::{blocking, owner_secret_refusal}}, routes::{AppState, gate}, session_write::{detail_body, json_response}};

/// Uma entrada só na lista de aparelhos: ligar de novo põe outra no lugar, e a chave anterior para de valer.
const INSTALL: &str = "own-assistant";

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Decision { Allow, Decline }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer { interaction_id: String, decision: Decision }

fn refused(status: StatusCode, code: &str, msg: &str) -> Response { json_response(status, detail_body(code, msg, json!({}))) }

fn unanswerable(error: AnswerError) -> Response {
    match error {
        AnswerError::Lost => refused(StatusCode::NOT_FOUND, "own_assistant_request_lost", "este pedido não vale mais; peça à sessão que tente de novo"),
        AnswerError::Stale => refused(StatusCode::CONFLICT, "erro_interacao_desatualizada", "o pedido mudou; responda pelo cartão novo"),
        AnswerError::Answered => refused(StatusCode::CONFLICT, "own_assistant_request_answered", "este pedido já foi respondido"),
    }
}

/// A resposta que leva a credencial, a única vez em que ela sai daqui.
fn key(body: Value) -> Response {
    let mut response = json_response(StatusCode::OK, body);
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// `POST /api/own-assistant/requests/{id}`: ligar, só com a senha do dono.
pub async fn answer(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(id): Path<String>, request: Request) -> Response {
    if !(match gate(&st, peer, &request).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) }).1 {
        return crate::session_write::not_owner(&st, peer, request).await;
    }
    let secret = owner_secret_refusal(&request).is_none();
    let Some(answer) = to_bytes(request.into_body(), 4 * 1024).await.ok().and_then(|raw| serde_json::from_slice::<Answer>(&raw).ok()) else {
        return refused(StatusCode::UNPROCESSABLE_ENTITY, "erro_corpo_invalido", "resposta ao pedido do assistente inválida");
    };
    // Aparelho recusa, mas não emite credencial: a página do próprio assistente, ou um celular revogado, sairia daqui com outra.
    // 403 também pelo Connect, onde o app lê um 401 como credencial revogada e larga a máquina.
    if !secret && matches!(answer.decision, Decision::Allow) { return refused(StatusCode::FORBIDDEN, "connect_owner_secret_refused", "rota só do dono"); }
    let claim = match st.own_assistant_requests.claim(&id, &answer.interaction_id) { Ok(claim) => claim, Err(error) => return unanswerable(error) };
    if matches!(answer.decision, Decision::Decline) {
        claim.settle(Outcome::Declined);
        return json_response(StatusCode::OK, json!({"ok": true}));
    }
    let name = claim.name().to_owned();
    let cause = match blocking(&st, move |devices| devices.enroll_anew(&name, INSTALL)).await {
        Ok((device_id, token)) => {
            claim.settle(Outcome::Connected);
            return key(json!({"device_id": device_id, "token": token}));
        }
        Err(Refusal::Io(cause)) => cause.to_string(),
        Err(_) => "recusada".into(),
    };
    // O pedido volta a esperar o dono com o `claim` solto.
    tracing::warn!(code = "own_assistant_key_failed", "a chave do assistente próprio não foi emitida: {cause}");
    refused(StatusCode::SERVICE_UNAVAILABLE, "own_assistant_key_failed", "não foi possível criar a chave do assistente; tente de novo")
}
