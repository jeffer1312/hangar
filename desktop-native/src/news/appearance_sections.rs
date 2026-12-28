use std::time::Instant;

use gpui_kit::*;

use crate::app;

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let frame = if cx.reduce_motion() {
        2
    } else {
        let t = started.elapsed().as_secs_f32() % 6.;
        super::repaint_in(2. - t % 2., window, cx);
        (t / 2.) as usize
    };
    div().w(width).child(app::appearance_preview(frame)).into_any_element()
}
