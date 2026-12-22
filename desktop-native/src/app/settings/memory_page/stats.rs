//! Os números da aba Notas: as guardadas e o uso da semana pelos agentes, numa linha. Carregando, ficam em "—"; com erro,
//! o aviso e o "Tentar de novo" ficam embaixo.
use super::*;
use super::super::page_kit::{Look, count_progress, press, thousands};
use super::notes::counted;
use super::parts::rich;

impl Hangar {
    pub(super) fn render_memory_stats(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let page = &self.settings_ui.memory_page;
        let count = f64::from(count_progress(SharedString::from(format!("memory-page-count-{}", page.stats_gen)), window, cx));
        let whole = |n: u64| thousands((n as f64 * count).round() as u64);
        let (notes, uses) = match page.stats.ok() {
            None => (tr("memory_page_nums_notes_loading"), tr("memory_page_nums_uses_loading")),
            Some(s) => {
                let notes = if s.notes.total == 0 { tr("memory_page_stat_notes_empty") }
                    else { tr("memory_page_nums_notes").replace("{total}", &whole(s.notes.total)).replace("{n}", &thousands(s.notes.new_week)) };
                let detail = [counted(s.uses.search, "memory_page_stat_search_one", "memory_page_stat_searches"),
                    counted(s.uses.read, "memory_page_stat_read_one", "memory_page_stat_reads"),
                    counted(s.uses.empty, "memory_page_stat_empty_one", "memory_page_stat_empties")].join(", ");
                (notes, tr("memory_page_nums_uses").replace("{total}", &whole(s.uses.search + s.uses.read)).replace("{detalhe}", &detail))
            }
        };
        let error = page.stats.value.as_ref().and_then(|v| v.as_ref().err()).cloned();
        let loading = page.stats.loading;
        div().flex().flex_col().gap(px(10.))
            .child(div().flex().flex_wrap().gap_x(px(28.)).gap_y(px(4.)).text_size(px(12.5)).text_color(theme::muted())
                .child(rich(&notes)).child(rich(&uses)))
            .children(error.map(|error| div().flex().items_center().gap(px(10.))
                .child(div().flex_1().min_w_0().child(settings_alert_banner(theme::Alert::Warning, tr("memory_page_stats_failed").replace("{erro}", &error))))
                .child(press("memory-page-stats-retry", Look::Plain).disabled(loading).child(tr("retry"))
                    .on_click(cx.listener(|this, _, _, cx| this.load_memory_stats(cx))))))
    }
}
