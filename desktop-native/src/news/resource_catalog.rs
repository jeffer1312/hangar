use std::time::Instant;
use gpui_kit::*;
use crate::{app::resource_catalog::resource_row, i18n::tr, theme};

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let elapsed = started.elapsed().as_secs_f32() % 6.;
    let tool = cx.reduce_motion() || elapsed >= 3.;
    if !cx.reduce_motion() { super::repaint_in(if tool { 6. - elapsed } else { 3. - elapsed }, window, cx); }
    let (name, description, size, load) = if tool {
        ("sessions", tr("catalog_sample_sessions"), 160, None)
    } else {
        ("hangar-preview", tr("catalog_sample_preview"), 300, Some(3200))
    };
    div().w(width).p_4().h(px(155.)).flex().flex_col().gap_3().text_color(theme::text())
        .child(if tool { tr("catalog_mcp") } else { tr("catalog_skills") })
        .child(resource_row(name.to_owned(), description, size, load, None)).into_any_element()
}
