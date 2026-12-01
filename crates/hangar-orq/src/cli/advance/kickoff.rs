//! Os moldes de kick-off do orquestrar-auto, preenchidos como o `str.format_map` do Python: só
//! `{campo}`, `{{` e `}}`. A lista de campos é a que `scripts/checar-orquestrar.sh` confere.
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::cli::{Failure, follow};

/// O molde do papel, preenchido; molde quebrado é erro antes de qualquer sessão abrir.
pub(super) fn render(role: &str, fields: &[(&str, String)]) -> Result<String, Failure> {
    if !matches!(role, "executor" | "revisor") {
        return Err(Failure::Orq(format!("no kick-off mold for role '{role}'")));
    }
    let name = format!("kickoff-{role}.md");
    let path = molds_dir()?.join(&name);
    let mold = match fs::read(&path) {
        Ok(raw) => String::from_utf8(raw).map_err(|e| Failure::Unexpected(e.to_string()))?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(Failure::Orq(format!("kick-off mold missing: {}", path.display())));
        }
        Err(error) => return Err(error.into()),
    };
    let mold = mold.replace("\r\n", "\n").replace('\r', "\n");
    fill(&mold, fields).map_err(|why| Failure::Orq(format!("kick-off mold {name}: bad placeholder {why}")))
}

/// `ORQ_KICKOFF_DIR` (testes), senão `skills/orquestrar-auto/references`, ao lado do roteador que
/// mora em `skills/orquestrar/scripts`.
fn molds_dir() -> Result<PathBuf, Failure> {
    if let Some(dir) = std::env::var_os("ORQ_KICKOFF_DIR").filter(|dir| !dir.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    let router = follow::router().map_err(|e| Failure::Orq(format!("kick-off molds not found: {e}")))?;
    let skills = router.parent().and_then(Path::parent).and_then(Path::parent).ok_or_else(|| {
        Failure::Orq(format!("kick-off molds not found next to {}", router.display()))
    })?;
    Ok(skills.join("orquestrar-auto").join("references"))
}

/// O texto com cada `{campo}` trocado; o erro vem como o `str(e)` do Python. Conversão, formato e
/// acesso a atributo recusam: o molde só usa o nome.
fn fill(mold: &str, fields: &[(&str, String)]) -> Result<String, String> {
    let mut out = String::with_capacity(mold.len());
    let mut chars = mold.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                out.push('{');
            }
            '{' => {
                let mut name = String::new();
                loop {
                    match chars.next() {
                        Some('}') => break,
                        Some('{') => return Err("unexpected '{' in field name".into()),
                        Some(c) => name.push(c),
                        None => return Err("expected '}' before end of string".into()),
                    }
                }
                if name.is_empty() {
                    return Err("Format string contains positional fields".into());
                }
                if name.contains(['!', ':', '.', '[']) {
                    return Err(format!("'{name}': only plain field names are filled"));
                }
                let value = fields.iter().find(|(key, _)| *key == name).ok_or_else(|| format!("'{name}'"))?;
                out.push_str(&value.1);
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
                out.push('}');
            }
            '}' => return Err("Single '}' encountered in format string".into()),
            c => out.push(c),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields() -> Vec<(&'static str, String)> {
        vec![("task", "4".to_owned()), ("title", "um {título}".to_owned())]
    }

    #[test]
    fn fields_and_doubled_braces_fill_like_format_map() {
        assert_eq!(fill("T{task}: {title} {{x}}", &fields()).unwrap(), "T4: um {título} {x}");
    }

    #[test]
    fn an_unknown_or_broken_placeholder_is_named() {
        assert_eq!(fill("T{task} {nope}", &fields()).unwrap_err(), "'nope'");
        assert_eq!(fill("x }", &fields()).unwrap_err(), "Single '}' encountered in format string");
        assert_eq!(fill("x {task", &fields()).unwrap_err(), "expected '}' before end of string");
        assert_eq!(fill("{}", &fields()).unwrap_err(), "Format string contains positional fields");
        assert!(fill("{task!r}", &fields()).is_err());
    }

    /// Os dois moldes reais com os doze campos que o orquestrador preenche.
    #[test]
    fn the_real_molds_fill_with_the_twelve_keys() {
        let keys = [
            "task", "title", "worktree", "branch", "run_dir", "plan", "contract", "executor", "reviewer", "arbiter",
            "base", "untouchables",
        ];
        let fields: Vec<(&str, String)> = keys.iter().map(|k| (*k, format!("<{k}>"))).collect();
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../skills/orquestrar-auto/references");
        for role in ["executor", "revisor"] {
            let mold = fs::read_to_string(dir.join(format!("kickoff-{role}.md"))).unwrap();
            let text = fill(&mold, &fields).unwrap();
            assert!(!text.contains('{') && !text.contains('}'), "{text}");
            assert!(text.contains("<task>") && text.contains("<untouchables>"), "{text}");
        }
    }
}
