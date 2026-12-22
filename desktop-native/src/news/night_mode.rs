//! `modo-noite`: a hora do fim anda no mostrador até as 06:00 e a lua da barra vira a pílula "Até 06:00".

use std::time::Instant;
use gpui_kit::{assets::IconName, prelude::FluentBuilder, *};
use crate::{app::{Dial, chrome, dial_view, pill_face}, i18n::tr_shared, night, theme};

const CYCLE: f32 = 6.;
/// O ponto anda entre estes instantes.
const WALK: (f32, f32) = (0.6, 2.6);
/// Aqui o modo liga.
const TURNS_ON: f32 = 3.2;
/// Minutos do dia: começo da noite, de onde o ponto sai e onde para.
const START: f32 = 23. * 60. + 40.;
const FROM: f32 = 3. * 60.;
const TO: f32 = 6. * 60.;
/// Passo do redesenho enquanto o ponto anda.
const STEP: f32 = 1. / 30.;

/// Quadro no instante `t` do ciclo: onde está a hora do fim e se o modo já ligou.
fn frame(t: f32) -> (f32, bool) {
    let x = ((t - WALK.0) / (WALK.1 - WALK.0)).clamp(0., 1.);
    (FROM + (TO - FROM) * x * x * (3. - 2. * x), t >= TURNS_ON)
}

/// Segundos até o quadro mudar: parado fora do trecho em que o ponto anda.
fn until_next_step(t: f32) -> f32 {
    if (WALK.0..WALK.1).contains(&t) { return STEP; }
    [WALK.0, TURNS_ON, CYCLE].into_iter().find(|at| *at > t).unwrap_or(CYCLE) - t
}

/// Abaixo desta largura (o cartão deitado do "Atualizar?") só cabe o quarto do mostrador por onde o ponto anda.
const COMPACT_BELOW: f32 = 240.;

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: quadro parado com o modo ligado.
    let (end, on) = if cx.reduce_motion() { (TO, true) } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let left = night::dial_share(START, (end / 5.).round() * 5.) * 24. * 3600.;
    let dial = Dial { start: START, now: on.then_some(START), end, grown: 1. };
    let face = |side: f32| dial_view(dial, side, on.then(|| tr_shared("night_left_label", &[])), night::duration(f64::from(left.round())));
    let button = if on {
        div().h(px(26.)).pl(px(8.)).pr(px(10.)).rounded_full().bg(theme::accent_dim()).flex().items_center()
            .child(pill_face(tr_shared("night_until", &[("time", "06:00")])))
    } else {
        div().size(px(28.)).rounded(px(6.)).bg(theme::hover()).flex().items_center().justify_center()
            .child(chrome::small_icon(IconName::Moon, 16., theme::muted()))
    };
    let compact = width < px(COMPACT_BELOW);
    div().id("news-night-mode").relative().overflow_hidden().border_1().border_color(theme::border().alpha(0.07)).bg(theme::inset())
        .when(compact, |el| el.w(width).h(px(74.)).rounded(px(8.))
            .child(div().absolute().top(px(4.)).right(px(8.)).child(face(120.))))
        .when(!compact, |el| el.w_full().h(px(214.)).rounded(px(9.)).flex().items_center().justify_center().child(face(180.)))
        .child(div().absolute().map(|el| if compact { el.left(px(8.)).top(px(8.)) } else { el.right(px(14.)).top(px(12.)) }).child(button))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn the_hour_walks_to_the_end_before_the_mode_turns_on() {
        assert_eq!(frame(0.), (FROM, false));
        let (half, on) = frame((WALK.0 + WALK.1) / 2.);
        assert!(half > FROM && half < TO && !on);
        assert_eq!(frame(WALK.1), (TO, false));
        assert_eq!(frame(TURNS_ON), (TO, true));
    }

    #[test]
    fn the_still_stretches_ask_for_no_frames() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.2), 0.4) && close(until_next_step(1.), STEP));
        assert!(close(until_next_step(2.8), 0.4) && close(until_next_step(4.), 2.));
    }
}
