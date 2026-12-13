//! A seta acima do marcador percorre as perguntas, da mais recente à primeira; a de baixo volta ao fim.

use std::time::Instant;

use gpui_kit::{assets::IconName, component::Disableable, prelude::FluentBuilder, *};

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
        .child(div().flex_1().min_h_0().flex().gap(px(14.))
            .child(rail(t, cx))
            .child(div().flex_1().min_w_0().overflow_hidden().flex().flex_col().justify_center().gap(px(14.))
                .child(div().flex().justify_end().child(user))
                .child(div().text_size(px(12.)).line_height(px(18.)).text_color(theme::body_text()).child(tr_shared("news_my_messages_reply", &[])))))
        .child(div().absolute().inset_0().block_mouse_except_scroll())
        .into_any_element()
}

/// O marcador da conversa com as duas setas; a risca acesa acompanha a pergunta mostrada.
fn rail(t: f32, cx: &App) -> Div {
    let lit = if t < 1.5 || t >= 4.5 { 2 } else if t < 3. { 1 } else { 0 };
    let at_end = lit == 2;
    let own = app::rail_button("news-my-messages-up", IconName::ArrowUp, crate::i18n::tr("my_messages"), cx)
        .tab_stop(false).disabled(lit == 0);
    let latest = app::rail_button("news-my-messages-down", IconName::ArrowDown, crate::i18n::tr("latest"), cx).tab_stop(false);
    div().w(px(app::RAIL_BUTTON)).flex().flex_col().items_center().justify_center().gap(px(8.))
        .child(app::rail_material(own))
        .child(div().w(px(12.)).flex().flex_col().gap(px(3.))
            .children((0..3).map(|ix| div().h(px(10.)).flex().items_center().child(app::rail_tick(ix == lit, false)))))
        .child(div().size(px(app::RAIL_BUTTON)).when(!at_end, |el| el.child(app::rail_material(latest))))
}
