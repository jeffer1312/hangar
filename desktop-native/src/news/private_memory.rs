//! Mostra a opção da beta e o acesso às notas do projeto sem interagir com o servidor.
use std::time::Instant;

use gpui_kit::{
    component::{Sizable, button::Button},
    *,
};

use crate::{app, i18n::tr_shared, theme};

pub(super) fn render(
    started: Instant,
    width: Pixels,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let enabled = if cx.reduce_motion() {
        true
    } else {
        let time = started.elapsed().as_secs_f32() % 6.;
        let enabled = time >= 1.8;
        super::repaint_in(if enabled { 6. - time } else { 1.8 - time }, window, cx);
        enabled
    };
    let labels = [
        tr_shared("memory_beta_off", &[]),
        tr_shared("memory_beta_on", &[]),
    ];
    let selector = app::segments_preview("news-private-memory", &labels, usize::from(enabled), cx);
    let title = if enabled {
        "memory_beta_notes"
    } else {
        "memory_beta_impact"
    };
    let hint = if enabled {
        "memory_beta_review"
    } else {
        "memory_beta_intro"
    };
    let rows = div()
        .p(px(14.))
        .flex()
        .flex_col()
        .gap_2()
        .text_color(theme::text())
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .child(tr_shared("memory_beta_title", &[])),
        )
        .child(selector)
        .child(div().mt_2().text_sm().child(tr_shared(title, &[])))
        .child(
            div()
                .text_xs()
                .text_color(theme::muted())
                .whitespace_normal()
                .child(tr_shared(hint, &[])),
        );
    div()
        .id("news-private-memory")
        .relative()
        .w(width)
        .overflow_hidden()
        .child(app::settings_box().min_h(px(180.)).child(rows))
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .block_mouse_except_scroll(),
        )
        .into_any_element()
}

pub(super) fn semantic(
    started: Instant,
    width: Pixels,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let ready = if cx.reduce_motion() {
        true
    } else {
        let time = started.elapsed().as_secs_f32() % 6.;
        let ready = time >= 2.4;
        super::repaint_in(if ready { 6. - time } else { 2.4 - time }, window, cx);
        ready
    };
    let stage = if ready {
        "memory_semantic_ready"
    } else {
        "memory_semantic_indexing"
    };
    let description = tr_shared(
        stage,
        &[("indexed", if ready { "10" } else { "3" }), ("total", "10")],
    );
    let label = if ready {
        "memory_semantic_disable"
    } else {
        "memory_semantic_refresh"
    };
    let control = Button::new("news-memory-action")
        .small()
        .outline()
        .label(tr_shared(label, &[]));
    let row = app::setting_row_plain(
        true,
        tr_shared("memory_semantic_title", &[]),
        div().whitespace_normal().child(description),
        true,
        control.into_any_element(),
    );
    div()
        .id("news-memory-semantic")
        .relative()
        .w(width)
        .overflow_hidden()
        .child(app::settings_box().min_h(px(160.)).child(row))
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .block_mouse_except_scroll(),
        )
        .into_any_element()
}
