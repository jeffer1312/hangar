//! `pergunta-na-pilula`: minimizar a pergunta do agente deixa uma pílula acima do compositor, para reler o que veio
//! antes; o clique nela traz a pergunta de volta.

use std::time::Instant;
use gpui_kit::{component::ActiveTheme, *};
use crate::{app, i18n::tr, theme};

const CYCLE: f32 = 7.;
/// A pergunta é minimizada e vira a pílula.
const MINIMIZE: f32 = 2.;
/// O clique na pílula traz a pergunta de volta.
const REOPEN: f32 = 4.8;
const STAGE_HEIGHT: f32 = 330.;

/// A pergunta está recolhida na pílula no instante `t` do roteiro.
fn minimized(t: f32) -> bool { (MINIMIZE..REOPEN).contains(&t) }

/// Segundos até o próximo degrau do roteiro: entre eles nada se mexe.
fn until_next_step(t: f32) -> f32 {
    [MINIMIZE, REOPEN, CYCLE].into_iter().filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: a conversa à vista com a pílula no pé, que é o que explica o recurso.
    let pill = if cx.reduce_motion() { true } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        minimized(t)
    };
    let scroll = ScrollHandle::new();
    let text = |key: &str| div().text_size(px(12.5)).line_height(px(18.)).text_color(theme::body_text()).child(tr(key));
    let user = |key: &str| div().flex().justify_end().child(app::user_bubble(div().text_size(px(12.)).child(tr(key))).px(px(10.)).py(px(6.)).rounded(px(12.)));
    let messages = div().flex().flex_col().gap(px(10.))
        .child(user("news_questions_sample_user")).child(text("news_questions_sample_reply"))
        .child(user("news_questions_sample_user_2")).child(text("news_questions_sample_reply_2"));
    // A pergunta aberta como o cartão real a desenha; minimizada, a pílula no mesmo lugar, acima do compositor.
    let card = if pill { div().py_1().flex().justify_center().child(app::ask_reopen_pill(0, 1, cx).tab_stop(false)).into_any_element() }
        else { app::ask_card_with_toggle(super::questions_panel::parts(false), &scroll, 200., app::ask_card_toggle().tab_stop(false)) };
    let field = div().text_size(px(12.)).min_h(px(18.)).truncate().text_color(cx.theme().muted_foreground)
        .child(tr("composer").replace("{agent}", "Claude"));
    let composer = app::composer_card(false).gap(px(6.)).p(px(8.)).pl(px(12.)).rounded(px(12.)).child(field)
        .child(app::composer_control_row([], [], app::send_button("news-question-pill-send", false, tr("send"), cx).tab_stop(false)));
    let conversation = div().flex_1().min_h_0().overflow_hidden().flex().flex_col().justify_end().child(messages);
    let stage = div().id("news-question-pill").relative().w(width).h(px(STAGE_HEIGHT)).rounded(px(9.)).border_1()
        .border_color(theme::border().alpha(0.06)).overflow_hidden().text_color(theme::text()).flex().flex_col().gap(px(8.)).p(px(10.))
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .child(conversation)
        .child(div().flex_shrink_0().flex().flex_col().child(card))
        .child(composer);
    // Miniatura só leitura: nada aqui dentro recebe o mouse.
    stage.child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll()).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn the_question_folds_into_the_pill_and_comes_back() {
        assert_eq!([0.5, 3., 5.5].map(minimized), [false, true, false]);
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.5), 1.5));
        assert!(close(until_next_step(3.), 1.8));
        assert!(close(until_next_step(5.), 2.));
    }
}
