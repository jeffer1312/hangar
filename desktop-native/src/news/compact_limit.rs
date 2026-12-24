//! `limite-do-autocompact`: a conversa é compactada cedo, o limite sobe no slider e o risco da barra anda junto.

use std::time::Instant;
use gpui_kit::{component::slider::{Slider, SliderState}, prelude::FluentBuilder, *};
use crate::{app::{self, chrome::ContextLevel}, i18n::{tr, tr_shared}, theme};

const CYCLE: f32 = 7.;
/// Quando o cartão abre e quando cada passo do slider chega: o limite que ele mostra, em milhares.
const STEPS: [(f32, i64); 5] = [(1.4, 400), (2.6, 450), (2.9, 500), (3.2, 550), (3.5, 600)];
/// Movimento reduzido: o limite já no lugar novo.
const STILL: f32 = 5.;
const WINDOW: i64 = 1000;
const USED: f64 = 198.;
const COMPACTED: u64 = 367_000;

/// O limite na tela no instante `t`; `None` antes de o cartão abrir.
fn frame(t: f32) -> Option<i64> { STEPS.iter().rev().find(|(at, _)| t >= *at).map(|(_, limit)| *limit) }

fn until_next_step(t: f32) -> f32 { STEPS.iter().map(|(at, _)| *at).chain([CYCLE]).find(|at| *at > t).unwrap_or(CYCLE) - t }

pub(super) fn render(started: Instant, _: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let t = if cx.reduce_motion() { STILL } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        t
    };
    let limit = frame(t);
    let line = app::compacted_line(app::compacted_text(COMPACTED, Some(1_000_000.)),
        Some(app::compact_change_button("news-compact-change", "compact_limit_change_limit").tab_stop(false).into_any_element()));
    let card = limit.map(|limit| {
        let slider = window.use_keyed_state("news-compact-slider", cx, |_, _| SliderState::new()
            .min(app::COMPACT_LIMIT_MIN as f32).max(app::COMPACT_LIMIT_MAX as f32).step(app::COMPACT_LIMIT_STEP as f32).default_value(STEPS[0].1 as f32));
        if slider.read(cx).value().start() != limit as f32 { slider.update(cx, |state, cx| state.set_value(limit as f32, window, cx)); }
        let at = app::compact_point(limit, Some(WINDOW)) as f64;
        let level = ContextLevel::new(USED / WINDOW as f64 * 100., Some(WINDOW as f64), Some(at));
        let line = tr_shared("ctx_compacts_at", &[("at", &format!("{at}k")), ("left", &format!("{}k", at - USED))]);
        div().w(px(340.)).max_w_full().p(px(10.)).rounded(px(10.)).border_1().border_color(theme::border()).bg(theme::popup_content_fill()).flex().flex_col()
            .child(app::context_gauge(Some(level), Some(tr("side_ctx_of").replace("{used}", "198k").replace("{total}", "1M")), Some(line), None))
            .child(div().mx(px(8.)).pt(px(10.)).border_t_1().border_color(theme::border())
                .child(app::compact_limit_face(Some(limit), Some(WINDOW), Slider::new(&slider).tab_stop(false).bg(theme::accent()).text_color(theme::text()).into_any_element())))
    });
    // Altura fixa no quadro com o cartão: a novidade não pula quando ele abre.
    div().id("news-compact-limit").relative().w_full().h(px(300.)).p(px(12.)).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.08)).overflow_hidden()
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .flex().flex_col().items_center().gap(px(10.))
        .child(line).when_some(card, |el, card| el.child(card))
        // Miniatura só leitura: nada aqui dentro recebe o mouse.
        .child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_card_opens_and_the_limit_climbs() {
        assert_eq!([0.5, 1.5, 3., STILL].map(frame), [None, Some(400), Some(500), Some(600)]);
        assert!((until_next_step(1.) - 0.4).abs() < 1e-4);
        assert!((until_next_step(6.) - 1.).abs() < 1e-4);
    }
}
