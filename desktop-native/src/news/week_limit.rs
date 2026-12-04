//! `limite-semanal`: o resumo do limite semanal da página Custos enche ao longo da semana (anel, ritmo e curva), e os
//! azulejos dizem quanto vale 1% da cota, o que sobra e a semana inteira.

use std::time::Instant;
use gpui_kit::*;
use serde_json::{Value, json};
use crate::{app, theme};

const CYCLE: f32 = 6.;
/// Os três momentos da semana: dias desde a renovação e a % lida da conta, no ritmo do exemplo (~27% por dia).
const MOMENTS: [(f32, f64, f64); 3] = [(0., 1., 27.), (2., 1.8, 49.), (4., 2.6, 70.)];
/// Cotação do exemplo: os valores do protótipo aprovado estão em reais.
const RATE: f64 = 5.33;

fn moment(t: f32) -> usize { MOMENTS.iter().rposition(|m| t >= m.0).unwrap_or(0) }

fn until_next_step(t: f32) -> f32 { MOMENTS.iter().map(|m| m.0).filter(|b| *b > t).fold(CYCLE, f32::min) - t }

/// A conta do protótipo (70% com R$ 9.755 em preço de API), com o uso proporcional à %: cada 1% vale o mesmo a semana toda.
fn sample(days: f64, pct: f64, now: f64) -> Value {
    let start = now - days * 86400.;
    let k = pct / 70.;
    let history: Vec<[f64; 2]> = (1..).map(|i| i as f64 * 0.25).take_while(|d| *d < days).map(|d| [start + d * 86400., pct * d / days]).collect();
    json!({"id": "news", "label": "", "provedor": "claude", "pct": pct, "inicio_ts": start, "reset_ts": start + 7. * 86400., "lido_ts": now,
        "historico": history,
        "uso": {"input": 30e3 * k, "output": 12.9e6 * k, "cache_write": 123.7e6 * k, "cache_read": 3.1e9 * k,
            "cost_input": 1. / RATE * k, "cost_output": 1398. / RATE * k, "cost_cache_write": 4883. / RATE * k, "cost_cache_read": 3473. / RATE * k}})
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: quadro parado no fim do exemplo.
    let (i, motion) = if cx.reduce_motion() { (2, None) } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        (moment(t), Some(moment(t) as u64))
    };
    let (_, days, pct) = MOMENTS[i];
    let now = chrono::Utc::now().timestamp() as f64;
    div().id("news-week-limit").w(width).overflow_hidden().p(px(14.)).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06))
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .child(app::week_news(&sample(days, pct, now), now, Some(RATE), motion)).into_any_element()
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
