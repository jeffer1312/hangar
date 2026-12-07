//! `webhooks-connect`: mostra a ponte de webhook com URL fixa recebendo um 502 quando a porta local
//! está parada e depois o reenvio retornando 200 OK com os componentes reais da tela.

use std::time::Instant;
use gpui_kit::{prelude::FluentBuilder, *};
use crate::{app, theme};

const CYCLE: f32 = 6.4;
const ARRIVED_502: f32 = 1.6;
const REPLAYED_200: f32 = 3.8;
const STAGE_HEIGHT: f32 = 290.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Frame {
    has_502: bool,
    has_200: bool,
}

fn frame(t: f32) -> Frame {
    Frame {
        has_502: t >= ARRIVED_502,
        has_200: t >= REPLAYED_200,
    }
}

fn until_next_step(t: f32) -> f32 {
    [ARRIVED_502, REPLAYED_200, CYCLE].into_iter().filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let f = if cx.reduce_motion() {
        Frame { has_502: true, has_200: true }
    } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };

    let req_count = u64::from(f.has_502) + u64::from(f.has_200);
    let last_status = if f.has_200 { Some(200) } else if f.has_502 { Some(502) } else { None };
    let bridge_card = div()
        .p_3()
        .rounded(px(8.))
        .bg(theme::boxed())
        .border_1()
        .border_color(theme::border())
        .child(app::webhook_bridge_card_view(
            "Stripe local".to_owned(),
            "127.0.0.1:3000/api/webhooks/stripe".to_owned(),
            "https://pc--hook.conta.hangar.dev.br/wh_9fK3xQ8mP2vL".to_owned(),
            false,
            req_count,
            last_status,
            None,
        ));

    let list = div()
        .rounded(px(8.))
        .overflow_hidden()
        .border_1()
        .border_color(theme::border())
        .bg(theme::chrome())
        .when(f.has_200, |el| {
            el.child(app::webhook_inspector_row_view("POST", "/events", Some(200), 38, 1640, true, true))
        })
        .when(f.has_502, |el| {
            el.child(app::webhook_inspector_row_view("POST", "/events", Some(502), 3, 1640, false, !f.has_200))
        });

    div()
        .id("news-webhooks-connect")
        .relative()
        .w(width)
        .h(px(STAGE_HEIGHT))
        .p(px(10.))
        .rounded(px(9.))
        .border_1()
        .border_color(theme::border().alpha(0.08))
        .overflow_hidden()
        .text_color(theme::text())
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(bridge_card)
                .when(f.has_502, |el| el.child(list)),
        )
        .child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn arrives_with_502_then_replays_to_200() {
        assert_eq!(frame(0.5), Frame { has_502: false, has_200: false });
        assert_eq!(frame(2.0), Frame { has_502: true, has_200: false });
        assert_eq!(frame(4.5), Frame { has_502: true, has_200: true });
    }
}
