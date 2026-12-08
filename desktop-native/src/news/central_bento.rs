//! Animação da novidade "Grade Bento 2D e perfis salvos na Central":
//! demonstra a alternância de perfis e a reorganização automática de cartões com alturas e larguras variadas.
use crate::app::central_parts::{hud_button, hud_card};
use crate::theme;
use crate::i18n::tr;
use gpui_kit::*;
use std::time::Instant;

const CYCLE: f32 = 5.4;
const COMPACT_BELOW: f32 = 260.;

pub fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let reduced = cx.reduce_motion();
    let step = if reduced {
        1
    } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        let step = if t < 1.8 { 0usize } else if t < 3.6 { 1 } else { 2 };
        let next = match step { 0 => 1.8 - t, 1 => 3.6 - t, _ => CYCLE - t };
        super::repaint_in(next.max(0.05), window, cx);
        step
    };

    if width < px(COMPACT_BELOW) {
        let pill = |accent: bool, h: f32| {
            div()
                .w_full()
                .h(px(h))
                .rounded(px(4.))
                .bg(theme::boxed())
                .border_1()
                .border_color(if accent { theme::accent().opacity(0.6) } else { theme::border() })
                .p(px(4.))
                .child(
                    div()
                        .h(px(3.))
                        .w(relative(0.55))
                        .rounded_full()
                        .bg(if accent { theme::accent() } else { theme::border_strong() }),
                )
        };
        let mini_stage = match step {
            0 => div()
                .flex_1()
                .flex()
                .gap(px(4.))
                .child(div().flex_1().child(pill(true, 44.)))
                .child(div().flex_1().child(pill(false, 44.)))
                .child(div().flex_1().child(pill(false, 44.)))
                .into_any_element(),
            1 => div()
                .flex_1()
                .flex()
                .gap(px(4.))
                .child(div().flex_1().child(pill(true, 44.)))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(pill(false, 20.))
                        .child(pill(false, 20.)),
                )
                .into_any_element(),
            _ => div()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(pill(true, 18.))
                .child(
                    div()
                        .flex()
                        .gap(px(4.))
                        .child(div().flex_1().child(pill(false, 22.)))
                        .child(div().flex_1().child(pill(false, 22.))),
                )
                .into_any_element(),
        };
        return div()
            .id("news-central-bento")
            .w(width)
            .h(px(74.))
            .p(px(8.))
            .rounded(px(8.))
            .bg(theme::inset())
            .border_1()
            .border_color(theme::border())
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .children([0usize, 1, 2].into_iter().map(|i| {
                        div()
                            .h(px(4.))
                            .w(px(if i == step { 18. } else { 10. }))
                            .rounded_full()
                            .bg(if i == step { theme::accent() } else { theme::border_strong() })
                    })),
            )
            .child(mini_stage)
            .into_any_element();
    }

    let profile_bar = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .child(hud_button("news-bento-p0", None, Some(tr("central_profile_default")), step == 0, true))
                .child(hud_button("news-bento-p1", None, Some("DevOps".into()), step == 1, true))
                .child(hud_button("news-bento-p2", None, Some("Ops".into()), step == 2, true)),
        )
        .child(
            div()
                .font_family(theme::MONO)
                .text_size(px(9.5))
                .text_color(theme::faint())
                .child(match step {
                    0 => "6 cols · 2×2",
                    1 => "6 cols · 2×3 + 2×1",
                    _ => "4 cols · 4×1 + 2×2",
                }),
        );

    let tile = |title: String, span: &'static str, accent: bool, h: f32| {
        hud_card(accent.then(|| theme::accent().opacity(0.65)), false)
            .w_full()
            .h(px(h))
            .p(px(8.))
            .flex()
            .flex_col()
            .justify_between()
            .child(
                div()
                    .font_family(theme::MONO)
                    .text_size(px(9.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text())
                    .child(title.to_uppercase()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().h(px(4.)).w(px(42.)).rounded_full().bg(if accent { theme::accent() } else { theme::border_strong() }))
                    .child(
                        div()
                            .font_family(theme::MONO)
                            .text_size(px(9.))
                            .text_color(if accent { theme::accent_text() } else { theme::faint() })
                            .child(span),
                    ),
            )
    };

    let stage = match step {
        0 => div()
            .flex()
            .gap(px(8.))
            .child(div().flex_1().child(tile(tr("central_widget_quotas"), "2×2", true, 96.)))
            .child(div().flex_1().child(tile(tr("central_widget_github_activity"), "2×2", false, 96.)))
            .child(div().flex_1().child(tile(tr("central_widget_kubernetes"), "2×2", false, 96.)))
            .into_any_element(),
        1 => div()
            .flex()
            .gap(px(8.))
            .child(div().w(px(164.)).flex_shrink_0().child(tile(tr("central_widget_kubernetes"), "2×3", true, 128.)))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .child(div().flex_1().child(tile(tr("central_widget_machine"), "2×1", false, 61.)))
                            .child(div().flex_1().child(tile(tr("central_widget_fleet"), "2×1", false, 61.))),
                    )
                    .child(tile(tr("central_widget_scheduled"), "4×1", false, 61.)),
            )
            .into_any_element(),
        _ => div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(tile(tr("central_widget_github_trending"), "4×1", true, 54.))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(div().flex_1().child(tile(tr("central_widget_quotas"), "2×2", false, 68.)))
                    .child(div().flex_1().child(tile(tr("central_widget_usage"), "2×2", false, 68.))),
            )
            .into_any_element(),
    };

    div()
        .w(width)
        .p(px(12.))
        .rounded(px(8.))
        .bg(theme::inset())
        .border_1()
        .border_color(theme::border())
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(profile_bar)
        .child(stage)
        .into_any_element()
}
