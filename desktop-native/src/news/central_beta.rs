//! `central-beta`: animação da novidade da tela inicial Central (Beta), usando as peças reais da Central.
use std::time::Instant;
use gpui_kit::*;
use crate::{
    app::central_parts::{TunnelLogo, TunnelLook, hud_card, sparkline},
    i18n::tr,
    theme,
};

const CYCLE: f32 = 6.0;
const COMPACT_BELOW: f32 = 260.;

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let reduced = cx.reduce_motion();
    let phase = if reduced {
        0
    } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        let next = if t < 2.2 { 2.2 - t } else if t < 4.2 { 4.2 - t } else { CYCLE - t };
        super::repaint_in(next.max(0.1), window, cx);
        if t < 2.2 { 0 } else if t < 4.2 { 1 } else { 2 }
    };
    let compact = width < px(COMPACT_BELOW);

    let (state_text, color, own_colors) = match phase {
        1 => (format!("{} · 1", tr("central_state_attention")), theme::warning(), false),
        2 => (tr("central_state_idle"), theme::success(), false),
        _ => (format!("{} · 3", tr("central_state_working")), theme::accent(), true),
    };
    let tunnel = TunnelLogo::new(
        "news-central-tunnel",
        if compact { 58. } else { 86. },
        if compact { 44. } else { 62. },
        TunnelLook { color, own_colors, speed: 0.75, pulse: 0.06, paused: reduced },
    );

    if compact {
        return div()
            .id("news-central-beta")
            .w(width)
            .h(px(74.))
            .p(px(8.))
            .rounded(px(8.))
            .bg(theme::inset())
            .border_1()
            .border_color(theme::border())
            .flex()
            .items_center()
            .gap(px(8.))
            .child(tunnel)
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr("brand")))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .font_family(theme::MONO)
                            .text_size(px(9.5))
                            .text_color(theme::muted())
                            .child(div().size(px(5.)).rounded_full().bg(color))
                            .child(state_text),
                    ),
            )
            .into_any_element();
    }

    let hero = hud_card(Some(color.opacity(0.65)), true)
        .px(px(12.))
        .py(px(8.))
        .flex()
        .items_center()
        .gap(px(12.))
        .child(tunnel)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr("brand")))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(5.))
                                        .font_family(theme::MONO)
                                        .text_size(px(9.5))
                                        .text_color(theme::muted())
                                        .child(div().size(px(5.)).rounded_full().bg(color))
                                        .child(state_text),
                                ),
                        )
                        .child(div().font_family(theme::MONO).text_size(px(11.)).text_color(theme::text()).child("20:24")),
                )
                .child(
                    div()
                        .h(px(22.))
                        .px(px(8.))
                        .rounded(px(5.))
                        .bg(theme::inset())
                        .border_1()
                        .border_color(theme::border())
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .font_family(theme::MONO)
                        .text_size(px(9.5))
                        .child(div().text_color(color).child(">"))
                        .child(div().truncate().text_color(theme::faint()).child(tr("central_quick_placeholder"))),
                ),
        );

    let quotas_bar = |pct: f32, bar_color: Hsla, days: &'static str| {
        div()
            .flex()
            .items_center()
            .gap(px(5.))
            .font_family(theme::MONO)
            .text_size(px(9.))
            .child(
                div()
                    .flex_1()
                    .h(px(4.))
                    .rounded_full()
                    .bg(theme::border().opacity(0.65))
                    .overflow_hidden()
                    .child(div().h_full().rounded_full().bg(bar_color).w(relative(pct))),
            )
            .child(div().text_color(theme::muted()).child(days))
    };

    let quotas_card = hud_card(Some(theme::accent().opacity(0.55)), false)
        .flex_1()
        .min_w_0()
        .p(px(9.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(div().font_family(theme::MONO).text_size(px(9.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr("central_widget_quotas").to_uppercase()))
        .child(quotas_bar(0.38, theme::accent(), "4d"))
        .child(quotas_bar(0.74, theme::warning(), "2d"));

    let usage_card = hud_card(None, false)
        .flex_1()
        .min_w_0()
        .p(px(9.))
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(div().font_family(theme::MONO).text_size(px(9.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr("central_widget_usage").to_uppercase()))
        .child(sparkline(vec![2.1, 3.0, 2.5, 4.2, 3.8, 4.6, 5.1], theme::accent(), 30.));

    div()
        .id("news-central-beta")
        .w_full()
        .p(px(12.))
        .rounded(px(9.))
        .border_1()
        .border_color(theme::border().opacity(0.6))
        .bg(theme::background())
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(hero)
        .child(div().w_full().flex().gap(px(8.)).child(quotas_card).child(usage_card))
        .into_any_element()
}
