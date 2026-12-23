//! A ferramenta em uso, reduzida a um rótulo curto: família, nome e um alvo seguro (nome de arquivo, programa, host).
//! Nunca o argumento: a lista vai a toda conexão do dono e a convidados.
use std::collections::HashSet;

use serde_json::Value;

use crate::chat::{ChatEvent, ChatKind};
use crate::session::{CurrentTool, ToolFamily};

const MAX_TARGET: usize = 48;
const MAX_NAME: usize = 64;
/// Os campos da entrada que o rótulo lê.
const READ_KEYS: &[&str] = &["command", "cmd", "file_path", "notebook_path", "path", "filePath", "url", "subagent_type"];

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
        "bash" | "shell" | "exec" | "exec_command" | "run_command" | "local_shell" | "powershell" | "run_shell_command"
        // O script do Claude e a espera por ele: o nome interno não diz nada a quem lê, e o código não sai daqui.
        | "repl" | "poll" => ToolFamily::Run,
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
    // O patch do Codex traz a lista dos arquivos: vale o primeiro.
    let path = input["file_path"][0].as_str().map(str::to_owned).or_else(|| text(input, &["file_path", "notebook_path", "path", "filePath"]))?;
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
/// Chamada sem id não se pareia e fica de fora; a mensagem na fila e a que um hook barrou não começaram turno nenhum.
pub fn pending(events: &[ChatEvent]) -> Option<CurrentTool> {
    let mut answered: HashSet<&str> = HashSet::new();
    for event in events.iter().rev() {
        match event.kind {
            ChatKind::UserMsg if !event.id.starts_with("queued-") && !event.id.starts_with("held:") => return None,
            ChatKind::ToolResult => answered.extend(event.tool_use_id.as_deref()),
            ChatKind::ToolUse if event.tool_use_id.as_deref().is_some_and(|id| !answered.contains(id)) => {
                // Só os campos que o rótulo lê: o resto pode ser um arquivo inteiro, e o app chama isto a cada desenho.
                let input = event.tool_input.iter().flatten().filter(|(key, _)| READ_KEYS.contains(&key.as_str()))
                    .map(|(key, value)| (key.clone(), value.clone())).collect();
                return Some(current_tool(event.tool_name.as_deref()?, &Value::Object(input)));
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn event(kind: ChatKind, id: String) -> ChatEvent { ChatEvent { kind, id, ..Default::default() } }

    fn tool(family: ToolFamily, name: &str, target: Option<&str>) -> CurrentTool {
        CurrentTool { family, name: name.into(), target: target.map(str::to_owned) }
    }

    #[test]
    fn current_tool_keeps_only_a_short_safe_target() {
        let all: Value = serde_json::from_str(include_str!("../../../packages/core/src/currentTool.fixtures.json")).unwrap();
        for case in all["cases"].as_array().unwrap() {
            let expected: CurrentTool = serde_json::from_value(case["expected"].clone()).unwrap();
            assert_eq!(current_tool(case["name"].as_str().unwrap(), &case["input"]), expected, "{case}");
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
        let call = |id: &str, name: &str, input: serde_json::Value| ChatEvent { kind: ChatKind::ToolUse, tool_use_id: Some(id.into()),
            tool_name: Some(name.into()), tool_input: input.as_object().cloned(), ..event(ChatKind::ToolUse, id.into()) };
        let result = |id: &str| ChatEvent { tool_use_id: Some(id.into()), ..event(ChatKind::ToolResult, format!("res:{id}")) };
        let events = vec![call("a", "Read", json!({"file_path": "/a.rs"})), result("a"),
            call("b", "Bash", json!({"command": "cargo build"})), call("c", "Grep", json!({"pattern": "x"})), result("c")];
        assert_eq!(pending(&events), Some(tool(ToolFamily::Run, "Bash", Some("cargo build"))));
        assert_eq!(pending(&events[..2]), None, "tudo respondido");
        assert_eq!(pending(&[result("z")]), None, "resposta sem a chamada na cauda");
    }

    /// Chamada sem resultado de uma vida anterior (sessão morta no meio e reaberta com `--resume`) não é a de agora.
    #[test]
    fn current_tool_pending_ignores_calls_before_the_last_user_message() {
        let call = |id: &str, name: &str, input: serde_json::Value| ChatEvent { kind: ChatKind::ToolUse, tool_use_id: Some(id.into()),
            tool_name: Some(name.into()), tool_input: input.as_object().cloned(), ..event(ChatKind::ToolUse, id.into()) };
        let user = event(ChatKind::UserMsg, "u2".into());
        let events = vec![call("a", "Bash", json!({"command": "cargo build"})), user.clone()];
        assert_eq!(pending(&events), None, "órfã de antes da mensagem nova");
        let events = vec![call("a", "Bash", json!({"command": "cargo build"})), user, call("b", "Read", json!({"file_path": "/x/app.rs"}))];
        assert_eq!(pending(&events), Some(tool(ToolFamily::Read, "Read", Some("app.rs"))));
        for id in ["queued-1", "held:abc"] {
            let waiting = event(ChatKind::UserMsg, id.into());
            assert_eq!(pending(&[events.clone(), vec![waiting]].concat()), Some(tool(ToolFamily::Read, "Read", Some("app.rs"))), "{id} não abre turno");
        }
    }
}
