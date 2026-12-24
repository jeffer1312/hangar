//! Validação da opção, confirmação das escolhas e resultado da seleção.
use bytes::Bytes;
use http::StatusCode;
use serde_json::{Value, json};

use hangar_core::http::detail_body;
use hangar_core::runtime_reply::{Disposition, RuntimeError, RuntimeReply};
use hangar_interactions::{ExpectedInteraction, InteractionError, InteractionKind};

use crate::reply::{
    Answer, Diary, INVALID_ANSWER, MSG_CONTROL_DEFERRED, MSG_STEER_REFUSED, MSG_UNCONFIRMED_ANSWER,
    control_failed, diary_code, interaction_failure, interaction_result, payload_code,
    runtime_failed,
};

const MSG_PERM_OPTION: &str = "opção fora do pedido de permissão";
const MSG_PANEL_OPEN: &str = "Terminal aberto nesta sessao. Feche o painel pra responder por aqui.";
const MSG_NOT_SENT: &str = "não consegui responder pelo terminal — opção NÃO enviada";
const MSG_NOT_MARKED: &str = "não consegui marcar essa opção no terminal — tente de novo";
const MSG_NOT_SUBMITTED: &str = "não consegui enviar as opções marcadas — tente de novo";
const MSG_PLAN_GONE: &str = "o terminal não mostra mais a aprovação do plano — nada foi enviado";
const MSG_NO_PERMISSION: &str = "nenhum pedido de permissão pendente";

fn ok() -> Answer {
    (StatusCode::OK, json!({"ok": true}))
}

fn failure(code: &str, msg: &str, params: Value) -> Answer {
    (StatusCode::CONFLICT, detail_body(code, msg, params))
}

/// O painel de terminal anexado trunca o pane: quem conta linha nele escolheria errado.
pub fn panel_open_refusal() -> Answer {
    failure("erro_terminal_aberto", MSG_PANEL_OPEN, json!({}))
}

// ── /select ─────────────────────────────────────────────────────────────────────────────────────

pub fn select_plan(
    expected: &ExpectedInteraction,
    option: u64,
    panel_open: bool,
) -> Result<Value, Answer> {
    if expected.target.kind == InteractionKind::Question {
        return Err(interaction_failure(InteractionError::Changed));
    }
    let permission = expected.target.request_key.starts_with("plugin:perm:");
    if permission && !matches!(option, 1 | 2) {
        return Err(failure(
            "erro_opcao_nao_convergiu",
            MSG_PERM_OPTION,
            json!({}),
        ));
    }
    if !permission && panel_open {
        return Err(panel_open_refusal());
    }
    Ok(json!({"option": option, "interaction_id": expected.interaction_id}))
}

pub fn select_terminal_answer(sent: &Result<RuntimeReply, RuntimeError>) -> (Answer, Diary) {
    if let Some(failed) = interaction_result(sent) {
        return (failed, None);
    }
    let reply = match sent {
        Ok(reply) => reply,
        // Antes da entrega: nada chegou ao pane.
        Err(error) => {
            return (
                (
                    StatusCode::SERVICE_UNAVAILABLE,
                    detail_body(
                        "erro_opcao_nao_convergiu",
                        MSG_NOT_SENT,
                        json!({"detalhe": error.to_string()}),
                    ),
                ),
                None,
            );
        }
    };
    match reply.disposition {
        Disposition::Accepted => (ok(), None),
        Disposition::Deferred => (control_failed(MSG_CONTROL_DEFERRED), None),
        Disposition::Unknown => (
            failure(
                "erro_sem_confirmacao_resposta",
                MSG_UNCONFIRMED_ANSWER,
                json!({}),
            ),
            None,
        ),
        Disposition::Rejected if payload_code(reply) == Some("plan_dialog_missing") => (
            failure("erro_plano_fora_da_tela", MSG_PLAN_GONE, json!({})),
            None,
        ),
        Disposition::Rejected => {
            let code = payload_code(reply).unwrap_or("rejected");
            (
                failure(
                    "erro_opcao_nao_convergiu",
                    MSG_NOT_MARKED,
                    json!({"detalhe": code}),
                ),
                Some(("opcao.nao_convergiu", diary_code(code))),
            )
        }
    }
}

/// Sem terminal a opção responde ao pedido de permissão em aberto (1 permite, 2 nega).
pub fn select_headless_answer(sent: &Result<RuntimeReply, RuntimeError>) -> Answer {
    if let Some(failed) = interaction_result(sent) {
        return failed;
    }
    let not_answered = |msg: &str| {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            detail_body(
                "erro_opcao_nao_convergiu",
                &format!("não consegui responder: {msg}"),
                json!({}),
            ),
        )
    };
    match sent {
        // O ator recusa a opção sem permissão em aberto com este código (não como resposta).
        Err(error) if error.code == "no_pending_permission" => {
            failure("erro_opcao_nao_convergiu", MSG_NO_PERMISSION, json!({}))
        }
        // Opção que o cartão do Codex não tem: erro de quem respondeu, não falha de envio.
        Err(error) if error.code == INVALID_ANSWER => {
            failure("erro_codex_resposta_invalida", &error.message, json!({}))
        }
        Err(error) if error.code == "opencode_answer_invalid" => {
            failure("opencode_answer_invalid", &error.message, json!({}))
        }
        Err(error) if error.code == "erro_convidado_modo_permissao" => (
            StatusCode::FORBIDDEN,
            detail_body("erro_convidado_modo_permissao", &error.message, json!({})),
        ),
        Err(error) => not_answered(&error.to_string()),
        Ok(reply) => match reply.disposition {
            Disposition::Accepted => ok(),
            Disposition::Unknown => failure(
                "erro_sem_confirmacao_resposta",
                MSG_UNCONFIRMED_ANSWER,
                json!({}),
            ),
            Disposition::Rejected => not_answered(
                reply.payload["error"]
                    .as_str()
                    .filter(|e| !e.is_empty())
                    .unwrap_or(MSG_STEER_REFUSED),
            ),
            Disposition::Deferred => not_answered(MSG_STEER_REFUSED),
        },
    }
}

/// Conserva o ID recebido. Texto vazio equivale a ausente. A recusa do plano (opção 2 no sem terminal ou 3) aceita uma linha de texto.
pub fn parse_option(bytes: &Bytes) -> Option<(u64, Option<String>, Option<String>)> {
    let object = serde_json::from_slice::<Value>(bytes).ok()?;
    let object = object.as_object()?;
    if object
        .keys()
        .any(|key| key != "option" && key != "interaction_id" && key != "text")
    {
        return None;
    }
    let field = |name: &str| match object.get(name) {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(s)) => Some(Some(s.clone())),
        _ => None,
    };
    let (supplied, text) = (
        field("interaction_id")?,
        field("text")?.filter(|t| !t.trim().is_empty()),
    );
    let option = object
        .get("option")?
        .as_u64()
        .filter(|n| (1..=50).contains(n))?;
    if text
        .as_deref()
        .is_some_and(|t| !matches!(option, 2 | 3) || t.chars().any(char::is_control))
    {
        return None;
    }
    Some((option, supplied, text))
}

/// Diálogo do `ExitPlanMode` que aceita texto de feedback: no terminal vem do aviso do plugin
/// (`plugin:plan:`); no Claude sem terminal vem do pedido nativo `can_use_tool` (`ExitPlanMode`).
/// Outros provedores (`OtherTerminal`, como o Kimi) não encaminham texto no `select`.
pub fn plan_interaction(expected: &ExpectedInteraction, headless_claude: bool) -> bool {
    expected.target.request_key.starts_with("plugin:plan:")
        || (headless_claude && expected.semantic["tool_name"] == "ExitPlanMode")
}

pub fn parse_submit(bytes: &Bytes) -> Option<Option<String>> {
    let object = if bytes.is_empty() {
        json!({})
    } else {
        serde_json::from_slice::<Value>(bytes).ok()?
    };
    let object = object.as_object()?;
    if object.keys().any(|key| key != "interaction_id") {
        return None;
    }
    match object.get("interaction_id") {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(id)) => Some(Some(id.clone())),
        _ => None,
    }
}

// ── /select/submit ──────────────────────────────────────────────────────────────────────────────

const MSG_NO_TERMINAL: &str = "esta sessão não tem terminal; nada foi enviado";
const MSG_NO_MULTI_PICKER: &str = "nao ha picker de multipla escolha na tela — nada enviado";

/// Tecla ou texto de terminal numa sessão sem terminal: nada sai, com o 502 do Python.
pub fn no_terminal() -> Answer {
    (
        StatusCode::BAD_GATEWAY,
        detail_body(
            "erro_envio_falhou",
            MSG_NO_TERMINAL,
            json!({"erro": MSG_NO_TERMINAL}),
        ),
    )
}

/// A aba Submit só existe num pane: o Claude sem terminal recusa como o picker ausente do Python, o
/// Codex sem terminal com o 502 dele.
pub fn submit_headless(provider: &str) -> Answer {
    if provider == "codex" {
        return no_terminal();
    }
    failure(
        "erro_opcao_nao_convergiu",
        MSG_NOT_SUBMITTED,
        json!({"detalhe": MSG_NO_MULTI_PICKER}),
    )
}

pub fn submit_answer(sent: &Result<RuntimeReply, RuntimeError>) -> (Answer, Diary) {
    if let Some(failed) = interaction_result(sent) {
        return (failed, None);
    }
    let reply = match sent {
        Ok(reply) => reply,
        Err(error) => return (runtime_failed(error), None),
    };
    match reply.disposition {
        Disposition::Accepted => (ok(), None),
        Disposition::Deferred => (control_failed(MSG_CONTROL_DEFERRED), None),
        Disposition::Unknown => (
            failure(
                "erro_sem_confirmacao_resposta",
                MSG_UNCONFIRMED_ANSWER,
                json!({}),
            ),
            None,
        ),
        Disposition::Rejected => {
            let code = payload_code(reply).unwrap_or("rejected");
            (
                failure(
                    "erro_opcao_nao_convergiu",
                    MSG_NOT_SUBMITTED,
                    json!({"detalhe": code}),
                ),
                Some(("opcao.envio_falhou", diary_code(code))),
            )
        }
    }
}
