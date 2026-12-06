//! `temas-prontos`: a galeria de temas da Aparência, com a escolha passando por cada tema e a janela trocando de cara.

use std::time::Instant;
use gpui_kit::{component::ActiveTheme, prelude::FluentBuilder, *};
use crate::theme;

/// Os seis temas novos, na ordem da galeria.
const SHOWN: [&str; 6] = ["tokyo-night", "dark", "claro", "claude", "fiorde", "vidro"];
/// Quanto cada tema fica escolhido.
const STEP: f32 = 1.4;
const CYCLE: f32 = STEP * SHOWN.len() as f32;

/// O tema escolhido no instante `t` do ciclo.
fn chosen(t: f32) -> usize { ((t % CYCLE) / STEP) as usize % SHOWN.len() }

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: quadro parado no Claude, o que mais muda de cara.
    let pick = if cx.reduce_motion() { 2 } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(STEP - t % STEP, window, cx);
        chosen(t)
    };
    let themes: Vec<_> = SHOWN.iter().filter_map(|id| hangar_themes::builtin::get(id)).collect();
    let compact = width < px(300.);
    let cards = div().flex().gap(px(6.)).children(themes.iter().enumerate().map(|(i, t)| {
        let s = theme::theme_swatch(t);
        let family: SharedString = t.fonts.ui.clone().unwrap_or_else(|| theme::ui_font().to_owned()).into();
        div().flex_1().min_w_0().p(px(4.)).flex().flex_col().gap(px(4.)).rounded(px(10.)).border_2()
            .border_color(if i == pick { theme::accent() } else { transparent_black() })
            .child(theme::theme_art(&s, if compact { 26. } else { 38. }))
            .when(!compact, |el| el.child(div().truncate().font_family(family).text_size(px(11.)).text_color(theme::text()).child(t.name.clone())))
    }));
    let big = themes.get(pick).map(|t| {
        let s = theme::theme_swatch(t);
        let family: SharedString = t.fonts.ui.clone().unwrap_or_else(|| theme::ui_font().to_owned()).into();
        div().relative().child(theme::theme_art(&s, if compact { 40. } else { 96. }))
            .when(!compact, |el| el.child(div().absolute().left(px(14.)).bottom(px(10.)).font_family(family).text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD).text_color(s.text).child(t.name.clone())))
    });
    div().id("news-ready-themes").w_full().p(px(12.)).flex().flex_col().gap(px(10.)).rounded(px(9.)).border_1()
        .border_color(theme::border().alpha(0.06)).bg(cx.theme().background)
        .child(cards).children(big).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_choice_walks_every_theme_and_starts_over() {
        assert_eq!((0..6).map(|i| chosen(i as f32 * STEP + 0.1)).collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5]);
        assert_eq!(chosen(CYCLE + 0.1), 0);
        assert!(SHOWN.iter().all(|id| hangar_themes::builtin::get(id).is_some()), "todo tema da animação é embutido");
    }
}
