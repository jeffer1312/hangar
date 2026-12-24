//! Contexto e modelo da sessão Antigravity com terminal: o uso vem do `transcript_full.jsonl` (a última
//! `PLANNER_RESPONSE`), o modelo vem do rodapé do `agy` publicado pelo ator, que já mostra a troca por `/model`
//! antes da próxima resposta.
//!
//! A janela do modelo vem da statusline do `agy` (`hangar_antigravity::status`, gravada ao lado da conversa); sem ela,
//! do cache do models.dev (`costs::pricing::context_window`). Modelo fora dos dois leva `window: 0`, e as telas mostram
//! o número sem porcentagem.
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use hangar_api::session::{ContextUse, SessionRow, UsageWindow};
use serde_json::Value;

use super::capped::Capped;
use super::facts_files::{FileKey, file_key};

/// A última resposta fica no fim; um transcript longo pesa megabytes.
const TAIL: u64 = 512 * 1024;

/// Uso e id do modelo da última resposta com tokens.
pub type Reading = Option<(u64, Option<String>)>;

/// O modelo do retrato do ator (`{"name","effort"}`) como id do `agy` (`gemini-4-neon-low`).
pub fn footer_model(value: &Value) -> Option<String> {
    let name = value["name"].as_str().filter(|name| !name.trim().is_empty())?;
    let footer = crate::terminal_state::AgyFooter {
        mode: None,
        model: name.to_owned(),
        effort: value["effort"].as_str().filter(|effort| !effort.is_empty()).map(str::to_owned),
    };
    Some(footer.model_id())
}

/// O modelo da linha: o do rodapé, escrito como o id real quando o transcript respondeu com o mesmo.
pub fn row_model(footer: Option<&str>, answered: Option<&str>) -> Option<String> {
    use crate::terminal_state::agy_model_key;
    match (footer, answered) {
        (Some(footer), Some(answered)) if agy_model_key(answered) == footer => Some(answered.to_owned()),
        (Some(footer), _) => Some(footer.to_owned()),
        (None, answered) => answered.map(str::to_owned),
    }
}

/// A última `PLANNER_RESPONSE` com tokens no rabo do transcript: contexto = entrada + cache lido (o
/// `input_tokens` do `agy` não inclui o cache).
pub fn read(path: &Path) -> std::io::Result<Reading> {
    let mut file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    let start = size.saturating_sub(TAIL);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(last_response(&bytes, start > 0))
}

fn last_response(bytes: &[u8], cut: bool) -> Reading {
    let lines: Vec<&[u8]> = bytes.split(|b| *b == b'\n').collect();
    for (index, line) in lines.iter().enumerate().rev() {
        // A primeira linha de um rabo cortado é pedaço de outra.
        if cut && index == 0 { continue; }
        if !line.windows(b"PLANNER_RESPONSE".len()).any(|part| part == b"PLANNER_RESPONSE") { continue; }
        let Ok(Value::Object(record)) = serde_json::from_slice::<Value>(line) else { continue };
        if record.get("type").and_then(Value::as_str) != Some("PLANNER_RESPONSE") { continue; }
        let tokens = |key: &str| record.get(key).and_then(Value::as_u64);
        let (input, cache) = (tokens("input_tokens"), tokens("cache_read_tokens"));
        // Versões antigas gravam os campos nulos: essa resposta não diz o contexto.
        if input.is_none() && cache.is_none() { continue; }
        let used = input.unwrap_or(0).saturating_add(cache.unwrap_or(0));
        let model = record.get("model").and_then(Value::as_str).filter(|model| !model.is_empty()).map(str::to_owned);
        return Some((used, model));
    }
    None
}

/// O modelo da statusline (`Gemini 3.8 Flash (Low)`, `Orchestrator (Neon)`) e o da linha (`gemini-3.8-flash-low`,
/// `gemini-pro-orchestrator-neon`) são o mesmo quando um nome, só com letras e números, contém o outro.
fn same_model(status: Option<&str>, row: Option<&str>) -> bool {
    let key = |text: &str| text.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect::<String>();
    match (status.map(key), row.map(key)) {
        (Some(status), Some(row)) if !status.is_empty() && !row.is_empty() => row.contains(&status) || status.contains(&row),
        _ => false,
    }
}

/// O contexto e a janela que o agente disse ao ator, no retrato dele.
pub fn live_usage(view: &Value) -> Option<ContextUse> {
    let usage = &view["token_usage"];
    Some(ContextUse { used: usage["used"].as_u64().filter(|used| *used > 0)?, window: usage["size"].as_u64()?, compact_at: None })
}

/// As janelas de uso que o agente disse ao ator. A que já virou sai: a sessão parada não relê, e o número era do período
/// anterior.
pub fn live_windows(view: &Value, now: f64) -> Vec<UsageWindow> {
    view["usage_windows"].as_array().into_iter().flatten()
        .filter_map(|window| serde_json::from_value::<UsageWindow>(window.clone()).ok())
        .filter(|window| window.reset_ts.is_none_or(|at| at > now)).collect()
}

/// Uma leitura por versão do arquivo: a lista roda a cada 1,5 s e o transcript só muda por resposta.
#[derive(Default)]
pub struct AgyContextCache {
    entries: Capped<String, (Option<FileKey>, Reading)>,
    /// A janela e o modelo que a statusline gravou, por arquivo (`hangar-status/<id>.json`) e versão dele.
    windows: Capped<std::path::PathBuf, (FileKey, Option<(u64, Option<String>)>)>,
    /// Último `(jsonl, status_path)` visto por nome de sessão, para limpar entradas quando a sessão fecha.
    by_name: Capped<String, (String, Option<std::path::PathBuf>)>,
}

impl AgyContextCache {
    /// Remove do cache os caminhos associados à sessão encerrada `name`.
    pub fn forget(&mut self, name: &str) {
        if let Some((jsonl, status_path)) = self.by_name.remove(name) {
            self.entries.remove(&jsonl);
            if let Some(path) = status_path { self.windows.remove(&path); }
        }
    }

    /// Preenche `context` e `model` da linha; `row.model` chega com o do rodapé (ou vazio).
    /// `live` é o retrato do ator sem terminal: o ACP diz o modelo escolhido e o contexto com a janela.
    pub fn decorate(&mut self, row: &mut SessionRow, pricing_dir: &Path, live: Option<&Value>) {
        let live = live.filter(|view| view["alive"] == true);
        if let Some(model) = live.and_then(|view| view["current_model"].as_str()).filter(|m| !m.is_empty()) {
            row.model = Some(model.to_owned());
        }
        let acp = live.and_then(live_usage);
        // Com modelo e contexto do ACP, o rabo do transcript não acrescenta nada.
        if acp.is_none() || row.model.is_none() {
            if let Some(jsonl) = row.jsonl.clone().filter(|jsonl| !jsonl.is_empty()) { self.from_transcript(row, pricing_dir, jsonl); }
        }
        if acp.is_some() { row.context = acp; }
    }

    /// A janela que a statusline do `agy` gravou para a conversa do transcript (`brain/<id>/…` →
    /// `hangar-status/<id>.json`), relida só quando o arquivo muda.
    fn status_window(&mut self, transcript: &Path) -> (Option<std::path::PathBuf>, Option<(u64, Option<String>)>) {
        let Some((brain, conversation)) = hangar_antigravity::paths::place_of_transcript(transcript) else { return (None, None) };
        let Some(data) = brain.parent() else { return (None, None) };
        let Some(path) = hangar_antigravity::status::path(data, &conversation) else { return (None, None) };
        let Some(version) = std::fs::metadata(&path).ok().and_then(|metadata| file_key(&metadata)) else { return (Some(path), None) };
        if let Some((seen, window)) = self.windows.get(&path) && *seen == version { return (Some(path), window.clone()); }
        // Arquivo que não abriu ou fora do formato não fica guardado como "sem janela": a rodada seguinte relê.
        let Some(status) = hangar_antigravity::status::read(data, &conversation) else { return (Some(path), None) };
        let window = hangar_antigravity::status::window(&status).map(|window| (window, status["model"].as_str().map(str::to_owned)));
        self.windows.insert(path.clone(), (version, window.clone()));
        (Some(path), window)
    }

    fn from_transcript(&mut self, row: &mut SessionRow, pricing_dir: &Path, jsonl: String) {
        let (status_path, status) = self.status_window(Path::new(&jsonl));
        let version = std::fs::metadata(&jsonl).ok().and_then(|metadata| file_key(&metadata));
        let cached = self.entries.get(&jsonl).filter(|(seen, _)| version.is_some() && *seen == version).map(|(_, reading)| reading.clone());
        let reading = match cached {
            Some(reading) => reading,
            None => {
                let reading = match read(Path::new(&jsonl)) {
                    Ok(reading) => reading,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                    Err(error) => {
                        super::facts::note("rust.list_context_unreadable", &row.name, format!("list_context_unreadable:{:?}", error.kind()),
                            "rabo do transcript do Antigravity ilegível; a linha fica sem contexto");
                        None
                    }
                };
                self.entries.insert(jsonl.clone(), (version, reading.clone()));
                reading
            }
        };
        self.by_name.insert(row.name.clone(), (jsonl, status_path));
        let answered = reading.as_ref().and_then(|(_, model)| model.as_deref());
        row.model = row_model(row.model.as_deref(), answered);
        // A janela gravada vale para o modelo dela: trocado o modelo, até a statusline seguinte, vale a do models.dev.
        let window = status.filter(|(_, model)| same_model(model.as_deref(), row.model.as_deref())).map(|(window, _)| window)
            .or_else(|| row.model.as_deref().and_then(|model| crate::costs::pricing::context_window(pricing_dir, model)))
            .unwrap_or(0);
        row.context = reading.as_ref().filter(|(used, _)| *used > 0).map(|(used, _)| ContextUse { used: *used, window, compact_at: None });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn line(value: Value) -> String { format!("{value}\n") }

    #[test]
    fn the_context_is_input_plus_cache_read_of_the_last_response() {
        let text = [
            line(json!({"type":"USER_INPUT","content":"oi"})),
            line(json!({"type":"PLANNER_RESPONSE","model":"gemini-4-neon-low","input_tokens":100,"cache_read_tokens":10,"output_tokens":5})),
            line(json!({"type":"PLANNER_RESPONSE","model":"gemini-4-neon-low","input_tokens":2163,"cache_read_tokens":7232,"output_tokens":31})),
            line(json!({"type":"GENERIC","content":"saida"})),
        ].concat();
        assert_eq!(last_response(text.as_bytes(), false), Some((9395, Some("gemini-4-neon-low".into()))));
    }

    #[test]
    fn responses_without_tokens_and_a_cut_first_line_are_skipped() {
        let text = [
            r#"PLANNER_RESPONSE","input_tokens":999}"#.to_owned() + "\n",
            line(json!({"type":"PLANNER_RESPONSE","model":"gemini-4-neon-high","input_tokens":50,"cache_read_tokens":null})),
            line(json!({"type":"PLANNER_RESPONSE","model":"x","input_tokens":null,"cache_read_tokens":null})),
        ].concat();
        assert_eq!(last_response(text.as_bytes(), true), Some((50, Some("gemini-4-neon-high".into()))));
        assert_eq!(last_response(b"", false), None);
    }

    #[test]
    fn the_footer_model_wins_until_the_transcript_answers_with_it() {
        assert_eq!(footer_model(&json!({"name":"Gemini 4 Neon","effort":"medium"})).as_deref(), Some("gemini-4-neon-medium"));
        assert_eq!(footer_model(&Value::Null), None);
        // Trocado pelo `/model` e ainda sem resposta: o rodapé vale.
        assert_eq!(row_model(Some("gemini-4-neon-medium"), Some("gemini-4-neon-low")).as_deref(), Some("gemini-4-neon-medium"));
        // O transcript confirmou: a linha leva o id como o agy o escreve.
        assert_eq!(row_model(Some("gemini-3-8-flash-low"), Some("gemini-3.8-flash-low")).as_deref(), Some("gemini-3.8-flash-low"));
        assert_eq!(row_model(None, Some("gemini-4-neon-low")).as_deref(), Some("gemini-4-neon-low"));
        assert_eq!(row_model(None, None), None);
    }

    /// Sem terminal, o ACP diz o modelo escolhido e o contexto com a janela; o `model` do transcript é o executor
    /// interno no modo planejador/executor (`gemini-flash-worker-agy`), fora do models.dev.
    #[test]
    fn without_a_terminal_the_acp_gives_the_model_and_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("transcript_full.jsonl");
        std::fs::write(&path, line(json!({"type":"PLANNER_RESPONSE","model":"gemini-flash-worker-agy","input_tokens":2163,"cache_read_tokens":7232}))).unwrap();
        let mut row: SessionRow = serde_json::from_value(json!({"name": "agy", "provider": "antigravity", "headless": true, "jsonl": path.to_string_lossy()})).unwrap();
        let live = json!({"alive": true, "current_model": "gemini-pro-orchestrator-neon", "token_usage": {"used": 315737, "size": 1048576}});
        AgyContextCache::default().decorate(&mut row, &dir.path().join("pricing"), Some(&live));
        assert_eq!(row.model.as_deref(), Some("gemini-pro-orchestrator-neon"));
        assert_eq!(row.context, Some(ContextUse { used: 315737, window: 1048576, compact_at: None }));
    }

    #[test]
    fn the_row_gets_tokens_without_a_window_and_rereads_only_a_new_version() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("transcript_full.jsonl");
        std::fs::write(&path, line(json!({"type":"PLANNER_RESPONSE","model":"gemini-4-neon-low","input_tokens":2163,"cache_read_tokens":7232}))).unwrap();
        let mut row: SessionRow = serde_json::from_value(json!({"name": "agy", "provider": "antigravity", "jsonl": path.to_string_lossy()})).unwrap();
        let mut cache = AgyContextCache::default();
        let pricing = dir.path().join("pricing");
        cache.decorate(&mut row, &pricing, None);
        assert_eq!(row.context, Some(ContextUse { used: 9395, window: 0, compact_at: None }), "sem cache do models.dev, sem janela");
        assert_eq!(row.model.as_deref(), Some("gemini-4-neon-low"));
        row.model = Some("gemini-4-neon-medium".into());
        std::fs::create_dir_all(&pricing).unwrap();
        std::fs::write(pricing.join(crate::costs::pricing_refresh::WINDOWS), r#"{"gemini-4-neon":1048576}"#).unwrap();
        cache.decorate(&mut row, &pricing, None);
        assert_eq!(row.context, Some(ContextUse { used: 9395, window: 1048576, compact_at: None }), "a janela do modelo base vale para o esforço");
        assert_eq!(row.model.as_deref(), Some("gemini-4-neon-medium"), "o rodapé novo vence o transcript antigo");
        cache.forget("agy");
        assert!(cache.entries.is_empty() && cache.by_name.is_empty(), "forget limpa entradas da sessão encerrada");
    }

    #[test]
    fn a_usage_window_that_already_reset_leaves_the_row() {
        let view = json!({"usage_windows": [{"label": "5h", "pct": 80.0, "reset_ts": 100.0}, {"label": "7d", "pct": 18.0, "reset_ts": 900.0}, {"label": "30d", "pct": 5.0, "reset_ts": null}]});
        assert_eq!(live_windows(&view, 100.0).iter().map(|window| window.label.as_str()).collect::<Vec<_>>(), ["7d", "30d"]);
        assert!(live_windows(&json!({"usage_windows": null}), 100.0).is_empty());
    }

    /// Com terminal a janela vem da statusline do `agy`, gravada ao lado da conversa, mesmo com modelo fora do models.dev.
    #[test]
    fn with_a_terminal_the_status_line_gives_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let id = "46681654-ba5a-46ec-a3c2-46e13eb2fafc";
        let data = dir.path().join("antigravity-cli");
        let path = data.join("brain").join(id).join(".system_generated/logs/transcript_full.jsonl");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, line(json!({"type":"PLANNER_RESPONSE","model":"gemini-3.8-flash-low","input_tokens":40000,"cache_read_tokens":8392}))).unwrap();
        let payload = json!({"conversation_id": id, "model": {"id": "Gemini 3.8 Flash (Low)"},
            "context_window": {"context_window_size": 1048576, "used_percentage": 4.6}, "agent_state": "idle"});
        hangar_antigravity::status::record(&payload, &data).unwrap();
        let mut row: SessionRow = serde_json::from_value(json!({"name": "agy", "provider": "antigravity", "jsonl": path.to_string_lossy()})).unwrap();
        let mut cache = AgyContextCache::default();
        cache.decorate(&mut row, &dir.path().join("pricing"), None);
        assert_eq!(row.context, Some(ContextUse { used: 48392, window: 1048576, compact_at: None }));
        // Modelo trocado e a statusline ainda com o antigo: a janela gravada não vale.
        let mut other = payload.clone();
        other["model"]["id"] = json!("Claude Opus 5.5 (High)");
        hangar_antigravity::status::record(&other, &data).unwrap();
        let mut row: SessionRow = serde_json::from_value(json!({"name": "agy", "provider": "antigravity", "jsonl": path.to_string_lossy()})).unwrap();
        cache.decorate(&mut row, &dir.path().join("pricing"), None);
        assert_eq!(row.context, Some(ContextUse { used: 48392, window: 0, compact_at: None }));
    }
}
