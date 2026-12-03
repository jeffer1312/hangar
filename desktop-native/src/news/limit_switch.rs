//! `troca-automatica-agentes`: quando a conta Claude atinge o limite, o Hangar segue a ordem configurada
//! (`Claude → Antigravity → Codex → Kimi`) e mantém a conversa na mesma sessão com o divisor de troca de contexto.

use std::time::Instant;
use gpui_kit::{assets::IconName, prelude::FluentBuilder, *};
use crate::{app::{chrome, model_picker as picker}, i18n::tr_shared, theme};

const CYCLE: f32 = 6.4;
/// A conta Claude bate o limite e o Hangar escolhe o próximo agente com folga na ordem.
const ROUTING: f32 = 1.8;
/// A conversa continua na mesma sessão no próximo agente com o divisor de troca de contexto.
const CONTINUED: f32 = 3.8;
/// Altura fixa para o cartão não pular entre os degraus do roteiro.
const STAGE_HEIGHT: f32 = 148.;
/// Ordem padrão dos quatro harnesses exibida na trilha.
const ORDER: [(&str, &str); 4] = [
    ("claude", "Claude"),
    ("antigravity", "Antigravity"),
    ("codex", "Codex"),
    ("kimi", "Kimi"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step { LimitHit, Routing, Continued }

fn step(t: f32) -> Step {
    if t >= CONTINUED {
        Step::Continued
    } else if t >= ROUTING {
        Step::Routing
    } else {
        Step::LimitHit
    }
}

/// Segundos até o próximo degrau: só redesenha quando o quadro muda.
fn until_next_step(t: f32) -> f32 {
    [ROUTING, CONTINUED, CYCLE].into_iter().filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

fn harness_pill(id: &str, name: &str, compact: bool, exhausted: bool, active: bool) -> Div {
    let border = if active {
        theme::accent().alpha(0.65)
    } else if exhausted {
        theme::danger().alpha(0.55)
    } else {
        theme::border()
    };
    let fill = if active {
        theme::accent().alpha(0.14)
    } else if exhausted {
        theme::danger().alpha(0.1)
    } else {
        theme::raised().alpha(0.65)
    };
    let text_color = if active {
        theme::text()
    } else if exhausted {
        theme::danger()
    } else {
        theme::muted()
    };
    div()
        .flex()
        .items_center()
        .gap(px(5.))
        .px(px(if compact { 6. } else { 8. }))
        .py(px(4.))
        .rounded(px(7.))
        .border_1()
        .border_color(border)
        .bg(fill)
        .child(chrome::provider_glyph(id, 14.))
        .when(!compact || active || exhausted, |el| {
            el.child(div().text_xs().font_weight(FontWeight::MEDIUM).text_color(text_color).child(name.to_owned()))
        })
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: quadro parado no desfecho com a ordem e o divisor na mesma sessão.
    let step = if cx.reduce_motion() {
        Step::Continued
    } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        self::step(t)
    };

    let compact = width < px(400.);
    let pad = if compact { 8. } else { 12. };

    let mut order_row = div().flex().items_center().flex_wrap().gap(px(5.));
    for (idx, (id, name)) in ORDER.into_iter().enumerate() {
        if idx > 0 {
            order_row = order_row.child(chrome::small_icon(IconName::ArrowRight, 11., theme::faint()));
        }
        let exhausted = id == "claude";
        let active = id == "antigravity" && step != Step::LimitHit;
        order_row = order_row.child(harness_pill(id, name, compact, exhausted, active));
    }

    let order_card = div()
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
            div().flex().items_center().justify_between().gap(px(8.))
                .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(theme::muted())
                    .child(tr_shared("limit_switch_order_title", &[])))
                .child(div().text_xs().text_color(if step == Step::LimitHit { theme::danger() } else { theme::success() })
                    .child(if step == Step::LimitHit {
                        tr_shared("limit_switch_account_quota_pct", &[("pct", "100")])
                    } else {
                        tr_shared("limit_switch_account_quota_pct", &[("pct", "18")])
                    })),
        )
        .child(order_row);

    let route = || picker::route_view("claude", "Claude".into(), "antigravity", "Antigravity".into(), 12.5);
    let outcome: AnyElement = match step {
        Step::LimitHit => div()
            .w_full()
            .px(px(10.))
            .py(px(8.))
            .rounded(px(8.))
            .border_1()
            .border_color(theme::warning().alpha(0.35))
            .bg(theme::warning().alpha(0.08))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(
                div().flex().items_center().gap(px(6.))
                    .child(chrome::provider_glyph("claude", 15.))
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).text_color(theme::text()).child("Claude"))
                    .child(div().text_xs().text_color(theme::danger())
                        .child(tr_shared("limit_switch_account_quota_pct", &[("pct", "100")]))),
            )
            .child(
                div().flex().items_center().gap(px(4.)).text_xs().font_weight(FontWeight::MEDIUM).text_color(theme::warning())
                    .child(chrome::small_icon(IconName::Info, 13., theme::warning()))
                    .child(tr_shared("news_limit_switch_limit_hit", &[])),
            )
            .into_any_element(),
        Step::Routing => picker::band_view(
            IconName::RefreshCw,
            tr_shared("handoff_running", &[]),
            theme::accent(),
            route(),
            None,
        )
        .into_any_element(),
        Step::Continued => div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .child(picker::divider_view(route(), false))
            .child(
                div().flex().items_center().gap(px(5.)).text_xs().text_color(theme::success())
                    .child(chrome::small_icon(IconName::CircleCheck, 13., theme::success()))
                    .child(tr_shared("news_limit_switch_same_session", &[])),
            )
            .into_any_element(),
    };

    div()
        .id("news-limit-switch")
        .relative()
        .w(width)
        .h(px(STAGE_HEIGHT))
        .p(px(pad))
        .rounded(px(9.))
        .border_1()
        .border_color(theme::border().alpha(0.06))
        .overflow_hidden()
        .text_color(theme::text())
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .flex()
        .flex_col()
        .justify_between()
        .gap(px(8.))
        .child(order_card)
        .child(outcome)
        // Miniatura só leitura: nada aqui dentro recebe o mouse ou foco.
        .child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn script_hits_limit_routes_in_order_and_continues_in_same_session() {
        assert_eq!(step(0.4), Step::LimitHit);
        assert_eq!(step(2.4), Step::Routing);
        assert_eq!(step(4.5), Step::Continued);
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.4), 1.4));
        assert!(close(until_next_step(2.4), 1.4));
        assert!(close(until_next_step(4.5), 1.9));
    }
}
