//! Os flags do script, lidos na mesma ordem: um flag com valor consome o argumento seguinte, mesmo ausente.
use crate::Fail;
use crate::text::js_integer;

/// Os flags que o comando lê; os do `objetivo` só são consumidos (quem os lê é o Node).
#[derive(Debug, Default)]
pub(crate) struct Flags {
    pub session: Option<String>,
    /// Presente = `--aba` dado; `Some(None)` = valor que não é número inteiro.
    pub tab: Option<Option<i64>>,
    pub cdp: Option<String>,
    pub target: Option<String>,
}

impl Flags {
    /// A aba do flag global, já conferida no `parse`.
    pub(crate) fn tab(&self) -> Option<i64> { self.tab.flatten() }
}

pub(crate) fn parse(args: &[String]) -> Result<(Flags, Vec<String>), Fail> {
    let mut flags = Flags::default();
    let mut pos = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let value = args.get(i + 1);
        match args[i].as_str() {
            "--sessao" => { flags.session = value.cloned(); i += 1; }
            "--aba" => { flags.tab = Some(js_integer(value.map(String::as_str))); i += 1; }
            "--dados" | "--passos" | "--cwd" => i += 1,
            "--permitir-risco" | "--refazer" => {}
            "--pasta" => {
                if value.is_none_or(|v| v.is_empty() || v.starts_with("--")) {
                    return Err(Fail::new("--pasta precisa do diretório: --pasta automacao/gravacoes"));
                }
                i += 1;
            }
            flag @ ("--cdp" | "--alvo") => {
                // Sem valor, o comando caía calado no navegador da sessão (ou em qualquer página de fora).
                let Some(value) = value.filter(|v| !v.is_empty() && !v.starts_with("--")) else {
                    let example = if flag == "--cdp" { "--cdp http://127.0.0.1:9222" } else { "--alvo /agenda" };
                    return Err(Fail::new(format!("{flag} precisa de um valor: {example}")));
                };
                if flag == "--cdp" { flags.cdp = Some(value.clone()) } else { flags.target = Some(value.clone()) }
                i += 1;
            }
            _ => pos.push(args[i].clone()),
        }
        i += 1;
    }
    Ok((flags, pos))
}

/// O que o script confere logo depois de ler os flags, antes da ajuda.
pub(crate) fn check(flags: &Flags, external: &str) -> Result<(), Fail> {
    if flags.target.is_some() && external.is_empty() {
        return Err(Fail::new("--alvo só vale com --cdp <url>"));
    }
    if flags.tab == Some(None) {
        return Err(Fail::new("--aba precisa do numero da aba (veja: hangar-preview tab list)"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{check, parse};

    fn args(list: &[&str]) -> Vec<String> { list.iter().map(|a| (*a).to_owned()).collect() }

    #[test]
    fn flags_with_a_value_take_the_next_argument_and_the_rest_is_positional() {
        let (flags, pos) = parse(&args(&["fill", "--sessao", "s", "@e1", "--aba", "2", "dois nomes", "--refazer"])).unwrap();
        assert_eq!(pos, ["fill", "@e1", "dois nomes"]);
        assert_eq!(flags.session.as_deref(), Some("s"));
        assert_eq!(flags.tab, Some(Some(2)));
    }

    #[test]
    fn a_missing_value_is_refused_with_an_example() {
        assert_eq!(parse(&args(&["url", "--cdp"])).unwrap_err().msg, "--cdp precisa de um valor: --cdp http://127.0.0.1:9222");
        assert_eq!(parse(&args(&["url", "--alvo", "--aba"])).unwrap_err().msg, "--alvo precisa de um valor: --alvo /agenda");
        assert!(parse(&args(&["objetivo", "x", "--pasta"])).unwrap_err().msg.starts_with("--pasta precisa do diretório"));
    }

    #[test]
    fn target_needs_cdp_and_tab_needs_an_integer() {
        let (flags, _) = parse(&args(&["--alvo", "/x", "url"])).unwrap();
        assert_eq!(check(&flags, "").unwrap_err().msg, "--alvo só vale com --cdp <url>");
        assert!(check(&flags, "http://127.0.0.1:9222").is_ok());
        let (flags, _) = parse(&args(&["url", "--aba", "x"])).unwrap();
        assert!(check(&flags, "").unwrap_err().msg.starts_with("--aba precisa do numero"));
        let (flags, _) = parse(&args(&["url", "--aba"])).unwrap();
        assert!(check(&flags, "").is_err(), "sem valor é NaN no script");
    }
}
