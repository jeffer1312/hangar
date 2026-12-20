//! O detalhe de um caso ao lado da tabela: um competidor por vez, com os testes que falharam, o que ele mudou, a
//! resposta final e o caminho para a conversa.
use super::*;
use super::super::page_kit::{seg, seg_option};
use super::result::{category_tag, competitor_ids, minutes, mtok, pct, usd};
use super::new_run::Prefill;
use crate::api::bench::{CaseInfo, Exec, ExecDetail, ExecState, RunDetail, RunSummary};

const ASIDE_WIDTH: f32 = 460.;
const FILES_SHOWN: usize = 6;
/// Acima disto o diff fica para a conversa: desenhar milhares de linhas trava o painel.
const DIFF_LINES: usize = 400;

#[derive(Debug, PartialEq)]
pub(super) enum DiffLine { File, Added, Removed, Hunk, Plain }

pub(super) fn diff_kind(line: &str) -> DiffLine {
    if line.starts_with("+++") || line.starts_with("---") || line.starts_with("diff ") { DiffLine::File }
    else if line.starts_with('+') { DiffLine::Added }
    else if line.starts_with('-') { DiffLine::Removed }
    else if line.starts_with("@@") { DiffLine::Hunk }
    else { DiffLine::Plain }
}

fn section(text: String) -> Div {
    div().mt(px(18.)).mb(px(8.)).text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::muted()).child(text)
}

fn tile(value: String, label: String) -> Div {
    div().flex_1().min_w(px(90.)).flex().flex_col().gap(px(2.)).p(px(10.)).rounded(px(10.)).border_1().border_color(theme::border())
        .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(value))
        .child(div().text_size(px(11.5)).text_color(theme::faint()).child(label))
}

impl Hangar {
    pub(super) fn render_bench_case(&mut self, run: &RunSummary, detail: &RunDetail, case: &str, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let ids = competitor_ids(detail, run);
        let summary = if detail.summary.competitors.is_empty() { run } else { &detail.summary };
        let info = detail.cases.iter().find(|c| c.case == case).cloned().unwrap_or_else(|| CaseInfo { case: case.to_owned(), ..Default::default() });
        let competitor = self.settings_ui.bench.open_competitor.clone().filter(|c| ids.contains(c)).or_else(|| ids.first().cloned());
        let exec = competitor.as_ref().and_then(|c| detail.execs.iter().find(|e| e.case == case && &e.competitor == c)).cloned();
        if let Some(exec) = &exec && self.settings_ui.bench.exec_for.as_ref() != Some(&(run.run_id.clone(), exec.exec_id.clone())) {
            self.load_bench_exec(run.run_id.clone(), exec.exec_id.clone(), cx);
        }
        let tabs = seg(ids.iter().enumerate().map(|(ix, id)| {
            let grade = detail.execs.iter().find(|e| e.case == case && &e.competitor == id).map(|e| e.graded().map_or_else(|| tr("bench_cell_no_grade"), pct));
            let label = match grade { Some(grade) => format!("{} · {grade}", summary.competitor_name(id)), None => summary.competitor_name(id) };
            let id = id.clone();
            seg_option(SharedString::from(format!("bench-detail-comp-{ix}")), label, competitor.as_ref() == Some(&id), false, window, cx)
                .on_click(cx.listener(move |this, _, _, cx| { this.settings_ui.bench.open_competitor = Some(id.clone()); cx.notify(); }))
                .into_any_element()
        }).collect());
        let head = div().flex().flex_col().gap(px(6.)).pb(px(14.)).border_b_1().border_color(theme::border())
            .child(div().flex().items_center().gap(px(8.))
                .child(div().font_family(theme::MONO).text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(info.case.clone()))
                .children(category_tag(info.category.as_deref()))
                .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(theme::faint()).child(info.repo.clone()))
                .child(Button::new("bench-detail-close").ghost().size(px(24.)).icon(chrome::small_icon(IconName::X, 14., theme::muted())).accessibility_label(tr("close"))
                    .on_click(cx.listener(|this, _, _, cx| { this.settings_ui.bench.open_case = None; cx.notify(); }))))
            .when(!info.title.is_empty(), |el| el.child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).whitespace_normal().child(info.title.clone())))
            .child(div().mt(px(4.)).flex().child(tabs));
        let other = ids.iter().find(|id| Some(*id) != competitor.as_ref()).map(|id| summary.competitor_name(id));
        let suspects: Vec<String> = detail.report.suspect_tests.iter().filter(|s| s.case == case).flat_map(|s| s.tests.clone()).collect();
        let page = &self.settings_ui.bench;
        let body = match (&exec, &page.exec.value) {
            (None, _) => div().mt(px(16.)).text_size(px(13.)).text_color(theme::muted()).child(tr("bench_detail_no_exec")).into_any_element(),
            (Some(exec), Some(Ok(d))) if !page.exec.loading || page.exec_for.as_ref().is_some_and(|(_, e)| e == &exec.exec_id) =>
                self.bench_exec_body(run, exec, d, &suspects, other, cx).into_any_element(),
            (Some(_), Some(Err(error))) if !page.exec.loading => div().mt(px(16.)).child(settings_alert_banner(theme::Alert::Danger, error.clone())).into_any_element(),
            _ => div().mt(px(16.)).text_size(px(13.)).text_color(theme::muted()).child(tr("loading")).into_any_element(),
        };
        div().id("bench-detail").w(px(ASIDE_WIDTH)).flex_shrink_0().h_full().overflow_y_scroll().border_l_1().border_color(theme::border()).bg(theme::settings_panel())
            .px(px(20.)).py(px(20.)).child(head).child(body).into_any_element()
    }

    fn bench_exec_body(&self, run: &RunSummary, exec: &Exec, d: &ExecDetail, suspects: &[String], other: Option<String>, cx: &mut Context<Self>) -> Div {
        let graded = exec.graded();
        let time = d.agent_s.or(exec.agent_s).map(minutes).unwrap_or_else(|| "—".into());
        let cost = d.cost_usd.or(exec.cost_usd).map(usd).unwrap_or_else(|| "—".into());
        let tokens = d.tokens.or(exec.tokens).map(mtok).unwrap_or_else(|| "—".into());
        let turns = d.turns.map(|t| t.to_string()).unwrap_or_else(|| "—".into());
        let tiles = match graded {
            Some(grade) => {
                let of = match (exec.ok, exec.total) { (Some(ok), Some(total)) => tr("bench_tile_grade_of").replace("{ok}", &ok.to_string()).replace("{total}", &total.to_string()), _ => tr("bench_tile_grade") };
                [(pct(grade), of), (exec.regressions.to_string(), tr(if exec.regressions == 1 { "bench_tile_broken_one" } else { "bench_tile_broken_many" })),
                    (time, tr("bench_tile_turns").replace("{n}", &turns)), (cost, tr("bench_tile_tokens").replace("{n}", &tokens))]
            }
            None => [(time, tr("bench_tile_until_drop")), (cost, tr("bench_tile_spent_anyway")), (tokens, tr("bench_tile_tokens_plain")), (turns, tr("bench_tile_turns_plain"))],
        };
        let mut body = div().mt(px(16.)).flex().flex_col();
        if graded.is_none() {
            let reason = [d.invalid_reason.clone(), d.detail.clone(), Some(d.status.clone()).filter(|s| !s.is_empty())].into_iter().flatten().next();
            body = body.child(div().mb(px(12.)).flex().flex_col().gap(px(6.)).p(px(12.)).rounded(px(10.)).border_1().border_color(theme::danger().opacity(0.4)).bg(theme::danger().opacity(0.07))
                .child(div().flex().items_start().gap(px(8.)).text_size(px(13.)).text_color(theme::text()).whitespace_normal()
                    .child(chrome::small_icon(IconName::CircleAlert, 15., theme::danger_text()))
                    .child(div().flex_1().child(tr("bench_detail_dropped"))))
                .children(reason.map(|r| div().text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(r))));
            if exec.state == ExecState::Failed {
                let fill = retry_one(run, exec);
                body = body.child(div().mb(px(12.)).flex().child(Button::new("bench-retry-one").ghost().small().icon(IconName::RotateCcw)
                    .label(tr("bench_detail_retry_one"))
                    .on_click(cx.listener(move |this, _, _, cx| this.bench_prefill(fill.clone(), cx)))));
            }
        }
        body = body.child(div().flex().flex_wrap().gap(px(8.)).children(tiles.into_iter().map(|(v, l)| tile(v, l))));
        if graded.is_some() {
            body = body.child(section(tr("bench_detail_failed").replace("{n}", &d.failed.len().to_string())));
            body = if d.failed.is_empty() {
                body.child(div().flex().items_center().gap(px(6.)).text_size(px(12.5)).text_color(theme::success_text())
                    .child(chrome::small_icon(IconName::CircleCheck, 14., theme::success_text())).child(tr("bench_detail_all_passed")))
            } else {
                body.child(div().flex().flex_col().gap(px(8.)).children(d.failed.iter().map(|test| {
                    let (file, name) = test.split_once("::").map_or((None, test.as_str()), |(f, n)| (Some(f.to_owned()), n));
                    let both = suspects.contains(test);
                    div().flex().items_start().gap(px(8.)).text_size(px(12.5))
                        .child(chrome::small_icon(IconName::CircleX, 14., theme::danger_text()))
                        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                            .child(div().text_color(theme::text()).whitespace_normal().child(name.to_owned()))
                            .children(file.map(|f| div().font_family(theme::MONO).text_size(px(11.)).text_color(theme::faint()).truncate().child(f)))
                            .when(both, |el| el.child(div().flex().items_center().gap(px(5.)).text_size(px(11.5)).text_color(theme::warning_text())
                                .child(chrome::small_icon(IconName::Flag, 12., theme::warning_text()))
                                .child(tr("bench_detail_both_failed").replace("{nome}", other.as_deref().unwrap_or_default())))))
                })))
            };
        }
        body = body.child(section(tr("bench_detail_files").replace("{n}", &d.files.len().to_string())));
        if d.files.is_empty() && d.diff.trim().is_empty() {
            body = body.child(div().text_size(px(12.5)).text_color(theme::muted()).child(tr("bench_detail_no_change")));
        } else {
            body = body.child(div().flex().flex_col().gap(px(3.)).text_size(px(12.)).children(d.files.iter().take(FILES_SHOWN).map(|f| div().flex().items_center().gap(px(6.))
                    .child(chrome::small_icon(IconName::File, 12., theme::faint())).child(div().min_w_0().truncate().text_color(theme::muted()).child(f.clone()))))
                .when(d.files.len() > FILES_SHOWN, |el| el.child(div().text_color(theme::faint()).child(tr("bench_detail_more_files").replace("{n}", &(d.files.len() - FILES_SHOWN).to_string())))));
            let lines: Vec<&str> = d.diff.lines().collect();
            let cut = d.diff_truncated || lines.len() > DIFF_LINES;
            if !lines.is_empty() {
                body = body.child(div().id("bench-diff").mt(px(8.)).max_h(px(360.)).overflow_scroll().rounded(px(8.)).border_1().border_color(theme::border()).bg(theme::inset())
                    .p(px(10.)).font_family(theme::MONO).text_size(px(11.5)).flex().flex_col()
                    .children(lines.into_iter().take(DIFF_LINES).map(|line| {
                        let color = match diff_kind(line) {
                            DiffLine::File => theme::text(), DiffLine::Added => theme::success_text(), DiffLine::Removed => theme::danger_text(),
                            DiffLine::Hunk => theme::accent_text(), DiffLine::Plain => theme::muted(),
                        };
                        div().whitespace_nowrap().text_color(color).child(if line.is_empty() { " ".to_owned() } else { line.to_owned() })
                    })));
            }
            if cut { body = body.child(div().mt(px(6.)).text_size(px(11.5)).text_color(theme::faint()).child(tr("bench_detail_diff_cut"))); }
        }
        if !d.reply.trim().is_empty() {
            body = body.child(section(tr("bench_detail_reply")))
                .child(div().p(px(12.)).rounded(px(10.)).border_1().border_color(theme::border()).text_size(px(13.))
                    .child(markdown_block(format!("bench-reply-{}", exec.exec_id), d.reply.clone())));
        }
        if let Some(name) = d.session.clone() {
            let label = match d.turns { Some(n) => tr("bench_detail_open_turns").replace("{n}", &n.to_string()), None => tr("bench_detail_open") };
            body = body.child(div().mt(px(14.)).flex().child(press("bench-open-conversation", Look::Plain)
                .child(chrome::small_icon(IconName::SquareTerminal, 14., theme::muted())).child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let target = crate::app::sidebar::Target::new(&this.active_key(), &name);
                    this.close_settings(window, cx);
                    this.open_target(&target, window, cx);
                }))));
        }
        body
    }
}

/// "Rodar de novo só este": o caso e o competidor da execução que caiu, no ambiente da rodada dela.
pub(super) fn retry_one(run: &RunSummary, exec: &Exec) -> Prefill {
    Prefill { suite: run.suite_path.clone(), cases: vec![exec.case.clone()], competitors: Some(vec![exec.competitor.clone()]), env: Some(run.env.clone()) }
}

#[cfg(test)]
mod tests {
    use super::{DiffLine, diff_kind};

    #[test]
    fn diff_lines_are_told_apart() {
        assert_eq!(diff_kind("+++ b/src/app.ts"), DiffLine::File);
        assert_eq!(diff_kind("+  added"), DiffLine::Added);
        assert_eq!(diff_kind("-  gone"), DiffLine::Removed);
        assert_eq!(diff_kind("@@ -1,2 +1,3 @@"), DiffLine::Hunk);
        assert_eq!(diff_kind(" kept"), DiffLine::Plain);
    }
}
