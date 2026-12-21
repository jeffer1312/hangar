//! Aba Resultado de uma rodada terminada: a frase do veredito (montada aqui, do `Verdict` do servidor), os sinais de
//! confiança, o placar por competidor e a tabela por caso, tudo no recorte Tudo/Front/Back.
use super::*;
use super::super::page_kit::{money, seg, seg_option};
use super::new_run::Prefill;
use crate::api::bench::{CaseInfo, Exec, Holdout, RunDetail, RunState, RunSummary, Verdict, VerdictKind, Verdicts};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) enum Category { #[default] All, Front, Back }

impl Category {
    pub(super) fn holds(self, category: Option<&str>) -> bool {
        let is = |name: &str| category.is_some_and(|c| c.eq_ignore_ascii_case(name));
        match self { Category::All => true, Category::Front => is("front"), Category::Back => is("back") }
    }

    fn scope(self) -> String {
        match self { Category::All => String::new(), Category::Front => tr("bench_scope_front"), Category::Back => tr("bench_scope_back") }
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
pub(super) fn usd(value: f64) -> String { tr("bench_usd").replace("{valor}", &money(value)) }
pub(super) fn minutes(seconds: f64) -> String { tr("bench_minutes").replace("{n}", &decimal(seconds / 60., 1)) }
pub(super) fn mtok(tokens: f64) -> String { tr("bench_mtok").replace("{n}", &decimal(tokens / 1e6, 1)) }

/// O ambiente da rodada em palavras de quem não leu o código.
pub(super) fn env_label(env: &str) -> String {
    match env {
        "clean" => tr("bench_env_clean"),
        "user_no_memory" => tr("bench_env_user_no_memory"),
        "user" => tr("bench_env_user"),
        other => other.to_owned(),
    }
}

fn fill(key: &str, pairs: &[(&str, &str)]) -> String {
    pairs.iter().fold(tr(key), |text, (name, value)| text.replace(&format!("{{{name}}}"), value))
}

#[derive(Debug, PartialEq)]
pub(super) struct Chip { pub text: String, pub warn: bool }

#[derive(Debug, PartialEq)]
pub(super) struct VerdictText {
    pub pill: String,
    pub win: bool,
    pub head: String,
    pub body: String,
    pub trust: String,
    pub chips: Vec<Chip>,
    /// O convite discreto de repetir só os casos que diferem, com o custo; só no empate com casos diferentes.
    pub repeat: Option<String>,
}

/// A frase do veredito. Vitória só quando o servidor diz `win`; empate diz que não dá para saber quem é melhor.
pub(super) fn verdict_text(v: &Verdict, name: &dyn Fn(&str) -> String, category: Category) -> VerdictText {
    let (a, b) = (name(&v.a), name(&v.b));
    let scope = category.scope();
    let n = v.n_paired.to_string();
    let (pa, pb) = (pct(v.mean_a), pct(v.mean_b));
    // O servidor decide a vitória antes de arredondar a diferença e põe o vencedor em `a`: `diff` 0 ainda é vitória.
    let win = v.kind == VerdictKind::Win;
    let scores = |key: &str| fill(key, &[("a", &a), ("b", &b), ("nota_a", &pa), ("nota_b", &pb), ("recorte", &scope)]);
    let (pill, head, mut body, trust) = match v.kind {
        VerdictKind::None => (tr("bench_pill_none"), tr("bench_verdict_none_head"), fill("bench_verdict_none_body", &[("recorte", &scope)]), tr("bench_trust_none")),
        VerdictKind::Exact => (tr("bench_pill_tie"), tr("bench_verdict_exact_head"),
            fill("bench_verdict_exact_body", &[("a", &a), ("b", &b), ("n", &n), ("recorte", &scope), ("nota", &pa)]), fill("bench_trust_exact", &[("n", &n)])),
        _ if win => {
            let winner = if v.diff < 0. { &b } else { &a };
            (tr("bench_pill_win"), fill("bench_verdict_win_head", &[("nome", winner)]), scores("bench_verdict_scores"), tr("bench_trust_win"))
        }
        _ => {
            // Com menos de dois casos comparados o servidor não calcula margem.
            let mut trust = if v.n_paired < 2 { fill("bench_trust_tie_few", &[("n", &n)]) } else { fill("bench_trust_tie", &[("margem", &points(v.margin))]) };
            match v.differ {
                0 => {}
                1 => { trust.push(' '); trust.push_str(&tr("bench_trust_differ_one")); }
                d => { trust.push(' '); trust.push_str(&fill("bench_trust_differ_many", &[("n", &d.to_string())])); }
            }
            (tr("bench_pill_tie"), tr("bench_verdict_tie_head"), scores("bench_verdict_scores_tie"), trust)
        }
    };
    if v.kind != VerdictKind::None {
        // O servidor manda o custo somado no recorte; a frase compara por caso.
        let per_case = |cost: Option<f64>, total: u32| cost.filter(|c| *c > 0.).map(|c| if total > 0 { c / f64::from(total) } else { c });
        if let (Some(ca), Some(cb)) = (per_case(v.cost_a, v.total_a), per_case(v.cost_b, v.total_b)) && ca != cb {
            let (cheap, low, high) = if ca < cb { (&a, ca, cb) } else { (&b, cb, ca) };
            let ratio = low / high;
            let less = ((1. - ratio) * 100.).round();
            let pairs = [("nome", cheap.as_str()), ("barato", &usd(low)), ("caro", &usd(high)), ("n", &less.to_string())];
            if ratio <= 0.56 { body.push(' '); body.push_str(&fill("bench_verdict_cost_half", &pairs)); }
            else if less >= 1. { body.push(' '); body.push_str(&fill("bench_verdict_cost_less", &pairs)); }
        }
        if let (Some(ta), Some(tb)) = (v.time_a.filter(|t| *t > 0.), v.time_b.filter(|t| *t > 0.)) && (ta - tb).abs() / ta.max(tb) >= 0.1 {
            let (fast, quick, slow) = if ta < tb { (&a, ta, tb) } else { (&b, tb, ta) };
            body.push(' ');
            body.push_str(&fill("bench_verdict_time", &[("nome", fast), ("rapido", &minutes(quick)), ("lento", &minutes(slow))]));
        }
    }
    let mut chips = Vec::new();
    match v.kind {
        VerdictKind::None => {}
        VerdictKind::Exact => chips.push(Chip { text: fill("bench_chip_zero", &[("n", &n)]), warn: false }),
        _ if v.n_paired >= 2 => {
            // O número escrito decide o plural: "0 pontos", "1 ponto", "2,5 pontos".
            let d = points(v.diff.abs());
            let key = if d == "1" { "bench_chip_margin_one" } else { "bench_chip_margin_many" };
            chips.push(Chip { text: fill(key, &[("d", &d), ("n", &n), ("m", &points(v.margin))]), warn: false });
        }
        _ => {}
    }
    if v.kind != VerdictKind::None {
        let same = v.n_paired.saturating_sub(v.differ).to_string();
        chips.push(Chip { text: fill("bench_chip_same", &[("igual", &same), ("n", &n)]), warn: false });
    }
    for (who, graded, total) in [(&a, v.graded_a, v.total_a), (&b, v.graded_b, v.total_b)] {
        let missing = total.saturating_sub(graded);
        if missing == 0 { continue; }
        let key = if missing == 1 { "bench_chip_ungraded_one" } else { "bench_chip_ungraded_many" };
        chips.push(Chip { text: fill(key, &[("nome", who), ("k", &missing.to_string()), ("n", &graded.to_string())]), warn: true });
    }
    let tie = v.kind == VerdictKind::Tie;
    let repeat = v.repeat_cost_usd.filter(|cost| tie && v.differ > 0 && *cost > 0.).map(|cost| {
        if v.differ == 1 { fill("bench_repeat_one", &[("custo", &usd(cost))]) }
        else { fill("bench_repeat_many", &[("n", &v.differ.to_string()), ("custo", &usd(cost))]) }
    });
    VerdictText { pill, win, head, body, trust, chips, repeat }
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

fn case_category<'a>(detail: &'a RunDetail, case: &str) -> Option<&'a str> {
    detail.cases.iter().find(|c| c.case == case).and_then(|c| c.category.as_deref())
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
    pub tokens: Option<f64>,
    pub cost: Option<f64>,
    pub total: f64,
    /// A semana da conta no começo e no fim da rodada; só na rodada toda.
    pub week: Option<(Option<f64>, Option<f64>)>,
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

/// O placar no recorte: médias por caso (as repetições juntas), refeitas aqui para o filtro Front/Back valer também nele.
pub(super) fn board(detail: &RunDetail, ids: &[String], category: Category) -> Vec<BoardRow> {
    let mut cases: Vec<&str> = Vec::new();
    for exec in detail.execs.iter().filter(|e| category.holds(case_category(detail, &e.case))) {
        if !cases.contains(&exec.case.as_str()) { cases.push(&exec.case); }
    }
    ids.iter().map(|id| {
        let mine: Vec<Exec> = cases.iter().filter_map(|case| merged(detail, case, id)).collect();
        let graded: Vec<&Exec> = mine.iter().filter(|e| e.graded().is_some()).collect();
        let week = (category == Category::All).then(|| detail.report.quota.accounts.iter().find(|row| row.competitors.contains(id))
            .map(|row| (row.start.and_then(|r| r.pct), row.end.and_then(|r| r.pct)))).flatten();
        BoardRow {
            id: id.clone(),
            execs: mine.len() as u32,
            graded: graded.len() as u32,
            mean: mean(graded.iter().filter_map(|e| e.graded())),
            regressions: graded.iter().map(|e| e.regressions).sum(),
            time: mean(graded.iter().filter_map(|e| e.agent_s)),
            tokens: mean(mine.iter().filter_map(|e| e.tokens)),
            cost: mean(mine.iter().filter_map(|e| e.cost_usd)),
            total: mine.iter().filter_map(|e| e.cost_usd).sum(),
            week,
        }
    }).collect()
}

#[derive(Debug, PartialEq)]
pub(super) enum Gap { NoCompare, Equal, Ahead(String, f64) }

#[derive(Debug, PartialEq)]
pub(super) struct CaseRow {
    pub info: CaseInfo,
    pub cells: Vec<Option<Exec>>,
    pub gap: Gap,
    /// Todos os que tiveram nota erraram os mesmos testes: pode ser o teste, não o agente.
    pub suspect: bool,
    pub ungraded: bool,
}

/// A tabela por caso no recorte: primeiro os que diferem, depois os sem nota, por fim os iguais.
pub(super) fn case_rows(detail: &RunDetail, ids: &[String], category: Category) -> Vec<CaseRow> {
    let mut cases: Vec<CaseInfo> = detail.cases.clone();
    for exec in &detail.execs {
        if !cases.iter().any(|c| c.case == exec.case) { cases.push(CaseInfo { case: exec.case.clone(), ..Default::default() }); }
    }
    let mut rows: Vec<(u8, CaseRow)> = cases.into_iter().filter(|c| category.holds(c.category.as_deref())).map(|info| {
        let cells: Vec<Option<Exec>> = ids.iter().map(|id| merged(detail, &info.case, id)).collect();
        let pair = (cells.first().cloned().flatten().and_then(|e| e.graded()), cells.get(1).cloned().flatten().and_then(|e| e.graded()));
        let gap = match pair {
            (Some(x), Some(y)) if x == y => Gap::Equal,
            (Some(x), Some(y)) => Gap::Ahead(if x > y { ids[0].clone() } else { ids[1].clone() }, (x - y).abs()),
            _ => Gap::NoCompare,
        };
        let ungraded = cells.iter().flatten().any(|e| e.graded().is_none());
        let order = match gap { Gap::Ahead(..) => 0, Gap::NoCompare => 1, Gap::Equal => 2 };
        let suspect = detail.report.suspect_tests.iter().any(|s| s.case == info.case && !s.tests.is_empty());
        (order, CaseRow { info, cells, gap, suspect, ungraded })
    }).collect();
    rows.sort_by(|(oa, a), (ob, b)| oa.cmp(ob).then_with(|| a.info.case.cmp(&b.info.case)));
    rows.into_iter().map(|(_, row)| row).collect()
}

/// "repetir só os casos que diferem": os casos com nota diferente entre os dois do veredito no recorte (`pair`, as duas
/// maiores médias), com esses dois, no ambiente da rodada. Nenhum caso diferente, nada a repetir.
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

/// A data da rodada no fuso daqui.
pub(super) fn run_when(ts: f64) -> String {
    chrono::DateTime::from_timestamp(ts as i64, 0).map(|at| at.with_timezone(&chrono::Local).format("%d/%m %H:%M").to_string()).unwrap_or_default()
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

pub(super) fn category_tag(category: Option<&str>) -> Option<Div> {
    let category = category.filter(|c| !c.is_empty())?;
    Some(div().flex_shrink_0().px(px(6.)).py(px(1.)).rounded(px(5.)).text_size(px(11.)).bg(theme::accent_dim()).text_color(theme::accent_text()).child(category.to_owned()))
}

/// Uma célula de número alinhada à direita, com largura fixa.
fn num_cell(width: f32, content: impl IntoElement) -> Div { div().w(px(width)).flex_shrink_0().flex().flex_col().items_end().child(content) }

const BOARD_COLUMNS: [f32; 7] = [120., 92., 92., 92., 92., 112., 112.];

impl Hangar {
    pub(super) fn render_bench_result(&mut self, server: &str, window: &mut Window, cx: &mut Context<Self>) -> (AnyElement, Option<AnyElement>) {
        enum Plan { Loading, Failed(String), Empty, Live(RunSummary), Done(RunSummary) }
        let plan = match self.settings_ui.bench.shown(server) {
            Shown::Loading => Plan::Loading,
            Shown::Failed(error) => Plan::Failed(error),
            Shown::Empty => Plan::Empty,
            Shown::Live(run) => Plan::Live(run.clone()),
            Shown::Done(run) => Plan::Done(run.clone()),
        };
        let top = div().mt(px(20.)).flex().flex_col().gap(px(16.));
        match plan {
            Plan::Loading => (top.child(div().text_size(px(13.)).text_color(theme::muted()).child(tr("loading"))).into_any_element(), None),
            Plan::Failed(error) => (top.child(settings_alert_banner(theme::Alert::Danger, error)).child(div().flex().child(self.bench_retry("bench-retry-overview", cx))).into_any_element(), None),
            Plan::Empty => (top.child(empty_state()).into_any_element(), None),
            Plan::Live(run) => {
                self.ensure_bench_run(&run.run_id, cx);
                let bar = self.bench_run_bar(&run, None, window, cx);
                let live = self.render_bench_live(&run, window, cx);
                (top.child(bar).child(live).into_any_element(), None)
            }
            Plan::Done(run) => {
                self.ensure_bench_run(&run.run_id, cx);
                let detail = self.bench_detail_for(&run.run_id).cloned();
                let bar = self.bench_run_bar(&run, detail.as_ref(), window, cx);
                let stuck = (run.state == RunState::Interrupted).then(|| self.render_bench_interrupted(&run, window, cx));
                let page = &self.settings_ui.bench;
                let body = match (&detail, &page.run.value) {
                    (Some(detail), _) => self.render_bench_done(&run, detail, window, cx),
                    (None, Some(Err(error))) if !page.run.loading => div().flex().flex_col().gap(px(10.)).child(settings_alert_banner(theme::Alert::Danger, error.clone()))
                        .child(div().flex().child(self.bench_retry("bench-retry-run", cx))).into_any_element(),
                    _ => div().text_size(px(13.)).text_color(theme::muted()).child(tr("loading")).into_any_element(),
                };
                let aside = detail.as_ref().and_then(|detail| {
                    let case = self.settings_ui.bench.open_case.clone()?;
                    Some(self.render_bench_case(&run, detail, &case, window, cx))
                });
                (top.child(bar).children(stuck).child(body).into_any_element(), aside)
            }
        }
    }

    pub(super) fn ensure_bench_run(&mut self, run_id: &str, cx: &mut Context<Self>) {
        if self.settings_ui.bench.run_for.as_deref() != Some(run_id) { self.load_bench_run(run_id.to_owned(), cx); }
    }

    /// O detalhe da rodada só quando a resposta é dela: trocar de rodada não mostra a anterior no lugar.
    pub(super) fn bench_detail_for(&self, run_id: &str) -> Option<&RunDetail> {
        let page = &self.settings_ui.bench;
        page.run.ok().filter(|d| d.summary.run_id == run_id || (d.summary.run_id.is_empty() && page.run_for.as_deref() == Some(run_id)))
    }

    /// O seletor de rodada, o filtro Tudo/Front/Back e o ambiente.
    pub(super) fn bench_run_bar(&self, run: &RunSummary, detail: Option<&RunDetail>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let page = &self.settings_ui.bench;
        let active = page.live.get(&self.active_key()).cloned();
        let label = |r: &RunSummary, live: bool| {
            let when = if live { tr("bench_run_now") } else { run_when(r.created_ts) };
            let size = tr("bench_run_size").replace("{casos}", &r.cases.to_string()).replace("{competidores}", &r.competitors.len().to_string());
            [when, r.suite_name.clone(), size].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · ")
        };
        let is_live = active.as_ref().is_some_and(|a| a.run_id == run.run_id);
        let mut options: Vec<(Option<String>, String, bool)> = Vec::new();
        if let Some(a) = &active { options.push((None, label(a, true), is_live)); }
        for r in page.overview.ok().map(|o| o.runs.as_slice()).unwrap_or_default() {
            if active.as_ref().is_some_and(|a| a.run_id == r.run_id) { continue; }
            options.push((Some(r.run_id.clone()), label(r, false), !is_live && r.run_id == run.run_id));
        }
        let weak = cx.entity().downgrade();
        let picker = Button::new("bench-run-pick").outline().small().rounded(px(8.)).accessibility_label(tr("bench_run_pick"))
            .child(div().flex().items_center().gap(px(8.)).text_size(px(12.5))
                .child(chrome::small_icon(IconName::Clock, 14., theme::muted()))
                .child(label(run, is_live))
                .child(chrome::small_icon(IconName::ChevronDown, 13., theme::muted())))
            .dropdown_menu(move |menu, _, _| options.iter().cloned().fold(menu, |menu, (id, text, on)| {
                let weak = weak.clone();
                menu.item(PopupMenuItem::new(text).checked(on).on_click(move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        let page = &mut this.settings_ui.bench;
                        (page.chosen, page.open_case) = (id.clone(), None);
                        cx.notify();
                    });
                }))
            }));
        let filter = detail.filter(|_| !is_live).map(|detail| {
            let [all, front, back] = category_counts(detail);
            let current = page.category;
            let options = [(Category::All, "bench-cat-all", tr("bench_cat_all"), all), (Category::Front, "bench-cat-front", tr("bench_cat_front"), front),
                (Category::Back, "bench-cat-back", tr("bench_cat_back"), back)];
            seg(options.into_iter().map(|(category, id, text, n)| {
                seg_option(SharedString::from(id), format!("{text} · {n}"), current == category, n == 0 && category != Category::All, window, cx)
                    .on_click(cx.listener(move |this, _, _, cx| { this.settings_ui.bench.category = category; cx.notify(); }))
                    .into_any_element()
            }).collect())
        });
        div().flex().flex_wrap().items_center().gap(px(10.))
            .child(picker)
            .children(filter)
            .child(div().ml_auto().text_size(px(12.)).text_color(theme::faint()).child(env_label(&run.env)))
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

fn glossary() -> Div {
    let item = |title: &str, text: &str| div().flex().gap(px(4.)).child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr(title))).child(tr(text));
    div().flex().flex_wrap().gap(px(16.)).px(px(4.)).text_size(px(12.)).text_color(theme::muted())
        .child(item("bench_gloss_case_title", "bench_gloss_case"))
        .child(item("bench_gloss_grade_title", "bench_gloss_grade"))
        .child(item("bench_gloss_broken_title", "bench_gloss_broken"))
        .child(item("bench_gloss_tie_title", "bench_gloss_tie"))
}

fn empty_state() -> Div {
    let step = |n: &str, title: &str, text: &str| div().flex_1().min_w(px(180.)).flex().flex_col().gap(px(6.)).p(px(14.)).rounded(px(12.)).border_1().border_color(theme::border())
        .child(div().flex().items_center().gap(px(8.))
            .child(div().size(px(22.)).rounded_full().flex().items_center().justify_center().bg(theme::accent_dim()).text_size(px(12.)).text_color(theme::accent_text()).child(n.to_owned()))
            .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(tr(title))))
        .child(div().text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(tr(text)));
    bench_card().items_center().px(px(32.)).py(px(36.)).gap(px(14.))
        .child(Page::Bench.seal(56.))
        .child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr("bench_empty_title")))
        .child(div().max_w(px(640.)).text_size(px(13.5)).text_color(theme::muted()).whitespace_normal().child(tr("bench_empty_body")))
        .child(div().w_full().max_w(px(760.)).flex().flex_wrap().gap(px(12.))
            .child(step("1", "bench_empty_step_case", "bench_empty_step_case_text"))
            .child(step("2", "bench_empty_step_run", "bench_empty_step_run_text"))
            .child(step("3", "bench_empty_step_grade", "bench_empty_step_grade_text")))
        .child(div().text_size(px(12.)).text_color(theme::faint()).whitespace_normal().child(tr("bench_empty_next")))
}

fn tests_label(exec: &Exec) -> String {
    let mut text = match (exec.ok, exec.total) {
        (Some(ok), Some(total)) => tr(if total == 1 { "bench_tests_of_one" } else { "bench_tests_of" }).replace("{ok}", &ok.to_string()).replace("{total}", &total.to_string()),
        _ => String::new(),
    };
    if exec.regressions > 0 {
        if !text.is_empty() { text.push_str(" · "); }
        text.push_str(&tr(if exec.regressions == 1 { "bench_broken_one" } else { "bench_broken_many" }).replace("{n}", &exec.regressions.to_string()));
    }
    text
}

fn score_cell(exec: Option<&Exec>, best: bool) -> AnyElement {
    let Some(exec) = exec else { return div().text_color(theme::faint()).child("—").into_any_element() };
    let Some(grade) = exec.graded() else {
        return div().flex().items_center().gap(px(5.)).text_size(px(12.)).text_color(theme::danger_text())
            .child(chrome::small_icon(IconName::CircleAlert, 13., theme::danger_text())).child(tr("bench_cell_ungraded")).into_any_element();
    };
    div().flex().flex_col().items_end().gap(px(2.))
        .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(if best { theme::success_text() } else { theme::text() }).child(pct(grade)))
        .child(div().text_size(px(11.5)).text_color(theme::faint()).child(tests_label(exec)))
        .when(exec.leak, |el| el.child(div().flex().items_center().gap(px(4.)).text_size(px(11.)).text_color(theme::muted())
            .child(chrome::small_icon(IconName::Eye, 12., theme::muted())).child(tr("bench_leak_ok"))))
        .into_any_element()
}

/// O cartão do veredito; `repeat` é o convite de repetir os casos que diferem, já com o clique.
fn verdict_card(v: VerdictText, repeat: Option<AnyElement>) -> Div {
    let color = if v.win { theme::success_text() } else if v.chips.is_empty() || v.trust == tr("bench_trust_none") { theme::muted() } else { theme::warning_text() };
    bench_card().p(px(20.)).gap(px(12.))
        .child(div().flex().items_start().gap(px(14.))
            .child(div().flex_shrink_0().mt(px(1.)).px(px(10.)).py(px(4.)).rounded_full().border_1().border_color(color.opacity(0.5)).bg(color.opacity(0.1))
                .text_size(px(11.)).font_weight(FontWeight::BOLD).text_color(color).child(v.pill))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(4.)).text_size(px(14.)).whitespace_normal()
                .child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(v.head))
                .child(div().text_color(theme::body_text()).child(v.body))))
        .when(!v.chips.is_empty(), |el| el.child(div().flex().flex_wrap().gap(px(8.))
            .children(v.chips.into_iter().map(|c| chip(c.text, if c.warn { IconName::TriangleAlert } else { IconName::Dices }, c.warn)))))
        .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).whitespace_normal().child(v.trust))
        .child(div().flex().flex_wrap().items_center().gap(px(8.)).text_size(px(12.)).text_color(theme::faint()).whitespace_normal()
            .child(tr("bench_margin_note")).children(repeat))
}

/// O cartão do veredito da rodada toda, sem o convite de repetir: o que a animação da novidade mostra.
pub(crate) fn verdict_card_view(v: &Verdict, name: &dyn Fn(&str) -> String) -> Div {
    verdict_card(verdict_text(v, name, Category::All), None)
}

const CELL_WIDTH: f32 = 170.;
const GAP_WIDTH: f32 = 110.;

impl Hangar {
    fn render_bench_done(&mut self, run: &RunSummary, detail: &RunDetail, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let category = self.settings_ui.bench.category;
        let ids = competitor_ids(detail, run);
        let summary = if detail.summary.competitors.is_empty() { run } else { &detail.summary };
        let name = |id: &str| summary.competitor_name(id);
        let verdict = category.verdict(&detail.verdict);
        let repeat = verdict.and_then(|v| differing(run, &case_rows(detail, &ids, category), &ids, (&v.a, &v.b)));
        let verdict = verdict.map(|v| self.bench_verdict_card(verdict_text(v, &name, category), repeat, cx));
        let board = self.bench_board_card(board(detail, &ids, category), &name, category);
        let cases = self.bench_cases_card(case_rows(detail, &ids, category), &ids, &name, cx);
        let holdout = detail.holdout.as_ref().filter(|h| h.cases > 0).map(|h| holdout_card(h, &name));
        div().flex().flex_col().gap(px(16.)).children(verdict).child(glossary()).child(board).children(holdout).child(cases).into_any_element()
    }

    fn bench_verdict_card(&self, mut v: VerdictText, fill: Option<Prefill>, cx: &mut Context<Self>) -> Div {
        let repeat = v.repeat.take().zip(fill).map(|(text, fill)| Press::new("bench-repeat").text_size(px(12.)).text_color(theme::faint()).cursor_pointer()
            .hover(|s| s.text_color(theme::text())).focus_visible(|s| s.text_color(theme::text()))
            .child(text).on_click(cx.listener(move |this, _, _, cx| this.bench_prefill(fill.clone(), cx))).into_any_element());
        verdict_card(v, repeat)
    }

    fn bench_board_card(&self, rows: Vec<BoardRow>, name: &dyn Fn(&str) -> String, category: Category) -> Div {
        let labels = ["bench_board_grade", "bench_board_graded", "bench_board_broken", "bench_board_time", "bench_board_tokens", "bench_board_cost", "bench_board_week"];
        let header = div().flex().items_end().gap(px(8.)).px(px(20.)).py(px(8.)).border_b_1().border_color(theme::border()).text_size(px(11.5)).text_color(theme::faint())
            .child(div().flex_1().min_w(px(150.)).child(tr("bench_board_competitor")))
            .children(BOARD_COLUMNS.iter().zip(labels).map(|(w, key)| num_cell(*w, div().whitespace_normal().child(tr(key)))));
        let dash = || div().text_color(theme::faint()).child("—");
        let lines = rows.into_iter().map(|row| {
            let grade = match row.mean {
                Some(mean) => div().flex().flex_col().items_end().gap(px(4.))
                    .child(div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(pct(mean)))
                    .child(div().w(px(64.)).h(px(4.)).rounded_full().bg(theme::border())
                        .child(div().h_full().rounded_full().bg(theme::accent()).w(px(64. * (mean / 100.).clamp(0., 1.) as f32)))),
                None => dash(),
            };
            let graded = tr("bench_count_of").replace("{n}", &row.graded.to_string()).replace("{total}", &row.execs.to_string());
            let week = match (category, row.week) {
                (Category::All, Some((Some(start), Some(end)))) => div().flex().flex_col().items_end()
                    .child(format!("{} → {}", pct(start), pct(end)))
                    .child(div().text_size(px(11.5)).text_color(theme::faint()).child(tr("bench_week_points").replace("{n}", &points(end - start)))),
                (Category::All, _) => dash(),
                _ => div().text_size(px(11.5)).text_color(theme::faint()).whitespace_normal().child(tr("bench_week_whole")),
            };
            div().flex().items_center().gap(px(8.)).px(px(20.)).py(px(12.)).border_b_1().border_color(theme::border()).text_size(px(13.)).text_color(theme::body_text())
                .child(div().flex_1().min_w(px(150.)).truncate().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(name(&row.id)))
                .child(num_cell(BOARD_COLUMNS[0], grade))
                .child(num_cell(BOARD_COLUMNS[1], div().when(row.graded < row.execs, |el| el.text_color(theme::warning_text())).child(graded)))
                .child(num_cell(BOARD_COLUMNS[2], row.regressions.to_string()))
                .child(num_cell(BOARD_COLUMNS[3], row.time.map_or_else(|| dash().into_any_element(), |t| minutes(t).into_any_element())))
                .child(num_cell(BOARD_COLUMNS[4], row.tokens.map_or_else(|| dash().into_any_element(), |t| mtok(t).into_any_element())))
                .child(num_cell(BOARD_COLUMNS[5], match row.cost {
                    Some(cost) => div().flex().flex_col().items_end().child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(usd(cost)))
                        .child(div().text_size(px(11.5)).text_color(theme::faint()).child(tr("bench_cost_total").replace("{valor}", &usd(row.total)))),
                    None => dash(),
                }))
                .child(num_cell(BOARD_COLUMNS[6], week))
        });
        bench_card()
            .child(card_head(tr("bench_board_title"), Some(tr("bench_board_sub"))))
            .child(div().id("bench-board").overflow_x_scroll().child(div().min_w(px(860.)).child(header).children(lines)))
            .child(div().px(px(20.)).py(px(12.)).text_size(px(12.)).text_color(theme::faint()).whitespace_normal().child(tr("bench_board_note")))
    }

    fn bench_cases_card(&self, rows: Vec<CaseRow>, ids: &[String], name: &dyn Fn(&str) -> String, cx: &mut Context<Self>) -> Div {
        let open = self.settings_ui.bench.open_case.clone();
        let header = div().flex().items_end().gap(px(8.)).px(px(20.)).py(px(8.)).border_b_1().border_color(theme::border()).text_size(px(11.5)).text_color(theme::faint())
            .child(div().flex_1().min_w(px(200.)).child(tr("bench_cases_case")))
            .children(ids.iter().map(|id| num_cell(CELL_WIDTH, div().truncate().child(name(id)))))
            .child(div().w(px(GAP_WIDTH)).flex_shrink_0().child(tr("bench_cases_gap")))
            .child(div().w(px(16.)).flex_shrink_0());
        let first = ids.first().cloned();
        let lines = rows.into_iter().enumerate().map(|(ix, row)| {
            let selected = open.as_deref() == Some(row.info.case.as_str());
            let gap = match &row.gap {
                Gap::NoCompare => div().text_color(theme::faint()).child(tr("bench_gap_none")),
                Gap::Equal => div().text_color(theme::faint()).child(tr("bench_gap_equal")),
                Gap::Ahead(id, d) => div().flex().gap(px(4.)).child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).truncate().child(short_name(&name(id))))
                    .child(format!("+{}", points(*d))),
            };
            let best = match &row.gap { Gap::Ahead(id, _) => Some(id.clone()), _ => None };
            let case = row.info.case.clone();
            let first = first.clone();
            let ids_owned: Vec<String> = ids.to_vec();
            div().id(("bench-case", ix)).flex().items_center().gap(px(8.)).px(px(20.)).py(px(10.)).border_b_1().border_color(theme::border()).cursor_pointer()
                .when(row.ungraded && !selected, |el| el.bg(theme::danger().opacity(0.05)))
                .when(selected, |el| el.bg(theme::selected_row()))
                .hover(|s| s.bg(theme::hover()))
                .child(div().flex_1().min_w(px(200.)).flex().flex_col().gap(px(3.))
                    .child(div().flex().items_center().gap(px(8.)).text_size(px(12.5))
                        .child(div().font_family(theme::MONO).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(row.info.case.clone()))
                        .children(category_tag(row.info.category.as_deref()))
                        .when(!row.info.repo.is_empty(), |el| el.child(div().min_w_0().truncate().text_color(theme::faint()).child(row.info.repo.clone()))))
                    .when(!row.info.title.is_empty(), |el| el.child(div().text_size(px(13.)).text_color(theme::body_text()).whitespace_normal().child(row.info.title.clone())))
                    .when(row.suspect, |el| el.child(div().flex().items_center().gap(px(5.)).text_size(px(11.5)).text_color(theme::warning_text())
                        .child(chrome::small_icon(IconName::Flag, 12., theme::warning_text())).child(tr("bench_suspect_case")))))
                .children(row.cells.iter().zip(ids).map(|(exec, id)| num_cell(CELL_WIDTH, score_cell(exec.as_ref(), best.as_ref() == Some(id)))))
                .child(div().w(px(GAP_WIDTH)).flex_shrink_0().text_size(px(12.5)).child(gap))
                .child(div().w(px(16.)).flex_shrink_0().child(chrome::small_icon(IconName::ChevronRight, 14., theme::faint())))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let page = &mut this.settings_ui.bench;
                    page.open_case = Some(case.clone());
                    if page.open_competitor.as_ref().is_none_or(|c| !ids_owned.contains(c)) { page.open_competitor = first.clone(); }
                    cx.notify();
                }))
        });
        bench_card()
            .child(card_head(tr("bench_cases_title"), Some(tr("bench_cases_sub"))))
            .child(div().id("bench-cases").overflow_x_scroll().child(div().min_w(px(200. + CELL_WIDTH * ids.len() as f32 + GAP_WIDTH + 80.)).child(header).children(lines)))
    }
}

/// "Claude Code · Opus 5.5" → "Opus 5.5": a coluna estreita fica com o que distingue o competidor.
pub(super) fn short_name(full: &str) -> String {
    full.rsplit(" · ").next().unwrap_or(full).to_owned()
}

#[cfg(test)]
mod tests {
    use super::{Category, Gap, board, case_rows, differing, verdict_text};
    use crate::api::bench::{CaseInfo, Exec, ExecState, Report, RunDetail, RunSummary, SuspectCase, Verdict, VerdictKind};

    fn name(id: &str) -> String { if id == "a" { "Alfa".into() } else { "Beta".into() } }

    fn verdict(kind: VerdictKind, diff: f64) -> Verdict {
        Verdict { kind, a: "a".into(), b: "b".into(), mean_a: 80., mean_b: 80. - diff, diff, margin: 9., n_paired: 11, differ: 2, graded_a: 11, total_a: 12,
            graded_b: 12, total_b: 12, cost_a: Some(2.), cost_b: Some(1.), time_a: Some(300.), time_b: Some(600.), repeat_cost_usd: Some(9.), ..Default::default() }
    }

    #[test]
    fn a_tie_never_says_they_are_equal_nor_names_a_winner() {
        crate::i18n::english_in_this_thread(false);
        let text = verdict_text(&verdict(VerdictKind::Tie, 4.), &name, Category::All);
        assert_eq!(text.head, "Empate: não dá para dizer quem é melhor.");
        assert!(!text.win);
        let all = format!("{} {} {}", text.head, text.body, text.trust);
        assert!(!all.contains("são iguais") && !all.contains("Vitória"), "{all}");
        assert!(text.body.contains("Beta custou metade") && text.body.contains("Alfa terminou antes"), "{}", text.body);
        assert!(text.chips.iter().any(|c| c.warn && c.text.contains("Alfa: 1 caso sem nota")), "{:?}", text.chips);
        assert!(text.repeat.is_some_and(|r| r.contains("2 casos")));
    }

    #[test]
    fn the_gap_column_keeps_the_model_part_of_the_name() {
        assert_eq!(super::short_name("Claude Code · Opus 5.5"), "Opus 5.5");
        assert_eq!(super::short_name("Agente A"), "Agente A");
    }

    #[test]
    fn the_difference_chip_agrees_in_number_with_the_points() {
        let chip = |diff: f64| verdict_text(&verdict(VerdictKind::Tie, diff), &name, Category::All).chips.remove(0).text;
        crate::i18n::english_in_this_thread(false);
        assert!(chip(0.).starts_with("Diferença de 0 pontos;"), "{}", chip(0.));
        assert!(chip(1.).starts_with("Diferença de 1 ponto;"), "{}", chip(1.));
        assert!(chip(-2.5).starts_with("Diferença de 2,5 pontos;"), "{}", chip(-2.5));
        crate::i18n::english_in_this_thread(true);
        assert!(chip(0.).starts_with("0 points apart"), "{}", chip(0.));
        assert!(chip(1.).starts_with("1 point apart"), "{}", chip(1.));
        assert!(chip(1.5).starts_with("1.5 points apart"), "{}", chip(1.5));
        crate::i18n::english_in_this_thread(false);
    }

    #[test]
    fn nearly_equal_times_do_not_name_who_finished_first() {
        crate::i18n::english_in_this_thread(false);
        let text = verdict_text(&Verdict { time_a: Some(18.), time_b: Some(19.), ..verdict(VerdictKind::Tie, 4.) }, &name, Category::All);
        assert!(!text.body.contains("terminou antes"), "{}", text.body);
    }

    #[test]
    fn a_tie_with_one_compared_case_does_not_claim_a_margin() {
        crate::i18n::english_in_this_thread(false);
        let text = verdict_text(&Verdict { n_paired: 1, differ: 1, margin: 0., ..verdict(VerdictKind::Tie, 5.) }, &name, Category::All);
        assert!(!text.trust.contains("±") && text.chips.iter().all(|c| !c.text.contains("±")), "{} {:?}", text.trust, text.chips);
    }

    #[test]
    fn an_exact_tie_is_said_as_such_and_without_repeat() {
        crate::i18n::english_in_this_thread(false);
        let text = verdict_text(&Verdict { differ: 0, ..verdict(VerdictKind::Exact, 0.) }, &name, Category::Front);
        assert_eq!(text.head, "Empate exato.");
        assert!(text.body.contains("nos casos de front") && !text.body.contains("são iguais"), "{}", text.body);
        assert!(text.chips[0].text.starts_with("Diferença zero em 11 casos"));
        assert_eq!(text.repeat, None);
    }

    #[test]
    fn victory_only_with_win_and_goes_to_the_higher_mean() {
        crate::i18n::english_in_this_thread(false);
        let text = verdict_text(&verdict(VerdictKind::Win, -12.), &name, Category::All);
        assert!(text.win);
        assert_eq!(text.head, "Vitória do Beta.");
        assert_eq!(text.repeat, None, "vitória não convida a repetir");
        // A diferença grande sem `win` do servidor continua empate.
        assert!(!verdict_text(&verdict(VerdictKind::Tie, -30.), &name, Category::All).win);
        // Vitória por diferença menor que meio décimo chega com `diff` 0: continua vitória de quem está em `a`.
        let small = verdict_text(&Verdict { margin: 0., ..verdict(VerdictKind::Win, 0.) }, &name, Category::All);
        assert!(small.win && small.head == "Vitória do Alfa." && small.repeat.is_none(), "{small:?}");
    }

    #[test]
    fn without_comparison_there_is_no_score_sentence() {
        crate::i18n::english_in_this_thread(false);
        let text = verdict_text(&Verdict { kind: VerdictKind::None, a: "a".into(), b: "b".into(), ..Default::default() }, &name, Category::Back);
        assert_eq!(text.head, "Sem comparação ainda.");
        assert!(!text.win && text.chips.is_empty() && text.repeat.is_none());
        assert!(text.body.contains("nos casos de back"));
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
    fn the_board_is_recomputed_for_the_chosen_slice() {
        let ids = ["a".to_owned(), "b".to_owned()];
        let all = board(&detail(), &ids, Category::All);
        assert_eq!((all[0].execs, all[0].graded, all[0].mean), (3, 2, Some(95.)));
        assert_eq!((all[1].regressions, all[1].total), (3, 6.));
        let back = board(&detail(), &ids, Category::Back);
        assert_eq!((back[0].execs, back[0].graded, back[0].mean, back[0].week), (2, 1, Some(90.), None));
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
        assert_eq!(c1.gap, Gap::Ahead("b".into(), 100. - 33.3), "a média das três, com uma casa como o servidor");
        let all = board(&d, &ids, Category::All);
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
    fn cases_that_differ_come_first_and_ungraded_ones_are_marked() {
        let ids = ["a".to_owned(), "b".to_owned()];
        let rows = case_rows(&detail(), &ids, Category::All);
        let order: Vec<&str> = rows.iter().map(|r| r.info.case.as_str()).collect();
        assert_eq!(order, ["c3", "c2", "c1"]);
        assert_eq!(rows[0].gap, Gap::Ahead("a".into(), 30.));
        assert!(rows[0].suspect);
        assert!(rows[1].ungraded && rows[1].gap == Gap::NoCompare);
        assert_eq!(rows[2].gap, Gap::Equal);
        assert_eq!(case_rows(&detail(), &ids, Category::Front).len(), 1);
    }
}
