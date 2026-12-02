//! `hooks-no-codex`: a lista dos hooks do Claude começa desligada no Codex, e a pessoa liga um deles.

use std::time::Instant;
use gpui_kit::{component::switch::Switch, *};
use crate::{app, theme};

const CYCLE: f32 = 5.;
/// A chave do primeiro hook liga.
const FLIP: f32 = 1.8;

fn until_next_step(t: f32) -> f32 {
    [FLIP, CYCLE].into_iter().find(|step| *step > t).unwrap_or(CYCLE) - t
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: quadro parado com o hook ligado.
    let on = if cx.reduce_motion() { true } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        t >= FLIP
    };
    let row = |id: &'static str, name: &str, event: &str, matcher: Option<&str>, on: bool| app::codex_hook_row(name,
        app::codex_hook_moment(event, matcher), None, Switch::new(id).checked(on).accessibility_label(name.to_owned()).tab_stop(false));
    div().id("news-codex-hooks").relative().w(width).p(px(14.)).rounded(px(9.)).border_1()
        .border_color(theme::border().alpha(0.06)).overflow_hidden().text_color(theme::text())
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .flex().flex_col().gap_2()
        .child(app::codex_hooks_header(Some((usize::from(on), 2))))
        .child(div().flex().flex_col()
            .child(row("news-codex-hooks-first", "rtk hook claude", "PreToolUse", Some("Bash"), on))
            .child(row("news-codex-hooks-second", "resposta-pt.py", "Stop", None, false)))
        // Miniatura só leitura: nada aqui dentro recebe o mouse.
        .child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn repaint_waits_for_the_next_step() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.8), 1.));
        assert!(close(until_next_step(2.), 3.));
    }
}
