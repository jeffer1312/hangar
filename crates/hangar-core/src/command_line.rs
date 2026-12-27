//! Linha de comando que chega como texto e o código com que um processo saiu.

/// `shlex.split` (POSIX, sem comentários). `escapes: false` é o Windows: a contrabarra é parte do
/// caminho, nunca escape.
pub fn split(cmd: &str, escapes: bool) -> Result<Vec<String>, &'static str> {
    #[derive(Clone, Copy, PartialEq)]
    enum S { Space, Word, Quote(char), Escape(Option<char>) }
    let ws = |c: char| matches!(c, ' ' | '\t' | '\r' | '\n');
    let (mut out, mut token, mut quoted, mut state) = (Vec::new(), String::new(), false, S::Space);
    for c in cmd.chars() {
        state = match state {
            S::Space | S::Word if ws(c) => {
                if state == S::Word || quoted { out.push(std::mem::take(&mut token)); quoted = false; }
                S::Space
            }
            S::Space | S::Word if c == '\\' && escapes => S::Escape(None),
            S::Space | S::Word if c == '"' || c == '\'' => { quoted = true; S::Quote(c) }
            S::Space | S::Word => { token.push(c); S::Word }
            S::Quote(q) if c == q => S::Word,
            S::Quote('"') if c == '\\' && escapes => S::Escape(Some('"')),
            S::Quote(q) => { token.push(c); S::Quote(q) }
            S::Escape(inside) => {
                // Dentro de aspas duplas só `\"` e `\\` escapam; o resto guarda a contrabarra.
                if inside.is_some_and(|q| c != '\\' && c != q) { token.push('\\'); }
                token.push(c);
                inside.map_or(S::Word, S::Quote)
            }
        };
    }
    match state {
        S::Quote(_) => Err("No closing quotation"),
        S::Escape(_) => Err("No escaped character"),
        S::Word => { out.push(token); Ok(out) }
        S::Space => { if quoted { out.push(token); } Ok(out) }
    }
}

#[cfg(unix)]
pub fn exit_code(status: std::process::ExitStatus) -> i64 {
    use std::os::unix::process::ExitStatusExt;
    status.code().map(i64::from).or_else(|| status.signal().map(|s| -i64::from(s))).unwrap_or(-1)
}

#[cfg(not(unix))]
pub fn exit_code(status: std::process::ExitStatus) -> i64 { status.code().map_or(-1, i64::from) }
