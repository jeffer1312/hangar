//! Hooks da memória só na configuração da conversa que o Hangar abre.
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Value, json};
use toml::Table;

pub const MODE: &str = "codex-recall-hook";
/// No comando do `UserPromptSubmit` com prazo para a busca a cada mensagem. A sessão aberta por uma versão anterior não o
/// traz, e os 2 s dela não cabem a espera.
const EACH_MESSAGE: &str = "each-message";
pub const MARKERS: &str = ".hangar-recall";
const FAILURE: &str = "Hangar: falha no hook de contexto";
const EVENTS: [(&str, &str); 5] = [
    ("SessionStart", "session_start"),
    ("UserPromptSubmit", "user_prompt_submit"),
    ("PostToolUse", "post_tool_use"),
    ("Stop", "stop"),
    ("Interrupt", "interrupt"),
];

#[derive(Deserialize)]
struct Event {
    session_id: String,
    /// Ausente no SessionStart, que abre a conversa fora de qualquer turno.
    turn_id: Option<String>,
    hook_event_name: String,
    prompt: Option<String>,
    agent_id: Option<serde::de::IgnoredAny>,
    parent_thread_id: Option<serde::de::IgnoredAny>,
}

/// `server`: o endereço e a senha do servidor desta máquina, que quem chama sabe achar.
pub fn run(
    fingerprint: Option<&str>,
    extra: Option<&str>,
    server: impl Fn() -> Result<(String, String), String>,
) -> std::process::ExitCode {
    let mut input = Vec::new();
    if let Some(fingerprint) =
        fingerprint.filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        && let Some(home) = std::env::home_dir()
        && std::io::stdin()
            .lock()
            .take(8 << 20)
            .read_to_end(&mut input)
            .is_ok()
        && let Some(output) = handle(&home, &input, extra == Some(EACH_MESSAGE), |sid, body| {
            let key = session_key(&home, sid, fingerprint)?;
            hangar_agent_hooks::recall_request(
                &key,
                sid,
                None,
                &server,
                body,
            )
        })
    {
        let _ = writeln!(std::io::stdout().lock(), "{output}");
    }
    std::process::ExitCode::SUCCESS
}

pub fn flags(key: &str) -> Table {
    let Some(home) = std::env::home_dir() else {
        return Table::new();
    };
    if !enabled(&home, key) {
        return Table::new();
    }
    let Ok(path) = hangar_core::install_root::persistent_server() else {
        return Table::new();
    };
    let Some(path) = path.to_str() else {
        return Table::new();
    };
    let program = hangar_terminal_launch::quote(path, cfg!(windows));
    overrides(&program, key, cfg!(windows))
}

pub fn marker_base(home: &Path) -> PathBuf {
    home.join(".claude")
}

pub fn append_args(argv: &mut Vec<String>, flags: Table) {
    for (name, value) in flags {
        argv.extend(["-c".into(), format!("{name}={value}")]);
    }
}

fn session_fingerprint(key: &str) -> String {
    hangar_core::ids::sha256_hex(format!("hangar:codex-recall:v1\0{key}").as_bytes())
}

// O ambiente do pool não identifica a conversa. Só o sidecar da mesma vida fornece a chave.
fn session_key(home: &Path, sid: &str, fingerprint: &str) -> Option<String> {
    let dir = super::codex_sidecar::dir(home);
    let sessions = crate::list::discover_other::sidecars(&dir, "codex", &mut Default::default());
    sessions.iter().find_map(|(_, meta)| {
        if meta.get("thread_id")?.as_str()? != sid {
            return None;
        }
        let key = meta.get("key")?.as_str()?;
        (valid_key(key) && session_fingerprint(key) == fingerprint).then(|| key.to_owned())
    })
}

fn valid_key(key: &str) -> bool {
    key.len() == 32 && key.bytes().all(|b| b.is_ascii_hexdigit())
}

fn enabled(home: &Path, key: &str) -> bool {
    valid_key(key) && hangar_memory::settings::enabled(&home.join(".hangar"))
}

fn overrides(program: &str, key: &str, windows: bool) -> Table {
    let base = format!("{program} {MODE} {}", session_fingerprint(key));
    // Mesma origem sintética que o Codex usa em synthetic_layer_path.
    let source = if windows {
        r"C:\<session-flags>\config.toml"
    } else {
        "/<session-flags>/config.toml"
    };
    let mut flags = Table::new();
    let mut state = Table::new();
    for (event, label) in EVENTS {
        let command = match (event, windows) {
            ("UserPromptSubmit", true) => {
                format!("& {base} {EACH_MESSAGE} ; if (-not $?) {{ Write-Output '{FAILURE}' }} ; exit 0")
            }
            ("UserPromptSubmit", false) => format!("{base} {EACH_MESSAGE} || echo \"{FAILURE}\""),
            _ => hangar_harness_hooks::never_blocks(&base, windows),
        };
        // A abertura monta as três camadas e a mensagem do dono espera a escolha das notas; o resto só lê o que o
        // servidor já separou.
        let timeout = match event {
            "SessionStart" => 5,
            "UserPromptSubmit" => 8,
            _ => 2,
        };
        // O Codex confere o JSON canônico do grupo, incluindo o padrão de async.
        let declaration = json!({"event_name":label,"hooks":[
            {"async":false,"command":command,"timeout":timeout,"type":"command"}
        ]});
        let hash = hangar_core::ids::sha256_hex(declaration.to_string().as_bytes());
        let trusted = toml::toml! { trusted_hash = (format!("sha256:{hash}")) };
        state.insert(format!("{source}:{label}:0:0"), trusted.into());
        let group =
            toml::toml! { hooks = [{type = "command", command = (command), timeout = (timeout)}] };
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
    each_message: bool,
    mut request: impl FnMut(&str, Value) -> Option<Value>,
) -> Option<Value> {
    let event: Event = serde_json::from_slice(input).ok()?;
    if event.agent_id.is_some() || event.parent_thread_id.is_some() {
        return None;
    }
    let sid = &event.session_id;
    let output = |event: &str, text: String| json!({"hookSpecificOutput":{"hookEventName":event,"additionalContext":text}});
    if event.hook_event_name == "SessionStart" {
        // Toda origem abre uma conversa nova para o modelo, inclusive o fork.
        let response = request(sid, json!({"action":"brief"}))?;
        let text = hangar_agent_hooks::context_text(&response)?;
        return Some(output("SessionStart", text));
    }
    let name = match event.hook_event_name.as_str() {
        "Interrupt" => "Stop",
        name @ ("UserPromptSubmit" | "PostToolUse" | "Stop") => name,
        _ => return None,
    };
    let markers = marker_base(home).join(MARKERS);
    if each_message
        && name == "UserPromptSubmit"
        && let Some(prompt) = event.prompt.as_deref()
        && let Some(answer) = hangar_agent_hooks::memory_message(home, prompt, |body| request(sid, body))
    {
        hangar_agent_hooks::drop_previous_recall(&markers, sid, |body| request(sid, body));
        return answer.map(|text| output(name, text));
    }
    // Mesma pasta dos marcadores já podados por identidade da conversa.
    let text = hangar_agent_hooks::recall(
        &markers,
        sid,
        name,
        Some(event.turn_id.as_deref()?),
        event.prompt.as_deref(),
        |body| request(sid, body),
    )?;
    Some(output("PostToolUse", text))
}

#[cfg(test)]
mod tests;
