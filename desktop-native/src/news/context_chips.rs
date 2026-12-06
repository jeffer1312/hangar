//! `cartao-em-chips`: o cartão do mod na aba Contexto em chips, com o build andando até ficar pronto.

use std::{rc::Rc, time::Instant};
use gpui_kit::*;
use serde_json::{Value, json};
use crate::{i18n::tr, theme};

const CYCLE: f32 = 7.5;
/// Quando o MR é aprovado e quando o build termina, dentro do ciclo.
const STEPS: [f32; 2] = [2.5, 5.];

/// Fase do roteiro no instante `t`: 0 com o build rodando e o MR com conversa aberta, 1 com o MR aprovado, 2 pronto.
fn phase(t: f32) -> usize { STEPS.iter().filter(|step| t >= **step).count() }

fn until_next_step(t: f32) -> f32 { STEPS.iter().copied().chain([CYCLE]).find(|step| *step > t).unwrap_or(CYCLE) - t }

fn badge(text: &str, tone: &str, icon: &str) -> Value { json!({"text": tr(text), "tone": tone, "icon": icon}) }

/// O cartão publicado na fase `n`, no mesmo formato que o mod manda.
fn card(n: usize) -> Value {
    let mr = if n >= 1 { badge("news_chips_mr_ok", "success", "check") } else { badge("news_chips_mr_threads", "warning", "dot") };
    let build = match n {
        0 => badge("news_chips_build_running", "info", "spinner"),
        1 => badge("news_chips_build_more", "info", "spinner"),
        _ => badge("news_chips_build_ok", "success", "check"),
    };
    json!({"plugin": "news", "card": {
        "title": tr("news_chips_title"), "mono_title": true, "layout": "chips", "expand_panes": ["news-help"],
        "items": [
            {"label": tr("news_chips_help"), "badge": badge("news_chips_help_badge", "info", "dot"), "pane_id": "news-help"},
            {"label": tr("news_chips_mr"), "detail": "3", "detail_mono": true, "badge": mr, "pane_id": "news-help"},
            {"label": tr("news_chips_build"), "detail": "#240", "detail_mono": true, "badge": build, "pane_id": "news-help"},
        ],
    }})
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: quadro parado com o build rodando, que mostra os três chips com selos diferentes.
    let n = if cx.reduce_motion() { 0 } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        phase(t)
    };
    let Some(spec) = crate::plugin_ui::parse_context_card(&card(n)) else { return div().into_any_element() };
    // Miniatura só de leitura: o clique não abre nada.
    let element = crate::plugin_ui::render_context_card(&spec, "news-context-chips", Rc::new(|_, _, _| {}));
    div().w(width).p(px(14.)).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06)).bg(theme::inset())
        .child(div().max_w(px(380.)).mx_auto().child(element)).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_build_runs_then_the_mr_is_approved_then_it_is_ready() {
        assert_eq!((phase(0.), phase(2.4), phase(2.5), phase(4.9), phase(5.), phase(7.4)), (0, 0, 1, 1, 2, 2));
        assert!((until_next_step(1.) - 1.5).abs() < 1e-4);
        assert!((until_next_step(6.) - 1.5).abs() < 1e-4, "depois do último passo, espera o ciclo recomeçar");
    }

    #[test]
    fn every_phase_publishes_a_card_in_chips() {
        for n in 0..3 { assert!(crate::plugin_ui::parse_context_card(&card(n)).is_some_and(|spec| spec.items.len() == 3)); }
    }
}
