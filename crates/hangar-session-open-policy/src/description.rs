//! Descrição da sessão: o texto curto que o cabeçalho do chat mostra sob o nome. Quem escreve (dono,
//! agente pelo MCP ou `hangar-send`, CLI externa) manda texto livre; o registro guarda uma linha só.

/// Teto em caracteres Unicode, contado depois de normalizar.
pub const DESCRIPTION_MAX_CHARS: usize = 160;

/// O texto passou do teto depois de normalizado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DescriptionTooLong;

/// Uma linha só: sem espaço nas pontas e cada sequência de espaços (quebra de linha incluída) vira um
/// espaço. Vazia apaga (`None`); acima do teto é recusa, nunca corte calado do que alguém escreveu.
pub fn normalize_description(text: &str) -> Result<Option<String>, DescriptionTooLong> {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() { return Ok(None); }
    if line.chars().count() > DESCRIPTION_MAX_CHARS { return Err(DescriptionTooLong); }
    Ok(Some(line))
}

/// A sugestão do modelo cabe no teto: normalizada e, se passar, cortada na última palavra inteira
/// (a pessoa ainda aceita ou não; a rota recusaria o texto longo na hora de aplicar).
pub fn fit_description_suggestion(text: &str) -> Option<String> {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() { return None; }
    if line.chars().count() <= DESCRIPTION_MAX_CHARS { return Some(line); }
    let cut: String = line.chars().take(DESCRIPTION_MAX_CHARS).collect();
    let kept = match cut.rfind(' ') { Some(at) if at > 0 => &cut[..at], _ => cut.as_str() };
    Some(kept.trim_end_matches([',', ';', ':', '-', ' ']).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_becomes_one_trimmed_line() {
        assert_eq!(normalize_description("  Tela de login \n\n  do  app\t"), Ok(Some("Tela de login do app".into())));
        assert_eq!(normalize_description("a\r\nb\u{a0}c"), Ok(Some("a b c".into())), "quebra e espaço sem quebra viram um espaço");
    }

    #[test]
    fn empty_after_normalizing_clears() {
        for text in ["", "   ", "\n\t \r\n"] { assert_eq!(normalize_description(text), Ok(None), "{text:?}"); }
    }

    #[test]
    fn the_limit_counts_unicode_chars_after_normalizing() {
        let at_limit = "é".repeat(DESCRIPTION_MAX_CHARS);
        assert_eq!(normalize_description(&at_limit), Ok(Some(at_limit.clone())), "160 caracteres de 2 bytes cabem");
        assert_eq!(normalize_description(&format!("{at_limit}x")), Err(DescriptionTooLong));
        let spaced = format!("   {}   ", "a  ".repeat(80));
        assert!(normalize_description(&spaced).unwrap().is_some_and(|d| d.chars().count() == 159), "os espaços repetidos não contam");
    }

    #[test]
    fn a_long_suggestion_is_cut_at_a_whole_word() {
        assert_eq!(fit_description_suggestion("  Ajusta\n o login  "), Some("Ajusta o login".into()));
        assert_eq!(fit_description_suggestion(" \n "), None);
        let long = "palavra ".repeat(40);
        let fitted = fit_description_suggestion(&long).unwrap();
        assert!(fitted.chars().count() <= DESCRIPTION_MAX_CHARS && fitted.ends_with("palavra"), "{fitted}");
        assert_eq!(normalize_description(&fitted), Ok(Some(fitted.clone())), "a sugestão cortada passa na rota");
        let one_word = "x".repeat(300);
        assert_eq!(fit_description_suggestion(&one_word).map(|s| s.chars().count()), Some(DESCRIPTION_MAX_CHARS));
    }
}
