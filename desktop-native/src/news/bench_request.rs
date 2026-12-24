//! `fazer-um-pedido`: um pedido, uma resposta de cada agente em página ou em texto, a escolha às cegas e só então os nomes.

use std::time::Instant;
use gpui_kit::*;
use crate::{api::bench_request::{Answer, AnswerKind, AnswerState, Request, Step as Doing}, app::bench_duel_view as view, i18n::{tr, tr_shared}, theme};

const CYCLE: f32 = 7.;
/// As duas prontas.
const READY: f32 = 1.4;
/// A escolha da resposta A.
const LIKE: f32 = 3.2;
/// Os nomes aparecem.
const NAMES: f32 = 4.2;
const BODY: f32 = 150.;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step { Working, Choosing, Liked, Named }

/// Movimento reduzido: o quadro final, com os nomes.
fn frame(t: f32, reduced: bool) -> Step {
    if reduced || t >= NAMES { Step::Named } else if t >= LIKE { Step::Liked } else if t >= READY { Step::Choosing } else { Step::Working }
}

/// Segundos até o próximo degrau: o roteiro anda em degraus, não a cada quadro.
fn until_next_step(t: f32) -> f32 { [READY, LIKE, NAMES, CYCLE].into_iter().find(|at| *at > t).unwrap_or(CYCLE) - t }

/// A resposta A é uma página e a B, um texto; enquanto nascem, a B ainda trabalha.
fn request(working: bool) -> Request {
    let done = |id: &str, kind| Answer { id: id.into(), state: AnswerState::Done, kind: Some(kind), ..Default::default() };
    let b = if working { Answer { id: "b".into(), state: AnswerState::Working, step: Some(Doing::Answer), ..Default::default() } } else {
        Answer { text: Some(tr_shared("news_bench_request_text", &[])), ..done("b", AnswerKind::Text) }
    };
    Request { run_id: "news".into(), prompt: tr_shared("news_bench_request_prompt", &[]), answers: vec![done("a", AnswerKind::Page), b], ..Default::default() }
}

/// A página de exemplo. As cores são dela, não do tema: cada agente escolhe as suas.
fn page() -> Div {
    let line = |width: f32| div().w(relative(width)).h(px(5.)).rounded(px(3.)).bg(rgb(0x2b1038));
    div().w_full().h(px(BODY)).flex().flex_col().items_center().justify_center().gap(px(11.)).bg(rgb(0xfff6e5))
        .child(div().text_size(px(22.)).font_weight(FontWeight::BOLD).text_color(rgb(0x2b1038)).child(tr_shared("news_bench_request_page", &[])))
        .child(div().flex().gap(px(8.)).children([0xff6242, 0xffd23f, 0x3fb68b, 0x667eea].map(|color| div().size(px(20.)).rounded_b(px(10.)).bg(rgb(color)))))
        .child(line(0.6)).child(line(0.4))
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let (t, reduced) = (started.elapsed().as_secs_f32() % CYCLE, cx.reduce_motion());
    if !reduced { super::repaint_in(until_next_step(t), window, cx); }
    let step = frame(t, reduced);
    let request = request(step == Step::Working);
    let body = |ix: usize| if ix == 0 { page() } else { div().w_full().h(px(BODY)).overflow_hidden().child(view::answer_text(&request, &request.answers[1])) };
    let (title, sub) = match step {
        Step::Working => (view::ready_count(request.ready(), request.answers.len()), tr("bench_request_leave")),
        Step::Choosing | Step::Liked => (tr("bench_request_which"), tr("bench_request_names_later")),
        Step::Named => (tr("bench_request_won").replace("{name}", &tr_shared("news_bench_duel_agent_a", &[])), tr("bench_request_counts")),
    };
    let cards = [("A", "claude", "news_bench_duel_agent_a", 190.), ("B", "codex", "news_bench_duel_agent_b", 45.)].into_iter().enumerate().map(|(ix, (letter, harness, name, time))| match step {
        Step::Working => view::waiting_card(ix, &request.answers[ix], 0.),
        Step::Choosing | Step::Liked => view::marked(view::answer_card(div().child(view::letter_tile(letter))).child(body(ix))
            .child(view::answer_foot().child(view::like_button(letter, step == Step::Liked).tab_stop(false))), (step == Step::Liked).then_some(ix == 0)).into_any_element(),
        Step::Named => view::marked(view::answer_card(view::made_head(harness, tr_shared(name, &[]), letter, Some(time))).child(body(ix).rounded_b(px(15.))), Some(ix == 0)).into_any_element(),
    }).collect();
    div().id("news-bench-request").relative().w(width).p(px(14.)).rounded(px(9.)).border_1()
        .border_color(theme::border().alpha(0.06)).bg(theme::inset())
        .child(div().min_h(px(420.)).flex().flex_col().child(view::prompt_bubble(&request)).child(view::request_head(title, sub, Vec::new())).child(view::answers_grid(2, cards)))
        // Miniatura só de olhar: nem clique nem foco nos botões da escolha.
        .child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn the_pick_comes_before_the_names() {
        assert_eq!([0., 1.5, 3.3, 4.3, 6.9].map(|t| frame(t, false)), [Step::Working, Step::Choosing, Step::Liked, Step::Named, Step::Named]);
    }

    #[test]
    fn reduced_motion_stays_on_the_names() {
        assert_eq!([0., 1.5, 6.9].map(|t| frame(t, true)), [Step::Named; 3]);
    }

    #[test]
    fn repaint_waits_for_the_next_step() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.4), 1.));
        assert!(close(until_next_step(2.2), 1.));
        assert!(close(until_next_step(6.), 1.));
    }

    #[test]
    fn the_update_note_finds_the_animation() {
        assert!(super::super::animation("fazer-um-pedido").is_some(), "o `animacao:` da novidade não acha a animação");
    }
}
