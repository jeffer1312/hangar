//! `bolinha-do-trabalho`: a bolinha da linha "trabalhando" troca de movimento conforme o que a sessão faz.

use std::time::Instant;
use gpui_kit::*;
use crate::{app::working_orb::{OrbActivity, OrbLabel, OrbLabelStyle}, i18n::{tr, tr_shared}, theme};

const STEP: f32 = 2.6;
const ACTIVITIES: [OrbActivity; 5] = [OrbActivity::Think, OrbActivity::Search, OrbActivity::Edit, OrbActivity::Run, OrbActivity::Write];

fn activity_at(t: f32) -> OrbActivity { ACTIVITIES[(t / STEP) as usize % ACTIVITIES.len()] }

fn label(activity: OrbActivity) -> String {
    match activity {
        OrbActivity::Think => tr_shared("pensamento_vivo", &[]),
        OrbActivity::Search => tr_shared("current_tool_search_bare", &[]),
        OrbActivity::Edit => tr_shared("current_tool_edit_bare", &[]),
        OrbActivity::Run => tr_shared("current_tool_run_bare", &[]),
        OrbActivity::Write => tr("working_line"),
    }
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let activity = if cx.reduce_motion() { OrbActivity::Think } else {
        let t = started.elapsed().as_secs_f32();
        super::repaint_in(STEP - t % STEP, window, cx);
        activity_at(t)
    };
    div().id("news-working-orb").w(width).h(px(74.)).px(px(18.)).flex().items_center().rounded(px(9.)).border_1()
        .border_color(theme::border().alpha(0.06)).bg(theme::inset()).overflow_hidden()
        .child(div().w_full().h(px(24.)).child(OrbLabel::new("news-working-orb-label", activity, label(activity).into(),
            OrbLabelStyle { gap: 10., size: 14.5, weight: FontWeight::SEMIBOLD })))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn every_activity_takes_its_turn_and_the_cycle_restarts() {
        for (i, want) in ACTIVITIES.into_iter().enumerate() { assert_eq!(activity_at((i as f32 + 0.5) * STEP), want); }
        assert_eq!(activity_at(5.5 * STEP), OrbActivity::Think);
    }
}
