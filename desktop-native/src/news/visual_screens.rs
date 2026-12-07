//! `antes-e-depois-da-tela`: o cartão do fim do turno com as telas que o agente mudou e a comparação nos quatro modos.

use std::{cell::OnceCell, sync::Arc, time::Instant};
use gpui_kit::{prelude::FluentBuilder, *};
use image::{Frame, Rgba, RgbaImage};
use crate::{app, i18n::tr_shared, theme};

const CYCLE: f32 = 9.4;
/// O cartão acende a borda, como no clique, e a comparação abre em seguida.
const PRESS: f32 = 1.6;
const OPEN: f32 = 2.4;
/// Quando entra cada modo: Lado a lado, Arrastar, Sobrepor e Diferença.
const MODES: [f32; 4] = [OPEN, 3.6, 5.6, 7.2];
/// Trechos em que a divisória anda e o depois aparece por cima; neles o quadro é redesenhado a cada `1 / FPS`.
const SWIPE: (f32, f32) = (3.8, 5.4);
const FADE: (f32, f32) = (5.8, 7.);
const FPS: f32 = 30.;
/// Divisória no começo e no fim do arrasto, de 0 a 100.
const SPLIT: (f32, f32) = (82., 22.);
/// Abaixo desta largura (o cartão deitado do "Atualizar?") só a imagem da comparação cabe.
const COMPACT_BELOW: f32 = 240.;
const PAD: f32 = 14.;
/// Altura do palco: as duas cenas cabem nela, e a troca não mexe no tamanho do cartão.
const SCENE_H: f32 = 330.;
const STAGE_H: f32 = 236.;
const MODES_W: f32 = 340.;
const THUMB_W: f32 = 64.;
/// O print de exemplo e as imagens desenhadas, na mesma proporção.
const SHOT: (u32, u32) = (1280, 800);
const PICTURE: (u32, u32) = (640, 400);
const ORDERS: &str = "http://localhost:5173/pedidos";
const NEW_ORDER: &str = "http://localhost:5173/pedidos/novo";
/// Quanto mudou em cada tela e as regiões da diferença de /pedidos (esquerda, topo, largura, altura, em fração).
const CHANGED: (f64, f64) = (0.18, 0.007);
const REGIONS: [(f32, f32, f32, f32); 2] = [(0.81, 0.1, 0.17, 0.08), (0.19, 0.18, 0.79, 0.65)];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Scene { Card { pressed: bool }, Compare { mode: usize, split: f32, fade: f32 } }

/// De 0 a 1 entre `from` e `to`, com entrada e saída suaves.
fn ease(t: f32, (from, to): (f32, f32)) -> f32 {
    let k = ((t - from) / (to - from)).clamp(0., 1.);
    k * k * (3. - 2. * k)
}

/// Quadro do roteiro no instante `t` do ciclo.
fn frame(t: f32) -> Scene {
    if t < OPEN { return Scene::Card { pressed: t >= PRESS }; }
    let mode = MODES.iter().filter(|m| t >= **m).count() - 1;
    Scene::Compare { mode, split: SPLIT.0 + (SPLIT.1 - SPLIT.0) * ease(t, SWIPE), fade: 100. * ease(t, FADE) }
}

/// Segundos até o próximo quadro: um degrau do roteiro ou, enquanto algo anda, o quadro seguinte.
fn until_next_step(t: f32) -> f32 {
    if (SWIPE.0..SWIPE.1).contains(&t) || (FADE.0..FADE.1).contains(&t) { return 1. / FPS; }
    [PRESS, SWIPE.0, FADE.0].into_iter().chain(MODES).chain([CYCLE]).filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

/// Um retângulo da página de exemplo: esquerda, topo, largura e altura em fração, e a cor.
type Block = (f32, f32, f32, f32, u32);

const PAGE: u32 = 0xf4f3ef;
const WHITE: u32 = 0xffffff;
const INK: u32 = 0x2b2b2b;
const MUTED: u32 = 0x9a9a9a;
const LINE: u32 = 0xe3e0d8;
const GREY: u32 = 0xd9d6cf;
const GREEN: u32 = 0x1f9d55;
/// A cor da mudança na imagem da diferença, como a do servidor.
const MARK: u32 = 0xff2d95;

/// Cabeçalho da loja e menu lateral, iguais nas duas telas.
fn shell() -> Vec<Block> {
    let mut page = vec![(0., 0., 1., 0.09, WHITE), (0.02, 0.03, 0.12, 0.03, INK), (0., 0.09, 0.17, 0.91, WHITE)];
    page.extend((0..4).map(|i| (0.025, 0.15 + i as f32 * 0.05, 0.08, 0.018, MUTED)));
    page
}

/// /pedidos: antes, botão cinza e tabela logo abaixo dos resumos; depois, botão verde, resumos com mais respiro e filtros.
fn orders(after: bool) -> Vec<Block> {
    let mut page = shell();
    page.push((0.2, 0.13, 0.12, 0.04, INK));
    page.push((0.33, 0.145, 0.05, 0.015, GREEN));
    page.push(if after { (0.82, 0.11, 0.15, 0.06, GREEN) } else { (0.86, 0.12, 0.11, 0.05, GREY) });
    let (top, tall, inset) = if after { (0.19, 0.15, 0.03) } else { (0.21, 0.12, 0.02) };
    for x in [0.2, 0.47, 0.74] {
        page.push((x, top, 0.23, tall, WHITE));
        page.push((x + 0.015, top + inset, 0.06, 0.015, MUTED));
        page.push((x + 0.015, top + inset + 0.04, 0.03, 0.03, INK));
    }
    if after { page.extend((0..4).map(|i| (0.2 + i as f32 * 0.075, 0.38, 0.065, 0.035, LINE))); }
    let table = if after { 0.45 } else { 0.37 };
    page.push((0.2, table, 0.77, 0.36, WHITE));
    for row in 0..5 {
        let y = table + 0.03 + row as f32 * 0.065;
        if row > 0 { page.push((0.2, y - 0.02, 0.77, 0.003, LINE)); }
        for (k, x) in [0.22, 0.38, 0.56, 0.75].into_iter().enumerate() {
            page.push((x, y, if k == 0 { 0.05 } else { 0.08 }, 0.018, if row == 0 { MUTED } else { INK }));
        }
    }
    page
}

/// /pedidos/novo: só o botão de salvar muda de cor.
fn new_order(after: bool) -> Vec<Block> {
    let mut page = shell();
    page.push((0.2, 0.13, 0.18, 0.04, INK));
    for i in 0..3 {
        let y = 0.22 + i as f32 * 0.11;
        page.push((0.2, y, 0.1, 0.018, MUTED));
        page.push((0.2, y + 0.03, 0.42, 0.05, WHITE));
    }
    page.push((0.2, 0.58, 0.12, 0.055, if after { GREEN } else { GREY }));
    page
}

/// A imagem pede BGRA.
fn bgra(color: u32) -> Rgba<u8> { Rgba([(color & 0xff) as u8, ((color >> 8) & 0xff) as u8, ((color >> 16) & 0xff) as u8, 255]) }

fn span((from, size): (f32, f32), total: u32) -> std::ops::Range<u32> {
    let edge = |v: f32| ((v * total as f32).round().max(0.) as u32).min(total);
    edge(from)..edge(from + size)
}

fn paint(blocks: &[Block]) -> RgbaImage {
    let (w, h) = PICTURE;
    let mut image = RgbaImage::from_pixel(w, h, bgra(PAGE));
    for &(x, y, bw, bh, color) in blocks {
        for row in span((y, bh), h) {
            for col in span((x, bw), w) { image.put_pixel(col, row, bgra(color)); }
        }
    }
    image
}

/// A diferença como o servidor a desenha: o que não mudou cinza e apagado, o que mudou na cor de marca (forte no conteúdo,
/// leve no fundo) e uma caixa em volta de cada região.
fn difference(before: &RgbaImage, after: &RgbaImage) -> RgbaImage {
    let (w, h) = PICTURE;
    let light = |p: &Rgba<u8>| (p[0] as f32 + p[1] as f32 + p[2] as f32) / 765.;
    let mark = bgra(MARK);
    let mut image = RgbaImage::from_fn(w, h, |x, y| {
        let (a, b) = (before.get_pixel(x, y), after.get_pixel(x, y));
        let dim = 0.24 + light(a) * 0.4;
        if a == b { let g = (dim * 255.) as u8; return Rgba([g, g, g, 255]); }
        let k = if light(a).min(light(b)) < 0.6 { 1. } else { 0.4 };
        let mix = |c: usize| ((mark[c] as f32 * k + dim * 255. * (1. - k)).round()) as u8;
        Rgba([mix(0), mix(1), mix(2), 255])
    });
    for (x, y, bw, bh) in REGIONS {
        let (cols, rows) = (span((x, bw), w), span((y, bh), h));
        for row in rows.clone() {
            for col in cols.clone() {
                let edge = row < rows.start + 2 || row + 2 >= rows.end || col < cols.start + 2 || col + 2 >= cols.end;
                if edge { image.put_pixel(col, row, mark); }
            }
        }
    }
    image
}

#[derive(Clone)]
struct Pictures { before: Arc<RenderImage>, after: Arc<RenderImage>, diff: Arc<RenderImage>, form_before: Arc<RenderImage>, form_after: Arc<RenderImage> }

thread_local! {
    static PICTURES: OnceCell<Pictures> = const { OnceCell::new() };
}

fn pictures() -> Pictures {
    let render = |image: RgbaImage| Arc::new(RenderImage::new(vec![Frame::new(image)]));
    PICTURES.with(|cell| cell.get_or_init(|| {
        let (before, after) = (paint(&orders(false)), paint(&orders(true)));
        let diff = difference(&before, &after);
        Pictures { diff: render(diff), before: render(before), after: render(after), form_before: render(paint(&new_order(false))),
            form_after: render(paint(&new_order(true))) }
    }).clone())
}

fn bar(width: f32) -> Div { div().w(relative(width)).h(px(9.)).rounded(px(4.)).bg(theme::faint().opacity(0.35)) }

/// A resposta do agente (em traços) e, sob ela, o cartão com as duas telas do turno.
fn card(pressed: bool, pictures: &Pictures) -> AnyElement {
    let row = |n: usize, before: &Arc<RenderImage>, after: &Arc<RenderImage>, url: &str, changed: f64| app::visual_card_row(
        SharedString::from(format!("news-visual-card-{n}")), app::visual_thumb(Some(before.clone()), THUMB_W, SHOT),
        app::visual_thumb(Some(after.clone()), THUMB_W, SHOT), app::visual_short_address(url), app::visual_changed_label(changed));
    let rows = vec![row(0, &pictures.before, &pictures.after, ORDERS, CHANGED.0), row(1, &pictures.form_before, &pictures.form_after, NEW_ORDER, CHANGED.1)];
    let card = app::visual_card_frame("news-visual-card".into(), app::visual_card_title(rows.len()), rows, None)
        .when(pressed, |el| el.border_color(theme::accent()));
    div().size_full().flex().flex_col().justify_center().gap(px(7.))
        .child(bar(0.92)).child(bar(0.6))
        .child(card)
        .into_any_element()
}

/// As imagens do modo no tamanho `(w, h)` cada uma, com as etiquetas de antes e depois.
fn images(mode: usize, split: f32, fade: f32, (w, h): (f32, f32), pictures: &Pictures) -> AnyElement {
    let (before, after) = (tr_shared("visual_before", &[]), tr_shared("visual_after", &[]));
    let picture = |id, image: &Arc<RenderImage>| app::compare_picture(id, w, h, image.clone());
    match mode {
        0 => app::compare_side_row(picture("news-visual-before", &pictures.before).child(app::compare_tag(before, false)),
            picture("news-visual-after", &pictures.after).child(app::compare_tag(after, true))).into_any_element(),
        1 => {
            let cut = (w * split / 100.).round();
            picture("news-visual-swipe", &pictures.before)
                .child(app::compare_swipe_after(pictures.after.clone(), w, h, cut)).child(app::compare_swipe_line(cut))
                .child(app::compare_tag(before, false)).child(app::compare_tag(after, true))
                .into_any_element()
        }
        2 => picture("news-visual-onion", &pictures.before)
            .child(app::compare_onion_after(pictures.after.clone(), w, h, fade / 100.))
            .child(app::compare_tag(before, false))
            .child(app::compare_tag(tr_shared("visual_opacity_after", &[("pct", &fade.round().to_string())]), true))
            .into_any_element(),
        _ => picture("news-visual-diff", &pictures.diff).into_any_element(),
    }
}

/// O maior quadro com a proporção do print dentro de `(w, h)`.
fn fit((w, h): (f32, f32)) -> (f32, f32) {
    let ratio = SHOT.1 as f32 / SHOT.0 as f32;
    if w * ratio > h { (h / ratio, h) } else { (w, w * ratio) }
}

/// A comparação: título, os modos, o palco e o rodapé.
fn compare(inner: f32, mode: usize, split: f32, fade: f32, pictures: &Pictures, cx: &App) -> AnyElement {
    let room = fit((inner - 2., STAGE_H - 2.));
    let (frame, _) = app::compare_fit_layout(room, (SHOT.0 as f32, SHOT.1 as f32), mode == 0);
    let stage = div().relative().w_full().h(px(STAGE_H)).flex().items_center().justify_center().overflow_hidden()
        .rounded(px(6.)).border_1().border_color(theme::border()).bg(theme::inset())
        .child(images(mode, split, fade, frame, pictures));
    // Na diferença o rodapé fica só com o resumo dela: os tamanhos não cabem junto na largura da miniatura.
    let footer = if mode == 3 {
        app::compare_footer(None, app::compare_diff_summary(CHANGED.0, REGIONS.len(), 0).into_iter().collect(), None)
    } else {
        app::compare_footer(Some(app::visual_size_labels(SHOT.0, SHOT.1, 39_000, 45_000)), Vec::new(), None)
    };
    div().size_full().flex().flex_col().gap(px(8.))
        .child(div().flex().items_center().gap_2().text_size(px(13.))
            .child(app::compare_heading(app::visual_short_address(ORDERS), true, Some("20:02".into()))))
        .child(div().w(px(MODES_W.min(inner))).child(app::segments_preview("news-visual-modes", &app::compare_mode_labels(), mode, cx)))
        .child(stage)
        .child(footer)
        .into_any_element()
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: a comparação parada no Arrastar, com a divisória no meio entre o antes e o depois.
    let scene = if cx.reduce_motion() { Scene::Compare { mode: 1, split: 50., fade: 0. } } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let pictures = pictures();
    let stage = div().id("news-visual-screens").w(width).rounded(px(9.)).border_1().border_color(theme::border().alpha(0.06))
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .overflow_hidden().text_color(theme::text());
    if width < px(COMPACT_BELOW) {
        // Só a imagem: o lado a lado não cabe, e o cartão da conversa vira o arrasto ainda no começo.
        let (mode, split, fade) = match scene {
            Scene::Card { .. } | Scene::Compare { mode: 0, .. } => (1, SPLIT.0, 0.),
            Scene::Compare { mode, split, fade } => (mode, split, fade),
        };
        let inner = f32::from(width) - 16. - 2.;
        return stage.p(px(8.)).flex().justify_center().child(images(mode, split, fade, fit((inner, inner)), &pictures)).into_any_element();
    }
    let inner = f32::from(width) - PAD * 2. - 2.;
    let body = match scene {
        Scene::Card { pressed } => card(pressed, &pictures),
        Scene::Compare { mode, split, fade } => compare(inner, mode, split, fade, &pictures, cx),
    };
    stage.h(px(SCENE_H + PAD * 2.)).p(px(PAD)).child(body).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn script_opens_the_card_then_walks_the_four_modes() {
        assert_eq!(frame(0.5), Scene::Card { pressed: false });
        assert_eq!(frame(2.), Scene::Card { pressed: true });
        assert!(matches!(frame(3.), Scene::Compare { mode: 0, .. }));
        assert!(matches!(frame(4.), Scene::Compare { mode: 1, .. }));
        assert!(matches!(frame(6.), Scene::Compare { mode: 2, .. }));
        assert!(matches!(frame(8.), Scene::Compare { mode: 3, .. }));
    }

    #[test]
    fn the_divider_and_the_opacity_move_inside_their_stretches() {
        let Scene::Compare { split, .. } = frame(3.7) else { panic!() };
        assert_eq!(split, SPLIT.0);
        let Scene::Compare { split, .. } = frame(5.5) else { panic!() };
        assert_eq!(split, SPLIT.1);
        let Scene::Compare { fade, .. } = frame(6.4) else { panic!() };
        assert!(fade > 0. && fade < 100.);
    }

    #[test]
    fn repaint_is_per_frame_only_while_something_moves() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.5), 1.1));
        assert!(close(until_next_step(4.), 1. / FPS));
        assert!(close(until_next_step(7.5), CYCLE - 7.5));
    }

    #[test]
    fn the_difference_marks_what_changed_and_keeps_the_rest_grey() {
        let (before, after) = (paint(&orders(false)), paint(&orders(true)));
        let diff = difference(&before, &after);
        let (w, h) = PICTURE;
        // O canto do menu não muda; o botão verde novo, sim.
        let quiet = diff.get_pixel(2, h - 2);
        assert!(quiet[0] == quiet[1] && quiet[1] == quiet[2]);
        assert_eq!(*diff.get_pixel((0.9 * w as f32) as u32, (0.14 * h as f32) as u32), bgra(MARK));
    }
}
