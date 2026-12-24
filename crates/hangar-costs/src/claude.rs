//! Custo e uso do Claude, na mesma passada retomável pelo transcript.

use super::accumulator::{Accumulator, ResponseKey, identity, ordered_pairs, text};
use super::areas::AreaMap;
use super::index::{Fold, Index, IndexError};
use super::pricing::IGNORADOS;
use super::py::{LocalTs, parse_obj, py_int};
use super::rows::{FoldOutput, UsageRow};
use super::uso_rules::python_space;
use indexmap::{IndexMap, IndexSet};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const VERSION: &str = "claude:13";

#[derive(Clone, Serialize, Deserialize)]
pub struct ClaudeFold {
    session_id: String,
    subagent: bool,
    usage_subagent: bool,
    number: usize,
    #[serde(with = "ordered_pairs")]
    responses: IndexMap<ResponseKey, UsageRow>,
    after_compaction: IndexSet<ResponseKey>,
    compacted: bool,
    /// O fork começa com a cópia da última resposta do pai, já contada no transcript dele.
    fork_head: bool,
    accumulator: Accumulator,
}

impl ClaudeFold {
    pub fn new(session_id: String, subagent: bool, usage_subagent: bool) -> Self {
        Self { session_id, subagent, usage_subagent, number: 0, responses: IndexMap::new(),
            after_compaction: IndexSet::new(), compacted: false, fork_head: false, accumulator: Accumulator::default() }
    }

    /// Respostas com uso desta conversa, uma por `(requestId, message.id)` e sem a cópia do pai no começo do fork:
    /// o número de turnos que a bancada grava.
    pub fn responses(&self) -> usize {
        self.responses.len()
    }

    fn costs(&self) -> Vec<UsageRow> {
        // Por minuto, não por dia: o corte desde a renovação de uma conta é pelo instante.
        let mut groups: IndexMap<(String, i64, String, String, bool), UsageRow> = IndexMap::new();
        let mut previous: Option<i64> = None;
        for (key, row) in &self.responses {
            let mut row = row.clone();
            if let Some(context) = previous {
                if !self.after_compaction.contains(key) && row.cache_write != 0 {
                    let lost = row.cache_write.min((context - row.cache_read).max(0));
                    if i128::from(lost) * 2 >= i128::from(context) {
                        row.regravado = lost;
                        let numerator = i128::from(row.cache_write_1h) * i128::from(lost);
                        let denominator = i128::from(row.cache_write);
                        let quotient = numerator / denominator;
                        let remainder = numerator % denominator;
                        row.regravado_1h = (quotient - i128::from(remainder != 0 && (numerator < 0) != (denominator < 0))) as i64;
                    }
                }
            }
            previous = Some(row.input + row.cache_write + row.cache_read);
            let group = (row.ts.day(), row.ts.minute(), row.model.clone(), row.project.clone(), row.fast);
            if let Some(before) = groups.get_mut(&group) {
                before.input += row.input;
                before.output += row.output;
                before.cache_write += row.cache_write;
                before.cache_read += row.cache_read;
                before.cache_write_1h += row.cache_write_1h;
                before.regravado += row.regravado;
                before.regravado_1h += row.regravado_1h;
            } else { groups.insert(group, row); }
        }
        let mut rows = groups.into_values().collect::<Vec<_>>();
        rows.sort_by(|a, b| (a.ts, &a.model, &a.project).cmp(&(b.ts, &b.model, &b.project)));
        rows
    }
}

impl Fold for ClaudeFold {
    fn line(&mut self, raw: &[u8]) {
        let number = self.number;
        self.number += 1;
        // Uma só varredura vetorizada no lugar de uma comparação por posição para cada termo.
        static RELEVANT: OnceLock<regex::bytes::Regex> = OnceLock::new();
        let relevant = RELEVANT.get_or_init(|| regex::bytes::Regex::new(r#""(?:usage|user|attachment|compact_boundary|fork-context-ref)""#).unwrap());
        if !relevant.is_match(raw) { return; }
        let Some(d) = decode(raw) else { return };
        match text(&d, "type") {
            Some("fork-context-ref") => { self.fork_head = true; return; }
            Some("user") => self.fork_head = false,
            _ if self.fork_head => return,
            _ => {}
        }
        let when = text(&d, "timestamp").and_then(LocalTs::from_iso);
        let msg = d.get("message").and_then(Value::as_object);
        let model = msg.and_then(|m| text(m, "model"));
        if model.is_some_and(|m| IGNORADOS.contains(&m.trim_matches(python_space))) { return; }
        if let Some(ts) = when { self.accumulator.minute = ts.minute(); }
        self.accumulator.consume(&d, &when.map_or(String::new(), |ts| ts.day()));
        if text(&d, "subtype") == Some("compact_boundary") { self.compacted = true; }
        if text(&d, "type") != Some("assistant") { return; }
        let Some(msg) = msg else { return };
        let Some(usage) = msg.get("usage").and_then(Value::as_object) else { return };
        let Some(ts) = when else { return };
        let key = identity(&d, msg).unwrap_or(ResponseKey::Line(number));
        if self.compacted && !self.responses.contains_key(&key) {
            self.after_compaction.insert(key.clone());
            self.compacted = false;
        }
        let write = py_int(usage.get("cache_creation_input_tokens"));
        let hour = usage.get("cache_creation").and_then(Value::as_object).map_or(0, |c| py_int(c.get("ephemeral_1h_input_tokens")));
        self.responses.insert(key, UsageRow {
            ts, source: "claude".into(), provider: String::new(), model: model.filter(|m| !m.is_empty()).unwrap_or("?").into(),
            project: text(&d, "cwd").unwrap_or("").into(), session_id: self.session_id.clone(),
            input: py_int(usage.get("input_tokens")), output: py_int(usage.get("output_tokens")), cache_write: write,
            cache_read: py_int(usage.get("cache_read_input_tokens")), cache_write_1h: hour.max(0).min(write.max(0)),
            subagente: self.subagent, account_id: None, codex_long_context: false, fast: text(usage, "speed") == Some("fast"),
            regravado: 0, regravado_1h: 0, reported_usd: None,
        });
    }

    fn close(&mut self) -> FoldOutput {
        let mut areas = self.accumulator.entries();
        let mut usage = self.accumulator.lines_without_area();
        if !self.session_id.is_empty() {
            areas.header.session_id = Some(self.session_id.clone());
            areas.header.subagente = Some(self.usage_subagent);
            for row in &mut usage { row.session_id = self.session_id.clone(); row.subagente = self.usage_subagent; }
        }
        FoldOutput { costs: self.costs(), usage, areas: Some(areas) }
    }
}

pub fn new_fold(root: &Path) -> impl Fn(&Path) -> ClaudeFold + Sync {
    let root = root.to_path_buf();
    move |path| {
        let id = relative_id(&root, path);
        let subagent = of_subagent(&id);
        ClaudeFold::new(id, path.components().any(|c| c.as_os_str() == "subagents"), subagent)
    }
}

/// O id da conversa nas linhas: `<sessão>` e, do subagente, `<sessão>/subagents/agent-<filha>`, que o relatório junta à sessão.
pub(crate) fn relative_id(root: &Path, path: &Path) -> String {
    let relative = path.strip_prefix(root).expect("transcript dentro da raiz").with_extension("");
    relative.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

pub(crate) fn of_subagent(id: &str) -> bool { id.split('/').any(|part| part == "subagents") }

/// Linhas de custo de uma conversa (transcript e subagentes), pelo mesmo índice da varredura. `roots` são
/// as raízes `projects/` da varredura como ela as grava: o transcript entra pelo mesmo caminho, senão um
/// link no caminho faria uma segunda entrada do arquivo no índice. Sem raiz que o contenha, vale o caminho
/// recebido, que é o texto que a varredura grava quando ele vem da pasta da conta.
pub fn try_session_rows(ix: &Index, transcript: &Path, areas: &AreaMap, roots: &[PathBuf]) -> Result<Vec<UsageRow>, IndexError> {
    let scanned = std::fs::canonicalize(transcript).ok().and_then(|canonical| roots.iter().find_map(|root| {
        let relative = canonical.strip_prefix(std::fs::canonicalize(root).ok()?).ok()?;
        Some((root.join(relative), root.clone()))
    }));
    // A raiz da varredura é `projects/`: o id da sessão nas linhas sai relativo a ela, como lá.
    let (transcript, root) = match scanned {
        Some(found) => found,
        None => (transcript.to_path_buf(), transcript.parent().and_then(Path::parent).ok_or(IndexError::NoDisk)?.to_path_buf()),
    };
    let subagents = super::collect::list_dir(&transcript.with_extension("").join("subagents"), |n| n.ends_with(".jsonl"), &mut Vec::new());
    // Subagente ilegível daria um custo parcial com cara de completo.
    if !subagents.unread.is_empty() { return Err(IndexError::NoDisk); }
    let fold = new_fold(&root);
    let mut rows = Vec::new();
    for path in std::iter::once(transcript.clone()).chain(subagents.files) {
        // Sessão nova: o Claude só grava o transcript na primeira mensagem; sem ele não há custo, nem parcial
        // pelos subagentes. Subagente apagado depois da listagem fica de fora. Arquivo que some entre esta
        // consulta e a leitura ainda falha, e a lista tenta de novo depois de RETRY_AFTER.
        if matches!(std::fs::metadata(&path), Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
            if path == transcript { return Ok(Vec::new()); }
            continue;
        }
        let id = ix.try_sync_file(&path, &fold, VERSION, "claude:avulso", areas.signature(), &|entries| areas.area_lines(entries))?;
        rows.extend(ix.read_costs(None, None, Some(id))?);
    }
    // Mesmo tratamento das linhas Claude do relatório (`claude_rows`).
    rows.retain(|row| !IGNORADOS.contains(&hangar_transcript::py::strip(&row.model)));
    for row in &mut rows { row.model = hangar_transcript::py::strip(&row.model).to_owned(); }
    Ok(rows)
}

/// O transcript e os dos subagentes dele (`<id>/subagents/*.jsonl`).
pub fn session_files(transcript: &Path) -> Vec<PathBuf> {
    let mut files = vec![transcript.to_path_buf()];
    files.extend(super::collect::list_files(&transcript.with_extension("").join("subagents"), |n| n.ends_with(".jsonl")));
    files
}

#[derive(Deserialize)]
struct Record {
    #[serde(rename = "type")] kind: Option<Value>,
    subtype: Option<Value>,
    timestamp: Option<Value>,
    cwd: Option<Value>,
    #[serde(rename = "requestId")] request_id: Option<Value>,
    #[serde(rename = "promptId")] prompt_id: Option<Value>,
    #[serde(rename = "isMeta")] is_meta: Option<Value>,
    message: Option<Value>,
    attachment: Option<Value>,
    rendered: Option<Value>,
    #[serde(rename = "toolUseResult")] tool_result: Option<Value>,
}

fn decode(raw: &[u8]) -> Option<Map<String, Value>> {
    // O derive de struct também aceita arrays; transcript só consome objetos.
    if raw.iter().find(|b| !b.is_ascii_whitespace()).copied() != Some(b'{') { return parse_obj(raw); }
    if let Ok(record) = serde_json::from_slice::<Record>(raw) {
        return Some([
            ("type", record.kind), ("subtype", record.subtype), ("timestamp", record.timestamp), ("cwd", record.cwd),
            ("requestId", record.request_id), ("promptId", record.prompt_id), ("isMeta", record.is_meta),
            ("message", record.message), ("attachment", record.attachment), ("rendered", record.rendered),
            ("toolUseResult", record.tool_result),
        ].into_iter().filter_map(|(k, v)| v.map(|v| (k.into(), v))).collect());
    }
    parse_obj(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn responses_of_the_same_day_stay_apart_by_minute_in_costs_and_areas() {
        let mut fold = ClaudeFold::new("s".into(), false, false);
        for (id, ts) in [("m1", "2026-10-01T12:00:10Z"), ("m2", "2026-10-01T12:00:50Z"), ("m3", "2026-10-01T12:01:05Z")] {
            let line = serde_json::json!({"type": "assistant", "timestamp": ts, "cwd": "/repo", "requestId": id,
                "message": {"id": id, "model": "claude-opus-5", "usage": {"input_tokens": 1, "output_tokens": 1}}});
            fold.line(line.to_string().as_bytes());
        }
        let minute = |ts: &str| LocalTs::from_iso(ts).unwrap().minute();
        let out = fold.close();
        let costs: Vec<_> = out.costs.iter().map(|r| (r.ts.minute(), r.input)).collect();
        assert_eq!(costs, [(minute("2026-10-01T12:00:00Z"), 2), (minute("2026-10-01T12:01:00Z"), 1)]);
        let mut areas: Vec<_> = out.areas.unwrap().turns.iter().flat_map(|(_, units)| units.iter().map(|u| (u.minuto, u.values[0])).collect::<Vec<_>>()).collect();
        areas.sort();
        assert_eq!(areas, [(minute("2026-10-01T12:00:00Z"), 2), (minute("2026-10-01T12:01:00Z"), 1)]);
    }
}
