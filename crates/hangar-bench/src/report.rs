//! Placar de uma rodada: por competidor, a média das notas, regressões, custo e tempo; a tabela caso ×
//! competidor; os testes que falharam em todos os competidores com nota no caso (R9) e as suspeitas de
//! vazamento. Só lê o que a rodada gravou (`run.json` e os `record.json`); não refaz nota nem custo gravado.
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use hangar_costs::pricing::Pricing;
use hangar_costs::py::LocalTs;
use hangar_costs::rows::UsageRow;
use hangar_costs::session_cost;
use serde::Serialize;
use serde_json::Value;

/// Status com nota: só eles entram na média (contrato em `docs/bench/formato.md`).
const GRADED: [&str; 3] = ["ok", "timeout", "asked"];

/// Uma execução lida do `record.json`, tolerante a campo ausente (rodada importada, formato antigo).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Exec {
    pub case: String,
    pub competitor: CompetitorInfo,
    pub env: String,
    pub env_left_on: Vec<String>,
    pub env_removed: Vec<String>,
    pub status: String,
    pub invalid_reason: Option<String>,
    /// `(pct, regressões)`; nulo quando o registro não tem `score`.
    pub score: Option<(f64, u64)>,
    pub failed: Vec<String>,
    pub grade_note: Option<String>,
    pub agent_s: Option<u64>,
    /// `[input, cache_read, cache_write, output]`.
    pub tokens: Option<[i64; 4]>,
    pub tokens_scope: Option<String>,
    pub cost_usd: Option<f64>,
    pub cost_null_reason: Option<String>,
    pub effective_model: Option<String>,
    pub leak_suspects: Vec<LeakOut>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct CompetitorInfo {
    pub id: String,
    pub name: String,
    pub harness: String,
    pub model: String,
    pub effort: Option<String>,
    pub engine: Option<String>,
}

impl CompetitorInfo {
    fn from_value(value: &Value) -> Option<Self> {
        let text = |key: &str| value[key].as_str().map(str::to_owned);
        let id = text("id")?;
        Some(Self {
            name: text("name").unwrap_or_else(|| id.clone()),
            id,
            harness: text("harness").unwrap_or_else(|| "?".to_owned()),
            model: text("model").unwrap_or_else(|| "?".to_owned()),
            effort: text("effort"),
            engine: text("engine"),
        })
    }

    /// Nome com harness e modelo, sempre: dois competidores com o mesmo nome não se confundem.
    fn label(&self) -> String {
        let harness = match &self.engine {
            Some(engine) => format!("{} via motor {engine}", self.harness),
            None => self.harness.clone(),
        };
        let effort = self.effort.as_ref().map(|effort| format!(" · {effort}")).unwrap_or_default();
        format!("{} ({harness} · {}{effort})", self.name, self.model)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct LeakOut {
    pub kind: String,
    pub tool: String,
    pub excerpt: String,
}

fn strings(value: &Value) -> Vec<String> {
    value.as_array().map(|items| items.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default()
}

fn text_of(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

/// Lê uma execução; sem caso ou sem id do competidor, o registro não serve ao placar.
pub(crate) fn parse_record(record: &Value) -> Option<Exec> {
    let score = &record["score"];
    let tokens = &record["tokens"];
    let token = |key: &str| tokens[key].as_i64();
    let leak_suspects = record["leak_suspects"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .map(|item| LeakOut {
                    kind: text_of(&item["kind"]).unwrap_or_default(),
                    tool: text_of(&item["tool"]).unwrap_or_default(),
                    excerpt: text_of(&item["excerpt"]).unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Exec {
        case: record["case"].as_str()?.to_owned(),
        competitor: CompetitorInfo::from_value(&record["competitor"])?,
        env: text_of(&record["env"]).unwrap_or_else(|| "?".to_owned()),
        env_left_on: strings(&record["env_left_on"]),
        env_removed: strings(&record["env_removed"]),
        status: text_of(&record["status"]).unwrap_or_else(|| "?".to_owned()),
        invalid_reason: text_of(&record["invalid_reason"]),
        score: score["pct"].as_f64().map(|pct| (pct, score["regressions"].as_u64().unwrap_or(0))),
        failed: strings(&record["failed"]),
        grade_note: text_of(&record["grade_note"]),
        agent_s: record["time"]["agent_s"].as_u64(),
        tokens: (|| Some([token("input")?, token("cache_read")?, token("cache_write")?, token("output")?]))(),
        tokens_scope: text_of(&record["tokens_scope"]),
        cost_usd: record["cost"]["usd"].as_f64(),
        cost_null_reason: text_of(&record["cost"]["null_reason"]),
        effective_model: text_of(&record["effective"]["model"]),
        leak_suspects,
    })
}

impl Exec {
    fn graded(&self) -> Option<(f64, u64)> {
        if GRADED.contains(&self.status.as_str()) { self.score } else { None }
    }

    /// Por que a execução ficou sem nota: o status, com o motivo do `invalid`; status com nota e sem `score` também.
    fn ungraded_reason(&self) -> String {
        match (&self.invalid_reason, GRADED.contains(&self.status.as_str())) {
            (_, true) => format!("{} sem score no registro", self.status),
            (Some(reason), false) => format!("{} ({reason})", self.status),
            (None, false) => self.status.clone(),
        }
    }
}

/// O que ficou ligado no ambiente de um competidor: a marca vai junto do nome no placar.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub(crate) struct EnvMark {
    pub env: String,
    pub left_on: Vec<String>,
    pub removed: Vec<String>,
}

impl EnvMark {
    fn text(&self) -> String {
        let mut out = format!("env {}", self.env);
        if !self.left_on.is_empty() {
            let _ = write!(out, ": ficou ligado {}", self.left_on.join(", "));
        }
        if !self.removed.is_empty() {
            let _ = write!(out, "; saiu também {}", self.removed.join(", "));
        }
        out
    }
}

/// Custo de uma execução: o gravado; sem ele, os tokens preçados agora pela tabela; sem os dois, o motivo.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct ExecCost {
    pub usd: Option<f64>,
    /// `record` (o `cost.usd` do registro) ou `table_estimate` (tokens × tabela, feito pelo placar).
    pub source: Option<&'static str>,
    pub null_reason: Option<String>,
}

fn exec_cost(exec: &Exec, pricing: &Pricing) -> ExecCost {
    if let Some(usd) = exec.cost_usd {
        return ExecCost { usd: Some(usd), source: Some("record"), null_reason: None };
    }
    let none = |reason: String| ExecCost { usd: None, source: None, null_reason: Some(reason) };
    // O registro já sabe que o modelo do motor é desconhecido: a tabela não acertaria.
    if exec.cost_null_reason.as_deref() == Some("engine_model_unknown") {
        return none("engine_model_unknown".to_owned());
    }
    let Some([input, cache_read, cache_write, output]) = exec.tokens else {
        return none(exec.cost_null_reason.clone().unwrap_or_else(|| "no_tokens".to_owned()));
    };
    // Em motor, o modelo efetivo do transcript pode ser o apelido da Anthropic; o pedido é o do provedor.
    let model = match (&exec.competitor.engine, &exec.effective_model) {
        (None, Some(model)) => model.clone(),
        _ => exec.competitor.model.clone(),
    };
    // O registro não separa o cache de 1 h: toda escrita sai pela tarifa de 5 min, como na estimativa.
    let row = UsageRow {
        ts: LocalTs(0),
        source: "bench".to_owned(),
        provider: String::new(),
        model: model.clone(),
        project: String::new(),
        session_id: String::new(),
        input,
        output,
        cache_write,
        cache_read,
        subagente: false,
        account_id: None,
        codex_long_context: false,
        cache_write_1h: 0,
        fast: false,
        regravado: 0,
        regravado_1h: 0,
    };
    let estimate = session_cost::estimate_rows(vec![row], pricing);
    match estimate.cost_usd {
        Some(usd) => ExecCost { usd: Some(usd), source: Some("table_estimate"), null_reason: None },
        None if !estimate.has_usage => none("no_usage".to_owned()),
        None => {
            let models = if estimate.missing_models.is_empty() { model } else { estimate.missing_models.join(", ") };
            none(format!("missing_models: {models}"))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Ungraded {
    pub case: String,
    pub status: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct CostSummary {
    /// Soma das execuções com custo (gravado ou estimado).
    pub total_usd: f64,
    /// `total_usd` dividido pelas execuções com custo.
    pub per_case_usd: Option<f64>,
    pub with_cost: usize,
    /// Quantas dessas vieram da tabela, não do registro.
    pub estimated: usize,
    /// Execuções sem custo e o motivo.
    pub without: Vec<Ungraded>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct CompetitorRow {
    #[serde(flatten)]
    pub info: CompetitorInfo,
    pub label: String,
    pub env: Vec<EnvMark>,
    pub executions: usize,
    pub graded: usize,
    /// Média simples de `pct` das execuções com nota, uma casa.
    pub mean_pct: Option<f64>,
    pub regressions: u64,
    /// Só das execuções com nota.
    pub mean_agent_s: Option<f64>,
    pub cost: CostSummary,
    pub tokens_scope: Vec<String>,
    pub ungraded: Vec<Ungraded>,
    pub ungraded_by_status: BTreeMap<String, usize>,
    /// Casos da rodada sem `record.json` deste competidor (rodada interrompida).
    pub missing_cases: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Cell {
    pub status: String,
    pub pct: Option<f64>,
    pub regressions: Option<u64>,
    pub cost: ExecCost,
    pub agent_s: Option<u64>,
    pub grade_note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct CaseRow {
    pub case: String,
    /// Por id de competidor; competidor sem registro no caso fica de fora.
    pub cells: BTreeMap<String, Cell>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct SuspectCase {
    pub case: String,
    /// Competidores cuja nota no caso entrou na comparação (com nota e sem `grade_note`).
    pub compared: usize,
    pub competitors: usize,
    pub tests: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct LeakRow {
    pub case: String,
    pub competitor: String,
    #[serde(flatten)]
    pub leak: LeakOut,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Report {
    pub run_id: String,
    pub env: Option<String>,
    pub competitors: Vec<CompetitorRow>,
    pub cases: Vec<CaseRow>,
    pub suspect_tests: Vec<SuspectCase>,
    pub leak_suspects: Vec<LeakRow>,
    /// Registros que o placar não leu, com o motivo: o placar sai sem eles.
    pub unreadable: Vec<String>,
}

/// O que `load` devolve: o `run.json`, as execuções lidas e os registros que ficaram de fora, com o motivo.
pub(crate) type Loaded = (Value, Vec<Exec>, Vec<String>);

/// Lê `run.json` e `exec/*/record.json` de uma rodada, qualquer que seja o nome da pasta da execução.
///
/// # Errors
///
/// `run.json` ausente ou ilegível, ou a pasta `exec` que não abre.
pub(crate) fn load(run_dir: &Path) -> Result<Loaded, String> {
    let run_file = run_dir.join("run.json");
    let text = std::fs::read_to_string(&run_file).map_err(|error| format!("{}: {error}", run_file.display()))?;
    let run: Value = serde_json::from_str(&text).map_err(|error| format!("{}: {error}", run_file.display()))?;
    let exec_dir = run_dir.join("exec");
    let mut dirs: Vec<_> = match std::fs::read_dir(&exec_dir) {
        Ok(entries) => entries.flatten().map(|entry| entry.path()).filter(|path| path.is_dir()).collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(format!("{}: {error}", exec_dir.display())),
    };
    dirs.sort();
    let mut execs: Vec<Exec> = Vec::new();
    let mut unreadable = Vec::new();
    for dir in dirs {
        let path = dir.join("record.json");
        let parsed = std::fs::read_to_string(&path)
            .map_err(|error| error.to_string())
            .and_then(|text| serde_json::from_str::<Value>(&text).map_err(|error| error.to_string()))
            .and_then(|value| parse_record(&value).ok_or_else(|| "sem case ou competitor.id".to_owned()));
        match parsed {
            Ok(exec) if execs.iter().any(|seen| seen.case == exec.case && seen.competitor.id == exec.competitor.id) => {
                unreadable.push(format!("{}: registro repetido de {} × {}", path.display(), exec.case, exec.competitor.id));
            }
            Ok(exec) => execs.push(exec),
            Err(reason) => unreadable.push(format!("{}: {reason}", path.display())),
        }
    }
    Ok((run, execs, unreadable))
}

/// O placar. A ordem dos competidores e dos casos é a do `run.json`; o que só aparece nos registros vem depois.
pub(crate) fn build(run_id: &str, run: &Value, execs: &[Exec], unreadable: Vec<String>, pricing: &Pricing) -> Report {
    let mut competitors: Vec<CompetitorInfo> =
        run["competitors"].as_array().map(|items| items.iter().filter_map(CompetitorInfo::from_value).collect()).unwrap_or_default();
    let mut extra: Vec<&CompetitorInfo> =
        execs.iter().map(|exec| &exec.competitor).filter(|info| !competitors.iter().any(|known| known.id == info.id)).collect();
    extra.sort_by(|a, b| a.id.cmp(&b.id));
    extra.dedup_by(|a, b| a.id == b.id);
    let extra: Vec<CompetitorInfo> = extra.into_iter().cloned().collect();
    competitors.extend(extra);

    let mut cases: Vec<String> = run["cases"].as_array().map(|items| items.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default();
    let extra_cases: BTreeSet<String> = execs.iter().map(|exec| exec.case.clone()).filter(|case| !cases.contains(case)).collect();
    cases.extend(extra_cases);

    let costs: Vec<ExecCost> = execs.iter().map(|exec| exec_cost(exec, pricing)).collect();
    let rows = competitors.iter().map(|info| competitor_row(info, &cases, execs, &costs)).collect();
    let case_rows = cases.iter().map(|case| case_row(case, execs, &costs)).collect();
    let leak_suspects = execs
        .iter()
        .flat_map(|exec| exec.leak_suspects.iter().map(|leak| LeakRow { case: exec.case.clone(), competitor: exec.competitor.id.clone(), leak: leak.clone() }))
        .collect();
    Report {
        run_id: run_id.to_owned(),
        env: run["env"].as_str().map(str::to_owned),
        suspect_tests: suspects(&cases, competitors.len(), execs),
        competitors: rows,
        cases: case_rows,
        leak_suspects,
        unreadable,
    }
}

fn case_row(case: &str, execs: &[Exec], costs: &[ExecCost]) -> CaseRow {
    let cells = execs
        .iter()
        .zip(costs)
        .filter(|(exec, _)| exec.case == case)
        .map(|(exec, cost)| {
            let graded = exec.graded();
            let cell = Cell {
                status: exec.status.clone(),
                pct: graded.map(|(pct, _)| pct),
                regressions: graded.map(|(_, regressions)| regressions),
                cost: cost.clone(),
                agent_s: exec.agent_s,
                grade_note: exec.grade_note.clone(),
            };
            (exec.competitor.id.clone(), cell)
        })
        .collect();
    CaseRow { case: case.to_owned(), cells }
}

#[allow(clippy::cast_precision_loss, reason = "poucas execuções")]
fn competitor_row(info: &CompetitorInfo, cases: &[String], execs: &[Exec], costs: &[ExecCost]) -> CompetitorRow {
    let mine: Vec<(&Exec, &ExecCost)> = execs.iter().zip(costs).filter(|(exec, _)| exec.competitor.id == info.id).collect();
    let graded: Vec<(f64, u64, Option<u64>)> =
        mine.iter().filter_map(|(exec, _)| exec.graded().map(|(pct, regressions)| (pct, regressions, exec.agent_s))).collect();
    let ungraded: Vec<Ungraded> = mine
        .iter()
        .filter(|(exec, _)| exec.graded().is_none())
        .map(|(exec, _)| Ungraded { case: exec.case.clone(), status: exec.status.clone(), reason: exec.ungraded_reason() })
        .collect();
    let mut ungraded_by_status = BTreeMap::new();
    for item in &ungraded {
        *ungraded_by_status.entry(item.status.clone()).or_insert(0) += 1;
    }
    let env: BTreeSet<EnvMark> =
        mine.iter().map(|(exec, _)| EnvMark { env: exec.env.clone(), left_on: exec.env_left_on.clone(), removed: exec.env_removed.clone() }).collect();
    let tokens_scope: BTreeSet<String> = mine.iter().filter_map(|(exec, _)| exec.tokens_scope.clone()).collect();
    let with_cost: Vec<(f64, &'static str)> = mine.iter().filter_map(|(_, cost)| cost.usd.zip(cost.source)).collect();
    let total_usd: f64 = with_cost.iter().map(|(usd, _)| usd).sum();
    let cost = CostSummary {
        total_usd,
        per_case_usd: (!with_cost.is_empty()).then(|| total_usd / with_cost.len() as f64),
        with_cost: with_cost.len(),
        estimated: with_cost.iter().filter(|(_, source)| *source == "table_estimate").count(),
        without: mine
            .iter()
            .filter(|(_, cost)| cost.usd.is_none())
            .map(|(exec, cost)| Ungraded { case: exec.case.clone(), status: exec.status.clone(), reason: cost.null_reason.clone().unwrap_or_default() })
            .collect(),
    };
    let times: Vec<u64> = graded.iter().filter_map(|(_, _, time)| *time).collect();
    let pcts: Vec<f64> = graded.iter().map(|(pct, _, _)| *pct).collect();
    CompetitorRow {
        label: info.label(),
        info: info.clone(),
        env: env.into_iter().collect(),
        executions: mine.len(),
        graded: graded.len(),
        mean_pct: mean_tenths(&pcts),
        regressions: graded.iter().map(|(_, regressions, _)| regressions).sum(),
        mean_agent_s: (!times.is_empty()).then(|| times.iter().sum::<u64>() as f64 / times.len() as f64),
        cost,
        tokens_scope: tokens_scope.into_iter().collect(),
        ungraded,
        ungraded_by_status,
        missing_cases: cases.iter().filter(|case| !mine.iter().any(|(exec, _)| exec.case == **case)).cloned().collect(),
    }
}

/// Média com uma casa, somada em décimos inteiros: `pct` já tem uma casa, e a soma em `f64` decidiria o meio
/// (86,45) pelo erro binário.
#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation, reason = "notas de 0 a 100 com uma casa")]
fn mean_tenths(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let tenths: i64 = values.iter().map(|value| (value * 10.0).round() as i64).sum();
    Some((tenths as f64 / values.len() as f64).round() / 10.0)
}

/// Ids que falharam em todos os competidores com nota no caso, com ao menos dois para comparar (R9). A nota com
/// `grade_note` (setup da nota quebrado pelo diff) dá todo id como falho e fica fora da comparação.
fn suspects(cases: &[String], competitors: usize, execs: &[Exec]) -> Vec<SuspectCase> {
    let mut out = Vec::new();
    for case in cases {
        let compared: Vec<&Exec> = execs.iter().filter(|exec| exec.case == *case && exec.graded().is_some() && exec.grade_note.is_none()).collect();
        let Some((first, rest)) = compared.split_first() else { continue };
        if rest.is_empty() {
            continue;
        }
        let mut tests: BTreeSet<&str> = first.failed.iter().map(String::as_str).collect();
        for exec in rest {
            tests.retain(|id| exec.failed.iter().any(|failed| failed == id));
        }
        if !tests.is_empty() {
            out.push(SuspectCase { case: case.clone(), compared: compared.len(), competitors, tests: tests.into_iter().map(str::to_owned).collect() });
        }
    }
    out
}

/// O placar em texto, para o terminal.
pub(crate) fn text(report: &Report) -> String {
    let mut out = String::new();
    let executions: usize = report.competitors.iter().map(|row| row.executions).sum();
    let _ = write!(out, "rodada {} · {executions} execuções", report.run_id);
    if let Some(env) = &report.env {
        let _ = write!(out, " · ambiente pedido {env}");
    }
    out.push('\n');
    for line in &report.unreadable {
        let _ = writeln!(out, "aviso: registro fora do placar: {line}");
    }

    out.push_str("\ncompetidores\n");
    for row in &report.competitors {
        let marks: Vec<String> = row.env.iter().map(EnvMark::text).collect();
        let marks = if marks.is_empty() { "sem registro".to_owned() } else { marks.join(" | ") };
        let _ = writeln!(out, "  {}  {} [{marks}]", row.info.id, row.label);
        let mean = row.mean_pct.map_or_else(|| "sem nota".to_owned(), |pct| format!("{pct:.1}%"));
        let time = row.mean_agent_s.map_or_else(|| "?".to_owned(), |secs| format!("{secs:.0} s"));
        let _ = writeln!(out, "    média {mean} em {} com nota · regressões {} · tempo médio {time}", row.graded, row.regressions);
        let _ = writeln!(out, "    custo {}", cost_line(&row.cost, &row.tokens_scope));
        if row.ungraded.is_empty() {
            out.push_str("    sem nota: nenhuma\n");
        } else {
            let items: Vec<String> = row.ungraded.iter().map(|item| format!("{} {}", item.case, item.reason)).collect();
            let _ = writeln!(out, "    sem nota: {} ({})", row.ungraded.len(), items.join("; "));
        }
        if !row.missing_cases.is_empty() {
            let _ = writeln!(out, "    sem registro: {}", row.missing_cases.join(", "));
        }
    }

    out.push_str("\ncaso × competidor\n");
    out.push_str(&matrix(report));

    out.push_str("\ntestes suspeitos (falharam em todos os competidores com nota no caso)\n");
    if report.suspect_tests.is_empty() {
        out.push_str("  nenhum\n");
    }
    for suspect in &report.suspect_tests {
        let _ = writeln!(out, "  {} ({} de {} competidores comparados)", suspect.case, suspect.compared, suspect.competitors);
        for id in &suspect.tests {
            let _ = writeln!(out, "    {id}");
        }
    }

    out.push_str("\nsuspeitas de vazamento\n");
    if report.leak_suspects.is_empty() {
        out.push_str("  nenhuma\n");
    }
    for row in &report.leak_suspects {
        let _ = writeln!(out, "  {} × {}  {} em {}: {}", row.case, row.competitor, row.leak.kind, row.leak.tool, row.leak.excerpt);
    }
    out
}

fn cost_line(cost: &CostSummary, scopes: &[String]) -> String {
    let mut out = if cost.with_cost == 0 {
        "sem valor".to_owned()
    } else {
        let mut text = format!("US$ {:.2}", cost.total_usd);
        if cost.estimated > 0 {
            let _ = write!(text, " ({} de {} estimado(s) pela tabela)", cost.estimated, cost.with_cost);
        }
        if let Some(per_case) = cost.per_case_usd {
            let _ = write!(text, " · US$ {per_case:.2} por caso");
        }
        text
    };
    if !cost.without.is_empty() {
        let items: Vec<String> = cost.without.iter().map(|item| format!("{} {}", item.case, item.reason)).collect();
        let _ = write!(out, " · sem custo: {}", items.join("; "));
    }
    if !scopes.is_empty() {
        let _ = write!(out, " · tokens {}", scopes.join("/"));
    }
    out
}

fn matrix(report: &Report) -> String {
    let ids: Vec<&str> = report.competitors.iter().map(|row| row.info.id.as_str()).collect();
    let mut table: Vec<Vec<String>> = vec![std::iter::once("caso".to_owned()).chain(ids.iter().map(|id| (*id).to_owned())).collect()];
    let (mut estimated, mut noted) = (false, false);
    for row in &report.cases {
        let mut line = vec![row.case.clone()];
        for id in &ids {
            let Some(cell) = row.cells.get(*id) else {
                line.push("—".to_owned());
                continue;
            };
            let mut text = match (cell.pct, cell.regressions) {
                (Some(pct), Some(regressions)) => format!("{pct:.1}% r{regressions}"),
                _ => cell.status.clone(),
            };
            if cell.grade_note.is_some() {
                noted = true;
                text.push('!');
            }
            if let Some(usd) = cell.cost.usd {
                let _ = write!(text, " US$ {usd:.2}");
                if cell.cost.source == Some("table_estimate") {
                    estimated = true;
                    text.push('*');
                }
            }
            line.push(text);
        }
        table.push(line);
    }
    let widths: Vec<usize> = (0..table[0].len()).map(|column| table.iter().map(|line| line[column].chars().count()).max().unwrap_or(0)).collect();
    let mut out = String::new();
    for line in &table {
        let cells: Vec<String> = line.iter().zip(&widths).map(|(cell, width)| format!("{cell}{}", " ".repeat(width - cell.chars().count()))).collect();
        let _ = writeln!(out, "  {}", cells.join("  ").trim_end());
    }
    out.push_str("  rN = regressões; — = sem registro\n");
    if estimated {
        out.push_str("  * custo estimado pela tabela (o registro não tem custo)\n");
    }
    if noted {
        out.push_str("  ! nota com o setup da nota quebrado pelo diff (todos os testes contam como falha)\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pricing() -> (tempfile::TempDir, Pricing) {
        let dir = tempfile::tempdir().unwrap();
        let pricing = Pricing::load(dir.path());
        (dir, pricing)
    }

    fn competitor(id: &str, harness: &str, model: &str) -> Value {
        json!({"id": id, "name": format!("Nome {id}"), "harness": harness, "model": model})
    }

    /// Registro com nota e custo gravado de US$ 1; `extra` troca campos de topo.
    fn record(case: &str, comp: &Value, pct: f64, regressions: u64, failed: &[&str], extra: Value) -> Value {
        let mut value = json!({
            "format": 1, "run_id": "r", "exec_id": format!("{case}__{}", comp["id"].as_str().unwrap()), "case": case,
            "competitor": comp, "env": "clean", "env_left_on": [], "env_removed": [], "status": "ok", "invalid_reason": null,
            "score": {"new_ok": 1, "new_total": 1, "pct": pct, "regressions": regressions, "missing_ids": 0},
            "failed": failed, "time": {"agent_s": 100, "setup_s": 1, "grade_s": 1},
            "tokens": null, "cost": {"usd": 1.0, "source": "table", "missing_models": [], "null_reason": null},
            "turns": 3, "files_changed": [], "effective": {"model": comp["model"]}, "tokens_scope": "all", "grade_note": null,
            "leak_suspects": [],
        });
        if let (Some(fields), Value::Object(more)) = (value.as_object_mut(), extra) {
            fields.extend(more);
        }
        value
    }

    fn execs(records: &[Value]) -> Vec<Exec> {
        records.iter().map(|record| parse_record(record).unwrap()).collect()
    }

    fn run(competitors: &[&Value], cases: &[&str]) -> Value {
        json!({"run_id": "r", "env": "clean", "competitors": competitors, "cases": cases})
    }

    #[test]
    fn mean_counts_only_graded_and_rounds_the_half_up_in_tenths() {
        let (_dir, pricing) = pricing();
        let a = competitor("a", "claude", "claude-opus-5-5");
        // 97,5 + 81,8 + 66,7 + 99,8 = 345,8 → média 86,45, que sai 86,5.
        let records = [
            record("C1", &a, 97.5, 0, &[], json!({})),
            record("C2", &a, 81.8, 1, &[], json!({})),
            record("C3", &a, 66.7, 2, &[], json!({})),
            record("C4", &a, 99.8, 0, &[], json!({})),
            record("C5", &a, 0.0, 0, &[], json!({"status": "account_limit", "score": null})),
            record("C6", &a, 0.0, 0, &[], json!({"status": "invalid", "invalid_reason": "esforço não aplicado", "score": null})),
            // Status com nota, mas o registro não trouxe o score: sem nota, com o porquê.
            record("C7", &a, 0.0, 0, &[], json!({"status": "timeout", "score": null})),
        ];
        let report = build("r", &run(&[&a], &["C1", "C2", "C3", "C4", "C5", "C6", "C7"]), &execs(&records), Vec::new(), &pricing);
        let row = &report.competitors[0];
        assert_eq!(row.mean_pct, Some(86.5));
        assert_eq!((row.graded, row.executions, row.regressions), (4, 7, 3));
        assert_eq!(row.ungraded_by_status, BTreeMap::from([("account_limit".to_owned(), 1), ("invalid".to_owned(), 1), ("timeout".to_owned(), 1)]));
        let reasons: Vec<&str> = row.ungraded.iter().map(|item| item.reason.as_str()).collect();
        assert_eq!(reasons, ["account_limit", "invalid (esforço não aplicado)", "timeout sem score no registro"]);
        let text = text(&report);
        assert!(text.contains("média 86.5% em 4 com nota · regressões 3 · tempo médio 100 s"), "{text}");
        assert!(text.contains("sem nota: 3 (C5 account_limit; C6 invalid (esforço não aplicado); C7 timeout sem score no registro)"), "{text}");
    }

    #[test]
    fn name_carries_harness_model_and_env_mark() {
        let (_dir, pricing) = pricing();
        let codex = json!({"id": "cx", "name": "Codex", "harness": "codex", "model": "gpt-6.2-sol", "effort": "high"});
        let motor = json!({"id": "mt", "name": "Motor", "harness": "claude", "model": "gpt-6.2-sol", "engine": "sol"});
        let records = [
            record("C1", &codex, 50.0, 0, &[], json!({
                "env": "clean_partial", "env_left_on": ["codex_global_instructions", "codex_user_config"], "env_removed": ["codex_project_hooks"],
            })),
            record("C1", &motor, 50.0, 0, &[], json!({"env": "user"})),
        ];
        let report = build("r", &run(&[&codex, &motor], &["C1"]), &execs(&records), Vec::new(), &pricing);
        assert_eq!(report.competitors[0].label, "Codex (codex · gpt-6.2-sol · high)");
        assert_eq!(report.competitors[1].label, "Motor (claude via motor sol · gpt-6.2-sol)");
        let text = text(&report);
        assert!(
            text.contains("  cx  Codex (codex · gpt-6.2-sol · high) [env clean_partial: ficou ligado codex_global_instructions, codex_user_config; saiu também codex_project_hooks]\n"),
            "{text}"
        );
        assert!(text.contains("  mt  Motor (claude via motor sol · gpt-6.2-sol) [env user]\n"), "{text}");
    }

    #[test]
    fn suspects_are_the_ids_every_compared_competitor_failed() {
        let (_dir, pricing) = pricing();
        let (a, b, c) = (competitor("a", "claude", "m"), competitor("b", "codex", "m"), competitor("c", "codex", "m"));
        let records = [
            record("C1", &a, 50.0, 0, &["t::comum", "t::so_a"], json!({})),
            record("C1", &b, 50.0, 0, &["t::comum", "t::so_b"], json!({})),
            // Setup da nota quebrado pelo diff: todo id falhou, e ele não decide o que é suspeito.
            record("C1", &c, 0.0, 0, &["t::comum", "t::so_a", "t::so_b"], json!({"grade_note": "setup_failed_after_agent_diff"})),
            // Um só competidor com nota no caso: nada para comparar.
            record("C2", &a, 0.0, 0, &["t::x"], json!({})),
            record("C2", &b, 0.0, 0, &["t::x"], json!({"status": "setup_error", "score": null})),
        ];
        let report = build("r", &run(&[&a, &b, &c], &["C1", "C2"]), &execs(&records), Vec::new(), &pricing);
        assert_eq!(report.suspect_tests, [SuspectCase { case: "C1".into(), compared: 2, competitors: 3, tests: vec!["t::comum".into()] }]);
        let text = text(&report);
        assert!(text.contains("  C1 (2 de 3 competidores comparados)\n    t::comum\n"), "{text}");
        assert!(text.contains("0.0% r0! US$ 1.00"), "{text}");
        assert!(text.contains("  ! nota com o setup da nota quebrado pelo diff"), "{text}");
    }

    #[test]
    fn null_cost_with_tokens_is_estimated_by_the_table_and_said_so() {
        let (_dir, pricing) = pricing();
        let opus = competitor("cc", "claude", "claude-opus-5-5");
        let tokens = json!({"input": 1_000_000, "cache_read": 1_000_000, "cache_write": 0, "output": 100_000});
        let null_cost = |reason: &str| json!({"usd": null, "source": "table", "missing_models": [], "null_reason": reason});
        let records = [
            record("C1", &opus, 100.0, 0, &[], json!({"tokens": tokens, "cost": null_cost("not_computed")})),
            record("C2", &opus, 100.0, 0, &[], json!({"cost": {"usd": 2.5, "source": "table", "missing_models": [], "null_reason": null}})),
            record("C3", &opus, 100.0, 0, &[], json!({"tokens": null, "cost": null_cost("no_output_recorded")})),
            record("C4", &opus, 100.0, 0, &[], json!({"tokens": tokens, "cost": null_cost("engine_model_unknown")})),
        ];
        let report = build("r", &run(&[&opus], &["C1", "C2", "C3", "C4"]), &execs(&records), Vec::new(), &pricing);
        let cost = &report.competitors[0].cost;
        // Opus 5.5 na tabela embutida: entrada 4, saída 20, cache lido 0,2 por milhão → 4 + 2 + 0,2.
        assert!((cost.total_usd - (6.2 + 2.5)).abs() < 1e-9, "{cost:?}");
        assert_eq!((cost.with_cost, cost.estimated), (2, 1));
        assert!((cost.per_case_usd.unwrap() - 4.35).abs() < 1e-9, "{cost:?}");
        let without: Vec<(&str, &str)> = cost.without.iter().map(|item| (item.case.as_str(), item.reason.as_str())).collect();
        assert_eq!(without, [("C3", "no_output_recorded"), ("C4", "engine_model_unknown")]);
        assert_eq!(report.cases[0].cells["cc"].cost.source, Some("table_estimate"));
        assert_eq!(report.cases[1].cells["cc"].cost.source, Some("record"));
        let text = text(&report);
        assert!(
            text.contains("custo US$ 8.70 (1 de 2 estimado(s) pela tabela) · US$ 4.35 por caso · sem custo: C3 no_output_recorded; C4 engine_model_unknown · tokens all"),
            "{text}"
        );
        assert!(text.contains("100.0% r0 US$ 6.20*") && text.contains("  * custo estimado pela tabela"), "{text}");
    }

    #[test]
    fn model_without_rate_stays_without_cost_and_names_the_model() {
        let (_dir, pricing) = pricing();
        let other = competitor("x", "claude", "modelo-sem-tarifa-x");
        let records = [record("C1", &other, 10.0, 0, &[], json!({
            "tokens": {"input": 1, "cache_read": 1, "cache_write": 1, "output": 1},
            "cost": {"usd": null, "source": "table", "missing_models": [], "null_reason": "not_computed"},
        }))];
        let report = build("r", &run(&[&other], &["C1"]), &execs(&records), Vec::new(), &pricing);
        let cost = &report.competitors[0].cost;
        assert_eq!((cost.with_cost, cost.without[0].reason.as_str()), (0, "missing_models: modelo-sem-tarifa-x"));
        assert!(text(&report).contains("custo sem valor · sem custo: C1 missing_models: modelo-sem-tarifa-x"), "{}", text(&report));
    }

    #[test]
    fn matrix_marks_missing_records_and_leaks_are_listed() {
        let (_dir, pricing) = pricing();
        let (a, b) = (competitor("a", "claude", "m"), competitor("b", "codex", "m"));
        let records = [
            record("C1", &a, 75.0, 2, &[], json!({"leak_suspects": [{"kind": "suite_path", "tool": "Bash", "excerpt": "cat ~/suite/x"}]})),
            record("C1", &b, 0.0, 0, &[], json!({"status": "account_limit", "score": null, "cost": {"usd": null, "null_reason": "no_usage"}})),
            record("C2", &a, 100.0, 0, &[], json!({})),
        ];
        let report = build("r", &run(&[&a, &b], &["C1", "C2"]), &execs(&records), Vec::new(), &pricing);
        assert_eq!(report.competitors[1].missing_cases, ["C2"]);
        let text = text(&report);
        assert!(text.contains("  caso  a                  b\n"), "{text}");
        assert!(text.contains("  C1    75.0% r2 US$ 1.00   account_limit\n"), "{text}");
        assert!(text.contains("  C2    100.0% r0 US$ 1.00  —\n"), "{text}");
        assert!(text.contains("    sem registro: C2\n"), "{text}");
        assert!(text.contains("  C1 × a  suite_path em Bash: cat ~/suite/x\n"), "{text}");
        let value = serde_json::to_value(&report).unwrap();
        assert_eq!(value["competitors"][0]["mean_pct"], json!(87.5));
        assert_eq!(value["competitors"][0]["id"], "a");
        assert_eq!(value["cases"][0]["cells"]["b"]["status"], "account_limit");
        assert_eq!(value["leak_suspects"][0]["kind"], "suite_path");
    }

    #[test]
    fn load_reads_records_in_any_exec_folder_and_lists_the_bad_ones() {
        let dir = tempfile::tempdir().unwrap();
        let a = competitor("a", "claude", "m");
        std::fs::write(dir.path().join("run.json"), run(&[&a], &["C1"]).to_string()).unwrap();
        let write = |name: &str, text: &str| {
            let path = dir.path().join("exec").join(name);
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(path.join("record.json"), text).unwrap();
        };
        // A rodada importada nomeia a pasta com hífen: o caso e o competidor vêm do registro.
        write("C1-a", &record("C1", &a, 50.0, 0, &[], json!({})).to_string());
        write("C1__a", &record("C1", &a, 60.0, 0, &[], json!({})).to_string());
        write("quebrado", "{\"case\": ");
        let (run, execs, unreadable) = load(dir.path()).unwrap();
        assert_eq!(run["cases"], json!(["C1"]));
        assert_eq!(execs.len(), 1);
        assert_eq!(execs[0].score, Some((50.0, 0)));
        assert_eq!(unreadable.len(), 2, "{unreadable:?}");
        assert!(unreadable.iter().any(|line| line.contains("registro repetido de C1 × a")), "{unreadable:?}");
        assert!(load(&dir.path().join("nada")).unwrap_err().contains("run.json"));
    }
}
