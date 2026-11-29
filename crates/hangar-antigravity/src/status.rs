//! O estado da conversa pela statusline do `agy` com terminal: a janela de contexto, o modelo, o modo, o estado e os
//! subagentes que o binário oficial passa ao comando do `statusLine`. O `transcript_full.jsonl` não diz a janela.
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

pub const DIR: &str = "hangar-status";

/// O arquivo da conversa dentro da pasta de dados da conta; `None` para id que não é UUID.
pub fn path(data_dir: &Path, conversation: &str) -> Option<PathBuf> {
    crate::paths::valid_conversation_id(conversation).then(|| data_dir.join(DIR).join(format!("{conversation}.json")))
}

/// Guarda o retrato da conversa; `false` sem conversa (antes do primeiro pedido) ou sem mudança.
pub fn record(payload: &Value, data_dir: &Path) -> io::Result<bool> {
    let Some(path) = payload["conversation_id"].as_str().and_then(|id| path(data_dir, id)) else { return Ok(false) };
    let window = &payload["context_window"];
    let snapshot = json!({
        "model": payload["model"]["id"],
        "cycle_mode": payload["cycle_mode"],
        "agent_state": payload["agent_state"],
        "context_window_size": window["context_window_size"],
        "used_percentage": window["used_percentage"],
        "subagents": payload["subagents"],
    });
    if read_at(&path).is_some_and(|saved| saved == snapshot) { return Ok(false) }
    if let Some(dir) = path.parent() { std::fs::create_dir_all(dir)?; }
    let mut bytes = serde_json::to_vec(&snapshot).map_err(io::Error::other)?;
    bytes.push(b'\n');
    hangar_core::fs::atomic_write(&path, &bytes)?;
    Ok(true)
}

/// O último retrato da conversa; `None` sem arquivo ou com arquivo fora do formato.
pub fn read(data_dir: &Path, conversation: &str) -> Option<Value> { read_at(&path(data_dir, conversation)?) }

fn read_at(path: &Path) -> Option<Value> {
    serde_json::from_slice::<Value>(&std::fs::read(path).ok()?).ok().filter(Value::is_object)
}

/// A janela de contexto do modelo da conversa, em tokens.
pub fn window(status: &Value) -> Option<u64> { status["context_window_size"].as_u64().filter(|size| *size > 0) }

#[cfg(test)]
mod tests {
    use super::*;

    const PAYLOAD: &str = include_str!("../tests/fixtures/agy-statusline.json");
    const ID: &str = "46681654-ba5a-46ec-a3c2-46e13eb2fafc";

    fn payload() -> Value {
        let mut payload: Value = serde_json::from_str(PAYLOAD).unwrap();
        payload["conversation_id"] = json!(ID);
        payload
    }

    #[test]
    fn the_status_line_gives_the_context_window_of_the_conversation() {
        let dir = tempfile::tempdir().unwrap();
        assert!(record(&payload(), dir.path()).unwrap());
        assert!(!record(&payload(), dir.path()).unwrap(), "o mesmo retrato não regrava");
        let status = read(dir.path(), ID).unwrap();
        assert_eq!(window(&status), Some(1_048_576));
        assert_eq!(status["agent_state"], "idle");
        let mut working = payload();
        working["agent_state"] = json!("working");
        working["subagents"] = json!([{"name": "self", "role": "File Counter", "status": "running"}]);
        assert!(record(&working, dir.path()).unwrap());
        assert_eq!(read(dir.path(), ID).unwrap()["subagents"][0]["status"], "running");
    }

    #[test]
    fn without_a_conversation_nothing_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let mut early = payload();
        early["conversation_id"] = json!("");
        assert!(!record(&early, dir.path()).unwrap());
        early["conversation_id"] = json!("../../etc");
        assert!(!record(&early, dir.path()).unwrap());
        assert!(!dir.path().join(DIR).exists());
        assert_eq!(window(&json!({"context_window_size": 0})), None);
    }
}
