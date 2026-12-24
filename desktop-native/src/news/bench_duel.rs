//! `duelo-de-layout`: duas páginas do mesmo pedido, um voto às cegas e só então os nomes de quem fez cada uma.

use std::time::Instant;
use gpui_kit::{prelude::FluentBuilder, *};
use crate::{api::bench_duel::{DuelAgent, DuelResult}, app::bench_duel_view as view, i18n::{tr, tr_shared}, theme};

const CYCLE: f32 = 6.;
/// O voto na página A.
const VOTE: f32 = 1.6;
/// Os nomes aparecem.
const NAMES: f32 = 2.8;
const THUMB: f32 = 120.;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step { Voting, Voted, Named }

/// Movimento reduzido: o quadro final, com os nomes e o placar.
fn frame(t: f32, reduced: bool) -> Step {
    if reduced || t >= NAMES { Step::Named } else if t >= VOTE { Step::Voted } else { Step::Voting }
}

/// Segundos até o próximo degrau: o roteiro anda em degraus, não a cada quadro.
fn until_next_step(t: f32) -> f32 { [VOTE, NAMES, CYCLE].into_iter().find(|at| *at > t).unwrap_or(CYCLE) - t }

/// As duas páginas de exemplo. As cores são delas, não do tema: num duelo de verdade cada agente escolhe as suas.
fn page(first: bool, scale: f32) -> Div {
    let p = move |v: f32| px(v * scale);
    let bar = move |width: f32, height: f32, color: u32| div().w(relative(width)).h(p(height)).flex_shrink_0().rounded(p(height / 2.)).bg(rgb(color));
    let title = tr_shared(if first { "news_bench_duel_page_a" } else { "news_bench_duel_page_b" }, &[]);
    let title = div().text_size(p(17.)).line_height(p(20.)).font_weight(FontWeight::BOLD).whitespace_normal().child(title);
    // Na miniatura do resultado a página acompanha a curva do quadro, que não a recorta.
    let round = px(if scale < 1. { 9. } else { 0. });
    if first {
        return div().size_full().rounded(round).p(p(14.)).flex().items_start().gap(p(12.)).bg(rgb(0xff6242))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(p(10.))
                .child(title.text_color(rgb(0x2b1038)))
                .child(div().p(p(9.)).rounded(p(8.)).bg(rgb(0xffd23f)).flex().flex_col().gap(p(6.)).child(bar(0.4, 6., 0x2b1038)).child(bar(1., 3., 0x2b1038))))
            .child(div().flex_1().min_w_0().p(p(10.)).rounded(p(10.)).bg(rgb(0xffffff)).flex().flex_col().gap(p(8.))
                .child(bar(0.5, 5., 0x8d7f96)).child(bar(0.7, 12., 0x2b1038)).child(bar(1., 14., 0x2b1038)));
    }
    let plan = |chosen: bool| div().flex_1().min_w_0().p(p(8.)).rounded(p(6.)).border_1().border_color(rgb(if chosen { 0x764ba2 } else { 0xe3e1ec })).bg(rgb(0xffffff))
        .flex().flex_col().items_center().gap(p(7.)).child(bar(0.6, 4., 0x8a869c)).child(bar(0.8, 9., 0x764ba2)).child(bar(1., 9., 0x667eea));
    div().size_full().rounded(round).relative().bg(rgb(0xffffff))
        .child(div().absolute().top_0().left_0().w_full().h(relative(0.55)).rounded_t(round).bg(rgb(0x6d64c6)))
        .child(div().relative().p(p(14.)).flex().flex_col().items_center().gap(p(14.)).child(title.text_color(rgb(0xffffff)))
            .child(div().w_full().flex().gap(p(8.)).child(plan(false)).child(plan(true)).child(plan(false))))
}

/// O placar de quem fez a página votada, e o de quem fez a outra.
fn result(first: bool) -> DuelResult {
    let (harness, agent_s, usd) = if first { ("claude", 360., 0.92) } else { ("codex", 480., 0.58) };
    DuelResult { competitor: DuelAgent { harness: harness.into(), ..Default::default() }, position: if first { 1 } else { 2 },
        wins: u32::from(first), losses: u32::from(!first), agent_s: Some(agent_s), usd: Some(usd), ..Default::default() }
}

fn name(first: bool) -> String { tr_shared(if first { "news_bench_duel_agent_a" } else { "news_bench_duel_agent_b" }, &[]) }

fn heading(text: String) -> Div { div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).whitespace_normal().child(text) }

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let (t, reduced) = (started.elapsed().as_secs_f32() % CYCLE, cx.reduce_motion());
    if !reduced { super::repaint_in(until_next_step(t), window, cx); }
    let step = frame(t, reduced);
    let body = div().min_h(px(320.)).flex().flex_col().justify_center().gap(px(12.)).map(|el| if step == Step::Named {
        el.child(heading(tr("bench_duel_won_one").replace("{name}", &name(true))))
            .children([true, false].map(|first| view::result_card(&result(first), name(first), view::thumb_frame(THUMB).child(page(first, 0.4)), Vec::new())))
    } else {
        let voted = step == Step::Voted;
        let sides = [true, false].map(|first| view::side_card("news", if first { "A" } else { "B" }, voted.then_some(first), None,
            div().w_full().h(px(150.)).child(page(first, 1.)), window, cx));
        let choice = |id: &'static str, key: &str, strong: bool| view::choice_button(id, strong, voted).tab_stop(false).px(px(12.)).child(tr(key));
        el.child(heading(tr("bench_duel_which")))
            .child(div().flex().items_start().gap(px(14.)).children(sides))
            .child(div().flex().gap(px(10.))
                .child(choice("news-bench-duel-a", "bench_duel_a_wins", true).flex_1())
                .child(choice("news-bench-duel-tie", "bench_duel_tie", false))
                .child(choice("news-bench-duel-b", "bench_duel_b_wins", true).flex_1()))
    });
    div().id("news-bench-duel").relative().w(width).p(px(14.)).rounded(px(9.)).border_1()
        .border_color(theme::border().alpha(0.06)).bg(theme::inset())
        .child(body)
        // Miniatura só de olhar: nem clique nem foco nos botões do voto.
        .child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn the_vote_comes_before_the_names() {
        assert_eq!([0., 1.7, 2.9, 5.9].map(|t| frame(t, false)), [Step::Voting, Step::Voted, Step::Named, Step::Named]);
    }

    #[test]
    fn reduced_motion_stays_on_the_names() {
        assert_eq!([0., 1.7, 5.9].map(|t| frame(t, true)), [Step::Named; 3]);
    }

    #[test]
    fn repaint_waits_for_the_next_step() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.6), 1.));
        assert!(close(until_next_step(1.8), 1.));
        assert!(close(until_next_step(5.), 1.));
    }

    #[test]
    fn the_update_note_finds_the_animation() {
        assert!(super::super::animation("duelo-de-layout").is_some(), "o `animacao:` da novidade não acha a animação");
    }
}
