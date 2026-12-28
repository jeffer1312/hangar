//! A escolha das letras na última resposta e a resposta curta (`1A 2B`) que o composer recebe. Quais perguntas e
//! letras existem é do `hangar_api::lettered`, o mesmo que o servidor usa para marcar a sessão esperando a escolha.
use std::{collections::BTreeMap, ops::Range};

pub use hangar_api::lettered::{cuts, parse};

/// Letras escolhidas na última resposta de uma sessão e o texto que elas puseram no composer.
#[derive(Default)]
pub struct Picks {
    pub message: String,
    /// As letras de cada pergunta, em ordem alfabética (`AC`).
    pub picks: BTreeMap<Option<u8>, String>,
    pub composed: String,
}

pub fn compose(picks: &BTreeMap<Option<u8>, String>) -> String {
    picks.iter().map(|(number, letters)| match number { Some(n) => format!("{n}{letters}"), None => letters.clone() })
        .collect::<Vec<_>>().join(" ")
}

/// Marca a letra junto das outras da mesma pergunta, ou a desmarca quando já estava marcada.
pub fn toggle(picks: &mut BTreeMap<Option<u8>, String>, number: Option<u8>, letter: char) {
    let letters = picks.entry(number).or_default();
    match letters.find(letter) {
        Some(at) => { letters.remove(at); }
        None => letters.insert(letters.find(|c| c > letter).unwrap_or(letters.len()), letter),
    }
    if letters.is_empty() { picks.remove(&number); }
}

pub fn is_picked(picks: &BTreeMap<Option<u8>, String>, number: Option<u8>, letter: char) -> bool {
    picks.get(&number).is_some_and(|letters| letters.contains(letter))
}

/// Toda pergunta da resposta tem letra marcada: só então o "Enviar respostas" aparece.
pub fn all_picked(numbers: &[Option<u8>], picks: &BTreeMap<Option<u8>, String>) -> bool {
    !numbers.is_empty() && numbers.iter().all(|number| picks.contains_key(number))
}

/// O rascunho com as respostas de `next`: a pergunta que já tinha resposta em `previous` a troca onde ela estiver, e a
/// que ainda não tinha entra no fim, depois do que a pessoa escreveu.
pub fn merge(draft: &str, previous: &str, next: &str) -> String {
    let mut pending: Vec<&str> = next.split_whitespace().collect();
    let mut text = if draft.trim().is_empty() { String::new() } else { draft.to_owned() };
    for old in previous.split_whitespace() {
        let Some(found) = answer_at(&text, old) else { continue };
        let (head, tail) = (&text[..found.start], &text[found.end..]);
        // Troca só o trecho da resposta: as quebras de linha que a pessoa pôs em volta ficam.
        text = match pending.iter().position(|answer| question_of(answer) == question_of(old)) {
            Some(at) => format!("{head}{}{tail}", pending.remove(at)),
            None => join_around(head, tail),
        };
    }
    for answer in pending {
        if !text.chars().next_back().is_none_or(char::is_whitespace) { text.push(' '); }
        text.push_str(answer);
    }
    text
}

fn question_of(answer: &str) -> &str {
    &answer[..answer.len() - answer.trim_start_matches(|c: char| c.is_ascii_digit()).len()]
}

/// Onde está a resposta `answer` no rascunho, ou o que a pessoa deixou dela (`1AC` que virou `1A`).
fn answer_at(text: &str, answer: &str) -> Option<Range<usize>> {
    if let Some(at) = word_at(text, answer) { return Some(at..at + answer.len()); }
    let number = question_of(answer);
    if number.is_empty() { return None; }
    let left = text.split_whitespace().find(|word| question_of(word) == number
        && word.len() > number.len() && word[number.len()..].chars().all(|c| ('A'..='F').contains(&c)))?;
    word_at(text, left).map(|at| at..at + left.len())
}

/// Onde `word` aparece como palavra inteira: no fim do texto, onde o clique a põe, senão a primeira. Uma frase que
/// começa com "A" antes da resposta `A` não é tomada por ela.
fn word_at(text: &str, word: &str) -> Option<usize> {
    if word.is_empty() { return None; }
    let whole = |at: usize| text[..at].chars().next_back().is_none_or(char::is_whitespace)
        && text[at + word.len()..].chars().next().is_none_or(char::is_whitespace);
    let last = text.trim_end().strip_suffix(word).map(str::len).filter(|&at| whole(at));
    last.or_else(|| text.match_indices(word).map(|(at, _)| at).find(|&at| whole(at)))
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

    fn picks(items: &[(Option<u8>, &str)]) -> BTreeMap<Option<u8>, String> {
        items.iter().map(|(number, letters)| (*number, (*letters).to_owned())).collect()
    }

    #[test]
    fn compose_by_number_or_single() {
        assert_eq!(compose(&picks(&[(Some(1), "A"), (Some(2), "BC")])), "1A 2BC");
        assert_eq!(compose(&picks(&[(None, "B")])), "B");
        assert_eq!(compose(&BTreeMap::new()), "");
    }

    #[test]
    fn each_question_takes_several_letters() {
        let mut picks = BTreeMap::new();
        for (letter, expected) in [('C', "1C"), ('A', "1AC"), ('B', "1ABC"), ('A', "1BC"), ('B', "1C"), ('C', "")] {
            toggle(&mut picks, Some(1), letter);
            assert_eq!(compose(&picks), expected);
        }
        toggle(&mut picks, Some(2), 'B');
        assert!(is_picked(&picks, Some(2), 'B') && !is_picked(&picks, Some(2), 'A') && !is_picked(&picks, Some(1), 'B'));
    }

    #[test]
    fn all_picked_needs_a_letter_for_every_question() {
        assert!(!all_picked(&[Some(1), Some(2)], &picks(&[(Some(1), "AB")])));
        assert!(all_picked(&[Some(1), Some(2)], &picks(&[(Some(1), "A"), (Some(2), "B")])));
        assert!(all_picked(&[None], &picks(&[(None, "B")])));
        assert!(!all_picked(&[], &BTreeMap::new()));
    }
}
