//! `assistente`: a marca do botão da barra de cima gira enquanto o Assistente lê as integrações; o cartão de tarefa chega
//! com o número no botão, e o Iniciar abre a sessão e tira o cartão da contagem.

use std::time::{Duration, Instant};
use gpui_kit::{base::Selectable, *};
use hangar_api::assistant::{Card, CardBody, CardState};
use crate::{app, i18n::tr, theme};

const CYCLE: f32 = 6.5;
/// A rodada lê até aqui; aí o cartão chega e o número aparece no botão.
const ARRIVE: f32 = 1.6;
/// O Iniciar fica apertado até a sessão abrir.
const PRESS: f32 = 3.9;
const START: f32 = 4.4;
/// Movimento reduzido: o cartão esperando o Iniciar, que é o que a novidade promete.
const STILL: f32 = 3.;

/// Abaixo desta largura (o cartão deitado do "Atualizar?") fica só a barra com o botão.
const COMPACT_BELOW: f32 = 240.;
const STAGE_HEIGHT: f32 = 270.;
const COMPACT_HEIGHT: f32 = 74.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Frame { running: bool, card: bool, pressed: bool, started: bool }

fn frame(t: f32) -> Frame {
    Frame { running: t < ARRIVE, card: t >= ARRIVE, pressed: (PRESS..START).contains(&t), started: t >= START }
}

/// Segundos até o próximo instante em que o quadro muda: o roteiro anda em degraus, não a cada quadro.
fn until_next_step(t: f32) -> f32 {
    [ARRIVE, PRESS, START, CYCLE].into_iter().filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let (f, ping) = if cx.reduce_motion() { (frame(STILL), None) } else {
        let elapsed = started.elapsed().as_secs_f32();
        let t = elapsed % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        // O pulso do cartão novo conta da chegada nesta volta: o mesmo instante em todos os quadros dela.
        let lap = (elapsed / CYCLE).floor();
        let ping = (t >= ARRIVE).then(|| (lap as u64 + 1, started + Duration::from_secs_f32(lap * CYCLE + ARRIVE)));
        (frame(t), ping)
    };
    let count = usize::from(f.card && !f.started);
    let button = app::assistant_topbar_button(false, count, f.running, ping, true, cx).tab_stop(false);
    let bar = div().flex().justify_end().px(px(10.)).py(px(6.)).bg(theme::chrome()).border_b_1().border_color(theme::border().alpha(0.08))
        .child(button);
    let stage = div().id("news-assistant").relative().w(width).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.08))
        .overflow_hidden().text_color(theme::text()).flex().flex_col()
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)));
    // Miniatura só leitura: nada responde ao mouse.
    let shield = div().absolute().top_0().left_0().size_full().block_mouse_except_scroll();
    if width < px(COMPACT_BELOW) {
        return stage.h(px(COMPACT_HEIGHT)).child(bar).child(shield).into_any_element();
    }
    let card = f.card.then(|| {
        let card = Card {
            id: "news-assistant".into(),
            body: CardBody::Task { title: tr("assistant_onb_3_card_title"), context: tr("assistant_onb_3_card_body"), cwd: None,
                provider: Some("claude".into()), links: Vec::new(), machine: None, model: None, effort: None, account: None, send_to: None,
                reasons: Default::default() },
            state: if f.started { CardState::Started } else { CardState::Open },
            error: None,
            session: None,
            opened: None,
            dismissed: None,
            dismissal: None,
            topic_key: None,
            expires_at: None,
            expired_at: None,
            superseded_by: None,
        };
        app::assistant_card_view(&card, false, None, |hide, go| [hide.tab_stop(false), go.tab_stop(false).selected(f.pressed)])
    });
    stage.h(px(STAGE_HEIGHT)).child(bar).child(div().flex_1().min_h_0().pt(px(6.)).children(card)).child(shield).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn round_reads_then_the_card_arrives_and_start_opens_the_session() {
        assert_eq!(frame(0.5), Frame { running: true, card: false, pressed: false, started: false });
        assert_eq!(frame(2.), Frame { running: false, card: true, pressed: false, started: false });
        assert_eq!(frame(4.), Frame { running: false, card: true, pressed: true, started: false });
        assert_eq!(frame(5.), Frame { running: false, card: true, pressed: false, started: true });
        assert_eq!(frame(STILL), Frame { running: false, card: true, pressed: false, started: false });
    }

    #[test]
    fn repaint_waits_for_the_next_step() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.5), 1.1));
        assert!(close(until_next_step(4.), 0.4));
        assert!(close(until_next_step(5.), 1.5));
    }
}
