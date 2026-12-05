//! `navegador-da-sessao`: o agente navega neste computador, o app sai do ar e o navegador passa para o da máquina da
//! sessão com o aviso, e "Trazer para cá" o devolve, com as partes da linha "O agente usa" da aba Navegador.

use std::time::Instant;
use gpui_kit::{prelude::FluentBuilder, *};
use crate::{app, theme};

const CYCLE: f32 = 7.5;
/// Passa para a máquina da sessão, e volta para este computador.
const TRANSITIONS: [f32; 2] = [2.5, 5.5];
/// Movimento reduzido: a troca automática, com o aviso.
const STILL: usize = 1;

fn step_at(t: f32) -> usize { TRANSITIONS.partition_point(|at| *at <= t) }

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let step = if cx.reduce_motion() { STILL } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        let step = step_at(t);
        super::repaint_in(TRANSITIONS.get(step).copied().unwrap_or(CYCLE) - t, window, cx);
        step
    };
    let session = step == 1;
    let picker = app::segments_preview("news-browser-use", &app::browser_use_labels(), session as usize, cx);
    div().id("news-browser-use").w(width).h(px(96.)).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06))
        .overflow_hidden().bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .flex().flex_col()
        // O seletor da prévia ocupa a largura do pai: preso à largura da tela real, o rótulo fica à vista.
        .child(app::browser_use_row(div().w(px(320.)).child(picker).into_any_element()))
        .when(session, |el| el.child(app::browser_use_moved(app::browser_use_take().tab_stop(false))))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_browser_moves_to_the_session_machine_and_comes_back() {
        assert_eq!([1., 3., 6.].map(step_at), [0, 1, 2]);
    }
}
