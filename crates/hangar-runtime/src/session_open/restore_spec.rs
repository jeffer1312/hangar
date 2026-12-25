//! O spec, a conversa e o modo de permissão com que uma sessão caída reabre.
use std::path::Path;

use super::restore_snapshot::Entry;
use super::{AgentProvider, Surface};

/// O spec com que a sessão volta: o gravado, com o modo da hora em que caiu. No Codex o modo
/// é o que a TUI gravou no sidecar (`record::live`); no Claude, o que a fotografia viu.
pub fn spec_for_restore(home: &Path, key: &str, entry: &Entry) -> Result<super::SessionSpec, &'static str> {
    let read = if entry.provider == AgentProvider::Codex { super::record::live(home, &entry.name) } else { super::record::read(home, key) };
    let mut spec = read.map_err(|_| "restore_spec_unreadable")?.filter(|s| s.key == key).ok_or("restore_no_spec")?;
    if spec.provider == AgentProvider::Claude && let Some(mode) = entry.permission_mode.as_deref().and_then(super::PermissionMode::claude) {
        spec.permission_mode = Some(mode);
    }
    Ok(spec)
}

/// A conversa em que a sessão volta: a do Codex mora no sidecar dele (o lançador a atualiza).
fn restore_conversation(home: &Path, entry: &Entry) -> Option<String> {
    if entry.provider != AgentProvider::Codex { return entry.conversation.clone(); }
    let meta = crate::runtime::codex_sidecar::read(&crate::runtime::codex_sidecar::path(&crate::runtime::codex_sidecar::dir(home), &entry.name)).ok()??;
    meta.get("thread_id").and_then(|t| t.as_str()).filter(|t| !t.is_empty()).map(str::to_owned).or_else(|| entry.conversation.clone())
}

/// A abertura que traz a sessão de volta: o spec dela, na conversa em que estava, como a mesma sessão
/// (grupo, fila e par do nome ficam).
pub fn resolved_for(home: &Path, server_projects: &Path, key: &str, entry: &Entry) -> Result<super::Resolved, String> {
    let mut spec = spec_for_restore(home, key, entry)?;
    // A do OpenCode só chega aqui quando a mudança de máquina a parou: volta também sem terminal.
    if spec.surface != Surface::Terminal && spec.provider != AgentProvider::OpenCode { return Err("restore_no_spec".into()); }
    spec.name = entry.name.clone();
    let conversation = restore_conversation(home, entry).ok_or("restore_no_conversation")?;
    if spec.provider == AgentProvider::Claude && !super::claude::transcript(&spec, &conversation, server_projects).is_file() {
        return Err("restore_transcript_missing".into());
    }
    Ok(super::Resolved { spec, warnings: Vec::new(), provider_source: None, initial_prompt: None, remember_provider: false, previous_non_plan: None,
        resume: Some(conversation), fork: None, restore: true })
}

pub fn resolve_orphan(home: &Path, projects: &Path, key: &str, entry: &Entry) -> Result<super::Resolved, String> {
    let mut resolved = resolved_for(home, projects, key, entry)?;
    // A fotografia de antes da atualização não tem o caminho: no Claude ele sai do spec e da conversa, que o
    // `resolved_for` já conferiu existir.
    let derived = (resolved.spec.provider == AgentProvider::Claude).then(|| resolved.resume.as_deref()
        .map(|conversation| super::claude::transcript(&resolved.spec, conversation, projects).to_string_lossy().into_owned())).flatten();
    let transcript = entry.transcript.clone().filter(|path| Path::new(path).is_file())
        .or(derived.filter(|path| Path::new(path).is_file())).ok_or("restore_transcript_missing")?;
    let transcript = transcript.as_str();
    match resolved.spec.provider {
        // O modo da fotografia pode ser velho: vale o último que a própria conversa gravou.
        AgentProvider::Claude => {
            let found = last_claude_mode(Path::new(transcript)).unwrap_or_else(|error| {
                tracing::warn!(code = "restore_mode_unreadable", kind = ?error.kind(), session = %entry.name, "o modo da conversa não foi lido");
                None
            });
            let mode = found.as_deref().and_then(super::PermissionMode::claude).ok_or("restore_permission_unconfirmed")?;
            resolved.spec.permission_mode = Some(mode);
        }
        AgentProvider::Codex => {
            let path = crate::runtime::codex_sidecar::path(&crate::runtime::codex_sidecar::dir(home), &entry.name);
            let meta = crate::runtime::codex_sidecar::read(&path).ok().flatten()
                .filter(|meta| meta.get("key").and_then(serde_json::Value::as_str) == Some(key)
                    && meta.get(crate::runtime::codex_sidecar::PERMISSION_UNKNOWN).is_none_or(serde_json::Value::is_null)
                    && meta.get("thread_id").and_then(serde_json::Value::as_str) == resolved.resume.as_deref()
                    && meta.get("rollout_path").and_then(serde_json::Value::as_str) == Some(transcript))
                .ok_or("restore_permission_unconfirmed")?;
            let stored = meta.get("permission_mode").and_then(serde_json::Value::as_str).ok_or("restore_permission_unconfirmed")?;
            let (turn, _) = crate::runtime::codex_relaunch::rollout_mode(Path::new(transcript)).ok().flatten()
                .ok_or("restore_permission_unconfirmed")?;
            if hangar_codex::permission::least(turn, stored) != Some("Ask for approval") {
                return Err("restore_permission_unconfirmed".into());
            }
            resolved.spec.permission_mode = Some(super::PermissionMode::AskForApproval);
        }
        AgentProvider::Antigravity | AgentProvider::OpenCode => return Err("restore_permission_unconfirmed".into()),
        _ => {}
    }
    Ok(resolved)
}

/// O último `permission-mode` que o Claude Code gravou na conversa.
/// Lido de trás para a frente em blocos: a conversa pode ter centenas de MB e o registro costuma estar no fim.
fn last_claude_mode(transcript: &Path) -> std::io::Result<Option<String>> {
    use std::io::{Read, Seek, SeekFrom};
    const CHUNK: u64 = 256 * 1024;
    let mut file = std::fs::File::open(transcript)?;
    let mut end = file.metadata()?.len();
    let mut tail: Vec<u8> = Vec::new();
    while end > 0 {
        let start = end.saturating_sub(CHUNK);
        let mut chunk = vec![0; (end - start) as usize];
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut chunk)?;
        chunk.extend_from_slice(&tail);
        // A primeira linha do bloco pode estar cortada: só é lida quando o bloco seguinte a completar.
        let cut = if start == 0 { 0 } else { chunk.iter().position(|b| *b == b'\n').map_or(chunk.len(), |i| i + 1) };
        let found = chunk[cut..].split(|b| *b == b'\n').rev().filter(|line| line.windows(17).any(|w| w == b"\"permission-mode\""))
            .find_map(|line| {
                let value: serde_json::Value = serde_json::from_slice(line).ok()?;
                (value["type"] == "permission-mode").then(|| value["permissionMode"].as_str().map(str::to_owned)).flatten()
            });
        if found.is_some() { return Ok(found); }
        tail = chunk[..cut].to_vec();
        end = start;
    }
    Ok(None)
}
