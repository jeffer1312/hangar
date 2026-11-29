//! Respostas e códigos compartilhados pelos controles de sessão.
use http::StatusCode;
use serde_json::{Value, json};

use hangar_core::http::detail_body;
use hangar_core::runtime_reply::{Disposition, RuntimeError, RuntimeReply};
use hangar_interactions::InteractionError;

pub type Answer = (StatusCode, Value);
pub const MSG_STEER_REFUSED: &str = "operação recusada pelo runtime";
pub const MSG_CONTROL_DEFERRED: &str = "O controle não foi executado; confira a sessão.";
pub const MSG_CONTROL_UNCONFIRMED: &str =
    "Não foi possível confirmar o controle; confira a sessão antes de repetir.";
pub const MSG_UNCONFIRMED_ANSWER: &str = "resposta enviada, mas nao deu pra confirmar a tempo — confira na sessao antes de responder de novo";
/// Resposta que não serve para a pergunta (vazia, fora das opções, já respondida): o erro é de quem
/// respondeu, não do envio — a rota a mostra como resposta inválida (409), como o `ValueError` do Python.
pub const INVALID_ANSWER: &str = "codex_answer_invalid";

/// Evento e código do diário do Python (`runtime.send_*`), só código e nome da sessão.
pub type Diary = Option<(&'static str, String)>;

/// O diário só aceita `[a-z0-9_]{1,64}`; o motivo do terminal pode trazer outra coisa.
pub fn diary_code(raw: &str) -> String {
    let code: String = raw
        .chars()
        .take(60)
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() {
                c
            } else {
                '_'
            }
        })
        .collect();
    if code.is_empty() {
        "unknown".into()
    } else {
        code
    }
}

pub fn payload_code(reply: &RuntimeReply) -> Option<&str> {
    reply.payload["code"].as_str().filter(|c| !c.is_empty())
}

pub fn control_failed(msg: &str) -> (StatusCode, Value) {
    (
        StatusCode::CONFLICT,
        detail_body("erro_opcao_nao_convergiu", msg, json!({})),
    )
}

/// Resposta das rotas de escrita quando o runtime falha antes de confirmar a operação.
pub fn runtime_failed(error: &RuntimeError) -> (StatusCode, Value) {
    (
        StatusCode::BAD_GATEWAY,
        detail_body(
            "erro_envio_falhou",
            &error.to_string(),
            json!({"erro": error.to_string()}),
        ),
    )
}

pub fn interaction_failure(error: InteractionError) -> Answer {
    (
        error.status(),
        detail_body(error.code(), error.message(), json!({})),
    )
}

pub fn interaction_result(sent: &Result<RuntimeReply, RuntimeError>) -> Option<Answer> {
    let code = match sent {
        Err(error) => error.code.as_str(),
        Ok(reply) if reply.disposition == Disposition::Rejected => payload_code(reply)?,
        _ => return None,
    };
    InteractionError::from_code(code).map(interaction_failure)
}
