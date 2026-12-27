//! O idioma do processo no Unix.

#[cfg(target_os = "macos")]
const UTF8: &str = "en_US.UTF-8";
#[cfg(not(target_os = "macos"))]
const UTF8: &str = "C.UTF-8";

/// A variável que falta para os processos filhos escreverem em UTF-8, e o valor dela; `None` quando o ambiente já basta.
/// Sem isso o tmux troca a tabulação das respostas por `_`, e a lista de sessões e o envio não acham as colunas.
pub fn utf8_fix(lookup: impl Fn(&str) -> Option<String>) -> Option<(&'static str, &'static str)> {
    // A mesma ordem do tmux e da libc: vale a primeira que não estiver vazia.
    let winner = ["LC_ALL", "LC_CTYPE", "LANG"].into_iter().find_map(|key| lookup(key).filter(|value| !value.is_empty()).map(|value| (key, value)));
    match winner {
        Some((_, value)) if { let value = value.to_ascii_uppercase(); value.contains("UTF-8") || value.contains("UTF8") } => None,
        Some(("LC_ALL", _)) => Some(("LC_ALL", UTF8)),
        // Só o tipo de caractere: mensagens, datas e números seguem o idioma de quem subiu o servidor.
        _ => Some(("LC_CTYPE", UTF8)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fix(vars: &[(&str, &str)]) -> Option<&'static str> {
        utf8_fix(|key| vars.iter().find(|(name, _)| *name == key).map(|(_, value)| (*value).to_owned())).map(|(key, _)| key)
    }

    #[test]
    fn only_an_environment_without_utf8_is_changed_and_in_the_variable_that_wins() {
        assert_eq!(fix(&[("LANG", "pt_BR.UTF-8")]), None);
        assert_eq!(fix(&[("LANG", "C"), ("LC_CTYPE", "en_US.utf8")]), None);
        assert_eq!(fix(&[]), Some("LC_CTYPE"));
        assert_eq!(fix(&[("LANG", "C")]), Some("LC_CTYPE"));
        assert_eq!(fix(&[("LC_ALL", ""), ("LANG", "pt_BR.UTF-8")]), None, "vazia não vale");
        assert_eq!(fix(&[("LC_ALL", "C"), ("LANG", "pt_BR.UTF-8")]), Some("LC_ALL"), "a que vence esconderia as outras");
    }
}
