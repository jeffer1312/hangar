//! Custo previsto antes de abrir a primeira sessão. Por execução: a média do custo de execuções anteriores
//! com nota do mesmo competidor no mesmo caso; sem elas, os tokens médios das execuções com nota do mesmo modelo no
//! caso, preçados pela tabela;
//! sem nada, "sem base".
use std::fmt::Write as _;
use std::path::Path;

use hangar_costs::pricing::Pricing;
use serde::Serialize;
use serde_json::{Value, json};

use crate::record::{self, graded};
use crate::report::{self, Exec};
use crate::suite::Competitor;

/// O que um registro anterior conta para a estimativa.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Past {
    pub case: String,
    pub competitor: String,
    pub model: String,
    pub usd: Option<f64>,
    /// Registro com nota (`record::GRADED`): só ele entra na média do competidor e na do modelo.
    pub graded: bool,
    /// `[input, cache_read, cache_write, output]`.
    pub tokens: Option<[i64; 4]>,
    pub run_id: String,
    pub agent_s: Option<u64>,
    /// O id da lista de cotas da conta que a sessão usou.
    pub account: Option<String>,
}

/// De onde saiu o valor de uma execução.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "source", rename_all = "snake_case")]
pub(crate) enum Basis {
    /// Média do custo de `count` execuções com nota do mesmo competidor no caso.
    SameCompetitor { count: usize },
    /// Tokens médios de `count` execuções com nota do mesmo modelo no caso, preçados agora.
    SameModel { count: usize },
    /// Nada para comparar, ou o modelo sem tarifa.
    None,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Line {
    pub case: String,
    pub competitor: String,
    /// As `repeat` execuções do par juntas.
    pub usd: Option<f64>,
    #[serde(flatten)]
    pub basis: Basis,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Estimate {
    pub lines: Vec<Line>,
    /// Soma das execuções com valor.
    pub total_usd: f64,
    /// Execuções sem base (pares sem valor × `repeat`).
    pub unestimated: usize,
    /// Execuções de cada par (`--repeat`).
    pub repeat: u32,
}

impl Past {
    fn of(exec: Exec, run_id: String) -> Self {
        Self {
            graded: graded(&exec.status),
            run_id,
            agent_s: exec.agent_s,
            account: exec.account,
            case: exec.case,
            competitor: exec.competitor.id,
            model: exec.competitor.model,
            usd: exec.cost_usd,
            tokens: exec.tokens,
        }
    }
}

/// Lê `<raiz>/runs/*/exec/*/record.json` pelo mesmo leitor do placar, menos a rodada `skip` (a que está
/// rodando) e os duelos de layout, que não têm nota. Registro ilegível é pulado: a estimativa só fica com menos base.
pub(crate) fn load_history(bench_root: &Path, skip: Option<&str>) -> Vec<Past> {
    let mut out = Vec::new();
    let Ok(runs) = std::fs::read_dir(bench_root.join("runs")) else { return out };
    for run in runs.flatten() {
        if skip.is_some_and(|skip| run.file_name() == skip) {
            continue;
        }
        if record::read_run_value(&run.path().join("run.json")).is_ok_and(|run| record::is_duel(&run)) {
            continue;
        }
        let Ok(execs) = std::fs::read_dir(run.path().join("exec")) else { continue };
        for exec in execs.flatten() {
            let Ok(text) = std::fs::read_to_string(exec.path().join("record.json")) else { continue };
            let Ok(record) = serde_json::from_str::<Value>(&text) else { continue };
            if let Some(exec) = report::parse_record(&record) {
                out.push(Past::of(exec, run.file_name().to_string_lossy().into_owned()));
            }
        }
    }
    out
}

/// A estimativa de cada par caso × competidor, na ordem da rodada, com as `repeat` execuções de cada par.
pub(crate) fn estimate(pairs: &[(String, Competitor)], history: &[Past], pricing: &Pricing, repeat: u32) -> Estimate {
    let repeat = repeat.max(1);
    let mut lines = Vec::with_capacity(pairs.len());
    for (case, competitor) in pairs {
        let mut line = line(case, competitor, history, pricing);
        line.usd = line.usd.map(|usd| usd * f64::from(repeat));
        lines.push(line);
    }
    let total_usd = lines.iter().filter_map(|line| line.usd).sum();
    let unestimated = lines.iter().filter(|line| line.usd.is_none()).count() * repeat as usize;
    Estimate { lines, total_usd, unestimated, repeat }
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
    let tokens: Vec<[i64; 4]> = history
        .iter()
        .filter(|past| past.graded && past.case == case && past.model == competitor.model)
        .filter_map(|past| past.tokens)
        .collect();
    if tokens.is_empty() {
        return make(None, Basis::None);
    }
    let count = i64::try_from(tokens.len()).unwrap_or(i64::MAX);
    let average = |index: usize| tokens.iter().map(|t| t[index]).sum::<i64>() / count;
    match report::price(&competitor.model, [average(0), average(1), average(2), average(3)], pricing).cost_usd {
        Some(usd) => make(Some(usd), Basis::SameModel { count: tokens.len() }),
        None => make(None, Basis::None),
    }
}

/// Segundos de agente previstos para uma execução: a média das execuções com nota do mesmo competidor no caso; sem
/// elas, as do mesmo modelo no caso.
#[allow(clippy::cast_precision_loss, reason = "segundos de agente")]
pub(crate) fn agent_time(case: &str, competitor: &Competitor, history: &[Past]) -> Option<f64> {
    let times = |same: &dyn Fn(&Past) -> bool| -> Vec<f64> {
        history.iter().filter(|past| past.graded && past.case == case && same(past)).filter_map(|past| past.agent_s).map(|s| s as f64).collect()
    };
    let own = times(&|past| past.competitor == competitor.id);
    let pool = if own.is_empty() { times(&|past| past.model == competitor.model) } else { own };
    (!pool.is_empty()).then(|| mean(&pool))
}

#[allow(clippy::cast_precision_loss, reason = "poucas execuções")]
fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len() as f64
}

/// Por que a rodada não pode começar com esta estimativa; `None` = pode.
pub(crate) fn refusal(estimate: &Estimate, max_usd: Option<f64>, allow_unestimated: bool) -> Option<String> {
    let max = max_usd?;
    if estimate.total_usd > max {
        return Some(format!("estimativa {} passa de --max-usd {max:.2}", report::usd(estimate.total_usd)));
    }
    if estimate.unestimated > 0 && !allow_unestimated {
        return Some(format!(
            "{} execução(ões) sem base de custo e --max-usd dado; use --allow-unestimated para rodar assim mesmo",
            estimate.unestimated
        ));
    }
    None
}

/// A estimativa para o `run.json`, com o aceite de rodar sem estimativa: a retomada confere o teto com ele.
pub(crate) fn to_json(estimate: &Estimate, max_usd: Option<f64>, allow_unestimated: bool) -> Value {
    json!({"lines": estimate.lines, "total_usd": estimate.total_usd, "unestimated": estimate.unestimated, "repeat": estimate.repeat,
        "max_usd": max_usd, "allow_unestimated": allow_unestimated})
}

/// O texto que `estimate` e `run` imprimem.
pub(crate) fn text(estimate: &Estimate) -> String {
    let width_case = estimate.lines.iter().map(|line| line.case.len()).max().unwrap_or(0);
    let width_comp = estimate.lines.iter().map(|line| line.competitor.len()).max().unwrap_or(0);
    let mut out = if estimate.repeat > 1 {
        format!("estimativa de custo ({} execuções de cada caso × competidor):\n", estimate.repeat)
    } else {
        String::from("estimativa de custo:\n")
    };
    for line in &estimate.lines {
        let value = line.usd.map_or_else(|| "sem base".to_owned(), report::usd);
        let basis = match line.basis {
            Basis::SameCompetitor { count } => format!("média de {count} execução(ões) do competidor no caso"),
            Basis::SameModel { count } => format!("tokens médios de {count} execução(ões) do modelo no caso"),
            Basis::None => String::new(),
        };
        let _ = writeln!(out, "  {:width_case$}  {:width_comp$}  {value:>11}  {basis}", line.case, line.competitor);
    }
    let _ = write!(out, "total: {}", report::usd(estimate.total_usd));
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
            service_tier: hangar_session_open_policy::ServiceTier::Default,
        }
    }

    fn past(case: &str, competitor: &str, model: &str, usd: Option<f64>, tokens: Option<[i64; 4]>) -> Past {
        Past { case: case.into(), competitor: competitor.into(), model: model.into(), usd, graded: true, tokens, run_id: String::new(), agent_s: None, account: None }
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
        let estimate = estimate(&[("A".into(), competitor("cc", "claude-opus-5-5"))], &history, &pricing, 1);
        assert_eq!(estimate.lines[0].usd, Some(1.5));
        assert_eq!(estimate.lines[0].basis, Basis::SameCompetitor { count: 2 });
        // `--repeat 3`: três execuções do par.
        let tripled = super::estimate(&[("A".into(), competitor("cc", "claude-opus-5-5"))], &history, &pricing, 3);
        assert_eq!((tripled.lines[0].usd, tripled.total_usd), (Some(4.5), 4.5));
        assert!(text(&tripled).starts_with("estimativa de custo (3 execuções de cada caso × competidor):\n"), "{}", text(&tripled));
    }

    #[test]
    fn same_model_tokens_are_priced_by_the_table() {
        let (_dir, pricing) = pricing();
        // Opus 5.5 na tabela embutida: entrada 4, saída 20, cache lido 0,2 por milhão.
        let history = [past("A", "outro", "claude-opus-5-5", None, Some([1_000_000, 1_000_000, 0, 100_000]))];
        let estimate = estimate(&[("A".into(), competitor("cc-novo", "claude-opus-5-5"))], &history, &pricing, 1);
        let usd = estimate.lines[0].usd.unwrap();
        assert!((usd - (4.0 + 0.2 + 2.0)).abs() < 1e-9, "{usd}");
        assert_eq!(estimate.lines[0].basis, Basis::SameModel { count: 1 });
    }

    #[test]
    fn same_model_tokens_skip_executions_without_grade() {
        let (_dir, pricing) = pricing();
        let graded = past("A", "outro", "claude-opus-5-5", None, Some([1_000_000, 1_000_000, 0, 100_000]));
        // Parou no limite da conta logo no começo: os poucos tokens puxariam a média para baixo.
        let stopped = Past { graded: false, ..past("A", "outro", "claude-opus-5-5", None, Some([10, 0, 0, 1])) };
        let pair = [("A".into(), competitor("cc-novo", "claude-opus-5-5"))];
        let estimate = estimate(&pair, &[graded, stopped.clone()], &pricing, 1);
        assert_eq!(estimate.lines[0].basis, Basis::SameModel { count: 1 });
        let usd = estimate.lines[0].usd.unwrap();
        assert!((usd - (4.0 + 0.2 + 2.0)).abs() < 1e-9, "{usd}");
        let only_stopped = super::estimate(&pair, &[stopped], &pricing, 1);
        assert_eq!((only_stopped.lines[0].usd, &only_stopped.lines[0].basis), (None, &Basis::None), "sem nota não é base");
    }

    #[test]
    fn nothing_to_compare_is_without_basis_and_max_usd_refuses_it() {
        let (_dir, pricing) = pricing();
        let history = [past("A", "cc", "claude-opus-5-5", Some(3.0), None)];
        let pairs = [("A".into(), competitor("cc", "claude-opus-5-5")), ("B".into(), competitor("cc", "claude-opus-5-5"))];
        let estimate = estimate(&pairs, &history, &pricing, 1);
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
        let of_pilot = |past: Past| Past { run_id: "piloto2".into(), ..past };
        assert_eq!(history, [of_pilot(past("A", "cc", "m", Some(1.58), Some([1, 2, 3, 4]))), of_pilot(Past { graded: false, ..past("B", "cc", "m", None, None) })]);
    }
}
