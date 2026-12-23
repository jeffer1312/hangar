//! `linha-ao-vivo`: a mesma linha diz a ação e o que já foi feito e, no fim, vira o resumo.

use std::time::Instant;
use gpui_kit::*;
use crate::{app::{chrome, working_orb::{OrbActivity, OrbLabel, OrbLabelStyle}}, i18n::{tr, tr_shared}, theme};

const STEP: f32 = 2.2;
/// Quadros do trabalho; depois deles vem o resumo.
const WORKING: usize = 4;
const CYCLE: f32 = STEP * (WORKING + 1) as f32 + 0.8;
const DONE: [&str; 3] = ["capsule_files_1", "capsule_edits_1", "capsule_commands_1"];

/// O quadro no instante `t`: 0 pensa, 1 lê, 2 edita, 3 roda, 4 terminou.
fn frame(t: f32) -> usize { ((t / STEP) as usize).min(WORKING) }

fn done(count: usize) -> String { DONE[..count].iter().map(|key| tr(key)).collect::<Vec<_>>().join(" · ") }

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // Movimento reduzido: rodando um comando, com o que já foi feito ao lado.
    let at = if cx.reduce_motion() { WORKING - 1 } else {
        let t = started.elapsed().as_secs_f32() % CYCLE;
        let at = frame(t);
        super::repaint_in(if at == WORKING { CYCLE - t } else { STEP * (at + 1) as f32 - t }, window, cx);
        at
    };
    let live = |activity: OrbActivity, label: String| div().w_full().h(px(24.)).flex().items_center().gap(px(10.))
        .child(div().flex_none().child(OrbLabel::new("news-live-line-label", activity, label.into(), OrbLabelStyle { gap: 10., size: 14.5, weight: FontWeight::SEMIBOLD })));
    let line = match at {
        0 => live(OrbActivity::Think, tr_shared("pensamento_vivo", &[])),
        1 => live(OrbActivity::Search, tr_shared("current_tool_read", &[("target", "app.rs")])),
        2 => live(OrbActivity::Edit, tr_shared("current_tool_edit", &[("target", "app.rs")])),
        3 => live(OrbActivity::Run, tr_shared("current_tool_run", &[("target", "cargo check")])),
        _ => div().w_full().h(px(24.)).flex().items_center().gap(px(8.)).child(chrome::brain_badge(24., 15., None))
            .child(div().flex_none().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(tr("capsule_thought_times_1"))),
    };
    let done = done(at.min(DONE.len()));
    div().id("news-live-line").w(width).h(px(74.)).px(px(18.)).flex().items_center().rounded(px(9.)).border_1()
        .border_color(theme::border().alpha(0.06)).bg(theme::inset()).overflow_hidden()
        .child(line.child(chrome::work_details(&if done.is_empty() { done } else { format!("· {done}") }, "")))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_summary_comes_last_and_stays_until_the_cycle_restarts() {
        for at in 0..=WORKING { assert_eq!(frame((at as f32 + 0.5) * STEP), at); }
        assert_eq!(frame(CYCLE - 0.01), WORKING);
    }
}
