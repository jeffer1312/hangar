//! `orq read contract|journal`: a parte comum do contrato mais uma Task, ou o fim do registro.
use std::fs;
use std::io;
use std::sync::LazyLock;

use regex::Regex;

use hangar_core::orq_codec::integers::{Integer, literal_integer};
use hangar_core::pycompat::py;

use super::args::Parsed;
use super::{Failure, Report, run};

/// A parte comum que todo executor e revisor relê a cada resposta da sessão.
const COMMON_CAP: usize = 8_000;

static TASK_HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^## Task (\d+)\b").expect("regex fixa"));

pub(crate) fn read(dir: Option<&str>, parsed: &Parsed) -> Result<Report, Failure> {
    let what = parsed.choice(0, "what", &["contract", "journal"])?;
    let task = parsed.int("task")?;
    let last = parsed.int("last")?.unwrap_or_else(|| Integer(15.into()));
    let d = run::base_dir(dir)?;
    match what {
        "contract" => contract(&d, task),
        _ => journal(&d, task.as_ref(), &last),
    }
}

fn contract(d: &std::path::Path, task: Option<Integer>) -> Result<Report, Failure> {
    let task = task.ok_or_else(|| Failure::Orq("read contract needs --task N".into()))?;
    let config = run::config(d)?;
    let path = config
        .get("contract")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| Failure::Unexpected("orq.json sem contract".into()))?;
    let text = match fs::read(path) {
        Ok(raw) => String::from_utf8(raw).map_err(|e| Failure::Unexpected(e.to_string()))?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(Failure::Orq(format!("contract not found: {path}")));
        }
        Err(error) => return Err(error.into()),
    };
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let (common, sections) = contract_parts(&text);
    let too_big = over_cap(&common);
    let mut out = String::new();
    if let Some(warning) = &too_big {
        // Nunca vazio: sessão sem o contrato trabalha às cegas e não diz nada.
        out.push_str(&format!("WARNING: {warning}\n"));
    }
    out.push_str(run::rstrip(&common));
    out.push('\n');
    match sections.iter().rev().find(|(n, _)| *n == task) {
        Some((_, own)) => out.push_str(&format!("\n{}\n", run::rstrip(own))),
        None => out.push_str(&format!("\n(no '## Task {task}' section in the contract)\n")),
    }
    Ok(Report { out, err: String::new(), code: if too_big.is_some() { 3 } else { 0 } })
}

/// A parte comum e cada seção `## Task N`; outra seção `## ` volta à parte comum.
pub(crate) fn contract_parts(text: &str) -> (String, Vec<(Integer, String)>) {
    let mut common = String::new();
    let mut sections: Vec<(Integer, String)> = Vec::new();
    let mut current: Option<usize> = None;
    for line in lines_with_ends(text) {
        let head = TASK_HEAD.captures(line).and_then(|c| literal_integer(&c[1]));
        if let Some(n) = head {
            // Seção repetida: vale a última, como o dict do Python.
            sections.retain(|(m, _)| *m != n);
            sections.push((n, line.to_owned()));
            current = Some(sections.len() - 1);
            continue;
        }
        if current.is_some() && line.starts_with("## ") {
            current = None;
        }
        match current {
            Some(i) => sections[i].1.push_str(line),
            None => common.push_str(line),
        }
    }
    (common, sections)
}

pub(crate) fn over_cap(common: &str) -> Option<String> {
    let size = common.chars().count();
    (size > COMMON_CAP).then(|| {
        format!(
            "the contract's common part has {size} characters (cap {COMMON_CAP}): the arbiter must cut it — Task specifics go in `## Task N` sections"
        )
    })
}

/// `str.splitlines(keepends=True)`.
pub(crate) fn lines_with_ends(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if matches!(c, '\n' | '\r' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}') {
            let mut end = i + c.len_utf8();
            if c == '\r' && chars.peek().is_some_and(|&(_, next)| next == '\n') {
                chars.next();
                end += 1;
            }
            out.push(&text[start..end]);
            start = end;
        }
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

fn journal(d: &std::path::Path, task: Option<&Integer>, last: &Integer) -> Result<Report, Failure> {
    let path = d.join("registro.md");
    let text = match fs::read(&path) {
        Ok(raw) => String::from_utf8(raw).map_err(|e| Failure::Unexpected(e.to_string()))?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error.into()),
    };
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines = py::splitlines(&text);
    let pattern = task
        .map(|n| Regex::new(&format!(r"\bT{n}\b|\bTask {n}\b")))
        .transpose()
        .map_err(|e| Failure::Unexpected(e.to_string()))?;
    // `max(0, len - last)`, com `--last` negativo ou maior que o registro.
    let total = Integer(lines.len().into());
    let start = Integer(&total.0 - &last.0).max(Integer(0.into()));
    let kept: Vec<&str> = lines
        .iter()
        .enumerate()
        .filter(|(i, line)| {
            Integer((*i).into()) >= start || pattern.as_ref().is_some_and(|p| p.is_match(line))
        })
        .map(|(_, line)| *line)
        .collect();
    Ok(Report::line(kept.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contract_parts_split_common_and_task_sections() {
        let (common, sections) = contract_parts("# C\ncomum\n## Task 1\num\n## Outra\nvolta\n## Task 02\ndois\n");
        assert_eq!(common, "# C\ncomum\n## Outra\nvolta\n");
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].1, "## Task 1\num\n");
        assert_eq!(sections[1].0.to_string(), "2");
        assert_eq!(sections[1].1, "## Task 02\ndois\n");
    }

    #[test]
    fn task_head_needs_a_word_boundary() {
        let (common, sections) = contract_parts("## Task 1x\n## Task 3: título\n");
        assert_eq!(common, "## Task 1x\n");
        assert_eq!(sections[0].0.to_string(), "3");
    }

    #[test]
    fn over_cap_counts_characters_not_bytes() {
        assert!(over_cap(&"é".repeat(COMMON_CAP)).is_none());
        assert!(over_cap(&"é".repeat(COMMON_CAP + 1)).unwrap().starts_with("the contract's common part has 8001 characters (cap 8000)"));
    }
}
