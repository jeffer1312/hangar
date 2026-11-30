//! `linhas-das-sessoes`: no editor, uma peça sai de Ocultos para a linha da sessão e aparece piscando na barra.

use std::time::Instant;
use gpui_kit::{assets::IconName, prelude::FluentBuilder, *};
use crate::{app::{self, chrome, RowSub}, i18n::{tr, tr_shared}, theme};

const CYCLE: f32 = 7.0;
/// "Linhas mudadas" é arrastada e solta na Linha 1.
const DRAG_DIFF: f32 = 1.0;
const DROP_DIFF: f32 = 1.6;
/// "Custo" vai para a Linha 3.
const DRAG_COST: f32 = 3.6;
const DROP_COST: f32 = 4.2;
/// O brilho some em degraus, como o do app.
const FLASH_STEP: f32 = 0.4;
const FLASH_STEPS: u8 = 4;
const STAGE_HEIGHT: f32 = 262.;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame {
    /// Peça em trânsito: 0 = linhas mudadas, 1 = custo.
    dragging: Option<u8>,
    diff: bool,
    cost: bool,
    /// Degrau do brilho da peça que acabou de entrar (0 = mais forte).
    flash: Option<(u8, u8)>,
}

fn frame(t: f32) -> Frame {
    let flash = |at: f32, which: u8| (t >= at && t < at + FLASH_STEP * FLASH_STEPS as f32).then(|| (which, ((t - at) / FLASH_STEP).floor() as u8));
    Frame {
        dragging: if (DRAG_DIFF..DROP_DIFF).contains(&t) { Some(0) } else if (DRAG_COST..DROP_COST).contains(&t) { Some(1) } else { None },
        diff: t >= DROP_DIFF,
        cost: t >= DROP_COST,
        flash: flash(DROP_COST, 1).or_else(|| flash(DROP_DIFF, 0)),
    }
}

fn until_next_step(t: f32) -> f32 {
    let steps = (0..=FLASH_STEPS).flat_map(|k| [DROP_DIFF + k as f32 * FLASH_STEP, DROP_COST + k as f32 * FLASH_STEP]);
    steps.chain([DRAG_DIFF, DRAG_COST, CYCLE]).filter(|b| *b > t).fold(CYCLE, f32::min) - t
}

fn glow(el: Div, step: Option<u8>) -> Div {
    match step { Some(step) => app::flash_look(el, 1. - step as f32 / FLASH_STEPS as f32), None => el }
}

/// A linha da barra como o app a desenha: marca, nome, a resposta e a linha de baixo com pasta e o que entrou.
fn row(i: usize, name: String, reply: String, folder: String, f: Frame) -> Stateful<Div> {
    let avatar = chrome::session_avatar(&chrome::AvatarLook::new(if i == 0 { "claude" } else { "codex" }, None, "idle", false), 30., None);
    let flash = |which: u8| f.flash.filter(|(w, _)| *w == which).map(|(_, s)| s);
    let diff = f.diff.then(|| glow(div().flex_shrink_0().flex().gap(px(5.)).text_size(px(11.5))
        .child(div().text_color(theme::success()).child(if i == 0 { "+34" } else { "+8" }))
        .child(div().text_color(theme::removed()).child(if i == 0 { "−21" } else { "−2" })), flash(0)));
    let cost = f.cost.then(|| glow(div().flex_shrink_0().text_size(px(11.5)).text_color(theme::muted()).child(if i == 0 { "$4.12" } else { "$0.87" }), flash(1)));
    app::session_row_frame(SharedString::from(format!("news-rows-row-{i}")), i == 0)
        .child(avatar)
        .child(app::session_row_text()
            .child(div().flex().items_center().gap(px(6.)).child(app::session_row_name(name)).children(diff))
            .child(app::session_row_sub(reply, RowSub::Reply, theme::muted(), false))
            .child(div().flex().items_center().gap(px(6.)).text_size(px(11.5)).text_color(theme::faint())
                .child(chrome::small_icon(IconName::Folder, 12., theme::faint())).child(div().min_w_0().truncate().child(folder)).children(cost)))
}

/// A faixa do editor: nome e as peças nela.
fn lane(title: String, chips: Vec<Div>) -> Div {
    div().flex().items_start().gap(px(8.)).py(px(5.)).border_t_1().border_color(theme::border())
        .child(div().w(px(64.)).flex_shrink_0().pt(px(4.)).text_size(px(11.)).text_color(theme::muted()).child(title))
        .child(div().flex_1().min_w_0().flex().flex_wrap().gap(px(4.)).children(chips))
}

fn chip(label: String, moving: bool) -> Div {
    div().flex().items_center().gap(px(3.)).h(px(22.)).px(px(6.)).rounded(px(6.)).border_1()
        .border_color(if moving { theme::accent() } else { theme::border() }).bg(theme::hover()).text_size(px(11.))
        .when(moving, |el| el.shadow(theme::popover_shadow()))
        .child(chrome::small_icon(IconName::GripVertical, 10., theme::faint())).child(label)
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: quadro parado com as duas peças já na linha.
    let f = if cx.reduce_motion() { Frame { dragging: None, diff: true, cost: true, flash: None } } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        super::repaint_in(until_next_step(t), window, cx);
        frame(t)
    };
    let narrow = width < px(460.);
    let rows = div().w(px(if narrow { f32::from(width) - 20. } else { 250. })).flex().flex_col().gap(px(2.))
        .child(row(0, tr_shared("news_rename_sample_name", &[]), tr_shared("news_codex_split", &[]), "hangar".into(), f))
        .child(row(1, tr_shared("news_tags_sample_session_other", &[]), tr_shared("news_codex_agent_task", &[]), "site".into(), f));
    let diff = tr("row_layout_item_diff");
    let cost = tr("row_layout_item_cost");
    let mut line1 = vec![chip(tr("row_layout_item_name"), false)];
    let mut line3 = vec![chip(tr("row_layout_item_folder"), false)];
    let mut hidden = Vec::new();
    if f.diff { line1.push(chip(diff.clone(), false)); } else { hidden.push(chip(diff, f.dragging == Some(0))); }
    if f.cost { line3.push(chip(cost.clone(), false)); } else { hidden.push(chip(cost, f.dragging == Some(1))); }
    let editor = div().flex_1().min_w_0().p(px(8.)).rounded(px(10.)).border_1().border_color(theme::border_strong()).bg(theme::raised())
        .child(div().pb(px(4.)).text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).child(tr("row_layout_title")))
        .child(lane(tr("row_layout_slot_line1"), line1))
        .child(lane(tr("row_layout_slot_line3"), line3))
        .child(lane(tr("row_layout_slot_hidden"), hidden));
    div().id("news-row-layout").relative().w(width).h(px(STAGE_HEIGHT)).p(px(10.)).rounded(px(9.)).border_1()
        .border_color(theme::border().alpha(0.06)).overflow_hidden().text_color(theme::text())
        .bg(linear_gradient(180., linear_color_stop(theme::chrome(), 0.), linear_color_stop(theme::background(), 1.)))
        .flex().gap(px(10.)).child(rows).when(!narrow, |el| el.child(editor))
        // Miniatura só leitura: nada aqui dentro recebe o mouse.
        .child(div().absolute().top_0().left_0().size_full().block_mouse_except_scroll())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn script_moves_diff_then_cost_and_each_flashes_once() {
        let none = Frame { dragging: None, diff: false, cost: false, flash: None };
        assert_eq!(frame(0.3), none);
        assert_eq!(frame(1.2), Frame { dragging: Some(0), ..none });
        assert_eq!(frame(1.7), Frame { diff: true, flash: Some((0, 0)), ..none });
        assert_eq!(frame(3.3), Frame { diff: true, ..none });
        assert_eq!(frame(3.8), Frame { dragging: Some(1), diff: true, ..none });
        assert_eq!(frame(4.3), Frame { diff: true, cost: true, flash: Some((1, 0)), ..none });
        assert_eq!(frame(6.5), Frame { diff: true, cost: true, ..none });
    }

    #[test]
    fn repaint_waits_for_the_next_step() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(until_next_step(0.2), 0.8));
        assert!(close(until_next_step(1.7), 0.3));
        assert!(close(until_next_step(6.0), 1.0));
    }
}
