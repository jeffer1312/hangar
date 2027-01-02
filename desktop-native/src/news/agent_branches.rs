//! `ramos-subagentes`: a linha do trabalho se divide em dois subagentes, cada um na cor dele, e volta a ser uma quando os dois terminam.

use std::time::Instant;
use gpui_kit::*;
use crate::{app::{self, SampleAgent}, i18n::tr, theme};

const CYCLE: f32 = 9.;
/// Instantes em que cada subagente ganha uma ação; o último é a conclusão.
const BEATS: [[f32; 3]; 2] = [[0.8, 2.6, 5.6], [1.4, 3.2, 4.4]];
/// Altura do quadro com tudo aberto: o cartão da novidade não pula quando as ações chegam.
const STAGE_HEIGHT: f32 = 318.;

fn shown(t: f32) -> [usize; 2] { BEATS.map(|beats| beats.iter().filter(|at| t >= **at).count()) }

/// Segundos até o próximo instante em que o roteiro muda; entre um e outro, quem pede quadro é a entrada de cada parte.
fn until_next_step(t: f32) -> f32 { BEATS.iter().flatten().copied().chain([CYCLE]).filter(|at| *at > t).fold(CYCLE, f32::min) - t }

fn agents() -> [SampleAgent; 2] {
    let agent = |n: usize, steps: Vec<(&'static str, String)>, time| SampleAgent { task: tr(&format!("news_branches_task_{n}")), who: "Opus 5.6".into(), steps,
        ending: tr(&format!("news_branches_end_{n}")), time };
    [agent(1, vec![("Read", tr("news_branches_read")), ("Grep", tr("news_branches_search"))], "2m 40s"),
        agent(2, vec![("Read", tr("news_branches_read")), ("Bash", tr("news_branches_test"))], "1m 38s")]
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: quadro parado com os dois de volta.
    let shown = if cx.reduce_motion() { shown(CYCLE) } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        shown(t)
    };
    let block = app::steps_sample_branches("news-branches", &agents(), &shown, window, cx);
    div().id("news-agent-branches").relative().w(width).h(px(STAGE_HEIGHT)).p(px(14.)).rounded(px(9.)).border_1()
        .border_color(theme::border().alpha(0.06)).overflow_hidden().text_color(theme::text()).bg(theme::background())
        .child(block)
        // Miniatura só leitura: nada aqui dentro recebe o mouse.
        .child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{CYCLE, shown, until_next_step};
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn one_agent_ends_first_and_waits_for_the_other() {
        assert_eq!(shown(0.), [0, 0]);
        assert_eq!(shown(5.), [2, 3]);
        assert_eq!(shown(6.), [3, 3]);
    }

    #[test]
    fn repaint_waits_for_the_next_step() {
        assert!((until_next_step(0.) - 0.8).abs() < 1e-4);
        assert!((until_next_step(6.) - (CYCLE - 6.)).abs() < 1e-4);
    }
}
