//! A parte pura do script: tirar o token das URLs, ler o `batch`, traduzir `tab`, números e caminhos como o Node.
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC};
use regex::Regex;
use serde_json::Value;

/// O que o `encodeURIComponent` deixa passar.
pub(crate) const COMPONENT: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'!').remove(b'~')
    .remove(b'*').remove(b'\'').remove(b'(').remove(b')');

/// Os verbos que aceitam texto com espaço no último argumento do `batch`.
const WITH_TEXT: [&str; 4] = ["fill", "type", "eval", "wait"];

static TOKEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)([?&](?:token|page_ticket)=)[^&#\s"']*"#).expect("expressão fixa"));

/// Uma linha do `batch`: verbo, argumentos e a aba da linha.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Line {
    pub verb: String,
    pub args: Vec<String>,
    /// Presente = `--aba` na linha; `Some(None)` = valor que não é número inteiro.
    pub tab: Option<Option<i64>>,
}

/// A URL da página aberta pelo app carrega `?page_ticket=` (ou `?token=`) até o app limpar: nada que vai pro terminal
/// (e daí pro transcript) mostra o valor.
pub(crate) fn without_token(text: &str) -> String { TOKEN.replace_all(text, "${1}…").into_owned() }

/// `tab list|new <url>|close [id]|<id>` -> verbo do app.
pub(crate) fn tab_verb(args: &[String]) -> (String, Vec<String>) {
    match args.split_first() {
        None => ("tab-list".into(), Vec::new()),
        Some((sub, _)) if sub == "list" => ("tab-list".into(), Vec::new()),
        Some((sub, rest)) if sub == "new" => ("tab-new".into(), vec![rest.join(" ")]),
        Some((sub, rest)) if sub == "close" => ("tab-close".into(), rest.first().cloned().into_iter().collect()),
        Some((sub, _)) => ("tab-switch".into(), vec![sub.clone()]),
    }
}

/// Uma linha = um comando. O primeiro campo é o verbo; o resto vai inteiro pro último argumento quando o verbo aceita
/// texto (`fill @e2 dois nomes` não vira três argumentos).
pub(crate) fn parse_batch(text: &str) -> Vec<Line> {
    text.split('\n').map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(|line| {
        let mut fields: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
        let mut tab = take_tab(&mut fields);
        if fields.first().is_some_and(|verb| verb == "query") {
            fields = quoted_fields(line);
            tab = take_tab(&mut fields);
        }
        let verb = if fields.is_empty() { String::new() } else { fields.remove(0) };
        if verb == "tab" {
            let (verb, args) = tab_verb(&fields);
            return Line { verb, args, tab };
        }
        if verb == "query" { return Line { verb, args: query_args(fields), tab }; }
        if !WITH_TEXT.contains(&verb.as_str()) || fields.len() < 2 {
            return Line { verb, args: fields, tab };
        }
        // fill leva a ref antes do texto; wait leva a flag (--text/--url) antes dele.
        let cut = usize::from(verb == "fill" || (verb == "wait" && fields[0].starts_with("--")));
        let mut args = fields[..cut].to_vec();
        args.push(fields[cut..].join(" "));
        Line { verb, args, tab }
    }).collect()
}

/// `--aba N` vale por linha, em qualquer posição: sai dos campos e vira campo do pedido.
fn take_tab(fields: &mut Vec<String>) -> Option<Option<i64>> {
    fields.iter().position(|f| f == "--aba").map(|i| {
        let value = js_integer(fields.get(i + 1).map(String::as_str));
        fields.drain(i..(i + 2).min(fields.len()));
        value
    })
}

/// Separa por espaço, menos dentro de aspas: em `[title="A  B"]` o espaço é do seletor. As aspas ficam.
fn quoted_fields(line: &str) -> Vec<String> {
    let (mut fields, mut quote) = (vec![String::new()], None);
    for c in line.chars() {
        match quote {
            Some(q) => if c == q { quote = None; },
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c.is_whitespace() => { fields.push(String::new()); continue; }
            None => {}
        }
        if let Some(field) = fields.last_mut() { field.push(c); }
    }
    fields.retain(|f| !f.is_empty());
    fields
}

/// O seletor de um campo do `--fields` pode ter espaço: vai tudo até a próxima opção.
fn query_args(fields: Vec<String>) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    for field in fields {
        match args.as_mut_slice() {
            [.., flag, value] if flag == "--fields" && !field.starts_with("--") => { value.push(' '); value.push_str(&field); }
            _ => args.push(field),
        }
    }
    args
}

/// `Number(x)` seguido de `Number.isInteger`: ausente é NaN, vazio é 0.
pub(crate) fn js_integer(value: Option<&str>) -> Option<i64> {
    let value = value?.trim();
    if value.is_empty() { return Some(0); }
    let number: f64 = value.parse().ok()?;
    (number.is_finite() && number.fract() == 0.0 && number.abs() < 9.0e15).then_some(number as i64)
}

/// Um valor JSON como o template do JS o escreve.
pub(crate) fn js_str(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// O `path.resolve` do Node: absoluto contra a pasta de quem chama, com `.` e `..` resolvidos sem tocar o disco.
pub(crate) fn absolute(cwd: &Path, path: &str) -> PathBuf {
    let mut out = PathBuf::new();
    for part in cwd.join(path).components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => { out.pop(); }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{Line, absolute, js_integer, parse_batch, tab_verb, without_token};
    use std::path::Path;

    fn strings(list: &[&str]) -> Vec<String> { list.iter().map(|a| (*a).to_owned()).collect() }
    fn line(verb: &str, args: &[&str], tab: Option<Option<i64>>) -> Line { Line { verb: verb.into(), args: strings(args), tab } }

    #[test]
    fn the_token_of_the_url_never_reaches_the_output() {
        assert_eq!(without_token("http://x/?a=1&token=abc&b=2"), "http://x/?a=1&token=…&b=2");
        assert_eq!(without_token("http://x/?PAGE_TICKET=zz#f"), "http://x/?PAGE_TICKET=…#f");
        assert_eq!(without_token("sem nada"), "sem nada");
    }

    #[test]
    fn batch_skips_blanks_and_comments_and_keeps_text_with_spaces() {
        assert_eq!(parse_batch("click @e1\n\n# comentário\nfill @e2 dois nomes\n"),
            [line("click", &["@e1"], None), line("fill", &["@e2", "dois nomes"], None)]);
    }

    #[test]
    fn batch_keeps_the_wait_flag_apart_from_the_text() {
        assert_eq!(parse_batch("wait --text Encerrar esta conversa\nwait --url conversa\nwait @e3\nwait --idle\nwait 300"), [
            line("wait", &["--text", "Encerrar esta conversa"], None), line("wait", &["--url", "conversa"], None),
            line("wait", &["@e3"], None), line("wait", &["--idle"], None), line("wait", &["300"], None)]);
    }

    #[test]
    fn batch_keeps_the_query_fields_together() {
        assert_eq!(parse_batch("query .lista .item --fields titulo=h2 a,url=a@href --limit 3"),
            [line("query", &[".lista", ".item", "--fields", "titulo=h2 a,url=a@href", "--limit", "3"], None)]);
        assert_eq!(parse_batch(r#"query [title="A  B"] li --fields "t=h2  a" --aba 2"#),
            [line("query", &[r#"[title="A  B"]"#, "li", "--fields", r#""t=h2  a""#], Some(Some(2)))]);
    }

    #[test]
    fn batch_reads_tab_and_the_tab_of_each_line() {
        assert_eq!(parse_batch("tab new http://x.test\nurl --aba 2\ntab 3\nfill @e1 dois nomes\nurl --aba\n"), [
            line("tab-new", &["http://x.test"], None), line("url", &[], Some(Some(2))), line("tab-switch", &["3"], None),
            line("fill", &["@e1", "dois nomes"], None), line("url", &[], Some(None))]);
    }

    #[test]
    fn tab_becomes_the_app_verb() {
        assert_eq!(tab_verb(&[]), ("tab-list".into(), vec![]));
        assert_eq!(tab_verb(&strings(&["close"])), ("tab-close".into(), vec![]));
        assert_eq!(tab_verb(&strings(&["close", "4"])), ("tab-close".into(), strings(&["4"])));
        assert_eq!(tab_verb(&strings(&["2"])), ("tab-switch".into(), strings(&["2"])));
    }

    #[test]
    fn numbers_follow_the_js_rules() {
        assert_eq!(js_integer(None), None);
        assert_eq!(js_integer(Some("")), Some(0));
        assert_eq!(js_integer(Some(" 3 ")), Some(3));
        assert_eq!(js_integer(Some("2.5")), None);
        assert_eq!(js_integer(Some("x")), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_relative_path_resolves_against_the_caller() {
        assert_eq!(absolute(Path::new("/a/b"), "../c/./d.png"), Path::new("/a/c/d.png"));
        assert_eq!(absolute(Path::new("/a/b"), "/x/y.png"), Path::new("/x/y.png"));
    }
}
