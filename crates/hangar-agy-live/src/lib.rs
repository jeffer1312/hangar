//! A faixa ao vivo do `agy` com terminal: a ferramenta em curso de um subagente que a statusline diz rodando
//! (`hangar_antigravity::status`), senão a da conversa principal, lidas do rabo dos transcripts; e a falha que encerrou o
//! turno. O servidor as publica no formato do sem terminal, no passo de observação do ator; aqui só se lê, e só o
//! transcript, o retrato e a pasta de subagentes que mudaram.
#![forbid(unsafe_code)]
use std::collections::HashMap;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::{Map, Value};

/// A chamada em curso fica no fim; um transcript longo pesa megabytes. Uma escrita de arquivo maior que isto na
/// última resposta corta a linha dela, e a faixa fica vazia até a saída chegar.
const TAIL: u64 = 256 * 1024;
const ALIVE: &str = "SUBAGENT_STATE_ALIVE";

/// A ferramenta em curso: nome e entrada no formato da faixa ao vivo (`hangar_transcript::agy_live_tool`).
pub type Tool = Option<(String, Map<String, Value>)>;
type Version = (u64, Option<SystemTime>);

/// Os códigos de leitura da faixa: são diagnóstico (`problem_gate::DIAGNOSTIC`), nunca aviso na tela.
pub const TRANSCRIPT_UNREADABLE: &str = "agy_live_transcript_unreadable";
pub const STATUS_UNREADABLE: &str = "agy_live_status_unreadable";
pub const SUBAGENTS_UNREADABLE: &str = "agy_live_subagents_unreadable";

/// O que o rabo de um transcript diz: a ferramenta em curso e a falha que encerrou o turno.
#[derive(Clone, Default)]
struct Scan { tool: Tool, failure: Option<String> }

#[derive(Default)]
pub struct AgyLiveTool {
    read: HashMap<PathBuf, (Version, Scan)>,
    /// Os subagentes rodando, pela versão do retrato da conversa e da pasta de subagentes.
    running: Option<(PathBuf, (Version, Option<Version>), Vec<String>)>,
    /// Última falha de leitura avisada no log: a mesma não se repete até uma leitura dela dar certo.
    warned: Option<&'static str>,
}

impl AgyLiveTool {
    /// A ferramenta em curso; nenhuma fora do turno.
    pub fn tool(&mut self, transcript: &Path, working: bool) -> Tool {
        if !working { self.running = None; return None; }
        let (brain, conversation) = hangar_antigravity::paths::place_of_transcript(transcript)?;
        for sub in self.running_subagents(&brain, &conversation) {
            if let Some(path) = hangar_antigravity::paths::transcript_in(&brain, &sub)
                && let Some(found) = self.scan(&path).and_then(|scan| scan.tool) {
                return Some(found);
            }
        }
        self.scan(transcript).and_then(|scan| scan.tool)
    }

    /// A falha que encerrou o turno da conversa principal (`hangar_transcript::agy_turn_failure`); só com o turno parado.
    pub fn failure(&mut self, transcript: &Path) -> Option<String> { self.scan(transcript)?.failure }

    fn scan(&mut self, path: &Path) -> Option<Scan> {
        let metadata = self.checked(TRANSCRIPT_UNREADABLE, std::fs::metadata(path))?;
        let key = version(&metadata);
        if let Some((seen, scan)) = self.read.get(path) && *seen == key { return Some(scan.clone()); }
        // Leitura que falhou não vira "sem ferramenta" guardada: a próxima rodada tenta de novo.
        let (bytes, cut) = self.checked(TRANSCRIPT_UNREADABLE, tail(path, metadata.len()))?;
        let scan = Scan { tool: hangar_transcript::agy_pending_tool(&bytes, cut), failure: hangar_transcript::agy_turn_failure(&bytes, cut) };
        self.recovered(TRANSCRIPT_UNREADABLE);
        self.read.insert(path.to_owned(), (key, scan.clone()));
        Some(scan)
    }

    /// Os subagentes vivos da conversa que a statusline diz rodando, pelo papel (a statusline não traz o id), do que
    /// escreveu por último para o mais antigo.
    fn running_subagents(&mut self, brain: &Path, conversation: &str) -> Vec<String> {
        use hangar_antigravity::paths::{subagent_descriptor, subagent_ids, subagent_state, subagents_dir, transcript_in};
        let Some(data) = brain.parent() else { return Vec::new() };
        let Some(path) = hangar_antigravity::status::path(data, conversation) else { return Vec::new() };
        let Some(status) = self.checked(STATUS_UNREADABLE, std::fs::metadata(&path)) else { return Vec::new() };
        let folder = self.checked(SUBAGENTS_UNREADABLE, std::fs::metadata(subagents_dir(brain, conversation)));
        let at = (version(&status), folder.as_ref().map(version));
        if let Some((seen, when, ids)) = &self.running && *seen == path && *when == at { return ids.clone(); }
        // Retrato ilegível ou pasta que não lista: nada guardado, a próxima rodada tenta de novo.
        let Some(status) = hangar_antigravity::status::read(data, conversation) else {
            self.warn(STATUS_UNREADABLE, None);
            return Vec::new();
        };
        let roles: Vec<String> = status["subagents"].as_array().into_iter().flatten()
            .filter(|sub| sub["status"] == "running")
            .filter_map(|sub| sub["role"].as_str().map(str::to_owned)).collect();
        let mut ids: Vec<(Option<SystemTime>, String)> = Vec::new();
        if !roles.is_empty() {
            let Some(found) = self.checked(SUBAGENTS_UNREADABLE, subagent_ids(brain, conversation)) else { return Vec::new() };
            ids = found.into_iter()
                .filter(|id| subagent_state(brain, conversation, id).as_deref() == Some(ALIVE))
                .filter(|id| subagent_descriptor(brain, conversation, id)
                    .is_some_and(|descriptor| descriptor["role"].as_str().is_some_and(|role| roles.iter().any(|r| r == role))))
                .map(|id| (transcript_in(brain, &id).and_then(|t| std::fs::metadata(t).ok()).and_then(|m| m.modified().ok()), id))
                .collect();
        }
        ids.sort_by(|a, b| b.0.cmp(&a.0));
        let ids: Vec<String> = ids.into_iter().map(|(_, id)| id).collect();
        self.recovered(STATUS_UNREADABLE);
        self.recovered(SUBAGENTS_UNREADABLE);
        self.running = Some((path, at, ids.clone()));
        ids
    }

    /// Arquivo ausente é o normal (subagente ainda não gravou, statusline ainda não rodou); outra falha vai ao log uma
    /// vez, e de novo só depois que a leitura inteira daquele tipo voltar a dar certo. A faixa segue com o que dá para ler.
    fn checked<T>(&mut self, code: &'static str, result: io::Result<T>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => { self.warn(code, Some(error.kind())); None }
        }
    }

    fn warn(&mut self, code: &'static str, kind: Option<io::ErrorKind>) {
        if self.warned != Some(code) {
            tracing::warn!(code, ?kind, "faixa ao vivo do Antigravity sem um arquivo; segue com o resto");
            self.warned = Some(code);
        }
    }

    fn recovered(&mut self, code: &'static str) {
        if self.warned == Some(code) { self.warned = None; }
    }
}

fn version(metadata: &std::fs::Metadata) -> Version { (metadata.len(), metadata.modified().ok()) }

fn tail(path: &Path, size: u64) -> io::Result<(Vec<u8>, bool)> {
    let mut file = std::fs::File::open(path)?;
    let start = size.saturating_sub(TAIL);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok((bytes, start > 0))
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
        let (name, input) = band.tool(&main, true).unwrap();
        assert_eq!(name, "Bash");
        assert_eq!(input["command"], "sleep 20");
        assert_eq!(band.tool(&main, false), None, "fora do turno a faixa some");
        // O subagente que a statusline diz rodando vence: a principal espera por ele.
        let sub = hangar_antigravity::paths::transcript_in(&brain, SUB).unwrap();
        write_lines(&sub, &[call("ls -la")]);
        let registry = hangar_antigravity::paths::subagents_dir(&brain, MAIN);
        std::fs::create_dir_all(&registry).unwrap();
        std::fs::write(registry.join(format!("{SUB}.json")), json!({"subagentDescriptor": {"typeName": "self", "role": "File Counter"}, "state": "SUBAGENT_STATE_ALIVE"}).to_string()).unwrap();
        hangar_antigravity::status::record(&json!({"conversation_id": MAIN, "agent_state": "working",
            "subagents": [{"name": "self", "role": "File Counter", "status": "running"}]}), &data).unwrap();
        let (_, input) = band.tool(&main, true).unwrap();
        assert_eq!(input["command"], "ls -la");
        // Subagente concluído não segura a faixa.
        hangar_antigravity::status::record(&json!({"conversation_id": MAIN, "agent_state": "working",
            "subagents": [{"name": "self", "role": "File Counter", "status": "completed"}]}), &data).unwrap();
        let (_, input) = band.tool(&main, true).unwrap();
        assert_eq!(input["command"], "sleep 20");
        write_lines(&main, &[call("sleep 20"), json!({"type": "GENERIC", "content": "fim"})]);
        assert_eq!(band.tool(&main, true), None, "chamada com saída não fica na faixa");
    }

    #[test]
    fn a_killed_subagent_never_holds_the_band_and_the_turn_failure_is_read_from_the_main_transcript() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("antigravity-cli");
        let brain = data.join("brain");
        let main = hangar_antigravity::paths::transcript_in(&brain, MAIN).unwrap();
        write_lines(&main, &[json!({"type": "USER_INPUT", "content": "x"}), call("sleep 20")]);
        let sub = hangar_antigravity::paths::transcript_in(&brain, SUB).unwrap();
        write_lines(&sub, &[call("ls -la")]);
        let registry = hangar_antigravity::paths::subagents_dir(&brain, MAIN);
        std::fs::create_dir_all(&registry).unwrap();
        std::fs::write(registry.join(format!("{SUB}.json")), json!({"subagentDescriptor": {"typeName": "self", "role": "File Counter"}, "state": "SUBAGENT_STATE_KILLED"}).to_string()).unwrap();
        hangar_antigravity::status::record(&json!({"conversation_id": MAIN, "agent_state": "working",
            "subagents": [{"name": "self", "role": "File Counter", "status": "running"}]}), &data).unwrap();
        let mut band = AgyLiveTool::default();
        let (_, input) = band.tool(&main, true).unwrap();
        assert_eq!(input["command"], "sleep 20", "subagente encerrado não segura a faixa");
        assert_eq!(band.failure(&main), None);
        write_lines(&main, &[json!({"type": "USER_INPUT", "content": "x"}), json!({"type": "ERROR_MESSAGE", "error": "API error (attempt 1): RESOURCE_EXHAUSTED. Resets in 1h."})]);
        assert_eq!(band.failure(&main).as_deref(), Some("Cota do Antigravity esgotada; volta em 1h"));
    }
}
