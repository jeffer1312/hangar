//! A escolha das letras na última resposta e a resposta curta (`1A 2B`) que o composer recebe. Quais perguntas e
//! letras existem é do `hangar_api::lettered`, o mesmo que o servidor usa para marcar a sessão esperando a escolha.
use std::{collections::{BTreeMap, BTreeSet}, ops::Range};

pub use hangar_api::lettered::{cuts, parse};

/// Letras escolhidas na última resposta de uma sessão e o que elas puseram no composer.
#[derive(Default)]
pub struct Picks {
    pub message: String,
    /// As letras de cada pergunta, em ordem alfabética (`AC`).
    pub picks: BTreeMap<Option<u8>, String>,
    composed: String,
    /// Onde ficou a resposta da pergunta sem número: a letra sozinha se confunde com uma palavra do comentário.
    at: Option<usize>,
    undone: Option<Undone>,
}

/// O rascunho de antes de a pergunta ficar sem letra: a próxima letra dela entra no mesmo lugar.
struct Undone {
    number: Option<u8>,
    text: String,
    draft: String,
    composed: String,
    at: Option<usize>,
}

impl Picks {
    /// Marca ou desmarca a letra e devolve o rascunho com a resposta.
    pub fn pick(&mut self, message: &str, number: Option<u8>, letter: char, draft: &str) -> String {
        // Resposta nova recomeça a escolha; o texto que a anterior pôs no composer segue conhecido, para ser trocado.
        if self.message != message {
            *self = Picks { message: message.to_owned(), composed: std::mem::take(&mut self.composed), at: self.at, ..Default::default() };
        }
        toggle(&mut self.picks, number, letter);
        let (draft, previous, near) = match self.undone.take().filter(|undone| undone.number == number && undone.text == draft) {
            Some(undone) => (undone.draft, undone.composed, undone.at),
            None => (draft.to_owned(), std::mem::take(&mut self.composed), self.at),
        };
        self.composed = compose(&self.picks);
        let (text, at) = merge(&draft, &previous, &self.composed, near);
        self.at = at;
        if !self.picks.contains_key(&number) {
            self.undone = Some(Undone { number, text: text.clone(), draft, composed: previous, at: near });
        }
        text
    }
}

pub fn compose(picks: &BTreeMap<Option<u8>, String>) -> String {
    picks.iter().map(|(number, letters)| match number { Some(n) => format!("{n}{letters}"), None => letters.clone() })
        .collect::<Vec<_>>().join(" ")
}

/// Marca a letra junto das outras da mesma pergunta, ou a desmarca quando já estava marcada.
fn toggle(picks: &mut BTreeMap<Option<u8>, String>, number: Option<u8>, letter: char) {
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
/// que ainda não tinha entra no fim, depois do que a pessoa escreveu. Devolve também onde ficou a resposta sem número.
fn merge(draft: &str, previous: &str, next: &str, near: Option<usize>) -> (String, Option<usize>) {
    let (before, after) = (answers_of(previous), answers_of(next));
    let mut text = if draft.trim().is_empty() { String::new() } else { draft.to_owned() };
    let mut placed = None;
    for number in before.keys().chain(after.keys()).copied().collect::<BTreeSet<_>>() {
        let answer = after.get(&number).copied();
        let found = before.get(&number).and_then(|old| answer_at(&text, old, near.unwrap_or(0)));
        let at = match (&found, answer) {
            // Troca só o trecho da resposta: as quebras de linha que a pessoa pôs em volta ficam.
            (Some(found), Some(answer)) => { text.replace_range(found.clone(), answer); found.start }
            (Some(found), None) => { text = join_around(&text[..found.start], &text[found.end..]); continue; }
            (None, Some(answer)) => {
                if !text.chars().next_back().is_none_or(char::is_whitespace) { text.push(' '); }
                text.push_str(answer);
                text.len() - answer.len()
            }
            (None, None) => continue,
        };
        if number.is_none() { placed = Some(at); }
    }
    (text, placed)
}

/// O número da pergunta e as letras de uma resposta (`2BC`).
fn split_answer(answer: &str) -> (&str, &str) {
    answer.split_at(answer.len() - answer.trim_start_matches(|c: char| c.is_ascii_digit()).len())
}

fn answers_of(composed: &str) -> BTreeMap<Option<u8>, &str> {
    composed.split_whitespace().map(|answer| (split_answer(answer).0.parse().ok(), answer)).collect()
}

/// Onde está a resposta `answer` no rascunho, ou o que a pessoa deixou dela (`1AC` que virou `1A`). Sem número, vale a
/// mais perto de `near`, e o que sobrou só no próprio lugar.
fn answer_at(text: &str, answer: &str, near: usize) -> Option<Range<usize>> {
    let edge = |c: char| c.is_whitespace() || ",.;:!?()…—–".contains(c);
    let mut from = 0;
    let words: Vec<(usize, &str)> = text.split_inclusive(edge).map(|piece| {
        let at = from;
        from += piece.len();
        (at, piece.trim_end_matches(edge))
    }).filter(|(_, word)| !word.is_empty()).collect();
    let (number, letters) = split_answer(answer);
    let left = |word: &str| word.strip_prefix(number).is_some_and(|word| {
        let mut rest = letters.chars();
        !word.is_empty() && word.chars().all(|c| rest.any(|letter| letter == c))
    });
    words.iter().filter(|(_, word)| *word == answer).min_by_key(|(at, _)| if number.is_empty() { at.abs_diff(near) } else { *at })
        .or_else(|| words.iter().find(|(at, word)| left(word) && (!number.is_empty() || *at == near)))
        .map(|(at, word)| *at..at + word.len())
}

fn join_around(head: &str, tail: &str) -> String {
    [head.trim_end(), tail.trim_start()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn taps_match_the_shared_cases() {
        let fixtures: Value = serde_json::from_str(include_str!("../../packages/core/src/letteredQuestions.fixtures.json")).unwrap();
        for case in fixtures["taps"].as_array().unwrap() {
            let (mut picks, mut text) = (Picks::default(), String::new());
            for step in case["steps"].as_array().unwrap() {
                let number = step["number"].as_u64().map(|n| n as u8);
                let letter = step["letter"].as_str().unwrap().chars().next().unwrap();
                text = picks.pick("m1", number, letter, step["draft"].as_str().unwrap_or(&text));
                assert_eq!(text, step["expected"].as_str().unwrap(), "{}", case["name"]);
            }
        }
    }

    #[test]
    fn a_new_reply_restarts_the_choice_and_replaces_the_old_answer() {
        let mut picks = Picks::default();
        assert_eq!(picks.pick("m1", None, 'A', ""), "A");
        assert_eq!(picks.pick("m2", None, 'B', "A"), "B");
        assert_eq!(compose(&picks.picks), "B");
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
