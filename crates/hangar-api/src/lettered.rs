//! Perguntas com opções em letras (`**A) …**`, `**A — …**`, `**A.** …`, `- **A:** …`) na resposta do agente: quais
//! perguntas e letras existem, onde cada uma termina na fonte e se a resposta acaba esperando a escolha do dono. Os
//! casos ficam em `packages/core` para o Expo ler os mesmos; a escolha das letras na tela é do `desktop-native`.

use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LetteredQuestion {
    pub number: Option<u8>,
    pub letters: Vec<char>,
}

/// Intervalos em bytes na mesma fonte de [`cuts`]. O enunciado mantém o número, mesmo na pergunta única.
pub struct Presentation {
    pub prompt: Range<usize>,
    pub options: Vec<OptionPresentation>,
}

pub struct OptionPresentation {
    pub letter: Range<usize>,
    pub title: Range<usize>,
    pub recommendation: Option<Range<usize>>,
    pub explanation: Range<usize>,
}

/// Linhas de texto comum depois da última pergunta que ainda contam como esperando a escolha: a partir de três, a
/// resposta segue em outro assunto (relato, plano) e as letras eram só uma lista.
const MAX_TRAILING: usize = 2;

/// A resposta termina pedindo que o dono escolha uma letra: a última pergunta com duas letras seguidas ou mais e,
/// depois dela, no máximo `MAX_TRAILING` linhas de texto comum. Quem usa isto não muda o estado da sessão.
pub fn awaits_reply(markdown: &str) -> bool {
    let Some(end) = cuts(markdown).into_iter().map(|(end, _)| end).max() else { return false };
    trailing(&markdown[end..]) <= MAX_TRAILING
}

/// Linhas com texto no fim da resposta, sem o que só acompanha a escolha: recomendação (`➡️`, "Recomendo"), a
/// pergunta que fecha, bloco de código (rascunho de mensagem) e a seção de fontes com os links dela.
fn trailing(tail: &str) -> usize {
    let (mut fence, mut sources, mut count): (Option<&str>, bool, usize) = (None, false, 0);
    for raw in tail.lines() {
        let line = raw.trim();
        let marker = ["```", "~~~"].into_iter().find(|m| line.starts_with(m));
        match (fence, marker) {
            (None, Some(m)) => { fence = Some(m); sources = false; continue; }
            (Some(open), Some(m)) if open == m => { fence = None; continue; }
            (Some(_), _) => continue,
            _ => {}
        }
        if line.is_empty() { continue; }
        if sources_heading(line) { sources = true; continue; }
        if sources && (listed(line) || line.contains("http")) { continue; }
        sources = false;
        let lower = line.to_lowercase();
        if line.contains('\u{27a1}') || lower.contains("recomend") || lower.contains("recommend") { continue; }
        if line.trim_end_matches(|c: char| c.is_whitespace() || c == '*' || c == ':').ends_with('?') { continue; }
        count += 1;
    }
    count
}

/// "Fontes:" ou "Sources:", também como título ou em negrito.
fn sources_heading(line: &str) -> bool {
    let line = line.trim_start_matches(['#', '*', '_', ' ']).to_lowercase();
    ["fontes", "sources"].into_iter().any(|word| line.strip_prefix(word)
        .is_some_and(|rest| { let rest = rest.trim_start_matches(['*', '_', ' ']); rest.is_empty() || rest.starts_with(':') }))
}

/// Item de lista (`-`, `*`, `+`, `1.`) ou linha com link do markdown.
fn listed(line: &str) -> bool {
    let digits = line.len() - line.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    ["- ", "* ", "+ "].into_iter().any(|bullet| line.starts_with(bullet))
        || (digits > 0 && line[digits..].starts_with(['.', ')'])) || line.contains("](")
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
pub fn option_letter(line: &str) -> Option<char> {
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

/// Só para desenho. Quando não dá para separar os trechos com segurança, os botões ainda são os de [`cuts`].
pub fn presentation(markdown: &str, from: usize, end: usize, question: &LetteredQuestion) -> Option<Presentation> {
    let mut prompt = None;
    let mut starts = Vec::new();
    let mut at = from;
    for raw in markdown.get(from..end)?.split_inclusive('\n') {
        at += raw.len();
        let line = raw.trim();
        if line.is_empty() { continue; }
        // Código que atravessa linhas e links por referência precisam do Markdown inteiro.
        if raw.starts_with("    ") || raw.trim_start_matches(' ').starts_with('\t')
            || line.contains("``") || line.starts_with("~~~") || line.matches('`').count() % 2 != 0
            || line.matches("**").count() % 2 != 0 || !complete_links(line) {
            return None;
        }
        let start = at - raw.trim_start().len();
        if let Some(letter) = option_letter(line) {
            if question.letters.get(starts.len()) != Some(&letter) { return None; }
            starts.push(start);
        } else if starts.is_empty() {
            prompt = Some(start..start + line.len());
        }
    }
    if starts.is_empty() || starts.len() != question.letters.len() { return None; }
    let prompt = prompt?;
    let label = &markdown[prompt.clone()];
    if !label.strip_suffix("**").unwrap_or(label).ends_with('?')
        || (question.number.is_some() && question_number(label).map(|q| q.0) != question.number) {
        return None;
    }
    starts.push(end);
    let options = starts.windows(2).map(|pair| option_presentation(markdown, pair[0], pair[1])).collect::<Option<_>>()?;
    Some(Presentation { prompt, options })
}

fn option_presentation(markdown: &str, start: usize, end: usize) -> Option<OptionPresentation> {
    let source = markdown[start..end].trim_end();
    let first = source.lines().next()?.trim_end();
    let line = ["- ", "* ", "+ "].into_iter().find_map(|b| first.strip_prefix(b)).unwrap_or(first);
    let outer = line.starts_with("**");
    let line = line.strip_prefix("**").unwrap_or(line);
    let letter = start + first.len() - line.len();
    // A letra já foi conferida por option_letter.
    let rest = line.get(1..)?.strip_prefix(')')?;
    if !rest.starts_with([' ', '\t']) { return None; }
    let body = rest.trim_start();
    let bold = outer || body.starts_with("**");
    let body = if outer { body } else { body.strip_prefix("**").unwrap_or(body) };
    let title_start = start + first.len() - body.len();
    // O hífen também pode ser uma subtração. Nesse caso, deixe a opção como veio.
    if body.contains(" - ") { return None; }
    let (label, rest) = if bold {
        body.split_once("**")?
    } else {
        let split = [" — ", " – "].into_iter().filter_map(|dash| body.find(dash)).min().unwrap_or(body.len());
        body.split_at(split)
    };
    let label = label.trim_end();
    let last = label.split_whitespace().next_back()?;
    let mut rest = rest.trim_start();
    let outside = rest.split_whitespace().next().and_then(recommendation_tag);
    let (title, recommendation) = if let Some(tag) = recommendation_tag(last) {
        if outside.is_some() { return None; }
        let close = title_start + label.len() - 1;
        (label[..label.len() - last.len()].trim_end(), Some(close - tag.len()..close))
    } else if let Some(tag) = outside {
        let open = start + first.len() - rest.len() + 1;
        rest = rest[tag.len() + 2..].trim_start();
        (label, Some(open..open + tag.len()))
    } else {
        (label, None)
    };
    // Um separador dentro do código ou de um link não encerra o título.
    if title.is_empty() || title.contains("**") || title.matches('`').count() % 2 != 0 || !complete_links(title) {
        return None;
    }
    if let Some(after) = rest.strip_prefix(['—', '–']).filter(|s| s.starts_with(char::is_whitespace)) {
        rest = after.trim_start();
    }
    let finish = start + source.len();
    let explanation = source[first.len() - rest.len()..].trim_start();
    // Dar um título ao trecho não pode deixar a ênfase aberta de um lado e fechada do outro.
    if ['*', '_', '~'].into_iter().any(|m| title.contains(m) && explanation.contains(m)) { return None; }
    Some(OptionPresentation {
        letter: letter..letter + 1, title: title_start..title_start + title.len(), recommendation,
        explanation: finish - explanation.len()..finish,
    })
}

fn complete_links(text: &str) -> bool {
    !text.contains(['[', ']']) || (text.matches('[').count() == text.matches(']').count()
        && text.match_indices(']').all(|(i, _)| text[i + 1..].starts_with('('))
        && text.rsplit_once("](").is_some_and(|(_, target)| target.contains(')')))
}

fn recommendation_tag(word: &str) -> Option<&str> {
    let tag = word.strip_prefix('(')?.strip_suffix(')')?;
    ["recomendado", "recomendada", "recommended"].into_iter().any(|name| tag.eq_ignore_ascii_case(name)).then_some(tag)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn parse_matches_the_shared_cases() {
        let fixtures: Value = serde_json::from_str(include_str!("../../../packages/core/src/letteredQuestions.fixtures.json")).unwrap();
        for case in fixtures["cases"].as_array().unwrap() {
            let expected: Vec<LetteredQuestion> = case["expected"].as_array().unwrap().iter().map(|q| LetteredQuestion {
                number: q["number"].as_u64().map(|n| n as u8),
                letters: q["letters"].as_array().unwrap().iter().map(|l| l.as_str().unwrap().chars().next().unwrap()).collect(),
            }).collect();
            assert_eq!(parse(case["text"].as_str().unwrap()), expected, "{}", case["name"]);
        }
    }

    #[test]
    fn presentation_slices_the_same_source_as_the_phone() {
        let fixtures: Value = serde_json::from_str(include_str!("../../../packages/core/src/letteredQuestions.fixtures.json")).unwrap();
        for case in fixtures["cases"].as_array().unwrap() {
            let Some(expected) = case.get("presentation") else { continue; };
            let text = case["text"].as_str().unwrap();
            let mut from = 0;
            let mut groups = Vec::new();
            for (end, question) in cuts(text) {
                let group = presentation(text, from, end, &question).map(|layout| {
                    let options: Vec<_> = layout.options.into_iter().map(|o| serde_json::json!([
                        &text[o.letter], &text[o.title], o.recommendation.map(|r| &text[r]), &text[o.explanation]
                    ])).collect();
                    serde_json::json!({ "prompt": &text[layout.prompt], "options": options })
                });
                groups.push(group.unwrap_or(Value::Null));
                from = end;
            }
            assert_eq!(&Value::Array(groups), expected, "{}", case["name"]);
            assert_eq!(&text[from..], case["tail"].as_str().unwrap(), "{}", case["name"]);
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

    const OPTIONS: &str = "Como sigo?\n\n- **A) Corrigir agora** — mexe só no parser\n- **B) Abrir tarefa** — fica para depois\n";

    #[test]
    fn up_to_two_plain_lines_after_the_options_still_wait() {
        assert!(awaits_reply(OPTIONS));
        assert!(awaits_reply(&format!("{OPTIONS}\nO teste já passou.")));
        assert!(awaits_reply(&format!("{OPTIONS}\nO teste já passou.\nNão mexi em mais nada.")));
        assert!(!awaits_reply(&format!("{OPTIONS}\nO teste já passou.\nNão mexi em mais nada.\nO CI roda no push.")));
    }

    #[test]
    fn recommendation_and_the_closing_question_do_not_count() {
        let text = format!("{OPTIONS}\nO teste já passou.\nNão mexi em mais nada.\n\n➡️ B é o caminho mais curto.\nRecomendo a A.\n**Qual prefere?**\n");
        assert!(awaits_reply(&text));
        assert!(awaits_reply(&format!("{OPTIONS}\nUm.\nDois.\nRecommendation: A")));
        assert!(awaits_reply(&format!("{OPTIONS}\nUm.\nDois.\nRECOMENDAÇÃO: A")));
        assert!(awaits_reply(&format!("{OPTIONS}\nUm.\nDois.\nFaço assim? :")));
    }

    #[test]
    fn a_sources_section_does_not_count() {
        let text = format!("{OPTIONS}\nFontes:\n- [Docs do serde](https://serde.rs)\n- [Issue 42](https://github.com/x/y/issues/42)\n\
            - https://example.com/a\n- [RFC](https://www.rfc-editor.org/rfc/rfc9110)\n");
        assert!(awaits_reply(&text));
        assert!(awaits_reply(&format!("{OPTIONS}\n**Sources:**\n1. [a](https://a.dev)\n2. [b](https://b.dev)\n3. https://c.dev\n4. [d](https://d.dev)")));
        // A seção acaba na primeira linha que não é link nem item: o texto depois dela conta.
        assert!(!awaits_reply(&format!("{OPTIONS}\nFontes:\n- [a](https://a.dev)\nUm.\nDois.\nTrês.")));
    }

    #[test]
    fn a_draft_in_a_code_block_does_not_count() {
        let text = format!("{OPTIONS}\nRascunho da mensagem:\n\n```\noi, tudo bem?\nsegue o ajuste\nqualquer coisa me chama\nvaleu\n```\n");
        assert!(awaits_reply(&text));
    }

    #[test]
    fn a_lettered_plan_followed_by_prose_is_not_a_question() {
        let text = "Plano de execução:\n\n- **A) Lote A** — migra a lista\n- **B) Lote B** — migra o chat\n- **C) Lote C** — testes\n\
            - **D) Lote D** — novidade\n\nComeço pelo lote A agora.\nDepois sigo para o B.\nO C depende do B.\nO D fecha o trabalho.\n";
        assert_eq!(parse(text).len(), 1, "as letras são achadas; o que decide é o texto depois delas");
        assert!(!awaits_reply(text));
    }

    #[test]
    fn text_without_letters_does_not_wait() {
        assert!(!awaits_reply("Pronto, corrigi o parser e o teste passou."));
        assert!(!awaits_reply("Só uma opção:\n\n**A) Seguir**\n"));
        assert!(!awaits_reply(""));
    }

    #[test]
    fn the_last_question_decides_when_there_are_several() {
        let text = "1. Primeira?\n**A) X**\n**B) Y**\n\nUm.\nDois.\nTrês.\n\n2. Segunda?\n**A) X**\n**B) Y**\n";
        assert!(awaits_reply(text));
    }
}
