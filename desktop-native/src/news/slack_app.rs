//! `slack-um-clique`: o cartão do Slack no catálogo das Integrações; o ponteiro aperta Conectar, o login volta pelo app e
//! o aviso de conta conectada aparece, com o cartão já marcado como adicionado. O mesmo roteiro serve o Google
//! (`google_app.rs`), cujo login volta pelo servidor, sem o aviso.

use std::time::Instant;
use gpui_kit::{assets::IconName, base::Selectable, component::{ActiveTheme, Icon, button::*}, *};
use crate::{app::{self, chrome}, i18n::tr_shared, theme};

const CYCLE: f32 = 6.;
/// O ponteiro chega ao Conectar em `POINTER_STEPS` degraus de `POINTER_STEP`.
const POINTER: f32 = 0.8;
const POINTER_STEP: f32 = 0.15;
const POINTER_STEPS: u8 = 3;
/// O Conectar fica apertado até o login sair para o navegador.
const PRESS: f32 = 1.6;
/// O navegador devolve o login ao app: primeiro "concluindo", depois a conta conectada até o ciclo recomeçar.
const WORKING: f32 = 2.;
const DONE: f32 = 3.;
/// Movimento reduzido: a conta conectada, que é o que a novidade promete.
const STILL: f32 = 4.;
const POINTER_AT: [(f32, f32); POINTER_STEPS as usize] = [(-70., 30.), (-30., 20.), (30., 12.)];

/// Abaixo desta largura (o cartão deitado do "Atualizar?") fica só o cabeçalho do cartão com o botão.
const COMPACT_BELOW: f32 = 240.;
const STAGE_HEIGHT: f32 = 300.;
const COMPACT_HEIGHT: f32 = 112.;
const CARD_WIDTH: f32 = 280.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Notice { Working, Done }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Frame { pointer: Option<u8>, pressed: bool, notice: Option<Notice> }

fn frame(t: f32) -> Frame {
    let pointer = (t >= POINTER && t < WORKING).then(|| (((t - POINTER) / POINTER_STEP).floor() as u8).min(POINTER_STEPS - 1));
    let notice = if t >= DONE { Some(Notice::Done) } else if t >= WORKING { Some(Notice::Working) } else { None };
    Frame { pointer, pressed: t >= PRESS && t < WORKING, notice }
}

/// Segundos até o próximo instante em que o quadro muda: o roteiro anda em degraus, não a cada quadro.
fn until_next_step(t: f32) -> f32 {
    (0..POINTER_STEPS).map(|k| POINTER + k as f32 * POINTER_STEP).chain([PRESS, WORKING, DONE, CYCLE])
        .filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

/// O Conectar da miniatura: sem clique nem Tab, apertado no degrau certo e com o ponteiro preso ao canto dele.
fn connect_button(button: Button, f: Frame) -> AnyElement {
    let pointer = f.pointer.map(|step| {
        let (left, top) = POINTER_AT[step as usize];
        chrome::small_icon(IconName::MousePointerClick, 16., theme::text()).absolute().left(px(left)).top(px(top))
    });
    div().relative().child(button.tab_stop(false).selected(f.pressed)).children(pointer).into_any_element()
}

/// O aviso no desenho do `Notification` do gpui-kit, com o texto que o app mostra quando o login volta.
fn toast(notice: Notice, cx: &App) -> Div {
    let (icon, color, key) = match notice {
        Notice::Working => (IconName::Info, cx.theme().info, "integrations_oauth_callback_working"),
        Notice::Done => (IconName::CircleCheck, cx.theme().success, "integrations_oauth_callback_done"),
    };
    div().relative().w(px(220.)).py(px(14.)).px(px(16.)).border_1().border_color(cx.theme().border).bg(cx.theme().tokens.popover)
        .rounded(cx.theme().radius_lg).shadow(theme::popover_shadow())
        .child(div().absolute().top(px(16.)).left(px(16.)).child(Icon::new(icon).text_color(color)))
        .child(div().pl(px(24.)).text_sm().whitespace_normal().child(tr_shared(key, &[])))
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let slack = app::CatalogPreset::one_click_demo(
        app::SLACK_APP_PRESET,
        "Slack",
        tr_shared("news_slack_app_description", &[]),
        app::Brand { icon: "slack".into(), color: "#4A154B".into() },
    );
    render_card(started, width, "news-slack-app", STAGE_HEIGHT, true, &slack, window, cx)
}

/// O roteiro de um clique sobre o cartão de `preset`; `toast_shown` = o aviso do login que volta pelo app, que só
/// existe no Slack.
pub(super) fn render_card(
    started: Instant,
    width: Pixels,
    id: &'static str,
    stage_height: f32,
    toast_shown: bool,
    preset: &app::CatalogPreset,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let f = if cx.reduce_motion() { frame(STILL) } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let compact = width < px(COMPACT_BELOW);
    let connected = f.notice == Some(Notice::Done);
    let card = app::demo_card_view(preset, connected, !compact, |button| connect_button(button, f));
    let stage = div().id(id).relative().w(width).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.08))
        .overflow_hidden().text_color(theme::text())
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)));
    // Miniatura só leitura: nada responde ao mouse.
    let shield = div().absolute().top_0().left_0().size_full().block_mouse_except_scroll();
    if compact {
        return stage.h(px(COMPACT_HEIGHT)).p(px(8.)).child(card).child(shield).into_any_element();
    }
    let shown = f.notice.filter(|_| toast_shown).map(|notice| div().absolute().right(px(12.)).bottom(px(12.)).child(toast(notice, cx)));
    stage.h(px(stage_height)).p(px(12.)).child(card.w(px(CARD_WIDTH.min(f32::from(width) - 24.)))).children(shown).child(shield)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn pointer_presses_connect_then_the_account_is_connected() {
        assert_eq!(frame(0.5), Frame { pointer: None, pressed: false, notice: None });
        assert_eq!(frame(0.9).pointer, Some(0));
        assert_eq!(frame(1.7), Frame { pointer: Some(2), pressed: true, notice: None });
        assert_eq!(frame(2.5), Frame { pointer: None, pressed: false, notice: Some(Notice::Working) });
        assert_eq!(frame(STILL), Frame { pointer: None, pressed: false, notice: Some(Notice::Done) });
    }

    #[test]
    fn repaint_waits_for_the_next_step() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.2), 0.6));
        assert!(close(until_next_step(2.5), 0.5));
        assert!(close(until_next_step(3.5), 2.5));
    }
}
