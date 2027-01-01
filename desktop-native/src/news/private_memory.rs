//! Mostra a opção da beta e o acesso às notas do projeto sem interagir com o servidor.
use std::time::Instant;

use gpui_kit::{
    component::{Sizable, button::Button, checkbox::Checkbox, switch::Switch},
    *,
};

use crate::{app, i18n::{tr, tr_shared}, theme};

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

pub(super) fn team(
    started: Instant,
    width: Pixels,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let reviewed = if cx.reduce_motion() {
        true
    } else {
        let time = started.elapsed().as_secs_f32() % 6.;
        let reviewed = time >= 2.4;
        super::repaint_in(if reviewed { 6. - time } else { 2.4 - time }, window, cx);
        reviewed
    };
    let (title, label) = if reviewed {
        ("memory_team_review", "memory_team_publish")
    } else {
        ("memory_team_draft", "memory_team_preview")
    };
    let button = Button::new("news-team-action")
        .tab_stop(false)
        .small()
        .outline()
        .label(tr_shared(label, &[]));
    let row = app::setting_row_plain(
        true,
        tr_shared(title, &[]),
        div().child(tr_shared("memory_team_example", &[])),
        true,
        button.into_any_element(),
    );
    preview("news-memory-team", width, row)
}

/// Um hábito que se repete passa de "em observação" a valer.
pub(super) fn habits(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let active = cx.reduce_motion() || {
        let time = started.elapsed().as_secs_f32() % 6.;
        let active = time >= 2.4;
        super::repaint_in(if active { 6. - time } else { 2.4 - time }, window, cx);
        active
    };
    let state = crate::i18n::tr(if active { "habits_active" } else { "habits_watching" });
    let percent = crate::i18n::tr("habits_confidence").replace("{n}", if active { "70%" } else { "50%" });
    let mark = div().text_sm().text_color(if active { theme::success() } else { theme::warning() }).child(state);
    let row = app::setting_row_plain(true, tr_shared("memory_habits_example", &[]), div().child(percent), true, mark.into_any_element());
    preview("news-memory-habits", width, row)
}

/// A opção liga, e a nota que serve chega junto com a mensagem.
pub(super) fn each_message(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let on = ready(started, window, cx);
    let switch = Switch::new("news-each-message").tab_stop(false).checked(on);
    let option = app::setting_row_plain(
        true,
        tr("memory_page_each_message"),
        div().whitespace_normal().child(tr("memory_page_each_message_sub")),
        !on,
        switch.into_any_element(),
    );
    let note = on.then(|| {
        let title = tr_shared("memory_each_message_example", &[]);
        app::setting_row_plain(false, title, div().child(tr_shared("memory_each_message_example_note", &[])), true, div().into_any_element())
    });
    preview("news-memory-each-message", width, div().flex().flex_col().child(option).children(note))
}

pub(super) fn first_prompt(
    started: Instant,
    width: Pixels,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let checked = if cx.reduce_motion() {
        false
    } else {
        let time = started.elapsed().as_secs_f32() % 6.;
        let checked = time >= 2.4;
        super::repaint_in(if checked { 6. - time } else { 2.4 - time }, window, cx);
        checked
    };
    let row = div()
        .p_4()
        .flex()
        .flex_col()
        .gap_2()
        .text_color(theme::text())
        .child(
            Checkbox::new("news-first-prompt")
                .tab_stop(false)
                .checked(checked)
                .label(tr_shared("memory_first_prompt_title", &[])),
        )
        .child(
            div()
                .whitespace_normal()
                .text_sm()
                .text_color(theme::muted())
                .child(tr_shared("memory_first_prompt_hint", &[])),
        )
        .child(
            div().flex().child(
                Button::new("news-first-prompt-confirm")
                    .tab_stop(false)
                    .small()
                    .outline()
                    .label(tr_shared("memory_semantic_confirm", &[])),
            ),
        );
    preview("news-first-prompt-preview", width, row)
}

pub(super) fn semantic(
    started: Instant,
    width: Pixels,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let ready = ready(started, window, cx);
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

    preview_action(
        "news-memory-semantic",
        width,
        tr_shared("memory_semantic_title", &[]),
        description,
        label,
    )
}

pub(super) fn sync(
    started: Instant,
    width: Pixels,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let delivered = ready(started, window, cx);
    let description = tr_shared(
        "memory_sync_progress",
        &[
            ("confirmed", if delivered { "10" } else { "8" }),
            ("pending", if delivered { "0" } else { "2" }),
        ],
    );
    preview_action(
        "news-memory-sync",
        width,
        tr_shared("memory_sync_news", &[]),
        description,
        "memory_sync_retry",
    )
}

fn ready(started: Instant, window: &mut Window, cx: &mut App) -> bool {
    if cx.reduce_motion() {
        true
    } else {
        let time = started.elapsed().as_secs_f32() % 6.;
        let ready = time >= 2.4;
        super::repaint_in(if ready { 6. - time } else { 2.4 - time }, window, cx);
        ready
    }
}

fn preview_action(
    id: &'static str,
    width: Pixels,
    title: String,
    description: String,
    label: &str,
) -> AnyElement {
    let control = Button::new("news-memory-action")
        .tab_stop(false)
        .small()
        .outline()
        .label(tr_shared(label, &[]));
    let row = app::setting_row_plain(
        true,
        title,
        div().whitespace_normal().child(description),
        true,
        control.into_any_element(),
    );
    preview(id, width, row)
}

fn preview(id: &'static str, width: Pixels, row: Div) -> AnyElement {
    div()
        .id(id)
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
