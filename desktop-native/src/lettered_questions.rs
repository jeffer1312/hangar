//! Perguntas com opções em letras (`**A) …**`) na resposta do agente: quais perguntas e letras existem, e a resposta
//! curta (`1A 2B`) que o composer recebe. Os casos ficam em `packages/core` para o Expo ler os mesmos.
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LetteredQuestion {
    pub number: Option<u8>,
    pub letters: Vec<char>,
}

/// Letras escolhidas na última resposta de uma sessão e o texto que elas puseram no composer.
#[derive(Default)]
pub struct Picks {
    pub message: String,
    pub picks: BTreeMap<Option<u8>, char>,
    pub composed: String,
}

/// `N.`, `**N.` ou `**N)`, com N a partir de 1.
fn question_number(line: &str) -> Option<u8> {
    let (bold, rest) = match line.strip_prefix("**") { Some(rest) => (true, rest), None => (false, line) };
    let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let number = rest[..digits].parse::<u8>().ok().filter(|n| *n > 0)?;
    match rest[digits..].chars().next() {
        Some('.') => {}
        Some(')') if bold => {}
        _ => return None,
    }
    Some(number)
}

/// Opcional `- `, depois `**X)` com X de A a F.
fn option_letter(line: &str) -> Option<char> {
    let rest = line.strip_prefix("- ").unwrap_or(line).strip_prefix("**")?;
    let mut chars = rest.chars();
    let letter = chars.next().filter(|c| ('A'..='F').contains(c))?;
    (chars.next() == Some(')')).then_some(letter)
}

pub fn parse(markdown: &str) -> Vec<LetteredQuestion> {
    let mut groups: Vec<LetteredQuestion> = Vec::new();
    let mut fence: Option<&str> = None;
    for line in markdown.lines() {
        let line = line.trim_start();
        let marker = ["```", "~~~"].into_iter().find(|m| line.starts_with(m));
        match (fence, marker) {
            (None, Some(m)) => { fence = Some(m); continue; }
            (Some(open), Some(m)) if open == m => { fence = None; continue; }
            (Some(_), _) => continue,
            _ => {}
        }
        if let Some(number) = question_number(line) {
            groups.push(LetteredQuestion { number: Some(number), letters: Vec::new() });
        } else if let Some(letter) = option_letter(line) {
            if groups.is_empty() { groups.push(LetteredQuestion { number: None, letters: Vec::new() }); }
            if let Some(group) = groups.last_mut() { group.letters.push(letter); }
        }
    }
    // Só a sequência que começa em A conta; uma letra solta não é escolha.
    for group in &mut groups {
        let run = group.letters.iter().zip('A'..).take_while(|(l, want)| *l == want).count();
        group.letters.truncate(run);
    }
    groups.retain(|group| group.letters.len() >= 2);
    // Uma pergunta só não leva número: o número vinha de uma lista comum antes dela ("1. fiz X").
    if let [only] = groups.as_mut_slice() { only.number = None; }
    groups
}

pub fn compose(picks: &BTreeMap<Option<u8>, char>) -> String {
    picks.iter().map(|(number, letter)| match number { Some(n) => format!("{n}{letter}"), None => letter.to_string() })
        .collect::<Vec<_>>().join(" ")
}

/// O rascunho com `next` no começo: troca `previous` quando o rascunho ainda começa por ele, senão põe na frente
/// do que a pessoa escreveu.
pub fn merge(draft: &str, previous: &str, next: &str) -> String {
    let rest = match draft.strip_prefix(previous) {
        Some(rest) if !previous.is_empty() && (rest.is_empty() || rest.starts_with(char::is_whitespace)) => rest,
        _ => draft,
    }.trim_start();
    match (next.is_empty(), rest.is_empty()) {
        (true, _) => rest.to_owned(),
        (_, true) => next.to_owned(),
        _ => format!("{next} {rest}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn parse_matches_the_shared_cases() {
        let fixtures: Value = serde_json::from_str(include_str!("../../packages/core/src/letteredQuestions.fixtures.json")).unwrap();
        for case in fixtures["cases"].as_array().unwrap() {
            let expected: Vec<LetteredQuestion> = case["expected"].as_array().unwrap().iter().map(|q| LetteredQuestion {
                number: q["number"].as_u64().map(|n| n as u8),
                letters: q["letters"].as_array().unwrap().iter().map(|l| l.as_str().unwrap().chars().next().unwrap()).collect(),
            }).collect();
            assert_eq!(parse(case["text"].as_str().unwrap()), expected, "{}", case["name"]);
        }
    }

    #[test]
    fn compose_by_number_or_single() {
        assert_eq!(compose(&BTreeMap::from([(Some(1), 'A'), (Some(2), 'B')])), "1A 2B");
        assert_eq!(compose(&BTreeMap::from([(None, 'B')])), "B");
        assert_eq!(compose(&BTreeMap::new()), "");
    }

    #[test]
    fn merge_keeps_what_was_typed() {
        assert_eq!(merge("", "", "1A"), "1A");
        assert_eq!(merge("1A obs", "1A", "1A 2B"), "1A 2B obs");
        assert_eq!(merge("obs", "", "1A"), "1A obs");
        assert_eq!(merge("1A obs", "1A", ""), "obs");
        // A pessoa apagou o texto gerado e escreveu outro que só começa igual.
        assert_eq!(merge("Abacaxi", "A", "B"), "B Abacaxi");
    }
}
