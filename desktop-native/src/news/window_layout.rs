//! `folha-unica`: a miniatura da Aparência alterna entre a folha única e as divisórias.

use std::time::Instant;

use gpui_kit::*;

use crate::{app, appearance::WindowLayout, i18n::tr, theme};

const STEP: f32 = 2.6;

fn layout_at(t: f32) -> WindowLayout { if (t / STEP) as usize % 2 == 0 { WindowLayout::Sheet } else { WindowLayout::Divided } }

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let layout = if cx.reduce_motion() { WindowLayout::Sheet } else {
        let t = started.elapsed().as_secs_f32();
        super::repaint_in(STEP - t % STEP, window, cx);
        layout_at(t)
    };
    let name = tr(if layout == WindowLayout::Sheet { "settings_window_layout_sheet" } else { "settings_window_layout_divided" });
    // O cartão compacto da atualização reserva menos que a largura cheia da miniatura.
    let mini = (f32::from(width) - 36.).clamp(0., 260.);
    div().w(width).p(px(18.)).flex().flex_col().items_center().gap(px(10.)).rounded(px(9.)).bg(theme::inset())
        .child(app::window_layout_thumbnail(layout, mini, mini * 150. / 260.))
        .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(name))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn both_layouts_take_turns_and_the_cycle_restarts() {
        assert_eq!([0.5, 1.5, 2.5].map(|n| layout_at(n * STEP)), [WindowLayout::Sheet, WindowLayout::Divided, WindowLayout::Sheet]);
    }
}
