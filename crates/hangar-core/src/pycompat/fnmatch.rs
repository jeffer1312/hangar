//! `fnmatch` do Python: o glob dos intocáveis da orquestração e das áreas de custo.
use regex::Regex;

/// `fnmatch.fnmatch(nome, padrão)` pronto para casar: `*` atravessa `/`, e no Windows a caixa e a
/// barra seguem o `normcase`. Quem casa passa o nome por [`normcase`] antes.
///
/// # Errors
/// O padrão traduzido que a regex não aceita.
pub fn compile(pattern: &str) -> Result<Regex, regex::Error> {
    Regex::new(&format!(r"\A{}", translate(&normcase(pattern))))
}

/// `os.path.normcase`: no Windows sem caixa e com `\\`; nos outros, o texto como veio.
pub fn normcase(path: &str) -> String {
    if cfg!(windows) { path.replace('/', "\\").to_lowercase() } else { path.to_owned() }
}

/// `fnmatch.translate`.
pub fn translate(pattern: &str) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        match c {
            '*' => {
                out.push_str(".*");
                while chars.get(i) == Some(&'*') {
                    i += 1;
                }
            }
            '?' => out.push('.'),
            '[' => {
                let mut j = i;
                if chars.get(j) == Some(&'!') {
                    j += 1;
                }
                if chars.get(j) == Some(&']') {
                    j += 1;
                }
                while j < chars.len() && chars[j] != ']' {
                    j += 1;
                }
                if j == chars.len() {
                    out.push_str(r"\[");
                } else {
                    out.push_str(&translate_set(&chars[i..j]));
                    i = j + 1;
                }
            }
            _ => out.push_str(&regex::escape(&c.to_string())),
        }
    }
    format!("(?s:{out})\\z")
}

fn translate_set(chars: &[char]) -> String {
    let mut chunks: Vec<Vec<char>> = Vec::new();
    let mut start = 0;
    let mut search = if chars.first() == Some(&'!') { 2 } else { 1 };
    while let Some(offset) = chars.get(search..).and_then(|s| s.iter().position(|c| *c == '-')) {
        let index = search + offset;
        chunks.push(chars[start..index].to_vec());
        start = index + 1;
        search = index + 3;
    }
    if start < chars.len() {
        chunks.push(chars[start..].to_vec());
    } else if let Some(last) = chunks.last_mut() {
        last.push('-');
    }
    for index in (1..chunks.len()).rev() {
        if chunks[index - 1].last() > chunks[index].first() {
            chunks[index - 1].pop();
            let tail: Vec<char> = chunks[index].iter().skip(1).copied().collect();
            chunks[index - 1].extend(tail);
            chunks.remove(index);
        }
    }
    let mut stuff = chunks
        .iter()
        .map(|chunk| {
            chunk
                .iter()
                .map(|c| match c {
                    '\\' | '-' | '&' | '~' | '|' | '[' | ']' | '^' => format!("\\{c}"),
                    _ => c.to_string(),
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("-");
    if stuff.is_empty() {
        return r"[^\s\S]".into();
    }
    if stuff == "!" {
        return ".".into();
    }
    if stuff.starts_with('!') {
        stuff.replace_range(..1, "^");
    }
    format!("[{stuff}]")
}


#[cfg(test)]
mod tests {
    use super::*;

    fn matches(name: &str, pattern: &str) -> bool {
        compile(pattern).is_ok_and(|p| p.is_match(&normcase(name)))
    }

    #[test]
    fn star_crosses_directories_and_sets_work() {
        assert!(matches("secret/decisão.txt", "secret/*"));
        assert!(matches("secret/a/b.txt", "secret/*"));
        assert!(!matches("src/secret/k.txt", "secret/*"));
        assert!(matches("a1.txt", "a[0-9].txt"));
        assert!(!matches("ab.txt", "a[!b].txt"));
        assert!(matches("x?", "x[?]"));
        assert!(matches("[", "["));
        assert!(!matches("abc", "ab"));
    }

    #[test]
    fn translate_matches_python() {
        assert_eq!(translate("*.py"), r"(?s:.*\.py)\z");
        assert_eq!(translate("[!a-c]?"), r"(?s:[^a-c].)\z");
        assert_eq!(translate("[]"), r"(?s:\[\])\z");
    }
}
