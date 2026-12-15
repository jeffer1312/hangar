//! Custo previsto antes de abrir a primeira sessão. Por execução: a média do custo de execuções anteriores
//! do mesmo competidor no mesmo caso; sem elas, os tokens médios do mesmo modelo no caso, preçados pela tabela;
//! sem nada, "sem base".
use std::fmt::Write as _;
use std::path::Path;

use hangar_costs::pricing::Pricing;
use hangar_costs::py::LocalTs;
use hangar_costs::rows::UsageRow;
use hangar_costs::session_cost;
use serde::Serialize;
use serde_json::{Value, json};

use crate::suite::Competitor;

/// O que um registro anterior conta para a estimativa.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Past {
    pub case: String,
    pub competitor: String,
    pub model: String,
    pub usd: Option<f64>,
    /// Registro com nota (`ok`, `timeout`, `asked`): só ele entra na média do competidor.
    pub graded: bool,
    /// `[input, cache_read, cache_write, output]`.
    pub tokens: Option<[i64; 4]>,
}

/// De onde saiu o valor de uma execução.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "source", rename_all = "snake_case")]
pub(crate) enum Basis {
    /// Média do custo de `count` execuções com nota do mesmo competidor no caso.
    SameCompetitor { count: usize },
    /// Tokens médios de `count` execuções do mesmo modelo no caso, preçados agora.
    SameModel { count: usize },
    /// Nada para comparar, ou o modelo sem tarifa.
    None,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Line {
    pub case: String,
    pub competitor: String,
    pub usd: Option<f64>,
    #[serde(flatten)]
    pub basis: Basis,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Estimate {
    pub lines: Vec<Line>,
    /// Soma das execuções com valor.
    pub total_usd: f64,
    pub unestimated: usize,
}

/// Lê `<raiz>/runs/*/exec/*/record.json`, menos a rodada `skip` (a que está rodando). Registro ilegível é
/// pulado: a estimativa só fica com menos base.
pub(crate) fn load_history(bench_root: &Path, skip: Option<&str>) -> Vec<Past> {
    let mut out = Vec::new();
    let Ok(runs) = std::fs::read_dir(bench_root.join("runs")) else { return out };
    for run in runs.flatten() {
        if skip.is_some_and(|skip| run.file_name() == skip) {
            continue;
        }
        let Ok(execs) = std::fs::read_dir(run.path().join("exec")) else { continue };
        for exec in execs.flatten() {
            let Ok(text) = std::fs::read_to_string(exec.path().join("record.json")) else { continue };
            let Ok(record) = serde_json::from_str::<Value>(&text) else { continue };
            if let Some(past) = past_of(&record) {
                out.push(past);
            }
        }
    }
    out
}

fn past_of(record: &Value) -> Option<Past> {
    let tokens = &record["tokens"];
    let token = |key: &str| tokens[key].as_i64();
    // Registro sem tokens (o piloto sem saída gravada) ainda pode ter custo.
    let tokens = (|| Some([token("input")?, token("cache_read")?, token("cache_write")?, token("output")?]))();
    Some(Past {
        case: record["case"].as_str()?.to_owned(),
        competitor: record["competitor"]["id"].as_str()?.to_owned(),
        model: record["competitor"]["model"].as_str().unwrap_or_default().to_owned(),
        usd: record["cost"]["usd"].as_f64(),
        graded: matches!(record["status"].as_str(), Some("ok" | "timeout" | "asked")),
        tokens,
    })
}

/// A estimativa de cada par caso × competidor, na ordem da rodada.
pub(crate) fn estimate(pairs: &[(String, Competitor)], history: &[Past], pricing: &Pricing) -> Estimate {
    let mut lines = Vec::with_capacity(pairs.len());
    for (case, competitor) in pairs {
        lines.push(line(case, competitor, history, pricing));
    }
    let total_usd = lines.iter().filter_map(|line| line.usd).sum();
    let unestimated = lines.iter().filter(|line| line.usd.is_none()).count();
    Estimate { lines, total_usd, unestimated }
}

fn line(case: &str, competitor: &Competitor, history: &[Past], pricing: &Pricing) -> Line {
    let make = |usd, basis| Line { case: case.to_owned(), competitor: competitor.id.clone(), usd, basis };
    // Execução sem nota (limite, erro, setup) parou no meio: o custo dela não representa a próxima.
    let costs: Vec<f64> = history
        .iter()
        .filter(|past| past.graded && past.case == case && past.competitor == competitor.id)
        .filter_map(|past| past.usd)
        .collect();
    if !costs.is_empty() {
        return make(Some(mean(&costs)), Basis::SameCompetitor { count: costs.len() });
    }
    let tokens: Vec<[i64; 4]> = history.iter().filter(|past| past.case == case && past.model == competitor.model).filter_map(|past| past.tokens).collect();
    if tokens.is_empty() {
        return make(None, Basis::None);
    }
    let count = i64::try_from(tokens.len()).unwrap_or(i64::MAX);
    let average = |index: usize| tokens.iter().map(|t| t[index]).sum::<i64>() / count;
    let row = UsageRow {
        ts: LocalTs(0),
        source: "bench".to_owned(),
        provider: String::new(),
        model: competitor.model.clone(),
        project: String::new(),
        session_id: String::new(),
        input: average(0),
        output: average(3),
        cache_write: average(2),
        cache_read: average(1),
        subagente: false,
        account_id: None,
        codex_long_context: false,
        cache_write_1h: 0,
        fast: false,
        regravado: 0,
        regravado_1h: 0,
    };
    match session_cost::estimate_rows(vec![row], pricing).cost_usd {
        Some(usd) => make(Some(usd), Basis::SameModel { count: tokens.len() }),
        None => make(None, Basis::None),
    }
}

#[allow(clippy::cast_precision_loss, reason = "poucas execuções")]
fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len() as f64
}

/// Por que a rodada não pode começar com esta estimativa; `None` = pode.
pub(crate) fn refusal(estimate: &Estimate, max_usd: Option<f64>, allow_unestimated: bool) -> Option<String> {
    let max = max_usd?;
    if estimate.total_usd > max {
        return Some(format!("estimativa US$ {:.2} passa de --max-usd {max:.2}", estimate.total_usd));
    }
    if estimate.unestimated > 0 && !allow_unestimated {
        return Some(format!(
            "{} execução(ões) sem base de custo e --max-usd dado; use --allow-unestimated para rodar assim mesmo",
            estimate.unestimated
        ));
    }
    None
}

/// A estimativa para o `run.json`.
pub(crate) fn to_json(estimate: &Estimate, max_usd: Option<f64>) -> Value {
    json!({"lines": estimate.lines, "total_usd": estimate.total_usd, "unestimated": estimate.unestimated, "max_usd": max_usd})
}

/// O texto que `estimate` e `run` imprimem.
pub(crate) fn text(estimate: &Estimate) -> String {
    let width_case = estimate.lines.iter().map(|line| line.case.len()).max().unwrap_or(0);
    let width_comp = estimate.lines.iter().map(|line| line.competitor.len()).max().unwrap_or(0);
    let mut out = String::from("estimativa de custo:\n");
    for line in &estimate.lines {
        let value = line.usd.map_or_else(|| "sem base".to_owned(), |usd| format!("US$ {usd:.2}"));
        let basis = match line.basis {
            Basis::SameCompetitor { count } => format!("média de {count} execução(ões) do competidor no caso"),
            Basis::SameModel { count } => format!("tokens médios de {count} execução(ões) do modelo no caso"),
            Basis::None => String::new(),
        };
        let _ = writeln!(out, "  {:width_case$}  {:width_comp$}  {value:>11}  {basis}", line.case, line.competitor);
    }
    let _ = write!(out, "total: US$ {:.2}", estimate.total_usd);
    if estimate.unestimated > 0 {
        let _ = write!(out, " (+ {} sem base)", estimate.unestimated);
    }
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::suite::Harness;

    fn competitor(id: &str, model: &str) -> Competitor {
        Competitor {
            id: id.into(),
            name: id.into(),
            harness: Harness::Claude,
            model: model.into(),
            effort: None,
            account: None,
            engine: None,
            engine_account: None,
        }
    }

    fn past(case: &str, competitor: &str, model: &str, usd: Option<f64>, tokens: Option<[i64; 4]>) -> Past {
        Past { case: case.into(), competitor: competitor.into(), model: model.into(), usd, graded: true, tokens }
    }

    fn pricing() -> (tempfile::TempDir, Pricing) {
        let dir = tempfile::tempdir().unwrap();
        let pricing = Pricing::load(dir.path());
        (dir, pricing)
    }

    #[test]
    fn same_competitor_average_comes_first() {
        let (_dir, pricing) = pricing();
        let history = [
            past("A", "cc", "claude-opus-5-5", Some(1.0), None),
            past("A", "cc", "claude-opus-5-5", Some(2.0), None),
            past("A", "outro", "claude-opus-5-5", Some(50.0), Some([1, 1, 1, 1])),
            past("B", "cc", "claude-opus-5-5", Some(9.0), None),
            // Sem nota: parou no limite da conta, não entra na média.
            Past { graded: false, ..past("A", "cc", "claude-opus-5-5", Some(0.1), None) },
        ];
        let estimate = estimate(&[("A".into(), competitor("cc", "claude-opus-5-5"))], &history, &pricing);
        assert_eq!(estimate.lines[0].usd, Some(1.5));
        assert_eq!(estimate.lines[0].basis, Basis::SameCompetitor { count: 2 });
    }

    #[test]
    fn same_model_tokens_are_priced_by_the_table() {
        let (_dir, pricing) = pricing();
        // Opus 5.5 na tabela embutida: entrada 4, saída 20, cache lido 0,2 por milhão.
        let history = [past("A", "outro", "claude-opus-5-5", None, Some([1_000_000, 1_000_000, 0, 100_000]))];
        let estimate = estimate(&[("A".into(), competitor("cc-novo", "claude-opus-5-5"))], &history, &pricing);
        let usd = estimate.lines[0].usd.unwrap();
        assert!((usd - (4.0 + 0.2 + 2.0)).abs() < 1e-9, "{usd}");
        assert_eq!(estimate.lines[0].basis, Basis::SameModel { count: 1 });
    }

    #[test]
    fn nothing_to_compare_is_without_basis_and_max_usd_refuses_it() {
        let (_dir, pricing) = pricing();
        let history = [past("A", "cc", "claude-opus-5-5", Some(3.0), None)];
        let pairs = [("A".into(), competitor("cc", "claude-opus-5-5")), ("B".into(), competitor("cc", "claude-opus-5-5"))];
        let estimate = estimate(&pairs, &history, &pricing);
        assert_eq!((estimate.total_usd, estimate.unestimated), (3.0, 1));
        assert_eq!(estimate.lines[1].basis, Basis::None);
        assert!(refusal(&estimate, Some(2.0), true).unwrap().contains("passa de --max-usd"));
        assert!(refusal(&estimate, Some(10.0), false).unwrap().contains("--allow-unestimated"));
        assert_eq!(refusal(&estimate, Some(10.0), true), None);
        assert_eq!(refusal(&estimate, None, false), None, "sem --max-usd não há teto");
        assert!(text(&estimate).contains("total: US$ 3.00 (+ 1 sem base)"), "{}", text(&estimate));
    }

    #[test]
    fn history_skips_the_running_run_and_reads_records() {
        let dir = tempfile::tempdir().unwrap();
        let write = |run: &str, exec: &str, record: Value| {
            let path = dir.path().join("runs").join(run).join("exec").join(exec);
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(path.join("record.json"), record.to_string()).unwrap();
        };
        write("piloto2", "A__cc", json!({"case": "A", "status": "ok", "competitor": {"id": "cc", "model": "m"}, "cost": {"usd": 1.58},
            "tokens": {"input": 1, "cache_read": 2, "cache_write": 3, "output": 4}}));
        write("piloto2", "B__cc", json!({"case": "B", "competitor": {"id": "cc", "model": "m"}, "cost": {"usd": null}, "tokens": null}));
        write("atual", "A__cc", json!({"case": "A", "competitor": {"id": "cc", "model": "m"}, "cost": {"usd": 99.0}}));
        let mut history = load_history(dir.path(), Some("atual"));
        history.sort_by(|a, b| a.case.cmp(&b.case));
        assert_eq!(history, [past("A", "cc", "m", Some(1.58), Some([1, 2, 3, 4])), Past { graded: false, ..past("B", "cc", "m", None, None) }]);
    }
}
