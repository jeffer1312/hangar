//! Validação do formulário de perguntas e preparação das respostas para o ator da sessão.
use bytes::Bytes;
use http::StatusCode;
use serde_json::{Value, json};

use hangar_core::http::detail_body;
use hangar_core::runtime_reply::{Disposition, RuntimeError, RuntimeReply};
use hangar_interactions::{ExpectedInteraction, InteractionError, InteractionKind};

use crate::reply::{
    Answer, INVALID_ANSWER, MSG_CONTROL_DEFERRED, MSG_CONTROL_UNCONFIRMED, interaction_failure,
    interaction_result, runtime_failed,
};
use crate::selection::panel_open_refusal;

const MSG_CHAT_UNCONFIRMED: &str = "a pergunta foi fechada, mas a resposta por texto não foi confirmada — confira na sessão antes de responder de novo";
const MSG_HEADLESS_INVALID: &str =
    "A pergunta mudou ou não aceita essas respostas. Confira as opções e tente novamente.";
const MSG_HEADLESS_SEND: &str = "Não foi possível enviar a resposta.";
const MSG_FALLBACK_NOT_DELIVERED: &str =
    "não consegui responder por aqui — a pergunta segue aberta, responda no terminal";
/// Sem terminal não há texto digitado: a resposta vai pelo canal da CLI, que não confirmou.
const MSG_HEADLESS_UNCONFIRMED: &str =
    "A CLI não confirmou a resposta; confira a conversa antes de responder de novo.";
const MSG_CODEX_SEND: &str = "Não foi possível confirmar o envio da resposta ao Codex.";
/// Código com que o ator sem terminal recusa uma resposta inválida (`claude.rs::error`).
const ACTOR_REFUSAL: &str = "claude_command";

const FIELDS: [&str; 8] = [
    "kind",
    "question_id",
    "indices",
    "multi",
    "value",
    "labels",
    "type_index",
    "chat_index",
];

/// Um item de `answers`, só nos tipos que o FastAPI aceita sem converter nada.
#[derive(Clone, Debug)]
pub struct Item {
    kind: String,
    question_id: Option<String>,
    indices: Option<Vec<i64>>,
    multi: bool,
    value: Option<String>,
    labels: Vec<String>,
    type_index: Option<i64>,
    chat_index: Option<i64>,
}

impl Item {
    /// O formato que o ator lê; `indices` ausente vira lista vazia, como no Python.
    fn to_json(&self) -> Value {
        json!({"kind": self.kind, "question_id": self.question_id, "indices": self.indices.clone().unwrap_or_default(),
            "multi": self.multi, "value": self.value, "labels": self.labels, "type_index": self.type_index, "chat_index": self.chat_index})
    }
}

pub struct Body {
    answers: Vec<Item>,
    /// `null`, texto ou inteiro: o `int | str | None` do `AnswerBody`.
    request_id: Value,
    interaction_id: Option<String>,
    steer: bool,
}

impl Body {
    /// Há resposta digitada, e não só opção marcada.
    pub fn has_text(&self) -> bool {
        self.answers.iter().any(|item| item.value.as_deref().is_some_and(|text| !text.trim().is_empty()))
    }

    pub fn interaction_id(&self) -> Option<&str> {
        self.interaction_id.as_deref()
    }

    pub fn answers_json(&self) -> Vec<Value> {
        self.answers.iter().map(Item::to_json).collect()
    }
}

fn optional<T>(value: Option<&Value>, read: impl Fn(&Value) -> Option<T>) -> Option<Option<T>> {
    match value {
        None | Some(Value::Null) => Some(None),
        Some(v) => read(v).map(Some),
    }
}

fn parse_item(value: &Value) -> Option<Item> {
    let object = value.as_object()?;
    if object.keys().any(|k| !FIELDS.contains(&k.as_str())) {
        return None;
    }
    let strings = |v: &Value| {
        v.as_array()?
            .iter()
            .map(|s| s.as_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()
    };
    Some(Item {
        kind: object.get("kind")?.as_str()?.to_owned(),
        question_id: optional(object.get("question_id"), |v| v.as_str().map(str::to_owned))?,
        indices: optional(object.get("indices"), |v| {
            v.as_array()?
                .iter()
                .map(Value::as_i64)
                .collect::<Option<Vec<_>>>()
        })?,
        multi: match object.get("multi") {
            None => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => return None,
        },
        value: optional(object.get("value"), |v| v.as_str().map(str::to_owned))?,
        labels: match object.get("labels") {
            None => Vec::new(),
            Some(v) => strings(v)?,
        },
        type_index: optional(object.get("type_index"), Value::as_i64)?,
        chat_index: optional(object.get("chat_index"), Value::as_i64)?,
    })
}

/// `AnswerBody` estrito. Tipo que o pydantic converte (`"1"`, `1.0`, `"true"`) ou recusa (campo a mais)
/// não passa daqui: a rota recusa com `erro_corpo_invalido`, sem converter nem repassar.
pub fn parse_body(bytes: &Bytes) -> Option<Body> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    let object = value.as_object()?;
    if object.keys().any(|k| {
        !matches!(
            k.as_str(),
            "answers" | "request_id" | "interaction_id" | "steer"
        )
    }) {
        return None;
    }
    let answers = object
        .get("answers")?
        .as_array()?
        .iter()
        .map(parse_item)
        .collect::<Option<Vec<_>>>()?;
    let request_id = match object.get("request_id") {
        None | Some(Value::Null) => Value::Null,
        Some(v @ Value::String(_)) => v.clone(),
        Some(v) if v.as_i64().is_some() => v.clone(),
        Some(_) => return None,
    };
    let interaction_id = optional(object.get("interaction_id"), |v| {
        v.as_str().map(str::to_owned)
    })?;
    let steer = match object.get("steer") {
        None => false,
        Some(value) => value.as_bool()?,
    };
    Some(Body {
        answers,
        request_id,
        interaction_id,
        steer,
    })
}

fn refused(msg: &str) -> Answer {
    (
        StatusCode::CONFLICT,
        detail_body("erro_sem_resposta", msg, json!({})),
    )
}

fn success() -> Answer {
    (StatusCode::OK, json!({"ok": true, "fallback": false}))
}

/// `repr()` de texto do Python, para a mensagem de tipo desconhecido.
fn py_repr(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::from(quote);
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_control() && (c as u32) < 0x100 => {
                out.push_str(&format!("\\x{:02x}", c as u32))
            }
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// `terminal_input._validate`: tudo checado antes de tocar no pane; a primeira falha é a mensagem.
pub fn validate(items: &[Item]) -> Result<(), String> {
    for a in items {
        match a.kind.as_str() {
            "text" => {
                let Some(value) = &a.value else {
                    return Err("value required for text kind".into());
                };
                if value
                    .chars()
                    .any(|c| (c as u32) < 32 && !matches!(c, '\t' | '\n' | '\r'))
                {
                    return Err("control characters not allowed".into());
                }
                if a.type_index.is_none() {
                    return Err("type_index required for text kind".into());
                }
            }
            "chat" if a.chat_index.is_none() => {
                return Err("chat_index required for chat kind".into());
            }
            "chat" => {}
            "option" => {
                let indices = a.indices.as_deref().unwrap_or_default();
                if indices.is_empty() {
                    return Err("indices required for option kind".into());
                }
                if indices.iter().any(|i| *i < 0) {
                    return Err("indices must be >= 0".into());
                }
            }
            other => return Err(format!("unknown answer kind: {}", py_repr(other))),
        }
    }
    Ok(())
}

/// Texto em várias linhas numa linha só, cada quebra (com o branco em volta) virando um espaço.
pub fn one_line(text: &str) -> String {
    text.split(['\n', '\r'])
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Parágrafos com a quebra do Windows (`\r\n`) ou só `\r`: o terminal recusa o `\r`, e o plugin lê `\n`.
fn unix_lines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// `runtime_terminal._validate_text`: texto de terminal não é branco nem tem caractere de controle.
fn text_ok(text: &str) -> bool {
    !text.trim().is_empty()
        && !text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
}

/// `runtime_terminal._validate_control` para `answer_questions`, depois de `validate`.
fn validate_control(items: &[Item], request_id: &Value) -> Result<(), String> {
    if items.is_empty() {
        return Err("resposta terminal vazia".into());
    }
    let in_range = |i: &i64| (0..100).contains(i);
    for a in items {
        match a.kind.as_str() {
            "option" => {
                let indices = a.indices.as_deref().unwrap_or_default();
                if a.labels.is_empty()
                    || !indices.iter().all(in_range)
                    || (!a.multi && indices.len() != 1)
                {
                    return Err("opção fora da pergunta".into());
                }
            }
            "text" | "chat" => {
                let position = if a.kind == "text" {
                    a.type_index
                } else {
                    a.chat_index
                };
                if !position.as_ref().is_some_and(in_range) {
                    return Err("posição fora da pergunta".into());
                }
                if let Some(value) = a.value.as_deref().filter(|_| a.kind == "text") {
                    if !text_ok(value) {
                        return Err("texto inválido para terminal".into());
                    }
                }
            }
            _ => {}
        }
    }
    if !request_id.is_null() && !request_id.is_string() {
        return Err("pedido terminal sem identidade válida".into());
    }
    Ok(())
}

pub enum Plan {
    /// O controle `answer_questions` com este corpo.
    Control(Value),
    /// "Conversar sobre isso" sem pergunta segurada: o controle `answer_chat` com este corpo, as respostas viram texto.
    Chat(Value),
}

pub fn terminal_plan(
    body: &Body,
    expected: &ExpectedInteraction,
    panel_open: bool,
) -> Result<Plan, Answer> {
    if body.interaction_id.as_deref().is_none_or(str::is_empty) {
        return Err(interaction_failure(InteractionError::Missing));
    }
    if body.interaction_id.as_deref() != Some(expected.interaction_id.as_str())
        || expected.target.kind != InteractionKind::Question
    {
        return Err(interaction_failure(InteractionError::Changed));
    }
    let plugin = expected.target.request_key.starts_with("plugin:");
    if !plugin && panel_open {
        return Err(panel_open_refusal());
    }
    validate(&body.answers).map_err(|msg| refused(&msg))?;
    if !body.request_id.is_null() {
        let same = if let Some(id) = expected.target.request_key.strip_prefix("plugin:") {
            body.request_id.as_str() == Some(id)
        } else {
            expected.native_id(Some(&body.request_id)).is_ok()
        };
        if !same {
            return Err(interaction_failure(InteractionError::Changed));
        }
    }
    // Digitada na pergunta do terminal, a quebra de linha seria um Enter no meio da resposta: as linhas viram uma.
    // Pelo plugin a resposta vai inteira, com os parágrafos.
    let answers: Vec<Item> = body
        .answers
        .iter()
        .cloned()
        .map(|mut a| {
            if a.kind == "text" {
                a.value = a
                    .value
                    .map(|v| if plugin { unix_lines(&v) } else { one_line(&v) });
            }
            a
        })
        .collect();
    let mut payload = json!({"answers": answers.iter().map(Item::to_json).collect::<Vec<_>>(), "interaction_id": body.interaction_id});
    if !body.request_id.is_null() {
        payload["request_id"] = body.request_id.clone();
    }
    validate_control(&answers, &body.request_id).map_err(|msg| refused(&msg))?;
    if !plugin && body.answers.iter().any(|a| a.kind == "chat") {
        return Ok(Plan::Chat(payload));
    }
    Ok(Plan::Control(payload))
}

/// Porta de `_askq_conversar_text`: as respostas já dadas viram mensagem, porque a TUI descarta o
/// que foi respondido ao escolher "Chat about this". Sem nada a preservar devolve vazio.
pub fn chat_text(answers: &[Value], questions: &[String]) -> String {
    let question = |i: usize| {
        questions
            .get(i)
            .map(String::as_str)
            .filter(|q| !q.is_empty())
    };
    let (mut answered, mut chatting) = (Vec::new(), Vec::new());
    for (i, a) in answers.iter().enumerate() {
        if a["kind"] == "chat" {
            if let Some(q) = question(i) {
                chatting.push(q);
            }
            continue;
        }
        let response = if a["kind"] == "text" {
            a["value"].as_str().unwrap_or_default().to_owned()
        } else {
            a["labels"]
                .as_array()
                .map(|l| {
                    l.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default()
        };
        if response.is_empty() {
            continue;
        }
        answered.push(match question(i) {
            Some(q) => format!("- {q} → {response}"),
            None => format!("- {response}"),
        });
    }
    if answered.is_empty() {
        return String::new();
    }
    let mut lines = match chatting.len() {
        0 => vec!["Sobre uma das perguntas prefiro conversar antes de responder.".to_owned()],
        1 => vec![format!(
            "Sobre «{}» prefiro conversar antes de responder.",
            chatting[0]
        )],
        _ => {
            let mut lines =
                vec!["Sobre estas perguntas prefiro conversar antes de responder:".to_owned()];
            lines.extend(chatting.iter().map(|q| format!("- {q}")));
            lines
        }
    };
    lines.push("Já respondi:".into());
    lines.extend(answered);
    lines.join("\n")
}

/// Porta de `_askq_fallback_text`: as respostas viram "pergunta → resposta" quando as teclas falham.
/// "Conversar" não vira linha (o Esc da reserva já leva ao chat). Sem nada a mandar devolve vazio.
pub fn fallback_text(answers: &[Value], questions: &[String]) -> String {
    let lines: Vec<String> = answers
        .iter()
        .enumerate()
        .filter_map(|(i, a)| {
            let response = match a["kind"].as_str() {
                Some("option") => a["labels"]
                    .as_array()
                    .map(|l| {
                        l.iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .unwrap_or_default(),
                Some("text") => a["value"].as_str().unwrap_or_default().to_owned(),
                _ => return None,
            };
            if response.is_empty() {
                return None;
            }
            Some(match questions.get(i).filter(|q| !q.is_empty()) {
                Some(q) => format!("- {q} → {response}"),
                None => format!("- {response}"),
            })
        })
        .collect();
    if lines.is_empty() {
        return String::new();
    }
    format!(
        "Respondendo as perguntas (o seletor de opções falhou, vai por texto):\n{}",
        lines.join("\n")
    )
}

pub fn control_answer(sent: &Result<RuntimeReply, RuntimeError>) -> Answer {
    if let Some(failed) = interaction_result(sent) {
        return failed;
    }
    let reply = match sent {
        Ok(reply) => reply,
        Err(error) => return runtime_failed(error),
    };
    // Reserva por texto (as teclas falharam): só a mensagem entregue diz que respondeu.
    match reply.payload["code"].as_str() {
        Some("answer_fallback_sent") if reply.disposition == Disposition::Accepted => {
            return (StatusCode::OK, json!({"ok": true, "fallback": true}));
        }
        Some("answer_fallback_not_delivered") => {
            return (
                StatusCode::CONFLICT,
                detail_body(
                    "erro_resposta_nao_entregue",
                    MSG_FALLBACK_NOT_DELIVERED,
                    json!({}),
                ),
            );
        }
        Some("answer_fallback_unproved") => {
            return (
                StatusCode::CONFLICT,
                detail_body(
                    "erro_drive_fallback_falhou",
                    "não deu pra confirmar a resposta por texto depois das teclas",
                    json!({"erro": "answer_fallback_unproved"}),
                ),
            );
        }
        _ => {}
    }
    match reply.disposition {
        Disposition::Accepted => success(),
        Disposition::Deferred => refused(MSG_CONTROL_DEFERRED),
        Disposition::Unknown => (
            StatusCode::CONFLICT,
            detail_body(
                "erro_sem_confirmacao_resposta",
                MSG_CHAT_UNCONFIRMED,
                json!({}),
            ),
        ),
        Disposition::Rejected => refused(MSG_CONTROL_UNCONFIRMED),
    }
}

/// "Conversar" com respostas: o texto que não se confirma é 502 `erro_envio_falhou`, não 409. O app
/// trata 409 como "nada digitado" e reenviar duplicaria a mensagem.
pub fn chat_answer(sent: &Result<RuntimeReply, RuntimeError>) -> Answer {
    match sent {
        // O texto ficou na fila do Rust, que o entrega quando o composer voltar: aceito, como no Python.
        Ok(reply)
            if reply.disposition == Disposition::Deferred && reply.payload["queued"] == true =>
        {
            (
                StatusCode::OK,
                json!({"ok": true, "fallback": false, "queued": true}),
            )
        }
        Ok(reply)
            if reply.disposition == Disposition::Unknown
                && matches!(
                    reply.payload["code"].as_str(),
                    Some("erro_sem_confirmacao_resposta" | "answer_chat_close_unproved")
                ) =>
        {
            (
                StatusCode::BAD_GATEWAY,
                detail_body("erro_envio_falhou", MSG_CHAT_UNCONFIRMED, json!({})),
            )
        }
        _ => control_answer(sent),
    }
}

/// O corpo do `answer_questions` sem terminal: o ator confere a pergunta pendente e monta a resposta.
pub fn headless_command(body: &Body) -> Value {
    let mut command = json!({"request_id": body.request_id, "answers": body.answers_json(), "interaction_id": body.interaction_id});
    if body.steer {
        command["steer"] = json!(true);
    }
    command
}

/// No Codex a recusa do ator (`codex_command`) é falha de envio, como no Python, com a frase do Codex.
pub fn headless_answer(codex: bool, sent: &Result<RuntimeReply, RuntimeError>) -> Answer {
    if let Some(failed) = interaction_result(sent) {
        return failed;
    }
    let invalid = || {
        (
            StatusCode::CONFLICT,
            detail_body(
                "erro_codex_resposta_invalida",
                MSG_HEADLESS_INVALID,
                json!({}),
            ),
        )
    };
    let unsent = || {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            detail_body(
                "erro_codex_resposta_envio",
                if codex {
                    MSG_CODEX_SEND
                } else {
                    MSG_HEADLESS_SEND
                },
                json!({}),
            ),
        )
    };
    match sent {
        Err(error) if error.code == ACTOR_REFUSAL && !codex => invalid(),
        // Resposta que não serve à pergunta é erro de quem respondeu, não do envio (o `ValueError` do Python).
        Err(error) if codex && error.code == INVALID_ANSWER || error.code == "opencode_answer_invalid" => invalid(),
        Err(_) => unsent(),
        Ok(reply) => match reply.disposition {
            Disposition::Accepted => success(),
            Disposition::Rejected | Disposition::Deferred => invalid(),
            Disposition::Unknown => (
                StatusCode::CONFLICT,
                detail_body(
                    "erro_sem_confirmacao_resposta",
                    if codex {
                        MSG_CHAT_UNCONFIRMED
                    } else {
                        MSG_HEADLESS_UNCONFIRMED
                    },
                    json!({}),
                ),
            ),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::{Item, one_line, validate};

    fn text(value: &str) -> Item {
        Item {
            kind: "text".into(),
            question_id: None,
            indices: None,
            multi: false,
            value: Some(value.into()),
            labels: Vec::new(),
            type_index: Some(0),
            chat_index: None,
        }
    }

    #[test]
    fn a_free_answer_in_paragraphs_is_accepted_and_typed_as_one_line() {
        let answer =
            "não foi isso.\nse for hotfix vai junto.\r\n\n  quanto ao sql server, continua";
        assert_eq!(validate(&[text(answer)]), Ok(()));
        assert_eq!(
            one_line(answer),
            "não foi isso. se for hotfix vai junto. quanto ao sql server, continua"
        );
    }

    #[test]
    fn other_control_characters_are_still_refused() {
        assert!(validate(&[text("a\u{7}b")]).is_err());
        assert!(validate(&[text("a\u{1b}[2Jb")]).is_err());
        assert_eq!(validate(&[text("coluna\tvalor")]), Ok(()));
    }
}
