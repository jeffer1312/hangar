//! Os números da semana: notas guardadas, uso pelos agentes, sonhos e gasto do mês, cada um com o minigráfico dos 7
//! dias. Carregando, os números ficam em "—"; com erro, o aviso e o "Tentar de novo" ficam embaixo deles.
use super::*;
use super::super::page_kit::{Look, count_progress, grid_columns, money, press, spark, stat_tile};
use super::notes::counted;

impl Hangar {
    pub(super) fn render_memory_stats(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let page = &self.settings_ui.memory_page;
        let stats = page.stats.ok().cloned();
        let generation = page.stats_gen;
        let count = f64::from(count_progress(SharedString::from(format!("memory-page-count-{generation}")), window, cx));
        let whole = |n: u64| ((n as f64 * count).round() as u64).to_string();
        let dash = || "—".to_owned();
        let series = |daily: &[u64]| daily.iter().map(|n| *n as f64).collect::<Vec<f64>>();
        let week = vec![0.; 7];
        let dreamer_off = tr("memory_page_stat_dreamer_off");
        let tiles: [(String, String, String, Vec<f64>); 4] = match &stats {
            None => [
                (tr("memory_page_stat_notes"), dash(), String::new(), week.clone()),
                (tr("memory_page_stat_uses"), dash(), String::new(), week.clone()),
                (tr("memory_page_stat_dreams"), dash(), String::new(), week.clone()),
                (tr("memory_page_stat_month"), dash(), String::new(), week.clone()),
            ],
            Some(s) => {
                let notes_sub = if s.notes.total == 0 { tr("memory_page_stat_notes_empty") }
                    else { tr("memory_page_stat_notes_sub").replace("{n}", &s.notes.new_week.to_string()) };
                let uses_sub = [counted(s.uses.search, "memory_page_stat_search_one", "memory_page_stat_searches"),
                    counted(s.uses.read, "memory_page_stat_read_one", "memory_page_stat_reads"),
                    counted(s.uses.empty, "memory_page_stat_empty_one", "memory_page_stat_empties")].join(" · ");
                let dreams = match &s.dreams {
                    Some(d) => (whole(d.runs), counted(d.notes_changed, "memory_page_stat_dreams_sub_one", "memory_page_stat_dreams_sub"), series(&d.daily)),
                    None => (dash(), dreamer_off.clone(), week.clone()),
                };
                let month = match &s.month {
                    Some(m) => {
                        let sub = match (m.cap_known, m.cap_usd) {
                            (true, Some(cap)) => tr("memory_page_stat_cap").replace("{valor}", &money(cap)),
                            (true, None) => tr("memory_page_stat_no_cap"),
                            (false, _) => String::new(),
                        };
                        // Servidor de antes não manda o gasto por dia: as barras ficam rentes ao chão.
                        let daily = if m.daily.is_empty() { week.clone() } else { m.daily.clone() };
                        (format!("US$ {}", money(m.key_usd * count)), sub, daily)
                    }
                    None => (dash(), dreamer_off, week.clone()),
                };
                [
                    (tr("memory_page_stat_notes"), whole(s.notes.total), notes_sub, series(&s.notes.daily)),
                    (tr("memory_page_stat_uses"), whole(s.uses.search + s.uses.read), uses_sub, series(&s.uses.daily)),
                    (tr("memory_page_stat_dreams"), dreams.0, dreams.1, dreams.2),
                    (tr("memory_page_stat_month"), month.0, month.1, month.2),
                ]
            }
        };
        let tiles: Vec<Div> = tiles.into_iter().enumerate().map(|(n, (label, value, sub, series))| {
            let bars = spark(&format!("memory-page-spark-{generation}-{n}"), &series, window, cx);
            stat_tile(label, value, sub, bars, true)
        }).collect();
        let columns = if grid_columns(f32::from(window.viewport_size().width)) == 1 { 2 } else { 4 };
        let error = page.stats.value.as_ref().and_then(|v| v.as_ref().err()).cloned();
        let loading = page.stats.loading;
        div().flex().flex_col().gap(px(10.))
            .child(div().grid().grid_cols(columns).gap(px(14.)).children(tiles))
            .children(error.map(|error| div().flex().items_center().gap(px(10.))
                .child(div().flex_1().min_w_0().child(settings_alert_banner(theme::Alert::Warning, tr("memory_page_stats_failed").replace("{erro}", &error))))
                .child(press("memory-page-stats-retry", Look::Plain).disabled(loading).child(tr("retry"))
                    .on_click(cx.listener(|this, _, _, cx| this.load_memory_stats(cx))))))
    }
}
