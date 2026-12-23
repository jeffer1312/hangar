//! Quem ganhou a rodada: os dois melhores competidores pela média, comparados caso a caso. Vitória só quando a
//! diferença média passa da margem (1,96 desvios-padrão da média das diferenças por caso); senão, empate.
use serde::Serialize;

use crate::report::{CaseRow, Report};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    /// A diferença cabe na margem (ou há um caso só para comparar).
    Tie,
    /// Mesma nota em todos os casos comparados.
    Exact,
    Win,
    /// Menos de dois competidores com nota, ou nenhum caso com nota dos dois.
    None,
}

/// O veredito de uma categoria (`all`, `front` ou `back`). `a` é o de maior média; com `win`, o vencedor.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Verdict {
    pub kind: Kind,
    pub a: Option<String>,
    pub b: Option<String>,
    pub mean_a: Option<f64>,
    pub mean_b: Option<f64>,
    /// Média das diferenças `a − b` nos casos com nota dos dois, em pontos percentuais.
    pub diff: Option<f64>,
    /// `1,96 · dp / √n` das diferenças; nula com menos de dois casos comparados.
    pub margin: Option<f64>,
    pub n_paired: usize,
    /// Casos comparados em que as notas diferem.
    pub differ: usize,
    pub graded_a: usize,
    pub total_a: usize,
    pub graded_b: usize,
    pub total_b: usize,
    pub cost_a: f64,
    pub cost_b: f64,
    /// Tempo médio do agente por caso, em segundos.
    pub time_a: Option<f64>,
    pub time_b: Option<f64>,
    /// Quanto custaria rodar de novo, duas vezes, os casos que diferem (os dois competidores).
    pub repeat_cost_usd: f64,
}

/// Os três vereditos que a tela mostra.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Verdicts {
    pub all: Verdict,
    pub front: Verdict,
    pub back: Verdict,
}

#[must_use]
pub(crate) fn verdicts(report: &Report) -> Verdicts {
    Verdicts { all: verdict(report, None), front: verdict(report, Some("front")), back: verdict(report, Some("back")) }
}

fn tenth(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn cent(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

fn mean(values: &[f64]) -> Option<f64> {
    #[allow(clippy::cast_precision_loss, reason = "contagem de casos")]
    (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
}

/// Os números de um dos dois comparados.
struct Side {
    graded: usize,
    total: usize,
    cost: f64,
    time: Option<f64>,
}

/// `category` nula = todos os casos.
#[must_use]
pub(crate) fn verdict(report: &Report, category: Option<&str>) -> Verdict {
    let cases: Vec<&CaseRow> = report.cases.iter().filter(|row| category.is_none_or(|wanted| row.category.as_deref() == Some(wanted))).collect();
    let pct = |row: &CaseRow, id: &str| row.cells.get(id).and_then(|cell| cell.pct);
    let mut ranked: Vec<(&str, f64)> = report
        .competitors
        .iter()
        .filter_map(|row| {
            let scores: Vec<f64> = cases.iter().filter_map(|case| pct(case, &row.info.id)).collect();
            mean(&scores).map(|value| (row.info.id.as_str(), value))
        })
        .collect();
    // Estável: na mesma média fica a ordem do run.json.
    ranked.sort_by(|x, y| y.1.total_cmp(&x.1));
    let dropped = |id: &str| report.competitors.iter().any(|row| row.dropped && row.info.id == id);
    // Quem saiu fez poucos casos: só entra no par quando não sobram dois que ficaram.
    if report.competitors.iter().filter(|row| !row.dropped).count() >= 2 {
        ranked.retain(|(id, _)| !dropped(id));
    }
    let total = cases.len();
    let side = |id: &str| {
        let graded = cases.iter().filter(|case| pct(case, id).is_some()).count();
        let cost: f64 = cases.iter().filter_map(|case| case.cells.get(id).and_then(|cell| cell.cost.usd)).sum();
        #[allow(clippy::cast_precision_loss, reason = "segundos de agente")]
        let times: Vec<f64> = cases.iter().filter_map(|case| case.cells.get(id).and_then(|cell| cell.agent_s)).map(|s| s as f64).collect();
        // Numa comparação parada no meio, só contam os casos que ele fez: o custo por tarefa sai deste número.
        let total = cases.iter().filter(|case| case.cells.contains_key(id)).count();
        Side { graded, total, cost: cent(cost), time: mean(&times).map(tenth) }
    };
    let mut out = Verdict {
        kind: Kind::None,
        a: None,
        b: None,
        mean_a: None,
        mean_b: None,
        diff: None,
        margin: None,
        n_paired: 0,
        differ: 0,
        graded_a: 0,
        total_a: total,
        graded_b: 0,
        total_b: total,
        cost_a: 0.0,
        cost_b: 0.0,
        time_a: None,
        time_b: None,
        repeat_cost_usd: 0.0,
    };
    if report.dropped_unread {
        return out;
    }
    let Some(&(first, first_mean)) = ranked.first() else { return out };
    let alone = side(first);
    (out.a, out.mean_a) = (Some(first.to_owned()), Some(tenth(first_mean)));
    (out.graded_a, out.total_a, out.cost_a, out.time_a) = (alone.graded, alone.total, alone.cost, alone.time);
    let Some(&(second, second_mean)) = ranked.get(1) else { return out };
    let paired: Vec<(&CaseRow, f64)> =
        cases.iter().filter_map(|case| Some((*case, pct(case, first)? - pct(case, second)?))).collect();
    let (mut a, mut b, mut means) = (first, second, (first_mean, second_mean));
    let diffs: Vec<f64> = paired.iter().map(|(_, d)| *d).collect();
    let Some(mut diff) = mean(&diffs) else {
        return fill_b(out, second, second_mean, &side(second));
    };
    let n = diffs.len();
    let differ: Vec<&CaseRow> = paired.iter().filter(|(_, d)| d.abs() > 1e-9).map(|(case, _)| *case).collect();
    #[allow(clippy::cast_precision_loss, reason = "contagem de casos")]
    let margin = (n >= 2).then(|| {
        let variance = diffs.iter().map(|d| (d - diff).powi(2)).sum::<f64>() / (n - 1) as f64;
        1.96 * variance.sqrt() / (n as f64).sqrt()
    });
    let kind = if differ.is_empty() {
        Kind::Exact
    } else if margin.is_some_and(|margin| diff.abs() > margin) {
        Kind::Win
    } else {
        Kind::Tie
    };
    // A vitória é de quem ganha nos casos comparados, mesmo que a média geral (com casos sem par) diga o contrário.
    if kind == Kind::Win && diff < 0.0 {
        (a, b, means, diff) = (second, first, (second_mean, first_mean), -diff);
    }
    let repeat: f64 = differ
        .iter()
        .flat_map(|case| [a, b].map(|id| case.cells.get(id).and_then(|cell| cell.cost.usd).unwrap_or(0.0)))
        .sum();
    let (side_a, side_b) = (side(a), side(b));
    Verdict {
        kind,
        a: Some(a.to_owned()),
        b: Some(b.to_owned()),
        mean_a: Some(tenth(means.0)),
        mean_b: Some(tenth(means.1)),
        diff: Some(tenth(diff)),
        margin: margin.map(tenth),
        n_paired: n,
        differ: differ.len(),
        graded_a: side_a.graded,
        total_a: side_a.total,
        graded_b: side_b.graded,
        total_b: side_b.total,
        cost_a: side_a.cost,
        cost_b: side_b.cost,
        time_a: side_a.time,
        time_b: side_b.time,
        repeat_cost_usd: cent(2.0 * repeat),
    }
}

/// Dois com nota, mas nenhum caso com nota dos dois: sem comparação.
fn fill_b(mut out: Verdict, id: &str, mean_b: f64, side: &Side) -> Verdict {
    (out.b, out.mean_b) = (Some(id.to_owned()), Some(tenth(mean_b)));
    (out.graded_b, out.total_b, out.cost_b, out.time_b) = (side.graded, side.total, side.cost, side.time);
    out
}

/// A frase curta do aviso de fim, em pt-BR, com os nomes dos competidores.
#[must_use]
/// O placar do aviso do fim, com os nomes; a frase sai no idioma de quem recebe.
#[derive(Debug, Clone, PartialEq)]
pub enum Headline {
    /// `points`: a diferença nos casos comparados, não a das médias gerais, que contam casos sem par.
    Win { winner: String, loser: String, points: f64, cases: usize },
    Exact { a: String, b: String, cases: usize },
    /// Sem `margin`: um caso só não decide.
    Tie { a: String, b: String, points: f64, margin: Option<f64> },
    /// Falta nota de dois competidores no mesmo caso.
    NoComparison,
}

pub(crate) fn headline(verdict: &Verdict, name: impl Fn(&str) -> String) -> Headline {
    let (a, b) = (verdict.a.as_deref().map(&name).unwrap_or_default(), verdict.b.as_deref().map(&name).unwrap_or_default());
    let points = verdict.diff.unwrap_or(0.0);
    match verdict.kind {
        Kind::Win => Headline::Win { winner: a, loser: b, points, cases: verdict.n_paired },
        Kind::Exact => Headline::Exact { a, b, cases: verdict.n_paired },
        Kind::Tie => Headline::Tie { a, b, points: points.abs(), margin: verdict.margin },
        Kind::None => Headline::NoComparison,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::report::{Cell, CompetitorInfo, CompetitorRow, CostSummary, ExecCost, QuotaBoard};

    fn info(id: &str) -> CompetitorInfo {
        CompetitorInfo { id: id.into(), name: id.to_uppercase(), harness: "claude".into(), model: "m".into(), effort: None, engine: None, service_tier: None }
    }

    fn row(id: &str) -> CompetitorRow {
        CompetitorRow {
            info: info(id),
            label: id.into(),
            env: Vec::new(),
            executions: 0,
            graded: 0,
            mean_pct: None,
            regressions: 0,
            mean_agent_s: None,
            cost: CostSummary { total_usd: 0.0, per_case_usd: None, with_cost: 0, estimated: 0, without: Vec::new() },
            tokens_scope: Vec::new(),
            effective_tiers: BTreeMap::new(),
            ungraded: Vec::new(),
            ungraded_by_status: BTreeMap::new(),
            unscanned: Vec::new(),
            unisolated: Vec::new(),
            suspect: Vec::new(),
            dropped: false,
            missing_cases: Vec::new(),
            variation_by_case: BTreeMap::new(),
            variation: None,
            missing_repeats: BTreeMap::new(),
        }
    }

    fn cell(pct: Option<f64>, usd: f64) -> Cell {
        Cell {
            status: if pct.is_some() { "ok".into() } else { "agent_error".into() },
            pct,
            regressions: Some(0),
            cost: ExecCost { usd: Some(usd), source: Some("record"), null_reason: None },
            agent_s: Some(60),
            grade_note: None,
            runs: None,
            repeat: None,
            variation: None,
        }
    }

    /// `cases`: (caso, categoria, nota de a, nota de b), custo 1 por célula.
    fn report(cases: &[(&str, &str, Option<f64>, Option<f64>)]) -> Report {
        Report {
            run_id: "r".into(),
            env: None,
            category: None,
            quota: QuotaBoard::default(),
            competitors: vec![row("a"), row("b")],
            cases: cases
                .iter()
                .map(|(case, category, a, b)| CaseRow {
                    case: (*case).into(),
                    category: Some((*category).into()),
                    cells: BTreeMap::from([("a".to_owned(), cell(*a, 1.0)), ("b".to_owned(), cell(*b, 1.0))]),
                })
                .collect(),
            suspect_tests: Vec::new(),
            leak_suspects: Vec::new(),
            unreadable: Vec::new(),
            dropped_unread: false,
        }
    }

    #[test]
    fn without_knowing_who_was_dropped_there_is_no_verdict() {
        let known = report(&[("1", "back", Some(90.0), Some(40.0)), ("2", "back", Some(80.0), Some(30.0))]);
        assert_eq!(verdict(&known, None).kind, Kind::Win);
        assert_eq!(verdict(&Report { dropped_unread: true, ..known }, None).kind, Kind::None);
    }

    #[test]
    fn a_steady_lead_beyond_the_margin_wins_and_a_scattered_one_ties() {
        let won = verdict(&report(&[("1", "back", Some(90.0), Some(40.0)), ("2", "back", Some(80.0), Some(30.0)), ("3", "back", Some(70.0), Some(25.0))]), None);
        assert_eq!((won.kind, won.a.as_deref(), won.n_paired, won.differ), (Kind::Win, Some("a"), 3, 3));
        assert_eq!((won.diff, won.mean_a, won.mean_b), (Some(48.3), Some(80.0), Some(31.7)));
        assert_eq!(won.margin, Some(3.3), "1,96 desvios-padrão da média das diferenças");
        assert_eq!(won.repeat_cost_usd, 12.0, "2 × (3 casos × 2 competidores × US$ 1)");

        let tied = verdict(&report(&[("1", "back", Some(100.0), Some(0.0)), ("2", "back", Some(0.0), Some(100.0)), ("3", "back", Some(50.0), Some(40.0))]), None);
        assert_eq!(tied.kind, Kind::Tie);
        assert!(tied.margin.unwrap() > tied.diff.unwrap().abs());
    }

    #[test]
    fn equal_scores_are_exact_one_pair_ties_and_unpaired_cases_do_not_count() {
        let exact = verdict(&report(&[("1", "front", Some(50.0), Some(50.0)), ("2", "front", Some(75.0), Some(75.0))]), None);
        assert_eq!((exact.kind, exact.differ, exact.repeat_cost_usd), (Kind::Exact, 0, 0.0));
        let single = verdict(&report(&[("1", "front", Some(90.0), Some(10.0)), ("2", "front", Some(80.0), None)]), None);
        assert_eq!((single.kind, single.n_paired, single.margin), (Kind::Tie, 1, None));
        assert_eq!((single.graded_a, single.graded_b, single.total_b), (2, 1, 2));
        let none = verdict(&report(&[("1", "front", Some(90.0), None), ("2", "front", None, Some(10.0))]), None);
        assert_eq!((none.kind, none.n_paired), (Kind::None, 0));
        let alone = verdict(&report(&[("1", "front", Some(90.0), None)]), None);
        assert_eq!((alone.kind, alone.a.as_deref(), alone.b), (Kind::None, Some("a"), None));
    }

    #[test]
    fn who_left_is_not_in_the_pair_while_two_stayed() {
        let mut board = report(&[("1", "back", Some(80.0), Some(60.0)), ("2", "back", Some(70.0), Some(50.0))]);
        board.competitors.push(CompetitorRow { dropped: true, ..row("c") });
        board.cases[0].cells.insert("c".to_owned(), cell(Some(100.0), 1.0));
        let kept = verdict(&board, None);
        assert_eq!((kept.a.as_deref(), kept.b.as_deref(), kept.n_paired), (Some("a"), Some("b"), 2));
        for case in &mut board.cases {
            case.cells.insert("b".to_owned(), cell(None, 1.0));
        }
        let waiting = verdict(&board, None);
        assert_eq!((waiting.kind, waiting.a.as_deref(), waiting.b), (Kind::None, Some("a"), None), "quem ficou ainda sem nota não traz de volta quem saiu");
        board.competitors.remove(1);
        let left = verdict(&board, None);
        assert_eq!((left.a.as_deref(), left.b.as_deref(), left.total_a), (Some("c"), Some("a"), 1), "sem outro par, quem saiu ainda aparece");
    }

    #[test]
    fn each_category_compares_only_its_cases_and_the_winner_is_who_wins_the_pairs() {
        let board = report(&[
            ("1", "back", Some(100.0), Some(100.0)),
            ("2", "back", Some(75.0), Some(100.0)),
            ("3", "back", Some(50.0), Some(25.0)),
            ("4", "front", Some(100.0), Some(50.0)),
            ("5", "front", Some(75.0), Some(25.0)),
            ("6", "front", Some(100.0), None),
        ]);
        let all = verdicts(&board);
        assert_eq!(all.back.kind, Kind::Tie);
        assert_eq!((all.front.kind, all.front.a.as_deref(), all.front.n_paired), (Kind::Win, Some("a"), 2));
        assert_eq!((all.all.kind, all.all.n_paired), (Kind::Tie, 5));
        // b tem a maior média sem par, mas perde nos casos comparados.
        let flipped = verdict(&report(&[("1", "back", Some(60.0), Some(50.0)), ("2", "back", Some(60.0), Some(50.0)), ("3", "back", Some(61.0), Some(51.0)), ("4", "back", None, Some(100.0))]), None);
        assert_eq!((flipped.kind, flipped.a.as_deref(), flipped.b.as_deref()), (Kind::Win, Some("a"), Some("b")));
        assert!(flipped.diff.unwrap() > 0.0);
        let win = |points: f64, cases: usize| Headline::Win { winner: "A".into(), loser: "B".into(), points, cases };
        assert_eq!(headline(&flipped, str::to_uppercase), win(10.0, 3), "a média geral de B (com o caso sem par) não entra");
        assert_eq!(headline(&all.front, str::to_uppercase), win(50.0, 2));
    }
}
