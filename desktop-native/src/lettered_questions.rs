//! A escolha das letras na última resposta e a resposta curta (`1A 2B`) que o composer recebe. Quais perguntas e
//! letras existem é do `hangar_api::lettered`, o mesmo que o servidor usa para marcar a sessão esperando a escolha.
use std::collections::BTreeMap;

pub use hangar_api::lettered::{cuts, parse};

/// Letras escolhidas na última resposta de uma sessão e o texto que elas puseram no composer.
#[derive(Default)]
pub struct Picks {
    pub message: String,
    pub picks: BTreeMap<Option<u8>, char>,
    pub composed: String,
}

pub fn compose(picks: &BTreeMap<Option<u8>, char>) -> String {
    picks.iter().map(|(number, letter)| match number { Some(n) => format!("{n}{letter}"), None => letter.to_string() })
        .collect::<Vec<_>>().join(" ")
}

/// Toda pergunta da resposta tem letra marcada: só então o "Enviar respostas" aparece.
pub fn all_picked(numbers: &[Option<u8>], picks: &BTreeMap<Option<u8>, char>) -> bool {
    !numbers.is_empty() && numbers.iter().all(|number| picks.contains_key(number))
}

/// O rascunho com `next`: troca `previous` onde ele estiver como palavra inteira, senão põe `next` na frente do
/// que a pessoa escreveu.
pub fn merge(draft: &str, previous: &str, next: &str) -> String {
    // A resposta anterior é trocada onde estiver, mesmo que a pessoa tenha escrito antes dela: duas respostas para a
    // mesma pergunta no rascunho se contradizem.
    let found = word_at(draft, previous);
    // Troca só o trecho da resposta: as quebras de linha que a pessoa pôs em volta ficam.
    if let Some(at) = found && !next.is_empty() { return format!("{}{next}{}", &draft[..at], &draft[at + previous.len()..]); }
    if let Some(at) = found.filter(|&at| at > 0) { return join_around(&draft[..at], &draft[at + previous.len()..]); }
    let mut rest = if found.is_some() { &draft[previous.len()..] } else { draft }.to_owned();
    // A pessoa apagou parte da resposta: o que sobrou dela sai, senão a mesma pergunta ficaria com duas letras.
    if found.is_none() {
        for piece in previous.split(' ') {
            if let Some(at) = word_at(&rest, piece) { rest = join_around(&rest[..at], &rest[at + piece.len()..]); }
        }
    }
    let rest = rest.trim_start();
    match (next.is_empty(), rest.is_empty()) {
        (true, _) => rest.to_owned(),
        (_, true) => next.to_owned(),
        _ => format!("{next} {rest}"),
    }
}

/// Onde `word` aparece como palavra inteira.
fn word_at(text: &str, word: &str) -> Option<usize> {
    if word.is_empty() { return None; }
    text.match_indices(word).map(|(at, _)| at).find(|&at| {
        let end = at + word.len();
        text[..at].chars().next_back().is_none_or(char::is_whitespace) && text[end..].chars().next().is_none_or(char::is_whitespace)
    })
}

fn join_around(head: &str, tail: &str) -> String {
    [head.trim_end(), tail.trim_start()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn merge_matches_the_shared_cases() {
        let fixtures: Value = serde_json::from_str(include_str!("../../packages/core/src/letteredQuestions.fixtures.json")).unwrap();
        for case in fixtures["merges"].as_array().unwrap() {
            let field = |name: &str| case[name].as_str().unwrap();
            assert_eq!(merge(field("draft"), field("previous"), field("next")), field("expected"), "{}", field("name"));
        }
    }

    #[test]
    fn compose_by_number_or_single() {
        assert_eq!(compose(&BTreeMap::from([(Some(1), 'A'), (Some(2), 'B')])), "1A 2B");
        assert_eq!(compose(&BTreeMap::from([(None, 'B')])), "B");
        assert_eq!(compose(&BTreeMap::new()), "");
    }

    #[test]
    fn all_picked_needs_a_letter_for_every_question() {
        let picks = BTreeMap::from([(Some(1), 'A')]);
        assert!(!all_picked(&[Some(1), Some(2)], &picks));
        assert!(all_picked(&[Some(1), Some(2)], &BTreeMap::from([(Some(1), 'A'), (Some(2), 'B')])));
        assert!(all_picked(&[None], &BTreeMap::from([(None, 'B')])));
        assert!(!all_picked(&[], &BTreeMap::new()));
    }

    #[test]
    fn merge_keeps_what_was_typed() {
        assert_eq!(merge("", "", "1A"), "1A");
        assert_eq!(merge("1A obs", "1A", "1A 2B"), "1A 2B obs");
        assert_eq!(merge("obs", "", "1A"), "1A obs");
        assert_eq!(merge("1A obs", "1A", ""), "obs");
        // A pessoa apagou o texto gerado e escreveu outro que só começa igual.
        assert_eq!(merge("Abacaxi", "A", "B"), "B Abacaxi");
        assert_eq!(merge("Nota: 1A", "1A", "1B"), "Nota: 1B", "a resposta que a pessoa empurrou para depois é trocada no lugar");
        assert_eq!(merge("Nota: 1A fim", "1A", ""), "Nota: fim");
    }
}
