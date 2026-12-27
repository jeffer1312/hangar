//! Versão do Codex de onde saiu o recorte do schema guardado (`schema/<versão>.json`). Não é
//! comparada com o Codex instalado: quem confere o Codex novo é o workflow semanal `codex-schema`.
#[macro_export]
#[doc(hidden)]
macro_rules! checked_version { () => { "0.170.0" } }

pub const CHECKED:&str = checked_version!();

/// A versão como o npm e a tela aceitam (`X.Y.Z` e um sufixo de pré-lançamento), comparável sem o sufixo.
pub fn version(text: &str) -> Option<[u64; 3]> {
    let text = text.trim();
    let (core, suffix) = text.split_once('-').map_or((text, None), |(core, suffix)| (core, Some(suffix)));
    if suffix.is_some_and(|s| s.is_empty() || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.')) {
        return None;
    }
    let parts: Vec<&str> = core.split('.').collect();
    let [a, b, c] = parts.as_slice() else { return None };
    let number = |part: &str| (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())).then(|| part.parse::<u64>().ok()).flatten();
    Some([number(a)?, number(b)?, number(c)?])
}

/// A versão do `codex --version`: a primeira palavra com forma de versão. A última pode ser a de um
/// aviso de atualização impresso depois (`0.170.0 → 0.171.0`), que não é a instalada.
pub fn cli_version(text: &str) -> Option<String> {
    text.split_whitespace().find(|word| version(word).is_some()).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_published_format_is_a_version() {
        assert_eq!(version("0.161.0"), Some([0, 161, 0]));
        assert_eq!(version(" 0.161.0-alpha.2 \n"), Some([0, 161, 0]), "o sufixo não conta na comparação");
        for bad in ["", "0.161", "0.161.0.1", "v0.161.0", "0.161.0-", "0.161.0-a b", "0.161.0-\u{1b}[31m", "1.2.x", "ilegível", "-1.2.3"] {
            assert_eq!(version(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_installed_version_is_the_first_one_printed() {
        assert_eq!(cli_version("codex-cli 0.170.0\n").as_deref(), Some("0.170.0"));
        assert_eq!(cli_version("codex-cli 0.170.0\nUpdate available · 0.170.0 → 0.171.0\n").as_deref(), Some("0.170.0"),
            "o aviso de atualização vem depois e não é a instalada");
        assert_eq!(cli_version("codex-cli\n"), None);
        assert_eq!(cli_version(""), None);
    }
}
