//! `usage-card-by-harness`: o cartão de contas agrupa por agente com ícones, chips de filtro e barras compactas.

use std::time::Instant;
use gpui_kit::{prelude::FluentBuilder, *};
use crate::{app::{self, UsageBarView, UsageQuotaView, UsageRowView, chrome}, i18n::tr, theme};

const CYCLE: f32 = 6.0;
const STEP_CLAUDE: f32 = 2.4;
const STEP_CODEX: f32 = 4.2;
const COMPACT_BELOW: f32 = 280.;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FilterStep { All, Claude, Codex }

fn frame(t: f32) -> FilterStep {
    if t >= STEP_CODEX { FilterStep::Codex }
    else if t >= STEP_CLAUDE { FilterStep::Claude }
    else { FilterStep::All }
}

fn until_next_step(t: f32) -> f32 {
    [STEP_CLAUDE, STEP_CODEX, CYCLE].into_iter().find(|&mark| mark > t).unwrap_or(CYCLE) - t
}

fn sample_rows() -> Vec<UsageRowView> {
    let session = tr("usage_card_session");
    let week = tr("accounts_window_7d");
    vec![
        UsageRowView {
            id: "news-claude-1".into(),
            provider: "claude".into(),
            title: "dev-main@studio.app".into(),
            email: None,
            plan: Some("Max".into()),
            in_use: true,
            exhausted: false,
            position: None,
            quota: UsageQuotaView::Bars {
                bars: vec![
                    UsageBarView { label: session.clone(), pct: 92., short_reset: "↺ 14m".into(), tooltip: String::new() },
                    UsageBarView { label: week.clone(), pct: 64., short_reset: "↺ 2d".into(), tooltip: String::new() },
                ],
                stale: None,
                cause: None,
            },
        },
        UsageRowView {
            id: "news-claude-2".into(),
            provider: "claude".into(),
            title: "backup".into(),
            email: Some("dev-2@studio.app".into()),
            plan: Some("Max".into()),
            in_use: false,
            exhausted: true,
            position: None,
            quota: UsageQuotaView::Bars {
                bars: vec![
                    UsageBarView { label: week.clone(), pct: 100., short_reset: "↺ 18h".into(), tooltip: String::new() },
                ],
                stale: None,
                cause: None,
            },
        },
        UsageRowView {
            id: "news-codex-1".into(),
            provider: "codex".into(),
            title: "dev-codex".into(),
            email: Some("codex@studio.app".into()),
            plan: Some("Pro".into()),
            in_use: false,
            exhausted: false,
            position: None,
            quota: UsageQuotaView::Bars {
                bars: vec![
                    UsageBarView { label: week.clone(), pct: 34., short_reset: "↺ 5d".into(), tooltip: String::new() },
                ],
                stale: None,
                cause: None,
            },
        },
        UsageRowView {
            id: "news-agy-1".into(),
            provider: "antigravity".into(),
            title: "Google".into(),
            email: None,
            plan: None,
            in_use: false,
            exhausted: false,
            position: None,
            quota: UsageQuotaView::Bars {
                bars: vec![
                    UsageBarView { label: week, pct: 8., short_reset: "↺ 3d".into(), tooltip: String::new() },
                ],
                stale: None,
                cause: None,
            },
        },
    ]
}

fn compact_chip(provider: Option<&str>, count: &str, active: bool) -> Div {
    let icon = provider.and_then(|name| chrome::provider_logo(name, 10., theme::provider(name).0));
    div().px(px(5.)).py(px(2.)).rounded_full().border_1()
        .border_color(if active { theme::accent() } else { theme::border() })
        .bg(if active { theme::accent_dim() } else { transparent_black() })
        .text_color(if active { theme::accent_text() } else { theme::muted() })
        .text_size(px(9.5)).font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
        .flex().items_center().gap(px(3.))
        .children(icon)
        .child(count.to_owned())
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let step = if cx.reduce_motion() {
        FilterStep::All
    } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };

    let compact = width < px(COMPACT_BELOW);
    let rows = sample_rows();
    if compact {
        // No cartão secundário estreito do diálogo "Atualizar?", chips curtos e linha empilhada cabem sem estourar.
        let chips = div().flex().items_center().gap(px(3.))
            .child(compact_chip(None, "4", step == FilterStep::All))
            .child(compact_chip(Some("claude"), "2", step == FilterStep::Claude))
            .child(compact_chip(Some("codex"), "1", step == FilterStep::Codex))
            .child(compact_chip(Some("antigravity"), "1", false));
        let shown = match step {
            FilterStep::Codex => &rows[2],
            _ => &rows[0],
        };
        let (pct, bar_color) = match &shown.quota {
            UsageQuotaView::Bars { bars, .. } => bars.first().map_or((0., theme::accent()), |b| {
                let color = if b.pct > 90. { theme::danger() } else if b.pct > 80. { theme::warning() } else { theme::accent() };
                (b.pct, color)
            }),
            _ => (0., theme::accent()),
        };
        let mini_row = div().w_full().px(px(6.)).py(px(5.)).rounded(px(6.)).border_1()
            .border_color(if shown.in_use { theme::accent().alpha(0.36) } else { theme::border() })
            .when(shown.in_use, |el| el.bg(theme::accent_dim()))
            .flex().flex_col().gap(px(4.))
            .child(div().w_full().flex().items_center().gap(px(5.))
                .child(chrome::provider_glyph(&shown.provider, 16.))
                .child(div().flex_1().min_w_0().truncate().text_size(px(10.)).font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text()).child(shown.title.clone()))
                .child(div().flex_shrink_0().text_size(px(9.5)).font_weight(FontWeight::SEMIBOLD)
                    .text_color(if pct > 80. { bar_color } else { theme::muted() })
                    .child(format!("{}%", pct.round()))))
            .child(div().w_full().h(px(4.)).rounded_full().bg(theme::border_strong()).overflow_hidden()
                .child(div().h_full().rounded_full().bg(bar_color).w(relative((pct.clamp(0., 100.) / 100.) as f32))));
        return div().id("news-usage-card-harnesses").w(width).p(px(7.)).rounded(px(8.)).border_1()
            .border_color(theme::border().alpha(0.1)).bg(theme::inset())
            .flex().flex_col().gap(px(5.)).overflow_hidden()
            .child(chips)
            .child(mini_row)
            .into_any_element();
    }

    let chips = div().flex().flex_wrap().items_center().gap(px(5.))
        .child(app::usage_filter_chip(None, tr("accounts_list_filter_all"), 4, step == FilterStep::All))
        .child(app::usage_filter_chip(Some("claude"), "Claude".into(), 2, step == FilterStep::Claude))
        .child(app::usage_filter_chip(Some("codex"), "Codex".into(), 1, step == FilterStep::Codex))
        .child(app::usage_filter_chip(Some("antigravity"), "Antigravity".into(), 1, false));

    let stacked = width < px(460.);
    let show_claude = matches!(step, FilterStep::All | FilterStep::Claude);
    let show_codex = matches!(step, FilterStep::All | FilterStep::Codex);
    let show_agy = step == FilterStep::All;

    let card = div().w_full().p(px(10.)).rounded(px(10.)).border_1().border_color(theme::border())
        .bg(theme::popup_content_fill()).flex().flex_col().gap(px(6.))
        .child(div().pb(px(6.)).border_b_1().border_color(theme::border()).flex().flex_col().gap(px(6.))
            .child(div().px(px(4.)).text_size(px(10.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::faint())
                .child(tr("usage_card_title").to_uppercase()))
            .child(chips))
        .when(show_claude, |el| el.child(div().flex().flex_col().gap(px(3.))
            .child(app::usage_group_header("claude", "Claude".into(), 1, 2, None))
            .child(app::usage_account_row_view(&rows[0], 1., stacked))
            .child(app::usage_account_row_view(&rows[1], 1., stacked))))
        .when(show_codex, |el| el.child(div().flex().flex_col().gap(px(3.))
            .child(app::usage_group_header("codex", "Codex".into(), 1, 1, None))
            .child(app::usage_account_row_view(&rows[2], 1., stacked))))
        .when(show_agy, |el| el.child(div().flex().flex_col().gap(px(3.))
            .child(app::usage_group_header("antigravity", "Antigravity".into(), 1, 1, None))
            .child(app::usage_account_row_view(&rows[3], 1., stacked))))
        .child(div().pt(px(5.)).border_t_1().border_color(theme::border()).flex().items_center().justify_end()
            .child(div().text_size(px(11.)).text_color(theme::faint()).child(app::usage_footer_summary(3, 4))));

    // Altura mínima estável para o texto abaixo da animação não saltar quando o filtro alterna.
    div().id("news-usage-card-harnesses").w_full().min_h(px(if stacked { 520. } else { 420. })).p(px(10.)).rounded(px(9.)).border_1()
        .border_color(theme::border().alpha(0.08)).overflow_hidden()
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .flex().flex_col().justify_start()
        .child(card)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn cycles_between_all_claude_and_codex_filters() {
        assert_eq!(frame(0.0), FilterStep::All);
        assert_eq!(frame(2.4), FilterStep::Claude);
        assert_eq!(frame(4.2), FilterStep::Codex);
        assert!((until_next_step(1.0) - 1.4).abs() < 1e-4);
        assert!((until_next_step(3.0) - 1.2).abs() < 1e-4);
        assert!((until_next_step(5.0) - 1.0).abs() < 1e-4);
    }
}
