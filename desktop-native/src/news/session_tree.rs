//! `arvore-das-sessoes`: as sessões do grupo presas numa árvore; a que faz uma pergunta sobe para "Esperando você" e volta
//! para o lugar dela quando é respondida.

use std::time::Instant;
use gpui_kit::{assets::IconName, prelude::FluentBuilder, *};
use crate::{app::{self, chrome}, i18n::tr_shared, motion, row_layout::GroupLines, theme};

const CYCLE: f32 = 7.;
const ASK: f32 = 1.4;
const ANSWER: f32 = 4.8;
/// Um quadro, enquanto as linhas deslizam.
const FRAME: f32 = 1. / 60.;
const CODE: &str = "ABC-12";
/// Uma linha e o vão de 2 px até a de baixo, como na lista.
const SLOT: f32 = 48.;
/// Quanto a seção de quem espera empurra o grupo.
const SECTION: f32 = 78.;
const HEAD: f32 = 28.;
/// Quem pergunta, entre os três do grupo.
const ASKS: usize = 1;

/// `up`: a sessão está em "Esperando você". `lift`: quanto do caminho até lá as linhas já andaram.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame { up: bool, lift: f32 }

fn slide() -> f32 { motion::REORDER.total().as_secs_f32() }

fn frame(t: f32) -> Frame {
    let up = (ASK..ANSWER).contains(&t);
    let since = if up { t - ASK } else if t >= ANSWER { t - ANSWER } else { return Frame { up, lift: 0. } };
    let gone = motion::REORDER.ease((since / slide()).min(1.));
    Frame { up, lift: if up { gone } else { 1. - gone } }
}

fn until_next_step(t: f32) -> f32 {
    if [ASK, ANSWER].into_iter().any(|at| t >= at && t < at + slide()) { return FRAME; }
    [ASK, ANSWER, CYCLE].into_iter().filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

/// A altura de cada linha do grupo na lista. Quem não subiu fecha o vão de quem subiu.
fn row_top(i: usize, lift: f32) -> f32 {
    let resting = HEAD + SLOT * i as f32;
    let lifted = if i == ASKS { 24. } else { SECTION + HEAD + SLOT * if i > ASKS { i - 1 } else { i } as f32 };
    resting + (lifted - resting) * lift
}

fn header() -> Div {
    div().h(px(26.)).px(px(8.)).flex().items_center().gap(px(6.)).text_xs()
        .child(chrome::small_icon(IconName::ChevronDown, 14., theme::faint()))
        .child(svg().path(crate::GROUP_GLYPH).size(px(13.)).flex_shrink_0().text_color(theme::accent()))
        .child(div().flex_shrink_0().font_weight(FontWeight::SEMIBOLD).text_color(theme::accent_text()).child(CODE))
        .child(div().min_w_0().truncate().text_color(theme::muted()).child(tr_shared("news_linked_sample_parent", &[])))
}

fn row(i: usize, f: Frame) -> Stateful<Div> {
    let up = f.up && i == ASKS;
    let (state, sub) = match i {
        0 => ("working", tr_shared("news_linked_sample_task_parent", &[])),
        ASKS if up => ("awaiting_input", super::group_tags::SAMPLE_QUESTION.to_owned()),
        ASKS => ("working", tr_shared("news_linked_sample_task_tests", &[])),
        _ => ("idle", tr_shared("news_linked_sample_task_docs", &[])),
    };
    let names = ["news_linked_sample_parent", "news_linked_sample_child_tests", "news_linked_sample_child_docs"];
    let look = chrome::AvatarLook::new(if i == ASKS { "codex" } else { "claude" }, None, state, false).calm(theme::background(), 1., false);
    let color = if state == "idle" { theme::muted() } else { theme::text() };
    let el = app::session_row_frame(SharedString::from(format!("news-tree-row-{i}")), false).items_start().h(px(SLOT - 2.)).py(px(8.)).line_height(relative(1.3))
        .child(chrome::session_avatar(&look, 20., None))
        .child(app::session_row_text()
            .child(div().flex().items_center()
                .when(up, |el| el.child(div().flex_shrink_0().text_color(theme::faint()).child(format!("{CODE} · "))))
                .child(app::session_row_name(tr_shared(names[i], &[])).text_color(color)))
            .child(app::session_row_summary(sub, if up { theme::waiting() } else { theme::muted() }, 1)));
    if up { el } else { app::group_edge(el, GroupLines::Tree, i == names.len() - 1, None, false) }
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: quadro parado com a sessão já no topo e as outras na árvore.
    let f = if cx.reduce_motion() { Frame { up: true, lift: 1. } } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let at = |top: f32| div().absolute().left_0().right_0().top(px(top));
    // Quem sobe vem por último: passa por cima das outras.
    let rows = [0, 2, ASKS].map(|i| at(row_top(i, f.lift)).child(row(i, f)));
    let list = div().relative().w(px(300.).min(width - px(28.))).h_full()
        .child(at(0.).opacity(f.lift).px(px(8.)).child(chrome::section_label(tr_shared("native_sidebar_awaiting", &[]))))
        .child(at(SECTION * f.lift).child(header()))
        .children(rows);
    div().id("news-session-tree").relative().w(width).h(px(232.)).p(px(14.)).rounded(px(9.)).border_1()
        .border_color(theme::border().alpha(0.06)).overflow_hidden().text_color(theme::text())
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .flex().justify_center()
        .child(list)
        // Miniatura só leitura: nada aqui dentro recebe o mouse.
        .child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn who_asks_goes_up_and_comes_back_when_answered() {
        assert_eq!(frame(0.5), Frame { up: false, lift: 0. });
        assert_eq!(frame(ASK), Frame { up: true, lift: 0. });
        assert_eq!(frame(3.), Frame { up: true, lift: 1. });
        assert_eq!(frame(ANSWER), Frame { up: false, lift: 1. });
        assert_eq!(frame(6.5), Frame { up: false, lift: 0. });
    }

    #[test]
    fn the_others_close_the_gap_and_keep_their_order() {
        assert_eq!([0, 1, 2].map(|i| row_top(i, 0.)), [HEAD, HEAD + SLOT, HEAD + 2. * SLOT]);
        assert_eq!([0, 2].map(|i| row_top(i, 1.)), [SECTION + HEAD, SECTION + HEAD + SLOT]);
        assert!(row_top(ASKS, 1.) < SECTION, "acima do cabeçalho do grupo");
    }

    #[test]
    fn repaints_every_frame_only_while_sliding() {
        assert_eq!(until_next_step(ASK), FRAME);
        assert!((until_next_step(3.) - (ANSWER - 3.)).abs() < 1e-4);
    }
}
