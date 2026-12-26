//! `computer-steps`: o cartão do Computer Use com as etapas entrando uma a uma e, no fim, recolhendo numa linha.

use std::time::{Duration, Instant};
use gpui_kit::{prelude::FluentBuilder, *};
use hangar_api::computer_use::{ComputerAction, ComputerPhase, ComputerStep};
use crate::{app::{chrome, computer_run::{RunFace, RunPhase, ending, run_body, run_frame, run_header, step_line, step_text}}, audio, i18n::tr_shared, motion, theme};

const CYCLE: f32 = 6.4;
/// Quando cada etapa entra.
const STEPS: [(f32, ComputerAction, &str); 4] = [(0.6, ComputerAction::Window, ""), (1.7, ComputerAction::Click, "news_computer_steps_button"),
    (2.8, ComputerAction::Click, "news_computer_steps_icon"), (3.9, ComputerAction::Type, "news_computer_steps_field")];
/// Quanto dura "Lendo a tela" antes de "Decidindo o próximo passo", contado da última etapa.
const READING: f32 = 0.55;
const END: f32 = 5.;
/// O quadro parado do movimento reduzido: três etapas e a leitura da tela.
const STILL: f32 = 3.2;
/// Abaixo desta largura (o cartão deitado do "Atualizar?") cabem só a última etapa e o passo de agora.
const COMPACT_BELOW: f32 = 240.;

/// Quantas etapas já entraram e desde quando vale o passo de agora, com a fase dele.
fn frame(t: f32) -> (usize, f32, ComputerPhase) {
    let steps = STEPS.iter().filter(|(at, ..)| *at <= t).count();
    let since = steps.checked_sub(1).map_or(0., |last| STEPS[last].0);
    if t - since < READING { (steps, since, ComputerPhase::Reading) } else { (steps, since + READING, ComputerPhase::Deciding) }
}

fn until_next_step(t: f32) -> f32 {
    let starts = STEPS.iter().map(|(at, ..)| *at).chain([0.]);
    let phases = starts.clone().map(|at| at + READING);
    // O relógio do cartão vira a cada segundo.
    starts.chain(phases).chain([t.floor() + 1., END, CYCLE]).filter(|at| *at > t).fold(CYCLE, f32::min) - t
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let still = cx.reduce_motion();
    let t = if still { STILL } else { started.elapsed().as_secs_f32() % CYCLE };
    let (count, since, phase) = frame(t);
    let raw = |spec: motion::Spec, at: f32| if still { 1. } else { spec.raw_after(Duration::from_secs_f32((t - at).max(0.))) };
    let entered = STEPS[..count].last().map_or(1., |(at, ..)| raw(motion::ROW_IN, *at));
    let (faded, folded) = (raw(motion::RUN_SWAP, since), if t < END { 1. } else { raw(motion::RUN_SWAP, END) });
    if !still {
        if entered.min(faded).min(folded) < 1. { window.request_animation_frame(); } else { super::repaint_in(until_next_step(t), window, cx); }
    }
    let (live, compact) = (t < END, width < px(COMPACT_BELOW));
    let steps = STEPS[..count].iter().enumerate().skip(if compact { count.saturating_sub(1) } else { 0 }).map(|(at, (entry, action, target))| {
        let target = if target.is_empty() { "Hangar".to_owned() } else { tr_shared(target, &[]) };
        let step = ComputerStep { action: Some(*action), target: Some(target), ..Default::default() };
        step_line(&step, audio::clock(f64::from(*entry)), if at + 1 == count { motion::ROW_IN.ease(entered) } else { 1. })
    }).collect();
    let now = ComputerStep { phase: Some(phase), ..Default::default() };
    let face = RunFace {
        id: "news-computer-steps-run".into(), phase: if live { RunPhase::Live } else { RunPhase::Done }, machine: "DELPHI-02".into(),
        goal: if compact { String::new() } else { tr_shared("news_computer_steps_goal", &[]) },
        open: live, turn: if live { 1. } else { 1. - motion::RUN_SWAP.ease(folded) },
        steps, now: live.then(|| (step_text(&now, true), motion::RUN_SWAP.ease(faded))), stopped: None,
    };
    // Deitado não cabe o resumo ao lado do título.
    let end = match (live, compact) { (true, _) => audio::clock(f64::from(t)), (false, true) => String::new(), (false, false) => ending(STEPS.len(), Some(f64::from(END))) };
    let header = (!compact || !live).then(|| run_header(&face, div().child(end).into_any_element(), cx).tab_stop(false));
    let body = live.then(|| run_body(&face, None, chrome::SpinRing::new("news-computer-steps-spin", 16., theme::accent()).into_any_element()));
    div().id("news-computer-steps").relative().w(width).h(px(if compact { 74. } else { 258. })).rounded(px(9.)).border_1()
        .border_color(theme::border().alpha(0.06)).bg(theme::inset()).overflow_hidden()
        .map(|el| if compact { el.px(px(8.)).flex().flex_col().justify_center() } else { el.px(px(20.)).py(px(12.)) })
        .child(run_frame().children(header).children(body))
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
    fn steps_enter_one_by_one_and_the_phase_restarts_with_each() {
        assert_eq!([0.2, 1., 2., 3.2, 4.9].map(|t| frame(t).0), [0, 1, 2, 3, 4]);
        assert_eq!([0.2, 0.58, 0.7, 1.5, STILL].map(|t| frame(t).2),
            [ComputerPhase::Reading, ComputerPhase::Deciding, ComputerPhase::Reading, ComputerPhase::Deciding, ComputerPhase::Reading]);
    }

    #[test]
    fn repaint_waits_for_the_next_change() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(1.75), 0.25), "o relógio vira");
        assert!(close(until_next_step(3.4), 0.5), "entra a próxima etapa ou vira o segundo");
        assert!(close(until_next_step(6.1), CYCLE - 6.1), "o ciclo recomeça");
    }
}
