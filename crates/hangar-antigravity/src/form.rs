//! Perguntas do `agy acp` pelo formulário do ACP (`elicitation/create`, modo `form`), que ele usa quando o
//! cliente declara `clientCapabilities.elicitation.form`. Sem isso o `ask_question` vai como texto no chat, e a
//! próxima mensagem da pessoa vira a resposta de todas as perguntas.
//!
//! No `ask_question` cada pergunta é uma propriedade `qN`: escolha única em `oneOf`, múltipla num `array` com
//! `items.anyOf`; o texto livre ("Write-in") vai na propriedade irmã `qN_other`.
use serde_json::{Map, Value, json};

pub const METHOD: &str = "elicitation/create";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    /// O `const` que volta no `content`.
    pub value: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    /// A propriedade do esquema (`q1`).
    pub id: String,
    pub question: String,
    pub choices: Vec<Choice>,
    pub multi: bool,
    /// A propriedade que recebe o texto livre: `qN_other`, ou a própria `qN` quando ela não tem opções.
    pub other: Option<String>,
}

pub fn is_form(request: &Value) -> bool { request["method"] == METHOD && request["params"]["mode"] == "form" }

/// As perguntas do formulário, na ordem do esquema; `None` quando alguma propriedade foge do que o cartão mostra.
pub fn questions(request: &Value) -> Option<Vec<Question>> {
    if !is_form(request) {
        return None;
    }
    parse(&request["params"])
}

/// As perguntas a partir dos `params` do `elicitation/create`, sem conferir o método.
pub fn parse(params: &Value) -> Option<Vec<Question>> {
    if params["mode"] != "form" {
        return None;
    }
    let properties = params["requestedSchema"]["properties"].as_object().filter(|p| !p.is_empty())?;
    let message = params["message"].as_str().unwrap_or_default();
    let mut out = Vec::new();
    for (id, property) in properties {
        if id.strip_suffix("_other").is_some_and(|base| properties.contains_key(base)) {
            continue;
        }
        let multi = match property["type"].as_str() {
            Some("array") => true,
            Some("string") => false,
            _ => return None,
        };
        // Opções que o cartão não lê recusam o formulário: viradas em texto livre, a resposta não seria uma delas.
        let listed = ["oneOf", "anyOf", "enum"].iter().any(|key| property.get(*key).is_some());
        let choices = if multi || listed { choices(if multi { &property["items"] } else { property })? } else { Vec::new() };
        let other = if choices.is_empty() {
            Some(id.clone())
        } else {
            let key = format!("{id}_other");
            properties.get(&key).filter(|p| p["type"] == "string").map(|_| key)
        };
        let question = [&property["title"], &property["description"]].into_iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .find(|text| !text.is_empty())
            .unwrap_or(message)
            .to_owned();
        out.push(Question { id: id.clone(), question, choices, multi, other });
    }
    (!out.is_empty()).then_some(out)
}

fn choices(schema: &Value) -> Option<Vec<Choice>> {
    if let Some(list) = schema["oneOf"].as_array().or_else(|| schema["anyOf"].as_array()) {
        return list.iter().map(|option| {
            let value = option["const"].as_str()?.to_owned();
            let label = option["title"].as_str().map(str::trim).filter(|t| !t.is_empty()).unwrap_or(&value).to_owned();
            Some(Choice { value, label })
        }).collect();
    }
    schema["enum"].as_array()?.iter()
        .map(|value| value.as_str().map(|text| Choice { value: text.to_owned(), label: text.to_owned() }))
        .collect()
}

/// As perguntas no formato do cartão compartilhado pelos clientes (`AskUserQuestion`).
pub fn card(questions: &[Question]) -> Vec<Value> {
    questions.iter().map(|question| json!({
        "id": question.id,
        "header": "",
        "question": question.question,
        "multiSelect": question.multi,
        "isOther": question.other.is_some(),
        "options": question.choices.iter().map(|choice| json!({"label": choice.label, "description": "", "preview": ""})).collect::<Vec<_>>(),
    })).collect()
}

/// O `result` do `elicitation/create` para as respostas do cartão (`answers` de `POST /answer`).
pub fn accept(questions: &[Question], answers: &Value) -> Result<Value, &'static str> {
    let answers = answers.as_array().filter(|answers| answers.len() == questions.len()).ok_or("responda a todas as perguntas")?;
    let mut content = Map::new();
    for (position, question) in questions.iter().enumerate() {
        let answer = answers.iter().find(|answer| answer["question_id"] == question.id.as_str())
            // Sem id (o `child_answer` responde por ordem; a rota grava o campo nulo), vale a posição.
            .or_else(|| answers.get(position).filter(|answer| answer["question_id"].is_null()))
            .ok_or("a resposta não corresponde às perguntas pendentes")?;
        match answer["kind"].as_str() {
            Some("option") => {
                let mut chosen = Vec::new();
                for index in answer["indices"].as_array().into_iter().flatten() {
                    let index = index.as_u64().and_then(|n| usize::try_from(n).ok()).filter(|n| *n < question.choices.len()).ok_or("opção fora da pergunta")?;
                    if chosen.contains(&index) {
                        return Err("opção repetida");
                    }
                    chosen.push(index);
                }
                if chosen.is_empty() || (!question.multi && chosen.len() != 1) {
                    return Err("escolha uma opção válida");
                }
                let values = chosen.iter().map(|&index| json!(question.choices[index].value));
                let value = if question.multi { Value::Array(values.collect()) } else { values.into_iter().next().unwrap_or_default() };
                content.insert(question.id.clone(), value);
            }
            Some("text") => {
                let key = question.other.as_ref().ok_or("esta pergunta não aceita resposta em texto")?;
                let text = answer["value"].as_str().map(str::trim).filter(|text| !text.is_empty()).ok_or("resposta vazia")?;
                content.insert(key.clone(), json!(text));
            }
            _ => return Err("responda à pergunta antes de enviar"),
        }
    }
    Ok(json!({"action": "accept", "content": content}))
}

/// Pergunta fechada sem resposta: o turno parou, a conversa trocou ou a pessoa pulou.
pub fn cancel() -> Value { json!({"action": "cancel"}) }

#[cfg(test)]
mod tests {
    use super::*;

    fn form(properties: Value) -> Value {
        json!({"method": METHOD, "params": {"mode": "form", "message": "Pergunta", "requestedSchema": {"type": "object", "properties": properties}}})
    }

    #[test]
    fn a_choice_the_card_cannot_read_refuses_the_form_instead_of_becoming_free_text() {
        let numeric = form(json!({"q1": {"type": "string", "title": "Cor?", "oneOf": [{"const": 1, "title": "Azul"}]}}));
        assert_eq!(questions(&numeric), None);
        let open = form(json!({"q1": {"type": "string", "title": "Nome?"}}));
        let read = questions(&open).expect("pergunta sem opções é texto livre");
        assert_eq!(read[0].other.as_deref(), Some("q1"));
    }
}
