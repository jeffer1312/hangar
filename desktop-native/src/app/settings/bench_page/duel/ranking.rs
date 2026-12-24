//! Meu ranking: os votos de todos os duelos já revelados, somados pelo servidor.
use super::*;
use super::super::agents::harness_label;
use super::super::new_run::effort_label;
use super::super::result::{short_name, when_at};
use crate::api::bench_duel::RankRow;

/// O nome na linha: o esforço só vem do servidor quando é ele que separa duas linhas do mesmo modelo.
fn row_name(row: &RankRow) -> String {
    let name = [&row.name, &row.model].into_iter().map(|name| name.trim()).find(|name| !name.is_empty()).unwrap_or_else(|| harness_label(&row.harness));
    match row.effort.as_deref().filter(|effort| !effort.is_empty()) {
        Some(effort) => format!("{} {}", short_name(name), effort_label(effort)),
        None => short_name(name),
    }
}

/// "1 duelo ficou de fora…": voto que o servidor não leu não some da conta calado.
fn left_out(ranking: &Ranking) -> Option<String> {
    (ranking.unreadable > 0).then(|| counted(ranking.unreadable as usize, "bench_duel_unreadable_one", "bench_duel_unreadable_many"))
}

impl Hangar {
    fn load_duel_ranking(&mut self, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let ui = &mut self.settings_ui.bench.duel;
        ui.ranking_for = Some(self.connection);
        let seq = ui.ranking.start();
        self.server_get(vec!["bench".into(), "duels".into(), "ranking".into()], Vec::new(), TIMEOUT, cx, move |this, result, cx| {
            let result = result.map_err(|e| duel_failure(&e)).and_then(|v| serde_json::from_value::<Ranking>(v).map_err(|_| tr("invalid_response")));
            this.settings_ui.bench.duel.ranking.finish(seq, result);
            cx.notify();
        });
    }

    pub(super) fn render_duel_ranking(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.settings_ui.bench.duel.ranking_for != Some(self.connection) { self.load_duel_ranking(cx); }
        let top = div().flex().flex_col().child(self.duel_views(window, cx)).child(section(tr("bench_duel_ranking_title"), Some(tr("bench_duel_ranking_sub"))));
        let remote = &self.settings_ui.bench.duel.ranking;
        let Some(ranking) = remote.ok() else {
            return match remote.failed() {
                Some(error) => top.child(div().mt(px(16.)).child(settings_alert_banner(theme::Alert::Danger, error)))
                    .child(div().mt(px(16.)).flex().child(self.bench_retry("bench-retry-duel-ranking", cx))),
                None => top.child(div().mt(px(16.)).child(note(tr("loading")))),
            }.into_any_element();
        };
        let warning = left_out(ranking).map(|text| div().mt(px(16.)).child(settings_alert_banner(theme::Alert::Warning, text)));
        if ranking.rows.is_empty() { return top.children(warning).child(div().mt(px(16.)).child(note(tr("bench_duel_ranking_empty")))).children(self.duels_revealed(cx)).into_any_element(); }
        let rows = ranking.rows.iter().enumerate().map(|(ix, row)| {
            let first = row.position == 1;
            div().flex().items_center().gap(px(16.)).px(px(18.)).py(px(14.)).when(ix > 0, |el| el.border_t_1().border_color(theme::border()))
                .child(div().w(px(34.)).flex_shrink_0().text_center().text_size(px(18.)).font_weight(FontWeight::BOLD)
                    .text_color(if first { theme::accent_text() } else { theme::faint() }).child(row.position.to_string()))
                .child(div().w(px(230.)).min_w(px(150.)).flex().items_center().gap(px(10.)).child(chrome::provider_glyph(&row.harness, 22.))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(row_name(row))))
                .child(thin_bar(row.pct, None, theme::accent()).flex_1().min_w(px(40.)).h(px(8.)))
                .child(div().w(px(150.)).flex_shrink_0().flex().items_baseline().gap(px(4.))
                    .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(format!("{}%", row.pct.round())))
                    .child(div().min_w_0().truncate().text_size(px(13.)).text_color(theme::muted()).child(format!("· {}", counted(row.duels as usize, "bench_duel_count_one", "bench_duel_count_many")))))
        }).collect::<Vec<_>>();
        top.children(warning).child(bench_card().mt(px(12.)).overflow_hidden().children(rows))
            .child(div().mt(px(8.)).text_size(px(12.5)).text_color(theme::faint()).whitespace_normal().child(tr("bench_duel_ranking_note")))
            .children(self.duels_revealed(cx)).into_any_element()
    }

    /// Os duelos que entram na conta, para rever o resultado ou votar de novo.
    fn duels_revealed(&self, cx: &mut Context<Self>) -> Option<Div> {
        let bench = &self.settings_ui.bench;
        let rows: Vec<Div> = bench.revealed_duels().into_iter().enumerate().map(|(ix, duel)| {
            let id = duel.run_id.clone();
            div().flex().items_center().gap(px(16.)).px(px(18.)).py(px(12.)).when(ix > 0, |el| el.border_t_1().border_color(theme::border()))
                .child(div().flex_1().min_w_0().truncate().text_size(px(14.)).text_color(theme::text()).child(bench.duel_titles(duel)))
                .child(div().flex_shrink_0().text_size(px(13.)).text_color(theme::muted()).child(when_at(duel.created_ts)))
                .child(Button::new(SharedString::from(format!("bench-duel-reopen-{id}"))).label(tr("bench_duel_open"))
                    .on_click(cx.listener(move |this, _, _, cx| { this.settings_ui.bench.open_duel(Some(id.clone())); cx.notify(); })))
        }).collect();
        (!rows.is_empty()).then(|| div().mt(px(28.)).flex().flex_col().gap(px(12.)).child(section(tr("bench_duel_past"), None)).child(bench_card().overflow_hidden().children(rows)))
    }
}

#[cfg(test)]
mod tests {
    // Sem `use super::*`: o glob traz o `test` do gpui_kit, que toma o lugar do `#[test]`.
    use super::{left_out, row_name};
    use crate::api::bench_duel::{RankRow, Ranking};

    #[test]
    fn the_effort_shows_only_when_it_tells_two_rows_apart() {
        crate::i18n::english_in_this_thread(false);
        let row = |effort: Option<&str>| RankRow { name: "Opus 5.6".into(), harness: "claude".into(), effort: effort.map(Into::into), ..Default::default() };
        assert_eq!(row_name(&row(None)), "Opus 5.6");
        assert!(row_name(&row(Some("high"))).starts_with("Opus 5.6 ") && row_name(&row(Some("high"))) != row_name(&row(Some("low"))));
        assert_eq!(row_name(&RankRow { model: "modelo-novo".into(), ..Default::default() }), "modelo-novo", "sem nome, o modelo identifica a linha");
    }

    #[test]
    fn a_duel_the_server_could_not_read_is_announced() {
        crate::i18n::english_in_this_thread(false);
        assert_eq!(left_out(&Ranking::default()), None);
        assert!(left_out(&Ranking { unreadable: 1, ..Default::default() }).is_some_and(|text| text.starts_with("1 duelo ficou")));
        assert!(left_out(&Ranking { unreadable: 2, ..Default::default() }).is_some_and(|text| text.starts_with("2 duelos ficaram")));
    }
}
