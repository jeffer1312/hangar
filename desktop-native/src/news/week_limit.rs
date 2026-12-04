//! `limite-semanal`: o cartão do limite semanal da página Custos enche ao longo da semana, e a tabela diz quanto
//! uso vale 1% e 100% do limite.

use std::time::Instant;
use gpui_kit::{assets::IconName, *};
use serde_json::{Value, json};
use crate::{app, i18n::tr_web, theme};

const CYCLE: f32 = 6.;
/// Os três momentos da semana: dias desde a renovação e a % lida da conta.
const MOMENTS: [(f32, f64, f64); 3] = [(0., 1.5, 18.), (2., 3.5, 41.), (4., 5., 63.)];

fn moment(t: f32) -> usize { MOMENTS.iter().rposition(|m| t >= m.0).unwrap_or(0) }

fn until_next_step(t: f32) -> f32 { MOMENTS.iter().map(|m| m.0).filter(|b| *b > t).fold(CYCLE, f32::min) - t }

/// Uma conta de exemplo com o uso proporcional à %: cada 1% vale o mesmo durante a semana toda.
fn sample(days: f64, pct: f64, now: f64) -> Value {
    let start = now - days * 86400.;
    json!({"label": "", "provedor": "claude", "pct": pct, "inicio_ts": start, "reset_ts": start + 7. * 86400.,
        "uso": {"input": 4_000. * pct, "output": 90_000. * pct, "cache_write": 880_000. * pct, "cache_read": 20_000_000. * pct,
            "cost_input": 0.02 * pct, "cost_output": 2.25 * pct, "cost_cache_write": 2.1 * pct, "cost_cache_read": 6. * pct}})
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: quadro parado no meio da semana.
    let i = if cx.reduce_motion() { 1 } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        moment(t)
    };
    let (_, days, pct) = MOMENTS[i];
    let now = chrono::Utc::now().timestamp() as f64;
    let web = |key: &str| tr_web(key, &Default::default()).unwrap_or_else(|| key.to_owned());
    let card = app::costs_icon_card(IconName::Gauge, web("custos_limite_titulo"), Some(web("custos_limite_pe")))
        .child(app::week_account(&sample(days, pct, now), now, None));
    div().id("news-week-limit").w(width).overflow_hidden().p(px(14.)).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06))
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .child(card).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_week_fills_in_three_steps() {
        assert_eq!((moment(0.5), moment(2.5), moment(5.5)), (0, 1, 2));
        assert_eq!(until_next_step(4.5), 1.5);
    }
}
