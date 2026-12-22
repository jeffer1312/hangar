//! Perguntas com opções em letras (`**A) …**`, `**A — …**`, `**A.** …`, `- **A:** …`) na resposta do agente: quais
//! perguntas e letras existem, onde cada uma termina na fonte e se a resposta acaba esperando a escolha do dono. Os
//! casos ficam em `packages/core` para o Expo ler os mesmos; a escolha das letras na tela é do `desktop-native`.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LetteredQuestion {
    pub number: Option<u8>,
    pub letters: Vec<char>,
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
