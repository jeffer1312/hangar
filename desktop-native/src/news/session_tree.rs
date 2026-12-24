//! `arvore-das-sessoes`: as sessões do grupo presas numa árvore; uma faz uma pergunta e é respondida, sem sair do lugar.

use std::time::Instant;
use gpui_kit::{assets::IconName, *};
use crate::{app::{self, chrome}, i18n::tr_shared, row_layout::GroupLines, theme};

const CYCLE: f32 = 7.;
const ASK: f32 = 1.4;
const ANSWER: f32 = 4.8;
const CODE: &str = "ABC-12";
/// Uma linha e o vão de 2 px até a de baixo, como na lista.
const SLOT: f32 = 48.;
const HEAD: f32 = 28.;
/// Quem pergunta, entre os três do grupo.
const ASKS: usize = 1;

fn asking(t: f32) -> bool { (ASK..ANSWER).contains(&t) }

fn until_next_step(t: f32) -> f32 { [ASK, ANSWER, CYCLE].into_iter().filter(|b| *b > t).fold(CYCLE, f32::min) - t }

/// A altura de cada linha do grupo na lista.
fn row_top(i: usize) -> f32 { HEAD + SLOT * i as f32 }

fn header() -> Div {
    div().h(px(26.)).px(px(8.)).flex().items_center().gap(px(6.)).text_xs()
        .child(chrome::small_icon(IconName::ChevronDown, 14., theme::faint()))
        .child(svg().path(crate::GROUP_GLYPH).size(px(13.)).flex_shrink_0().text_color(theme::accent()))
        .child(div().flex_shrink_0().font_weight(FontWeight::SEMIBOLD).text_color(theme::accent_text()).child(CODE))
        .child(div().min_w_0().truncate().text_color(theme::muted()).child(tr_shared("news_linked_sample_parent", &[])))
}

fn row(i: usize, asking: bool) -> Stateful<Div> {
    let asks = asking && i == ASKS;
    let (state, sub) = match i {
        0 => ("working", tr_shared("news_linked_sample_task_parent", &[])),
        ASKS if asks => ("awaiting_input", super::group_tags::SAMPLE_QUESTION.to_owned()),
        ASKS => ("working", tr_shared("news_linked_sample_task_tests", &[])),
        _ => ("idle", tr_shared("news_linked_sample_task_docs", &[])),
    };
    let names = ["news_linked_sample_parent", "news_linked_sample_child_tests", "news_linked_sample_child_docs"];
    let look = chrome::AvatarLook::new(if i == ASKS { "codex" } else { "claude" }, None, state, false).calm(theme::background(), 1., false);
    let color = if state == "idle" { theme::muted() } else { theme::text() };
    let el = app::session_row_frame(SharedString::from(format!("news-tree-row-{i}")), false).items_start().h(px(SLOT - 2.)).py(px(8.)).line_height(relative(1.3))
        .child(chrome::session_avatar(&look, 20., None))
        .child(app::session_row_text()
            .child(app::session_row_name(tr_shared(names[i], &[])).text_color(color))
            .child(app::session_row_summary(sub, if asks { theme::waiting() } else { theme::muted() }, 1)));
    app::group_edge(el, GroupLines::Tree, i == names.len() - 1, None, false)
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: quadro parado com a pergunta à vista.
    let asks = if cx.reduce_motion() { true } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        asking(t)
    };
    let at = |top: f32| div().absolute().left_0().right_0().top(px(top));
    let list = div().relative().w(px(300.).min(width - px(28.))).h_full()
        .child(at(0.).child(header()))
        .children((0..3).map(|i| at(row_top(i)).child(row(i, asks))));
    div().id("news-session-tree").relative().w(width).h(px(200.)).p(px(14.)).rounded(px(9.)).border_1()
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
    fn who_asks_waits_in_place_until_the_answer() {
        assert_eq!([0.5, ASK, 3., ANSWER, 6.5].map(asking), [false, true, true, false, false]);
        assert!((until_next_step(3.) - (ANSWER - 3.)).abs() < 1e-4);
        assert!((until_next_step(6.) - 1.).abs() < 1e-4, "no fim do ciclo volta ao começo");
    }
}
