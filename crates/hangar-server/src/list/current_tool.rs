//! A ferramenta em uso na linha `working` (`current_tool`). Sem terminal e Codex: da vista do ator; Antigravity com
//! terminal: do ator do terminal; Claude com terminal, Pi, omp e Kimi: da cauda do transcript, com cache por versão.
//! Só entra na linha a mesma ferramenta em duas rodadas inteiras seguidas: chamada rápida não reenvia a lista.
use std::collections::BTreeMap;
use std::path::Path;

use hangar_api::session::{CurrentTool, SessionRow};
use serde_json::Value;

use super::capped::Capped;
use super::facts_files::{FileKey, file_key};
use crate::transcript::Provider;

struct Read { jsonl: String, version: Option<FileKey>, provider: String, tool: Option<CurrentTool> }

/// Por sessão: a última leitura do transcript e a ferramenta da última rodada inteira.
#[derive(Default)]
pub struct ToolSource { read: Capped<String, Read>, last: Capped<String, CurrentTool> }

impl ToolSource {
    /// Remove o estado da sessão encerrada.
    pub fn forget(&mut self, name: &str) {
        self.read.remove(name);
        self.last.remove(name);
    }

    /// `views`: retrato do runtime por nome. `whole`: rodada inteira, a única que conta como volta; a parcial (arquivo
    /// que mudou) só repete o que já entrou.
    pub fn fill(&mut self, rows: &mut [SessionRow], views: Option<&BTreeMap<String, Value>>, whole: bool) {
        for row in rows.iter_mut() {
            let candidate = if row.state == "working" { self.candidate(row, views) } else { None };
            let shown = candidate.as_ref().filter(|c| self.last.peek(&row.name) == Some(*c)).cloned();
            if whole {
                match candidate {
                    Some(tool) => self.last.insert(row.name.clone(), tool),
                    None => { self.last.remove(&row.name); }
                }
            }
            row.current_tool = shown;
        }
    }

    fn candidate(&mut self, row: &mut SessionRow, views: Option<&BTreeMap<String, Value>>) -> Option<CurrentTool> {
        if row.headless || row.provider == "codex" {
            let view = views?.get(&row.name).filter(|s| s["error"].is_null() && s["view"]["alive"] == true)?;
            return serde_json::from_value(view["view"]["current_tool"].clone()).ok();
        }
        match row.provider.as_str() {
            "claude" | "pi" | "omp" | "kimi" => self.from_transcript(row),
            // Antigravity com terminal: o ator do terminal já leu a faixa do `agy`.
            "antigravity" => row.current_tool.take(),
            _ => None,
        }
    }

    fn from_transcript(&mut self, row: &SessionRow) -> Option<CurrentTool> {
        let jsonl = row.jsonl.as_deref().filter(|j| !j.is_empty())?;
        let provider = Provider::parse(&row.provider)?;
        let meta = match std::fs::metadata(jsonl) {
            Ok(meta) => meta,
            Err(error) => { unreadable(&row.name, &error); return None; }
        };
        // Sem versão não há como saber se mudou: relê.
        let version = file_key(&meta);
        if let Some(read) = self.read.get(&row.name)
            && version.is_some() && read.jsonl == jsonl && read.version == version && read.provider == row.provider { return read.tool.clone(); }
        match hangar_transcript::current_tool::pending_in_transcript(provider, Path::new(jsonl)) {
            Ok(tool) => {
                self.read.insert(row.name.clone(), Read { jsonl: jsonl.to_owned(), version, provider: row.provider.clone(), tool: tool.clone() });
                tool
            }
            Err(error) => { unreadable(&row.name, &error); None }
        }
    }
}

/// Transcript ausente é o que ainda não nasceu; o resto deixa a linha sem a ferramenta e vai ao diário.
fn unreadable(name: &str, error: &std::io::Error) {
    if error.kind() != std::io::ErrorKind::NotFound {
        super::facts::note("rust.list_tool_unreadable", name, format!("list_tool_unreadable:{:?}", error.kind()), "ferramenta em uso ilegível");
    }
}

/// Depois de tudo que ainda mexe no estado (pergunta segurada pelo plugin): fora de `working`, sem ferramenta.
pub fn only_working(rows: &mut [SessionRow]) {
    for row in rows.iter_mut().filter(|r| r.state != "working") { row.current_tool = None; }
}
