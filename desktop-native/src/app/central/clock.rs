//! Relógio digital ao vivo da Central: atualiza a cada segundo numa view própria, posta fora da área guardada da Central (`clock_slot`).
use super::chrome;
use crate::{i18n, theme};
use chrono::{Datelike, Local, Timelike};
use gpui_kit::*;
use std::{cell::Cell, rc::Rc, time::Duration};

#[derive(IntoElement)]
pub(in crate::app) struct LiveClock {
    key: ElementId,
}

impl LiveClock {
    pub(in crate::app) const WIDTH: f32 = 132.;
    pub(in crate::app) const HEIGHT: f32 = 42.;

    pub(in crate::app) fn new(key: impl Into<ElementId>) -> Self {
        Self { key: key.into() }
    }
}

struct LiveClockView {
    visible: Rc<Cell<bool>>,
}

impl LiveClockView {
    fn awake(&self) -> bool {
        self.visible.get()
    }
}

impl Render for LiveClockView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let now = Local::now();
        let hm = format!("{:02}:{:02}", now.hour(), now.minute());
        let sec = format!(":{:02}", now.second());
        let (days, months) = if i18n::english() {
            (
                ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"],
                ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"],
            )
        } else {
            (
                ["dom", "seg", "ter", "qua", "qui", "sex", "sáb"],
                ["jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez"],
            )
        };
        let weekday = days[now.weekday().num_days_from_sunday() as usize];
        let month = months[now.month0() as usize];
        let date = format!("{weekday}, {:02} {month}", now.day());
        let visible = self.visible.clone();

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .items_end()
            .justify_start()
            .font_family(theme::MONO)
            .child(
                canvas(
                    move |bounds, window, _| visible.set(window.content_mask().bounds.intersects(&bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .whitespace_nowrap()
                    .child(
                        div()
                            .text_size(px(24.))
                            .line_height(px(24.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text())
                            .child(hm),
                    )
                    .child(
                        div()
                            .ml(px(1.))
                            .text_size(px(13.))
                            .line_height(px(16.))
                            .text_color(theme::muted())
                            .child(sec),
                    ),
            )
            .child(
                div()
                    .mt(px(4.))
                    .whitespace_nowrap()
                    .text_size(px(11.))
                    .line_height(px(13.))
                    .text_color(theme::faint())
                    .child(date),
            )
    }
}

impl RenderOnce for LiveClock {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let view = chrome::keyed_view(self.key, window, cx, |cx| {
            chrome::pulse_every(Duration::from_secs(1), LiveClockView::awake, false, cx);
            LiveClockView { visible: Rc::new(Cell::new(true)) }
        });
        view.cached(StyleRefinement::default().w(px(Self::WIDTH)).h(px(Self::HEIGHT)).flex_shrink_0())
    }
}
