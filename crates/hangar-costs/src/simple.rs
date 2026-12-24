//! Leitores retomáveis de custo do Pi, omp, Kimi, Antigravity e OpenCode.

use crate::claude::{of_subagent, relative_id};
use crate::index::Fold;
use crate::pricing::canonizar_provedor;
use crate::py::{LocalTs, parse_obj, py_int};
use crate::rows::{FoldOutput, UsageRow};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::Path;

pub const PI_VERSION: &str = "pi:1";
pub const KIMI_VERSION: &str = "kimi:1";
pub const AGY_VERSION: &str = "antigravity:1";
pub const OPENCODE_VERSION: &str = "opencode:1";
/// Sufixos de esforço que o `agy` põe no id do modelo (`gemini-4-neon-high`); a tarifa é a do modelo base.
const AGY_EFFORTS: [&str; 4] = ["-low", "-medium", "-high", "-xhigh"];

#[derive(Clone, Default, Serialize, Deserialize)]
struct Tokens {
    input: i64,
    output: i64,
    cache_read: i64,
    cache_write: i64,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct PiFold {
    session_id: String,
    source: String,
    cwd: String,
    model: String,
    provider: String,
    ts: Option<LocalTs>,
    tokens: Tokens,
    seen: bool,
}

impl Fold for PiFold {
    fn line(&mut self, raw: &[u8]) {
        let Some(record) = parse_obj(raw) else { return };
        match record.get("type").and_then(Value::as_str) {
            Some("session") => {
                if let Some(cwd) = record.get("cwd").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    self.cwd = cwd.to_owned();
                }
                if let Some(ts) = record.get("timestamp").and_then(Value::as_str).and_then(LocalTs::from_iso) {
                    self.ts = Some(ts);
                }
            }
            Some("model_change") => {
                if let Some((provider, model)) = record.get("model").and_then(Value::as_str).and_then(|s| s.split_once('/')) {
                    self.provider = provider.to_owned();
                    self.model = model.to_owned();
                } else {
                    if let Some(provider) = record.get("provider").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                        self.provider = provider.to_owned();
                    }
                    if let Some(model) = record.get("modelId").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                        self.model = model.to_owned();
                    }
                }
            }
            Some("message") => {
                let Some(usage) = record.get("message").and_then(Value::as_object)
                    .and_then(|msg| msg.get("usage")).and_then(Value::as_object) else { return };
                self.seen = true;
                self.tokens.input += py_int(usage.get("input"));
                self.tokens.output += py_int(usage.get("output"));
                self.tokens.cache_read += py_int(usage.get("cacheRead"));
                self.tokens.cache_write += py_int(usage.get("cacheWrite"));
            }
            _ => {}
        }
    }

    fn close(&mut self) -> FoldOutput {
        let mut costs = Vec::new();
        if let Some(ts) = self.ts.filter(|_| self.seen) {
            let provider = canonizar_provedor(&self.provider);
            costs.push(row(ts, &self.source, nonempty(&provider, "?"), nonempty(&self.model, "?"),
                nonempty(&self.cwd, "desconhecido"), &self.session_id, &self.tokens, false));
        }
        FoldOutput { costs, usage: Vec::new(), areas: None }
    }
}

pub fn new_pi_fold(root: &Path, source: &str) -> impl Fn(&Path) -> PiFold + Sync {
    let root = root.to_path_buf();
    let source = source.to_owned();
    move |path| {
        let relative = path.strip_prefix(&root).expect("transcript dentro da raiz").with_extension("");
        let session_id = relative.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join(std::path::MAIN_SEPARATOR_STR);
        PiFold { session_id, source: source.clone(), cwd: String::new(), model: String::new(),
            provider: String::new(), ts: None, tokens: Tokens::default(), seen: false }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct KimiFold {
    session_id: String,
    subagent: bool,
    model: String,
    ts: Option<LocalTs>,
    tokens: Tokens,
    seen: bool,
}

impl Fold for KimiFold {
    fn line(&mut self, raw: &[u8]) {
        if !raw.windows(b"usage.record".len()).any(|part| part == b"usage.record") { return; }
        let Some(record) = parse_obj(raw) else { return };
        if record.get("type").and_then(Value::as_str) != Some("usage.record") { return; }
        let Some(usage) = record.get("usage").and_then(Value::as_object) else { return };
        self.seen = true;
        if let Some(model) = record.get("model").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            self.model = model.to_owned();
        }
        let milliseconds = match record.get("time") {
            Some(Value::Number(number)) => number.as_f64(),
            Some(Value::Bool(value)) => Some(f64::from(u8::from(*value))),
            _ => None,
        };
        if let Some(ms) = milliseconds { self.ts = Some(LocalTs::from_millis_f64(ms)); }
        self.tokens.input += py_int(usage.get("inputOther"));
        self.tokens.output += py_int(usage.get("output"));
        self.tokens.cache_read += py_int(usage.get("inputCacheRead"));
        self.tokens.cache_write += py_int(usage.get("inputCacheCreation"));
    }

    fn close(&mut self) -> FoldOutput {
        let mut costs = Vec::new();
        if let Some(ts) = self.ts.filter(|_| self.seen) {
            let prefix = self.model.split_once('/').map_or("", |(provider, _)| provider);
            let provider = canonizar_provedor(prefix);
            costs.push(row(ts, "kimi", nonempty(&provider, nonempty(prefix, "?")), nonempty(&self.model, "?"),
                "desconhecido", &self.session_id, &self.tokens, self.subagent));
        }
        FoldOutput { costs, usage: Vec::new(), areas: None }
    }
}

pub fn new_kimi_fold(path: &Path) -> KimiFold {
    let agent = path.parent();
    let agents = agent.and_then(Path::parent);
    let session = agents.and_then(Path::parent);
    let session_id = session.and_then(Path::file_name).unwrap_or_default().to_string_lossy().into_owned();
    let subagent = path.file_name().is_some_and(|n| n == "wire.jsonl")
        && agents.and_then(Path::file_name).is_some_and(|n| n == "agents")
        && agent.and_then(Path::file_name).is_some_and(|n| n != "main");
    KimiFold { session_id, subagent, model: String::new(), ts: None, tokens: Tokens::default(), seen: false }
}

pub fn kimi_projects(index_file: &Path) -> HashMap<String, String> {
    let mut projects = HashMap::new();
    let Ok(file) = std::fs::File::open(index_file) else { return projects };
    for line in BufReader::new(file).lines() {
        let Ok(line) = line else { break };
        let Some(record) = parse_obj(line.as_bytes()) else { continue };
        let Some(id) = record.get("sessionId").and_then(Value::as_str).filter(|s| !s.is_empty()) else { continue };
        projects.insert(id.to_owned(), record.get("workDir").and_then(Value::as_str).unwrap_or("").to_owned());
    }
    projects
}

/// O `transcript_full.jsonl` de uma conversa do `agy`: cada resposta (`PLANNER_RESPONSE`) traz o modelo e os tokens
/// dela, com o cache fora do `input_tokens`. Uma linha por dia e modelo; o projeto vem do `history.jsonl` na leitura.
#[derive(Clone, Serialize, Deserialize)]
pub struct AgyFold {
    session_id: String,
    rows: Vec<UsageRow>,
    /// Respostas contadas nesta passada; fora do estado retomável, que o índice grava (a bancada lê o arquivo inteiro).
    #[serde(skip)]
    responses: usize,
}

impl AgyFold {
    /// Respostas com tokens: o número de turnos que a bancada grava.
    pub fn responses(&self) -> usize {
        self.responses
    }
}

impl Fold for AgyFold {
    fn line(&mut self, raw: &[u8]) {
        if !raw.windows(b"PLANNER_RESPONSE".len()).any(|part| part == b"PLANNER_RESPONSE") { return; }
        let Some(record) = parse_obj(raw) else { return };
        if record.get("type").and_then(Value::as_str) != Some("PLANNER_RESPONSE") { return; }
        // Versões antigas gravam os campos nulos: sem tokens não há o que contar.
        if !["input_tokens", "cache_read_tokens", "output_tokens"].iter().any(|key| record.get(*key).is_some_and(Value::is_number)) { return; }
        let Some(ts) = record.get("created_at").and_then(Value::as_str).and_then(LocalTs::from_iso) else { return };
        let model = agy_base_model(record.get("model").and_then(Value::as_str).unwrap_or(""));
        let model = if model.is_empty() { "?".to_owned() } else { model };
        let (input, output, cache_read) = (py_int(record.get("input_tokens")), py_int(record.get("output_tokens")), py_int(record.get("cache_read_tokens")));
        self.responses += 1;
        let tokens = Tokens { input, output, cache_read, cache_write: 0 };
        add_row(&mut self.rows, row(ts, "antigravity", "google", &model, "desconhecido", &self.session_id, &tokens, false));
    }

    fn close(&mut self) -> FoldOutput {
        FoldOutput { costs: self.rows.clone(), usage: Vec::new(), areas: None }
    }
}

/// O id da conversa é a pasta em `brain/<id>/.system_generated/logs/`.
pub fn new_agy_fold(path: &Path) -> AgyFold {
    let session_id = hangar_antigravity::paths::conversation_of_transcript(path).unwrap_or_default();
    AgyFold { session_id, rows: Vec::new(), responses: 0 }
}

/// `gemini-4-neon-high` → `gemini-4-neon`: o esforço não muda o preço por token, e o models.dev só lista o base.
pub fn agy_base_model(model: &str) -> String {
    let model = hangar_transcript::py::strip(model);
    AGY_EFFORTS.iter().find_map(|suffix| model.strip_suffix(*suffix)).filter(|base| !base.is_empty()).unwrap_or(model).to_owned()
}

/// O espelho que o Hangar grava de cada conversa do OpenCode. Uma linha por dia e modelo, com as respostas de valor
/// informado à parte das que saem da tabela de tarifas.
#[derive(Clone, Serialize, Deserialize)]
pub struct OpenCodeFold {
    session_id: String,
    subagent: bool,
    rows: Vec<UsageRow>,
}

impl Fold for OpenCodeFold {
    fn line(&mut self, raw: &[u8]) {
        if !raw.windows(b"\"usage\"".len()).any(|part| part == b"\"usage\"") { return; }
        let Some(record) = parse_obj(raw) else { return };
        let Some(message) = record.get("message").and_then(Value::as_object) else { return };
        let Some(usage) = message.get("usage").and_then(Value::as_object) else { return };
        let text = |key: &str| record.get(key).and_then(Value::as_str).unwrap_or("");
        if copied(text("uuid")) { return; }
        let Some(ts) = LocalTs::from_iso(text("timestamp")) else { return };
        let full = message.get("model").and_then(Value::as_str).unwrap_or("");
        let (provider, model) = full.split_once('/').unwrap_or(("", full));
        let provider = canonizar_provedor(provider);
        // Zero também é login por assinatura e modelo sem preço no catálogo dele; só no provedor próprio é de graça.
        let reported = message.get("cost").and_then(Value::as_f64).filter(|cost| *cost > 0.0 || provider == "opencode");
        let tokens = Tokens {
            input: py_int(usage.get("input_tokens")),
            // O OpenCode separa o raciocínio da saída e cobra os dois pela mesma tarifa.
            output: py_int(usage.get("output_tokens")) + py_int(usage.get("output_tokens_details").and_then(|details| details.get("thinking_tokens"))),
            cache_read: py_int(usage.get("cache_read_input_tokens")),
            cache_write: py_int(usage.get("cache_creation_input_tokens")),
        };
        if [tokens.input, tokens.output, tokens.cache_read, tokens.cache_write].iter().all(|count| *count == 0) { return; }
        add_row(&mut self.rows, UsageRow { reported_usd: reported, ..row(ts, "opencode", nonempty(&provider, "?"), nonempty(model, "?"),
            nonempty(text("cwd"), "desconhecido"), &self.session_id, &tokens, self.subagent) });
    }

    fn close(&mut self) -> FoldOutput {
        FoldOutput { costs: self.rows.clone(), usage: Vec::new(), areas: None }
    }
}

/// Conversa duplicada no OpenCode leva cópia das respostas antigas, com o id terminado em `_<posição>`: quem as pagou foi a
/// conversa de origem.
fn copied(uuid: &str) -> bool {
    let id = uuid.split(':').next().unwrap_or("");
    id.strip_prefix("msg_").and_then(|id| id.rsplit_once('_')).is_some_and(|(_, seq)| !seq.is_empty() && seq.bytes().all(|b| b.is_ascii_digit()))
}

/// `<conversa>.jsonl` e, dos subagentes, `<conversa>/subagents/agent-<filha>.jsonl`: o id relativo os junta na sessão.
pub fn new_opencode_fold(root: &Path) -> impl Fn(&Path) -> OpenCodeFold + Sync {
    let root = root.to_path_buf();
    move |path| {
        let session_id = relative_id(&root, path);
        OpenCodeFold { subagent: of_subagent(&session_id), session_id, rows: Vec::new() }
    }
}

/// Uma linha por dia, modelo, provedor e pasta. O valor informado não se mistura com o que a tabela de tarifas ainda vai estimar.
fn add_row(rows: &mut Vec<UsageRow>, new: UsageRow) {
    let day = new.ts.day();
    let same = rows.iter_mut().find(|row| row.model == new.model && row.provider == new.provider && row.project == new.project
        && row.reported_usd.is_some() == new.reported_usd.is_some() && row.ts.day() == day);
    let Some(row) = same else { return rows.push(new) };
    row.input += new.input;
    row.output += new.output;
    row.cache_read += new.cache_read;
    row.cache_write += new.cache_write;
    row.reported_usd = row.reported_usd.zip(new.reported_usd).map(|(before, cost)| before + cost);
}

fn nonempty<'a>(value: &'a str, fallback: &'a str) -> &'a str {
    if value.is_empty() { fallback } else { value }
}

fn row(ts: LocalTs, source: &str, provider: &str, model: &str, project: &str,
    session_id: &str, tokens: &Tokens, subagent: bool) -> UsageRow {
    UsageRow { ts, source: source.to_owned(), provider: provider.to_owned(), model: model.to_owned(),
        project: project.to_owned(), session_id: session_id.to_owned(), input: tokens.input,
        output: tokens.output, cache_write: tokens.cache_write, cache_read: tokens.cache_read,
        subagente: subagent, account_id: None, codex_long_context: false, cache_write_1h: 0,
        fast: false, regravado: 0, regravado_1h: 0, reported_usd: None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pricing::Pricing;
    use crate::report_costs::{build, build_summary, row_cost};
    use serde_json::json;

    fn answer(id: &str, at: &str, model: &str, cost: Option<f64>) -> Vec<u8> {
        let mut message = json!({"id": id, "role": "assistant", "content": [], "model": model, "usage": {"input_tokens": 1000, "output_tokens": 30,
            "cache_read_input_tokens": 7, "cache_creation_input_tokens": 8, "output_tokens_details": {"thinking_tokens": 4}}});
        if let Some(cost) = cost { message["cost"] = json!(cost); }
        serde_json::to_vec(&json!({"type": "assistant", "uuid": format!("{id}:end"), "timestamp": at, "cwd": "/repo", "message": message})).unwrap()
    }

    fn fold(path: &str, lines: &[Vec<u8>]) -> Vec<UsageRow> {
        let mut fold = new_opencode_fold(Path::new("/m"))(Path::new(path));
        for line in lines { fold.line(line); }
        fold.close().costs
    }

    fn pricing() -> (tempfile::TempDir, Pricing) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("models.dev.json"), json!({"modelos": {
            "listed": {"provider": "anthropic", "input": 2.0, "output": 8.0, "cache_read": 0.2, "cache_write": 2.5}}}).to_string()).unwrap();
        let pricing = Pricing::load(dir.path());
        (dir, pricing)
    }

    fn close(actual: f64, expected: f64) { assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}"); }

    #[test]
    fn opencode_adds_answers_by_day_and_keeps_reported_amounts_apart_from_estimates() {
        let lines = [
            answer("msg_a", "2026-12-24T12:00:00Z", "openrouter/vendor/x", Some(0.25)),
            br#"{"type":"user","uuid":"msg_u","timestamp":"2026-12-24T12:00:01Z","message":{"role":"user","content":"\"usage\""}}"#.to_vec(),
            answer("msg_b", "2026-12-24T12:01:00Z", "openrouter/vendor/x", Some(0.5)),
            // Espelho antigo, sem o valor.
            answer("msg_c", "2026-12-24T12:02:00Z", "openrouter/vendor/x", None),
            answer("msg_d", "2026-12-25T12:00:00Z", "openrouter/vendor/x", Some(1.0)),
        ];
        let rows = fold("/m/ses_a.jsonl", &lines);
        assert_eq!(rows.iter().map(|row| (row.input, row.output, row.reported_usd)).collect::<Vec<_>>(),
            [(2000, 68, Some(0.75)), (1000, 34, None), (1000, 34, Some(1.0))], "o raciocínio entra na saída");
        let row = &rows[0];
        assert_eq!((row.source.as_str(), row.provider.as_str(), row.model.as_str(), row.project.as_str()), ("opencode", "openrouter", "vendor/x", "/repo"));
        assert_eq!((row.cache_read, row.cache_write, row.session_id.as_str(), row.subagente), (14, 16, "ses_a", false));
    }

    #[test]
    fn opencode_resumes_from_the_saved_state() {
        let mut fold = new_opencode_fold(Path::new("/m"))(Path::new("/m/ses_a.jsonl"));
        fold.line(&answer("msg_a", "2026-12-24T12:00:00Z", "openrouter/x", Some(0.25)));
        let mut resumed: OpenCodeFold = serde_json::from_slice(&serde_json::to_vec(&fold).unwrap()).unwrap();
        for fold in [&mut fold, &mut resumed] { fold.line(&answer("msg_b", "2026-12-24T12:01:00Z", "openrouter/x", Some(0.5))); }
        assert_eq!(resumed.close().costs, fold.close().costs);
        assert_eq!(resumed.close().costs[0].reported_usd, Some(0.75));
    }

    #[test]
    fn opencode_zero_is_a_price_only_in_its_own_provider() {
        let rows = fold("/m/ses_a.jsonl", &[answer("msg_a", "2026-12-24T12:00:00Z", "opencode/x", Some(0.0)),
            answer("msg_b", "2026-12-24T12:00:01Z", "anthropic/listed", Some(0.0))]);
        assert_eq!(rows.iter().map(|row| row.reported_usd).collect::<Vec<_>>(), [Some(0.0), None]);
    }

    #[test]
    fn opencode_joins_the_subagent_to_the_session_and_skips_answers_copied_by_a_fork() {
        let at = "2026-12-24T12:00:00Z";
        let rows = fold("/m/ses_a/subagents/agent-ses_c.jsonl", &[answer("msg_0199Ab_12", at, "openrouter/x", Some(9.0)), answer("msg_0199Ab", at, "openrouter/x", Some(0.5))]);
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].session_id.as_str(), rows[0].subagente, rows[0].reported_usd), ("ses_a/subagents/agent-ses_c", true, Some(0.5)));
    }

    #[test]
    fn a_reported_amount_replaces_the_table_and_a_model_outside_it_still_costs() {
        let (_dir, pricing) = pricing();
        let at = "2026-12-24T12:00:00Z";
        let mut rows = fold("/m/ses_a.jsonl", &[answer("msg_a", at, "anthropic/listed", Some(0.5)), answer("msg_b", at, "openrouter/unlisted", Some(0.25)),
            answer("msg_c", at, "opencode/gift", Some(0.0)), answer("msg_d", at, "openrouter/nobody", None)]);
        rows.extend(fold("/m/ses_a/subagents/agent-ses_c.jsonl", &[answer("msg_e", at, "openrouter/unlisted", Some(0.125))]));
        let parts = row_cost(&rows[0], &pricing).unwrap();
        close(parts.iter().sum(), 0.5);
        close(parts[0] / parts[1], (1000.0 * 2.0) / (34.0 * 8.0));
        assert_eq!(row_cost(&rows[2], &pricing), Some([0.0; 4]));
        assert_eq!(row_cost(&rows[3], &pricing), None);

        let now = LocalTs::from_iso(at).unwrap();
        let report = build(rows.clone(), "all", now, &pricing, &|_| None);
        close(report.totals.cost, 0.875);
        close(report.by_kind.iter().map(|kind| kind.cost).sum(), 0.875);
        close(report.by_model.iter().find(|model| model.key == "unlisted").unwrap().cost, 0.375);
        assert_eq!(report.sem_tarifa, ["nobody"]);
        assert_eq!(report.rates.iter().map(|rate| (rate.model.as_str(), rate.input)).collect::<Vec<_>>(), [("listed", 2.0)]);
        let free = |key: &str| report.by_model.iter().find(|model| model.key == key).unwrap().free_tokens;
        assert_eq!((free("gift"), free("nobody"), free("unlisted")), (1049, 0, 0));
        assert_eq!(report.sessoes.iter().find(|session| session.provider == "opencode").unwrap().free_tokens, 1049);
        let opencode: Vec<_> = report.sessoes.iter().filter(|session| session.provider == "openrouter").collect();
        assert_eq!((opencode.len(), opencode[0].session_id.as_str(), opencode[0].subagentes), (1, "ses_a", 1));
        close(opencode[0].cost, 0.375);
        let summary = build_summary(rows, "all", now, &pricing);
        close(summary.totals.cost, 0.875);
        assert_eq!(summary.sem_tarifa, ["nobody"]);
    }

    #[test]
    fn a_reported_zero_is_free_even_when_the_table_has_a_rate_for_the_model() {
        let (_dir, pricing) = pricing();
        let at = "2026-12-24T12:00:00Z";
        let rows = fold("/m/ses_a.jsonl", &[answer("msg_a", at, "opencode/listed", Some(0.0)), answer("msg_b", at, "opencode/listed", None)]);
        let report = build(rows, "all", LocalTs::from_iso(at).unwrap(), &pricing, &|_| None);
        // Só a resposta com zero informado é grátis; a outra saiu da tabela.
        assert_eq!((report.totals.free_tokens, report.combos[0].free_tokens), (1049, 1049));
        assert!(report.totals.cost > 0.0);
    }
}
