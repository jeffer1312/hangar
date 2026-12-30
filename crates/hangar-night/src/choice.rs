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

/// Uma pergunta em letras com a recomendada dela.
#[derive(Clone, Debug, PartialEq)]
pub struct Picked {
    pub number: Option<u8>,
    pub letter: char,
    /// O texto da opção seguida.
    pub option: String,
    /// O trecho da resposta com a pergunta e as opções dela.
    pub source: String,
}

impl Picked {
    /// "2B", ou só "B" na pergunta sem número.
    pub fn reply(&self) -> String { self.number.map_or_else(|| self.letter.to_string(), |n| format!("{n}{}", self.letter)) }
}

/// A recomendada de cada pergunta em letras; `None` se alguma pergunta não tem exatamente uma em linha própria.
pub fn lettered(markdown: &str) -> Option<Vec<Picked>> {
    let (mut start, mut picked) = (0, Vec::new());
    for (end, question) in hangar_api::lettered::cuts(markdown) {
        let source = markdown.get(start..end)?;
        // A marca só vale na linha da opção: a frase solta depois da última ("eu iria de A (recomendada)") não é dela.
        let mut options: Vec<(char, String, String)> = Vec::new();
        for line in source.lines() {
            match hangar_api::lettered::option_letter(line.trim_start()) {
                Some(letter) if question.letters.contains(&letter) => options.push((letter, line.trim().to_owned(), line.trim().to_owned())),
                _ => if let Some((.., text)) = options.last_mut() { text.push(' '); text.push_str(line.trim()); },
            }
        }
        start = end;
        let (letter, _, text) = &options[pick(options.iter().map(|(_, line, _)| line.as_str()))?];
        picked.push(Picked { number: question.number, letter: *letter, source: source.to_owned(),
            option: text.replace("**", "").trim_start_matches(['-', '*', '+', ' ']).trim().to_owned() });
    }
    (!picked.is_empty()).then_some(picked)
}

/// A linha com que a sessão diz o que não fez porque só o dono libera.
pub const LEFT: &str = "Ficou para o dono:";
/// Como a linha cita a pergunta que não tinha recomendada.
pub const WHOLE: &str = "a pergunta";

#[derive(Clone, Debug, PartialEq)]
pub struct Left {
    /// As perguntas que a linha cita antes do travessão: o número, a letra da pergunta sem número ou `WHOLE`.
    pub about: Vec<String>,
    pub text: String,
}

/// O texto depois de `LEFT`, quando a linha é uma delas.
fn after_left(line: &str) -> Option<String> {
    let line = line.replace(['*', '`'], "");
    let line = line.trim_start_matches(['-', '+', '>', '#', ' ', '\t']);
    line.get(LEFT.len()..).filter(|_| line[..LEFT.len()].eq_ignore_ascii_case(LEFT)).map(|text| text.trim().to_owned())
}

/// A sessão encerrou dizendo o que ficou, mesmo que nada.
pub fn closed(markdown: &str) -> bool { markdown.lines().any(|line| after_left(line).is_some()) }

/// "2" e "2A" citam a 2; "A" sozinha cita a pergunta sem número.
fn cited(word: &str) -> Option<String> {
    let word = word.trim();
    let letter = |rest: &str| rest.len() == 1 && rest.starts_with(|c: char| ('A'..='F').contains(&c));
    let digits = word.len() - word.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    if digits > 0 { return (digits == word.len() || letter(&word[digits..])).then(|| word[..digits].to_owned()); }
    (letter(word) || word.to_lowercase() == WHOLE).then(|| if letter(word) { word.to_owned() } else { WHOLE.to_owned() })
}

/// "nada", "Nada, tudo publicado"; "nada além do merge" deixa algo.
fn nothing(text: &str) -> bool {
    let text = text.to_lowercase();
    let end = text.find(|c: char| !c.is_alphabetic()).unwrap_or(text.len());
    let rest = text[end..].trim_matches(|c: char| !c.is_alphanumeric());
    const BUT: [&str; 13] = ["além", "alem", "exceto", "salvo", "só", "apenas", "somente", "menos", "fora", "mas", "falta", "faltou", "ser"];
    let but = rest.split(|c: char| !c.is_alphabetic()).any(|word| BUT.contains(&word));
    match &text[..end] {
        "" => rest.is_empty(),
        "nada" => !but,
        "nenhum" | "nenhuma" => !but && (rest.is_empty() || rest.starts_with("pend")),
        _ => false,
    }
}

/// As linhas `LEFT` de uma resposta que deixam algo; a que vem vazia vale pelos itens da lista abaixo dela.
pub fn left(markdown: &str) -> Vec<Left> {
    let (mut texts, mut listing) = (Vec::new(), false);
    for line in markdown.lines() {
        let item = ["- ", "* ", "+ "].iter().find_map(|bullet| line.trim_start().strip_prefix(bullet));
        match (after_left(line), item) {
            (Some(text), _) => { listing = text.is_empty(); texts.push(text); }
            (None, Some(item)) if listing => texts.push(item.replace(['*', '`'], "").trim().to_owned()),
            _ => listing &= line.trim().is_empty(),
        }
    }
    texts.into_iter().filter(|text| !nothing(text)).map(|text| {
        let (head, rest) = text.split_once(['—', '–']).or_else(|| text.split_once(" - ")).unwrap_or((&text, ""));
        let about: Vec<String> = head.replace(" e ", ",").split(',').map_while(cited).collect();
        let rest = rest.trim();
        Left { text: if about.is_empty() || rest.is_empty() { text.clone() } else { rest.to_owned() }, about }
    }).collect()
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
        let picked = lettered(text).unwrap();
        assert_eq!(picked.iter().map(Picked::reply).collect::<Vec<_>>(), ["1A", "2B"]);
        assert!(picked[0].source.contains("Qual base?") && picked[1].source.contains("Abro o PR?") && !picked[1].source.contains("Qual base?"));
        assert_eq!(lettered(&text.replace("Sim (Recomendado)", "Sim")), None);
        assert_eq!(lettered("Terminei."), None);
        assert_eq!(lettered("- **A) Corrigir** — aqui\n- **B) Apagar** — do zero\nEu iria de A (recomendada).\n"), None);
    }

    #[test]
    fn the_line_left_for_the_owner_is_read_with_the_questions_it_names() {
        let read = |text: &str| left(text).into_iter().map(|left| (left.about.join(" "), left.text)).collect::<Vec<_>>();
        let one = |about: &str, text: &str| vec![(about.to_owned(), text.to_owned())];
        assert_eq!(read("Fiz a 1.\n\n**Ficou para o dono:** 2 — apagar a cópia"), one("2", "apagar a cópia"));
        assert_eq!(read("- `Ficou para o dono: 1A, 3 e 4`"), one("1 3 4", "1A, 3 e 4"));
        assert_eq!(read("Ficou para o dono: A — abrir a janela"), one("A", "abrir a janela"));
        assert_eq!(read("Ficou para o dono: a pergunta — é de produção"), one(WHOLE, "é de produção"));
        for text in ["731 MB de cópias", "2 pastas", "A tela nova", "nada além do merge do PR 12", "nada, falta você aprovar o mock", "Nenhuma pendência, só o merge", "nenhum teste rodou no iPhone"] {
            assert_eq!(read(&format!("Ficou para o dono: {text}")), one("", text));
        }
        let two = left("**Ficou para o dono:**\n\n- 2 — apagar a cópia\n- testar no celular\n\nAté amanhã.\n- outra lista");
        assert_eq!(two.iter().map(|left| left.text.as_str()).collect::<Vec<_>>(), ["apagar a cópia", "testar no celular"]);
        for text in ["Ficou para o dono: nada", "Ficou para o dono: nada, tudo publicado.", "Ficou para o dono: Nenhuma pendência", "Ficou para o dono:",
            "O que ficou para o dono: x", "Terminei."] { assert_eq!(read(text), [], "{text}"); }
        assert!(closed("Pronto.\n**Ficou para o dono:** nada") && !closed("Pronto."));
    }
}
