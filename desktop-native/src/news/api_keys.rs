//! `chaves-api`: cadastra o provedor uma vez em Chaves de API e seleciona direto nos recursos compatíveis.

use std::{cell::Cell, time::{Duration, Instant}};
use gpui_kit::{assets::IconName, prelude::FluentBuilder, *};
use crate::{app::chrome, i18n::tr_shared, theme};

const CYCLE: f32 = 6.;
const LINKED: f32 = 2.6;

thread_local! {
    static NEXT_REPAINT: Cell<Option<Instant>> = const { Cell::new(None) };
}

fn until_next_step(t: f32) -> f32 {
    [LINKED, CYCLE].into_iter().filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

fn schedule_repaint(t: f32, window: &mut Window, cx: &mut App) {
    let at = Instant::now() + Duration::from_secs_f32(until_next_step(t)) + Duration::from_millis(5);
    if NEXT_REPAINT.get().is_some_and(|next| next > Instant::now() && next <= at) {
        return;
    }
    NEXT_REPAINT.set(Some(at));
    window.spawn(cx, async move |cx| {
        cx.background_executor().timer(at.saturating_duration_since(Instant::now())).await;
        let _ = cx.update(|window, _| window.refresh());
    }).detach();
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let linked = if cx.reduce_motion() {
        true
    } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        schedule_repaint(t, window, cx);
        t >= LINKED
    };
    let compact = width < px(240.);
    let pad = if compact { 8. } else { 14. };
    let height = if compact { 64. } else { 154. };

    let chip = |text: String, active: bool| {
        div()
            .px(px(7.))
            .py(px(2.))
            .rounded_full()
            .border_1()
            .border_color(if active { theme::accent() } else { theme::border() })
            .bg(if active { theme::accent_dim() } else { theme::inset() })
            .text_xs()
            .text_color(if active { theme::accent_text() } else { theme::muted() })
            .child(text)
    };

    let key_row = div()
        .w_full()
        .p(px(if compact { 8. } else { 12. }))
        .rounded(px(9.))
        .border_1()
        .border_color(theme::border())
        .bg(theme::boxed())
        .flex()
        .items_start()
        .gap(px(10.))
        .child(
            div()
                .size(px(if compact { 26. } else { 32. }))
                .flex_shrink_0()
                .rounded(px(8.))
                .border_1()
                .border_color(theme::border())
                .bg(theme::inset())
                .flex()
                .items_center()
                .justify_center()
                .font_family(theme::MONO)
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .child("OR"),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(tr_shared("api_keys_provider_openrouter", &[])))
                        .child(div().font_family(theme::MONO).text_xs().text_color(theme::muted()).child("••••7K4M")),
                )
                .when(!compact, |el| {
                    el.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(5.))
                            .mt(px(3.))
                            .child(chip(tr_shared("api_keys_feature_memory_semantic", &[]), linked))
                            .child(chip(tr_shared("api_keys_feature_jev_aux", &[]), linked))
                            .child(chip(tr_shared("api_keys_feature_voice_org", &[]), linked)),
                    )
                }),
        );

    let selector = (!compact).then(|| {
        div()
            .w_full()
            .px(px(12.))
            .py(px(9.))
            .rounded(px(8.))
            .border_1()
            .border_color(if linked { theme::accent() } else { theme::border() })
            .bg(theme::boxed())
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(div().text_xs().text_color(theme::muted()).child(tr_shared("api_keys_semantic_key_label", &[])))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_xs()
                    .text_color(if linked { theme::text() } else { theme::muted() })
                    .child(chrome::small_icon(IconName::Key, 12., if linked { theme::accent_text() } else { theme::muted() }))
                    .child(if linked {
                        format!("{} (••••7K4M)", tr_shared("api_keys_provider_openrouter", &[]))
                    } else {
                        tr_shared("api_keys_semantic_disabled", &[])
                    }),
            )
    });

    div()
        .id("news-api-keys")
        .w(width)
        .p(px(pad))
        .rounded(px(9.))
        .border_1()
        .border_color(theme::border().alpha(0.06))
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .text_color(theme::text())
        .child(
            div()
                .h(px(height))
                .overflow_hidden()
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(8.))
                .child(key_row)
                .children(selector),
        )
        .into_any_element()
}
