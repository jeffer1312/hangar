//! Modelo e esforço em uso numa sessão Claude, numa ordem só para todos os leitores (lista, reabertura, cura).
//! Esforço: a statusline desta vida, a última saída do `/effort` ou do `/model` no transcript, o
//! `CLAUDE_CODE_EFFORT_LEVEL` do processo, o da abertura. Modelo: o da statusline desta vida; sem ela, quem
//! chama fica com o que já tinha (o transcript não traz o `[1m]` da escolha).
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use hangar_transcript::effort::Scan;

use super::facts_files;
use super::procs::ProcessView;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionChoices {
    /// A linha inteira da statusline, quando ela é desta vida.
    pub line: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
}

#[derive(Default)]
pub struct Inputs<'a> {
    pub conversation: Option<&'a str>,
    pub config_dirs: &'a [PathBuf],
    /// Época em s.
    pub now: f64,
    /// Começo desta vida da sessão: statusline mais velha é de outra vida e não vale.
    pub life_start: Option<f64>,
    pub transcript: Option<&'a Path>,
    pub agent_pid: Option<i64>,
    pub opened_effort: Option<&'a str>,
}

pub fn session_choices(inputs: &Inputs<'_>) -> SessionChoices {
    let published = facts_files::published_status(inputs.conversation, inputs.config_dirs, inputs.now)
        .filter(|published| this_life(published, inputs));
    let mut choices = published
        .map(|p| SessionChoices { line: Some(p.line), model: p.model, effort: p.effort })
        .unwrap_or_default();
    if choices.effort.is_none() { choices.effort = inputs.transcript.and_then(transcript_effort); }
    if choices.effort.is_none() { choices.effort = inputs.agent_pid.and_then(process_effort); }
    if choices.effort.is_none() {
        choices.effort = inputs.opened_effort.filter(|effort| !effort.is_empty()).map(str::to_owned);
    }
    choices
}

fn this_life(published: &facts_files::Published, inputs: &Inputs<'_>) -> bool {
    let Some(start) = inputs.life_start else { return true };
    let fresh = published.ts.is_some_and(|ts| ts >= start && ts <= inputs.now + 5.0);
    if !fresh {
        tracing::debug!(conversation = inputs.conversation, ts = published.ts, start, "statusline de outra vida da sessão; o esforço vem das outras fontes");
    }
    fresh
}

/// Leituras por transcript, continuadas pela versão do arquivo.
static SCANS: LazyLock<Mutex<HashMap<PathBuf, Scan>>> = LazyLock::new(Default::default);
const SCANS_MAX: usize = 512;

fn transcript_effort(path: &Path) -> Option<String> {
    let mut scans = SCANS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let previous = scans.remove(path).unwrap_or_default();
    let mut unmatched = Vec::new();
    let scan = match previous.advance(path, &mut unmatched) {
        Ok(scan) => scan,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => {
            tracing::warn!(code = "session_effort_transcript_unreadable", kind = ?error.kind(), "transcript ilegível para o esforço");
            return None;
        }
    };
    for text in unmatched {
        tracing::warn!(code = "session_effort_unmatched", output = %text, "saída do /effort ou do /model sem esforço reconhecível");
    }
    let effort = scan.effort.clone();
    if scans.len() >= SCANS_MAX { scans.clear(); }
    scans.insert(path.to_owned(), scan);
    effort
}

fn process_effort(pid: i64) -> Option<String> {
    let value = super::procs::SystemProcs::default().env_var(pid, "CLAUDE_CODE_EFFORT_LEVEL").ok().flatten()?;
    let value = value.to_string_lossy().trim().to_ascii_lowercase();
    (!value.is_empty()).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn the_effort_follows_the_order_of_the_sources() {
        let tmp = tempfile::tempdir().unwrap();
        let dirs = [tmp.path().to_owned()];
        let transcript = tmp.path().join("c.jsonl");
        write(&transcript, &format!("{}\n", serde_json::json!({"type": "user",
            "message": {"content": "<local-command-stdout>Set effort level to xhigh</local-command-stdout>"}})));
        let inputs = |life_start| Inputs { conversation: Some("c"), config_dirs: &dirs, now: 1000.0, life_start,
            transcript: Some(&transcript), opened_effort: Some("low"), ..Default::default() };
        assert_eq!(session_choices(&inputs(None)).effort.as_deref(), Some("xhigh"), "sem statusline, o transcript");
        write(&tmp.path().join(".hangar-status/c.json"), r#"{"line": "L", "model": "opus[1m]", "effort": "max", "ts": 900}"#);
        let choices = session_choices(&inputs(Some(800.0)));
        assert_eq!((choices.model.as_deref(), choices.effort.as_deref(), choices.line.as_deref()), (Some("opus[1m]"), Some("max"), Some("L")));
        let old_life = session_choices(&inputs(Some(950.0)));
        assert_eq!((old_life.model, old_life.effort.as_deref(), old_life.line), (None, Some("xhigh"), None), "statusline de outra vida não vale");
        let opened = session_choices(&Inputs { transcript: None, ..inputs(Some(950.0)) });
        assert_eq!(opened.effort.as_deref(), Some("low"), "por último, o da abertura");
    }
}
