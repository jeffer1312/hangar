//! `letras-clicaveis`: a resposta do agente com opções em letras ganha uma linha de botões por pergunta; clicar
//! numa letra a marca e põe a resposta curta (`1A 2B`) na caixa de mensagem.

use std::{collections::BTreeMap, time::Instant};
use gpui_kit::{component::{ActiveTheme, text::TextView}, prelude::FluentBuilder, *};
use crate::{app, i18n::tr, lettered_questions, theme};

const CYCLE: f32 = 7.;
/// Os cliques: a letra de cada pergunta, na ordem.
const CLICKS: [(f32, u8, char); 2] = [(1.6, 1, 'A'), (3.4, 2, 'B')];
/// A caixa esvazia e as letras se apagam até o ciclo recomeçar.
const CLEAR: f32 = 6.4;
/// Abaixo desta largura (o cartão deitado do "Atualizar?") a resposta não cabe legível: ficam as letras e a caixa.
const COMPACT_BELOW: f32 = 240.;

/// As letras marcadas no instante `t` do ciclo.
fn picks(t: f32) -> lettered_questions::LetteredPicks {
    if t >= CLEAR { return BTreeMap::new(); }
    CLICKS.iter().filter(|(at, _, _)| t >= *at).map(|(_, n, letter)| (Some(*n), letter.to_string())).collect()
}

/// Segundos até o próximo instante em que o quadro muda: o roteiro anda em degraus, não a cada quadro.
fn until_next_step(t: f32) -> f32 {
    CLICKS.iter().map(|(at, _, _)| *at).chain([CLEAR, CYCLE]).filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: as duas letras marcadas e a resposta já na caixa.
    let t = if cx.reduce_motion() { CLEAR - 0.1 } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        t
    };
    let picks = picks(t);
    let compact = width < px(COMPACT_BELOW);
    let message = tr("news_lettered_sample");
    // As mesmas letras que a conversa acharia na resposta, pelo mesmo leitor, cada linha logo abaixo da pergunta.
    let text = |n: usize, source: &str| div().text_size(px(12.5)).line_height(px(18.)).text_color(theme::body_text())
        .child(TextView::markdown(SharedString::from(format!("news-lettered-message-{n}")), source.trim().to_owned()).selectable(false).scrollable(false))
        .into_any_element();
    let mut from = 0;
    let mut body = Vec::new();
    for (n, (end, question)) in lettered_questions::cuts(&message).into_iter().enumerate() {
        if !compact { body.push(text(n, &message[from..end])); }
        let number = question.number;
        body.push(app::lettered_line(if compact { number } else { None }, question.letters.into_iter()
            .map(|letter| app::lettered_button("news", number, letter, lettered_questions::is_picked(&picks, number, letter), cx).tab_stop(false)))
            .into_any_element());
        from = end;
    }
    let answer = lettered_questions::compose(&picks);
    let size = if compact { 10.5 } else { 13. };
    let field = div().text_size(px(size)).min_h(px(if compact { 16. } else { 20. })).flex().items_center().gap(px(1.)).overflow_hidden()
        .map(|el| if answer.is_empty() {
            el.child(div().truncate().text_color(cx.theme().muted_foreground).child(tr("composer").replace("{agent}", "Claude")))
        } else {
            // A letra põe o foco na caixa, como na conversa: o cursor fica depois da resposta.
            el.child(div().truncate().text_color(theme::text()).child(answer.clone()))
                .child(div().flex_shrink_0().w(px(1.5)).h(px(size + 2.5)).bg(cx.theme().caret))
        });
    let focused = !answer.is_empty();
    let pad = if compact { 8. } else { 14. };
    let composer = if compact { app::composer_card(focused).p(px(4.)).pl(px(8.)).rounded(px(7.)).gap_0().child(field) } else {
        let [commands, attach, recent] = app::composer_icons(cx);
        let left = [commands, attach, recent, app::composer_mic(tr("dictation_start"), cx)]
            .map(|button| button.w(px(26.)).h(px(26.)).tab_stop(false).into_any_element());
        let send = app::send_button("send", focused, tr("send"), cx).tab_stop(false);
        app::composer_card(focused).w_full().child(field).child(app::composer_control_row(left, [], send))
    };
    div().id("news-lettered-answers").relative().w(width).p(px(pad)).rounded(px(9.)).border_1()
        .border_color(theme::border().alpha(0.06)).overflow_hidden().text_color(theme::text()).flex().flex_col().gap(px(if compact { 8. } else { 12. }))
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .child(div().flex().flex_col().gap(px(6.)).children(body))
        .child(composer)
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
    fn each_click_adds_its_letter_to_the_answer() {
        assert_eq!(lettered_questions::compose(&picks(0.5)), "");
        assert_eq!(lettered_questions::compose(&picks(2.)), "1A");
        assert_eq!(lettered_questions::compose(&picks(4.)), "1A 2B");
        assert_eq!(lettered_questions::compose(&picks(6.5)), "");
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.5), 1.1));
        assert!(close(until_next_step(4.), 2.4));
        assert!(close(until_next_step(6.5), 0.5));
    }
}
