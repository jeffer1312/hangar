//! A comparação que está rodando, lida do servidor: quanto falta, o que cada agente faz agora, a tabela das tarefas e o
//! Parar com confirmação. Quem não conseguiu iniciar aparece com "Tentar de novo" e "Seguir sem ele". A interrompida
//! mostra o motivo e o Continuar, também com confirmação.
use super::*;
use super::duel::{ask_title, asks_count};
use super::new_run::span;
use super::result::{AGENT_WIDTH, Agent, Agents, POOR, all_cases, bench_card, cost_text, fill, pct, points, table_width, task_cell, task_head, tasks, usd, when_at};
use super::runs::ready;
use crate::api::bench::{Exec, ExecState, Paused, RunDetail, RunState, RunSummary};

/// "12 min" ou "1 h 05 min".
pub(super) fn elapsed(seconds: f64) -> String {
    let minutes = (seconds.max(0.) / 60.).floor() as u64;
    if minutes == 0 { tr("bench_elapsed_under_min") }
    else if minutes < 60 { tr("bench_elapsed_min").replace("{n}", &minutes.to_string()) }
    else { tr("bench_elapsed_hours").replace("{h}", &(minutes / 60).to_string()).replace("{m}", &format!("{:02}", minutes % 60)) }
}

/// Quanto falta: o tempo médio das que terminaram vezes o que resta, dividido por quem trabalha ao mesmo tempo. Sem
/// nenhuma pronta não há com o que medir.
pub(super) fn time_left(run: &RunSummary, detail: &RunDetail, now: f64) -> Option<f64> {
    let took: Vec<f64> = detail.execs.iter().filter(|e| e.state == ExecState::Done).filter_map(|e| e.agent_s).collect();
    if took.is_empty() || run.running.is_empty() { return None; }
    let mean = took.iter().sum::<f64>() / took.len() as f64;
    // As de quem saiu o servidor já tirou do total.
    let paused = |id: &str| run.paused.iter().any(|p| p.competitor == id);
    let held = detail.execs.iter().filter(|e| e.state == ExecState::Queue && paused(&e.competitor)).count() as f64;
    let queued = (f64::from(run.total.saturating_sub(run.done)) - run.running.len() as f64 - held).max(0.);
    let working: f64 = run.running.iter().map(|r| (mean - (now - r.since_ts.unwrap_or(now))).max(0.)).sum();
    Some((queued * mean + working) / run.running.len() as f64)
}

/// O gasto até aqui.
fn spent_text(run: &RunSummary) -> String { cost_text(run.cost_usd, run.cost_partial) }

/// O motivo como o servidor manda ("o programa não abriu"), em frase.
pub(super) fn paused_reason(paused: &Paused) -> String {
    let text = paused.reason.as_deref().map(str::trim).filter(|r| !r.is_empty()).map_or_else(|| tr("bench_paused_unknown"), crate::app::controls::capitalized);
    if text.ends_with(['.', '!', '?']) { text } else { format!("{text}.") }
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
pub(super) enum Cell { Queue, NotStarted, Working(f64), Ready(Option<f64>), Dropped, Missing }

/// Com repetições, a célula junta todas: alguma trabalhando ou na fila vale antes do pronto, e pronta mostra a média
/// das notas.
pub(super) fn cell(run: &RunSummary, detail: Option<&RunDetail>, case: &str, competitor: &str) -> Cell {
    if let Some(r) = run.running.iter().find(|r| r.case == case && r.competitor == competitor) { return Cell::Working(r.since_ts.unwrap_or(run.created_ts)); }
    let execs: Vec<&Exec> = detail.map(|d| d.execs.iter().filter(|e| e.case == case && e.competitor == competitor).collect()).unwrap_or_default();
    if let Some(exec) = execs.iter().find(|e| e.state == ExecState::Running) { return Cell::Working(exec.since_ts.unwrap_or(run.created_ts)); }
    if execs.iter().any(|e| e.state == ExecState::Queue) {
        if run.dropped.iter().any(|d| d == competitor) { return Cell::Missing; }
        // Quem está pausado parou na primeira que ainda não fez.
        let stuck = run.paused.iter().any(|p| p.competitor == competitor)
            && detail.and_then(|d| d.execs.iter().find(|e| e.competitor == competitor && e.state == ExecState::Queue)).is_some_and(|e| e.case == case);
        return if stuck { Cell::NotStarted } else { Cell::Queue };
    }
    let done: Vec<&&Exec> = execs.iter().filter(|e| e.state == ExecState::Done).collect();
    if done.is_empty() {
        return if execs.iter().any(|e| e.state == ExecState::Failed) { Cell::Dropped } else { Cell::Missing };
    }
    let grades: Vec<f64> = done.iter().filter_map(|e| e.pct).collect();
    Cell::Ready((!grades.is_empty()).then(|| grades.iter().sum::<f64>() / grades.len() as f64))
}

impl Hangar {
    pub(super) fn render_bench_live(&mut self, server: &str, run: &RunSummary, detail: Option<&RunDetail>, agents: &Agents, cx: &mut Context<Self>) -> AnyElement {
        let now = chrono::Utc::now().timestamp() as f64;
        let page = &self.settings_ui.bench;
        let busy = page.action.loading;
        let action_error = page.action.value.as_ref().and_then(|v| v.as_ref().err()).filter(|_| !busy).cloned();
        let duel = run.kind == Kind::Duel;
        let stopping = run.state == RunState::Stopping;
        let stop = self.bench_stop_button("bench-stop", run.run_id.clone(), run.kind, stopping, cx);
        let title = agents.0.iter().map(|a| a.name.clone()).collect::<Vec<_>>().join(" × ");
        // No duelo as páginas são às cegas e sem gasto nem prazo na tela: quem decide é o voto.
        let (suite, amount) = if duel { (String::new(), asks_count(run.cases as usize)) } else { (run.suite_name.clone(), tasks(run.cases)) };
        let meta = [suite, amount, tr("bench_live_started").replace("{quando}", &when_at(run.created_ts))].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ");
        let left = detail.filter(|_| !stopping).and_then(|d| time_left(run, d, now)).map(|s| fill("bench_live_left", &[("tempo", &span(s))]));
        let spent = match run.estimate_usd.filter(|estimate| *estimate >= 0.005) {
            Some(estimate) => fill("bench_live_spent_of", &[("gasto", &spent_text(run)), ("previsto", &usd(estimate))]),
            None => fill("bench_live_spent", &[("gasto", &spent_text(run))]),
        };
        let more = if duel { String::new() } else { left.into_iter().chain([spent]).map(|part| format!(" · {part}")).collect::<String>() };
        let pages = fill("bench_duel_pages_ready", &[("n", &run.done.to_string()), ("total", &run.total.to_string())]);
        let (made, aria) = if duel { (pages.clone(), pages) } else {
            (ready(run.done, run.total), tr("bench_pill_aria").replace("{feitas}", &run.done.to_string()).replace("{total}", &run.total.to_string()))
        };
        let progress = if run.total == 0 { 0. } else { run.done as f32 * 100. / run.total as f32 };
        let head = div().flex().flex_col().gap(px(18.))
            .child(div().flex().items_start().gap(px(16.))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(4.))
                    .child(div().text_size(px(21.)).font_weight(FontWeight::BOLD).text_color(theme::text()).whitespace_normal().child(title))
                    .child(div().text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(meta)))
                .child(stop))
            .child(div().flex().flex_col().gap(px(9.))
                .child(div().flex().flex_wrap().items_center().gap_x(px(12.)).text_size(px(13.)).text_color(theme::muted())
                    .child(div().flex_1().min_w(px(460.)).flex().flex_wrap()
                        .child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(14.)).text_color(theme::text()).child(made))
                        .child(div().whitespace_normal().child(more)))
                    .child(div().child(tr("bench_live_note"))))
                .child(gpui_kit::component::progress::Progress::new("bench-live-progress").value(progress).color(theme::accent())
                    .accessibility_label(aria)));
        let cards = agents.0.iter().filter(|agent| !run.dropped.contains(&agent.id)).enumerate().map(|(ix, agent)| self.bench_live_card(ix, server, run, detail, agent, now, cx)).collect::<Vec<_>>();
        div().flex().flex_col().gap(px(24.)).child(head)
            .children(run.error.clone().map(|e| settings_alert_banner(theme::Alert::Danger, e)))
            .children(action_error.map(|e| settings_alert_banner(theme::Alert::Danger, e)))
            .children(self.bench_paused_alerts(run, agents, cx))
            .child(div().flex().flex_col().gap(px(12.)).child(section(tr("bench_live_doing"), None)).child(div().flex().flex_wrap().items_stretch().gap(px(14.)).children(cards)))
            .child(self.bench_live_tasks(run, detail, agents, now, cx)).into_any_element()
    }

    /// O Parar, com confirmação; apertado, espera a rodada parar.
    pub(super) fn bench_stop_button(&self, id: &'static str, run_id: String, kind: Kind, stopping: bool, cx: &mut Context<Self>) -> Button {
        Button::new(id).danger().outline().icon(IconName::CircleStop).label(tr(if stopping { "bench_live_stopping_button" } else { "bench_stop" })).disabled(self.settings_ui.bench.action.loading || stopping)
            .on_click(cx.listener(move |this, _, window, cx| this.ask_bench_stop(run_id.clone(), kind, window, cx)))
    }

    /// Quem não conseguiu iniciar, com as duas saídas; vale também na interrompida, quando só sobraram pausados.
    pub(super) fn bench_paused_alerts(&self, run: &RunSummary, agents: &Agents, cx: &mut Context<Self>) -> Vec<Div> {
        let busy = self.settings_ui.bench.action.loading;
        // Sozinho não há com quem seguir.
        let others = run.competitors.len().saturating_sub(run.dropped.len()) > 1;
        let color = theme::danger_text();
        run.paused.iter().enumerate().map(|(ix, paused)| {
            let button = |verb: &'static str, primary: bool, cx: &mut Context<Self>| {
                let (run_id, who) = (run.run_id.clone(), paused.competitor.clone());
                Button::new(SharedString::from(format!("bench-paused-{verb}-{ix}"))).map(|b| if primary { b.primary() } else { b.outline() })
                    .label(tr(if primary { "bench_paused_retry" } else { "bench_paused_drop" })).disabled(busy)
                    .on_click(cx.listener(move |this, _, _, cx| this.bench_paused_action(run_id.clone(), who.clone(), verb, cx)))
            };
            div().w_full().flex().flex_wrap().items_center().gap(px(14.)).px(px(16.)).py(px(13.)).rounded(px(12.)).border_1().border_color(color.opacity(0.4)).bg(color.opacity(0.08))
                .child(chrome::small_icon(IconName::TriangleAlert, 18., color))
                .child(div().flex_1().min_w(px(260.)).flex().flex_col().gap(px(3.))
                    .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr("bench_paused_title").replace("{nome}", &agents.name(&paused.competitor))))
                    .child(div().text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(format!("{} {}", paused_reason(paused), run.kind.text("bench_paused_note", "bench_duel_paused_note", "bench_request_paused_note")))))
                .when(others, |el| el.child(button("drop", false, cx)))
                // Parada pelo teto, só o Continuar com teto novo a faz andar.
                .when(!run.capped, |el| el.child(button("retry", true, cx)))
        }).collect()
    }

    /// O que um agente está fazendo agora: a tarefa, a última mensagem dele e a conversa.
    fn bench_live_card(&self, ix: usize, server: &str, run: &RunSummary, detail: Option<&RunDetail>, agent: &Agent, now: f64, cx: &mut Context<Self>) -> Div {
        let paused = run.paused.iter().any(|p| p.competitor == agent.id);
        let working = run.running.iter().find(|r| r.competitor == agent.id);
        let waiting = detail.is_none_or(|d| d.execs.iter().any(|e| e.competitor == agent.id && e.state == ExecState::Queue));
        let duel = run.kind == Kind::Duel;
        let sub = match working {
            _ if paused => tr("bench_live_paused"),
            Some(r) if duel => ask_title(&r.case, detail.and_then(|d| d.cases.iter().find(|info| info.case == r.case)).map_or("", |info| info.title.as_str())),
            Some(r) => format!("{} · {}", r.case, tr("bench_live_since").replace("{tempo}", &elapsed(now - r.since_ts.unwrap_or(now)))),
            None if waiting => tr("bench_live_waiting"),
            None => tr("bench_live_finished"),
        };
        let session = working.and_then(|r| r.session.as_deref()).filter(|name| !name.is_empty());
        let said = session.and_then(|name| self.settings_ui.bench.session(server, name)).and_then(|s| s.last_reply.as_deref()).map(str::trim).filter(|text| !text.is_empty());
        let (label, text) = match (paused, working, said) {
            (true, ..) => (tr("bench_live_not_started"), tr("bench_live_paused_hint")),
            // O que o agente escreve contaria de quem é cada página antes do voto.
            (_, Some(_), _) if duel => (tr("bench_live_now"), tr("bench_duel_live_working")),
            (_, None, _) if duel => (tr("bench_live_now"), tr(if waiting { "bench_duel_live_waiting" } else { "bench_duel_live_finished" })),
            (_, Some(_), Some(said)) => (tr("bench_live_last"), said.split_whitespace().collect::<Vec<_>>().join(" ")),
            (_, Some(_), None) => (tr("bench_live_now"), tr(if session.is_some() { "bench_live_reading" } else { "bench_live_preparing" })),
            _ => (tr("bench_live_now"), tr(if waiting { "bench_live_waiting_hint" } else { "bench_live_finished_hint" })),
        };
        let who = agent.id.clone();
        let open = (!duel && (paused || working.is_some())).then(|| Button::new(SharedString::from(format!("bench-live-chat-{ix}"))).outline()
            .when(!paused, |b| b.icon(IconName::MessageCircle)).label(tr(if paused { "bench_live_see_error" } else { "bench_live_follow" })).disabled(!paused && session.is_none())
            .on_click(cx.listener(move |this, _, _, cx| this.open_bench_chat(who.clone(), cx))));
        div().flex_1().min_w(px(270.)).flex().flex_col().gap(px(12.)).p(px(16.)).rounded(px(14.)).border_1().border_color(theme::settings_card_border()).bg(theme::settings_card())
            .child(div().flex().items_center().gap(px(10.)).child(chrome::provider_glyph(&agent.harness, 30.))
                .child(div().flex_1().min_w_0().flex().flex_col()
                    .child(div().truncate().text_size(px(14.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(agent.name.clone()))
                    .child(div().truncate().text_size(px(12.5)).text_color(theme::muted()).child(sub)))
                .when(working.is_some() && !paused, |el| el.child(chrome::Spinner::new(SharedString::from(format!("bench-live-working-{ix}")), IconName::LoaderCircle, px(15.), theme::muted()))))
            .child(div().flex_1().min_h(px(82.)).flex().flex_col().gap(px(5.)).px(px(12.)).py(px(10.)).rounded(px(10.)).bg(theme::inset())
                .child(div().text_size(px(12.)).text_color(theme::faint()).child(label))
                .child(div().text_size(px(13.)).text_color(theme::body_text()).whitespace_normal().line_clamp(3).child(text)))
            .children(open.map(|button| div().flex().child(button)))
    }

    /// O aviso da que parou no meio: o motivo e o Continuar; parada pelo teto, o campo do teto novo.
    pub(super) fn render_bench_interrupted(&mut self, run: &RunSummary, agents: &Agents, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let cap = run.capped.then(|| self.bench_cap_input(run, window, cx));
        let page = &self.settings_ui.bench;
        let busy = page.action.loading;
        let action_error = page.action.value.as_ref().and_then(|v| v.as_ref().err()).filter(|_| !busy).cloned();
        let cap_error = page.cap_error.clone().filter(|_| cap.is_some());
        let (id, kind, spent) = (run.run_id.clone(), run.kind, run.cost_usd);
        let typed = cap.clone();
        // O teto é lido no clique: digitar no campo não redesenha a página.
        let resume = Button::new("bench-continue").primary().icon(IconName::Play).label(tr("bench_continue")).disabled(busy)
            .on_click(cx.listener(move |this, _, window, cx| match typed.as_ref().map(|input| parse_cap(&input.read(cx).value(), spent)) {
                Some(Err(error)) => {
                    this.settings_ui.bench.cap_error = Some(error);
                    cx.notify();
                }
                max => {
                    this.settings_ui.bench.cap_error = None;
                    this.ask_bench_continue(id.clone(), kind, max.and_then(Result::ok), window, cx);
                }
            }));
        let reason = run.error.clone().unwrap_or_else(|| if run.paused.is_empty() { kind.text("bench_interrupted_note", "bench_duel_halted_note", "bench_request_halted_note") } else { tr("bench_interrupted_paused") });
        let title = if kind == Kind::Request && run.state == RunState::Stopped { tr("bench_request_stopped") } else { kind.text("bench_interrupted_title", "bench_duel_halted", "bench_request_halted") };
        let paused = self.bench_paused_alerts(run, agents, cx);
        let field = cap.map(|input| div().flex().flex_col().gap(px(6.))
            .child(div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal()
                .child(tr("bench_cap_label").replace("{gasto}", &spent_text(run))))
            .child(div().w(px(160.)).child(Input::new(&input).aria_label(tr("bench_cap_label_short"))))
            .children(cap_error.map(|e| div().text_size(px(12.)).text_color(theme::danger_text()).child(e))));
        bench_card().p(px(20.)).gap(px(12.))
            .child(settings_alert_banner(theme::Alert::Warning, div().flex().flex_col().gap(px(4.)).whitespace_normal()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                .child(reason)))
            .children(paused)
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

    pub(super) fn bench_live_tasks(&self, run: &RunSummary, detail: Option<&RunDetail>, agents: &Agents, now: f64, cx: &mut Context<Self>) -> Div {
        let duel = run.kind == Kind::Duel;
        let part = div().flex().flex_col().gap(px(12.)).child(if duel { section(tr("bench_duel_asks"), None) } else { section(tr("bench_tab_cases"), Some(tr("bench_live_tasks_sub"))) });
        let Some(detail) = detail else {
            let run = &self.settings_ui.bench.run;
            let text = match &run.value { Some(Err(error)) if !run.loading => error.clone(), _ => tr("loading") };
            return part.child(div().text_size(px(13.)).text_color(theme::muted()).child(text));
        };
        let (waiting, moving): (Vec<_>, Vec<_>) = all_cases(detail).into_iter().map(|info| {
            let cells: Vec<Cell> = agents.0.iter().map(|agent| cell(run, Some(detail), &info.case, &agent.id)).collect();
            (info, cells)
        }).partition(|(_, cells)| cells.iter().all(|cell| matches!(cell, Cell::Queue | Cell::Missing)));
        let draw = |key: String, state: &Cell| {
            let (icon, text, color) = match state {
                Cell::Queue => (None, tr("bench_cell_queue"), theme::faint()),
                Cell::NotStarted => (None, tr("bench_cell_not_started"), theme::danger_text()),
                Cell::Working(since) => (Some(chrome::Spinner::new(SharedString::from(key), IconName::LoaderCircle, px(13.), theme::muted()).into_any_element()), if duel { tr("bench_duel_cell_working") } else { elapsed(now - since) }, theme::text()),
                Cell::Ready(Some(grade)) if *grade < POOR => (None, pct(*grade), theme::danger_text()),
                Cell::Ready(Some(grade)) => (Some(chrome::small_icon(IconName::Check, 14., theme::success_text()).into_any_element()), pct(*grade), theme::success_text()),
                Cell::Ready(None) if duel => (Some(chrome::small_icon(IconName::Check, 14., theme::muted()).into_any_element()), tr("bench_duel_cell_ready"), theme::muted()),
                Cell::Ready(None) => (None, tr("bench_cell_no_grade"), theme::muted()),
                Cell::Dropped => (None, tr(if duel { "bench_duel_cell_failed" } else { "bench_cell_ungraded" }), theme::warning_text()),
                Cell::Missing => (None, "—".to_owned(), theme::faint()),
            };
            div().w(px(AGENT_WIDTH)).flex_shrink_0().flex().items_center().gap(px(7.)).text_size(px(14.)).text_color(color).children(icon).child(text)
        };
        let row = |info: &crate::api::bench::CaseInfo, cells: &[Cell]| div().flex().items_center().gap(px(8.)).px(px(16.)).py(px(12.)).border_t_1().border_color(theme::border())
            .child(if duel { task_cell(&ask_title(&info.case, &info.title), "", None) } else { task_cell(&info.title, &info.case, info.category.as_deref()) })
            .children(cells.iter().enumerate().map(|(col, state)| draw(format!("bench-cell-{}-{col}", info.case), state)));
        let open = self.settings_ui.bench.waiting_open;
        let fold = (!waiting.is_empty()).then(|| fold_row("bench-waiting", tr("bench_live_queue").replace("{tasks}", &if duel { asks_count(waiting.len()) } else { tasks(waiting.len() as u32) }), None, open)
            .px(px(16.)).border_t_1().border_color(theme::border()).bg(theme::hover().opacity(0.4))
            .on_click(cx.listener(|this, _, _, cx| { this.settings_ui.bench.waiting_open = !this.settings_ui.bench.waiting_open; cx.notify(); })));
        part.child(bench_card().overflow_hidden().child(div().id("bench-live-tasks").overflow_x_scroll().child(div().min_w(table_width(agents)).flex().flex_col()
            .child(task_head(agents, 0.))
            .children(moving.iter().map(|(info, cells)| row(info, cells)))
            .children(fold)
            .when(open, |el| el.children(waiting.iter().map(|(info, cells)| row(info, cells)))))))
    }
}

#[cfg(test)]
mod tests {
    use super::{Cell, cell, elapsed, parse_cap, paused_reason, suggested_cap, time_left};
    use crate::api::bench::{Exec, ExecState, Paused, RunDetail, RunSummary, RunningExec};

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
    }

    /// Quem não conseguiu iniciar mostra isso na primeira tarefa que ainda não fez; quem saiu não fica "na espera".
    #[test]
    fn a_paused_agent_is_marked_on_its_first_waiting_task() {
        let exec = |case: &str, competitor: &str| Exec { case: case.into(), competitor: competitor.into(), state: ExecState::Queue, ..Default::default() };
        let detail = RunDetail { execs: vec![exec("c1", "a"), exec("c2", "a"), exec("c1", "b")], ..Default::default() };
        let run = RunSummary { paused: vec![Paused { competitor: "a".into(), ..Default::default() }], dropped: vec!["b".into()], ..Default::default() };
        let cells = [("c1", "a"), ("c2", "a"), ("c1", "b")].map(|(case, who)| cell(&run, Some(&detail), case, who));
        assert_eq!(cells, [Cell::NotStarted, Cell::Queue, Cell::Missing]);
    }

    #[test]
    fn the_time_left_leaves_out_who_is_not_running() {
        let exec = |competitor: &str, state, agent_s| Exec { competitor: competitor.into(), state, agent_s, ..Default::default() };
        let mut execs = vec![exec("a", ExecState::Done, Some(600.))];
        execs.extend((0..3).map(|_| exec("a", ExecState::Queue, None)).chain((0..4).map(|_| exec("p", ExecState::Queue, None))));
        let detail = RunDetail { execs, ..Default::default() };
        let working = |since: f64| RunningExec { competitor: "a".into(), since_ts: Some(since), ..Default::default() };
        let run = RunSummary { total: 10, done: 1, running: vec![working(900.), working(700.)], paused: vec![Paused { competitor: "p".into(), ..Default::default() }],
            dropped: vec!["fora".into()], ..Default::default() };
        // As da fila pela média das prontas, mais o que resta das que andam, em duas ao mesmo tempo.
        assert_eq!(time_left(&run, &detail, 1000.), Some(1300.));
        assert_eq!(time_left(&run, &RunDetail::default(), 1000.), None, "nenhuma pronta, nada com que medir");
    }

    #[test]
    fn the_pause_reason_reads_as_a_sentence() {
        crate::i18n::english_in_this_thread(false);
        let reason = |text: Option<&str>| paused_reason(&Paused { reason: text.map(Into::into), ..Default::default() });
        assert_eq!(reason(Some("o programa do agente não abriu nesta máquina")), "O programa do agente não abriu nesta máquina.");
        assert_eq!(reason(Some("Sem resposta.")), "Sem resposta.");
        assert_eq!(reason(None), crate::i18n::tr("bench_paused_unknown"));
    }

    /// Repetições: uma pronta e outra na fila é fila; todas prontas, a média.
    #[test]
    fn the_grid_cell_counts_every_repetition() {
        let exec = |state, pct: Option<f64>| Exec { case: "c1".into(), competitor: "a".into(), state, pct, cost_usd: Some(1.), ..Default::default() };
        let run = RunSummary::default();
        let waiting = RunDetail { execs: vec![exec(ExecState::Done, Some(100.)), exec(ExecState::Queue, None)], ..Default::default() };
        assert_eq!(cell(&run, Some(&waiting), "c1", "a"), Cell::Queue);
        let ready = RunDetail { execs: vec![exec(ExecState::Done, Some(100.)), exec(ExecState::Failed, None), exec(ExecState::Done, Some(50.))], ..Default::default() };
        assert_eq!(cell(&run, Some(&ready), "c1", "a"), Cell::Ready(Some(75.)));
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
