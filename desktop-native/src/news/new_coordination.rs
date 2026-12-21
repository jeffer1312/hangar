//! `nova-coordenacao`: pílula flutuante no canto inferior esquerdo abrindo o painel de coordenação
//! com abas sublinhadas e linha do tempo bilateral (alinhada ao layout real).
use std::{cell::Cell, time::{Duration, Instant}};
use gpui_kit::{assets::IconName, prelude::FluentBuilder, *};
use crate::{app::{chrome, floating_pill}, i18n::tr_shared, theme};

const CYCLE: f32 = 7.0;
const OPEN_AT: f32 = 2.4;
const CLOSE_AT: f32 = 5.8;

fn is_open_at(t: f32) -> bool {
    (OPEN_AT..CLOSE_AT).contains(&t)
}

fn until_next_step(t: f32) -> f32 {
    [OPEN_AT, CLOSE_AT, CYCLE]
        .into_iter()
        .filter(|b| *b > t)
        .fold(CYCLE, f32::min)
        - t
}

thread_local! {
    static NEXT_REPAINT: Cell<Option<Instant>> = const { Cell::new(None) };
}

fn schedule_repaint(t: f32, window: &mut Window, cx: &mut App) {
    let at = Instant::now() + Duration::from_secs_f32(until_next_step(t)) + Duration::from_millis(10);
    if NEXT_REPAINT.get().is_some_and(|next| next > Instant::now() && next <= at) { return; }
    NEXT_REPAINT.set(Some(at));
    window.spawn(cx, async move |cx| {
        cx.background_executor().timer(at.saturating_duration_since(Instant::now())).await;
        let _ = cx.update(|window, _| window.refresh());
    }).detach();
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let open = if cx.reduce_motion() {
        true
    } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        schedule_repaint(t, window, cx);
        is_open_at(t)
    };
    let compact = width < px(280.);
    let stage_h = if compact { px(118.) } else { px(216.) };

    let main_reply = div()
        .px(px(12.))
        .py(px(8.))
        .rounded(px(10.))
        .bg(theme::hover())
        .border_1()
        .border_color(theme::border())
        .text_size(px(if compact { 10.5 } else { 12.5 }))
        .text_color(theme::text())
        .child(tr_shared("news_coord_sample_final", &[]));

    let child_name = tr_shared("news_coord_sample_child_name", &[]);
    let pill = floating_pill("news-coord-pill", theme::border_strong(), cx)
        .tab_stop(false)
        .pl(px(10.))
        .pr(px(10.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(svg().path(crate::GROUP_GLYPH).size(px(14.)).flex_shrink_0().text_color(theme::text()))
                .child(div().text_size(px(11.5)).font_weight(FontWeight::MEDIUM).text_color(theme::text())
                    .child(tr_shared("coord_pill_children_many", &[("n", "2")])))
                .child(div().size(px(6.)).rounded_full().bg(theme::accent()))
                .child(div().text_size(px(11.)).text_color(theme::accent_text())
                    .child(tr_shared("coord_pill_working_one", &[])))
                .when(!compact, |el| {
                    el.child(div().w(px(1.)).h(px(10.)).bg(theme::border_strong()))
                        .child(chrome::small_icon(IconName::EyeOff, 11.5, theme::muted()))
                        .child(div().text_size(px(11.)).text_color(theme::muted())
                            .child(tr_shared("coord_pill_messages_many", &[("n", "3")])))
                })
                .child(chrome::small_icon(IconName::ChevronUp, 11.5, theme::muted())),
        );

    let panel = div()
        .w(px(if compact { 215. } else { 320. }))
        .rounded(px(11.))
        .border_1()
        .border_color(theme::glass_border())
        .bg(theme::popup_fill(theme::raised()))
        .shadow(theme::popover_shadow())
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(11.))
                .pt(px(8.))
                .pb(px(5.))
                .child(svg().path(crate::GROUP_GLYPH).size(px(13.)).flex_shrink_0().text_color(theme::text()))
                .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr_shared("coord_panel_title", &[])))
                .child(div().flex_1())
                .when(!compact, |el| {
                    el.child(div().text_size(px(10.5)).text_color(theme::muted())
                        .child(tr_shared("coord_panel_hidden_many", &[("n", "3")])))
                }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(11.))
                .border_b_1()
                .border_color(theme::border())
                .child(
                    div()
                        .pb(px(5.))
                        .border_b_2()
                        .border_color(theme::accent())
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text())
                        .child(tr_shared("coord_panel_tab_all", &[])),
                )
                .child(
                    div()
                        .pb(px(5.))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .text_size(px(11.))
                        .text_color(theme::muted())
                        .child(div().size(px(5.5)).rounded_full().bg(theme::success_text()))
                        .child(child_name.clone()),
                ),
        )
        .child(
            div()
                .px(px(11.))
                .py(px(7.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .relative()
                        .flex()
                        .items_start()
                        .gap(px(7.))
                        .when(!compact, |el| {
                            el.child(div().absolute().left(px(8.5)).top(px(20.)).bottom(px(-8.)).w(px(1.)).bg(theme::border_strong()))
                        })
                        .child(
                            div()
                                .size(px(18.))
                                .rounded_full()
                                .bg(theme::border_strong())
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(chrome::small_icon(IconName::ArrowLeft, 10., theme::text())),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(1.))
                                .child(div().text_size(px(10.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::accent_text())
                                    .child(format!("{child_name} → {}", tr_shared("coord_panel_role_coordinator", &[]))))
                                .child(div().text_size(px(11.)).text_color(theme::text()).truncate()
                                    .child(tr_shared("news_coord_sample_child", &[]))),
                        ),
                )
                .when(!compact, |el| {
                    el.child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(7.))
                            .child(
                                div()
                                    .size(px(18.))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(theme::border_strong())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(chrome::small_icon(IconName::FileText, 10., theme::muted())),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.))
                                    .child(div().text_size(px(10.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text())
                                        .child(tr_shared("coord_panel_dir_internal", &[])))
                                    .child(div().text_size(px(11.)).text_color(theme::muted()).truncate()
                                        .child(tr_shared("news_coord_sample_internal", &[]))),
                            ),
                    )
                }),
        );

    div()
        .id("news-new-coordination")
        .relative()
        .w(width)
        .h(stage_h)
        .p(px(12.))
        .rounded(px(10.))
        .border_1()
        .border_color(theme::border())
        .bg(theme::inset())
        .overflow_hidden()
        .font_family(theme::ui_font())
        .child(main_reply)
        .child(
            div()
                .absolute()
                .left(px(12.))
                .bottom(px(10.))
                .child(if open { panel.into_any_element() } else { pill.into_any_element() }),
        )
        .into_any_element()
}
