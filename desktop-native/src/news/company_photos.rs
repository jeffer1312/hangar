//! `fotos-da-empresa`: a lista de membros da Empresa troca as iniciais pela foto de cada pessoa, uma de cada vez.

use std::{cell::OnceCell, sync::Arc, time::Instant};
use gpui_kit::*;
use image::{Frame, Rgba, RgbaImage};
use crate::{app, i18n::tr_shared, theme};

const CYCLE: f32 = 6.;
/// Quando a foto de cada pessoa chega; antes dela, as iniciais.
const ARRIVALS: [f32; 3] = [1., 1.8, 2.6];
/// Chave do nome, chave do papel e se está online.
const SAMPLES: [(&str, &str, bool); 3] = [
    ("news_demo_colleague", "company_role_admin", true),
    ("news_demo_colleague_2", "company_role_member", true),
    ("news_demo_colleague_3", "company_role_member", false),
];

/// Quantas fotos já chegaram no instante `t` do ciclo.
fn shown(t: f32) -> usize { ARRIVALS.iter().filter(|at| t >= **at).count() }

fn until_next_step(t: f32) -> f32 { ARRIVALS.iter().copied().chain([CYCLE]).filter(|at| *at > t).fold(CYCLE, f32::min) - t }

thread_local! {
    static PHOTOS: OnceCell<Vec<Arc<RenderImage>>> = const { OnceCell::new() };
}

/// Fotos de exemplo desenhadas aqui (degradês de cor), já em BGRA.
fn photos() -> Vec<Arc<RenderImage>> {
    PHOTOS.with(|cell| cell.get_or_init(|| [(0.95, 0.55, 0.35), (0.35, 0.65, 0.95), (0.45, 0.8, 0.5)].into_iter().map(|(r, g, b)| {
        let side = 96u32;
        let pixels = RgbaImage::from_fn(side, side, |x, y| {
            let light = 0.55 + 0.45 * (1. - (x + y) as f32 / (2 * side) as f32);
            let byte = |c: f32| ((c * light).clamp(0., 1.) * 255.) as u8;
            Rgba([byte(b), byte(g), byte(r), 255])
        });
        Arc::new(RenderImage::new(vec![Frame::new(pixels)]))
    }).collect()).clone())
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: quadro parado com todas as fotos.
    let arrived = if cx.reduce_motion() { SAMPLES.len() } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        shown(t)
    };
    let pictures = photos();
    let rows = SAMPLES.iter().enumerate().map(|(i, (name, role, online))| {
        let name = tr_shared(name, &[]);
        let status = tr_shared(if *online { "company_member_online" } else { "company_member_offline" }, &[]);
        div().flex().items_center().gap_2().py_1()
            .child(div().size(px(8.)).rounded_full().flex_shrink_0().bg(if *online { theme::success() } else { theme::faint() }))
            .child(app::person_photo((i < arrived).then(|| pictures[i].clone()), &name, 28.))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().text_sm().truncate().child(name))
                .child(div().text_xs().text_color(theme::muted()).child(format!("{} · {status}", tr_shared(role, &[])))))
    });
    div().id("news-company-photos").relative().w(width).p(px(12.)).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06))
        .overflow_hidden().text_color(theme::text()).bg(theme::background())
        .child(div().flex().flex_col().gap_1().children(rows))
        // Miniatura só leitura: nada aqui dentro recebe o mouse.
        .child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn photos_arrive_one_at_a_time_and_stay_until_the_cycle_ends() {
        assert_eq!(shown(0.5), 0);
        assert_eq!(shown(1.2), 1);
        assert_eq!(shown(2.), 2);
        assert_eq!(shown(5.9), 3);
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.5), 0.5));
        assert!(close(until_next_step(3.), 3.));
    }
}
