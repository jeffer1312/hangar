use std::time::Instant;

use gpui_kit::*;

use crate::{app, theme};

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let open = if cx.reduce_motion() {
        true
    } else {
        let t = started.elapsed().as_secs_f32() % 6.;
        super::repaint_in(if t < 2. { 2. - t } else { 6. - t }, window, cx);
        t >= 2.
    };
    div().w(width).min_h(px(232.)).p(px(12.)).rounded(px(10.)).border_1().border_color(theme::border())
        .bg(theme::settings_nav()).child(app::settings_groups_preview(open)).into_any_element()
}
