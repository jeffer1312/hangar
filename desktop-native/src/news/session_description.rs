//! `descricao-da-sessao`: a linha sob o nome no cabeçalho da conversa ganha um clique, vira campo, recebe a descrição e
//! fica gravada, apagada, embaixo do nome.

use std::time::Instant;
use gpui_kit::{assets::IconName, component::ActiveTheme, prelude::FluentBuilder, *};
use crate::{app::{self, chrome}, i18n::tr_shared, theme};

const CYCLE: f32 = 6.5;
/// O ponteiro chega na linha vazia e ela acende, como no hover da tela.
const POINTER: f32 = 0.6;
/// O clique: a linha vira campo, vazio e com o cursor.
const CLICK: f32 = 1.3;
/// A descrição é digitada letra a letra entre estes dois instantes, qualquer que seja o tamanho dela no idioma.
const TYPE_START: f32 = 1.6;
const TYPE_END: f32 = 4.;
/// O Enter: a linha volta a ser texto, agora com a descrição.
const ENTER: f32 = 4.5;
/// Sessão de exemplo: é dado, não texto de interface.
const SESSION_NAME: &str = "ABC-123";

#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame { pointer: bool, editing: bool, typed: usize, saved: bool }

/// Quando a letra `i` de `letters` aparece no campo.
fn letter_at(i: usize, letters: usize) -> f32 {
    TYPE_START + i as f32 * (TYPE_END - TYPE_START) / letters.max(1) as f32
}

/// O quadro no instante `t` do ciclo, para uma descrição de `letters` letras.
fn frame(t: f32, letters: usize) -> Frame {
    let typed = (0..letters).filter(|i| t >= letter_at(*i, letters)).count();
    Frame { pointer: (POINTER..CLICK).contains(&t), editing: (CLICK..ENTER).contains(&t), typed, saved: t >= ENTER }
}

/// Segundos até o próximo instante em que o quadro muda: o roteiro anda em degraus, não a cada quadro.
fn until_next_step(t: f32, letters: usize) -> f32 {
    (0..letters).map(|i| letter_at(i, letters)).chain([POINTER, CLICK, ENTER, CYCLE])
        .filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

/// O campo como o `Input` extrapequeno da linha o desenha, com foco: o que já foi digitado e o cursor, ou o cursor
/// antes do exemplo apagado.
fn field(typed: String, cx: &App) -> Div {
    let look = cx.theme();
    let caret = div().flex_shrink_0().w(px(1.5)).h(px(12.)).bg(look.caret);
    div().h(px(app::DESCRIPTION_LINE_HEIGHT)).px(px(4.)).flex().items_center().gap(px(1.)).overflow_hidden().text_xs()
        .rounded(look.radius).border_1().border_color(look.ring).bg(look.input_background())
        .map(|el| if typed.is_empty() {
            el.child(caret).child(div().truncate().text_color(look.muted_foreground).child(tr_shared("session_description_add", &[])))
        } else {
            el.child(div().truncate().text_color(theme::text()).child(typed)).child(caret)
        })
}

/// Abaixo desta largura (o cartão deitado do "Atualizar?") o cabeçalho fica sem o avatar.
const COMPACT_BELOW: f32 = 240.;
/// A altura do cabeçalho da conversa: a linha cabe nela sem o nome subir ao editar.
const HEADER_HEIGHT: f32 = 44.;

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let demo = tr_shared("news_session_description_demo", &[]);
    let letters = demo.chars().count();
    // Movimento reduzido: o quadro final, com a descrição já gravada sob o nome.
    let f = if cx.reduce_motion() { Frame { pointer: false, editing: false, typed: letters, saved: true } } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t, letters), window, cx);
        frame(t, letters)
    };
    let compact = width < px(COMPACT_BELOW);
    let line = if f.editing {
        app::description_edit_line(field(demo.chars().take(f.typed).collect(), cx)).into_any_element()
    } else {
        // Miniatura só leitura: o botão sem clique e fora do Tab. Vazia, a linha fica à vista, como sob o ponteiro.
        let text = f.saved.then_some(demo.as_str());
        let button = app::description_button(text, cx).tab_stop(false);
        let lit = div().relative().min_w_0().rounded(px(4.)).when(f.pointer, |el| el.bg(theme::hover())).child(button)
            .when(f.pointer, |el| el.child(chrome::small_icon(IconName::MousePointerClick, 14., theme::text()).absolute().left(px(40.)).top(px(8.))));
        app::description_line(lit).into_any_element()
    };
    let avatar = chrome::session_avatar(&chrome::AvatarLook::new("claude", None, "idle", false), 26., None);
    let header = div().h(px(HEADER_HEIGHT)).flex().items_center().gap(px(10.)).when(!compact, |el| el.child(avatar))
        .child(div().flex_1().min_w_0().flex().flex_col().justify_center()
            .child(div().min_w_0().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(SESSION_NAME))
            .child(line));
    div().id("news-session-description").w(width).px(px(if compact { 10. } else { 18. })).py(px(if compact { 6. } else { 12. }))
        .rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06))
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .child(header).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn script_points_opens_types_and_saves() {
        let empty = Frame { pointer: false, editing: false, typed: 0, saved: false };
        assert_eq!(frame(0.3, 10), empty);
        assert_eq!(frame(0.8, 10), Frame { pointer: true, ..empty });
        assert_eq!(frame(1.4, 10), Frame { editing: true, ..empty });
        assert_eq!(frame(1.6, 10), Frame { editing: true, typed: 1, ..empty });
        assert_eq!(frame(4.2, 10), Frame { editing: true, typed: 10, ..empty });
        assert_eq!(frame(5., 10), Frame { saved: true, typed: 10, ..empty });
    }

    #[test]
    fn repaint_waits_for_the_next_step() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.2, 10), 0.4));
        assert!(close(until_next_step(1.6, 10), 0.24));
        assert!(close(until_next_step(4.2, 10), 0.3));
        assert!(close(until_next_step(5., 10), 1.5));
    }
}
