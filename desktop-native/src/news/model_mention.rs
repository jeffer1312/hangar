//! `modelo-com-arroba`: `@` e um modelo no campo abre a lista por agente e conta; a escolha vira etiqueta na frase e,
//! enviada a mensagem, o subagente aparece como linha na conversa.

use std::time::Instant;
use gpui_kit::{component::ActiveTheme, prelude::FluentBuilder, *};
use crate::{app::{self, chrome}, context_refs::Model, i18n::{tr, tr_shared}, theme};

const QUERY: &str = "@opus";
const MODEL: &str = "Opus 5.6";
const TYPE_FROM: f32 = 0.5;
const LETTER: f32 = 0.09;
/// A escolha desce para a segunda linha da lista.
const MOVE: f32 = 3.;
const PICK: f32 = 3.9;
const SEND: f32 = 6.2;
const CYCLE: f32 = 10.;
/// Altura do quadro com a lista aberta: o cartão não pula entre os passos.
const STAGE_HEIGHT: f32 = 286.;
/// Abaixo desta largura (o cartão deitado do "Atualizar?") fica só o campo.
const COMPACT_BELOW: f32 = 320.;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    /// Letras do começo da frase e do `@` já no campo.
    Typing(usize),
    /// A lista aberta, com esta linha marcada.
    Choosing(usize),
    /// A etiqueta no campo e as letras do resto da frase.
    Writing(usize),
    Sent,
}

/// Letras digitadas até `t` por quem começou em `from`.
fn letters(t: f32, from: f32) -> usize { ((t - from) / LETTER + 1.).max(0.) as usize }

/// O quadro no instante `t` do ciclo; `head` são as letras até o fim do `@`.
fn step(t: f32, head: usize) -> Step {
    if t >= SEND { return Step::Sent; }
    if t >= PICK { return Step::Writing(letters(t, PICK)); }
    match letters(t, TYPE_FROM) {
        typed if typed < head => Step::Typing(typed),
        _ => Step::Choosing(usize::from(t >= MOVE)),
    }
}

/// Segundos até o próximo instante em que o quadro muda: o roteiro anda em degraus, não a cada quadro.
fn until_next_step(t: f32, head: usize, rest: usize) -> f32 {
    let typing = |from: f32, count: usize| (0..count).map(move |k| from + k as f32 * LETTER);
    typing(TYPE_FROM, head).chain(typing(PICK, rest)).chain([MOVE, PICK, SEND, CYCLE]).filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

fn first(text: &str, count: usize) -> String { text.chars().take(count).collect() }

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let compact = width < px(COMPACT_BELOW);
    let before = tr_shared("news_model_mention_sample_before", &[]);
    let after = tr_shared("news_model_mention_sample_after", &[]);
    let head = format!("{before}{QUERY}");
    let (head_len, rest_len) = (head.chars().count(), after.chars().count());
    // Movimento reduzido: o fim, com a mensagem enviada e o subagente; no cartão deitado, a etiqueta no campo.
    let step = if cx.reduce_motion() { if compact { Step::Writing(rest_len) } else { Step::Sent } } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t, head_len, rest_len), window, cx);
        self::step(t, head_len)
    };
    let account = tr_shared("news_model_mention_account", &[]);
    let model = Model { provider: "claude".into(), model: String::new(), label: MODEL.into(), account: String::new(), account_label: account.clone(),
        token: MODEL.into(), comment: String::new() };
    let phrase = |rest: String| div().min_w_0().flex().items_center().gap(px(4.)).whitespace_nowrap().text_color(theme::text())
        .child(before.trim_end().to_owned()).child(app::model_tag(&model, px(if compact { 20. } else { 23. }), false).flex_shrink_0())
        .child(div().min_w_0().truncate().child(rest.trim_start().to_owned()));

    let size = if compact { 11. } else { 13.5 };
    let caret = div().flex_shrink_0().w(px(1.5)).h(px(size + 2.5)).bg(cx.theme().caret);
    let field = div().h(px(24.)).flex().items_center().gap(px(1.)).text_size(px(size)).overflow_hidden().map(|el| match step {
        Step::Typing(0) | Step::Sent => el.child(caret)
            .child(div().truncate().text_color(cx.theme().muted_foreground).child(tr("composer").replace("{agent}", "Codex"))),
        Step::Typing(count) => el.child(div().truncate().text_color(theme::text()).child(first(&head, count))).child(caret),
        Step::Choosing(_) => el.child(div().truncate().text_color(theme::text()).child(head.clone())).child(caret),
        Step::Writing(count) => el.child(phrase(first(&after, count))).child(caret),
    });
    if compact {
        let composer = app::composer_card(true).w_full().p(px(4.)).pl(px(8.)).rounded(px(7.)).child(field);
        return div().id("news-model-mention").w(width).h(px(74.)).px(px(8.)).flex().items_center().rounded(px(8.)).border_1()
            .border_color(theme::border().alpha(0.07)).bg(theme::inset()).overflow_hidden().child(composer).into_any_element();
    }

    let send = app::send_button("send", !matches!(step, Step::Typing(0) | Step::Sent), tr("send"), cx).tab_stop(false);
    let left = app::composer_icons(cx).map(|button| button.w(px(26.)).h(px(26.)).tab_stop(false).into_any_element());
    let right = [app::model_pill("news-model-mention-model", "codex", "GPT-6-Luna".into(), None, None, cx).tab_stop(false).into_any_element()];
    let composer = app::composer_card(true).w_full().child(field).child(app::composer_control_row(left, right, send));
    let above = match step {
        Step::Choosing(marked) => {
            let rows = [("claude", None, None), ("claude", Some(account), Some(11.)), ("antigravity", Some(String::new()), None)];
            let list = div().w(px((f32::from(width) - 28.).min(420.))).p(px(4.)).flex().flex_col().gap(px(1.)).child(app::mention_model_title(MODEL))
                .children(rows.into_iter().enumerate().map(|(ix, (provider, account, used))| div().w_full().h(px(36.)).px(px(9.)).rounded(px(8.))
                    .when(ix == marked, |el| el.bg(theme::hover())).child(app::mention_model_row(provider, account, used, ix == marked))));
            div().flex().child(chrome::popover(list.into_any_element(), false))
        }
        Step::Sent => {
            let working = (tr_shared("subagent_group_working", &[("count", "1")]), theme::muted());
            let mark = chrome::WorkingMark::new("news-model-mention-mark", 9., theme::accent()).into_any_element();
            let row = app::linked_row_face("claude", tr_shared("news_model_mention_task", &[]), format!("{MODEL} · {account}"), Some(mark),
                tr("working_line"), theme::muted(), None);
            div().flex().flex_col().gap(px(12.))
                .child(div().flex().justify_end().child(app::user_bubble(phrase(after.clone()).text_size(px(13.5)))))
                .child(app::linked_group_frame(tr_shared("subagent_group_one", &[]), vec![working]).child(div().w_full().h(px(40.)).px(px(9.)).child(row)))
        }
        Step::Typing(_) | Step::Writing(_) => div(),
    };
    div().id("news-model-mention").relative().w(width).h(px(STAGE_HEIGHT)).p(px(14.)).flex().flex_col().justify_end().gap(px(10.)).rounded(px(9.)).border_1()
        .border_color(theme::border().alpha(0.06)).overflow_hidden().text_color(theme::text())
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .child(above).child(composer)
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
    fn the_name_is_typed_chosen_and_sent() {
        assert_eq!(step(0.2, 14), Step::Typing(0));
        assert_eq!(step(TYPE_FROM + 0.01, 14), Step::Typing(1));
        assert_eq!(step(2.5, 14), Step::Choosing(0));
        assert_eq!(step(MOVE, 14), Step::Choosing(1));
        assert_eq!(step(PICK + 0.01, 14), Step::Writing(1));
        assert_eq!(step(SEND, 14), Step::Sent);
    }

    #[test]
    fn repaint_waits_for_the_next_letter_or_step() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.2, 14, 16), TYPE_FROM - 0.2));
        assert!(close(until_next_step(TYPE_FROM, 14, 16), LETTER));
        assert!(close(until_next_step(2.5, 14, 16), MOVE - 2.5));
        assert!(close(until_next_step(7., 14, 16), CYCLE - 7.));
    }
}
