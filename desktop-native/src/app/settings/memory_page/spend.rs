//! A aba Gasto: quanto o Sonho gastou no mês, os tetos, a chave da Anthropic que ele usa e as últimas rodadas.
use super::*;
use super::super::api_keys::Feature;
use super::super::memory_dream::{self as mem, Field};
use super::super::page_kit::{Look, money};
use super::detail::small;
use super::nights::short_moment;
use super::notes::{counted, focus_ring};
use super::parts::{dream_ready, field_row, panel, panel_head, quiet, ruled, stacked};
use super::settings::bar;

/// Quantas rodadas aparecem antes do "Ver tudo".
const FIRST_ROUNDS: usize = 5;

/// "a, b e mais 2", com os nomes conhecidos; `total` conta também os que não se sabe.
fn names_line(names: &[String], total: usize) -> String {
    let shown = names.len().min(if names.len() == total && total <= 3 { 3 } else { 2 });
    let rest = total.saturating_sub(shown);
    match (shown, rest) {
        (0, _) => String::new(),
        (n, 0) => crate::app::assistant::and_list(&names[..n]),
        (n, rest) => tr("memory_page_round_and_more").replace("{nomes}", &names[..n].join(", ")).replace("{n}", &rest.to_string()),
    }
}

impl Hangar {
    pub(super) fn render_memory_spend_tab(&mut self, dream: Option<&Entity<DreamPage>>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (dream, config, status) = match dream_ready(dream, cx) {
            Ok(ready) => ready,
            Err(instead) => return div().child(instead),
        };
        let spent = status.month.key_usd;
        let cap = config.month_cap_usd;
        let month = panel().justify_center().p(px(20.))
            .child(div().text_size(px(12.5)).text_color(theme::muted()).child(tr("memory_page_dream_month")))
            .child(div().mt(px(4.)).text_size(px(34.)).line_height(relative(1.2)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(format!("US$ {}", money(spent))))
            .child(div().mt(px(4.)).text_size(px(12.5)).text_color(theme::muted()).child(match cap {
                Some(cap) => tr("memory_page_dream_of").replace("{valor}", &money(cap)),
                None => tr("memory_page_dream_no_cap"),
            }))
            .children(cap.filter(|c| *c > 0.).map(|c| div().mt(px(10.)).child(bar((spent / c) as f32))))
            .when(status.month.account_usd > 0., |el| el.child(div().mt(px(8.)).text_size(px(12.5)).text_color(theme::faint())
                .child(tr("memory_page_dream_account_spent").replace("{valor}", &money(status.month.account_usd)))));
        let limits = self.render_spend_limits(&dream, &config, window, cx);
        let top = if stacked(window) { div().flex().flex_col().gap(px(16.)).child(month).child(limits) }
            else { div().flex().gap(px(16.)).child(month.w(px(320.)).flex_shrink_0()).child(limits.flex_1()) };
        div().flex().flex_col().gap(px(16.)).child(top).child(self.render_rounds(&dream, &status, cx))
    }

    /// Os tetos e a chave: cada um grava ao sair do campo.
    fn render_spend_limits(&mut self, dream: &Entity<DreamPage>, config: &mem::Config, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let d = dream.read(cx);
        let busy = d.busy.contains("config");
        let field_error = d.field_error.clone();
        let (project_cap, month_cap, key_input) = (d.input(Field::ProjectCap).clone(), d.input(Field::MonthCap).clone(), d.input(Field::Key).clone());
        let error_of = |field: Field| field_error.as_ref().filter(|(f, _)| *f == field).map(|(_, e)| div().px(px(16.)).pb(px(10.)).text_size(px(12.))
            .text_color(theme::danger_text()).whitespace_normal().child(e.clone()));
        let money_row = |label: &str, desc: Option<&str>, input: &Entity<InputState>, field: Field, window: &mut Window, cx: &App| {
            let focused = input.read(cx).focus_handle(cx).contains_focused(window, cx);
            let control = div().w(px(150.)).flex_shrink_0().flex().items_center().rounded(px(8.)).bg(theme::page_backdrop()).overflow_hidden().shadow(focus_ring(focused))
                .child(div().px(px(8.)).py(px(5.)).text_size(px(12.5)).text_color(theme::faint()).border_r_1().border_color(theme::settings_card_border()).child("US$"))
                .child(div().flex_1().min_w_0().px(px(8.)).text_size(px(13.)).child(Input::new(input).appearance(false).xsmall().disabled(busy).aria_label(tr(label))));
            div().flex().flex_col().child(field_row(tr(label), desc.map(tr), control)).children(error_of(field))
        };
        let month_row = money_row("memory_page_dream_month_cap", Some("memory_page_dream_month_cap_sub"), &month_cap, Field::MonthCap, window, cx);
        let project_row = money_row("memory_page_dream_project_cap", None, &project_cap, Field::ProjectCap, window, cx);
        let reload_dream = dream.clone();
        let reload: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |window, cx| reload_dream.update(cx, |d, cx| d.load(window, cx)));
        let unset = if config.api_key.is_empty() { tr("memory_page_no_key") } else { config.api_key.clone() };
        let (key_row, key_error) = self.memory_key_row("memory-dream-key", Feature::MemoryDream, None, tr("memory_page_dream_key"),
            tr_shared("api_keys_select_none", &[]), unset, false, reload, cx);
        let key_focused = key_input.read(cx).focus_handle(cx).contains_focused(window, cx);
        let manual = (!self.blocks_manual_secret(Feature::MemoryDream)).then(|| div().mx(px(16.)).mb(px(12.)).px(px(10.)).py(px(6.)).rounded(px(8.))
            .bg(theme::page_backdrop()).shadow(focus_ring(key_focused)).text_size(px(12.5))
            .child(Input::new(&key_input).appearance(false).xsmall().disabled(busy).aria_label(tr("memory_page_dream_key"))));
        let key = div().flex().flex_col().child(key_row.px(px(16.))).children(manual).children(error_of(Field::Key))
            .children(key_error.map(|e| div().px(px(16.)).pb(px(10.)).text_size(px(12.)).text_color(theme::danger_text()).whitespace_normal().child(e)));
        let payer = field_row(tr("memory_page_spend_payer"), Some(tr("memory_page_dream_cap_hint")), small("memory-spend-payer", Look::Plain).child(tr("memory_page_choose"))
            .on_click(cx.listener(|this, _, _, cx| this.memory_show_tab(MemoryTab::Projects, cx))));
        panel().child(month_row).children([project_row, key, payer].map(ruled))
    }

    fn render_rounds(&mut self, dream: &Entity<DreamPage>, status: &mem::Status, cx: &mut Context<Self>) -> Div {
        let page = &self.settings_ui.memory_page;
        let title = tr("memory_page_rounds");
        let runs = match &page.runs.value {
            Some(Ok(runs)) => runs.runs.clone(),
            Some(Err(error)) => {
                let (error, loading, api) = (error.clone(), page.runs.loading, dream.read(cx).dreamer());
                return panel().child(panel_head(title, None, None)).child(ruled(div().p(px(16.)).child(self.memory_runs_failed(error, loading, api, cx))));
            }
            None => return panel().child(panel_head(title, None, None))
                .child(ruled(div().p(px(16.)).text_size(px(13.)).text_color(theme::muted()).child(tr("loading")))),
        };
        let all = page.dream.all_rounds;
        let more = (runs.len() > FIRST_ROUNDS).then(|| quiet("memory-rounds-all", tr(if all { "memory_page_activity_less" } else { "memory_page_activity_all" }))
            .on_click(cx.listener(|this, _, _, cx| {
                let ui = &mut this.settings_ui.memory_page.dream;
                ui.all_rounds = !ui.all_rounds;
                cx.notify();
            })).into_any_element());
        let empty = runs.is_empty().then(|| ruled(div().px(px(16.)).py(px(14.)).text_size(px(13.)).text_color(theme::faint()).child(tr("memory_page_rounds_empty"))));
        let rows = runs.into_iter().take(if all { usize::MAX } else { FIRST_ROUNDS }).map(|run| {
            // O servidor manda só quantos projetos; os nomes saem de quem sonhou por último nessa rodada.
            let names: Vec<String> = status.projects.iter().filter(|p| p.last_run_id.as_deref() == Some(run.run_id.as_str())).map(|p| p.name.clone()).collect();
            ruled(div().flex().items_center().gap(px(16.)).px(px(16.)).py(px(10.)).text_size(px(13.5)).text_color(theme::muted())
                .child(div().w(px(170.)).flex_shrink_0().text_color(theme::text()).child(short_moment(run.at)))
                .child(div().flex_1().min_w_0().truncate().child(names_line(&names, run.projects as usize)))
                .child(div().w(px(120.)).flex_shrink_0().child(counted(run.projects, "memory_page_projects_one", "memory_page_act_projects")))
                .child(div().w(px(90.)).flex_shrink_0().text_right().text_color(theme::text()).child(format!("US$ {}", money(run.cost_usd)))))
        }).collect::<Vec<_>>();
        panel().child(panel_head(title, Some(tr("memory_page_rounds_sub")), more)).children(rows).children(empty)
    }
}

#[cfg(test)]
mod tests {
    use super::names_line;

    #[test]
    fn the_round_names_the_projects_it_knows_and_counts_the_others() {
        crate::i18n::english_in_this_thread(false);
        let names = |list: &[&str]| list.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        assert_eq!(names_line(&names(&["web", "app", "ia"]), 3), "web, app e ia");
        assert_eq!(names_line(&names(&["web", "app", "ia", "pss"]), 4), "web, app e mais 2");
        assert_eq!(names_line(&names(&["web"]), 5), "web e mais 4");
        assert_eq!(names_line(&[], 5), "");
    }
}
