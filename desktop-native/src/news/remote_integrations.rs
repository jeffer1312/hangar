//! `integracoes-entre-maquinas`: a seção "Em outras máquinas" das Integrações, com o Gmail que o notebook repassa a
//! esta máquina; o ponteiro aperta "Copiar para esta máquina" e a cópia chega. Desenhada com as vistas da tela real
//! (`app/integrations/machines.rs`).

use std::time::Instant;
use gpui_kit::{assets::IconName, base::Selectable, component::button::*, *};
use crate::{app::{self, chrome}, i18n::tr_shared, theme};

const CYCLE: f32 = 6.;
/// O ponteiro chega ao "Copiar para esta máquina" em `POINTER_STEPS` degraus de `POINTER_STEP`.
const POINTER: f32 = 0.8;
const POINTER_STEP: f32 = 0.15;
const POINTER_STEPS: u8 = 3;
/// O botão fica apertado até a cópia começar.
const PRESS: f32 = 1.6;
/// "Copiando…" e depois o retorno da cópia na linha até o ciclo recomeçar.
const COPYING: f32 = 2.;
const DONE: f32 = 3.2;
/// Movimento reduzido: a cópia já chegada, com o Gmail disponível aqui.
const STILL: f32 = 4.;
const POINTER_AT: [(f32, f32); POINTER_STEPS as usize] = [(-70., 30.), (-30., 20.), (60., 10.)];

/// Abaixo desta largura (o cartão deitado do "Atualizar?") fica só a linha do Gmail, sem os controles.
const COMPACT_BELOW: f32 = 240.;
const STAGE_HEIGHT: f32 = 276.;
const COMPACT_HEIGHT: f32 = 84.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase { Idle, Copying, Done }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Frame { pointer: Option<u8>, pressed: bool, phase: Phase }

fn frame(t: f32) -> Frame {
    let pointer = (t >= POINTER && t < COPYING).then(|| (((t - POINTER) / POINTER_STEP).floor() as u8).min(POINTER_STEPS - 1));
    let phase = if t >= DONE { Phase::Done } else if t >= COPYING { Phase::Copying } else { Phase::Idle };
    Frame { pointer, pressed: t >= PRESS && t < COPYING, phase }
}

/// Segundos até o próximo instante em que o quadro muda: o roteiro anda em degraus, não a cada quadro.
fn until_next_step(t: f32) -> f32 {
    (0..POINTER_STEPS).map(|k| POINTER + k as f32 * POINTER_STEP).chain([PRESS, COPYING, DONE, CYCLE])
        .filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

/// O notebook ligado, repassando o Gmail a esta máquina.
fn sample() -> app::RemoteMachine {
    app::RemoteMachine {
        server_id: "notebook".into(),
        name: "notebook".into(),
        online: true,
        last_seen: None,
        outdated: false,
        integrations: vec![app::RemoteIntegration {
            id: "gmail".into(),
            name: tr_shared("news_demo_gmail", &[]),
            status: app::IntegrationStatus::Ready,
            brand: Some(app::Brand { icon: "gmail".into(), color: "#EA4335".into() }),
            account_label: Some(tr_shared("news_demo_gmail_account", &[])),
            hidden_here: false,
        }],
    }
}

/// O "Copiar para esta máquina" da miniatura: sem clique nem Tab, apertado no degrau certo e com o ponteiro preso a ele.
fn copy_button(button: Button, f: Frame) -> AnyElement {
    let pointer = f.pointer.map(|step| {
        let (left, top) = POINTER_AT[step as usize];
        chrome::small_icon(IconName::MousePointerClick, 16., theme::text()).absolute().left(px(left)).top(px(top))
    });
    div().relative().child(button.tab_stop(false).selected(f.pressed)).children(pointer).into_any_element()
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let f = if cx.reduce_motion() { frame(STILL) } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let machine = sample();
    let item = &machine.integrations[0];
    let feedback = (f.phase == Phase::Done).then(|| app::copy_here_feedback(app::CopyStatus::Copied, &item.id, None));
    let stage = div().id("news-remote-integrations").relative().w(width).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.08))
        .overflow_hidden().text_color(theme::text())
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)));
    // Miniatura só leitura: nada responde ao mouse, nem as dicas do interruptor e do botão.
    let shield = div().absolute().top_0().left_0().size_full().block_mouse_except_scroll();
    if width < px(COMPACT_BELOW) {
        let row = app::remote_row_view(&machine, item, div(), div(), feedback.as_ref());
        return stage.h(px(COMPACT_HEIGHT)).p(px(4.)).child(row).child(shield).into_any_element();
    }
    let busy = f.phase == Phase::Copying;
    let toggle = app::remote_use_switch(&machine, item, busy).tab_stop(false);
    let copy = copy_button(app::remote_copy_button(&machine, item, busy), f);
    let row = app::remote_row_view(&machine, item, toggle, copy, feedback.as_ref());
    let section = app::remote_section_view(app::remote_machine_view(&machine, vec![row.into_any_element()]));
    stage.h(px(STAGE_HEIGHT)).p(px(12.)).child(section).child(shield).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn pointer_presses_copy_then_the_copy_arrives() {
        assert_eq!(frame(0.5), Frame { pointer: None, pressed: false, phase: Phase::Idle });
        assert_eq!(frame(0.9).pointer, Some(0));
        assert_eq!(frame(1.7), Frame { pointer: Some(2), pressed: true, phase: Phase::Idle });
        assert_eq!(frame(2.5), Frame { pointer: None, pressed: false, phase: Phase::Copying });
        assert_eq!(frame(STILL), Frame { pointer: None, pressed: false, phase: Phase::Done });
    }

    #[test]
    fn repaint_waits_for_the_next_step() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.2), 0.6));
        assert!(close(until_next_step(2.5), 0.7));
        assert!(close(until_next_step(4.), 2.));
    }
}
