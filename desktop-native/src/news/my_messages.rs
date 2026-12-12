//! A pílula percorre as perguntas, da mais recente à primeira.

use std::time::Instant;

use gpui_kit::{component::Disableable, *};

use crate::{app, i18n::tr_shared, theme};

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let t = if cx.reduce_motion() { 1.5 } else {
        let t = started.elapsed().as_secs_f32() % 6.;
        let next = [1.5, 3., 4.5, 6.].into_iter().find(|step| *step > t).unwrap_or(6.);
        super::repaint_in(next - t, window, cx);
        t
    };
    let sample = if t < 1.5 || t >= 4.5 { "news_my_messages_third" }
        else if t < 3. { "news_my_messages_second" } else { "news_my_messages_first" };
    let user = app::user_bubble(div().text_size(px(12.)).child(tr_shared(sample, &[])));
    div().id("news-my-messages").relative().w(width).h(px(230.)).p(px(14.)).rounded(px(9.)).border_1()
        .border_color(theme::border()).bg(theme::inset()).overflow_hidden().flex().flex_col().gap(px(14.))
        .child(div().flex_1().min_h_0().overflow_hidden().flex().flex_col().gap(px(14.))
            .child(div().flex().justify_end().child(user))
            .child(div().text_size(px(12.)).line_height(px(18.)).text_color(theme::body_text()).child(tr_shared("news_my_messages_reply", &[]))))
        .child(div().flex().justify_center().child(app::own_messages_pill(cx).tab_stop(false).disabled(t >= 3. && t < 4.5)))
        .child(div().absolute().inset_0().block_mouse_except_scroll())
        .into_any_element()
}
