//! Gate de verificação no hook `Stop` para Claude Code (via `state-hook`) e Codex (via `coord-stop-hook`).
use crate::{Context, Outcome, input};
use hangar_delegation::verification::{HarnessTranscript, check_stop};
use serde_json::{Map, Value, json};
use std::path::Path;

/// Verifica no `Stop` do Claude Code se o turno da coordenadora precisa de verificação antes de parar.
pub(crate) fn check_claude(event: &Map<String, Value>, context: &Context) -> Option<String> {
    let home = context.home.as_deref()?;
    let stop_hook_active = event
        .get("stop_hook_active")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let sid = event
        .get("session_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("claude");
    let transcript = event
        .get("transcript_path")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(Path::new);
    check_stop(home, HarnessTranscript::Claude, sid, transcript, stop_hook_active).map(str::to_owned)
}

/// Monta a saída JSON padrão `{"decision":"block","reason":"..."}` aceita por Claude Code e Codex.
pub(crate) fn block_outcome(reason: &str) -> Outcome {
    let mut stdout = json!({"decision": "block", "reason": reason})
        .to_string()
        .into_bytes();
    stdout.push(b'\n');
    Outcome {
        code: 0,
        stdout,
        stderr: Vec::new(),
    }
}

/// Hook `coord-stop-hook` registrado no `Stop` do Codex (`hooks.json`).
pub fn handle_codex(stdin: &[u8], context: &Context) -> Outcome {
    let Some(home) = context.home.as_deref() else {
        return Outcome::default();
    };
    let Some(event) = input::parse(&input::decode(stdin)) else {
        return Outcome::default();
    };
    let Some(obj) = event.as_object() else {
        return Outcome::default();
    };
    let stop_hook_active = obj
        .get("stop_hook_active")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let sid = obj
        .get("session_id")
        .or_else(|| obj.get("thread_id"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("codex");
    let transcript = obj
        .get("transcript_path")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(Path::new);
    match check_stop(home, HarnessTranscript::Codex, sid, transcript, stop_hook_active) {
        Some(reason) => block_outcome(reason),
        None => Outcome::default(),
    }
}
