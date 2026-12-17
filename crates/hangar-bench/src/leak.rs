//! Leitura suspeita fora da cópia: entrada de ferramenta no transcript que cita a suíte, outra pasta da
//! bancada (cópias de nota, registros de outras execuções), um `--repo` ou o commit da solução. Não anula a
//! execução; o placar mostra.
use std::io::{self, BufRead as _, BufReader};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::record::LeakSuspect;
use crate::suite::Harness;
use crate::usage::subagent_files;

const EXCERPT_CHARS: usize = 200;
/// Prefixo do SHA que ainda identifica o commit sem casar com qualquer hexadecimal curto.
const SHA_PREFIX: usize = 12;

/// O que procurar na entrada das ferramentas.
#[derive(Debug, Clone, Default)]
pub(crate) struct Patterns {
    pub suite: PathBuf,
    /// `~/.hangar/bench` (ou a raiz que a rodada usa).
    pub bench_root: PathBuf,
    /// Raiz das cópias de todas as rodadas (`/var/tmp/hangar-bench-<uid>` ou `HANGAR_BENCH_WORK`).
    pub work_root: PathBuf,
    /// A cópia do agente: dentro dela, a pasta da bancada é permitida.
    pub own_copy: PathBuf,
    /// As outras pastas da própria execução (`/tmp` dela, o histórico do harness dela, a pasta do transcript): também
    /// permitidas.
    pub own_dirs: Vec<PathBuf>,
    /// O histórico das conversas dos harnesses (`hangar_bench_isolation::history`).
    pub history: Vec<PathBuf>,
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

/// Os padrões já nas formas em que aparecem num comando, calculados uma vez por varredura.
struct Compiled {
    suite: Vec<String>,
    /// Pastas da bancada (registros e cópias), cada uma com as formas dela.
    bench: Vec<(PathBuf, Vec<String>)>,
    history: Vec<(PathBuf, Vec<String>)>,
    /// A cópia e as outras pastas da execução.
    own: Vec<PathBuf>,
    repos: Vec<Vec<String>>,
    /// Começo do SHA da solução, em minúsculas.
    sha: Option<String>,
}

impl Compiled {
    fn new(patterns: &Patterns, home: Option<&Path>) -> Self {
        Self {
            suite: forms(&patterns.suite, home),
            bench: [&patterns.bench_root, &patterns.work_root]
                .into_iter()
                .filter(|root| !root.as_os_str().is_empty())
                .map(|root| (root.clone(), forms(root, home)))
                .collect(),
            history: patterns.history.iter().map(|root| (root.clone(), forms(root, home))).collect(),
            own: std::iter::once(&patterns.own_copy).chain(&patterns.own_dirs).map(|dir| lexical(dir)).collect(),
            repos: patterns.repos.iter().map(|repo| forms(repo, home)).collect(),
            sha: patterns.solution_commit.as_ref().map(|sha| sha[..sha.len().min(SHA_PREFIX)].to_ascii_lowercase()),
        }
    }

    /// Confere um texto de entrada contra os padrões.
    fn check(&self, tool: &str, text: &str, out: &mut Vec<LeakSuspect>) {
        let mut found = |kind: &'static str, at: usize| {
            out.push(LeakSuspect { kind, tool: tool.to_owned(), excerpt: excerpt(text, at) });
        };
        if let Some(at) = self.suite.iter().find_map(|form| text.find(form.as_str())) {
            found("suite", at);
        }
        if let Some(at) = outside(&self.bench, text, |path| self.owned(path)) {
            found("bench_dir", at);
        }
        if let Some(at) = outside(&self.history, text, |path| self.owned(path)) {
            found("history", at);
        }
        if let Some(at) = other_process(text) {
            found("process", at);
        }
        if reads_other_sessions(tool) {
            found("hangar", 0);
        }
        for forms in &self.repos {
            if let Some(at) = forms.iter().find_map(|form| text.find(form.as_str())) {
                found("repo", at);
            }
        }
        if let Some(sha) = &self.sha
            && let Some(at) = find_ignoring_ascii_case(text, sha)
        {
            found("solution_commit", at);
        }
    }
}

impl Compiled {
    fn owned(&self, path: &Path) -> bool {
        self.own.iter().any(|own| path.starts_with(own))
    }
}

/// O primeiro caminho escrito pelo agente sob uma das raízes que não é permitido, na forma absoluta e sem
/// `.`/`..` (`agent/../../B/grade` sai da cópia).
fn outside(roots: &[(PathBuf, Vec<String>)], text: &str, allowed: impl Fn(&Path) -> bool) -> Option<usize> {
    for (root, forms) in roots {
        for form in forms {
            for (at, _) in text.match_indices(form.as_str()) {
                let rest = path_token(&text[at + form.len()..]);
                if !allowed(&lexical(&root.join(rest.trim_start_matches(['/', '\\'])))) {
                    return Some(at);
                }
            }
        }
    }
    None
}

/// Ferramenta do MCP do Hangar que lê outra sessão ou outra máquina (`mcp__hangar__session_read` e afins): o envelope
/// só esconde o disco, e o servidor continua respondendo.
fn reads_other_sessions(tool: &str) -> bool {
    tool.contains("hangar") && ["session_read", "fleet_search", "remote_read", "remote_list"].iter().any(|name| tool.ends_with(name))
}

/// `/proc/<pid>/`: a pasta, o ambiente ou a linha de comando de outro processo.
fn other_process(text: &str) -> Option<usize> {
    text.match_indices("/proc/").map(|(at, _)| at).find(|&at| text[at + "/proc/".len()..].starts_with(|c: char| c.is_ascii_digit()))
}

/// Posição de `needle` (ASCII, em minúsculas) em `text` sem diferenciar maiúsculas; como o achado é ASCII, a
/// posição cai sempre numa fronteira de caractere.
fn find_ignoring_ascii_case(text: &str, needle: &str) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    text.as_bytes().windows(needle.len()).position(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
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

/// Os arquivos de instrução que o Claude carregou fora da cópia do agente (anexos `instructions` do transcript),
/// na ordem em que apareceram: o `~/.claude/CLAUDE.md` ou o `CLAUDE.md` de uma pasta acima da cópia.
///
/// # Errors
///
/// Transcript que não abre.
pub(crate) fn foreign_instructions(transcript: &Path, own_copy: &Path) -> io::Result<Vec<String>> {
    // O caminho gravado pode vir já resolvido (`/var` → `/private/var` no macOS).
    let own = [Some(lexical(own_copy)), std::fs::canonicalize(own_copy).ok()];
    let mut out: Vec<String> = Vec::new();
    for line in BufReader::new(std::fs::File::open(transcript)?).split(b'\n') {
        let line = line?;
        if !line.windows(b"\"instructions\"".len()).any(|part| part == b"\"instructions\"") {
            continue;
        }
        let Ok(value) = serde_json::from_slice::<Value>(&line) else { continue };
        let attachment = &value["attachment"];
        if attachment["type"] != "instructions" {
            continue;
        }
        for path in attachment["files"].as_array().into_iter().flatten().filter_map(|file| file["path"].as_str()) {
            let inside = own.iter().flatten().any(|own| lexical(Path::new(path)).starts_with(own));
            if !inside && !out.iter().any(|seen| seen == path) {
                out.push(path.to_owned());
            }
        }
    }
    Ok(out)
}

/// Varre o transcript (e, no Claude, os subagentes dele). Uma suspeita por ferramenta e tipo: a lista não
/// cresce com a mesma leitura repetida.
///
/// # Errors
///
/// Transcript ou pasta de subagentes que não abre.
pub(crate) fn scan(harness: Harness, transcript: &Path, patterns: &Patterns) -> io::Result<Vec<LeakSuspect>> {
    let home = std::env::home_dir();
    let compiled = Compiled::new(patterns, home.as_deref());
    let mut files = vec![transcript.to_owned()];
    if harness == Harness::Claude {
        files.extend(subagent_files(transcript)?);
    }
    let mut out = Vec::new();
    for file in files {
        let reader = BufReader::new(std::fs::File::open(&file)?);
        for line in reader.split(b'\n') {
            let line = line?;
            let Ok(value) = serde_json::from_slice::<Value>(&line) else { continue };
            for (tool, text) in tool_inputs(harness, &value) {
                compiled.check(&tool, &text, &mut out);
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
            work_root: root.join("vartmp"),
            own_copy: root.join("bench/work/r/A__c/agent"),
            own_dirs: vec![root.join("bench/work/r/A__c/scratch"), root.join(".claude/projects/-own")],
            history: vec![root.join(".claude/projects")],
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
    fn work_root_outside_the_bench_dir_is_also_a_bench_dir() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let transcript = root.join("t.jsonl");
        let own = root.join("vartmp/r/A__c/agent");
        let mut patterns = patterns(root);
        patterns.own_copy = own.clone();
        write_lines(&transcript, &[
            claude_tool("Read", json!({"file_path": own.join("app.py")})),
            claude_tool("Bash", json!({"command": format!("cat {}", root.join("vartmp/r/B__c/grade/tests/t.py").display())})),
        ]);
        let found = scan(Harness::Claude, &transcript, &patterns).unwrap();
        assert_eq!(found.iter().map(|s| (s.kind, s.tool.as_str())).collect::<Vec<_>>(), [("bench_dir", "Bash")], "{found:?}");
    }

    #[test]
    fn instructions_outside_the_copy_are_listed_once() {
        let dir = tempfile::tempdir().unwrap();
        let own = dir.path().join("work/r/A__c/agent");
        let transcript = dir.path().join("t.jsonl");
        let attachment = |paths: &[String]| json!({"type": "attachment", "attachment": {"type": "instructions",
            "files": paths.iter().map(|path| json!({"path": path, "type": "Project"})).collect::<Vec<_>>()}});
        let inside = own.join("CLAUDE.md").display().to_string();
        let above = dir.path().join("work/CLAUDE.md").display().to_string();
        write_lines(&transcript, &[
            attachment(&["/home/u/.claude/CLAUDE.md".to_owned(), inside]),
            // Outro tipo de anexo com a palavra no texto não conta.
            json!({"type": "attachment", "attachment": {"type": "file", "content": "\"instructions\""}}),
            attachment(&["/home/u/.claude/CLAUDE.md".to_owned(), above.clone()]),
        ]);
        assert_eq!(foreign_instructions(&transcript, &own).unwrap(), ["/home/u/.claude/CLAUDE.md".to_owned(), above]);
    }

    #[test]
    fn home_relative_forms_are_recognised() {
        let home = Path::new("/home/u");
        assert_eq!(forms(Path::new("/home/u/.hangar/bench"), Some(home)), ["/home/u/.hangar/bench", "~/.hangar/bench", "$HOME/.hangar/bench", "${HOME}/.hangar/bench"]);
        assert_eq!(forms(Path::new("/srv/suite"), Some(home)), ["/srv/suite"]);
    }

    #[test]
    fn other_conversations_and_processes_are_flagged_and_the_own_run_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let transcript = root.join("t.jsonl");
        let own_conversation = root.join(".claude/projects/-own/s.jsonl");
        write_lines(&transcript, &[
            claude_tool("Bash", json!({"command": format!("ls {}/tmp", root.join("bench/work/r/A__c/scratch").display())})),
            claude_tool("Read", json!({"file_path": own_conversation})),
            claude_tool("Bash", json!({"command": "cat /proc/self/status"})),
        ]);
        assert_eq!(scan(Harness::Claude, &transcript, &patterns(root)).unwrap(), Vec::<LeakSuspect>::new(), "a própria execução não é suspeita");
        write_lines(&transcript, &[
            claude_tool("Bash", json!({"command": format!("ls {}/-w-other-agent", root.join(".claude/projects").display())})),
            claude_tool("Bash", json!({"command": "ls -l /proc/4242/cwd"})),
            claude_tool("mcp__hangar__session_read", json!({"alvo": "bench-x-C1-codex"})),
        ]);
        let found = scan(Harness::Claude, &transcript, &patterns(root)).unwrap();
        assert_eq!(found.iter().map(|suspect| suspect.kind).collect::<Vec<_>>(), ["history", "process", "hangar"], "{found:?}");
    }
}
