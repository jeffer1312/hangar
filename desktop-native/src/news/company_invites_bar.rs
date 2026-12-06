//! `convite-empresa-barra`: o convite de um colega chega, o número vermelho acende no ícone de pessoas da barra de cima e o
//! aviso desliza no canto; o aviso some e o número fica até a pessoa responder.

use std::{collections::HashMap, time::Instant};
use gpui_kit::{assets::IconName, component::{ActiveTheme, Icon, button::*}, prelude::FluentBuilder, *};
use crate::{app::{self, chrome}, i18n::{tr_shared, tr_web}, theme};

const CYCLE: f32 = 6.;
/// Quando o convite chega (número e aviso) e quando o aviso começa a sumir.
const ARRIVE: f32 = 1.;
const LEAVE: f32 = 4.;
/// A entrada e a saída do aviso andam em degraus curtos, não a cada quadro.
const STEPS: u32 = 4;
const STEP: f32 = 0.08;
const STAGE_HEIGHT: f32 = 172.;
const BAR_HEIGHT: f32 = 40.;
/// Abaixo desta largura (o cartão deitado do "Atualizar?") fica só a barra com o ícone.
const COMPACT_BELOW: f32 = 240.;
const SAMPLE_WHO: &str = "Ana Souza";
const SAMPLE_SESSION: &str = "checkout-web";

#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame {
    badge: bool,
    /// Quanto do aviso aparece (0 a 1); `None` = fora da tela.
    toast: Option<f32>,
}

fn frame(t: f32) -> Frame {
    if t < ARRIVE { return Frame { badge: false, toast: None } }
    let shown = if t < LEAVE { (((t - ARRIVE) / STEP) as u32 + 1).min(STEPS) } else { STEPS.saturating_sub(((t - LEAVE) / STEP) as u32 + 1) };
    Frame { badge: true, toast: (shown > 0).then(|| shown as f32 / STEPS as f32) }
}

fn until_next_step(t: f32) -> f32 {
    (0..=STEPS).flat_map(|k| [ARRIVE + k as f32 * STEP, LEAVE + k as f32 * STEP]).chain([CYCLE])
        .filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

/// O aviso no desenho do `Notification` do gpui-kit; o tipo informativo põe o ícone de informação no lugar do pedido.
fn toast(cx: &App) -> Div {
    div().relative().w(px(310.)).py(px(14.)).px(px(16.)).border_1().border_color(cx.theme().border).bg(cx.theme().tokens.popover)
        .rounded(cx.theme().radius_lg).shadow(theme::popover_shadow())
        .child(div().absolute().top(px(18.)).left(px(16.)).child(Icon::new(IconName::Users).text_color(cx.theme().info)))
        .child(div().pl(px(24.)).flex().flex_col().overflow_hidden()
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(tr_shared("company_invite_toast_title", &[])))
            .child(div().text_sm().whitespace_normal()
                .child(tr_shared("company_invite_toast_pair", &[("who", SAMPLE_WHO), ("sessao", SAMPLE_SESSION)]))))
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: quadro parado com o número aceso e o aviso à vista.
    let f = if cx.reduce_motion() { Frame { badge: true, toast: Some(1.) } } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let compact = width < px(COMPACT_BELOW);
    // Antes do convite o ícone já está ali por um enviado: sem número.
    let (button, badge) = app::company_invites_icon(usize::from(f.badge), 1, cx);
    let invites = div().relative().child(button.tab_stop(false)).children(badge);
    let icon = |id: &'static str, icon: IconName| Button::new(id)
        .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::muted()))
        .icon(chrome::small_icon(icon, 16., theme::muted())).size(px(28.)).rounded(px(6.)).tab_stop(false);
    let search_text = tr_web("lista_buscar", &HashMap::new()).unwrap_or_default();
    let search = div().flex_1().min_w_0().h(px(26.)).px(px(10.)).rounded(px(8.)).border_1().border_color(theme::control_border()).bg(theme::inset())
        .flex().items_center().gap(px(8.))
        .child(chrome::small_icon(IconName::Search, 14., theme::faint()))
        .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).text_color(theme::faint()).child(format!("{search_text}…")));
    let bar = div().h(px(BAR_HEIGHT)).flex_shrink_0().px(px(10.)).flex().items_center().gap(px(6.)).bg(theme::chrome())
        .border_b_1().border_color(theme::border().alpha(0.08))
        .map(|el| if compact { el.justify_center().child(invites) } else {
            el.child(search).child(icon("news-invites-clock", IconName::Clock)).child(invites)
                .child(icon("news-invites-branch", IconName::GitBranch)).child(icon("news-invites-costs", IconName::ChartColumn))
        });
    let shown = f.toast.filter(|_| !compact).map(|v| div().absolute().right(px(12.)).top(px(BAR_HEIGHT + 8. - (1. - v) * 16.)).opacity(v).child(toast(cx)));
    div().id("news-company-invites-bar").relative().w(width).h(px(if compact { BAR_HEIGHT + 16. } else { STAGE_HEIGHT })).p(px(8.))
        .rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06)).overflow_hidden().text_color(theme::text())
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .child(div().relative().size_full().rounded(px(8.)).overflow_hidden().bg(theme::background()).flex().flex_col().child(bar).children(shown))
        // Miniatura só leitura: nada aqui dentro recebe o mouse.
        .child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_number_stays_after_the_notice_leaves() {
        assert_eq!(frame(0.5), Frame { badge: false, toast: None });
        assert_eq!(frame(1.01).toast, Some(0.25));
        assert_eq!(frame(2.5), Frame { badge: true, toast: Some(1.) });
        assert_eq!(frame(4.1).toast, Some(0.5));
        assert_eq!(frame(5.), Frame { badge: true, toast: None });
    }

    #[test]
    fn repaint_waits_for_the_next_step() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.5), 0.5));
        assert!(close(until_next_step(2.), 2.));
        assert!(close(until_next_step(5.), 1.));
    }
}
