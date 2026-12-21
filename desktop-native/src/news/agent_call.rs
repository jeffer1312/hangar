//! `ligacao-do-assistente`: no cartão "Ligação" a voz passa de Gemini a Codex, com a conta, e o "Ligar para mim quando
//! for urgente" liga.

use std::time::Instant;
use gpui_kit::*;
use hangar_api::assistant::CallVoice;
use crate::{app, i18n::tr, theme};

const CYCLE: f32 = 6.5;
/// A voz passa a Codex e a conta aparece no lugar da nota.
const CODEX: f32 = 1.6;
/// O interruptor do urgente liga.
const URGENT: f32 = 3.4;
/// Movimento reduzido: Codex escolhido e o urgente ligado.
const STILL: f32 = 5.;
/// Abaixo desta largura (o cartão deitado do "Atualizar?") o cartão fica preso ao pé, com o interruptor à vista.
const COMPACT_BELOW: f32 = 240.;
const COMPACT_HEIGHT: f32 = 74.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Frame { codex: bool, urgent: bool }

fn frame(t: f32) -> Frame { Frame { codex: t >= CODEX, urgent: t >= URGENT } }

/// Segundos até o próximo instante em que o quadro muda: o roteiro anda em degraus, não a cada quadro.
fn until_next_step(t: f32) -> f32 {
    [CODEX, URGENT, CYCLE].into_iter().filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let f = if cx.reduce_motion() { frame(STILL) } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let (voice, detail) = if f.codex {
        (CallVoice::Codex, app::whatsapp_call_account_button(&tr("assistant_engines_default"), false).tab_stop(false).into_any_element())
    } else {
        (CallVoice::Gemini, app::whatsapp_call_gemini_note())
    };
    let card = app::whatsapp_call_card(Some(voice), false, None, detail, f.urgent, |option, _| option.tab_stop(false), |_, _, _| {}, window, cx);
    let stage = div().id("news-agent-call").relative().w(width).rounded(px(12.)).overflow_hidden();
    // Miniatura só leitura: nada responde ao mouse.
    let shield = div().absolute().top_0().left_0().size_full().block_mouse_except_scroll();
    if width < px(COMPACT_BELOW) {
        return stage.h(px(COMPACT_HEIGHT)).border_1().border_color(theme::glass_border())
            .child(div().absolute().left_0().right_0().bottom_0().child(card)).child(shield).into_any_element();
    }
    stage.child(card).child(shield).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn the_voice_turns_to_codex_and_then_urgent_turns_on() {
        assert_eq!(frame(0.5), Frame { codex: false, urgent: false });
        assert_eq!(frame(1.7), Frame { codex: true, urgent: false });
        assert_eq!(frame(3.3), Frame { codex: true, urgent: false });
        assert_eq!(frame(3.5), Frame { codex: true, urgent: true });
        assert_eq!(frame(STILL), Frame { codex: true, urgent: true });
    }

    #[test]
    fn repaint_waits_for_the_next_step() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.5), 1.1));
        assert!(close(until_next_step(2.), 1.4));
        assert!(close(until_next_step(4.), 2.5));
    }

    #[test]
    fn the_news_file_finds_the_animation() {
        assert!(super::super::animation("ligacao-do-assistente").is_some(), "o `animacao:` da novidade não acha a animação");
    }
}
