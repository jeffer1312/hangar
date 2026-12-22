//! Qual opção é a recomendada. O agente só diz isso no rótulo: "Todas (Recomendado)".

/// O rótulo leva a marca de recomendada.
pub fn marked(label: &str) -> bool {
    let label = label.to_lowercase();
    ["(recomendad", "[recomendad", "(recommended", "[recommended"].iter().any(|mark| label.contains(mark))
}

/// O índice da única opção marcada; nenhuma ou mais de uma não decide.
pub fn pick<'a>(labels: impl IntoIterator<Item = &'a str>) -> Option<usize> {
    let mut found = labels.into_iter().enumerate().filter(|(_, label)| marked(label));
    let (index, _) = found.next()?;
    found.next().is_none().then_some(index)
}

/// A resposta às perguntas em letras ("1A 2B"), com o texto de cada opção seguida; `None` se alguma pergunta não tem
/// exatamente uma recomendada em linha própria.
pub fn lettered(markdown: &str) -> Option<(String, Vec<String>)> {
    let cuts = hangar_api::lettered::cuts(markdown);
    let (mut start, mut reply, mut chosen) = (0, Vec::new(), Vec::new());
    for (end, question) in &cuts {
        // A marca só vale na linha da opção: a frase solta depois da última ("eu iria de A (recomendada)") não é dela.
        let mut options: Vec<(char, String, String)> = Vec::new();
        for line in markdown.get(start..*end)?.lines() {
            match hangar_api::lettered::option_letter(line.trim_start()) {
                Some(letter) if question.letters.contains(&letter) => options.push((letter, line.trim().to_owned(), line.trim().to_owned())),
                _ => if let Some((.., text)) = options.last_mut() { text.push(' '); text.push_str(line.trim()); },
            }
        }
        start = *end;
        let (letter, _, text) = &options[pick(options.iter().map(|(_, line, _)| line.as_str()))?];
        reply.push(question.number.map_or_else(|| letter.to_string(), |n| format!("{n}{letter}")));
        chosen.push(text.replace("**", "").trim_start_matches(['-', '*', '+', ' ']).trim().to_owned());
    }
    (!reply.is_empty()).then(|| (reply.join(" "), chosen))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_marked_option_decides() {
        assert_eq!(pick(["Todas (Recomendado)", "Nenhuma"]), Some(0));
        assert_eq!(pick(["No", "Yes (Recommended)"]), Some(1));
        assert_eq!(pick(["Sim", "Não recomendado"]), None);
        assert_eq!(pick(["A (Recomendado)", "B (Recomendado)"]), None);
    }

    #[test]
    fn lettered_questions_answer_only_when_every_one_has_a_recommendation() {
        let text = "1. Qual base?\n\n- **A) main (Recomendado)** — segue\n- **B) dev** — troca\n\n2. Abro o PR?\n\n- **A) Não** — espera\n- **B) Sim (Recomendado)** — abre\n";
        assert_eq!(lettered(text).map(|(reply, _)| reply), Some("1A 2B".into()));
        assert_eq!(lettered(&text.replace("Sim (Recomendado)", "Sim")), None);
        assert_eq!(lettered("Terminei."), None);
        assert_eq!(lettered("- **A) Corrigir** — aqui\n- **B) Apagar** — do zero\nEu iria de A (recomendada).\n"), None);
    }
}
