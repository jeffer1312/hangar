//! `aviso-login-vencendo`: o aviso de login perto de vencer surge embaixo da lista de sessões, e o ponteiro aperta
//! Fazer login, que leva à página de Contas.

use std::time::Instant;
use gpui_kit::{assets::IconName, base::Selectable, prelude::FluentBuilder, *};
use crate::{app::{self, chrome, RowSub}, i18n::tr_shared, theme};

const CYCLE: f32 = 6.;
/// O aviso chega pela lista: antes disto ela está sem ele.
const SHOW: f32 = 1.;
/// O ponteiro chega ao botão em `POINTER_STEPS` degraus de `POINTER_STEP`, aperta e sai.
const POINTER: f32 = 2.4;
const POINTER_STEP: f32 = 0.15;
const POINTER_STEPS: u8 = 3;
const PRESS: f32 = 3.;
const RELEASE: f32 = 3.6;
const LEAVE: f32 = 4.2;
/// Posições do ponteiro em relação ao canto do botão, do caminho até o aperto.
const POINTER_AT: [(f32, f32); POINTER_STEPS as usize] = [(190., 38.), (150., 22.), (118., 8.)];
/// Conta e prazo de exemplo: o login vence em 3 h.
const SAMPLE_LEFT: f64 = 3. * 3600.;

/// Abaixo desta largura (o cartão deitado do "Atualizar?") fica só o aviso.
const COMPACT_BELOW: f32 = 240.;
const STAGE_HEIGHT: f32 = 330.;
const LIST_WIDTH: f32 = 270.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Frame { shown: bool, pointer: Option<u8>, pressed: bool }

fn frame(t: f32) -> Frame {
    let pointer = (t >= POINTER && t < LEAVE).then(|| (((t - POINTER) / POINTER_STEP).floor() as u8).min(POINTER_STEPS - 1));
    Frame { shown: t >= SHOW, pointer, pressed: t >= PRESS && t < RELEASE }
}

/// Segundos até o próximo instante em que o quadro muda: o roteiro anda em degraus, não a cada quadro.
fn until_next_step(t: f32) -> f32 {
    (0..POINTER_STEPS).map(|k| POINTER + k as f32 * POINTER_STEP).chain([SHOW, PRESS, RELEASE, LEAVE, CYCLE])
        .filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

/// A linha da lista como o app a desenha: marca, nome e a linha de baixo quando há.
fn row(i: usize, name: String, provider: &'static str, state: &'static str, sub: Option<(String, RowSub)>) -> Stateful<Div> {
    let avatar = chrome::session_avatar(&chrome::AvatarLook::new(provider, None, state, false), 30., None);
    app::session_row_frame(SharedString::from(format!("news-login-expiring-row-{i}")), i == 0)
        .child(avatar)
        .child(app::session_row_text().child(div().flex().items_center().child(app::session_row_name(name)))
            .when_some(sub, |el, (text, kind)| el.child(app::session_row_sub(text, kind, theme::muted(), state == "working"))))
}

/// O aviso da lista com o botão da miniatura: sem clique nem Tab, apertado no degrau certo e com o ponteiro preso a ele.
fn banner(f: Frame) -> Stateful<Div> {
    let pointer = f.pointer.map(|step| {
        let (left, top) = POINTER_AT[step as usize];
        // Na cor de destaque, o ponteiro aparece tanto no fundo escuro quanto sobre o botão claro.
        chrome::small_icon(IconName::MousePointerClick, 16., theme::accent()).absolute().left(px(left)).top(px(top))
    });
    let button = app::login_expiring_button("news-login-expiring-open".into()).w_full().tab_stop(false).selected(f.pressed);
    let lines = vec![app::login_expiring_line(&tr_shared("news_login_expiring_sample_account", &[]), SAMPLE_LEFT)];
    app::login_expiring_banner("news-login-expiring".into(), None, lines, div().relative().w_full().child(button).children(pointer))
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: o aviso já na lista e o botão apertado, que é o que a novidade mostra.
    let f = if cx.reduce_motion() { Frame { shown: true, pointer: Some(POINTER_STEPS - 1), pressed: true } } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let stage = div().id("news-login-expiring-stage").relative().w(width).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06))
        .overflow_hidden().text_color(theme::text())
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)));
    // Miniatura só leitura: nada aqui dentro recebe o mouse.
    let shield = div().absolute().top_0().left_0().size_full().block_mouse_except_scroll();
    if width < px(COMPACT_BELOW) {
        return stage.p(px(4.)).child(banner(Frame { shown: true, ..f })).child(shield).into_any_element();
    }
    let list = div().w(px(LIST_WIDTH).min(width - px(28.))).flex().flex_col().gap(px(2.))
        .child(row(0, tr_shared("news_tags_sample_session", &[]), "claude", "working",
            Some((tr_shared("news_codex_agent_task", &[]), RowSub::Working))))
        .child(row(1, tr_shared("news_tags_sample_session_other", &[]), "claude", "idle",
            Some((tr_shared("news_codex_split", &[]), RowSub::Reply))))
        .child(row(2, tr_shared("news_rename_sample_generic", &[]), "claude", "idle", None))
        .when(f.shown, |el| el.child(banner(f)));
    stage.h(px(STAGE_HEIGHT)).p(px(14.)).child(list).child(shield).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn the_notice_arrives_then_the_pointer_presses_login() {
        assert_eq!(frame(0.5), Frame { shown: false, pointer: None, pressed: false });
        assert_eq!(frame(1.5), Frame { shown: true, pointer: None, pressed: false });
        assert_eq!(frame(2.5).pointer, Some(0));
        assert_eq!(frame(3.2), Frame { shown: true, pointer: Some(2), pressed: true });
        assert_eq!(frame(3.9), Frame { shown: true, pointer: Some(2), pressed: false });
        assert_eq!(frame(5.), Frame { shown: true, pointer: None, pressed: false });
    }

    #[test]
    fn repaint_waits_for_the_next_step() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.2), 0.8));
        assert!(close(until_next_step(2.5), 0.05));
        assert!(close(until_next_step(4.5), 1.5));
    }

    #[test]
    fn the_sample_says_three_hours() {
        crate::i18n::english_in_this_thread(false);
        let account = tr_shared("news_login_expiring_sample_account", &[]);
        assert_eq!(app::login_expiring_line(&account, SAMPLE_LEFT),
            tr_shared("login_expiring_hours", &[("label", &account), ("hours", "3")]));
    }
}
