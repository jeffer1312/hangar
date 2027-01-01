//! `orbe-da-voz`: um pedido do começo ao fim, com a forma da orbe em cada momento, no mesmo roteiro do app do celular.

use std::time::{Duration, Instant};
use gpui_kit::*;
use crate::{app::{self, OrbPose, OrbState}, i18n::{tr, tr_shared}, motion, theme};

const STEP: f32 = 1.8;
const SCRIPT: [OrbState; 6] = [OrbState::Idle, OrbState::Listening, OrbState::Thinking, OrbState::Acting, OrbState::Done, OrbState::Speaking];
const CYCLE: f32 = STEP * SCRIPT.len() as f32;
/// O volume da fala no roteiro.
const LEVEL: f32 = 0.6;
/// A entrada de cada forma: depois dela, a que não anda fica parada até o próximo passo.
const ENTRY: f32 = 0.75;

fn step(t: f32) -> usize { ((t / STEP) as usize).min(SCRIPT.len() - 1) }

fn label(state: OrbState) -> String {
    match state {
        OrbState::Idle => tr("voice_orb_ready"),
        OrbState::Listening => format!("“{}”", tr_shared("news_voice_providers_asked", &[])),
        OrbState::Thinking => tr("voice_thinking"),
        OrbState::Acting => tr("voice_working"),
        OrbState::Done => tr_shared("news_voice_providers_done", &[]),
        _ => tr("voice_assistant_speaking"),
    }
}

/// A orbe no instante `t` do ciclo, já virando a partir da forma do passo anterior.
fn pose(t: f32) -> OrbPose {
    let at = step(t);
    let since = t - at as f32 * STEP;
    let turned = motion::ORB_MORPH.ease(motion::ORB_MORPH.raw_after(Duration::from_secs_f32(since.max(0.))));
    let before = SCRIPT[(at + SCRIPT.len() - 1) % SCRIPT.len()];
    OrbPose { state: SCRIPT[at], from: (turned < 1.).then_some((before, turned)), sec: t, since, level: LEVEL }
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let pose = if cx.reduce_motion() { OrbPose::still(OrbState::Done) } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        let pose = pose(t);
        super::repaint_in(if pose.state.moves() || pose.since < ENTRY { 1. / 30. } else { STEP - pose.since }, window, cx);
        pose
    };
    let color = match pose.state { OrbState::Done => theme::success(), OrbState::Listening => theme::accent_text(), _ => theme::text() };
    div().id("news-voice-orb").relative().w(width).px(px(12.)).py(px(18.)).rounded(px(9.)).border_1().border_color(theme::border()).bg(theme::raised()).overflow_hidden()
        .flex().flex_col().items_center().gap(px(10.))
        .child(app::orb_face(96., pose))
        .child(div().w_full().h(px(20.)).truncate().text_center().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(color).child(label(pose.state)))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn the_script_walks_one_request_and_turns_each_shape_from_the_last() {
        let states: Vec<OrbState> = (0..SCRIPT.len()).map(|at| pose(at as f32 * STEP + 1.).state).collect();
        assert_eq!(states, SCRIPT);
        assert_eq!(pose(STEP * 4. + 0.01).from.map(|(before, _)| before), Some(OrbState::Acting));
        assert!(pose(STEP * 4. + 1.).from.is_none(), "depois da troca, só a forma do passo");
        assert_eq!(step(CYCLE), SCRIPT.len() - 1);
    }

    #[test]
    fn the_update_note_finds_the_animation() {
        assert!(super::super::animation("orbe-da-voz").is_some(), "o `animacao:` da novidade não acha a animação");
    }
}
