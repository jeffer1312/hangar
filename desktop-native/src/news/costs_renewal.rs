//! `custos-desde-renovacao`: no limite semanal, o botão da conta leva a página de Custos a contar só dela, desde a
//! renovação da semana; a faixa diz de qual conta e desde quando.

use std::time::Instant;
use gpui_kit::{assets::IconName, component::{Selectable, Sizable, button::*}, prelude::FluentBuilder, *};
use serde_json::{Value, json};
use crate::{app, theme};

const CYCLE: f32 = 6.;
/// Quando a faixa aparece, como se o botão tivesse sido tocado.
const PRESS: f32 = 2.5;

fn pressed(t: f32) -> bool { t >= PRESS }

fn back_label() -> String { crate::i18n::tr_web("custos_renovacao_voltar", &Default::default()).unwrap_or_default() }

fn sample(now: f64) -> Value {
    let start = now - 3.4 * 86400.;
    json!({"id": "news", "label": "trabalho@exemplo", "provedor": "claude", "pct": 58., "inicio_ts": start, "reset_ts": start + 7. * 86400.,
        "lido_ts": now, "history": [[start + 86400., 17.], [start + 2. * 86400., 35.], [start + 3. * 86400., 52.]],
        "uso": {"input": 25e3, "output": 10.7e6, "cache_write": 102e6, "cache_read": 2.6e9,
            "cost_input": 0.15, "cost_output": 218., "cost_cache_write": 761., "cost_cache_read": 541.}})
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: o quadro final, com o botão e a faixa que ele abre.
    let (shown, motion) = if cx.reduce_motion() { (true, None) } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(if pressed(t) { CYCLE - t } else { PRESS - t }, window, cx);
        (pressed(t), Some(0))
    };
    let now = chrono::Utc::now().timestamp() as f64;
    let account = sample(now);
    let start = account["inicio_ts"].as_f64().unwrap_or(now);
    let button = app::renewal_button(0).when(shown, |b| b.selected(true));
    div().id("news-costs-renewal").w(width).overflow_hidden().p(px(14.)).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06))
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .flex().flex_col().gap(px(12.))
        .when(shown, |el| el.child(app::renewal_strip("trabalho@exemplo", start,
            Button::new("news-costs-renewal-back").ghost().small().icon(IconName::Close).label(back_label()))))
        .child(app::week_overview(&account, now, motion))
        .child(div().flex().child(button))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_strip_appears_after_the_press() {
        assert!(!pressed(1.));
        assert!(pressed(3.));
    }
}
