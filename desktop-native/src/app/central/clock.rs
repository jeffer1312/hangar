//! Relógio digital ao vivo da Central. Fica dentro da área guardada de propósito: o tique de 1 s redesenha a Central, e é
//! ele que mantém em dia as idades ("há 20 s"), o cartão da máquina e as releituras com prazo.
use super::chrome;
use crate::{i18n, theme};
use chrono::{Datelike, Local, Timelike};
use gpui_kit::{prelude::FluentBuilder, *};
use std::{cell::Cell, rc::Rc, time::Duration};

#[derive(IntoElement)]
pub(super) struct LiveClock {
    inline: bool,
}

impl LiveClock {
    pub(super) fn new(inline: bool) -> Self { Self { inline } }
}

struct LiveClockView {
    inline: bool,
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
        let date = div().whitespace_nowrap().text_size(px(13.)).line_height(px(16.)).text_color(theme::muted()).child(date);

        let frame = div()
            .relative()
            .size_full()
            .flex()
            .map(|el| if self.inline { el.items_center().justify_end().gap(px(12.)) } else { el.flex_col().items_end().gap(px(4.)) })
            .font_features(chrome::tabular())
            .child(
                canvas(
                    move |bounds, window, _| visible.set(window.content_mask().bounds.intersects(&bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            );
        let time = div().flex().items_baseline().whitespace_nowrap()
            .child(div().text_size(px(24.)).line_height(px(24.)).font_weight(FontWeight::MEDIUM)
                .text_color(theme::text()).child(hm))
            .child(div().ml(px(1.)).text_size(px(13.)).line_height(px(16.)).text_color(theme::muted()).child(sec));
        if self.inline { frame.child(date).child(time) } else { frame.child(time).child(date) }
    }
}

impl RenderOnce for LiveClock {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (key, width, height) = if self.inline { ("central-clock-inline", 184., 26.) } else { ("central-live-clock", 132., 42.) };
        let view = chrome::keyed_view(key.into(), window, cx, |cx| {
            chrome::pulse_every(Duration::from_secs(1), LiveClockView::awake, false, cx);
            LiveClockView { inline: self.inline, visible: Rc::new(Cell::new(true)) }
        });
        view.cached(StyleRefinement::default().w(px(width)).h(px(height)).flex_shrink_0())
    }
}
