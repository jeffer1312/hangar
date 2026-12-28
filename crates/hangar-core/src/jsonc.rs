//! O JSONC que o OpenCode aceita: comentários de linha e de bloco e vírgula sobrando antes de `}` ou `]`.
//! A leitura devolve JSON comum; quem regrava o arquivo perde os comentários, por isso os escritores só
//! reescrevem quando a entrada muda.

use serde_json::Value;

pub fn parse(text: &str) -> Option<Value> {
    serde_json::from_str(&strip_trailing_commas(&strip_comments(text)?)).ok()
}

/// Há comentário fora de string no texto (o que `strip_comments` tiraria).
pub fn has_comments(text: &str) -> bool {
    let mut chars = text.chars().peekable();
    let (mut string, mut escape) = (false, false);
    while let Some(ch) = chars.next() {
        if string {
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                string = false;
            }
            continue;
        }
        match ch {
            '"' => string = true,
            '/' if matches!(chars.peek(), Some('/' | '*')) => return true,
            _ => {}
        }
    }
    false
}

fn strip_comments(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let (mut string, mut escape) = (false, false);
    while let Some(ch) = chars.next() {
        if string {
            out.push(ch);
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                string = false;
            }
            continue;
        }
        match ch {
            '"' => {
                string = true;
                out.push(ch);
            }
            '/' if chars.peek() == Some(&'/') => {
                chars.next();
                for next in chars.by_ref() {
                    if next == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let (mut prev, mut closed) = (' ', false);
                for next in chars.by_ref() {
                    if prev == '*' && next == '/' {
                        closed = true;
                        break;
                    }
                    if next == '\n' {
                        out.push('\n');
                    }
                    prev = next;
                }
                if !closed {
                    return None;
                }
            }
            _ => out.push(ch),
        }
    }
    (!string && !escape).then_some(out)
}

fn strip_trailing_commas(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let (mut string, mut escape) = (false, false);
    for (at, &ch) in chars.iter().enumerate() {
        if string {
            out.push(ch);
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                string = false;
            }
            continue;
        }
        match ch {
            '"' => {
                string = true;
                out.push(ch);
            }
            ',' => {
                let next = chars[at + 1..].iter().find(|&&c| !c.is_whitespace());
                if !matches!(next, Some('}') | Some(']')) {
                    out.push(ch);
                }
            }
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn comments_trailing_commas_and_strings_are_read_as_json() {
        let text = r#"{
            // comentário de linha
            "url": "https://exemplo/x//y",
            /* bloco
               com quebra */
            "lista": [1, 2,],
            "objeto": {"a": "/* não é comentário */",},
        }"#;
        assert_eq!(parse(text), Some(json!({
            "url": "https://exemplo/x//y",
            "lista": [1, 2],
            "objeto": {"a": "/* não é comentário */"},
        })));
        assert_eq!(parse("{\"a\": 1, // fim sem quebra"), None, "comentário cortado");
        assert_eq!(parse("{\"a\": \"sem fim}"), None, "string cortada");
        assert_eq!(parse("/* aberto"), None, "bloco sem fechar");
        assert!(has_comments(text));
        assert!(!has_comments(r#"{"url": "https://exemplo/x//y", "estrela": "/* não */"}"#));
    }
}
