//! `assistente-proprio`: em Configurações › Assistente a escolha passa ao próprio, o botão da barra de cima vira o dele e o
//! atalho chama a faixa por cima da tela.

use std::time::Instant;
use gpui_kit::{*, prelude::FluentBuilder as _};
use crate::{app::{mode_option, opening_pill, own_topbar_button, settings_seg}, i18n::tr, theme};

const CYCLE: f32 = 7.;
const CHOSEN: f32 = 1.6;
const OPENED: f32 = 3.2;
const CALLED: f32 = 4.8;

#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
enum Step { Hangar, Chosen, Opened, Called }

fn frame(t: f32) -> Step {
    if t >= CALLED { Step::Called } else if t >= OPENED { Step::Opened } else if t >= CHOSEN { Step::Chosen } else { Step::Hangar }
}

fn until_next_step(t: f32) -> f32 { [CHOSEN, OPENED, CALLED, CYCLE].into_iter().filter(|b| *b > t).fold(CYCLE, f32::min) - t }

pub(super) fn render(started: Instant, _: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: o quadro parado mostra a escolha feita e o botão no lugar.
    let step = if cx.reduce_motion() { Step::Opened } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let own = step >= Step::Chosen;
    let choice = settings_seg([false, true].into_iter().map(|value| mode_option(value, own == value, window, cx).tab_stop(false).into_any_element()).collect());
    let bar = div().h(px(34.)).w_full().flex().items_center().px(px(8.)).rounded(px(8.)).bg(theme::chrome()).border_1().border_color(theme::border())
        .when(own, |el| el.child(own_topbar_button(step == Step::Opened, tr("news_own_assistant_name"), None, 0, None, cx).tab_stop(false)));
    div().w_full().h(px(150.)).flex().flex_col().items_center().justify_between().overflow_hidden().child(bar).child(choice)
        .child(div().h(px(40.)).flex().items_center().when(step == Step::Called, |el| el.child(opening_pill(&tr("news_own_assistant_name")))))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{CALLED, CHOSEN, CYCLE, OPENED, Step, frame, until_next_step};

    #[test]
    fn the_steps_follow_in_order_and_the_cycle_restarts() {
        assert_eq!([0., CHOSEN, OPENED, CALLED].map(frame), [Step::Hangar, Step::Chosen, Step::Opened, Step::Called]);
        assert!((until_next_step(CALLED) - (CYCLE - CALLED)).abs() < 1e-4);
    }
}
