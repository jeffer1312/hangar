//! Hooks pessoais do Claude que a pessoa ligou no Codex, um a um. A escolha vale só nesta máquina, porque o
//! comando leva caminho local; por isso fica fora da configuração compartilhada.
use crate::Error;
use hangar_core::orq_codec::codec;
use serde_json::{Map, Value, json};
use std::{collections::BTreeSet, io, path::{Path, PathBuf}, sync::Mutex};

/// Tabela de eventos de `developers.openai.com/codex/hooks`.
const EVENTS: &[&str] = &["PreToolUse", "PermissionRequest", "PostToolUse", "PreCompact", "PostCompact", "UserPromptSubmit",
    "SubagentStart", "SubagentStop", "Stop", "PreModelRequest", "PostModelRequest", "Interrupt", "SessionStart", "SessionEnd"];
const TOOL_EVENTS: &[&str] = &["PreToolUse", "PermissionRequest", "PostToolUse"];
/// Ferramentas do Claude sem correspondente que o `matcher` do Codex alcance; `Edit` e `Write` casam com `apply_patch`.
const CLAUDE_ONLY: &[&str] = &["Read", "Glob", "Grep", "LS", "MultiEdit", "NotebookEdit", "NotebookRead", "WebFetch", "WebSearch", "TodoWrite", "Task", "ExitPlanMode", "AskUserQuestion"];

pub fn path(home: &Path) -> PathBuf { home.join(".hangar/codex-personal-hooks.json") }

pub fn id(event: &str, group: &Value, hook: &Value) -> String {
    let text = |value: &Value| value.as_str().unwrap_or("").to_owned();
    crate::hash([event.to_owned(), text(&group["matcher"]), text(&hook["type"]), text(&hook["command"])].join("\n").as_bytes())
}

/// Por que o Codex nunca dispararia este hook; `None` = dispara.
fn reason(event: &str, group: &Value, hook: &Value) -> Option<&'static str> {
    let matcher = group["matcher"].as_str().unwrap_or("");
    let tool = TOOL_EVENTS.contains(&event) && !matcher.is_empty()
        && matcher.split('|').all(|name| CLAUDE_ONLY.contains(&name.trim_matches(['^', '$', '(', ')', ' '])));
    if !EVENTS.contains(&event) { Some("event") } else if tool { Some("tool") } else if hook["type"] != "command" { Some("type") } else { None }
}

/// Nome curto para a lista: o arquivo do script, ou o começo do comando.
fn name(command: &str) -> String {
    let script = command.split_whitespace().map(|token| token.trim_matches(['"', '\''])).take(2)
        .filter_map(|token| token.rsplit(['/', '\\']).next().filter(|last| last.len() < token.len() || last.ends_with(".py") || last.ends_with(".sh")))
        .last();
    match script {
        Some(script) if !script.is_empty() => script.to_owned(),
        _ => command.chars().take(60).collect(),
    }
}

fn failed(error: Error) -> io::Error {
    match error {
        Error::Io(error) => error,
        other => io::Error::other(other.kind()),
    }
}

/// Arquivo ausente = nenhum; ilegível é erro, para não desligar em silêncio o que a pessoa ligou.
pub fn enabled(home: &Path) -> io::Result<BTreeSet<String>> {
    let Some(raw) = crate::read(&path(home)).map_err(failed)? else { return Ok(BTreeSet::new()) };
    let value: Value = serde_json::from_slice(&raw)?;
    if !value.is_object() { return Err(io::ErrorKind::InvalidData.into()); }
    Ok(value["enabled"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect())
}

fn each<'a>(hooks: &'a Value) -> impl Iterator<Item = (&'a str, &'a Value, &'a Value)> {
    hooks.as_object().into_iter().flatten().flat_map(|(event, groups)| groups.as_array().into_iter().flatten()
        .flat_map(move |group| group["hooks"].as_array().into_iter().flatten().map(move |hook| (event.as_str(), group, hook))))
}

/// Só os ligados; grupo e evento vazios saem.
pub fn filter(hooks: &Value, enabled: &BTreeSet<String>) -> Value {
    let mut out = Map::new();
    for (event, groups) in hooks.as_object().into_iter().flatten() {
        let mut kept = Vec::new();
        for group in groups.as_array().into_iter().flatten() {
            let own: Vec<Value> = group["hooks"].as_array().into_iter().flatten()
                .filter(|hook| enabled.contains(&id(event, group, hook))).map(codec::clone_value).collect();
            if own.is_empty() { continue; }
            let mut next = codec::clone_value(group);
            next["hooks"] = Value::Array(own);
            kept.push(next);
        }
        if !kept.is_empty() { out.insert(event.clone(), Value::Array(kept)); }
    }
    Value::Object(out)
}

/// `hooks` já sem os do Hangar.
pub fn list(hooks: &Value, on: &BTreeSet<String>) -> Vec<Value> {
    let mut seen = BTreeSet::new();
    each(hooks).filter_map(|(event, group, hook)| {
        let id = id(event, group, hook);
        seen.insert(id.clone()).then(|| json!({"id": id, "event": event, "matcher": group["matcher"], "command": hook["command"],
            "name": name(hook["command"].as_str().unwrap_or("")), "enabled": on.contains(&id), "reason": reason(event, group, hook)}))
    }).collect()
}

/// `Ok(false)` = não existe hook com esse id.
pub fn set(home: &Path, hooks: &Value, id: &str, on: bool) -> io::Result<bool> {
    static WRITES: Mutex<()> = Mutex::new(());
    let _guard = WRITES.lock().unwrap_or_else(|error| error.into_inner());
    let mut ids = enabled(home)?;
    if !list(hooks, &ids).iter().any(|hook| hook["id"] == id) { return Ok(false); }
    if on { ids.insert(id.to_owned()); } else { ids.remove(id); }
    let file = path(home);
    let previous = crate::read(&file).map_err(failed)?;
    crate::write(&file, &crate::json_bytes(&json!({"enabled": ids})), previous.as_deref(), None).map_err(failed)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hooks() -> Value {
        json!({
            "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "rtk hook claude"}]},
                {"matcher": "Read", "hooks": [{"type": "command", "command": "python3 read.py"}]}],
            "Notification": [{"hooks": [{"type": "command", "command": "bip"}]}],
            "PostToolUse": [{"matcher": "Write|Edit", "hooks": [{"type": "command", "command": "nag"}]}],
        })
    }

    #[test]
    fn nothing_goes_until_it_is_turned_on() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path();
        let source = hooks();
        let rows = list(&source, &enabled(home).unwrap());
        let by = |command: &str| rows.iter().find(|hook| hook["command"] == command).unwrap();
        assert_eq!(rows.len(), 4);
        assert!(rows.iter().all(|hook| hook["enabled"] == false));
        assert_eq!((by("rtk hook claude")["reason"].clone(), by("nag")["reason"].clone()), (Value::Null, Value::Null));
        assert_eq!((by("python3 read.py")["reason"].clone(), by("bip")["reason"].clone()), (json!("tool"), json!("event")));
        assert_eq!(name("python3 ~/.claude/hooks/resposta-pt.py || exit 0"), "resposta-pt.py");
        assert_eq!((name("rtk hook claude"), name("\"/h/bash-gate\"")), ("rtk hook claude".into(), "bash-gate".into()));
        assert_eq!(filter(&source, &enabled(home).unwrap()), json!({}));

        let rtk = by("rtk hook claude")["id"].as_str().unwrap().to_owned();
        assert!(set(home, &source, &rtk, true).unwrap());
        assert_eq!(filter(&source, &enabled(home).unwrap()),
            json!({"PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "rtk hook claude"}]}]}));
        assert!(!set(home, &source, "desconhecido", true).unwrap());
        assert!(set(home, &source, &rtk, false).unwrap());
        assert!(enabled(home).unwrap().is_empty());
    }

    #[test]
    fn an_unreadable_choice_is_an_error_not_an_empty_list() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join(".hangar")).unwrap();
        std::fs::write(path(root.path()), "{").unwrap();
        assert!(enabled(root.path()).is_err());
    }
}
