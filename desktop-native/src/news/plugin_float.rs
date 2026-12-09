//! `janela-de-plugin`: o alerta de um plugin flutua no canto da janela; "Agora não" o recolhe para a marca do
//! canto de baixo, a novidade do plugin aparece depois dele, e a marca devolve o alerta.

use std::time::Instant;
use gpui_kit::{prelude::FluentBuilder, *};
use serde_json::json;
use crate::{app::ext_float::{self, Click, Float as ExtFloat, FloatControls}, i18n::tr, theme};

const CYCLE: f32 = 6.;
const PRESS: f32 = 1.6;
const COLLAPSE: f32 = 2.4;
const REOPEN: f32 = 4.8;
const COMPACT_BELOW: f32 = 430.;
const SCENE_H: f32 = 270.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scene { Alert, Pressing, Collapsed, Reopening }

fn frame(t: f32) -> Scene {
    if t < PRESS { Scene::Alert }
    else if t < COLLAPSE { Scene::Pressing }
    else if t < REOPEN { Scene::Collapsed }
    else { Scene::Reopening }
}

fn until_next_step(t: f32) -> f32 {
    [PRESS, COLLAPSE, REOPEN, CYCLE].into_iter().filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

fn alert() -> ExtFloat {
    serde_json::from_value(json!({
        "plugin": "ppc", "id": "health", "kind": "alert", "severity": "warn", "label": "PPC", "dismissible": true,
        "title": tr("news_plugin_float_title"), "meta": "v0.41.2",
        "items": [{"title": tr("news_plugin_float_item"), "detail": tr("news_plugin_float_detail"), "severity": "warn"}],
        "actions": [{"id": "fix", "label": tr("news_plugin_float_fix"), "variant": "primary"},
                    {"id": "panel", "label": tr("news_plugin_float_panel"), "variant": "ghost"}],
    })).expect("alerta de exemplo")
}

fn news() -> ExtFloat {
    serde_json::from_value(json!({
        "plugin": "ppc", "id": "news", "kind": "news", "severity": "info", "label": "PPC", "dismissible": true,
        "title": tr("news_plugin_float_news_title"), "body": tr("news_plugin_float_news_body"),
        "actions": [{"id": "open", "label": tr("news_plugin_float_news_open"), "variant": "primary"}],
    })).expect("novidade de exemplo")
}

/// A janela como a tela real a desenha, sem cliques; `pressing` acende o botão que dispensa.
fn window_of(float: &ExtFloat, pressing: bool, width: f32, cx: &App) -> AnyElement {
    let news = float.spec.kind == ext_float::Kind::News;
    let buttons = ext_float::float_buttons(float, |click, button| match click {
        Click::Dismiss => div().rounded(px(7.)).border_1()
            .border_color(if pressing { theme::accent() } else { gpui::transparent_black() })
            .bg(if pressing { theme::accent().opacity(0.18) } else { gpui::transparent_black() })
            .child(button).into_any_element(),
        Click::Action(_) => button.into_any_element(),
    });
    let label = float.spec.label.clone().unwrap_or_else(|| float.plugin.clone());
    let FloatControls { minimize, close } = ext_float::float_controls(news, float.spec.dismissible, false, cx);
    let controls = minimize.into_iter().chain(close).map(IntoElement::into_any_element).collect();
    let bar = ext_float::float_bar(&label, ext_float::bar_title(news, &label, None), controls);
    ext_float::float_window(width, label, bar, Some(ext_float::float_body(float, buttons)), None, None)
}

fn page_bar(width: f32) -> Div { div().w(relative(width)).h(px(8.)).rounded(px(4.)).bg(theme::faint().opacity(0.3)) }

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let scene = if cx.reduce_motion() { Scene::Pressing } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let (alert, news) = (alert(), news());
    let stage = div().id("news-plugin-float").w(width).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06))
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .overflow_hidden().text_color(theme::text());
    let collapsed = scene == Scene::Collapsed;
    let mark = ext_float::mark_pill("news-ext-float-mark".into(), &alert)
        .when(scene == Scene::Reopening, |el| el.border_color(theme::accent()).bg(theme::accent().opacity(0.2)));

    if width < px(COMPACT_BELOW) {
        let inner = f32::from(width) - 20.;
        let shown = if collapsed { window_of(&news, false, inner, cx) } else { window_of(&alert, scene == Scene::Pressing, inner, cx) };
        return stage.p(px(10.)).flex().flex_col().gap(px(10.)).child(shown)
            .when(matches!(scene, Scene::Collapsed | Scene::Reopening), |el| el.child(div().flex().justify_end().child(mark)))
            .into_any_element();
    }

    // Uma tela de exemplo atrás: a janela flutua por cima dela, no canto de cima, e a marca fica no de baixo.
    let page = div().absolute().top(px(18.)).left(px(18.)).w(relative(0.42)).flex().flex_col().gap(px(10.))
        .child(page_bar(0.9)).child(page_bar(0.7)).child(page_bar(0.82)).child(page_bar(0.55));
    let float = if collapsed { window_of(&news, false, 300., cx) } else { window_of(&alert, scene == Scene::Pressing, 330., cx) };
    stage.relative().h(px(SCENE_H))
        .child(page)
        .child(div().absolute().top(px(12.)).right(px(12.)).child(float))
        .when(matches!(scene, Scene::Collapsed | Scene::Reopening), |el| el.child(div().absolute().bottom(px(10.)).right(px(12.)).child(mark)))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn script_shows_alert_collapses_to_mark_with_news_then_reopens() {
        assert_eq!(frame(0.5), Scene::Alert);
        assert_eq!(frame(2.0), Scene::Pressing);
        assert_eq!(frame(3.0), Scene::Collapsed);
        assert_eq!(frame(5.0), Scene::Reopening);
    }

    #[test]
    fn repaint_waits_for_next_step() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.5), PRESS - 0.5));
        assert!(close(until_next_step(3.0), REOPEN - 3.0));
        assert!(close(until_next_step(5.0), CYCLE - 5.0));
    }

    #[test]
    fn sample_windows_parse() {
        assert_eq!(alert().spec.kind, ext_float::Kind::Alert);
        assert_eq!(news().spec.kind, ext_float::Kind::News);
    }
}
