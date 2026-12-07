//! `dispensar-cartao-visual`: clique no × do cartão de comparação visual na conversa — o cartão sai da conversa e
//! os prints continuam disponíveis na seção Telas do painel Contexto.

use std::{cell::OnceCell, sync::Arc, time::Instant};
use gpui_kit::{assets::IconName, prelude::FluentBuilder, *};
use image::{Frame, Rgba, RgbaImage};
use crate::{app::{self, chrome}, i18n::tr_shared, theme};

const CYCLE: f32 = 5.4;
/// Destaque do clique no botão × e dispensa do cartão.
const PRESS: f32 = 1.5;
const DISMISS: f32 = 2.4;
const COMPACT_BELOW: f32 = 240.;
const PAD: f32 = 14.;
const SCENE_H: f32 = 248.;
const THUMB_W: f32 = 58.;
const SHOT: (u32, u32) = (1280, 800);
const PIC: (u32, u32) = (160, 100);
const ORDERS: &str = "http://localhost:5173/pedidos";
const NEW_ORDER: &str = "http://localhost:5173/pedidos/novo";
const CHANGED: (f64, f64) = (0.142, 0.084);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scene { Shown, Pressing, Dismissed }

fn frame(t: f32) -> Scene {
    if t < PRESS { Scene::Shown }
    else if t < DISMISS { Scene::Pressing }
    else { Scene::Dismissed }
}

fn until_next_step(t: f32) -> f32 {
    [PRESS, DISMISS, CYCLE].into_iter().filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

fn bgra(hex: u32) -> Rgba<u8> { Rgba([(hex & 0xff) as u8, ((hex >> 8) & 0xff) as u8, ((hex >> 16) & 0xff) as u8, 0xff]) }

fn sample_shot(bg: u32, bar: u32, card: u32) -> Arc<RenderImage> {
    let (w, h) = PIC;
    let mut img = RgbaImage::from_pixel(w, h, bgra(bg));
    for y in 0..h {
        for x in 0..w {
            if y < 14 { img.put_pixel(x, y, bgra(bar)); }
            else if (22..h - 14).contains(&y) && (14..w - 14).contains(&x) { img.put_pixel(x, y, bgra(card)); }
        }
    }
    Arc::new(RenderImage::new(vec![Frame::new(img)]))
}

#[derive(Clone)]
struct Pictures { before_a: Arc<RenderImage>, after_a: Arc<RenderImage>, before_b: Arc<RenderImage>, after_b: Arc<RenderImage> }

thread_local! {
    static PICTURES: OnceCell<Pictures> = const { OnceCell::new() };
}

fn pictures() -> Pictures {
    PICTURES.with(|cell| cell.get_or_init(|| Pictures {
        before_a: sample_shot(0x181c24, 0x262e3e, 0x323c4e),
        after_a: sample_shot(0x181c24, 0x305682, 0x426c98),
        before_b: sample_shot(0x1e1a24, 0x342a44, 0x403652),
        after_b: sample_shot(0x1e1a24, 0x3e765c, 0x4c846c),
    }).clone())
}

fn bar(width: f32) -> Div { div().w(relative(width)).h(px(8.)).rounded(px(4.)).bg(theme::faint().opacity(0.35)) }

fn dismiss_chip(pressing: bool) -> AnyElement {
    div().flex_shrink_0().size(px(22.)).rounded(px(6.)).flex().items_center().justify_center()
        .border_1()
        .border_color(if pressing { theme::accent() } else { gpui::transparent_black() })
        .bg(if pressing { theme::accent().opacity(0.22) } else { gpui::transparent_black() })
        .child(chrome::small_icon(IconName::Close, 12., if pressing { theme::accent() } else { theme::muted() }))
        .into_any_element()
}

fn context_pill(highlighted: bool) -> Div {
    let label = format!("{} \u{b7} 2", tr_shared("visual_section", &[]).to_uppercase());
    div().px(px(10.)).py(px(6.)).rounded(px(8.)).border_1()
        .border_color(if highlighted { theme::accent() } else { theme::border_strong() })
        .bg(if highlighted { theme::accent().opacity(0.12) } else { theme::surface() })
        .flex().items_center().gap(px(8.))
        .child(chrome::small_icon(IconName::Image, 13., if highlighted { theme::accent() } else { theme::muted() }))
        .child(div().text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD)
            .text_color(if highlighted { theme::text() } else { theme::muted() }).child(label))
        .child(div().flex_1().min_w_0().truncate().text_size(px(11.5)).font_family(theme::MONO).text_color(theme::faint())
            .child("/pedidos  ·  /pedidos/novo"))
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let scene = if cx.reduce_motion() { Scene::Pressing } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let pics = pictures();
    let stage = div().id("news-visual-card-dismiss").w(width).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06))
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .overflow_hidden().text_color(theme::text());

    if width < px(COMPACT_BELOW) {
        let compact = div().p(px(10.)).flex().flex_col().gap(px(8.))
            .child(bar(0.85))
            .when(scene != Scene::Dismissed, |el| {
                let row = app::visual_card_row("news-dismiss-c0".into(),
                    app::visual_thumb(Some(pics.before_a.clone()), 40., SHOT),
                    app::visual_thumb(Some(pics.after_a.clone()), 40., SHOT),
                    "/pedidos".into(), app::visual_changed_label(CHANGED.0));
                el.child(app::visual_card_frame("news-dismiss-card-c".into(), app::visual_card_title(2), vec![row],
                    Some(dismiss_chip(scene == Scene::Pressing))))
            })
            .child(context_pill(scene == Scene::Dismissed));
        return stage.child(compact).into_any_element();
    }

    let row = |n: usize, before: &Arc<RenderImage>, after: &Arc<RenderImage>, url: &str, changed: f64| app::visual_card_row(
        SharedString::from(format!("news-dismiss-row-{n}")),
        app::visual_thumb(Some(before.clone()), THUMB_W, SHOT),
        app::visual_thumb(Some(after.clone()), THUMB_W, SHOT),
        app::visual_short_address(url),
        app::visual_changed_label(changed),
    );
    let card = app::visual_card_frame(
        "news-dismiss-card".into(),
        app::visual_card_title(2),
        vec![row(0, &pics.before_a, &pics.after_a, ORDERS, CHANGED.0), row(1, &pics.before_b, &pics.after_b, NEW_ORDER, CHANGED.1)],
        Some(dismiss_chip(scene == Scene::Pressing)),
    );

    let body = div().size_full().flex().flex_col().justify_between().gap(px(10.))
        .child(div().flex().flex_col().gap(px(6.))
            .child(bar(0.88))
            .child(bar(0.62))
            .when(scene != Scene::Dismissed, |el| el.child(card)))
        .child(context_pill(scene == Scene::Dismissed));

    stage.h(px(SCENE_H + PAD * 2.)).p(px(PAD)).child(body).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn script_shows_card_highlights_close_then_dismisses_keeping_context() {
        assert_eq!(frame(0.4), Scene::Shown);
        assert_eq!(frame(1.8), Scene::Pressing);
        assert_eq!(frame(3.0), Scene::Dismissed);
    }

    #[test]
    fn repaint_waits_for_next_step() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.5), PRESS - 0.5));
        assert!(close(until_next_step(1.8), DISMISS - 1.8));
        assert!(close(until_next_step(3.0), CYCLE - 3.0));
    }
}
