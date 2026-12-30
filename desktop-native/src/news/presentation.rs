//! `apresentacao-do-agente`: o cartão chega na conversa, o botão abre a apresentação e uma opção é escolhida.

use std::time::Instant;
use gpui_kit::{assets::IconName, component::{Sizable, button::{Button, ButtonVariants}}, prelude::FluentBuilder, *};
use crate::{app::presentation::{card, open_button}, i18n::tr_shared, theme};

const CYCLE: f32 = 7.2;
/// 0 = o cartão na conversa, 1 = a apresentação aberta no mapa, 2 = as opções, 3 = uma escolhida.
const TRANSITIONS: [f32; 3] = [2., 3.8, 5.];
/// Movimento reduzido: quadro parado no cartão, que é onde a pessoa começa.
const STILL: usize = 0;
const COMPACT_BELOW: f32 = 360.;

fn step_at(t: f32) -> usize { TRANSITIONS.partition_point(|at| *at <= t) }

fn bar(w: f32, h: f32) -> Div { div().h(px(h)).w(relative(w)).rounded(px(2.)).bg(theme::muted().opacity(0.4)) }

/// A cena do mapa: três peças ligadas.
fn map(compact: bool) -> Div {
    let node = |on: bool| div().w(relative(0.24)).h(px(if compact { 24. } else { 52. })).rounded(px(6.)).border_1()
        .border_color(if on { theme::accent() } else { theme::border() }).bg(theme::boxed()).p(px(if compact { 4. } else { 8. }))
        .flex().flex_col().gap(px(4.)).child(bar(0.7, 4.)).when(!compact, |el| el.child(bar(0.5, 4.)));
    let line = || div().flex_1().h(px(1.)).bg(theme::border());
    div().flex_1().flex().items_center().px(px(if compact { 8. } else { 20. }))
        .child(node(false)).child(line()).child(node(true)).child(line()).child(node(false))
}

/// A cena das decisões: duas opções; a segunda fica marcada.
fn options(picked: bool, compact: bool) -> Div {
    let option = |on: bool| div().flex_1().h(px(if compact { 34. } else { 84. })).rounded(px(8.)).border_1()
        .border_color(if on { theme::accent() } else { theme::border() }).bg(if on { theme::accent().opacity(0.14) } else { theme::boxed() })
        .p(px(if compact { 5. } else { 12. })).flex().flex_col().gap(px(5.)).child(bar(0.6, 5.)).child(bar(0.85, 4.));
    div().flex_1().flex().items_center().gap(px(if compact { 6. } else { 12. })).px(px(if compact { 8. } else { 20. }))
        .child(option(false)).child(option(picked))
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let step = if cx.reduce_motion() { STILL } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        let step = step_at(t);
        super::repaint_in(TRANSITIONS.get(step).copied().unwrap_or(CYCLE) - t, window, cx);
        step
    };
    let compact = width < px(COMPACT_BELOW);
    let stage = div().id("news-presentation").relative().w(width).h(px(if compact { 104. } else { 232. })).flex().flex_col().justify_center()
        .rounded(px(9.)).border_1().border_color(theme::border().alpha(0.08)).overflow_hidden().p(px(if compact { 6. } else { 14. }))
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)));
    let shield = div().absolute().top_0().left_0().size_full().block_mouse_except_scroll();
    let title = tr_shared("news_presentation_title", &[]);
    let body = if step == 0 {
        let button = open_button("news-presentation-open").tab_stop(false).when(compact, |b| b.xsmall());
        let detail = if compact { String::new() } else { tr_shared("page_presentation_scenes", &[("n", "3")]) };
        card("news-presentation-card", title, detail, Some(button.into_any_element())).into_any_element()
    } else {
        div().size_full().rounded(px(8.)).border_1().border_color(theme::border()).bg(theme::background()).overflow_hidden().flex().flex_col()
            .child(div().flex_shrink_0().px(px(10.)).py(px(if compact { 3. } else { 7. })).border_b_1().border_color(theme::border())
                .text_size(px(if compact { 10. } else { 12. })).text_color(theme::text()).child(title))
            .child(if step == 1 { map(compact) } else { options(step == 3, compact) })
            .when(!compact, |el| el.child(div().flex_shrink_0().flex().justify_end().px(px(10.)).py(px(6.)).border_t_1().border_color(theme::border())
                .child(Button::new("news-presentation-send").primary().xsmall().tab_stop(false).icon(IconName::ArrowUp).label(tr_shared("news_presentation_send", &[])))))
            .into_any_element()
    };
    stage.child(body).child(shield).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_card_opens_then_an_option_is_picked() {
        assert_eq!([0.5, 2.5, 4., 6.].map(step_at), [0, 1, 2, 3]);
    }
}
