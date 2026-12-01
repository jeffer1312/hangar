//! A ferramenta em uso, reduzida a um rótulo curto para a linha da lista: família, nome e um alvo seguro (nome de
//! arquivo, programa, host). Nunca o argumento: a lista vai a toda conexão do dono e a convidados.
use std::collections::HashSet;
use std::io;
use std::path::Path;

use hangar_api::chat::{ChatEvent, ChatKind};
pub use hangar_api::session::{CurrentTool, ToolFamily};
use serde_json::Value;

use crate::Provider;

/// Cauda lida do transcript: a chamada em curso fica no fim, e um transcript longo pesa megabytes.
pub const TAIL: u64 = 256 * 1024;
const MAX_TARGET: usize = 48;
const MAX_NAME: usize = 64;

/// A ferramenta saneada a partir do nome e da entrada, no vocabulário de qualquer agente.
pub fn current_tool(name: &str, input: &Value) -> CurrentTool {
    let lower = name.to_ascii_lowercase();
    let family = family(&lower);
    let shown = match (family, name.strip_prefix("mcp__").and_then(|rest| rest.split_once("__"))) {
        (ToolFamily::Mcp, Some((server, tool))) if !server.is_empty() && !tool.is_empty() => format!("{server} · {tool}"),
        _ => name.to_owned(),
    };
    let target = match family {
        ToolFamily::Run => command(input).and_then(|c| program(&c)),
        ToolFamily::Read | ToolFamily::Edit | ToolFamily::Create => file_name(input),
        ToolFamily::Web => text(input, &["url"]).and_then(|url| host(&url)),
        ToolFamily::Agent => text(input, &["subagent_type"]).filter(|t| token(t)),
        _ => None,
    };
    CurrentTool { family, name: clean(&shown, MAX_NAME).unwrap_or_else(|| "tool".into()), target: target.and_then(|t| clean(&t, MAX_TARGET)) }
}

fn family(lower: &str) -> ToolFamily {
    if lower.starts_with("mcp__") { return ToolFamily::Mcp; }
    match lower {
        "bash" | "shell" | "exec" | "exec_command" | "run_command" | "local_shell" | "powershell" | "run_shell_command" => ToolFamily::Run,
        "read" | "readfile" | "read_file" | "view_file" | "notebookread" => ToolFamily::Read,
        "edit" | "multiedit" | "notebookedit" | "strreplacefile" | "str_replace_file" | "apply_patch" | "edit_file"
        | "replace_file_content" | "multi_replace_file_content" => ToolFamily::Edit,
        "write" | "writefile" | "write_file" | "write_to_file" | "create_file" => ToolFamily::Create,
        "grep" | "glob" | "find" | "ls" | "list_dir" | "find_by_name" | "grep_search" => ToolFamily::Search,
        "webfetch" | "web_fetch" | "fetchurl" | "fetch" | "read_url_content" | "websearch" | "web_search" | "searchweb" | "search_web" => ToolFamily::Web,
        "agent" | "task" | "invoke_subagent" => ToolFamily::Agent,
        _ => ToolFamily::Other,
    }
}

fn text(input: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| input[*key].as_str()).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
}

/// O comando como texto; o Codex às vezes manda a lista do `execve` (`["bash", "-lc", "…"]`).
fn command(input: &Value) -> Option<String> {
    match input.get("command").or_else(|| input.get("cmd"))? {
        Value::String(s) => Some(s.clone()),
        Value::Array(parts) => {
            let parts: Vec<&str> = parts.iter().filter_map(Value::as_str).collect();
            match parts.as_slice() {
                [_, flag, script, ..] if matches!(*flag, "-c" | "-lc") => Some((*script).to_owned()),
                _ => Some(parts.join(" ")),
            }
        }
        _ => None,
    }
}

fn token(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

fn assignment(s: &str) -> bool {
    s.split_once('=').is_some_and(|(name, _)| !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
}

/// CLIs cuja segunda palavra é um subcomando; nas outras ela costuma ser dado (texto, arquivo, host) e fica de fora.
const WITH_SUBCOMMAND: &[&str] = &["git", "cargo", "cargo-pinned", "npm", "pnpm", "yarn", "npx", "docker", "kubectl", "gh", "glab", "systemctl", "make", "uv", "go"];

/// O programa (sem caminho) e, numa CLI de `WITH_SUBCOMMAND`, o subcomando se for uma palavra simples. Atribuições e
/// `export`/`cd` à frente não contam.
fn program(command: &str) -> Option<String> {
    for segment in command.split(['&', '|', ';', '\n']) {
        let mut words = segment.split_whitespace()
            .map(|w| w.trim_start_matches(['(', '{']).trim_matches(['"', '\'']))
            .filter(|w| !w.is_empty())
            .skip_while(|w| assignment(w));
        let Some(first) = words.next() else { continue };
        if matches!(first, "export" | "cd" | "pushd" | "popd" | "unset" | "set") { continue; }
        let base = first.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(first);
        if !token(base) { return None; }
        let sub = if WITH_SUBCOMMAND.contains(&base) { words.next().filter(|w| token(w) && !w.starts_with('-')) } else { None };
        return Some(match sub {
            Some(sub) => format!("{base} {sub}"),
            None => base.to_owned(),
        });
    }
    None
}

fn file_name(input: &Value) -> Option<String> {
    let path = text(input, &["file_path", "notebook_path", "path", "filePath"])?;
    let name = path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next()?.to_owned();
    (!name.is_empty() && !name.contains('=')).then_some(name)
}

/// Só o host: caminho, query, porta e credencial ficam de fora.
fn host(url: &str) -> Option<String> {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?;
    let host = host.split(':').next()?;
    (!host.is_empty() && host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))).then(|| host.to_ascii_lowercase())
}

/// Sem caractere de controle nem `=`, cortado no teto; vazio vira nada.
fn clean(s: &str, max: usize) -> Option<String> {
    if s.contains('=') || s.chars().any(char::is_control) { return None; }
    let s: String = s.trim().chars().take(max).collect();
    (!s.is_empty()).then_some(s)
}

/// A última chamada do turno atual (depois da última mensagem do usuário) sem o resultado dela. A de antes é de
/// outra vida: a sessão morta no meio e reaberta com `--resume` deixa a chamada sem resultado para sempre.
/// Chamada sem id não se pareia e fica de fora.
pub fn pending(events: &[ChatEvent]) -> Option<CurrentTool> {
    let turn = events.iter().rposition(|e| e.kind == ChatKind::UserMsg).map_or(events, |i| &events[i + 1..]);
    let answered: HashSet<&str> = turn.iter().filter(|e| e.kind == ChatKind::ToolResult).filter_map(|e| e.tool_use_id.as_deref()).collect();
    let call = turn.iter().rev().filter(|e| e.kind == ChatKind::ToolUse)
        .find(|e| e.tool_use_id.as_deref().is_some_and(|id| !answered.contains(id)))?;
    let input = call.tool_input.clone().map_or(Value::Null, Value::Object);
    Some(current_tool(call.tool_name.as_deref()?, &input))
}

/// A ferramenta em curso no fim do transcript, pelo leitor do agente. Chamada antes do começo da cauda não aparece.
pub fn pending_in_transcript(provider: Provider, jsonl: &Path) -> io::Result<Option<CurrentTool>> {
    Ok(pending(&crate::history::tail_events(provider, jsonl, TAIL)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tool(family: ToolFamily, name: &str, target: Option<&str>) -> CurrentTool {
        CurrentTool { family, name: name.into(), target: target.map(str::to_owned) }
    }

    #[test]
    fn current_tool_keeps_only_a_short_safe_target() {
        let cases = [
            ("Bash", json!({"command": "export TOKEN=abc && cargo test -p x"}), tool(ToolFamily::Run, "Bash", Some("cargo test"))),
            ("Read", json!({"file_path": "/a/b/app.rs"}), tool(ToolFamily::Read, "Read", Some("app.rs"))),
            ("WebFetch", json!({"url": "https://x.com/p?q=1"}), tool(ToolFamily::Web, "WebFetch", Some("x.com"))),
            ("mcp__hangar__send", json!({"alvo": "x", "texto": "segredo"}), tool(ToolFamily::Mcp, "hangar · send", None)),
            ("Bash", json!({"command": "FOO=1 BAR=2 /usr/bin/make"}), tool(ToolFamily::Run, "Bash", Some("make"))),
            ("Bash", json!({"command": "cd /tmp/x && git status --short"}), tool(ToolFamily::Run, "Bash", Some("git status"))),
            ("Bash", json!({"command": "curl -H 'Authorization: Bearer abc' https://api.x.com"}), tool(ToolFamily::Run, "Bash", Some("curl"))),
            ("Bash", json!({"command": "echo SECRET=abc"}), tool(ToolFamily::Run, "Bash", Some("echo"))),
            ("Bash", json!({"command": "./scripts/cargo-pinned test -p hangar"}), tool(ToolFamily::Run, "Bash", Some("cargo-pinned test"))),
            ("Bash", json!({"description": "sem comando"}), tool(ToolFamily::Run, "Bash", None)),
            ("Edit", json!({"file_path": "C:\\repo\\src\\row_layout.rs", "old_string": "a", "new_string": "b"}), tool(ToolFamily::Edit, "Edit", Some("row_layout.rs"))),
            ("Write", json!({"file_path": "/x/novo.md", "content": "texto"}), tool(ToolFamily::Create, "Write", Some("novo.md"))),
            ("Grep", json!({"pattern": "senha"}), tool(ToolFamily::Search, "Grep", None)),
            ("Glob", json!({"pattern": "**/*.rs"}), tool(ToolFamily::Search, "Glob", None)),
            ("WebSearch", json!({"query": "o que procurar"}), tool(ToolFamily::Web, "WebSearch", None)),
            ("WebFetch", json!({"url": "https://user:pass@docs.rs:443/x"}), tool(ToolFamily::Web, "WebFetch", Some("docs.rs"))),
            ("Agent", json!({"subagent_type": "Explore", "prompt": "ache tudo"}), tool(ToolFamily::Agent, "Agent", Some("Explore"))),
            ("Task", json!({"prompt": "sem tipo"}), tool(ToolFamily::Agent, "Task", None)),
            ("TodoWrite", json!({"todos": []}), tool(ToolFamily::Other, "TodoWrite", None)),
            // Pi, omp e Kimi gravam os nomes deles.
            ("bash", json!({"command": "ls -la"}), tool(ToolFamily::Run, "bash", Some("ls"))),
            ("read", json!({"path": "/x/y.rs"}), tool(ToolFamily::Read, "read", Some("y.rs"))),
            ("Shell", json!({"command": "npm run build"}), tool(ToolFamily::Run, "Shell", Some("npm run"))),
            ("StrReplaceFile", json!({"path": "/x/z.ts"}), tool(ToolFamily::Edit, "StrReplaceFile", Some("z.ts"))),
            ("FetchURL", json!({"url": "http://localhost:8765/api?token=abc"}), tool(ToolFamily::Web, "FetchURL", Some("localhost"))),
        ];
        for (name, input, expected) in cases {
            assert_eq!(current_tool(name, &input), expected, "{name} {input}");
        }
    }

    /// Só CLI conhecida com subcomando mostra a segunda palavra: nos demais ela costuma ser dado (texto, arquivo, host).
    #[test]
    fn current_tool_keeps_the_subcommand_only_for_known_clis() {
        let target = |command: &str| current_tool("Bash", &json!({"command": command})).target;
        for (command, expected) in [("echo hunter2", "echo"), ("cat segredo.txt", "cat"), ("ssh host-prod", "ssh"), ("python3 deploy.py", "python3"),
            ("cargo test -p x", "cargo test"), ("git status", "git status"), ("npm run build", "npm run"), ("kubectl get pods", "kubectl get"),
            ("/usr/bin/systemctl restart x", "systemctl restart"), ("make check", "make check")] {
            assert_eq!(target(command).as_deref(), Some(expected), "{command}");
        }
    }

    #[test]
    fn current_tool_target_never_carries_an_assignment_or_a_line_break() {
        assert_eq!(current_tool("Read", &json!({"file_path": "/x/a=b.txt"})).target, None);
        assert_eq!(current_tool("Bash", &json!({"command": "TOKEN=abc"})).target, None);
        assert_eq!(current_tool("Bash", &json!({"command": "$(cat segredo)"})).target, None);
    }

    #[test]
    fn current_tool_pending_is_the_last_call_without_its_result() {
        use hangar_api::chat::{ChatEvent, ChatKind};
        let call = |id: &str, name: &str, input: serde_json::Value| ChatEvent { kind: ChatKind::ToolUse, tool_use_id: Some(id.into()),
            tool_name: Some(name.into()), tool_input: input.as_object().cloned(), ..crate::event(ChatKind::ToolUse, id.into()) };
        let result = |id: &str| ChatEvent { tool_use_id: Some(id.into()), ..crate::event(ChatKind::ToolResult, format!("res:{id}")) };
        let events = vec![call("a", "Read", json!({"file_path": "/a.rs"})), result("a"),
            call("b", "Bash", json!({"command": "cargo build"})), call("c", "Grep", json!({"pattern": "x"})), result("c")];
        assert_eq!(pending(&events), Some(tool(ToolFamily::Run, "Bash", Some("cargo build"))));
        assert_eq!(pending(&events[..2]), None, "tudo respondido");
        assert_eq!(pending(&[result("z")]), None, "resposta sem a chamada na cauda");
    }

    /// Chamada sem resultado de uma vida anterior (sessão morta no meio e reaberta com `--resume`) não é a de agora.
    #[test]
    fn current_tool_pending_ignores_calls_before_the_last_user_message() {
        use hangar_api::chat::{ChatEvent, ChatKind};
        let call = |id: &str, name: &str, input: serde_json::Value| ChatEvent { kind: ChatKind::ToolUse, tool_use_id: Some(id.into()),
            tool_name: Some(name.into()), tool_input: input.as_object().cloned(), ..crate::event(ChatKind::ToolUse, id.into()) };
        let user = crate::event(ChatKind::UserMsg, "u2".into());
        let events = vec![call("a", "Bash", json!({"command": "cargo build"})), user.clone()];
        assert_eq!(pending(&events), None, "órfã de antes da mensagem nova");
        let events = vec![call("a", "Bash", json!({"command": "cargo build"})), user, call("b", "Read", json!({"file_path": "/x/app.rs"}))];
        assert_eq!(pending(&events), Some(tool(ToolFamily::Read, "Read", Some("app.rs"))));
    }
}
