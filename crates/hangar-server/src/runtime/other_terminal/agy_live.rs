//! A faixa ao vivo do `agy` com terminal, no mesmo formato do sem terminal: a ferramenta em curso de um subagente que a
//! statusline diz rodando (`hangar_antigravity::status`), senão a da conversa principal, lidas do rabo dos transcripts.
//! Roda no passo de observação do ator; só relê o transcript que mudou.
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::{Map, Value};

/// A chamada em curso fica no fim; um transcript longo pesa megabytes.
const TAIL: u64 = 256 * 1024;

type Tool = Option<(String, Map<String, Value>)>;

#[derive(Default)]
pub struct AgyLiveTool {
    read: HashMap<PathBuf, ((u64, Option<SystemTime>), Tool)>,
}

impl AgyLiveTool {
    /// O texto do evento `ferramenta` (`{"nome","input"}`); vazio fora do turno ou sem ferramenta em curso.
    pub fn text(&mut self, transcript: &Path, working: bool) -> String {
        if !working { self.read.clear(); return String::new(); }
        let Some((brain, conversation)) = hangar_antigravity::paths::place_of_transcript(transcript) else { return String::new() };
        let mut tool = None;
        for sub in running_subagents(&brain, &conversation) {
            if let Some(path) = hangar_antigravity::paths::transcript_in(&brain, &sub) && let Some(found) = self.pending(&path) {
                tool = Some(found);
                break;
            }
        }
        match tool.or_else(|| self.pending(transcript)) {
            Some((name, input)) => crate::runtime::antigravity::live_tool(&name, input),
            None => String::new(),
        }
    }

    fn pending(&mut self, path: &Path) -> Tool {
        let metadata = std::fs::metadata(path).ok()?;
        let key = (metadata.len(), metadata.modified().ok());
        if let Some((seen, tool)) = self.read.get(path) && *seen == key { return tool.clone(); }
        let tool = tail(path, metadata.len()).and_then(|(bytes, cut)| hangar_transcript::agy_pending_tool(&bytes, cut));
        self.read.insert(path.to_owned(), (key, tool.clone()));
        tool
    }
}

fn tail(path: &Path, size: u64) -> Option<(Vec<u8>, bool)> {
    let mut file = std::fs::File::open(path).ok()?;
    let start = size.saturating_sub(TAIL);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    Some((bytes, start > 0))
}

/// Os subagentes da conversa que a statusline diz rodando, pelo papel (a statusline não traz o id do subagente).
fn running_subagents(brain: &Path, conversation: &str) -> Vec<String> {
    use hangar_antigravity::paths::{subagent_descriptor, subagent_ids};
    let Some(status) = brain.parent().and_then(|data| hangar_antigravity::status::read(data, conversation)) else { return Vec::new() };
    let roles: Vec<&str> = status["subagents"].as_array().into_iter().flatten()
        .filter(|sub| sub["status"] == "running")
        .filter_map(|sub| sub["role"].as_str()).collect();
    if roles.is_empty() { return Vec::new(); }
    subagent_ids(brain, conversation).unwrap_or_default().into_iter()
        .filter(|id| subagent_descriptor(brain, conversation, id)
            .is_some_and(|descriptor| descriptor["role"].as_str().is_some_and(|role| roles.contains(&role))))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const MAIN: &str = "46681654-ba5a-46ec-a3c2-46e13eb2fafc";
    const SUB: &str = "11111111-2222-3333-4444-555555555555";

    fn write_lines(path: &Path, values: &[Value]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, values.iter().map(|v| format!("{v}\n")).collect::<String>()).unwrap();
    }

    fn call(command: &str) -> Value {
        json!({"type": "PLANNER_RESPONSE", "tool_calls": [{"name": "run_command", "args": {"CommandLine": command, "Cwd": "/w"}}]})
    }

    #[test]
    fn the_band_shows_the_running_subagent_tool_then_the_main_one_and_clears_out_of_the_turn() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("antigravity-cli");
        let brain = data.join("brain");
        let main = hangar_antigravity::paths::transcript_in(&brain, MAIN).unwrap();
        write_lines(&main, &[json!({"type": "USER_INPUT", "content": "x"}), call("sleep 20")]);
        let mut band = AgyLiveTool::default();
        let text: Value = serde_json::from_str(&band.text(&main, true)).unwrap();
        assert_eq!(text["nome"], "Bash");
        assert_eq!(text["input"]["command"], "sleep 20");
        assert_eq!(band.text(&main, false), "", "fora do turno a faixa some");
        // O subagente que a statusline diz rodando vence: a principal espera por ele.
        let sub = hangar_antigravity::paths::transcript_in(&brain, SUB).unwrap();
        write_lines(&sub, &[call("ls -la")]);
        let registry = hangar_antigravity::paths::subagents_dir(&brain, MAIN);
        std::fs::create_dir_all(&registry).unwrap();
        std::fs::write(registry.join(format!("{SUB}.json")), json!({"subagentDescriptor": {"typeName": "self", "role": "File Counter"}, "state": "SUBAGENT_STATE_ALIVE"}).to_string()).unwrap();
        hangar_antigravity::status::record(&json!({"conversation_id": MAIN, "agent_state": "working",
            "subagents": [{"name": "self", "role": "File Counter", "status": "running"}]}), &data).unwrap();
        let text: Value = serde_json::from_str(&band.text(&main, true)).unwrap();
        assert_eq!(text["input"]["command"], "ls -la");
        // Subagente concluído não segura a faixa.
        hangar_antigravity::status::record(&json!({"conversation_id": MAIN, "agent_state": "working",
            "subagents": [{"name": "self", "role": "File Counter", "status": "completed"}]}), &data).unwrap();
        let text: Value = serde_json::from_str(&band.text(&main, true)).unwrap();
        assert_eq!(text["input"]["command"], "sleep 20");
        write_lines(&main, &[call("sleep 20"), json!({"type": "GENERIC", "content": "fim"})]);
        assert_eq!(band.text(&main, true), "", "chamada com saída não fica na faixa");
    }
}
