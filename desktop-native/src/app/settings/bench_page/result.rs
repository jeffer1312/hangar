//! O resultado de uma comparação: a frase do veredito (montada aqui, do `Verdict` do servidor), um cartão por agente e
//! as tarefas em que eles foram diferentes. Também mora aqui o que as outras partes da página dividem: o nome curto dos
//! agentes, os textos de número e a linha de uma tarefa.
use super::*;
use super::super::page_kit::{seg, seg_option};
pub(super) use super::super::page_kit::usd;
use super::agents::HARNESSES;
use super::new_run::{Prefill, effort_label};
use crate::app::create::choices::CLAUDE_EFFORTS;
use crate::api::bench::{CaseInfo, Competitor, Exec, ExecState, Holdout, RunDetail, RunState, RunSummary, Verdict, VerdictKind, Verdicts};

/// Abaixo disto a nota aparece em vermelho.
pub(super) const POOR: f64 = 80.;
/// Entre quanto e quanto do preço do outro ainda se diz "custou metade".
pub(super) const HALF: std::ops::RangeInclusive<f64> = 0.44..=0.56;
pub(super) const AGENT_WIDTH: f32 = 158.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) enum Category { #[default] All, Front, Back }

impl Category {
    pub(super) fn holds(self, category: Option<&str>) -> bool {
        let is = |name: &str| category.is_some_and(|c| c.eq_ignore_ascii_case(name));
        match self { Category::All => true, Category::Front => is("front"), Category::Back => is("back") }
    }

    pub(super) fn verdict(self, verdicts: &Verdicts) -> Option<&Verdict> {
        match self { Category::All => verdicts.all.as_ref(), Category::Front => verdicts.front.as_ref(), Category::Back => verdicts.back.as_ref() }
    }
}

pub(super) fn decimal(value: f64, places: usize) -> String {
    let text = format!("{value:.places$}");
    if crate::i18n::english() { text } else { text.replace('.', ",") }
}

/// "93,8" e "100": uma casa só quando ela existe.
pub(super) fn points(value: f64) -> String {
    if (value * 10.).round() % 10. == 0. { format!("{}", value.round()) } else { decimal(value, 1) }
}

pub(super) fn pct(value: f64) -> String { format!("{}%", points(value)) }
pub(super) fn minutes(seconds: f64) -> String { tr("bench_minutes").replace("{n}", &decimal(seconds / 60., 1)) }
pub(super) fn mtok(tokens: f64) -> String { tr("bench_mtok").replace("{n}", &decimal(tokens / 1e6, 1)) }

/// "1 tarefa" ou "12 tarefas".
pub(super) fn tasks(n: u32) -> String {
    if n == 1 { tr("bench_tasks_one") } else { tr("bench_tasks_many").replace("{n}", &n.to_string()) }
}

/// Hoje, só a hora; noutro dia, dia, mês e hora.
pub(super) fn when_at(ts: f64) -> String {
    let Some(at) = chrono::DateTime::from_timestamp(ts as i64, 0).filter(|_| ts > 0.).map(|at| at.with_timezone(&chrono::Local)) else { return String::new() };
    let hour = at.format("%H:%M").to_string();
    if at.date_naive() == chrono::Local::now().date_naive() { return tr("bench_today_at").replace("{hora}", &hour); }
    fill("bench_day_at", &[("dia", &at.format("%d/%m").to_string()), ("hora", &hour)])
}

/// "tela" ou "servidor".
pub(super) fn kind_label(category: Option<&str>) -> Option<String> {
    category.filter(|c| !c.is_empty()).map(|c| match c.to_lowercase().as_str() { "front" => tr("bench_kind_front"), "back" => tr("bench_kind_back"), _ => c.to_owned() })
}

/// O título sem o código da frente, que já aparece embaixo; tarefa sem título fica com o código.
pub(super) fn task_title(title: &str, code: &str) -> String {
    let title = title.trim();
    let rest = title.strip_prefix(code).map_or(title, |rest| rest.trim_start_matches([' ', ':', '-', '–', '—', '·']));
    if rest.is_empty() { code.to_owned() } else { rest.to_owned() }
}

/// Uma tarefa numa linha: o título e, embaixo, o código e se é de tela ou de servidor.
pub(super) fn task_cell(title: &str, code: &str, category: Option<&str>) -> Div {
    let title = task_title(title, code);
    let sub = [Some(code.to_owned()).filter(|code| *code != title), kind_label(category)].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    div().flex_1().min_w(px(200.)).flex().flex_col().items_start().gap(px(3.))
        .child(div().w_full().text_size(px(14.)).text_color(theme::text()).whitespace_normal().child(title))
        .when(!sub.is_empty(), |el| el.child(div().text_size(px(12.)).text_color(theme::faint()).child(sub)))
}

pub(super) fn fill(key: &str, pairs: &[(&str, &str)]) -> String {
    pairs.iter().fold(tr(key), |text, (name, value)| text.replace(&format!("{{{name}}}"), value))
}

/// Um gasto; com parte sem preço conhecido, o que se sabe é um mínimo.
pub(super) fn cost_text(value: f64, partial: bool) -> String {
    if partial { fill("bench_cost_at_least", &[("valor", &usd(value))]) } else { usd(value) }
}

/// "Opus 5.5 (alto)" e "Opus 5.5 (high, casa)" → "Opus 5.5": o esforço e a conta têm a linha deles no cartão.
pub(super) fn strip_effort(name: &str) -> String {
    let Some((base, tail)) = name.trim().strip_suffix(')').and_then(|name| name.rsplit_once(" (")) else { return name.trim().to_owned() };
    let level = tail.split(", ").next().unwrap_or(tail);
    if CLAUDE_EFFORTS.iter().any(|known| level.eq_ignore_ascii_case(known) || level.eq_ignore_ascii_case(&effort_label(known))) { base.to_owned() } else { name.trim().to_owned() }
}

/// Um agente da comparação, com o nome curto que a página usa em todo lugar.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Agent { pub id: String, pub name: String, pub harness: String, pub effort: Option<String> }

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Agents(pub Vec<Agent>);

impl Agents {
    /// Os agentes na ordem da comparação. O mesmo modelo duas vezes ganha o que os separa: o esforço ou o nome inteiro.
    pub(super) fn of(run: &RunSummary, detail: Option<&RunDetail>) -> Self {
        let ids = detail.map_or_else(|| run.competitors.iter().map(|c| c.id.clone()).collect(), |detail| competitor_ids(detail, run));
        let known: Vec<Competitor> = ids.into_iter().map(|id| run.competitors.iter().chain(detail.into_iter().flat_map(|d| &d.summary.competitors)).find(|c| c.id == id)
            .cloned().unwrap_or_else(|| Competitor { id, ..Default::default() })).collect();
        let short: Vec<String> = known.iter().map(|c| if c.name.trim().is_empty() { c.id.clone() } else { strip_effort(&short_name(c.name.trim())) }).collect();
        Self(known.iter().enumerate().map(|(ix, c)| {
            let twins: Vec<usize> = (0..short.len()).filter(|other| short[*other] == short[ix]).collect();
            let split = twins.iter().all(|other| *other == ix || known[*other].effort != c.effort);
            let name = match (&c.effort, twins.len()) {
                (_, 1) => short[ix].clone(),
                (Some(effort), _) if split => format!("{} {}", short[ix], effort_label(effort)),
                _ if split => short[ix].clone(),
                _ => c.name.clone(),
            };
            Agent { id: c.id.clone(), name, harness: c.harness.clone(), effort: c.effort.clone() }
        }).collect())
    }

    pub(super) fn name(&self, id: &str) -> String { self.0.iter().find(|a| a.id == id).map_or_else(|| id.to_owned(), |a| a.name.clone()) }

    pub(super) fn ids(&self) -> Vec<String> { self.0.iter().map(|a| a.id.clone()).collect() }
}

/// Quem custou menos por tarefa: se foi o `a`, e quanto o preço dele é do outro (0,5 = metade).
pub(super) fn cheaper(v: &Verdict) -> Option<(bool, f64)> {
    // O servidor manda o custo somado; a frase compara por tarefa.
    let per_task = |cost: Option<f64>, total: u32| cost.filter(|c| *c > 0.).map(|c| if total > 0 { c / f64::from(total) } else { c });
    let (a, b) = (per_task(v.cost_a, v.total_a)?, per_task(v.cost_b, v.total_b)?);
    (a != b).then(|| (a < b, a.min(b) / a.max(b)))
}

/// Quem terminou antes, quando a diferença de tempo se nota.
fn sooner(v: &Verdict) -> Option<bool> {
    let (a, b) = (v.time_a.filter(|t| *t > 0.)?, v.time_b.filter(|t| *t > 0.)?);
    ((a - b).abs() / a.max(b) >= 0.1).then_some(a < b)
}

#[derive(Debug, Default, PartialEq)]
pub(super) struct VerdictText {
    pub win: bool,
    pub head: String,
    pub body: String,
    /// O convite de repetir só as tarefas que deram diferença, com o custo; só no empate.
    pub repeat: Option<String>,
}

/// "O GPT 6.2 Sol custou metade; o Opus 5.5 terminou antes."
fn cost_and_time(v: &Verdict, a: &str, b: &str) -> Option<String> {
    let who = |first: bool| if first { a } else { b };
    let cost = cheaper(v).map(|(first, ratio)| (first, ratio, ((1. - ratio) * 100.).round())).filter(|(_, _, less)| *less >= 1.);
    let mut text = match cost {
        Some((first, ratio, _)) if HALF.contains(&ratio) => fill("bench_head_half", &[("nome", who(first))]),
        Some((first, _, less)) => fill("bench_head_less", &[("nome", who(first)), ("n", &less.to_string())]),
        None => return sooner(v).map(|first| format!("{}.", fill("bench_head_sooner", &[("nome", who(first))]))),
    };
    match (cost, sooner(v)) {
        (Some((cheap, ..)), Some(fast)) if cheap == fast => text.push_str(&tr("bench_head_and_sooner")),
        (_, Some(fast)) => text.push_str(&fill("bench_head_other_sooner", &[("nome", who(fast))])),
        _ => {}
    }
    text.push('.');
    Some(text)
}

/// A frase do veredito. Vitória só quando o servidor diz `win`; empate diz que a diferença pode ser sorte.
pub(super) fn verdict_text(v: &Verdict, name: &dyn Fn(&str) -> String) -> VerdictText {
    let (a, b) = (name(&v.a), name(&v.b));
    let paired = tasks(v.n_paired);
    if v.kind == VerdictKind::None { return VerdictText { head: tr("bench_verdict_none"), body: tr("bench_why_none"), ..Default::default() }; }
    // O servidor decide a vitória antes de arredondar a diferença e põe o vencedor em `a`: `diff` 0 ainda é vitória.
    let win = v.kind == VerdictKind::Win;
    let quality = if win { fill("bench_verdict_win", &[("nome", if v.diff < 0. { &b } else { &a })]) } else { tr("bench_verdict_tie") };
    let head = [Some(quality), cost_and_time(v, &a, &b)].into_iter().flatten().collect::<Vec<_>>().join(" ");
    // O número escrito decide o plural: "0 pontos", "1 ponto", "2,5 pontos".
    let d = points(v.diff.abs());
    let gap = if d == "1" { tr("bench_points_one") } else { tr("bench_points_many").replace("{n}", &d) };
    let why = match v.kind {
        VerdictKind::Exact => fill("bench_why_exact", &[("tasks", &paired)]),
        _ if win => fill("bench_why_win", &[("points", &gap), ("tasks", &paired)]),
        // Com menos de duas tarefas comparadas o servidor não calcula margem.
        _ if v.n_paired < 2 => fill("bench_why_few", &[("tasks", &paired)]),
        _ => fill("bench_why_tie", &[("points", &gap), ("tasks", &paired)]),
    };
    let out = [(&a, v.graded_a, v.total_a), (&b, v.graded_b, v.total_b)].into_iter().filter_map(|(who, graded, total)| match total.saturating_sub(graded) {
        0 => None,
        1 => Some(fill("bench_why_out_one", &[("nome", who)])),
        n => Some(fill("bench_why_out_many", &[("nome", who), ("n", &n.to_string())])),
    });
    let body = std::iter::once(why).chain(out).collect::<Vec<_>>().join(" ");
    let tie = v.kind == VerdictKind::Tie;
    let repeat = v.repeat_cost_usd.filter(|cost| tie && v.differ > 0 && *cost > 0.).map(|cost| {
        if v.differ == 1 { fill("bench_repeat_one", &[("custo", &usd(cost))]) }
        else { fill("bench_repeat_many", &[("n", &v.differ.to_string()), ("custo", &usd(cost))]) }
    });
    VerdictText { win, head, body, repeat }
}

/// Os competidores da rodada na ordem dela; sem a lista, na ordem em que aparecem nas execuções.
pub(super) fn competitor_ids(detail: &RunDetail, run: &RunSummary) -> Vec<String> {
    let listed = if detail.summary.competitors.is_empty() { &run.competitors } else { &detail.summary.competitors };
    let mut ids: Vec<String> = listed.iter().map(|c| c.id.clone()).collect();
    for exec in &detail.execs {
        if !ids.contains(&exec.competitor) { ids.push(exec.competitor.clone()); }
    }
    ids
}

fn mean(values: impl Iterator<Item = f64>) -> Option<f64> {
    let (sum, n) = values.fold((0., 0u32), |(s, n), v| (s + v, n + 1));
    (n > 0).then(|| sum / n as f64)
}

/// A nota das repetições como o servidor: somada em décimos inteiros e arredondada a uma casa, para o caso que ele
/// dá por igual não aparecer como diferente.
fn mean_tenths(values: impl Iterator<Item = f64>) -> Option<f64> {
    mean(values.map(|v| (v * 10.).round())).map(|tenths| tenths.round() / 10.)
}

#[derive(Debug, PartialEq)]
pub(super) struct BoardRow {
    pub id: String,
    pub execs: u32,
    pub graded: u32,
    pub mean: Option<f64>,
    pub regressions: u32,
    pub time: Option<f64>,
    pub cost: Option<f64>,
}

/// As repetições de um competidor num caso numa célula só, como o relatório do servidor: a nota é a média das que têm
/// nota, as regressões a maior, o custo e os tokens a soma e o tempo a média. Uma execução só fica como veio.
pub(super) fn merged(detail: &RunDetail, case: &str, competitor: &str) -> Option<Exec> {
    let runs: Vec<&Exec> = detail.execs.iter().filter(|e| e.case == case && e.competitor == competitor).collect();
    let (&first, more) = runs.split_first()?;
    if more.is_empty() { return Some(first.clone()); }
    let graded: Vec<&Exec> = runs.iter().copied().filter(|e| e.graded().is_some()).collect();
    let sum = |values: Vec<f64>| (!values.is_empty()).then(|| values.iter().sum::<f64>());
    Some(Exec {
        pct: mean_tenths(graded.iter().filter_map(|e| e.graded())),
        ok: None,
        total: None,
        regressions: graded.iter().map(|e| e.regressions).max().unwrap_or(0),
        cost_usd: sum(runs.iter().filter_map(|e| e.cost_usd).collect()),
        agent_s: mean(graded.iter().filter_map(|e| e.agent_s)),
        tokens: sum(runs.iter().filter_map(|e| e.tokens).collect()),
        leak: runs.iter().any(|e| e.leak),
        ..graded.first().copied().unwrap_or(first).clone()
    })
}

/// Os números de cada agente: médias por tarefa, com as repetições juntas.
pub(super) fn board(detail: &RunDetail, ids: &[String]) -> Vec<BoardRow> {
    let mut cases: Vec<&str> = Vec::new();
    for exec in &detail.execs {
        if !cases.contains(&exec.case.as_str()) { cases.push(&exec.case); }
    }
    ids.iter().map(|id| {
        let mine: Vec<Exec> = cases.iter().filter_map(|case| merged(detail, case, id)).collect();
        let graded: Vec<&Exec> = mine.iter().filter(|e| e.graded().is_some()).collect();
        BoardRow {
            id: id.clone(),
            execs: mine.len() as u32,
            graded: graded.len() as u32,
            mean: mean(graded.iter().filter_map(|e| e.graded())),
            regressions: graded.iter().map(|e| e.regressions).sum(),
            time: mean(graded.iter().filter_map(|e| e.agent_s)),
            cost: mean(mine.iter().filter_map(|e| e.cost_usd)),
        }
    }).collect()
}

/// Como os agentes foram numa tarefa: alguém terminou sem nota, notas diferentes, todos iguais, ou menos de dois a
/// terminaram e não há o que comparar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Gap { Ungraded, Differ, Equal, Alone }

#[derive(Debug, PartialEq)]
pub(super) struct CaseRow {
    pub info: CaseInfo,
    pub cells: Vec<Option<Exec>>,
    pub gap: Gap,
    /// Todos os que tiveram nota erraram os mesmos testes: pode ser o teste, não o agente.
    pub suspect: bool,
}

/// As tarefas da comparação, com as que só aparecem nas execuções.
pub(super) fn all_cases(detail: &RunDetail) -> Vec<CaseInfo> {
    let mut cases = detail.cases.clone();
    for exec in &detail.execs {
        if !cases.iter().any(|c| c.case == exec.case) { cases.push(CaseInfo { case: exec.case.clone(), ..Default::default() }); }
    }
    cases
}

/// As tarefas do recorte: primeiro as que ficaram sem nota de alguém, depois as com nota diferente, as iguais e por
/// fim as que só um agente terminou.
pub(super) fn case_rows(detail: &RunDetail, ids: &[String], category: Category) -> Vec<CaseRow> {
    let mut rows: Vec<CaseRow> = all_cases(detail).into_iter().filter(|c| category.holds(c.category.as_deref())).map(|info| {
        let cells: Vec<Option<Exec>> = ids.iter().map(|id| merged(detail, &info.case, id)).collect();
        // Quem saiu ou ainda não chegou à tarefa não conta como sem nota.
        let grades: Vec<Option<f64>> = cells.iter().flatten().filter(|e| !matches!(e.state, ExecState::Queue | ExecState::Running)).map(Exec::graded).collect();
        let gap = if grades.len() < 2 { Gap::Alone } else if grades.iter().any(Option::is_none) { Gap::Ungraded } else if grades.windows(2).any(|pair| pair[0] != pair[1]) { Gap::Differ } else { Gap::Equal };
        let suspect = detail.report.suspect_tests.iter().any(|s| s.case == info.case && !s.tests.is_empty());
        CaseRow { info, cells, gap, suspect }
    }).collect();
    rows.sort_by(|a, b| (a.gap as u8).cmp(&(b.gap as u8)).then_with(|| a.info.case.cmp(&b.info.case)));
    rows
}

/// "Repetir só as que deram diferença": as tarefas com nota diferente entre os dois do veredito no recorte (`pair`, as duas
/// maiores médias), com esses dois, no mesmo ambiente. Nenhuma diferente, nada a repetir.
pub(super) fn differing(run: &RunSummary, rows: &[CaseRow], ids: &[String], pair: (&str, &str)) -> Option<Prefill> {
    let (ia, ib) = (ids.iter().position(|id| id == pair.0)?, ids.iter().position(|id| id == pair.1)?);
    let grade = |row: &CaseRow, ix: usize| row.cells.get(ix).cloned().flatten().and_then(|e| e.graded());
    let cases: Vec<String> = rows.iter().filter(|row| matches!((grade(row, ia), grade(row, ib)), (Some(x), Some(y)) if x != y))
        .map(|row| row.info.case.clone()).collect();
    (!cases.is_empty() && ia != ib).then(|| Prefill { suite: run.suite_path.clone(), cases, competitors: Some(vec![ids[ia].clone(), ids[ib].clone()]), env: Some(run.env.clone()) })
}

/// Casos por recorte, para os rótulos do filtro.
pub(super) fn category_counts(detail: &RunDetail) -> [usize; 3] {
    let count = |c: Category| detail.cases.iter().filter(|i| c.holds(i.category.as_deref())).count();
    [count(Category::All), count(Category::Front), count(Category::Back)]
}

pub(super) fn bench_card() -> Div {
    div().w_full().flex().flex_col().rounded(px(16.)).border_1().border_color(theme::settings_card_border()).bg(theme::settings_card()).shadow(theme::card_shadow())
}

pub(super) fn card_head(title: String, sub: Option<String>) -> Div {
    div().flex().flex_wrap().items_baseline().gap(px(10.)).px(px(20.)).pt(px(16.)).pb(px(10.))
        .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(title))
        .children(sub.map(|s| div().text_size(px(12.5)).text_color(theme::muted()).child(s)))
}

pub(super) fn chip(text: String, icon: IconName, warn: bool) -> Div {
    let color = if warn { theme::warning_text() } else { theme::muted() };
    div().flex().items_center().gap(px(6.)).px(px(10.)).py(px(5.)).rounded_full().border_1()
        .border_color(if warn { theme::warning().opacity(0.45) } else { theme::border() })
        .bg(if warn { theme::warning().opacity(0.08) } else { theme::hover() })
        .text_size(px(12.)).text_color(color).whitespace_normal()
        .child(chrome::small_icon(icon, 13., color)).child(text)
}

/// O cabeçalho de uma tabela de tarefas: uma coluna por agente.
pub(super) fn task_head(agents: &Agents, tail: f32) -> Div {
    div().flex().items_center().gap(px(8.)).px(px(16.)).py(px(9.)).text_size(px(12.5)).text_color(theme::muted())
        .child(div().flex_1().min_w(px(200.)).child(tr("bench_task")))
        .children(agents.0.iter().map(|agent| div().w(px(AGENT_WIDTH)).flex_shrink_0().flex().items_center().gap(px(7.))
            .child(chrome::provider_glyph(&agent.harness, 21.)).child(div().min_w_0().truncate().child(agent.name.clone()))))
        .when(tail > 0., |el| el.child(div().w(px(tail)).flex_shrink_0()))
}

/// A largura a partir da qual a tabela rola de lado em vez de espremer.
pub(super) fn table_width(agents: &Agents) -> Pixels { px(280. + (AGENT_WIDTH + 8.) * agents.0.len() as f32) }

impl Hangar {
    pub(super) fn ensure_bench_run(&mut self, run_id: &str, cx: &mut Context<Self>) {
        if self.settings_ui.bench.run_for.as_deref() != Some(run_id) { self.load_bench_run(run_id.to_owned(), cx); }
    }

    /// O detalhe da rodada só quando a resposta é dela: trocar de rodada não mostra a anterior no lugar.
    pub(super) fn bench_detail_for(&self, run_id: &str) -> Option<&RunDetail> {
        let page = &self.settings_ui.bench;
        page.run.ok().filter(|d| d.summary.run_id == run_id || (d.summary.run_id.is_empty() && page.run_for.as_deref() == Some(run_id)))
    }

}

/// A prova final escondida: só a nota total de cada competidor, sem caso a caso.
fn holdout_card(holdout: &Holdout, name: &dyn Fn(&str) -> String) -> Div {
    let rows = holdout.competitors.iter().map(|row| div().flex().items_center().gap(px(12.)).px(px(20.)).py(px(9.)).border_t_1().border_color(theme::border())
        .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).text_color(theme::text()).child(name(&row.id)))
        .child(div().flex_shrink_0().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text())
            .child(row.mean_pct.map_or_else(|| tr("bench_cell_no_grade"), pct)))
        .child(div().w(px(160.)).flex_shrink_0().flex().justify_end().text_size(px(11.5)).text_color(theme::faint())
            .child(tr("bench_holdout_graded").replace("{n}", &row.graded.to_string()).replace("{total}", &row.executions.to_string()))));
    bench_card()
        .child(div().flex().items_center().gap(px(8.)).px(px(20.)).pt(px(16.)).pb(px(4.))
            .child(chrome::small_icon(IconName::Lock, 15., theme::muted()))
            .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr("bench_holdout_title").replace("{n}", &holdout.cases.to_string()))))
        .child(div().px(px(20.)).pb(px(10.)).text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(tr("bench_holdout_sub")))
        .children(rows)
        .child(div().pb(px(6.)))
}

fn score_cell(exec: Option<&Exec>) -> Div {
    let cell = div().w(px(AGENT_WIDTH)).flex_shrink_0().flex().flex_col().items_start().gap(px(2.)).text_size(px(14.));
    // Na comparação parada, a tarefa que o agente não chegou a fazer não é falha.
    let Some(exec) = exec.filter(|exec| exec.state != ExecState::Queue) else { return cell.text_color(theme::faint()).child("—") };
    let Some(grade) = exec.graded() else { return cell.text_color(theme::warning_text()).child(tr("bench_cell_ungraded")) };
    let color = if grade >= 100. { theme::success_text() } else if grade < POOR { theme::danger_text() } else { theme::text() };
    cell.child(div().text_color(color).child(pct(grade)))
        .when(exec.regressions > 0, |el| el.child(div().text_size(px(11.5)).text_color(theme::faint())
            .child(tr(if exec.regressions == 1 { "bench_broken_one" } else { "bench_broken_many" }).replace("{n}", &exec.regressions.to_string()))))
}

/// A frase grande do resultado e o porquê, embaixo.
fn verdict_view(v: VerdictText) -> Div {
    div().max_w(px(820.)).flex().flex_col().gap(px(8.))
        .child(div().text_size(px(21.)).font_weight(FontWeight::BOLD).text_color(theme::text()).whitespace_normal().child(v.head))
        .child(div().text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(v.body))
}

/// O veredito num cartão: o que a animação da novidade mostra.
pub(crate) fn verdict_card_view(v: &Verdict, name: &dyn Fn(&str) -> String) -> Div {
    bench_card().p(px(20.)).child(verdict_view(verdict_text(v, name)))
}

/// Um agente no resultado: a nota, a barra e quanto custou e demorou cada tarefa.
fn agent_card(agent: &Agent, row: &BoardRow, dropped: bool) -> Div {
    let line = |label: String, value: Option<String>, color: Hsla| value.map(|value| div().flex().items_center().text_size(px(13.))
        .child(div().flex_1().text_color(theme::muted()).child(label)).child(div().font_weight(FontWeight::SEMIBOLD).text_color(color).child(value)));
    let sub = if dropped { Some(tr("bench_agent_out")) } else { agent.effort.as_deref().map(|e| tr("bench_agent_effort_line").replace("{nivel}", &effort_label(e))) };
    div().flex_1().min_w(px(250.)).max_w(px(340.)).flex().flex_col().gap(px(10.)).p(px(16.)).rounded(px(14.)).border_1().border_color(theme::settings_card_border()).bg(theme::settings_card())
        .child(div().flex().items_center().gap(px(10.)).child(chrome::provider_glyph(&agent.harness, 30.))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().truncate().text_size(px(14.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(agent.name.clone()))
                .children(sub.map(|sub| div().text_size(px(12.)).text_color(theme::muted()).child(sub)))))
        .child(div().text_size(px(31.)).line_height(px(38.)).font_weight(FontWeight::BOLD).text_color(theme::text()).child(row.mean.map_or_else(|| tr("bench_cell_no_grade"), pct)))
        .child(div().text_size(px(13.)).text_color(theme::muted()).child(if row.graded == 0 { tr("bench_passed_none") } else { tr("bench_passed_in").replace("{tasks}", &tasks(row.graded)) }))
        .child(thin_bar(row.mean.unwrap_or(0.), None, theme::success_text()))
        .child(div().mt(px(2.)).flex().flex_col().gap(px(8.))
            .children(line(tr("bench_cost_per_task"), row.cost.map(usd), theme::text()))
            .children(line(tr("bench_time_per_task"), row.time.map(minutes), theme::text()))
            .children(line(tr("bench_broken_tests"), Some(row.regressions).filter(|n| *n > 0).map(|n| n.to_string()), theme::danger_text())))
}

impl Hangar {
    pub(super) fn render_bench_done(&mut self, run: &RunSummary, detail: &RunDetail, agents: &Agents, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let ids = agents.ids();
        let name = |id: &str| agents.name(id);
        let alone = agents.0.len() == 1;
        let meta = [run.suite_name.clone(), tasks(run.cases), when_at(run.created_ts)].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ");
        let verdict = detail.verdict.all.as_ref().or(run.verdict.as_ref());
        let mut text = match verdict {
            _ if alone => VerdictText { head: tr("bench_verdict_alone").replace("{nome}", &agents.0[0].name), body: tr("bench_why_alone"), ..Default::default() },
            Some(v) => verdict_text(v, &name),
            None => verdict_text(&Verdict::default(), &name),
        };
        if let Some(v) = verdict.filter(|v| agents.0.len() > 2 && v.kind != VerdictKind::None) {
            text.body = format!("{} {}", fill("bench_why_pair", &[("a", &name(&v.a)), ("b", &name(&v.b))]), text.body);
        }
        for id in &run.dropped { text.body = format!("{} {}", text.body, tr("bench_why_dropped").replace("{nome}", &name(id))); }
        let repeat = text.repeat.take().zip(verdict).and_then(|(label, v)| Some((label, differing(run, &case_rows(detail, &ids, Category::All), &ids, (&v.a, &v.b))?))).map(|(label, fill)|
            Button::new("bench-repeat").outline().icon(IconName::RotateCcw).label(label).on_click(cx.listener(move |this, _, _, cx| this.bench_prefill(fill.clone(), cx))));
        let stopped = (run.state == RunState::Stopped).then(|| {
            let action = &self.settings_ui.bench.action;
            let failed = action.value.as_ref().and_then(|v| v.as_ref().err()).filter(|_| !action.loading).cloned();
            let (id, kind) = (run.run_id.clone(), Kind::of(run));
            div().flex().flex_col().gap(px(10.))
                .child(div().flex().flex_wrap().items_center().gap(px(12.))
                    .child(settings_alert_banner(theme::Alert::Warning, tr("bench_stopped_note").replace("{prontas}", &super::runs::ready(run.done, run.total))).flex_1().min_w(px(240.)))
                    .child(Button::new("bench-continue-stopped").outline().icon(IconName::Play).label(tr("bench_continue")).disabled(action.loading)
                        .on_click(cx.listener(move |this, _, window, cx| this.ask_bench_continue(id.clone(), kind, None, window, cx)))))
                .children(failed.map(|e| settings_alert_banner(theme::Alert::Danger, e)))
        });
        let board = board(detail, &ids);
        let cards = agents.0.iter().zip(&board).map(|(agent, row)| agent_card(agent, row, run.dropped.contains(&agent.id))).collect::<Vec<_>>();
        let table = self.bench_tasks_section(detail, agents, window, cx);
        let holdout = detail.holdout.as_ref().filter(|h| h.cases > 0).map(|h| holdout_card(h, &name));
        div().flex().flex_col().gap(px(24.))
            .child(div().flex().flex_col().gap(px(8.)).child(div().text_size(px(13.)).text_color(theme::muted()).child(meta)).child(verdict_view(text))
                .children(repeat.map(|button| div().flex().mt(px(4.)).child(button))))
            .children(stopped)
            .child(div().flex().flex_wrap().gap(px(14.)).children(cards))
            .children(holdout)
            .child(table).into_any_element()
    }

    /// "Onde eles foram diferentes": as iguais ficam recolhidas no fim.
    fn bench_tasks_section(&self, detail: &RunDetail, agents: &Agents, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let page = &self.settings_ui.bench;
        let alone = agents.0.len() == 1;
        let [all, front, back] = category_counts(detail);
        let both = front > 0 && back > 0;
        let category = if both { page.category } else { Category::All };
        let (apart, rows): (Vec<CaseRow>, Vec<CaseRow>) = case_rows(detail, &agents.ids(), category).into_iter().partition(|row| row.gap == Gap::Alone && !alone);
        let (equal, differ): (Vec<CaseRow>, Vec<CaseRow>) = rows.into_iter().partition(|row| row.gap == Gap::Equal && !alone);
        // No recorte, a frase de quem foi melhor é a dele.
        let slice = category.verdict(&detail.verdict).filter(|_| category != Category::All && !alone).map(|v| verdict_text(v, &|id| agents.name(id)).head);
        let filter = both.then(|| seg([(Category::All, "bench-cat-all", tr("bench_cat_all"), all), (Category::Front, "bench-cat-front", tr("bench_cat_front"), front),
            (Category::Back, "bench-cat-back", tr("bench_cat_back"), back)].into_iter().map(|(option, id, text, n)| {
            seg_option(SharedString::from(id), format!("{text} ({n})"), category == option, false, window, cx)
                .on_click(cx.listener(move |this, _, _, cx| { this.settings_ui.bench.category = option; cx.notify(); }))
                .into_any_element()
        }).collect()));
        let title = if alone { tr("bench_tab_cases") } else { tr("bench_differ_title") };
        let empty = differ.is_empty();
        let (open, alone_open) = (page.same_open, page.alone_open);
        let same = (!equal.is_empty()).then(|| {
            let key = if agents.0.len() == 2 { "bench_same_two" } else { "bench_same_all" };
            let fold = fold_row("bench-same", tr(key).replace("{tasks}", &tasks(equal.len() as u32)), None, open).px(px(16.)).border_t_1().border_color(theme::border()).bg(theme::hover().opacity(0.4))
                .on_click(cx.listener(|this, _, _, cx| { this.settings_ui.bench.same_open = !this.settings_ui.bench.same_open; cx.notify(); }));
            let rows = if open { self.bench_task_rows(equal, agents, "same", cx) } else { Vec::new() };
            div().flex().flex_col().child(fold).children(rows)
        });
        let apart = (!apart.is_empty()).then(|| {
            let fold = fold_row("bench-alone", tr("bench_no_compare").replace("{tasks}", &tasks(apart.len() as u32)), None, alone_open).px(px(16.)).border_t_1().border_color(theme::border()).bg(theme::hover().opacity(0.4))
                .on_click(cx.listener(|this, _, _, cx| { this.settings_ui.bench.alone_open = !this.settings_ui.bench.alone_open; cx.notify(); }));
            let rows = if alone_open { self.bench_task_rows(apart, agents, "alone", cx) } else { Vec::new() };
            div().flex().flex_col().child(fold).children(rows)
        });
        let rows = self.bench_task_rows(differ, agents, "differ", cx);
        div().flex().flex_col().gap(px(12.))
            .child(div().flex().flex_wrap().items_end().gap(px(12.))
                .child(section(title, Some(slice.unwrap_or_else(|| tr("bench_differ_sub")))).flex_1().min_w(px(260.))).children(filter))
            .child(bench_card().overflow_hidden().child(div().id("bench-tasks").overflow_x_scroll().child(div().min_w(table_width(agents)).flex().flex_col()
                .child(task_head(agents, 16.))
                .when(empty, |el| el.child(div().px(px(16.)).py(px(14.)).border_t_1().border_color(theme::border()).text_size(px(13.)).text_color(theme::muted()).child(tr("bench_differ_none"))))
                .children(rows).children(same).children(apart))))
    }

    fn bench_task_rows(&self, rows: Vec<CaseRow>, agents: &Agents, group: &'static str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let open = self.settings_ui.bench.open_case.as_deref();
        let ids = agents.ids();
        rows.into_iter().enumerate().map(|(ix, row)| {
            let selected = open == Some(row.info.case.as_str());
            let (case, ids) = (row.info.case.clone(), ids.clone());
            Press::new(SharedString::from(format!("bench-task-{group}-{ix}"))).selected(selected).accessibility_label(task_title(&row.info.title, &row.info.case))
                .w_full().flex().items_center().gap(px(8.)).px(px(16.)).py(px(12.)).border_t_1().border_color(theme::border()).cursor_pointer()
                .when(selected, |el| el.bg(theme::selected_row())).hover(|s| s.bg(theme::hover())).focus_visible(|s| s.bg(theme::hover()))
                .child(task_cell(&row.info.title, &row.info.case, row.info.category.as_deref())
                    .when(row.suspect, |el| el.child(div().flex().items_center().gap(px(5.)).text_size(px(12.)).text_color(theme::warning_text())
                        .child(chrome::small_icon(IconName::Flag, 12., theme::warning_text())).child(tr("bench_suspect_case")))))
                .children(row.cells.iter().map(|exec| score_cell(exec.as_ref())))
                .child(div().w(px(16.)).flex_shrink_0().child(chrome::small_icon(IconName::ChevronRight, 14., theme::faint())))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let page = &mut this.settings_ui.bench;
                    page.open_case = Some(case.clone());
                    if page.open_competitor.as_ref().is_none_or(|c| !ids.contains(c)) { page.open_competitor = ids.first().cloned(); }
                    cx.notify();
                })).into_any_element()
        }).collect()
    }
}

/// "Claude Code · Opus 5.5" → "Opus 5.5": o que distingue o agente; o programa aparece no selo dele.
pub(super) fn short_name(full: &str) -> String {
    let parts: Vec<&str> = full.split(" · ").collect();
    let harness = HARNESSES.iter().any(|(_, label)| parts[0].eq_ignore_ascii_case(label));
    parts.get(1).filter(|_| harness).or(parts.last()).map_or_else(|| full.to_owned(), |part| (*part).to_owned())
}

#[cfg(test)]
mod tests {
    use super::{Agents, Category, Gap, board, case_rows, cheaper, differing, strip_effort, task_title, verdict_text};
    use crate::api::bench::{CaseInfo, Competitor, Exec, ExecState, Report, RunDetail, RunSummary, SuspectCase, Verdict, VerdictKind};

    fn name(id: &str) -> String { if id == "a" { "Alfa".into() } else { "Beta".into() } }

    fn verdict(kind: VerdictKind, diff: f64) -> Verdict {
        Verdict { kind, a: "a".into(), b: "b".into(), mean_a: 80., mean_b: 80. - diff, diff, margin: 9., n_paired: 11, differ: 2, graded_a: 11, total_a: 12,
            graded_b: 12, total_b: 12, cost_a: Some(2.), cost_b: Some(1.), time_a: Some(300.), time_b: Some(600.), repeat_cost_usd: Some(9.), ..Default::default() }
    }

    #[test]
    fn a_tie_says_it_may_be_luck_and_names_no_winner() {
        crate::i18n::english_in_this_thread(false);
        let text = verdict_text(&verdict(VerdictKind::Tie, 2.5), &name);
        assert_eq!(text.head, "Empate na qualidade. O Beta custou metade; o Alfa terminou antes.");
        assert_eq!(text.body, "A diferença de 2,5 pontos é pequena demais para 11 tarefas: pode ser sorte. Uma tarefa ficou fora da conta porque a sessão do Alfa caiu.");
        assert!(!text.win && text.repeat.is_some_and(|r| r.contains("2 tarefas")));
        assert!(!verdict_text(&verdict(VerdictKind::Tie, -30.), &name).win, "diferença grande sem o `win` do servidor continua empate");
    }

    #[test]
    fn who_was_cheaper_and_faster_is_said_once() {
        crate::i18n::english_in_this_thread(false);
        let same = verdict_text(&Verdict { time_a: Some(900.), ..verdict(VerdictKind::Tie, 4.) }, &name);
        assert_eq!(same.head, "Empate na qualidade. O Beta custou metade e terminou antes.");
        let close = verdict_text(&Verdict { cost_b: Some(2.), total_a: 12, time_a: Some(18.), time_b: Some(19.), ..verdict(VerdictKind::Tie, 4.) }, &name);
        assert_eq!(close.head, "Empate na qualidade.", "custo igual e tempos quase iguais não viram frase");
        assert_eq!(cheaper(&verdict(VerdictKind::Tie, 0.)), Some((false, 0.5)));
        let tenth = verdict_text(&Verdict { cost_b: Some(0.2), time_b: None, ..verdict(VerdictKind::Tie, 4.) }, &name);
        assert_eq!(tenth.head, "Empate na qualidade. O Beta custou 90% menos.", "um décimo do preço não é metade");
    }

    #[test]
    fn the_gap_agrees_in_number() {
        crate::i18n::english_in_this_thread(false);
        let body = |diff: f64| verdict_text(&verdict(VerdictKind::Tie, diff), &name).body;
        assert!(body(1.).starts_with("A diferença de 1 ponto ") && body(0.).starts_with("A diferença de 0 pontos "));
    }

    #[test]
    fn too_few_tasks_do_not_talk_about_the_gap() {
        crate::i18n::english_in_this_thread(false);
        let text = verdict_text(&Verdict { n_paired: 1, differ: 1, margin: 0., ..verdict(VerdictKind::Tie, 5.) }, &name);
        assert!(text.body.starts_with("Só 1 tarefa com nota dos dois"), "{}", text.body);
    }

    #[test]
    fn an_exact_tie_has_nothing_to_repeat() {
        crate::i18n::english_in_this_thread(false);
        let text = verdict_text(&Verdict { differ: 0, ..verdict(VerdictKind::Exact, 0.) }, &name);
        assert!(text.body.starts_with("Os dois tiraram a mesma nota em 11 tarefas."), "{}", text.body);
        assert_eq!(text.repeat, None);
    }

    #[test]
    fn victory_only_with_win_and_goes_to_the_higher_mean() {
        crate::i18n::english_in_this_thread(false);
        let text = verdict_text(&verdict(VerdictKind::Win, -12.), &name);
        assert!(text.win && text.head.starts_with("O Beta fez melhor.") && text.repeat.is_none(), "{text:?}");
        // Vitória por diferença menor que meio décimo chega com `diff` 0: continua vitória de quem está em `a`.
        let small = verdict_text(&Verdict { margin: 0., ..verdict(VerdictKind::Win, 0.) }, &name);
        assert!(small.win && small.head.starts_with("O Alfa fez melhor."), "{small:?}");
    }

    #[test]
    fn without_comparison_there_is_no_score_sentence() {
        crate::i18n::english_in_this_thread(false);
        let text = verdict_text(&Verdict { kind: VerdictKind::None, a: "a".into(), b: "b".into(), ..Default::default() }, &name);
        assert_eq!(text.head, "Ainda não dá para comparar.");
        assert!(!text.win && text.repeat.is_none());
    }

    #[test]
    fn the_same_model_twice_is_told_apart() {
        crate::i18n::english_in_this_thread(false);
        let competitor = |id: &str, name: &str, effort: Option<&str>| Competitor { id: id.into(), name: name.into(), harness: "claude".into(), effort: effort.map(Into::into), ..Default::default() };
        let names = |list: Vec<Competitor>| Agents::of(&RunSummary { competitors: list, ..Default::default() }, None).0.into_iter().map(|a| a.name).collect::<Vec<_>>();
        assert_eq!(names(vec![competitor("a", "Claude Code · Opus 5.5 (alto)", Some("high")), competitor("b", "Codex · GPT 6.2 Sol", Some("high"))]), ["Opus 5.5", "GPT 6.2 Sol"]);
        assert_eq!(names(vec![competitor("a", "Claude Code · Opus 5.5 (alto)", Some("high")), competitor("b", "Claude Code · Opus 5.5 (máximo)", Some("max"))]), ["Opus 5.5 alto", "Opus 5.5 máximo"]);
        assert_eq!(names(vec![competitor("a", "Claude Code · Opus 5.5 · casa", None), competitor("b", "Claude Code · Opus 5.5 · trabalho", None)]),
            ["Claude Code · Opus 5.5 · casa", "Claude Code · Opus 5.5 · trabalho"], "só a conta muda: o nome inteiro");
        assert_eq!((super::short_name("Agente A"), strip_effort("Opus 5.5 (novo)")), ("Agente A".to_owned(), "Opus 5.5 (novo)".to_owned()));
        assert_eq!(strip_effort("Opus 5.5 (high, casa)"), "Opus 5.5");
    }

    #[test]
    fn the_title_drops_the_code_already_shown_below() {
        assert_eq!(task_title("T-12: Mostrar o rótulo", "T-12"), "Mostrar o rótulo");
        assert_eq!((task_title("", "T-12"), task_title("Mostrar", "T-12")), ("T-12".to_owned(), "Mostrar".to_owned()));
    }

    fn exec(case: &str, comp: &str, pct: Option<f64>, regressions: u32, cost: f64) -> Exec {
        Exec { exec_id: format!("{case}-{comp}"), case: case.into(), competitor: comp.into(), state: if pct.is_some() { ExecState::Done } else { ExecState::Failed },
            pct, regressions, cost_usd: Some(cost), agent_s: Some(120.), ..Default::default() }
    }

    fn detail() -> RunDetail {
        let case = |id: &str, cat: &str| CaseInfo { case: id.into(), title: format!("caso {id}"), repo: "demo".into(), category: Some(cat.into()) };
        RunDetail {
            cases: vec![case("c1", "front"), case("c2", "back"), case("c3", "back")],
            execs: vec![exec("c1", "a", Some(100.), 0, 1.), exec("c1", "b", Some(100.), 0, 2.), exec("c2", "a", None, 0, 1.), exec("c2", "b", Some(50.), 1, 2.),
                exec("c3", "a", Some(90.), 0, 1.), exec("c3", "b", Some(60.), 2, 2.)],
            report: Report { suspect_tests: vec![SuspectCase { case: "c3".into(), tests: vec!["t::x".into()] }], ..Default::default() },
            ..Default::default()
        }
    }

    #[test]
    fn the_numbers_of_each_agent_are_per_task() {
        let ids = ["a".to_owned(), "b".to_owned()];
        let all = board(&detail(), &ids);
        assert_eq!((all[0].execs, all[0].graded, all[0].mean, all[0].cost), (3, 2, Some(95.), Some(1.)));
        assert_eq!((all[1].regressions, all[1].cost), (3, Some(2.)));
    }

    /// Três repetições: a célula e o placar juntam todas, como o relatório, e o caso repetido não pesa mais que os outros.
    #[test]
    fn repetitions_count_together_per_case() {
        let ids = ["a".to_owned(), "b".to_owned()];
        let mut d = detail();
        d.execs.retain(|e| e.case != "c1");
        d.execs.extend([exec("c1", "a", Some(100.), 0, 1.), exec("c1", "a", Some(0.), 2, 1.), exec("c1", "a", Some(0.), 1, 1.),
            exec("c1", "b", Some(100.), 0, 1.), exec("c1", "b", Some(100.), 0, 1.), exec("c1", "b", None, 0, 1.)]);
        let rows = case_rows(&d, &ids, Category::All);
        let c1 = rows.iter().find(|r| r.info.case == "c1").unwrap();
        let a = c1.cells[0].as_ref().unwrap();
        assert_eq!((a.graded().map(|p| p.round()), a.regressions, a.cost_usd), (Some(33.), 2, Some(3.)));
        assert_eq!((a.graded(), c1.gap), (Some(33.3), Gap::Differ), "a média das três, com uma casa como o servidor");
        let all = board(&d, &ids);
        assert_eq!((all[0].execs, all[0].graded, all[0].cost), (3, 2, Some(1. + 1. + 3.).map(|t| t / 3.)), "três casos, custo do repetido somado");
        assert_eq!(all[1].mean, Some((100. + 50. + 60.) / 3.), "uma nota por caso");
    }

    /// O convite de repetir usa o par do veredito, não os dois primeiros da rodada.
    #[test]
    fn the_repeat_invite_takes_the_pair_of_the_verdict() {
        let ids = ["a".to_owned(), "b".to_owned(), "c".to_owned()];
        let mut d = detail();
        d.execs.extend([exec("c1", "c", Some(60.), 0, 1.), exec("c3", "c", Some(60.), 0, 1.)]);
        let run = RunSummary { suite_path: "/s".into(), env: "user".into(), ..Default::default() };
        let fill = differing(&run, &case_rows(&d, &ids, Category::All), &ids, ("b", "c")).unwrap();
        assert_eq!((fill.cases, fill.competitors), (vec!["c1".to_owned()], Some(vec!["b".to_owned(), "c".to_owned()])));
    }

    #[test]
    fn tasks_without_a_grade_come_first_then_the_ones_that_differ() {
        let ids = ["a".to_owned(), "b".to_owned()];
        let rows = case_rows(&detail(), &ids, Category::All);
        let order: Vec<(&str, Gap)> = rows.iter().map(|r| (r.info.case.as_str(), r.gap)).collect();
        assert_eq!(order, [("c2", Gap::Ungraded), ("c3", Gap::Differ), ("c1", Gap::Equal)]);
        assert!(rows[1].suspect);
        assert_eq!(case_rows(&detail(), &ids, Category::Front).len(), 1);
        // O terceiro agente também conta: igual nos dois primeiros não esconde a diferença dele.
        let mut three = detail();
        three.execs.push(exec("c1", "c", Some(40.), 0, 1.));
        let rows = case_rows(&three, &["a".to_owned(), "b".to_owned(), "c".to_owned()], Category::Front);
        assert_eq!(rows[0].gap, Gap::Differ);
    }

    #[test]
    fn a_task_only_one_agent_finished_is_not_a_difference() {
        let ids = ["a".to_owned(), "b".to_owned()];
        let mut d = detail();
        d.execs.retain(|e| e.competitor == "a" || e.case != "c1");
        for exec in d.execs.iter_mut().filter(|e| e.case == "c3" && e.competitor == "b") { exec.state = ExecState::Queue; exec.pct = None; }
        let order: Vec<(String, Gap)> = case_rows(&d, &ids, Category::All).into_iter().map(|r| (r.info.case, r.gap)).collect();
        assert_eq!(order, [("c2".to_owned(), Gap::Ungraded), ("c1".to_owned(), Gap::Alone), ("c3".to_owned(), Gap::Alone)]);
    }
}
