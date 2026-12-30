//! A escolha das letras na última resposta e a resposta curta (`1A 2B`) que o composer recebe. Quais perguntas e
//! letras existem é do `hangar_api::lettered`, o mesmo que o servidor usa para marcar a sessão esperando a escolha.
use std::{collections::BTreeMap, ops::Range, rc::Rc};

use hangar_api::lettered::{LetteredQuestion, Presentation, presentation};

pub use hangar_api::lettered::{cuts, parse};

/// O Markdown vive na mensagem preparada. Só a permissão de responder muda os grupos dela.
#[derive(Clone, Default)]
pub(crate) struct InlineCache {
    can_reply: Option<bool>,
    groups: Option<Rc<Vec<InlineGroup>>>,
}

impl InlineCache {
    pub(crate) fn groups(&mut self, markdown: &str, can_reply: bool) -> (Option<Rc<Vec<InlineGroup>>>, bool) {
        let changed = self.can_reply != Some(can_reply);
        if changed {
            self.groups = inline_groups(markdown, can_reply).map(Rc::new);
            self.can_reply = Some(can_reply);
        }
        (self.groups.clone(), changed)
    }
}

pub(crate) struct InlineGroup {
    pub markdown: Range<usize>,
    pub layout: Option<Presentation>,
    pub answer: Option<LetteredQuestion>,
}

/// As letras de cada pergunta, em ordem alfabética (`AC`); `None` = pergunta única, sem número.
pub type LetteredPicks = BTreeMap<Option<u8>, String>;

/// Letras escolhidas na última resposta de uma sessão e o que elas puseram no composer.
#[derive(Default)]
pub struct Picks {
    pub message: String,
    pub picks: LetteredPicks,
    /// Onde ficou a resposta da pergunta sem número: a letra sozinha se confunde com uma palavra do comentário.
    at: Option<usize>,
    undone: Option<Undone>,
}

/// O rascunho de antes de a pergunta ficar sem letra: a próxima letra dela entra no mesmo lugar.
struct Undone {
    number: Option<u8>,
    text: String,
    draft: String,
    picks: LetteredPicks,
    at: Option<usize>,
}

impl Picks {
    /// Marca ou desmarca a letra e leva a resposta ao rascunho. Devolve um texto por mudança, até o novo: quem acompanha
    /// os trechos ditados só enxerga uma por vez.
    pub fn pick(&mut self, message: &str, number: Option<u8>, letter: char, draft: &str) -> Vec<String> {
        let before = self.picks.clone();
        // Resposta nova recomeça a escolha; as letras que a anterior pôs no composer seguem conhecidas, para serem trocadas.
        if self.message != message { *self = Picks { message: message.to_owned(), at: self.at, ..Default::default() }; }
        toggle(&mut self.picks, number, letter);
        let undone = self.undone.take().filter(|undone| undone.number == number && undone.text == draft);
        let mut steps: Vec<String> = undone.iter().map(|undone| undone.draft.clone()).collect();
        let (draft, before, near) = match undone {
            Some(undone) => (undone.draft, undone.picks, undone.at),
            None => (draft.to_owned(), before, self.at),
        };
        self.at = merge(&draft, &before, &self.picks, near, &mut steps);
        if !self.picks.contains_key(&number) {
            self.undone = Some(Undone { number, text: steps.last().cloned().unwrap_or_default(), draft, picks: before, at: near });
        }
        steps
    }
}

/// O corte que recebe os botões é o mesmo com ou sem o desenho especial. No histórico só muda a leitura.
pub(crate) fn inline_groups(markdown: &str, can_reply: bool) -> Option<Vec<InlineGroup>> {
    if !can_reply {
        if !markdown.contains('?') || !markdown.contains(')') { return None; }
        // A definição de um link pode vir só depois da última pergunta.
        if markdown.contains("]:") && markdown.lines().any(|line| line.trim_start().starts_with('[') && line.contains("]:")) {
            return None;
        }
    }
    let mut groups = Vec::new();
    let mut from = 0;
    for (end, question) in cuts(markdown) {
        let layout = presentation(markdown, from, end, &question);
        let before = layout.as_ref().map_or(end, |q| q.prompt.start);
        groups.push(InlineGroup { markdown: from..before, layout, answer: can_reply.then_some(question) });
        from = end;
    }
    if groups.is_empty() || (!can_reply && groups.iter().all(|g| g.layout.is_none())) { return None; }
    if from < markdown.len() {
        groups.push(InlineGroup { markdown: from..markdown.len(), layout: None, answer: None });
    }
    Some(groups)
}

pub fn compose(picks: &LetteredPicks) -> String {
    picks.iter().map(|(number, letters)| answer_of(*number, letters)).collect::<Vec<_>>().join(" ")
}

fn answer_of(number: Option<u8>, letters: &str) -> String {
    match number { Some(n) => format!("{n}{letters}"), None => letters.to_owned() }
}

/// Marca a letra junto das outras da mesma pergunta, ou a desmarca quando já estava marcada.
fn toggle(picks: &mut LetteredPicks, number: Option<u8>, letter: char) {
    let letters = picks.entry(number).or_default();
    match letters.find(letter) {
        Some(at) => { letters.remove(at); }
        None => letters.insert(letters.find(|c| c > letter).unwrap_or(letters.len()), letter),
    }
    if letters.is_empty() { picks.remove(&number); }
}

pub fn is_picked(picks: &LetteredPicks, number: Option<u8>, letter: char) -> bool {
    picks.get(&number).is_some_and(|letters| letters.contains(letter))
}

/// Toda pergunta da resposta tem letra marcada: só então o "Enviar respostas" aparece.
pub fn all_picked(numbers: &[Option<u8>], picks: &LetteredPicks) -> bool {
    !numbers.is_empty() && numbers.iter().all(|number| picks.contains_key(number))
}

/// O rascunho com as letras de `after`: a pergunta que já tinha resposta em `before` a troca onde ela estiver, e a que
/// ainda não tinha entra no fim, depois do que a pessoa escreveu. Põe um texto por pergunta em `steps` e devolve onde
/// ficou a resposta sem número.
fn merge(draft: &str, before: &LetteredPicks, after: &LetteredPicks, near: Option<usize>, steps: &mut Vec<String>) -> Option<usize> {
    let mut text = if draft.trim().is_empty() { String::new() } else { draft.to_owned() };
    let mut placed = None;
    // As que saem vêm antes: a posição guardada da resposta sem número já conta com elas fora.
    for number in before.keys().filter(|number| !after.contains_key(number)).chain(after.keys()).copied() {
        let answer = after.get(&number).map(|letters| answer_of(number, letters));
        let found = before.get(&number).and_then(|letters| answer_at(&text, number, letters, near.unwrap_or(0)));
        let at = found.as_ref().map(|found| found.start);
        match (found, &answer) {
            // Troca só o trecho da resposta: as quebras de linha que a pessoa pôs em volta ficam.
            (Some(found), Some(answer)) => text.replace_range(found, answer),
            (Some(found), None) => text = join_around(&text[..found.start], &text[found.end..]),
            (None, Some(answer)) => {
                if !text.chars().next_back().is_none_or(char::is_whitespace) { text.push(' '); }
                text.push_str(answer);
            }
            (None, None) => {}
        }
        if let (None, Some(answer)) = (number, &answer) { placed = Some(at.unwrap_or(text.len() - answer.len())); }
        steps.push(text.clone());
    }
    placed
}

/// Onde está a resposta da pergunta no rascunho, ou como a pessoa a deixou (`1AC` que virou `1A` ou `1ABC`). Sem número,
/// vale a mais perto de `near`, e o que sobrou só no próprio lugar.
fn answer_at(text: &str, number: Option<u8>, letters: &str, near: usize) -> Option<Range<usize>> {
    let edge = |c: char| c.is_whitespace() || ",.;:!?()…—–".contains(c);
    let mut from = 0;
    let words: Vec<(usize, &str)> = text.split_inclusive(edge).map(|piece| {
        let at = from;
        from += piece.len();
        (at, piece.trim_end_matches(edge))
    }).filter(|(_, word)| !word.is_empty()).collect();
    let (answer, prefix) = (answer_of(number, letters), answer_of(number, ""));
    let left = |word: &str| word.strip_prefix(prefix.as_str()).is_some_and(|word| {
        let mut rest = if number.is_some() { "ABCDEF" } else { letters }.chars();
        !word.is_empty() && word.chars().all(|c| rest.any(|letter| letter == c))
    });
    words.iter().filter(|(_, word)| *word == answer).min_by_key(|(at, _)| if number.is_none() { at.abs_diff(near) } else { *at })
        .or_else(|| words.iter().find(|(at, word)| left(word) && (number.is_some() || *at == near)))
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
    fn prepared_questions_reuse_ranges_across_themes_but_drop_buttons_in_history() {
        use crate::appearance::{Appearance, with_test_appearance};
        let text = "🗺️ Onde?\nA) Aqui\nB) Ali\nC) Lá";
        let mut cache = InlineCache::default();
        let (active, changed) = cache.groups(text, true);
        assert!(changed);
        let mut active = active.unwrap();
        assert_eq!(active[0].answer.as_ref().unwrap().letters, ['A', 'B', 'C']);
        for theme in hangar_themes::builtin::all() {
            with_test_appearance(crate::themes::applied(theme, Appearance::default()), || {
                let (same, changed) = cache.groups(text, true);
                assert!(!changed && Rc::ptr_eq(&active, &same.unwrap()), "{}", theme.id);
                let (history, changed) = cache.groups(text, false);
                let history = history.unwrap();
                assert!(changed && history[0].layout.is_some() && history[0].answer.is_none(), "{}", theme.id);
                let (again, changed) = cache.groups(text, true);
                let again = again.unwrap();
                assert!(changed);
                assert_eq!(&text[again[0].layout.as_ref().unwrap().prompt.clone()], "🗺️ Onde?");
                assert_eq!(again[0].answer, active[0].answer);
                active = again;
            });
        }
    }

    #[test]
    fn only_an_active_answer_offers_buttons_even_when_the_question_is_styled() {
        let text = "Antes.\n\n1. Qual direção?\n- **A) Norte** (Recomendado) — Subir\n- **B) Sul**\n- **C) Leste**\n\nDepois.";
        let active = inline_groups(text, true).unwrap();
        assert_eq!(&text[active[0].markdown.clone()], "Antes.\n\n");
        assert_eq!(&text[active[1].markdown.clone()], "\nDepois.");
        let layout = active[0].layout.as_ref().unwrap();
        assert_eq!(&text[layout.prompt.clone()], "1. Qual direção?");
        assert_eq!(layout.options.len(), 3);
        let question = active[0].answer.as_ref().unwrap();
        assert_eq!(question.number, None);
        assert_eq!(question.letters, ['A', 'B', 'C']);
        assert_eq!(active.iter().filter(|part| part.answer.is_some()).count(), 1);
        let mut picks = Picks::default();
        let mut draft = "Vou a pé.".to_owned();
        for (letter, expected) in [('A', "Vou a pé. A"), ('C', "Vou a pé. AC"), ('A', "Vou a pé. C"), ('C', "Vou a pé.")] {
            draft = picks.pick("m", question.number, letter, &draft).pop().unwrap();
            assert_eq!(draft, expected);
            assert_eq!(all_picked(&[question.number], &picks.picks), expected != "Vou a pé.");
        }
        let history = inline_groups(text, false).unwrap();
        assert!(history[0].layout.is_some());
        assert!(history.iter().all(|part| part.answer.is_none()));
    }

    #[test]
    fn an_ambiguous_group_keeps_its_markdown_and_buttons_between_styled_questions() {
        let text = "1. Qual?\nA) X\nB) Y\n\n2. Qual? A) X; B) Y; C) Z\n\n3. Onde?\nA) Aqui\nB) Lá";
        let groups = inline_groups(text, true).unwrap();
        assert_eq!(groups.len(), 3);
        assert!(groups[0].layout.is_some() && groups[1].layout.is_none() && groups[2].layout.is_some());
        assert_eq!(&text[groups[1].markdown.clone()], "\n2. Qual? A) X; B) Y; C) Z\n");
        let questions: Vec<_> = groups.into_iter().filter_map(|part| part.answer).collect();
        assert_eq!(questions, parse(text));
        assert_eq!(questions[1].letters, ['A', 'B', 'C']);
        assert_eq!(questions[1].number, Some(2));
        let mut cache = InlineCache::default();
        let inline = "1. Qual? A) X; B) Y; C) Z";
        assert!(matches!(cache.groups(inline, false), (None, true)));
        assert!(matches!(cache.groups(inline, false), (None, false)));
        assert_eq!(cache.groups(inline, true).0.unwrap()[0].answer.as_ref().unwrap().letters, ['A', 'B', 'C']);
    }

    #[test]
    fn history_keeps_link_definitions_with_their_references_across_questions() {
        let text = "1. Onde?\nA) [Aqui][destino]\nB) Ali\n\n2. Como?\nA) Rápida\nB) Completa\nC) Manual\n\n[destino]: https://example.org";
        assert!(inline_groups(text, false).is_none());
        let active = inline_groups(text, true).unwrap();
        let questions: Vec<_> = active.into_iter().filter_map(|group| group.answer).collect();
        assert_eq!(questions.len(), 2);
        assert_eq!(questions[0].letters, ['A', 'B']);
        assert_eq!(questions[1].letters, ['A', 'B', 'C']);
    }

    #[test]
    fn taps_match_the_shared_cases() {
        let fixtures: Value = serde_json::from_str(include_str!("../../packages/core/src/letteredQuestions.fixtures.json")).unwrap();
        for case in fixtures["taps"].as_array().unwrap() {
            let (mut picks, mut text) = (Picks::default(), String::new());
            for step in case["steps"].as_array().unwrap() {
                let number = step["number"].as_u64().map(|n| n as u8);
                let letter = step["letter"].as_str().unwrap().chars().next().unwrap();
                text = picks.pick("m1", number, letter, step["draft"].as_str().unwrap_or(&text)).pop().unwrap();
                assert_eq!(text, step["expected"].as_str().unwrap(), "{}", case["name"]);
            }
        }
    }

    #[test]
    fn a_new_reply_restarts_the_choice_and_replaces_the_old_answer() {
        let mut picks = Picks::default();
        assert_eq!(picks.pick("m1", None, 'A', ""), ["A"]);
        assert_eq!(picks.pick("m2", None, 'B', "A"), ["B"]);
        assert_eq!(compose(&picks.picks), "B");
        picks.pick("m3", Some(1), 'A', "");
        picks.pick("m3", Some(2), 'B', "1A");
        assert_eq!(picks.pick("m4", None, 'A', "1A 2B").last().unwrap(), "A");
        assert_eq!(picks.pick("m4", None, 'B', "A ou A e pronto"), ["AB ou A e pronto"]);
    }

    #[test]
    fn a_tap_that_changes_two_answers_gives_one_text_per_change() {
        let mut picks = Picks::default();
        picks.pick("m1", Some(1), 'A', "");
        picks.pick("m1", Some(2), 'B', "1A");
        assert_eq!(picks.pick("m1", Some(1), 'C', "1A quero o azul"), ["1AC quero o azul", "1AC quero o azul 2B"]);
    }

    fn picks(items: &[(Option<u8>, &str)]) -> LetteredPicks {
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
