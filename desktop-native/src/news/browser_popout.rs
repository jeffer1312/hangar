//! `destacar-navegador`: o navegador da sessão sai do painel para uma janela própria mais ampla
//! (deixando o aviso no painel) e depois volta encaixado, com o botão de abrir no navegador do sistema.

use std::time::Instant;
use gpui_kit::{assets::IconName, component::{Sizable, button::{Button, ButtonVariants}}, prelude::FluentBuilder, *};
use crate::{app::{self, chrome}, i18n::tr, theme};

const CYCLE: f32 = 7.2;
/// 0 = encaixado destacando o botão, 1 = destacado em janela própria, 2 = encaixado de volta com selo de túnel.
const TRANSITIONS: [f32; 2] = [2.2, 5.2];
/// Movimento reduzido: quadro parado com a janela destacada ao lado do painel.
const STILL: usize = 1;

fn step_at(t: f32) -> usize { TRANSITIONS.partition_point(|at| *at <= t) }

fn fake_toolbar(detached: bool, highlight_popout: bool, cx: &App) -> Div {
    let open_out = chrome::icon_button("news-browser-open-out", IconName::ExternalLink, tr("browser_open_out"), cx).tab_stop(false);
    let popout = chrome::icon_button(
        "news-browser-popout",
        if detached { IconName::PanelRight } else { IconName::Maximize },
        tr(if detached { "browser_dock" } else { "browser_popout" }),
        cx,
    ).tab_stop(false);
    div().flex_shrink_0().flex().items_center().gap_1().px_2().py(px(5.)).border_b_1().border_color(theme::border())
        .child(div().flex_1().min_w_0().px_2().py(px(3.)).rounded(px(5.)).bg(theme::background()).border_1().border_color(theme::border())
            .truncate().text_size(px(10.5)).font_family(theme::MONO).text_color(theme::muted()).child("http://localhost:3000/painel"))
        .child(open_out)
        .child(div().rounded(px(6.)).when(highlight_popout, |el| el.bg(theme::accent().opacity(0.18)).border_1().border_color(theme::accent())).child(popout))
}

fn page_preview(wide: bool) -> Div {
    div().flex_1().min_h_0().p_2().flex().flex_col().gap_2().bg(theme::background())
        .child(div().text_size(px(11.)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(tr("news_browser_popout_page")))
        .child(div().flex().gap_2().flex_1().min_h_0()
            .child(div().flex_1().rounded(px(6.)).bg(theme::surface()).border_1().border_color(theme::border()))
            .when(wide, |el| el.child(div().flex_1().rounded(px(6.)).bg(theme::surface()).border_1().border_color(theme::border()))))
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let step = if cx.reduce_motion() { STILL } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        let step = step_at(t);
        super::repaint_in(TRANSITIONS.get(step).copied().unwrap_or(CYCLE) - t, window, cx);
        step
    };
    let detached = step == 1;
    let stage = div().id("news-browser-popout").w(width).h(px(268.)).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.08))
        .overflow_hidden().p_3().gap_3().flex().items_stretch()
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)));

    if detached {
        let focus = Button::new("news-popout-focus").primary().xsmall().icon(IconName::Maximize).label(tr("browser_detached_focus")).tab_stop(false);
        let dock = Button::new("news-popout-dock").outline().xsmall().icon(IconName::PanelRight).label(tr("browser_dock")).tab_stop(false);
        let side = div().w(px(215.)).flex_shrink_0().rounded(px(8.)).border_1().border_color(theme::border()).bg(theme::surface()).overflow_hidden()
            .child(app::detached_placeholder_view(tr("browser_detached_title"), tr("browser_detached_body"), focus, dock));
        let popout_win = div().flex_1().min_w_0().rounded(px(8.)).border_1().border_color(theme::accent().opacity(0.6)).bg(theme::surface()).overflow_hidden()
            .flex().flex_col()
            .child(div().px_2().py(px(4.)).bg(theme::chrome()).border_b_1().border_color(theme::border())
                .text_size(px(10.)).font_weight(FontWeight::MEDIUM).text_color(theme::muted())
                .child(format!("Hangar · {}", tr("news_browser_popout_session"))))
            .child(fake_toolbar(true, true, cx))
            .child(page_preview(true));
        return stage.child(side).child(popout_win).into_any_element();
    }

    let chat_stub = div().w(px(170.)).flex_shrink_0().rounded(px(8.)).border_1().border_color(theme::border()).bg(theme::surface()).p_3()
        .flex().flex_col().gap_2()
        .child(div().h(px(10.)).w(px(90.)).rounded(px(4.)).bg(theme::border()))
        .child(div().h(px(26.)).w_full().rounded(px(6.)).bg(theme::background()))
        .child(div().h(px(10.)).w(px(110.)).rounded(px(4.)).bg(theme::border().opacity(0.7)));
    let panel = div().flex_1().min_w_0().rounded(px(8.)).border_1().border_color(theme::border()).bg(theme::surface()).overflow_hidden()
        .flex().flex_col()
        .child(fake_toolbar(false, step == 0, cx))
        .when(step == 2, |el| el.child(div().px_2().py(px(4.)).bg(theme::accent().opacity(0.1)).border_b_1().border_color(theme::border())
            .text_size(px(10.)).text_color(theme::accent()).child(tr("news_browser_popout_tunnel"))))
        .child(page_preview(false));
    stage.child(chat_stub).child(panel).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn browser_popout_animation_steps_through_docked_detached_and_back() {
        assert_eq!([0.5, 3.0, 6.0].map(step_at), [0, 1, 2]);
    }
}
