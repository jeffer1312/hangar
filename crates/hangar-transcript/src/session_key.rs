//! O id da conversa pelo caminho do transcript, igual para quem lista, busca ou resume.
use std::path::Path;

/// `models.session_key`: o session id do transcript. Kimi grava todo transcript como `wire.jsonl`
/// (a chave é a pasta da sessão) e o rollout do Codex leva data antes do id.
pub fn session_key(jsonl: &str) -> String {
    let p = Path::new(jsonl);
    let name = |p: Option<&Path>| p.and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // Antigravity: `brain/<id>/.system_generated/logs/transcript_full.jsonl`.
    if let Some(id) = hangar_antigravity::paths::conversation_of_transcript(p) {
        return id;
    }
    if name(Some(p)) == "wire.jsonl" && name(p.parent().and_then(Path::parent)) == "agents" {
        return name(p.parent().and_then(Path::parent).and_then(Path::parent));
    }
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    // `^rollout-.*-<uuid>$`: depois de `rollout-` ainda vem um `-` antes do id.
    if stem.starts_with("rollout-") && stem.len() >= 36 && stem.is_char_boundary(stem.len() - 36) {
        let (head, id) = stem.split_at(stem.len() - 36);
        if head.len() > "rollout-".len() && head.ends_with('-') && is_uuid(id) {
            return id.to_owned();
        }
    }
    stem
}

fn is_uuid(s: &str) -> bool {
    let groups: Vec<&str> = s.split('-').collect();
    groups.iter().map(|g| g.len()).eq([8, 4, 4, 4, 12]) && groups.iter().all(|g| g.chars().all(|c| c.is_ascii_hexdigit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_key_matches_the_python_layouts() {
        assert_eq!(session_key("/c/projects/x/0c657c79-1745-406b-a97f-bbbf5402ff19.jsonl"), "0c657c79-1745-406b-a97f-bbbf5402ff19");
        assert_eq!(session_key("/k/sessions/wd/sid-1/agents/main/wire.jsonl"), "sid-1");
        assert_eq!(session_key("/x/rollout-2026-10-12T10-00-00-0199a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b.jsonl"),
                   "0199a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b");
        assert_eq!(session_key("/x/rollout-sem-id.jsonl"), "rollout-sem-id");
        assert_eq!(session_key("/x/rollout-0199a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b.jsonl"),
                   "rollout-0199a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b", "sem nada entre `rollout-` e o id, como o regex do Python");
    }
}
