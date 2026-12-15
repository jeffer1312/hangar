//! A capa do tutorial ganha destaque como no catálogo, sem abrir rede ou tocar som.
use std::time::Instant;

use gpui_kit::*;

use crate::{app::tutorials, i18n::tr_shared};

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let selected = if cx.reduce_motion() {
        true
    } else {
        let time = started.elapsed().as_secs_f32() % 5.;
        super::repaint_in(if time < 2. { 2. - time } else { 5. - time }, window, cx);
        time >= 2.
    };
    div().w_full().flex().flex_col().items_center().gap_2().py_3()
        .child(div().text_sm().child(tr_shared("tutorials_all", &[])))
        .child(div().w(width.min(px(298.))).max_w_full().child(tutorials::preview_tile(selected)))
        .into_any_element()
}
