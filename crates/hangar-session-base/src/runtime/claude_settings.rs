//! O `settings.json` do Claude como o CLI o lê, para quem só o consulta.
use std::path::Path;

use hangar_core::orq_codec::codec;
use hangar_transcript::py;
use serde_json::{Map, Value};

/// O `settings.json` principal, de onde o espelho das contas copia: ilegível = `None`.
pub fn main_claude_settings(home: &Path) -> Option<Map<String, Value>> { claude_settings_at(&home.join(".claude/settings.json")) }

/// Ausente ou vazio vale objeto vazio; ilegível, inválido ou que não é objeto, `None`.
pub fn claude_settings_at(path: &Path) -> Option<Map<String, Value>> {
    match std::fs::read_to_string(path) {
        Ok(raw) if py::strip(&raw).is_empty() => Some(Map::new()),
        Ok(raw) => match codec::loads(py::strip(&raw))? {
            Value::Object(map) => Some(map),
            other => { codec::discard(other); None }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(Map::new()),
        Err(_) => None,
    }
}
