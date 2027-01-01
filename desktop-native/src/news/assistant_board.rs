//! `assistente-do-seu-jeito`: o quadro do Assistente, com as peças da tela, troca de cor e depois a peça vai para o outro lado.

use std::time::{Duration, Instant};
use gpui_kit::{component::button::*, component::Sizable, *};
use hangar_assistant_look::{Accent, Colors, Tone};
use crate::{app::{self, BoardWeight}, i18n::tr_shared, motion, theme};

const STEP: f32 = 1.8;
/// A cor de cada passo; no último ela fica e a peça troca de lado.
const ACCENTS: [&str; 4] = ["#7c87e8", "#ff7a59", "#2ec4b6", "#2ec4b6"];
const CYCLE: f32 = STEP * ACCENTS.len() as f32;
const ORB: f32 = 120.;
const STAGE: f32 = 150.;

/// Um quadro do roteiro: de que cor para qual, quanto já andou e onde está a peça (0 à direita da orbe, 1 à esquerda).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame { from: usize, to: usize, blend: f32, side: f32 }

impl Frame {
    fn moving(self) -> bool { self.blend < 1. || self.side > 0. && self.side < 1. }
}

fn step(t: f32) -> usize { ((t / STEP) as usize).min(ACCENTS.len() - 1) }

fn frame(t: f32) -> Frame {
    let (at, last) = (step(t), ACCENTS.len() - 1);
    let since = Duration::from_secs_f32((t - at as f32 * STEP).max(0.));
    let slid = motion::BOARD_SLIDE.ease(motion::BOARD_SLIDE.raw_after(since));
    let side = if at == last { slid } else if at == 0 { 1. - slid } else { 0. };
    Frame { from: (at + last) % ACCENTS.len(), to: at, blend: motion::BOARD_COLOR.ease(motion::BOARD_COLOR.raw_after(since)), side }
}

fn accent(at: usize) -> Accent { Accent::parse(ACCENTS[at]).expect("cor válida") }

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let shown = if cx.reduce_motion() { frame(CYCLE - 0.01) } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        let shown = frame(t);
        super::repaint_in(if shown.moving() { 1. / 60. } else { (step(t) + 1) as f32 * STEP - t }, window, cx);
        shown
    };
    let dark = theme::is_dark();
    let tone = if dark { Tone::Dark } else { Tone::Light };
    let colors = app::mix_board_colors(Colors::of(&accent(shown.from), tone), Colors::of(&accent(shown.to), tone), shown.blend);
    theme::with_page(&colors, || {
        let yes = app::board_button(Button::new("news-assistant-board-yes").small().label(tr_shared("news_assistant_board_answer", &[])), BoardWeight::Full, cx).tab_stop(false);
        let question = div().child(tr_shared("news_assistant_board_question", &[])).into_any_element();
        let item = div().flex().flex_col().items_start().gap(px(8.)).child(app::board_item("portal-web".into(), None, Some(question), Vec::new()).w_full()).child(yes);
        let piece = app::board_piece(tr_shared("assistant_piece_needs_you", &[]), 1, |head| head.into_any_element(), None, vec![item.into_any_element()]);
        let room = (f32::from(width) - 24. - ORB - 12.).max(0.);
        div().id("news-assistant-board").w(width).p(px(12.)).rounded(px(9.)).border_1().border_color(theme::border()).bg(theme::page_floor()).overflow_hidden()
            .flex().flex_col().gap(px(12.))
            .child(app::board_speech(tr_shared("assistant_board_sessions_one", &[])))
            .child(div().relative().w_full().h(px(STAGE))
                .child(div().absolute().top(px((STAGE - ORB) / 2.)).left(px((room + 12.) * shown.side)).size(px(ORB))
                    .child(app::CharacterFace::new("news-assistant-board-face", None, accent(shown.to).rgb(), dark)))
                .child(div().absolute().top_0().left(px((ORB + 12.) * (1. - shown.side))).w(px(room)).child(piece)))
            .into_any_element()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn the_script_changes_the_color_and_then_moves_the_piece() {
        assert_eq!(frame(STEP * 2. - 0.01), Frame { from: 0, to: 1, blend: 1., side: 0. }, "a cor trocou e a peça não saiu do lugar");
        let end = frame(CYCLE - 0.01);
        assert_eq!((ACCENTS[end.from], end.side), (ACCENTS[end.to], 1.), "no fim só a peça anda");
        assert!(frame(0.05).moving() && frame(STEP - 0.01).side == 0., "o ciclo volta ao começo sem salto");
        assert!((0..ACCENTS.len()).all(|at| Accent::parse(ACCENTS[at]).is_some()));
    }

    #[test]
    fn the_update_note_finds_the_animation() {
        assert!(super::super::animation("assistente-do-seu-jeito").is_some(), "o `animacao:` da novidade não acha a animação");
    }
}
