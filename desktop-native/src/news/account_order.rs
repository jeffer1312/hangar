//! `ordem-das-contas`: a conta arrastada para o topo do agente ganha o número 1, e "Automático" desfaz a ordem.

use std::time::Instant;
use gpui_kit::{prelude::FluentBuilder, *};
use crate::{app::{self, UsageBarView, UsageQuotaView, UsageRowView}, i18n::{tr, tr_shared}, theme};

const CYCLE: f32 = 6.;
const LIFT: f32 = 1.2;
const DROP: f32 = 2.4;
const UNDO: f32 = 5.;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step { Automatic, Lifted, Pinned }

fn frame(t: f32) -> Step {
    if (LIFT..DROP).contains(&t) { Step::Lifted } else if (DROP..UNDO).contains(&t) { Step::Pinned } else { Step::Automatic }
}

fn until_next_step(t: f32) -> f32 { [LIFT, DROP, UNDO, CYCLE].into_iter().find(|&mark| mark > t).unwrap_or(CYCLE) - t }

fn sample(name: &str, pct: f64, reset: &str, position: Option<usize>) -> UsageRowView {
    UsageRowView {
        id: name.into(), provider: "claude".into(), title: tr_shared(name, &[]), email: None, plan: Some("Max".into()),
        in_use: false, exhausted: false, position,
        quota: UsageQuotaView::Bars {
            bars: vec![UsageBarView { label: tr("accounts_window_7d"), pct, short_reset: reset.into(), tooltip: String::new() }],
            stale: None, cause: None,
        },
    }
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: quadro parado com a conta já no topo.
    let step = if cx.reduce_motion() { Step::Pinned } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let pinned = step == Step::Pinned;
    let mut rows = vec![
        sample("news_account_order_personal", 62., "↺ 1d", None),
        sample("news_account_order_spare", 35., "↺ 3d", None),
        sample("news_account_order_work", 4., "↺ 7d", pinned.then_some(1)),
    ];
    if pinned { rows.rotate_right(1); }
    let stacked = width < px(460.);
    let last = rows.len() - 1;
    let list = rows.iter().enumerate().map(|(at, row)| div().border_t(px(1.5)).border_color(transparent_black())
        .when(step == Step::Lifted && at == 0, |el| el.border_color(theme::accent()))
        .when(step == Step::Lifted && at == last, |el| el.opacity(0.45))
        .child(app::usage_account_row_view(row, 1., stacked)));
    let card = div().w_full().p(px(10.)).rounded(px(10.)).border_1().border_color(theme::border()).bg(theme::popup_content_fill())
        .flex().flex_col().gap(px(6.))
        .child(app::usage_group_header("claude", "Claude".into(), 3, 3, pinned.then(|| app::usage_order_auto_button("news").into_any_element())))
        .children(list);
    div().id("news-account-order").relative().w(width).min_h(px(if stacked { 300. } else { 220. })).p(px(10.)).rounded(px(9.)).border_1()
        .border_color(theme::border().alpha(0.08)).overflow_hidden()
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .child(card)
        // Miniatura só leitura: nada aqui dentro recebe o mouse.
        .child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_account_is_lifted_pinned_and_released() {
        assert_eq!([0.5, 1.5, 3., 5.5].map(frame), [Step::Automatic, Step::Lifted, Step::Pinned, Step::Automatic]);
        assert!((until_next_step(1.) - 0.2).abs() < 1e-4);
        assert!((until_next_step(5.5) - 0.5).abs() < 1e-4);
    }
}
