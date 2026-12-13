//! Hooks da memória só na configuração da conversa que o Hangar abre.
use std::io::{Read, Write};
use std::path::Path;

use serde::Deserialize;
use serde_json::{Value, json};
use toml::Table;

pub const MODE: &str = "codex-recall-hook";
const EVENTS: [(&str, &str); 4] = [
    ("UserPromptSubmit", "user_prompt_submit"),
    ("PostToolUse", "post_tool_use"),
    ("Stop", "stop"),
    ("Interrupt", "interrupt"),
];

#[derive(Deserialize)]
struct Event {
    session_id: String,
    turn_id: String,
    hook_event_name: String,
    prompt: Option<String>,
    agent_id: Option<serde::de::IgnoredAny>,
    parent_thread_id: Option<serde::de::IgnoredAny>,
}

pub fn run(key: Option<&str>) -> std::process::ExitCode {
    let mut input = Vec::new();
    if let Some(key) = key.filter(|key| valid_key(key))
        && let Some(home) = std::env::home_dir()
        && std::io::stdin()
            .lock()
            .take(8 << 20)
            .read_to_end(&mut input)
            .is_ok()
        && let Some(output) = handle(&home, &input, |sid, body| {
            hangar_agent_hooks::recall_request(
                key,
                sid,
                None,
                crate::connectors_cli::local_server,
                body,
            )
        })
    {
        let _ = writeln!(std::io::stdout().lock(), "{output}");
    }
    std::process::ExitCode::SUCCESS
}

pub(crate) fn flags(key: &str) -> Table {
    let Some(home) = std::env::home_dir() else {
        return Table::new();
    };
    if !enabled(&home, key) {
        return Table::new();
    }
    let Ok(path) = crate::codex_setup::hook_command::persistent_server() else {
        return Table::new();
    };
    let Some(path) = path.to_str() else {
        return Table::new();
    };
    let program = if cfg!(windows) {
        if path.contains(['%', '!', '"']) {
            return Table::new();
        }
        format!("\"{path}\"")
    } else {
        hangar_terminal_launch::quote(path, false)
    };
    overrides(&format!("{program} {MODE} {key}"))
}

fn valid_key(key: &str) -> bool {
    key.len() == 32 && key.bytes().all(|b| b.is_ascii_hexdigit())
}

fn enabled(home: &Path, key: &str) -> bool {
    valid_key(key) && hangar_memory::settings::enabled(&home.join(".hangar"))
}

fn overrides(base: &str) -> Table {
    let mut flags = Table::new();
    let mut state = Table::new();
    for (event, label) in EVENTS {
        let fallback = if event == "UserPromptSubmit" {
            r#"echo "Hangar: falha no hook de contexto""#
        } else {
            "exit 0"
        };
        let command = format!("{base} || {fallback}");
        // O Codex confere o JSON canônico do grupo, incluindo o padrão de async.
        let declaration = json!({"event_name":label,"hooks":[
            {"async":false,"command":command,"timeout":2,"type":"command"}
        ]});
        let hash = hangar_core::ids::sha256_hex(declaration.to_string().as_bytes());
        let trusted = toml::toml! { trusted_hash = (format!("sha256:{hash}")) };
        state.insert(
            format!("/<session-flags>/config.toml:{label}:0:0"),
            trusted.into(),
        );
        let group = toml::toml! { hooks = [{type = "command", command = (command), timeout = 2}] };
        flags.insert(
            format!("hooks.{event}"),
            toml::Value::Array(vec![group.into()]),
        );
    }
    flags.insert("hooks.state".into(), state.into());
    flags
}

fn handle(
    home: &Path,
    input: &[u8],
    request: impl FnOnce(&str, Value) -> Option<Value>,
) -> Option<Value> {
    let event: Event = serde_json::from_slice(input).ok()?;
    if event.agent_id.is_some() || event.parent_thread_id.is_some() {
        return None;
    }
    let name = match event.hook_event_name.as_str() {
        "Interrupt" => "Stop",
        name @ ("UserPromptSubmit" | "PostToolUse" | "Stop") => name,
        _ => return None,
    };
    // Mesma pasta dos marcadores já podados por identidade da conversa.
    let sid = &event.session_id;
    let text = hangar_agent_hooks::recall(
        &home.join(".claude/.hangar-recall"),
        sid,
        name,
        Some(&event.turn_id),
        event.prompt.as_deref(),
        |body| request(sid, body),
    )?;
    Some(json!({"hookSpecificOutput":{"hookEventName":"PostToolUse","additionalContext":text}}))
}

#[cfg(test)]
mod tests;
