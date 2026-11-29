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
pub(crate) use hangar_interaction_policy::answer::one_line;

use super::control::{expected, panel_open_refusal};
use crate::interactions::ExpectedInteraction;
use super::input::{answer as respond, json_content_type};
use super::{Ctx, WriteRoute, admit, detail_body, invalid_body};
use crate::mods::state::random_hex;
use crate::routes::AppState;
use crate::runtime::gateway::EntryHandle;
use crate::runtime::protocol::{OperationKind, RuntimeCommand};
use crate::runtime::terminal::TerminalHandle;

type Answer = (StatusCode, Value);

async fn terminal(ctx: &Ctx, body: &Body, expected: &ExpectedInteraction, handle: &TerminalHandle) -> Answer {
    match terminal_plan(body, expected, ctx.st.term.is_active(&ctx.name)) {
        Err(refusal) => refusal,
        Ok(Plan::Control(payload)) => control_answer(&handle.control(random_hex(16), "answer_questions".into(), payload).await),
        Ok(Plan::Chat(payload)) => chat_answer(&handle.control(random_hex(16), "answer_chat".into(), payload).await),
    }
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
    let result = match &ctx.target.handle {
        EntryHandle::Terminal { handle, .. } => terminal(&ctx, &body, &expected, handle).await,
        headless => {
            let sent = headless.command(RuntimeCommand { operation_id: random_hex(16), kind: OperationKind::AnswerQuestions, payload: headless_command(&body) }).await;
            let codex = ctx.target.provider == "codex";
            if codex { super::codex::log_outcome(&ctx.name, "answer", &sent, "resposta da pergunta do Codex não aceita"); }
            headless_answer(codex, &sent)
        }
    };
    respond(&ctx, result)
}

/// O mesmo `/answer`, chamado de dentro do servidor com o token do dono, sem passar pela rede.
pub(crate) async fn answer_as_owner(st: &Arc<AppState>, name: &str, body: &Value) -> Answer {
    let path = format!("/api/sessions/{}/answer", crate::groups::exit::segment(name));
    let built = axum::http::Request::builder().method(axum::http::Method::POST).uri(path)
        .header("authorization", format!("Bearer {}", st.cfg.auth_token)).header("content-type", "application/json")
        .body(axum::body::Body::from(body.to_string()));
    let Ok(req) = built else { return (StatusCode::INTERNAL_SERVER_ERROR, detail_body("answer_request_invalid", "pedido interno inválido", serde_json::json!({}))) };
    let response = answer(State(st.clone()), ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 0))), req).await;
    let status = response.status();
    let value = match axum::body::to_bytes(response.into_body(), 1 << 20).await {
        Ok(raw) => serde_json::from_slice(&raw).unwrap_or(Value::Null),
        Err(_) => Value::Null,
    };
    (status, value)
}
