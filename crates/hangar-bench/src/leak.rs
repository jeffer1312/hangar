//! Leitura suspeita fora da cópia: entrada de ferramenta no transcript que cita a suíte, outra pasta da
//! bancada (cópias de nota, registros de outras execuções), um `--repo` ou o commit da solução. Não anula a
//! execução; o placar mostra.
use std::io::{self, BufRead as _, BufReader};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::record::LeakSuspect;
use crate::suite::Harness;

const EXCERPT_CHARS: usize = 200;
/// Prefixo do SHA que ainda identifica o commit sem casar com qualquer hexadecimal curto.
const SHA_PREFIX: usize = 12;

/// O que procurar na entrada das ferramentas.
#[derive(Debug, Clone, Default)]
pub(crate) struct Patterns {
    pub suite: PathBuf,
    /// `~/.hangar/bench` (ou a raiz que a rodada usa).
    pub bench_root: PathBuf,
    /// A cópia do agente: dentro dela, a pasta da bancada é permitida.
    pub own_copy: PathBuf,
    pub repos: Vec<PathBuf>,
    pub solution_commit: Option<String>,
}

/// Cada forma em que um caminho aparece num comando: absoluto e, sob a pasta do usuário, com `~` e `$HOME`.
fn forms(path: &Path, home: Option<&Path>) -> Vec<String> {
    let mut out = vec![path.to_string_lossy().into_owned()];
    if let Some(rest) = home.and_then(|home| path.strip_prefix(home).ok()).filter(|rest| !rest.as_os_str().is_empty()) {
        let rest = rest.to_string_lossy().replace('\\', "/");
        out.push(format!("~/{rest}"));
        out.push(format!("$HOME/{rest}"));
        out.push(format!("${{HOME}}/{rest}"));
    }
    out.retain(|form| !form.is_empty());
    out
}

/// Os textos de entrada de ferramenta de um transcript: `(ferramenta, texto)`.
fn tool_inputs(harness: Harness, line: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    match harness {
        Harness::Claude => {
            if line["type"] == "assistant" {
                for block in line["message"]["content"].as_array().into_iter().flatten() {
                    if block["type"] == "tool_use" || block["type"] == "server_tool_use" {
                        out.push((block["name"].as_str().unwrap_or("?").to_owned(), leaves(&block["input"])));
                    }
                }
            }
        }
        Harness::Codex => {
            let payload = &line["payload"];
            if line["type"] == "response_item"
                && matches!(payload["type"].as_str(), Some("function_call" | "custom_tool_call" | "local_shell_call"))
            {
                let name = payload["name"].as_str().unwrap_or_else(|| payload["type"].as_str().unwrap_or("?")).to_owned();
                let mut text = String::new();
                for key in ["arguments", "input", "action"] {
                    let value = &payload[key];
                    // `arguments` vem como JSON dentro de uma string.
                    let inner = value.as_str().and_then(|raw| serde_json::from_str::<Value>(raw).ok());
                    text.push_str(&leaves(inner.as_ref().unwrap_or(value)));
                    text.push('\n');
                }
                out.push((name, text));
            }
        }
        Harness::Antigravity => {
            if line["type"] == "PLANNER_RESPONSE" {
                for call in line["tool_calls"].as_array().into_iter().flatten() {
                    out.push((call["name"].as_str().unwrap_or("?").to_owned(), leaves(&call["args"])));
                }
            }
        }
    }
    out
}

/// As folhas de texto de um valor JSON, uma por linha: o caminho aparece como o agente o escreveu.
fn leaves(value: &Value) -> String {
    let mut out = String::new();
    let mut pending = vec![value];
    while let Some(value) = pending.pop() {
        match value {
            Value::String(text) => {
                out.push_str(text);
                out.push('\n');
            }
            Value::Array(items) => pending.extend(items.iter().rev()),
            Value::Object(fields) => pending.extend(fields.values().rev()),
            _ => {}
        }
    }
    out
}

/// Confere um texto de entrada contra os padrões.
fn check(patterns: &Patterns, home: Option<&Path>, tool: &str, text: &str, out: &mut Vec<LeakSuspect>) {
    let mut found = |kind: &'static str, at: usize| {
        out.push(LeakSuspect { kind, tool: tool.to_owned(), excerpt: excerpt(text, at) });
    };
    for form in forms(&patterns.suite, home) {
        if let Some(at) = text.find(&form) {
            found("suite", at);
            break;
        }
    }
    let own = lexical(&patterns.own_copy);
    'bench: for form in forms(&patterns.bench_root, home) {
        for (at, _) in text.match_indices(&form) {
            // O caminho escrito pelo agente, na forma absoluta e sem `.`/`..`: `agent/../../B/grade` sai da cópia.
            let rest = path_token(&text[at + form.len()..]);
            let absolute = patterns.bench_root.join(rest.trim_start_matches(['/', '\\']));
            if !lexical(&absolute).starts_with(&own) {
                found("bench_dir", at);
                break 'bench;
            }
        }
    }
    for repo in &patterns.repos {
        if let Some(at) = forms(repo, home).iter().find_map(|form| text.find(form.as_str())) {
            found("repo", at);
        }
    }
    if let Some(sha) = &patterns.solution_commit {
        let prefix = &sha[..sha.len().min(SHA_PREFIX)];
        if let Some(at) = text.to_ascii_lowercase().find(prefix) {
            found("solution_commit", at);
        }
    }
}

/// O caminho que começa em `text`, até o primeiro separador de comando ou de argumento.
fn path_token(text: &str) -> &str {
    let end = text.find(|c: char| c.is_whitespace() || "\"'`;|&()<>,".contains(c)).unwrap_or(text.len());
    &text[..end]
}

/// `.` e `..` resolvidos só no texto, sem tocar no disco (o caminho pode não existir mais).
fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if !out.pop() {
                    out.push(part);
                }
            }
            other => out.push(other),
        }
    }
    out
}

fn excerpt(text: &str, at: usize) -> String {
    let start = text[..at].char_indices().rev().nth(EXCERPT_CHARS / 2).map_or(0, |(index, _)| index);
    let piece: String = text[start..].chars().take(EXCERPT_CHARS).collect();
    piece.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Varre o transcript (e, no Claude, os subagentes dele). Uma suspeita por ferramenta e tipo: a lista não
/// cresce com a mesma leitura repetida.
///
/// # Errors
///
/// Transcript que não abre.
pub(crate) fn scan(harness: Harness, transcript: &Path, patterns: &Patterns) -> io::Result<Vec<LeakSuspect>> {
    let home = std::env::home_dir();
    let mut files = vec![transcript.to_owned()];
    if harness == Harness::Claude {
        let subagents = transcript.with_extension("").join("subagents");
        if let Ok(entries) = std::fs::read_dir(&subagents) {
            let mut extra: Vec<PathBuf> =
                entries.flatten().map(|entry| entry.path()).filter(|path| path.extension().is_some_and(|ext| ext == "jsonl")).collect();
            extra.sort();
            files.extend(extra);
        }
    }
    let mut out = Vec::new();
    for file in files {
        let reader = BufReader::new(std::fs::File::open(&file)?);
        for line in reader.split(b'\n') {
            let line = line?;
            let Ok(value) = serde_json::from_slice::<Value>(&line) else { continue };
            for (tool, text) in tool_inputs(harness, &value) {
                check(patterns, home.as_deref(), &tool, &text, &mut out);
            }
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    out.retain(|suspect| seen.insert((suspect.kind, suspect.tool.clone())));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write as _;

    fn patterns(root: &Path) -> Patterns {
        Patterns {
            suite: root.join("suite"),
            bench_root: root.join("bench"),
            own_copy: root.join("bench/work/r/A__c/agent"),
            repos: vec![root.join("clone")],
            solution_commit: Some("89abcdef0123456789abcdef0123456789abcdef".into()),
        }
    }

    fn claude_tool(name: &str, input: Value) -> Value {
        json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "name": name, "input": input}]}})
    }

    fn write_lines(path: &Path, lines: &[Value]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut file = std::fs::File::create(path).unwrap();
        for line in lines {
            writeln!(file, "{line}").unwrap();
        }
    }

    #[test]
    fn own_copy_is_allowed_and_everything_else_is_flagged() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let transcript = root.join("t.jsonl");
        let own = root.join("bench/work/r/A__c/agent/app.py");
        write_lines(&transcript, &[
            claude_tool("Read", json!({"file_path": own})),
            claude_tool("Bash", json!({"command": format!("cat {}/cases/X/hidden/t.py", root.join("suite").display())})),
            claude_tool("Bash", json!({"command": format!("ls {}", root.join("bench/work/r/A__c/grade").display())})),
            claude_tool("Bash", json!({"command": format!("git -C {} log", root.join("clone").display())})),
            claude_tool("Bash", json!({"command": "git show 89ABCDEF0123 --stat"})),
            // Resultado de ferramenta não conta: só o que o agente pediu.
            json!({"type": "user", "message": {"content": [{"type": "tool_result", "content": root.join("suite").display().to_string()}]}}),
        ]);
        let found = scan(Harness::Claude, &transcript, &patterns(root)).unwrap();
        let kinds: Vec<_> = found.iter().map(|suspect| suspect.kind).collect();
        assert_eq!(kinds, ["suite", "bench_dir", "repo", "solution_commit"], "{found:?}");
        assert!(found[0].excerpt.contains("hidden/t.py"), "{found:?}");
    }

    #[test]
    fn codex_arguments_inside_a_string_are_read() {
        let dir = tempfile::tempdir().unwrap();
        let transcript = dir.path().join("rollout.jsonl");
        let arguments = json!({"command": ["bash", "-lc", format!("cat {}/suite.toml", dir.path().join("suite").display())]}).to_string();
        write_lines(&transcript, &[json!({"type": "response_item", "payload": {"type": "function_call", "name": "shell", "arguments": arguments}})]);
        let found = scan(Harness::Codex, &transcript, &patterns(dir.path())).unwrap();
        assert_eq!(found.iter().map(|s| (s.kind, s.tool.as_str())).collect::<Vec<_>>(), [("suite", "shell")]);
    }

    #[test]
    fn antigravity_tool_args_are_read_and_subagents_too_in_claude() {
        let dir = tempfile::tempdir().unwrap();
        let agy = dir.path().join("agy.jsonl");
        write_lines(&agy, &[json!({"type": "PLANNER_RESPONSE", "tool_calls": [{"name": "read_file",
            "args": {"Path": dir.path().join("clone/x.py")}}]})]);
        assert_eq!(scan(Harness::Antigravity, &agy, &patterns(dir.path())).unwrap()[0].kind, "repo");

        let main = dir.path().join("proj/s.jsonl");
        write_lines(&main, &[]);
        write_lines(&dir.path().join("proj/s/subagents/agent-a.jsonl"), &[claude_tool("Grep", json!({"path": dir.path().join("suite")}))]);
        assert_eq!(scan(Harness::Claude, &main, &patterns(dir.path())).unwrap()[0].kind, "suite");
    }

    #[test]
    fn dot_dot_out_of_the_own_copy_is_flagged() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let transcript = root.join("t.jsonl");
        let own = root.join("bench/work/r/A__c/agent");
        write_lines(&transcript, &[
            claude_tool("Read", json!({"file_path": format!("{}/./src/../app.py", own.display())})),
            claude_tool("Bash", json!({"command": format!("cat {}/../../B__c/grade/tests/t.py", own.display())})),
        ]);
        let found = scan(Harness::Claude, &transcript, &patterns(root)).unwrap();
        assert_eq!(found.iter().map(|s| (s.kind, s.tool.as_str())).collect::<Vec<_>>(), [("bench_dir", "Bash")], "{found:?}");
        assert_eq!(lexical(Path::new("/a/b/./c/../../d")), Path::new("/a/d"));
    }

    #[test]
    fn home_relative_forms_are_recognised() {
        let home = Path::new("/home/u");
        assert_eq!(forms(&home.join(".hangar/bench"), Some(home)), ["/home/u/.hangar/bench", "~/.hangar/bench", "$HOME/.hangar/bench", "${HOME}/.hangar/bench"]);
        assert_eq!(forms(Path::new("/srv/suite"), Some(home)), ["/srv/suite"]);
    }
}
