//! Os números da semana: notas guardadas, uso pelos agentes, sonhos e gasto do mês, cada um com o minigráfico dos 7
//! dias. Carregando, os números ficam em "—"; com erro, o aviso e o "Tentar de novo" ficam embaixo deles.
use super::*;
use super::super::page_kit::{Look, count_progress, grid_columns, money, press, spark, stat_tile};
use chrono::{Local, TimeZone};

/// "1 busca" ou "N buscas", pelas chaves do singular e do plural.
fn counted(n: u64, one: &str, many: &str) -> String {
    if n == 1 { tr(one) } else { tr(many).replace("{n}", &n.to_string()) }
}

/// O gasto de cada um dos últimos 7 dias (do mais velho a hoje, no fuso daqui) pelas rodadas da máquina que sonha.
fn daily_cost(runs: &[api::Run], today: chrono::NaiveDate) -> Vec<f64> {
    let mut days = vec![0.; 7];
    for run in runs {
        let Some(day) = Local.timestamp_opt(run.at, 0).single().map(|at| at.date_naive()) else { continue };
        let back = (today - day).num_days();
        if (0..7).contains(&back) { days[6 - back as usize] += run.cost_usd; }
    }
    days
}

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
        let today = Local::now().date_naive();
        let costs = page.runs.ok().map(|runs| daily_cost(&runs.runs, today)).unwrap_or_else(|| week.clone());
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
                        (format!("US$ {}", money(m.key_usd * count)), sub, costs)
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

#[cfg(test)]
mod tests {
    use super::{api::{Run, RunNotes}, daily_cost};
    use chrono::{Local, TimeZone};

    fn run(at: i64, cost_usd: f64) -> Run {
        Run { run_id: String::new(), at, projects: 1, cost_usd, notes: RunNotes { new: 0, changed: 0, removed: 0 } }
    }

    #[test]
    fn the_month_spark_sums_the_cost_of_each_local_day() {
        let today = Local.with_ymd_and_hms(2026, 12, 16, 12, 0, 0).unwrap();
        let at = |days: i64| (today - chrono::Duration::days(days)).timestamp();
        let costs = daily_cost(&[run(at(0), 0.1), run(at(0), 0.2), run(at(6), 0.5), run(at(7), 9.)], today.date_naive());
        assert_eq!(costs.len(), 7);
        assert!((costs[6] - 0.3).abs() < 1e-9);
        assert!((costs[0] - 0.5).abs() < 1e-9);
        assert_eq!(costs[1..6].iter().sum::<f64>(), 0.);
    }
}
