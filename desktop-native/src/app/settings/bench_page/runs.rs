//! Aba Comparações: as que já rodaram, a mais nova em cima, com quem ganhou numa linha; clicar abre a rodando ou o
//! resultado.
use super::*;
use super::result::{Agents, HALF, bench_card, cheaper, fill, pct, points, tasks};
use crate::api::bench::{RunState, VerdictKind};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Tone { Live, Good, Quiet, Warn }

/// Como a comparação terminou, na linha dela.
#[derive(Debug, PartialEq)]
pub(super) struct Outcome { pub pill: String, pub tone: Tone, pub line: String }

/// "1 de 36 pronta" ou "12 de 36 prontas".
pub(super) fn ready(done: u32, total: u32) -> String {
    fill(if done == 1 { "bench_ready_one" } else { "bench_ready_many" }, &[("feitas", &done.to_string()), ("total", &total.to_string())])
}

pub(super) fn outcome(run: &RunSummary, agents: &Agents) -> Outcome {
    let progress = ready(run.done, run.total);
    let make = |pill: String, tone: Tone, line: String| Outcome { pill, tone, line };
    match run.state {
        RunState::Running => return make(tr("bench_state_running"), Tone::Live, progress),
        RunState::Stopping => return make(tr("bench_state_stopping"), Tone::Live, progress),
        RunState::Interrupted => return make(tr("bench_state_interrupted"), Tone::Warn, progress),
        RunState::Stopped => return make(tr("bench_state_stopped"), Tone::Quiet, progress),
        _ => {}
    }
    if run.competitors.len() == 1 {
        return make(run.competitors[0].mean_pct.map_or_else(|| tr("bench_cell_no_grade"), pct), Tone::Quiet, tr("bench_line_alone"));
    }
    let Some(v) = run.verdict.as_ref().filter(|v| v.kind != VerdictKind::None) else {
        return make(tr("bench_line_none"), Tone::Quiet, String::new());
    };
    let win = v.kind == VerdictKind::Win;
    let grades = tr("bench_cases_and").replace("{a}", &pct(v.mean_a)).replace("{b}", &pct(v.mean_b));
    let cost = cheaper(v).filter(|(_, ratio)| *ratio <= 0.8).map(|(a, ratio)| {
        let name = agents.name(if a { &v.a } else { &v.b });
        if HALF.contains(&ratio) { fill("bench_line_half", &[("nome", &name)]) } else { fill("bench_line_less", &[("nome", &name), ("n", &points(((1. - ratio) * 100.).round()))]) }
    });
    let tail = cost.or_else(|| (v.kind == VerdictKind::Tie).then(|| tr("bench_line_luck")));
    let line = [Some(grades), tail].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let winner = agents.name(if v.diff < 0. { &v.b } else { &v.a });
    make(if win { fill("bench_line_win", &[("nome", &winner)]) } else { tr("bench_line_tie") }, if win { Tone::Good } else { Tone::Quiet }, line)
}

/// Hoje ou dia e mês, e a hora embaixo.
fn day_and_time(ts: f64) -> (String, String) {
    let Some(at) = chrono::DateTime::from_timestamp(ts as i64, 0).filter(|_| ts > 0.).map(|at| at.with_timezone(&chrono::Local)) else { return ("—".into(), String::new()) };
    let day = if at.date_naive() == chrono::Local::now().date_naive() { tr("bench_today") } else { at.format("%d/%m").to_string() };
    (day, at.format("%H:%M").to_string())
}

/// O painel que acompanha a página: ao lado do corpo ou por cima dele.
pub(super) enum Side { None, Beside(AnyElement), Over(AnyElement) }

impl Hangar {
    pub(super) fn render_bench_runs(&mut self, server: &str, window: &mut Window, cx: &mut Context<Self>) -> (AnyElement, Side) {
        enum Plan { Loading, Failed(String), Empty, List, Live(RunSummary), Done(RunSummary) }
        let plan = match self.settings_ui.bench.shown(server) {
            Shown::Loading => Plan::Loading,
            Shown::Failed(error) => Plan::Failed(error),
            Shown::Empty => Plan::Empty,
            Shown::List => Plan::List,
            Shown::Live(run) => Plan::Live(run.clone()),
            Shown::Done(run) => Plan::Done(run.clone()),
        };
        let top = div().mt(px(20.)).flex().flex_col().gap(px(16.));
        let loading = || div().text_size(px(13.)).text_color(theme::muted()).child(tr("loading"));
        match plan {
            Plan::Loading => (top.child(loading()).into_any_element(), Side::None),
            Plan::Failed(error) => (top.child(settings_alert_banner(theme::Alert::Danger, error)).child(div().flex().child(self.bench_retry("bench-retry-overview", cx))).into_any_element(), Side::None),
            Plan::Empty => (top.child(self.bench_runs_empty(cx)).into_any_element(), Side::None),
            Plan::List => (top.child(self.bench_runs_list(server, cx)).into_any_element(), Side::None),
            Plan::Live(run) => {
                self.ensure_bench_run(&run.run_id, cx);
                let detail = self.bench_detail_for(&run.run_id).cloned();
                let agents = Agents::of(&run, detail.as_ref());
                let back = self.bench_back(cx);
                let live = self.render_bench_live(server, &run, detail.as_ref(), &agents, cx);
                let chat = self.render_bench_chat(&run, detail.as_ref(), &agents, window, cx);
                (top.child(back).child(live).into_any_element(), chat.map_or(Side::None, Side::Over))
            }
            Plan::Done(run) => {
                self.ensure_bench_run(&run.run_id, cx);
                let detail = self.bench_detail_for(&run.run_id).cloned();
                let agents = Agents::of(&run, detail.as_ref());
                let back = self.bench_back(cx);
                let stuck = (run.state == RunState::Interrupted).then(|| self.render_bench_interrupted(&run, &agents, window, cx));
                let page = &self.settings_ui.bench;
                let body = match (&detail, &page.run.value) {
                    (Some(detail), _) => self.render_bench_done(&run, detail, &agents, window, cx),
                    (None, Some(Err(error))) if !page.run.loading => div().flex().flex_col().gap(px(10.)).child(settings_alert_banner(theme::Alert::Danger, error.clone()))
                        .child(div().flex().child(self.bench_retry("bench-retry-run", cx))).into_any_element(),
                    _ => loading().into_any_element(),
                };
                let aside = detail.as_ref().and_then(|detail| {
                    let case = self.settings_ui.bench.open_case.clone()?;
                    Some(self.render_bench_case(&run, detail, &agents, &case, window, cx))
                });
                (top.child(back).children(stuck).child(body).into_any_element(), aside.map_or(Side::None, Side::Beside))
            }
        }
    }

    fn bench_back(&self, cx: &mut Context<Self>) -> Div {
        div().flex().child(Press::new("bench-back").flex().items_center().gap(px(5.)).text_size(px(13.)).text_color(theme::muted()).cursor_pointer()
            .hover(|s| s.text_color(theme::text())).focus_visible(|s| s.text_color(theme::text()))
            .child(chrome::small_icon(IconName::ChevronLeft, 15., theme::muted())).child(tr("bench_back"))
            .on_click(cx.listener(|this, _, _, cx| { this.settings_ui.bench.open(None); cx.notify(); })))
    }

    fn bench_new_button(&self, cx: &mut Context<Self>) -> Button {
        Button::new("bench-runs-new").primary().icon(IconName::Plus).label(tr("bench_tab_new"))
            .on_click(cx.listener(|this, _, _, cx| { this.settings_ui.bench.tab = Tab::NewRun; cx.notify(); }))
    }

    fn bench_runs_empty(&self, cx: &mut Context<Self>) -> Div {
        bench_card().items_center().px(px(32.)).py(px(40.)).gap(px(14.))
            .child(Page::Bench.seal(56.))
            .child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr("bench_empty_title")))
            .child(div().max_w(px(560.)).text_size(px(13.5)).text_color(theme::muted()).text_center().whitespace_normal().child(tr("bench_empty_body")))
            .child(self.bench_new_button(cx))
    }

    fn bench_runs_list(&self, server: &str, cx: &mut Context<Self>) -> Div {
        let page = &self.settings_ui.bench;
        // O duelo e o pedido que andam têm a aba deles.
        let active = page.live.get(server).filter(|run| Kind::of(run) == Kind::Run);
        let runs = page.overview.ok().map(|o| o.runs.as_slice()).unwrap_or_default();
        // A que anda vem do evento, mais novo que a lista lida.
        let rows = active.into_iter().chain(runs.iter().filter(|r| active.is_none_or(|a| a.run_id != r.run_id)));
        let list = rows.enumerate().map(|(ix, run)| {
            let agents = Agents::of(run, None);
            let out = outcome(run, &agents);
            let (day, time) = day_and_time(run.created_ts);
            let color = match out.tone { Tone::Live => theme::accent_text(), Tone::Good => theme::success_text(), Tone::Quiet => theme::text(), Tone::Warn => theme::warning_text() };
            let names = agents.0.iter().map(|agent| div().flex().items_center().gap(px(8.)).min_w_0()
                .child(chrome::provider_glyph(&agent.harness, 22.)).child(div().min_w_0().truncate().text_size(px(13.5)).text_color(theme::text()).child(agent.name.clone())));
            let id = run.run_id.clone();
            let aria = format!("{day} {time}, {}, {}", agents.0.iter().map(|a| a.name.clone()).collect::<Vec<_>>().join(", "), out.pill);
            Press::new(SharedString::from(format!("bench-run-{ix}"))).accessibility_label(aria).w_full().flex().items_center().gap(px(16.)).px(px(18.)).py(px(13.))
                .when(ix > 0, |el| el.border_t_1().border_color(theme::border())).cursor_pointer()
                .hover(|s| s.bg(theme::hover())).focus_visible(|s| s.bg(theme::hover()))
                .child(div().w(px(90.)).flex_shrink_0().flex().flex_col().gap(px(2.))
                    .child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(day))
                    .child(div().text_size(px(12.5)).text_color(theme::muted()).child(time)))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(5.)).children(names))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                    .child(div().truncate().text_size(px(13.5)).text_color(theme::text()).child(run.suite_name.clone()))
                    .child(div().text_size(px(12.5)).text_color(theme::muted()).child(tasks(run.cases))))
                .child(div().w(px(330.)).flex_shrink_0().flex().flex_col().items_start().gap(px(4.))
                    .child(div().px(px(9.)).py(px(3.)).rounded(px(7.)).bg(color.opacity(0.14)).text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(color).child(out.pill))
                    .when(!out.line.is_empty(), |el| el.child(div().w_full().whitespace_normal().text_size(px(12.5)).text_color(theme::muted()).child(out.line))))
                .child(chrome::small_icon(IconName::ChevronRight, 15., theme::faint()))
                .on_click(cx.listener(move |this, _, _, cx| { this.settings_ui.bench.open(Some(id.clone())); cx.notify(); }))
        }).collect::<Vec<_>>();
        div().flex().flex_col().gap(px(14.))
            .child(div().flex().items_end().gap(px(12.)).child(section(tr("bench_runs_title"), Some(tr("bench_runs_sub"))).flex_1()).child(self.bench_new_button(cx)))
            .child(bench_card().overflow_hidden().children(list))
    }
}

#[cfg(test)]
mod tests {
    use super::{Tone, outcome};
    use super::super::result::Agents;
    use crate::api::bench::{Competitor, RunState, RunSummary, Verdict, VerdictKind};

    fn run(state: RunState, verdict: Option<Verdict>) -> RunSummary {
        let competitor = |id: &str, name: &str| Competitor { id: id.into(), name: name.into(), mean_pct: Some(70.3), ..Default::default() };
        RunSummary { state, verdict, total: 36, done: 1, competitors: vec![competitor("a", "Claude Code · Opus 5.5"), competitor("b", "Codex · GPT 6.2 Sol")], ..Default::default() }
    }

    fn line(run: &RunSummary) -> (String, Tone, String) {
        crate::i18n::english_in_this_thread(false);
        let out = outcome(run, &Agents::of(run, None));
        (out.pill, out.tone, out.line)
    }

    #[test]
    fn each_line_says_how_the_comparison_ended() {
        let tie = Verdict { kind: VerdictKind::Tie, a: "a".into(), b: "b".into(), mean_a: 95.3, mean_b: 93.1, diff: 2.2, n_paired: 12, total_a: 12, total_b: 12, ..Default::default() };
        assert_eq!(line(&run(RunState::Running, None)), ("Rodando".into(), Tone::Live, "1 de 36 pronta".into()));
        assert_eq!(line(&run(RunState::Done, Some(tie.clone()))), ("Empate".into(), Tone::Quiet, "95,3% e 93,1% · pode ser sorte".into()));
        let cheap = Verdict { cost_a: Some(24.), cost_b: Some(12.), ..tie.clone() };
        assert_eq!(line(&run(RunState::Done, Some(cheap))).2, "95,3% e 93,1% · GPT 6.2 Sol custou metade");
        let win = Verdict { kind: VerdictKind::Win, ..tie };
        assert_eq!(line(&run(RunState::Done, Some(win))), ("Opus 5.5 foi melhor".into(), Tone::Good, "95,3% e 93,1%".into()));
        let mut alone = run(RunState::Done, None);
        alone.competitors.pop();
        assert_eq!(line(&alone), ("70,3%".into(), Tone::Quiet, "rodou sozinho, sem comparação".into()));
    }
}
