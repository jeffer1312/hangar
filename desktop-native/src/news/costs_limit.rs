//! `custos-limite-contas`: em Comparar › Limite das contas, duas contas, cada uma na sua semana até bater 100%; as barras
//! enchem e a conclusão diz qual rendeu menos por 1% do limite.

use std::time::Instant;
use gpui_kit::*;
use serde_json::{Value, json};
use crate::{app, theme};

const CYCLE: f32 = 6.;
const GROW_FROM: f32 = 0.5;
const GROW_TO: f32 = 2.;
const VERDICT: f32 = 2.4;

/// Quanto das barras já encheu, com saída suave.
fn grow(t: f32) -> f32 {
    let x = ((t - GROW_FROM) / (GROW_TO - GROW_FROM)).clamp(0., 1.);
    1. - (1. - x).powi(3)
}

/// Enquanto enchem, um quadro por vez; parado, só no próximo degrau.
fn until_next_frame(t: f32) -> f32 {
    if t < GROW_FROM { GROW_FROM - t } else if t < GROW_TO { 1. / 60. } else if t < VERDICT { VERDICT - t } else { CYCLE - t }
}

/// Uma conta que bateu 100% na semana anterior, `hours` depois de renovar, com `fresh` tokens novos.
fn account(id: &str, label: &str, start: f64, hours: f64, fresh: f64) -> Value {
    let hit = start + hours * 3600.;
    let spent = json!({"input": fresh * 0.01, "cache_write": fresh * 0.9, "output": fresh * 0.09, "cache_read": fresh * 30.,
        "cost_input": 0., "cost_output": 0., "cost_cache_write": 0., "cost_cache_read": 0.});
    json!({"id": id, "label": label, "provedor": "claude", "reset_ts": start + 14. * 86400., "limite": [
        {"inicio_ts": start + 7. * 86400., "ate_ts": start + 9. * 86400., "bateu_ts": null, "pct": 40., "uso": spent},
        {"inicio_ts": start, "ate_ts": hit, "bateu_ts": hit, "pct": 100., "uso": spent},
    ]})
}

fn sample(now: f64) -> Vec<Value> {
    vec![account("work", "trabalho@exemplo", now - 9.2 * 86400., 101., 64.7e6), account("home", "pessoal@exemplo", now - 12.4 * 86400., 74., 52.4e6)]
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: o quadro final, com as barras cheias e a conclusão.
    let t = if cx.reduce_motion() { CYCLE } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_frame(t), window, cx);
        t
    };
    let now = chrono::Utc::now().timestamp() as f64;
    div().id("news-costs-limit").w(width).overflow_hidden().p(px(14.)).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06))
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .child(app::limit_news(&sample(now), grow(t), t >= VERDICT))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_bars_fill_before_the_verdict_shows() {
        assert_eq!(grow(0.2), 0.);
        assert_eq!(grow(GROW_TO), 1.);
        assert!(grow(1.) > 0. && grow(1.) < 1.);
        assert!(GROW_TO < VERDICT);
        assert_eq!(until_next_frame(2.2), VERDICT - 2.2);
    }
}
