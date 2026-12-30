//! Resposta ao retrato identificado do AskUserQuestion. "Conversar" é um único controle serial
//! do dono: conferir a pergunta, fechar e entregar o texto, com um recibo só.
use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::{ConnectInfo, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use serde_json::Value;

pub use hangar_interaction_policy::answer::{
    Body, Item, Plan, chat_answer, chat_text, control_answer, fallback_text, headless_answer,
    headless_command, parse_body, terminal_plan, validate,
};

use super::control::{expected, panel_open_refusal};
use crate::interactions::ExpectedInteraction;
use super::input::{answer as respond, json_content_type, unproven};
use super::{Ctx, WriteRoute, admit, detail_body, invalid_body};
use crate::mods::state::random_hex;
use crate::routes::AppState;
use crate::runtime::gateway::EntryHandle;
use crate::runtime::protocol::{Disposition, OperationKind, RuntimeCommand, RuntimeReply};
use crate::runtime::terminal::TerminalHandle;

type Answer = (StatusCode, Value);

async fn terminal(ctx: &Ctx, body: &Body, expected: &ExpectedInteraction, handle: &TerminalHandle, sent_at: f64) -> Answer {
    let (kind, payload) = match terminal_plan(body, expected, ctx.st.term.is_active(&ctx.name)) {
        Err(refusal) => return refusal,
        Ok(Plan::Control(payload)) => ("answer_questions", payload),
        Ok(Plan::Chat(payload)) => ("answer_chat", payload),
    };
    let chat = kind == "answer_chat";
    if !ctx.owner { crate::owner_ask::guest_wrote(&ctx.st, &ctx.name, None, sent_at).await; }
    let sent = handle.control(random_hex(16), kind.into(), payload).await;
    if sent.as_ref().is_ok_and(|reply| terminal_message(chat, reply)) {
        ctx.message.accepted(&ctx.st, &ctx.target.provider, ctx.target.terminal, false);
    } else if !ctx.owner && !unproven(&sent) {
        crate::owner_ask::guest_unwrote(&ctx.st, &ctx.name, sent_at).await;
    }
    if chat { chat_answer(&sent) } else { control_answer(&sent) }
}

/// "Conversar" sem respostas anteriores só fecha o menu. A reserva pode enviar texto até no controle comum.
fn terminal_message(chat: bool, reply: &RuntimeReply) -> bool {
    match reply.disposition {
        Disposition::Accepted => reply.payload["code"] == "answer_fallback_sent"
            || chat && reply.payload["stage"] == "submit_proof",
        Disposition::Deferred => chat && reply.payload["code"] == "answer_chat_queued" && reply.payload["queued"] == true,
        _ => false,
    }
}

fn async_answer_accepted(reply: &RuntimeReply) -> bool {
    reply.disposition == Disposition::Accepted
        || reply.disposition == Disposition::Unknown && reply.payload["new_reservation"] == true
}

pub async fn answer(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (ctx, bytes) = match admit(&st, peer, req, WriteRoute::Answer).await {
        Ok(admitted) => admitted,
        Err(response) => return response,
    };
    let Some(body) = parse_body(&bytes).filter(|_| json_content_type(ctx.headers())) else { return invalid_body(ctx.headers()) };
    let expected = match expected(&ctx, body.interaction_id()).await { Ok(expected) => expected, Err(failed) => return respond(&ctx, failed) };
    if matches!(ctx.target.handle, EntryHandle::OtherTerminal { .. }) && st.term.is_active(&ctx.name) {
        return respond(&ctx, panel_open_refusal());
    }
    let sent_at = crate::state::monitor::wall_now();
    let result = match &ctx.target.handle {
        EntryHandle::Terminal { handle, .. } => terminal(&ctx, &body, &expected, handle, sent_at).await,
        headless => {
            let payload = headless_command(&body);
            let steer = payload["steer"] == true;
            let codex = ctx.target.provider == "codex";
            // Pergunta assíncrona do Codex cria um turno, orienta ou reserva a mensagem na fila.
            let becomes_message = codex && expected.native_id(None).is_ok_and(|id| id.as_str().is_some_and(|s| s.starts_with("async:")));
            if becomes_message && !ctx.owner { crate::owner_ask::guest_wrote(&st, &ctx.name, None, sent_at).await; }
            let sent = headless.command(RuntimeCommand { operation_id: random_hex(16), kind: OperationKind::AnswerQuestions, payload }).await;
            if codex { super::codex::log_outcome(&ctx.name, "answer", &sent, "resposta da pergunta do Codex não aceita"); }
            let result = headless_answer(codex, &sent);
            if becomes_message && sent.as_ref().is_ok_and(async_answer_accepted) {
                ctx.message.accepted(&st, &ctx.target.provider, ctx.target.terminal, steer);
            } else if becomes_message && !ctx.owner && (!unproven(&sent) || sent.as_ref().is_ok_and(|reply| reply.payload["reserved"] == true)) {
                // A repetição devolve a reserva que já existia, com a anotação dela.
                crate::owner_ask::guest_unwrote(&st, &ctx.name, sent_at).await;
            }
            result
        }
    };
    if ctx.owner && result.0.is_success() {
        crate::owner_ask::answered(&st, &ctx.name, sent_at).await;
        if body.has_text() { super::input::person_wrote(&st, &ctx.name).await; }
    }
    respond(&ctx, result)
}

/// O mesmo `/answer`, chamado de dentro do servidor com o token do dono, sem passar pela rede.
pub(crate) async fn answer_as_owner(st: &Arc<AppState>, name: &str, body: &Value) -> Answer {
    let path = format!("/api/sessions/{}/answer", crate::groups::exit::segment(name));
    let built = axum::http::Request::builder().method(axum::http::Method::POST).uri(path)
        .header("authorization", format!("Bearer {}", st.cfg.auth_token)).header("content-type", "application/json")
        .body(axum::body::Body::from(body.to_string()));
    let Ok(mut req) = built else { return (StatusCode::INTERNAL_SERVER_ERROR, detail_body("answer_request_invalid", "pedido interno inválido", serde_json::json!({}))) };
    req.extensions_mut().insert(crate::telemetry_hooks::NoTelemetry);
    req.extensions_mut().insert(super::NotThePerson);
    let response = answer(State(st.clone()), ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 0))), req).await;
    let status = response.status();
    let value = match axum::body::to_bytes(response.into_body(), 1 << 20).await {
        Ok(raw) => serde_json::from_slice(&raw).unwrap_or(Value::Null),
        Err(_) => Value::Null,
    };
    (status, value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn message_source_input_codex_persisted_answer_counts_once_despite_projection_error() {
        let reserved = json!({"reserved":true,"entry_id":"async-answer:1:2","decision_confirmed":false});
        let mut fresh = RuntimeReply { operation_id:"first".into(), disposition:Disposition::Unknown, payload:reserved.clone() };
        fresh.payload["new_reservation"] = json!(true);
        let repeat = RuntimeReply { operation_id:"again".into(), disposition:Disposition::Unknown, payload:reserved };
        assert_eq!(headless_answer(true, &Ok(fresh.clone())).0, StatusCode::CONFLICT);
        assert!(async_answer_accepted(&fresh));
        assert!(!async_answer_accepted(&repeat));
        assert!(!async_answer_accepted(&RuntimeReply { operation_id:"lost".into(), disposition:Disposition::Unknown,
            payload:json!({"entry_id":"async-answer:1:3","decision_confirmed":false}) }));
    }

    #[test]
    fn message_source_input_answer_requires_a_real_message() {
        let accepted = |chat, disposition, payload| {
            terminal_message(chat, &RuntimeReply { operation_id: "op".into(), disposition, payload })
        };
        assert!(accepted(false, Disposition::Accepted, json!({"code":"answer_fallback_sent"})));
        assert!(accepted(true, Disposition::Accepted, json!({"stage":"submit_proof"})));
        assert!(accepted(true, Disposition::Deferred, json!({"code":"answer_chat_queued","queued":true})));
        assert!(!accepted(true, Disposition::Accepted, json!({"stage":"answer","code":"answered"})));
        assert!(!accepted(false, Disposition::Unknown, json!({"code":"answer_fallback_unproved"})));
        assert!(!accepted(false, Disposition::Accepted, json!({"stage":"select"})));
    }
}
