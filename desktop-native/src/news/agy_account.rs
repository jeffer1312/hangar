//! `antigravity-outra-conta`: na conversa nova do Antigravity, a pílula da conta abre as contas do Google; escolhida a
//! adicional, o modo passa a sem terminal e o menu do modo diz por quê.

use std::time::Instant;
use gpui_kit::{assets::IconName, base::Selectable, component::{ActiveTheme, Disableable}, *};
use crate::{app::{self, chrome}, i18n::{tr, tr_shared}, theme};

const CYCLE: f32 = 6.;
/// O clique na pílula da conta abre as contas do Google.
const OPEN: f32 = 0.8;
/// O visto passa para a conta adicional.
const PICK: f32 = 1.8;
/// O menu fecha: a pílula mostra a conta e a do modo já diz "Sem terminal".
const CLOSE: f32 = 2.4;
/// O menu do modo abre, com "No terminal" apagado e a linha que explica.
const MODE: f32 = 3.2;
const DONE: f32 = 5.6;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame { accounts: bool, extra: bool, mode: bool }

fn frame(t: f32) -> Frame {
    Frame { accounts: (OPEN..CLOSE).contains(&t), extra: t >= PICK, mode: (MODE..DONE).contains(&t) }
}

/// Segundos até o próximo instante em que o quadro muda: o roteiro anda em degraus, não a cada quadro.
fn until_next_step(t: f32) -> f32 {
    [OPEN, PICK, CLOSE, MODE, DONE, CYCLE].into_iter().filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: quadro parado no menu do modo, com a conta adicional escolhida.
    let Frame { accounts, extra, mode } = if cx.reduce_motion() { frame(MODE) } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let field = div().text_size(px(13.5)).min_h(px(22.)).flex().items_center().overflow_hidden()
        .child(div().truncate().text_color(cx.theme().muted_foreground).child(tr("composer").replace("{agent}", "Antigravity")));
    let send = app::send_button("send", false, tr("send"), cx).tab_stop(false);
    let composer = app::composer_card(false).w_full().child(field).child(app::composer_control_row([], [], send));
    let (default, work) = (tr("create_agy_default"), tr_shared("news_tags_sample_account_work", &[]));
    let pills = div().flex().items_center().gap(px(2.)).pt(px(2.)).pl(px(6.))
        .child(app::quiet_button("news-agy-machine", IconName::Monitor, tr("news_login_browser_home"), true, cx).tab_stop(false))
        .child(app::quiet_button("news-agy-account", IconName::CircleUser, if extra { work.clone() } else { default.clone() }, true, cx)
            .selected(accounts).tab_stop(false))
        .child(app::quiet_button("news-agy-mode", IconName::SquareTerminal, tr(if extra { "create_mode_headless" } else { "create_mode_tmux" }), true, cx)
            .selected(mode).tab_stop(false));
    let menu = |content: AnyElement| div().pl(px(6.)).pt(px(4.)).child(div().w_full().max_w(px(320.)).child(chrome::popover(content, false)));
    // A marca da conta sem etiqueta, como no menu de verdade.
    let row = |id: &'static str, on: bool, label: String| app::menu_row_marked(id, on, Some(chrome::small_icon(IconName::CircleUser, 14., theme::faint()).into_any_element()), label,
        tr("create_agy_signed_in"), None).tab_stop(false).into_any_element();
    let list = accounts.then(|| menu(div().p(px(4.)).flex().flex_col().gap(px(2.))
        .child(row("news-agy-default", !extra, default)).child(row("news-agy-work", extra, work)).into_any_element()));
    let modes = mode.then(|| menu(app::mode_menu(app::mode_row("news-agy-mode-tmux", false, false, false).disabled(true).tab_stop(false),
        app::mode_row("news-agy-mode-headless", true, true, false).tab_stop(false), true).into_any_element()));
    // Altura do quadro com o menu do modo aberto: o cartão não pula entre os passos.
    div().id("news-agy-account").w(width).min_h(px(330.)).overflow_hidden().p(px(14.)).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06))
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .child(composer).child(pills).children(list).children(modes).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn the_extra_account_is_picked_then_the_mode_menu_explains() {
        assert_eq!(frame(0.3), Frame { accounts: false, extra: false, mode: false });
        assert_eq!(frame(1.), Frame { accounts: true, extra: false, mode: false });
        assert_eq!(frame(2.), Frame { accounts: true, extra: true, mode: false });
        assert_eq!(frame(2.8), Frame { accounts: false, extra: true, mode: false });
        assert_eq!(frame(4.), Frame { accounts: false, extra: true, mode: true });
        assert_eq!(frame(5.8), Frame { accounts: false, extra: true, mode: false });
    }
}
