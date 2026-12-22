//! O andamento da rodada ativa, lido do servidor: progresso real, gasto até agora, a grade das execuções e o Parar com
//! confirmação. A interrompida mostra no Resultado o motivo e o Continuar, também com confirmação.
use super::*;
use super::result::{bench_card, card_head, chip, competitor_ids, pct, points, usd};
use crate::api::bench::{Exec, ExecState, RunDetail, RunState, RunSummary};

/// "12 min" ou "1 h 05 min".
pub(super) fn elapsed(seconds: f64) -> String {
    let minutes = (seconds.max(0.) / 60.).floor() as u64;
    if minutes == 0 { tr("bench_elapsed_under_min") }
    else if minutes < 60 { tr("bench_elapsed_min").replace("{n}", &minutes.to_string()) }
    else { tr("bench_elapsed_hours").replace("{h}", &(minutes / 60).to_string()).replace("{m}", &format!("{:02}", minutes % 60)) }
}

/// O teto sugerido para continuar a rodada parada pelo teto: metade a mais que o maior entre o teto e o gasto, em
/// múltiplos de US$ 5, sempre acima do gasto.
pub(super) fn suggested_cap(run: &RunSummary) -> f64 {
    let base = run.max_usd.unwrap_or(0.).max(run.cost_usd);
    ((base * 1.5 / 5.).ceil() * 5.).max(5.)
}

/// O teto digitado (`12,5`, `12.5`, `1.000` ou `US$ 12`); precisa passar do gasto, senão a rodada para de novo na hora.
pub(super) fn parse_cap(text: &str, spent: f64) -> Result<f64, String> {
    match cap_number(text) {
        Some(value) if value > spent => Ok(value),
        Some(_) => Err(tr("bench_cap_low").replace("{gasto}", &usd(spent))),
        None => Err(tr("bench_cap_invalid")),
    }
}

/// O valor em dólares, ou `None` quando ele não sai com certeza: letra, sinal, espaço no meio ou separador ambíguo.
/// Ponto seguido de três dígitos e de vírgula ou do fim separa milhar (`1.000`, `1.234,5`); a vírgula é decimal.
fn cap_number(text: &str) -> Option<f64> {
    let text = text.replace("US$", "");
    let text = text.trim();
    if text.is_empty() || !text.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ',')) { return None; }
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let (whole, fraction) = match text.split_once(',') {
        Some((whole, fraction)) if digits(fraction) => (whole, Some(fraction)),
        Some(_) => return None,
        None => (text, None),
    };
    let groups: Vec<&str> = whole.split('.').collect();
    let integer = if groups.len() == 1 {
        // "1,000" é mil em inglês e um em português.
        if fraction.is_some_and(|f| f.len() == 3) { return None; }
        groups[0].to_owned()
    } else if (1..=3).contains(&groups[0].len()) && groups.iter().all(|g| digits(g)) && groups[1..].iter().all(|g| g.len() == 3) {
        groups.concat()
    } else if groups.len() == 2 && fraction.is_none() && groups[1].len() != 3 && digits(groups[0]) && digits(groups[1]) {
        return format!("{}.{}", groups[0], groups[1]).parse().ok();
    } else {
        return None;
    };
    if !digits(&integer) { return None; }
    let number = match fraction { Some(fraction) => format!("{integer}.{fraction}"), None => integer };
    number.parse::<f64>().ok().filter(|value| value.is_finite())
}

/// O estado de uma execução na grade: o resumo da rodada diz quem está trabalhando agora, mais novo que a grade lida.
#[derive(Debug, PartialEq)]
pub(super) enum Cell { Queue, Working(f64), Ready(Option<f64>, Option<f64>), Dropped, Missing }

/// Com repetições, a célula junta todas: alguma trabalhando ou na fila vale antes do pronto, e pronta mostra a média
/// das notas e o custo somado.
pub(super) fn cell(run: &RunSummary, detail: Option<&RunDetail>, case: &str, competitor: &str) -> Cell {
    if let Some(r) = run.running.iter().find(|r| r.case == case && r.competitor == competitor) { return Cell::Working(r.since_ts.unwrap_or(run.created_ts)); }
    let execs: Vec<&Exec> = detail.map(|d| d.execs.iter().filter(|e| e.case == case && e.competitor == competitor).collect()).unwrap_or_default();
    if let Some(exec) = execs.iter().find(|e| e.state == ExecState::Running) { return Cell::Working(exec.since_ts.unwrap_or(run.created_ts)); }
    if execs.iter().any(|e| e.state == ExecState::Queue) { return Cell::Queue; }
    let done: Vec<&&Exec> = execs.iter().filter(|e| e.state == ExecState::Done).collect();
    if done.is_empty() {
        return if execs.iter().any(|e| e.state == ExecState::Failed) { Cell::Dropped } else { Cell::Missing };
    }
    let grades: Vec<f64> = done.iter().filter_map(|e| e.pct).collect();
    let costs: Vec<f64> = execs.iter().filter_map(|e| e.cost_usd).collect();
    let grade = (!grades.is_empty()).then(|| grades.iter().sum::<f64>() / grades.len() as f64);
    Cell::Ready(grade, (!costs.is_empty()).then(|| costs.iter().sum()))
}

impl Hangar {
    pub(super) fn render_bench_live(&mut self, run: &RunSummary, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let detail = self.bench_detail_for(&run.run_id).cloned();
        let now = chrono::Utc::now().timestamp() as f64;
        let finished = run.done + run.failed;
        let (pill, color) = match run.state {
            RunState::Stopping => (tr("bench_live_stopping"), theme::warning_text()),
            RunState::Interrupted => (tr("bench_live_interrupted"), theme::warning_text()),
            _ => (tr("bench_live_running"), theme::accent_text()),
        };
        let mut status = tr("bench_live_status").replace("{feitas}", &finished.to_string()).replace("{total}", &run.total.to_string())
            .replace("{tempo}", &elapsed(now - run.created_ts)).replace("{gasto}", &usd(run.cost_usd));
        if let Some(estimate) = run.estimate_usd.filter(|estimate| *estimate >= 0.005) { status.push(' '); status.push_str(&tr("bench_live_estimate").replace("{previsto}", &usd(estimate))); }
        let progress = if run.total == 0 { 0. } else { finished as f32 * 100. / run.total as f32 };
        let note = tr(if run.state == RunState::Interrupted { "bench_live_interrupted_note" } else { "bench_live_note" });
        let summary = detail.as_ref().filter(|d| !d.summary.competitors.is_empty()).map_or(run, |d| &d.summary);
        let mut chips = Vec::new();
        if let Some(v) = detail.as_ref().and_then(|d| d.verdict.all.as_ref()).filter(|v| v.n_paired > 0) {
            chips.push(chip(tr("bench_live_partial").replace("{n}", &v.n_paired.to_string()).replace("{a}", &summary.competitor_name(&v.a))
                .replace("{nota_a}", &pct(v.mean_a)).replace("{b}", &summary.competitor_name(&v.b)).replace("{nota_b}", &pct(v.mean_b)), IconName::Dices, false));
        }
        if run.failed > 0 {
            let key = if run.failed == 1 { "bench_live_failed_one" } else { "bench_live_failed_many" };
            chips.push(chip(tr(key).replace("{n}", &run.failed.to_string()), IconName::TriangleAlert, true));
        }
        let page = &self.settings_ui.bench;
        let busy = page.action.loading;
        let action_error = page.action.value.as_ref().and_then(|v| v.as_ref().err()).filter(|_| !busy).cloned();
        let id = run.run_id.clone();
        let stop = Button::new("bench-stop").danger().small().icon(IconName::CircleStop).label(tr("bench_stop")).disabled(busy)
            .on_click(cx.listener(move |this, _, window, cx| this.ask_bench_stop(id.clone(), window, cx)));
        let actions = div().flex().items_center().gap(px(8.)).map(|el| match run.state {
            RunState::Stopping => el.child(Button::new("bench-stopping").small().disabled(true).label(tr("bench_live_stopping_button"))),
            _ => el.child(stop),
        });
        let top = bench_card().p(px(20.)).gap(px(12.))
            .child(div().flex().items_start().gap(px(14.))
                .child(div().flex_shrink_0().mt(px(1.)).flex().items_center().gap(px(6.)).px(px(10.)).py(px(4.)).rounded_full().border_1()
                    .border_color(color.opacity(0.5)).bg(color.opacity(0.1)).text_size(px(11.)).font_weight(FontWeight::BOLD).text_color(color)
                    .when(run.state == RunState::Running, |el| el.child(div().size(px(6.)).rounded_full().bg(color)))
                    .child(pill))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(10.))
                    .child(div().text_size(px(14.)).text_color(theme::text()).whitespace_normal().child(status))
                    .child(gpui_kit::component::progress::Progress::new("bench-live-progress").value(progress).color(color)
                        .accessibility_label(tr("bench_pill_aria").replace("{feitas}", &finished.to_string()).replace("{total}", &run.total.to_string())))
                    .child(div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(note))))
            .when(!chips.is_empty(), |el| el.child(div().flex().flex_wrap().gap(px(8.)).children(chips)))
            .children(run.error.clone().map(|e| settings_alert_banner(theme::Alert::Danger, e)))
            .children(action_error.map(|e| settings_alert_banner(theme::Alert::Danger, e)))
            .child(actions);
        let grid = self.bench_live_grid(run, detail.as_ref(), cx);
        div().flex().flex_col().gap(px(16.)).child(top).child(grid).into_any_element()
    }

    /// O aviso da rodada interrompida no Resultado: o motivo e o Continuar; parada pelo teto, o campo do teto novo.
    pub(super) fn render_bench_interrupted(&mut self, run: &RunSummary, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let cap = run.capped.then(|| self.bench_cap_input(run, window, cx));
        let page = &self.settings_ui.bench;
        let busy = page.action.loading;
        let action_error = page.action.value.as_ref().and_then(|v| v.as_ref().err()).filter(|_| !busy).cloned();
        let cap_error = page.cap_error.clone().filter(|_| cap.is_some());
        let (id, spent) = (run.run_id.clone(), run.cost_usd);
        let typed = cap.clone();
        // O teto é lido no clique: digitar no campo não redesenha a página.
        let resume = Button::new("bench-continue").primary().small().icon(IconName::Play).label(tr("bench_continue")).disabled(busy)
            .on_click(cx.listener(move |this, _, window, cx| match typed.as_ref().map(|input| parse_cap(&input.read(cx).value(), spent)) {
                Some(Err(error)) => {
                    this.settings_ui.bench.cap_error = Some(error);
                    cx.notify();
                }
                max => {
                    this.settings_ui.bench.cap_error = None;
                    this.ask_bench_continue(id.clone(), max.and_then(Result::ok), window, cx);
                }
            }));
        let reason = run.error.clone().unwrap_or_else(|| tr("bench_live_interrupted_note"));
        let field = cap.map(|input| div().flex().flex_col().gap(px(6.))
            .child(div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal()
                .child(tr("bench_cap_label").replace("{gasto}", &usd(run.cost_usd))))
            .child(div().w(px(160.)).child(Input::new(&input).small().aria_label(tr("bench_cap_label_short"))))
            .children(cap_error.map(|e| div().text_size(px(12.)).text_color(theme::danger_text()).child(e))));
        bench_card().p(px(20.)).gap(px(12.))
            .child(settings_alert_banner(theme::Alert::Warning, div().flex().flex_col().gap(px(4.)).whitespace_normal()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(tr("bench_interrupted_title")))
                .child(reason)))
            .children(field)
            .children(action_error.map(|e| settings_alert_banner(theme::Alert::Danger, e)))
            .child(div().flex().items_center().gap(px(8.)).child(resume))
    }

    /// O campo do teto novo, criado no primeiro desenho e preenchido com o sugerido a cada rodada mostrada.
    fn bench_cap_input(&mut self, run: &RunSummary, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        let page = &mut self.settings_ui.bench;
        let input = match &page.cap_input {
            Some(input) => input.clone(),
            None => {
                let input = cx.new(|cx| InputState::new(window, cx));
                page.cap_input = Some(input.clone());
                input
            }
        };
        if page.cap_for.as_deref() != Some(run.run_id.as_str()) {
            (page.cap_for, page.cap_error) = (Some(run.run_id.clone()), None);
            let text = points(suggested_cap(run));
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
        input
    }

    fn bench_live_grid(&self, run: &RunSummary, detail: Option<&RunDetail>, cx: &mut Context<Self>) -> Div {
        let card = bench_card().child(card_head(tr("bench_live_execs"), Some(tr("bench_live_execs_sub"))));
        let Some(detail) = detail else {
            let text = match &self.settings_ui.bench.run.value {
                Some(Err(error)) if !self.settings_ui.bench.run.loading => error.clone(),
                _ => tr("loading"),
            };
            return card.child(div().px(px(20.)).pb(px(16.)).text_size(px(13.)).text_color(theme::muted()).child(text));
        };
        let ids = competitor_ids(detail, run);
        let summary = if detail.summary.competitors.is_empty() { run } else { &detail.summary };
        let mut cases: Vec<(String, Option<String>)> = detail.cases.iter().map(|c| (c.case.clone(), c.category.clone())).collect();
        for exec in &detail.execs {
            if !cases.iter().any(|(c, _)| c == &exec.case) { cases.push((exec.case.clone(), None)); }
        }
        let now = chrono::Utc::now().timestamp() as f64;
        let server = self.active_key();
        // A conversa abre pelo mesmo caminho do detalhe; sessão que a lista do app não tem fica sem o botão.
        let watch = |case: &str, competitor: &str, ix: usize| working_session(run, case, competitor)
            .filter(|name| self.target_session(&crate::app::sidebar::Target::new(&server, name)).is_some())
            .map(|name| {
                let name = name.to_owned();
                Button::new(SharedString::from(format!("bench-live-see-{ix}"))).ghost().size(px(22.))
                    .icon(chrome::small_icon(IconName::SquareTerminal, 13., theme::muted()))
                    .accessibility_label(tr("bench_live_see_session")).tooltip(tr("bench_live_see_session"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let target = crate::app::sidebar::Target::new(&this.active_key(), &name);
                        this.close_settings(window, cx);
                        this.open_target(&target, window, cx);
                    }))
            });
        let draw = |state: Cell| {
            let (icon, text, color) = match state {
                Cell::Queue => (None, tr("bench_cell_queue"), theme::faint()),
                Cell::Working(since) => (Some(IconName::LoaderCircle), tr("bench_cell_working").replace("{tempo}", &elapsed(now - since)), theme::accent_text()),
                Cell::Ready(grade, cost) => (Some(IconName::Check),
                    [grade.map(pct), cost.map(usd)].into_iter().flatten().collect::<Vec<_>>().join(" · "), theme::success_text()),
                Cell::Dropped => (Some(IconName::CircleAlert), tr("bench_cell_dropped"), theme::danger_text()),
                Cell::Missing => (None, "—".to_owned(), theme::faint()),
            };
            div().w(px(200.)).flex_shrink_0().flex().items_center().gap(px(6.)).text_size(px(12.5)).text_color(color)
                .children(icon.map(|i| chrome::small_icon(i, 13., color))).child(text)
        };
        let header = div().flex().items_center().gap(px(8.)).px(px(20.)).py(px(8.)).border_b_1().border_color(theme::border()).text_size(px(11.5)).text_color(theme::faint())
            .child(div().flex_1().min_w(px(160.)).child(tr("bench_cases_case")))
            .children(ids.iter().map(|id| div().w(px(200.)).flex_shrink_0().truncate().child(summary.competitor_name(id))));
        let rows = cases.into_iter().enumerate().map(|(row, (case, category))| div().flex().items_center().gap(px(8.)).px(px(20.)).py(px(9.)).border_b_1().border_color(theme::border())
            .child(div().flex_1().min_w(px(160.)).flex().items_center().gap(px(8.)).text_size(px(12.5))
                .child(div().font_family(theme::MONO).text_color(theme::text()).child(case.clone()))
                .children(super::result::category_tag(category.as_deref())))
            .children(ids.iter().enumerate().map(|(col, id)| draw(cell(run, Some(detail), &case, id)).children(watch(&case, id, row * ids.len() + col))))).collect::<Vec<_>>();
        card.child(div().id("bench-live-grid").overflow_x_scroll().child(div().min_w(px(180. + 208. * ids.len() as f32)).child(header).children(rows)))
    }
}

/// A sessão de quem está trabalhando no caso agora, pelo resumo da rodada.
pub(super) fn working_session<'a>(run: &'a RunSummary, case: &str, competitor: &str) -> Option<&'a str> {
    run.running.iter().find(|r| r.case == case && r.competitor == competitor)?.session.as_deref().filter(|name| !name.is_empty())
}

#[cfg(test)]
mod tests {
    use super::{Cell, cell, elapsed, parse_cap, suggested_cap, working_session};
    use crate::api::bench::{Exec, ExecState, RunDetail, RunSummary, RunningExec};

    #[test]
    fn the_grid_cell_prefers_who_the_summary_says_is_working() {
        let exec = |state| Exec { case: "c1".into(), competitor: "a".into(), state, pct: Some(50.), ..Default::default() };
        let detail = RunDetail { execs: vec![exec(ExecState::Queue)], ..Default::default() };
        let mut run = RunSummary::default();
        assert_eq!(cell(&run, Some(&detail), "c1", "a"), Cell::Queue);
        run.running = vec![RunningExec { case: "c1".into(), competitor: "a".into(), since_ts: Some(10.), ..Default::default() }];
        assert_eq!(cell(&run, Some(&detail), "c1", "a"), Cell::Working(10.));
        let done = RunDetail { execs: vec![exec(ExecState::Failed)], ..Default::default() };
        assert_eq!(cell(&RunSummary::default(), Some(&done), "c1", "a"), Cell::Dropped);
        assert_eq!(cell(&RunSummary::default(), None, "c1", "a"), Cell::Missing);
        run.running[0].session = Some("bench-r1-c1-a".into());
        assert_eq!((working_session(&run, "c1", "a"), working_session(&run, "c1", "b")), (Some("bench-r1-c1-a"), None));
    }

    /// Repetições: uma pronta e outra na fila é fila; todas prontas, a média e o custo somado.
    #[test]
    fn the_grid_cell_counts_every_repetition() {
        let exec = |state, pct: Option<f64>| Exec { case: "c1".into(), competitor: "a".into(), state, pct, cost_usd: Some(1.), ..Default::default() };
        let run = RunSummary::default();
        let waiting = RunDetail { execs: vec![exec(ExecState::Done, Some(100.)), exec(ExecState::Queue, None)], ..Default::default() };
        assert_eq!(cell(&run, Some(&waiting), "c1", "a"), Cell::Queue);
        let ready = RunDetail { execs: vec![exec(ExecState::Done, Some(100.)), exec(ExecState::Failed, None), exec(ExecState::Done, Some(50.))], ..Default::default() };
        assert_eq!(cell(&run, Some(&ready), "c1", "a"), Cell::Ready(Some(75.), Some(3.)));
    }

    #[test]
    fn the_new_cap_is_suggested_above_the_spend_and_must_pass_it() {
        crate::i18n::english_in_this_thread(false);
        let run = |max: Option<f64>, cost: f64| RunSummary { max_usd: max, cost_usd: cost, ..Default::default() };
        assert_eq!(suggested_cap(&run(Some(10.), 10.4)), 20.);
        assert_eq!(suggested_cap(&run(Some(1e-6), 0.02)), 5.);
        assert_eq!(suggested_cap(&run(None, 31.)), 50.);
        assert_eq!(parse_cap("12,5", 10.), Ok(12.5));
        assert_eq!(parse_cap("US$ 20", 10.), Ok(20.));
        assert!(parse_cap("8", 10.).unwrap_err().contains("10,00"), "abaixo do gasto, o motivo cita o gasto");
        assert!(parse_cap("", 10.).is_err() && parse_cap("abc", 10.).is_err());
    }

    /// Só dígitos, separadores, espaço e `US$`; ponto com três dígitos e depois vírgula ou fim separa milhar, e o que
    /// pode ser lido de dois jeitos é recusado, sem virar outro teto.
    #[test]
    fn the_typed_cap_refuses_letters_signs_and_ambiguous_separators() {
        crate::i18n::english_in_this_thread(false);
        let invalid = Err(crate::i18n::tr("bench_cap_invalid"));
        assert_eq!(parse_cap("1.000", 10.), Ok(1000.));
        assert_eq!(parse_cap("1.234,5", 10.), Ok(1234.5));
        assert_eq!(parse_cap("1.234.567,25", 10.), Ok(1_234_567.25));
        assert_eq!(parse_cap("12.5", 10.), Ok(12.5));
        assert_eq!(parse_cap("12.50", 10.), Ok(12.5));
        assert_eq!(parse_cap(" 20 US$ ", 10.), Ok(20.));
        for typed in ["abc12", "12abc", "1e3", "-20", "+20", "€20", "1 000", "1,000", "1.5,3", "12,5,1", "1.2.3", "1234.567", ".5", "5.", "US$"] {
            assert_eq!(parse_cap(typed, 10.), invalid, "{typed}");
        }
    }

    #[test]
    fn elapsed_time_reads_in_minutes_then_hours() {
        crate::i18n::english_in_this_thread(false);
        assert_eq!(elapsed(125.), "2 min");
        assert_eq!(elapsed(20.), "menos de 1 min");
        assert_eq!(elapsed(3900.), "1 h 05 min");
    }
}
