//! `empresa-connect`: escolher um colega da empresa, enviar pedido de par ou compartilhamento sem
//! copiar link e ver o convite chegar pronto para aceitar no app.

use std::time::Instant;
use gpui_kit::{assets::IconName, *};
use crate::{app::chrome, i18n::tr_shared, theme};

const CYCLE: f32 = 6.0;
const SENT: f32 = 2.0;
const ACCEPTED: f32 = 4.0;
const STAGE_HEIGHT: f32 = 148.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step { Pick, Sent, Accepted }

fn step(t: f32) -> Step {
    if t >= ACCEPTED {
        Step::Accepted
    } else if t >= SENT {
        Step::Sent
    } else {
        Step::Pick
    }
}

fn until_next_step(t: f32) -> f32 {
    [SENT, ACCEPTED, CYCLE].into_iter().filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

fn member_chip(name: &str, online: bool, picked: bool) -> Div {
    let border = if picked { theme::accent().alpha(0.7) } else { theme::border() };
    let fill = if picked { theme::accent().alpha(0.14) } else { theme::raised().alpha(0.65) };
    div()
        .flex()
        .items_center()
        .gap(px(5.))
        .px(px(8.))
        .py(px(4.))
        .rounded(px(7.))
        .border_1()
        .border_color(border)
        .bg(fill)
        .child(div().size(px(6.)).rounded_full().bg(if online { theme::success() } else { theme::faint() }))
        .child(div().text_xs().font_weight(FontWeight::MEDIUM).text_color(if picked { theme::text() } else { theme::muted() }).child(name.to_owned()))
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let step = if cx.reduce_motion() {
        Step::Accepted
    } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        self::step(t)
    };
    let compact = width < px(400.);
    let pad = if compact { 8. } else { 12. };

    let header_card = div()
        .w_full()
        .rounded(px(9.))
        .border_1()
        .border_color(theme::border())
        .bg(theme::popup_fill(theme::raised()))
        .px(px(10.))
        .py(px(8.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(chrome::small_icon(IconName::Users, 13., theme::accent()))
                        .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(theme::text())
                            .child(tr_shared("company_share_colleagues", &[]))),
                )
                .child(div().text_xs().text_color(theme::muted()).child(tr_shared("company_share_tab_pair", &[]))),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .child(member_chip("@ana", true, step != Step::Pick))
                .child(member_chip("@carlos", true, false))
                .child(member_chip("@julia", false, false)),
        );

    let outcome = match step {
        Step::Pick => div()
            .w_full()
            .rounded(px(8.))
            .border_1()
            .border_color(theme::border())
            .bg(theme::raised().alpha(0.6))
            .px(px(10.))
            .py(px(8.))
            .flex()
            .items_center()
            .justify_between()
            .child(div().text_xs().text_color(theme::muted()).child(tr_shared("company_share_tab_pair", &[])))
            .child(
                div()
                    .px(px(8.))
                    .py(px(3.))
                    .rounded(px(6.))
                    .bg(theme::accent())
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::on_accent())
                    .child(tr_shared("company_share_send_btn", &[])),
            ),
        Step::Sent => div()
            .w_full()
            .rounded(px(8.))
            .border_1()
            .border_color(theme::accent().alpha(0.55))
            .bg(theme::accent().alpha(0.12))
            .px(px(10.))
            .py(px(8.))
            .flex()
            .items_center()
            .justify_between()
            .child(div().text_xs().text_color(theme::text()).child(tr_shared("company_inbox_badge", &[("n", "1")])))
            .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(theme::accent())
                .child(tr_shared("company_inbox_respond_pair", &[]))),
        Step::Accepted => div()
            .w_full()
            .rounded(px(8.))
            .border_1()
            .border_color(theme::success().alpha(0.55))
            .bg(theme::success().alpha(0.12))
            .px(px(10.))
            .py(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .child(chrome::small_icon(IconName::Check, 13., theme::success()))
            .child(div().text_xs().font_weight(FontWeight::MEDIUM).text_color(theme::text())
                .child(tr_shared("company_inbox_accepted_pair", &[]))),
    };

    div()
        .w_full()
        .h(px(STAGE_HEIGHT))
        .p(px(pad))
        .rounded(px(10.))
        .border_1()
        .border_color(theme::border())
        .bg(theme::inset())
        .flex()
        .flex_col()
        .justify_between()
        .child(header_card)
        .child(outcome)
        .into_any_element()
}
