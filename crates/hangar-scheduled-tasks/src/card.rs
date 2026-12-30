//! O cartão que a conversa mostra no lugar do pedido: etapa, título e o texto sem as chaves.
use chrono::{DateTime, Utc};
use hangar_api::chat::TaskCard;
use hangar_task_cards::Sent;
use serde::{Deserialize, Serialize};

use crate::{Error, Schedule, Task};

/// Um modelo gravado na tarefa, em caracteres.
const TEMPLATE_LIMIT: usize = 256;
pub(crate) const STEP_LIMIT: usize = 40;
pub(crate) const TITLE_LIMIT: usize = 200;

/// De onde vêm a etapa e o título do cartão; os dois aceitam `{{body.x}}` como o nome da conversa.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardFields {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

impl CardFields {
    pub fn is_empty(&self) -> bool {
        self.step.is_none() && self.title.is_none()
    }

    pub(crate) fn validate(&self) -> Result<(), Error> {
        let bad = |text: &&String| text.trim().is_empty() || text.chars().count() > TEMPLATE_LIMIT || text.chars().any(char::is_control);
        if self.step.iter().chain(&self.title).any(|text| bad(&text)) {
            return Err(Error::invalid("A etapa e o título do cartão (card.step e card.title) precisam ter de 1 a 256 caracteres, numa linha só."));
        }
        Ok(())
    }
}

/// O que um aviso preenche no cartão.
pub(crate) struct Shown {
    /// `None`: nenhum valor do aviso entrou no pedido.
    pub tag: Option<String>,
    pub text: String,
    pub step: Option<String>,
    pub title: Option<String>,
}

/// Uma linha para o cartão; `None` quando nada sobrou.
pub(crate) fn label(text: &str, limit: usize) -> Option<String> {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ").replace(|c: char| c.is_control(), "");
    if line.is_empty() { return None; }
    if line.chars().count() <= limit { return Some(line); }
    Some(line.chars().take(limit - 1).chain(['…']).collect())
}

/// A primeira frase do pedido, sem a marcação do começo da linha.
fn first_sentence(text: &str) -> Option<String> {
    let line = text.lines()
        .map(|line| line.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '#' | '>' | '*' | '-' | '`')).trim_end())
        .find(|line| !line.is_empty())?
        .replace(['*', '`'], "");
    let end = line.char_indices()
        .find(|(at, c)| matches!(c, '.' | '!' | '?') && line[at + 1..].chars().next().is_none_or(char::is_whitespace))
        .map_or(line.len(), |(at, _)| at + 1);
    label(&line[..end], TITLE_LIMIT)
}

/// O registro deste envio; quem despacha o grava junto com o texto que manda ao agente.
pub(crate) fn sent(task: &Task, filled: Option<Shown>, now: DateTime<Utc>) -> Sent {
    let input = &task.input;
    // Chave escrita à mão na tarefa. Antes do corte, que deixaria metade dela sem o formato que a denuncia.
    let clean = |text: &Option<String>, limit| text.as_deref().and_then(|text| label(&hangar_task_cards::scrub(text), limit));
    let shown = filled.unwrap_or_else(|| Shown {
        tag: None,
        text: hangar_task_cards::scrub(&input.prompt),
        step: clean(&input.card.step, STEP_LIMIT),
        title: clean(&input.card.title, TITLE_LIMIT),
    });
    let (source, schedule) = match &input.schedule {
        Schedule::Webhook(_) => ("webhook", None),
        schedule => ("schedule", serde_json::to_value(schedule).ok()),
    };
    let title = shown.title.or_else(|| first_sentence(&shown.text)).unwrap_or_else(|| input.name.clone());
    Sent {
        card: TaskCard {
            task_id: task.id.clone(),
            name: input.name.clone(),
            source: source.into(),
            schedule,
            step: shown.step,
            title,
            sent_at: now.timestamp_millis() as f64 / 1000.0,
        },
        tag: shown.tag,
        shown: shown.text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_without_a_field_is_the_first_sentence_of_the_request() {
        assert_eq!(first_sentence("\n## Checagem de `hora` em hora. Depois avise.").as_deref(), Some("Checagem de hora em hora."));
        assert_eq!(first_sentence("Abra https://hangar.dev.br/x e leia\nOutra linha").as_deref(), Some("Abra https://hangar.dev.br/x e leia"));
        assert_eq!(first_sentence(" \n ").as_deref(), None);
        assert_eq!(first_sentence(&"a".repeat(500)).unwrap().chars().count(), TITLE_LIMIT);
    }
}
