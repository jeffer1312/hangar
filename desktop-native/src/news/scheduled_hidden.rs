//! Tarefa agendada oculta que conclui em silêncio e só sobe à lista quando precisa avisar.
use std::time::Instant;

use gpui_kit::{assets::IconName, component::switch::Switch, *};

use crate::{app, i18n::tr_shared, theme};

pub(super) fn render(
    started: Instant,
    width: Pixels,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let elapsed = started.elapsed().as_secs_f32() % 6.;
    let alerted = cx.reduce_motion() || elapsed >= 3.;
    if !cx.reduce_motion() {
        super::repaint_in(
            if elapsed < 3. { 3. - elapsed } else { 6. - elapsed },
            window,
            cx,
        );
    }
    let t = |key| tr_shared(key, &[]);
    let schedule = tr_shared(
        "scheduled_schedule_interval",
        &[("minutes", "30")],
    );
    let badge = div()
        .px(px(7.))
        .py(px(2.))
        .rounded_full()
        .bg(theme::accent().alpha(0.12))
        .text_xs()
        .text_color(theme::accent_text())
        .child(t("scheduled_badge_hidden_notify"));
    let row = app::scheduled_row_frame("news-scheduled-hidden-row")
        .child(div().flex_1().min_w_0().child(app::scheduled_row_text(
            t("news_scheduled_backup_name"),
            t("news_scheduled_backup_prompt"),
            IconName::Clock,
            schedule,
            t("scheduled_news_next"),
            t("scheduled_status_sent"),
            true,
        )))
        .child(badge)
        .child(
            Switch::new("news-scheduled-hidden-enabled")
                .checked(true)
                .tab_stop(false),
        );
    let banner = div()
        .px_3()
        .py_2()
        .rounded(px(7.))
        .border_1()
        .border_color(if alerted { theme::accent().alpha(0.35) } else { theme::border() })
        .bg(if alerted { theme::accent().alpha(0.10) } else { theme::surface() })
        .text_xs()
        .text_color(if alerted { theme::accent_text() } else { theme::muted() })
        .child(t(if alerted {
            "scheduled_news_hidden_alert"
        } else {
            "scheduled_news_hidden_silent"
        }));
    div()
        .id("news-scheduled-hidden")
        .relative()
        .w(width)
        .min_h(px(250.))
        .p_4()
        .rounded(px(9.))
        .border_1()
        .border_color(theme::border())
        .bg(theme::inset())
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text())
                .child(t("scheduled_visibility")),
        )
        .child(row)
        .child(banner)
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .block_mouse_except_scroll(),
        )
        .into_any_element()
}
