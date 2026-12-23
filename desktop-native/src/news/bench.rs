//! `bancada-de-agentes`: a pílula da barra de cima conta as tarefas prontas até o fim, e o resultado diz quem fez melhor.

use std::time::Instant;
use gpui_kit::{prelude::FluentBuilder, *};
use crate::{api::bench::{Competitor, RunState, RunSummary, Verdict, VerdictKind}, app, i18n::{tr, tr_shared}, theme};

const CYCLE: f32 = 6.;
/// Tarefas prontas na pílula a cada degrau; o último degrau é o fim da comparação.
const STEPS: [(f32, u32); 6] = [(0., 3), (0.5, 5), (1., 7), (1.5, 9), (2., 11), (2.5, 12)];
const TOTAL: u32 = 12;
/// A comparação terminou: a pílula sai e o veredito aparece.
const RESULT: f32 = 3.;

/// Quadro do roteiro no instante `t` do ciclo: as tarefas prontas enquanto ela anda; `None` = o veredito.
fn frame(t: f32) -> Option<u32> {
    if t >= RESULT { return None; }
    STEPS.iter().rev().find(|(at, _)| t >= *at).map(|(_, done)| *done)
}

/// Segundos até o próximo degrau: o roteiro anda em degraus, não a cada quadro.
fn until_next_step(t: f32) -> f32 {
    STEPS.iter().map(|(at, _)| *at).chain([RESULT, CYCLE]).filter(|at| *at > t).fold(CYCLE, f32::min) - t
}

fn name(id: &str) -> String { tr_shared(if id == "a" { "news_bench_agent_a" } else { "news_bench_agent_b" }, &[]) }

fn run(done: u32) -> RunSummary {
    let competitors = ["a", "b"].map(|id| Competitor { id: id.into(), name: name(id), ..Default::default() }).to_vec();
    RunSummary { state: RunState::Running, total: TOTAL, done, competitors, cases: 6, ..Default::default() }
}

/// Empate com notas próximas, e um deles custando menos da metade por caso.
fn verdict() -> Verdict {
    Verdict { kind: VerdictKind::Tie, a: "a".into(), b: "b".into(), mean_a: 82., mean_b: 79., diff: 3., margin: 8., n_paired: 12, differ: 3,
        graded_a: 12, total_a: 12, graded_b: 12, total_b: 12, cost_a: Some(10.8), cost_b: Some(4.8), ..Default::default() }
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: a comparação no meio e o veredito juntos, num quadro só que conta a história toda.
    let (done, result) = if cx.reduce_motion() { (Some(9), true) } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        let done = frame(t);
        (done, done.is_none())
    };
    let bar = div().h(px(40.)).px(px(10.)).flex().items_center().justify_end().rounded(px(8.)).border_1().border_color(theme::border())
        .bg(theme::chrome())
        .children(done.map(|done| app::bench_pill_view(&run(done)).tab_stop(false)));
    let body = div().min_h(px(250.)).flex().flex_col().justify_center().map(|el| if result {
        el.child(app::bench_verdict_card_view(&verdict(), &name))
    } else {
        el.items_center().px(px(24.)).text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(tr("bench_live_note"))
    });
    div().id("news-bench").relative().w(width).p(px(14.)).flex().flex_col().gap(px(12.)).rounded(px(9.)).border_1()
        .border_color(theme::border().alpha(0.06)).bg(theme::inset())
        .child(bar).child(body)
        // Miniatura só de olhar: nem clique, nem foco, nem o balão da pílula.
        .child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn the_pill_counts_up_to_the_end_and_then_the_verdict_shows() {
        assert_eq!(frame(0.), Some(3));
        assert_eq!(frame(0.7), Some(5));
        assert_eq!(frame(2.6), Some(TOTAL));
        assert_eq!(frame(3.1), None);
        assert_eq!(frame(5.9), None);
    }

    #[test]
    fn repaint_waits_for_the_next_step() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.2), 0.3));
        assert!(close(until_next_step(2.7), 0.3));
        assert!(close(until_next_step(4.), 2.));
    }

    #[test]
    fn the_update_note_finds_the_animation() {
        assert!(super::super::animation("bancada-de-agentes").is_some(), "o `animacao:` da novidade não acha a animação");
    }
}
