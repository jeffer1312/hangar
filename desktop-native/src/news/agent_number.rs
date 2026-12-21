//! `numero-de-agente`: no seletor "Número" a aba do agente é escolhida e já conectada; o cartão dele mostra os números da
//! semana, e a aprovação que chega pelo código soma uma.

use std::time::Instant;
use gpui_kit::*;
use crate::{app, i18n::tr_shared, theme};

const CYCLE: f32 = 7.;
/// A aba do agente é escolhida e o cartão dele aparece.
const PICK: f32 = 1.4;
/// Chega uma aprovação pelo código: pedidos e aprovações sobem um.
const APPROVE: f32 = 4.;
/// Movimento reduzido: o agente conectado, já com a aprovação contada.
const STILL: f32 = 5.;
/// O pessoal como o servidor manda, já mascarado.
const PERSONAL: &str = "+55 64 •••••-1234";
/// O de agente como a aba e o cartão mascaram.
const AGENT: &str = "+55 64 9999••9876";
/// Abaixo desta largura (o cartão deitado do "Atualizar?") fica só o seletor.
const COMPACT_BELOW: f32 = 240.;
const STAGE_HEIGHT: f32 = 270.;
const COMPACT_HEIGHT: f32 = 74.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Frame { agent: bool, approved: bool }

fn frame(t: f32) -> Frame { Frame { agent: t >= PICK, approved: t >= APPROVE } }

/// Segundos até o próximo instante em que o quadro muda: o roteiro anda em degraus, não a cada quadro.
fn until_next_step(t: f32) -> f32 {
    [PICK, APPROVE, CYCLE].into_iter().filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let f = if cx.reduce_motion() { frame(STILL) } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let agent = f.agent.then(|| (theme::success(), AGENT.to_owned()));
    let picker = app::whatsapp_number_picker(f.agent, (theme::success(), Some(PERSONAL.to_owned())), agent, cx, |button, _| button.tab_stop(false));
    let stage = div().id("news-agent-number").relative().w(width).p(px(12.)).rounded(px(12.)).border_1().border_color(theme::glass_border())
        .bg(theme::popup_fill(theme::raised())).overflow_hidden().flex().flex_col().gap_3();
    // Miniatura só leitura: nada responde ao mouse.
    let shield = div().absolute().top_0().left_0().size_full().block_mouse_except_scroll();
    if width < px(COMPACT_BELOW) {
        return stage.h(px(COMPACT_HEIGHT)).child(picker).child(shield).into_any_element();
    }
    let card = f.agent.then(|| {
        let (requests, approvals) = if f.approved { (13, 4) } else { (12, 3) };
        app::whatsapp_agent_status_card(false, tr_shared("whatsapp_agent_connected", &[]).replace("{number}", AGENT),
            tr_shared("whatsapp_agent_serving", &[]).replace("{machine}", "Hangar"),
            Some(app::whatsapp_agent_stat_tiles(requests, approvals, 1).into_any_element()))
    });
    stage.h(px(STAGE_HEIGHT)).child(picker).children(card).child(shield).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn the_agent_tab_is_picked_and_then_an_approval_is_counted() {
        assert_eq!(frame(0.5), Frame { agent: false, approved: false });
        assert_eq!(frame(1.5), Frame { agent: true, approved: false });
        assert_eq!(frame(3.9), Frame { agent: true, approved: false });
        assert_eq!(frame(4.1), Frame { agent: true, approved: true });
        assert_eq!(frame(STILL), Frame { agent: true, approved: true });
    }

    #[test]
    fn repaint_waits_for_the_next_step() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.5), 0.9));
        assert!(close(until_next_step(2.), 2.));
        assert!(close(until_next_step(5.), 2.));
    }

    #[test]
    fn the_news_file_finds_the_animation() {
        assert!(super::super::animation("numero-de-agente").is_some(), "o `animacao:` da novidade não acha a animação");
    }
}
