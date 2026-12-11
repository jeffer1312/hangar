//! `comparacao-em-pagina`: na barra do navegador da sessão, "Marcar antes"; a página muda; "Comparar" fecha o par; e a
//! comparação em página mostra antes e depois com a cortina e o que mudou marcado no próprio HTML.

use std::time::Instant;
use gpui_kit::{assets::IconName, component::{Icon, Sizable, button::{Button, ButtonVariants}}, prelude::FluentBuilder, *};
use crate::{i18n::tr_shared, theme};

const CYCLE: f32 = 7.4;
/// 0 = "Marcar antes", 1 = página mudada e "Comparar", 2 = a comparação em página.
const TRANSITIONS: [f32; 2] = [2.2, 4.4];
/// Movimento reduzido: quadro parado na comparação, que explica o recurso.
const STILL: usize = 2;
const COMPACT_BELOW: f32 = 360.;

fn step_at(t: f32) -> usize { TRANSITIONS.partition_point(|at| *at <= t) }

/// A barra do navegador da sessão com o botão do dono, como em `BrowserPanel::visual_mark_button`.
fn toolbar(marked: bool, compact: bool) -> Div {
    let (label, icon) = if marked { ("visual_compare_now", IconName::Check) } else { ("visual_mark_before", IconName::Image) };
    let button = Button::new("news-visual-mark").xsmall().tab_stop(false)
        .icon(Icon::new(icon).size(px(13.))).label(tr_shared(label, &[]));
    let button = if marked { button.primary() } else { button.ghost() };
    div().flex_shrink_0().flex().items_center().gap_1().px(px(if compact { 4. } else { 8. })).py(px(if compact { 3. } else { 5. }))
        .border_b_1().border_color(theme::border())
        .child(div().flex_1().min_w_0().px(px(6.)).py(px(2.)).rounded(px(5.)).bg(theme::background()).border_1().border_color(theme::border())
            .truncate().text_size(px(if compact { 9. } else { 10.5 })).font_family(theme::MONO).text_color(theme::muted())
            .child("localhost:5173/pedidos"))
        .child(div().rounded(px(6.)).border_1().border_color(theme::accent()).bg(theme::accent().opacity(0.14)).child(button))
}

/// A página de exemplo: barra lateral, título, o botão de novo pedido (verde depois) e a tabela.
fn page(after: bool, marks: bool, compact: bool) -> Div {
    let mark = |el: Div, on: bool| el.when(on && marks, |el| el.border_2().border_color(rgb(0xff5c9e)).bg(rgba(0xff5c9e22)));
    let row = |w: f32| div().h(px(if compact { 4. } else { 7. })).w(relative(w)).rounded(px(2.)).bg(theme::border());
    div().flex_1().min_w_0().h_full().flex().bg(theme::background())
        .child(div().w(relative(0.22)).h_full().bg(theme::surface()).border_r_1().border_color(theme::border()))
        .child(div().flex_1().min_w_0().p(px(if compact { 4. } else { 8. })).flex().flex_col().gap(px(if compact { 3. } else { 6. }))
            .child(div().flex().items_center().justify_between()
                .child(div().h(px(if compact { 5. } else { 9. })).w(relative(0.35)).rounded(px(2.)).bg(theme::text().opacity(0.7)))
                .child(mark(div().h(px(if compact { 7. } else { 13. })).w(relative(0.28)).rounded(px(4.))
                    .bg(if after { rgb(0x1f9d55).into() } else { theme::border() }), after)))
            .when(after, |el| el.child(mark(div().flex().gap(px(4.)).children((0..3).map(|_| div().h(px(if compact { 4. } else { 7. })).w(relative(0.2)).rounded(px(3.)).bg(theme::border()))), true)))
            .children((0..4).map(move |i| row(if i % 2 == 0 { 0.9 } else { 0.75 }))))
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let step = if cx.reduce_motion() { STILL } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        let step = step_at(t);
        super::repaint_in(TRANSITIONS.get(step).copied().unwrap_or(CYCLE) - t, window, cx);
        step
    };
    let compact = width < px(COMPACT_BELOW);
    let stage = div().id("news-visual-page").relative().w(width).h(px(if compact { 104. } else { 268. }))
        .rounded(px(9.)).border_1().border_color(theme::border().alpha(0.08)).overflow_hidden().p(px(if compact { 6. } else { 12. }))
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)));
    let shield = div().absolute().top_0().left_0().size_full().block_mouse_except_scroll();
    let frame = div().size_full().rounded(px(8.)).border_1().border_color(theme::border()).bg(theme::surface()).overflow_hidden().flex().flex_col();
    let body = if step < 2 {
        frame.child(toolbar(step == 1, compact)).child(div().flex_1().min_h_0().flex().child(page(step == 1, false, compact)))
    } else {
        let head = div().flex_shrink_0().flex().items_center().gap_2().px(px(8.)).py(px(4.)).border_b_1().border_color(theme::border())
            .child(Button::new("news-visual-page-btn").outline().xsmall().tab_stop(false).icon(IconName::Code).label(tr_shared("visual_page", &[])))
            .when(!compact, |el| el.child(Button::new("news-visual-browser-btn").ghost().xsmall().tab_stop(false).icon(IconName::Globe)
                .label(tr_shared("visual_open_browser", &[]))))
            .child(div().flex_1())
            .child(div().text_size(px(10.)).text_color(rgb(0xff5c9e)).child(tr_shared("visual_html_changed", &[("count", "3")])));
        let split = div().flex_1().min_h_0().relative().flex()
            .child(page(false, false, compact))
            .child(div().w(px(2.)).h_full().bg(theme::text()))
            .child(page(true, true, compact));
        frame.child(head).child(split)
    };
    stage.child(body).child(shield).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_page_comparison_animation_marks_then_compares_then_shows_the_page() {
        assert_eq!([0.5, 3.0, 6.0].map(step_at), [0, 1, 2]);
    }
}
