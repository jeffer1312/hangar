//! Perguntas com opções em letras (`**A) …**`, `**A — …**`, `**A.** …`, `- **A:** …`) na resposta do agente: quais perguntas e letras existem, e a resposta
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

/// `N.`, `**N.` ou `**N)`, com N a partir de 1, o resto da linha depois dele e se o negrito abriu antes do número.
fn question_number(line: &str) -> Option<(u8, &str, bool)> {
    let (bold, rest) = match line.strip_prefix("**") { Some(rest) => (true, rest), None => (false, line) };
    let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let number = rest[..digits].parse::<u8>().ok().filter(|n| *n > 0)?;
    match rest[digits..].chars().next() {
        Some('.') => {}
        Some(')') if bold => {}
        _ => return None,
    }
    Some((number, &rest[digits + 1..], bold))
}

/// Opcional `- `, `* ` ou `+ `, opcional `**`, depois X de A a F seguido de `)`, ou de `.`, `:`, travessão ou ` -`
/// com espaço depois (o negrito pode fechar antes ou depois do separador): muitos agentes escrevem a opção como item
/// de lista, sem negrito. Dois-pontos só em negrito: `A: oi` e `B: tudo bem?` em linhas seguidas são um diálogo.
fn option_letter(line: &str) -> Option<char> {
    let rest = ["- ", "* ", "+ "].into_iter().find_map(|bullet| line.strip_prefix(bullet)).unwrap_or(line);
    let (mut bold, rest) = match rest.strip_prefix("**") { Some(rest) => (true, rest), None => (false, rest) };
    let mut chars = rest.chars();
    let letter = chars.next().filter(|c| ('A'..='F').contains(c))?;
    let after = chars.as_str();
    if after.starts_with(')') { return Some(letter); }
    let unbolded = strip_bold(after);
    bold |= unbolded.len() < after.len();
    let after = unbolded;
    let spaced = after.trim_start_matches(char::is_whitespace);
    let colon = after.starts_with(':');
    let after = after.strip_prefix(['.', ':'])
        .or_else(|| spaced.strip_prefix(['—', '–']))
        .or_else(|| spaced.strip_prefix('-').filter(|_| after.starts_with(char::is_whitespace)))?;
    let unbolded = strip_bold(after);
    bold |= unbolded.len() < after.len();
    if colon && !bold { return None; }
    unbolded.chars().next().is_none_or(char::is_whitespace).then_some(letter)
}

/// A próxima linha com texto não é uma opção que recomeça as letras (`1. Prazo?` seguido de `- A) hoje` é pergunta).
fn continues_option(letters: &[char], next: Option<&str>) -> bool {
    match next.and_then(|line| option_letter(line.trim_start())) {
        None => true,
        Some(next) => letters.last().is_some_and(|last| next as u32 == *last as u32 + 1),
    }
}

fn strip_bold(text: &str) -> &str {
    text.strip_prefix("**").or_else(|| text.strip_prefix("__")).unwrap_or(text)
}

/// Letras escritas na própria linha da pergunta (`1. **Tema:** A) …; B) …`): só depois do rótulo (`:`, `?` ou o
/// negrito que fecha) e começando em A, para um relato numerado ("1. Testei A) e B)") não virar pergunta.
fn inline_letters(after_number: &str, bold: bool) -> Vec<char> {
    let closed_at_number = after_number.starts_with("**");
    let rest = after_number.strip_prefix("**").unwrap_or(after_number).trim_start();
    // O negrito aberto antes do número ("**1. Escolha** A) …") fecha no fim do rótulo.
    let close = if bold && !closed_at_number { rest.find("**").map(|at| at + 2) } else { rest.strip_prefix("**").and_then(|inner| inner.find("**")).map(|at| at + 4) };
    let Some(label_end) = [rest.find(':').map(|at| at + 1), rest.find('?').map(|at| at + 1), close].into_iter().flatten().min() else {
        return Vec::new();
    };
    let tail = &rest[label_end..];
    let mut letters = Vec::new();
    for (at, letter) in tail.char_indices().filter(|(_, c)| ('A'..='F').contains(c)) {
        let after = &tail[at + 1..];
        let Some(after) = after.strip_prefix(')') else { continue };
        if !after.strip_prefix("**").unwrap_or(after).chars().next().is_some_and(char::is_whitespace) { continue; }
        let before = &tail[..at];
        let before = before.strip_suffix("**").unwrap_or(before);
        if !before.chars().next_back().is_none_or(|c| c.is_whitespace() || [';', ',', '·', '—', '–'].contains(&c)) { continue; }
        // Entre uma opção e a seguinte vem separador de lista ou "ou"; "A) login e B) logout" é relato.
        let before = before.trim_end();
        let joined = before.ends_with([';', ',', '·', '—', '–'])
            || ["ou", "or"].into_iter().any(|word| before.strip_suffix(word).is_some_and(|rest| rest.is_empty() || rest.ends_with(char::is_whitespace)));
        if !letters.is_empty() && !joined { break; }
        letters.push(letter);
    }
    if letters.first() == Some(&'A') { letters } else { Vec::new() }
}

pub fn parse(markdown: &str) -> Vec<LetteredQuestion> {
    cuts(markdown).into_iter().map(|(_, question)| question).collect()
}

/// Cada pergunta com o fim do trecho dela na fonte: depois da última opção e das linhas que a continuam, até a
/// linha em branco ou a próxima pergunta. A conversa põe as letras ali, logo abaixo da pergunta.
pub fn cuts(markdown: &str) -> Vec<(usize, LetteredQuestion)> {
    let mut groups: Vec<LetteredQuestion> = Vec::new();
    // Fim de cada letra de cada grupo, e se a opção ainda continua nas linhas seguintes.
    let mut ends: Vec<Vec<usize>> = Vec::new();
    // Letras da linha da pergunta e o fim dela; valem só se a pergunta não tiver opção em linha própria.
    let mut inline: Vec<Option<(Vec<char>, usize)>> = Vec::new();
    let mut open = false;
    // Passos numerados ("1. Arraste…") logo abaixo da opção de uma pergunta única continuam a opção.
    let mut sublist = false;
    let mut fence: Option<&str> = None;
    // Recuo da última opção: a linha mais recuada que ela é um item dela ("  - A) detalhe"), não outra opção.
    let mut option_indent = 0;
    let mut at = 0;
    let mut lines = markdown.split_inclusive('\n');
    while let Some(raw) = lines.next() {
        let end = at + raw.len();
        at = end;
        let line = raw.trim_start();
        let indent = raw.len() - line.len();
        let marker = ["```", "~~~"].into_iter().find(|m| line.starts_with(m));
        match (fence, marker) {
            (None, Some(m)) => { fence = Some(m); continue; }
            (Some(open), Some(m)) if open == m => { fence = None; continue; }
            (Some(_), _) => { open = false; continue; }
            _ => {}
        }
        let mut question = question_number(line);
        // O passo continua a opção pelo mesmo caminho de qualquer linha que a continua.
        if let Some((number, _, _)) = question && open && (number == 1 || sublist)
            && groups.last().is_some_and(|g| g.number.is_none() && continues_option(&g.letters, lines.clone().find(|l| !l.trim().is_empty()))) {
            sublist = true;
            question = None;
        }
        if let Some((number, after_number, bold)) = question {
            groups.push(LetteredQuestion { number: Some(number), letters: Vec::new() });
            ends.push(Vec::new());
            let letters = inline_letters(after_number, bold);
            // A linha seguinte pode continuar a última opção escrita na linha da pergunta.
            open = !letters.is_empty();
            inline.push(open.then_some((letters, end)));
        } else if let Some(letter) = option_letter(line).filter(|_| ends.last().is_none_or(Vec::is_empty) || indent < option_indent + 2) {
            if groups.is_empty() { groups.push(LetteredQuestion { number: None, letters: Vec::new() }); ends.push(Vec::new()); inline.push(None); }
            sublist = false;
            if let (Some(group), Some(end_of)) = (groups.last_mut(), ends.last_mut()) { group.letters.push(letter); end_of.push(end); }
            option_indent = indent;
            open = true;
        } else if line.trim().is_empty() {
            open = false;
        } else if open {
            if let Some(last) = ends.last_mut().and_then(|e| e.last_mut()) { *last = end; }
            else if let Some(Some((_, own_end))) = inline.last_mut() { *own_end = end; }
        }
    }
    // Letras seguidas a partir da primeira, seja qual for (A-B, C-D); uma letra solta não é escolha.
    let mut out: Vec<(usize, LetteredQuestion)> = groups.into_iter().zip(ends).zip(inline).filter_map(|((mut group, mut ends), own)| {
        // As letras da linha da pergunta valem sozinhas ou quando as de baixo continuam a sequência delas.
        let joins = |own: &Vec<char>| own.last().is_some_and(|last| group.letters.first().is_none_or(|first| *first as u32 == *last as u32 + 1));
        if let Some((letters, end)) = own.filter(|(letters, _)| joins(letters)) {
            ends.splice(0..0, std::iter::repeat_n(end, letters.len()));
            group.letters.splice(0..0, letters);
        }
        let first = group.letters.first().copied().unwrap_or('A');
        let run = group.letters.iter().zip(first..).take_while(|(l, want)| *l == want).count();
        group.letters.truncate(run);
        (run >= 2).then(|| (ends[run - 1], group))
    }).collect();
    // Uma pergunta só não leva número: o número vinha de uma lista comum antes dela ("1. fiz X").
    if let [(_, only)] = out.as_mut_slice() { only.number = None; }
    out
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
    fn merge_matches_the_shared_cases() {
        let fixtures: Value = serde_json::from_str(include_str!("../../packages/core/src/letteredQuestions.fixtures.json")).unwrap();
        for case in fixtures["merges"].as_array().unwrap() {
            let field = |name: &str| case[name].as_str().unwrap();
            assert_eq!(merge(field("draft"), field("previous"), field("next")), field("expected"), "{}", field("name"));
        }
    }

    #[test]
    fn cuts_end_after_the_last_option_and_its_continuation() {
        let text = "1. Primeira?\n\n**A) Um** desc\n\n**B) Dois**\nsegue a B\n\n2. Segunda?\n**A) X**\n**B) Y**\nFim.";
        let ends: Vec<usize> = cuts(text).into_iter().map(|(end, _)| end).collect();
        assert_eq!(&text[..ends[0]], "1. Primeira?\n\n**A) Um** desc\n\n**B) Dois**\nsegue a B\n");
        assert_eq!(&text[ends[0]..ends[1]], "\n2. Segunda?\n**A) X**\n**B) Y**\nFim.");
    }

    #[test]
    fn inline_letters_take_the_line_that_continues_the_last_option() {
        let text = "1. Qual? A) manter; B) trocar\ncontinuação da opção B\n\nDepois.";
        let ends: Vec<usize> = cuts(text).into_iter().map(|(end, _)| end).collect();
        assert_eq!(&text[..ends[0]], "1. Qual? A) manter; B) trocar\ncontinuação da opção B\n");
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
