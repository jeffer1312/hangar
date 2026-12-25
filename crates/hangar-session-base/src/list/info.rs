//! A conversa que a linha da lista diz ter: provedor, transcript, fila e chave.
use std::path::{Path, PathBuf};

use hangar_api::session::SessionRow;
use hangar_transcript::InternalInfo;
use hangar_transcript::location::{queue_path, session_key};

pub fn info_of(row: &SessionRow, claude: &Path) -> InternalInfo {
    let provider = if row.provider == "claude" && row.headless { "claude-headless".to_owned() } else { row.provider.clone() };
    InternalInfo {
        provider,
        jsonl: row.jsonl.as_ref().map(PathBuf::from),
        session_key: row.jsonl.as_deref().map(session_key).unwrap_or_default(),
        history: serde_json::json!({"queue": queue_path(claude, &row.name)}),
        // No OpenCode o ator é o mesmo com o terminal aberto: abrir o pane não religa o chat.
        headless: row.provider == "opencode" || matches!(row.provider.as_str(), "codex" | "antigravity") && row.headless,
        lifecycle_id: row.lifecycle_id.clone(),
        cwd: row.cwd.as_deref().filter(|c| !c.is_empty()).map(PathBuf::from),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headless_claude_gets_the_adapter_key() {
        let row: SessionRow = serde_json::from_value(serde_json::json!({"name": "s", "provider": "claude", "headless": true,
            "jsonl": "/c/projects/p/k.jsonl"})).unwrap();
        let info = info_of(&row, Path::new("/c"));
        assert_eq!((info.provider.as_str(), info.headless, info.session_key.as_str()), ("claude-headless", false, "k"));
        let codex: SessionRow = serde_json::from_value(serde_json::json!({"name": "c", "provider": "codex", "headless": true})).unwrap();
        let info = info_of(&codex, Path::new("/c"));
        assert!(info.headless && info.jsonl.is_none() && info.session_key.is_empty());
    }
}
