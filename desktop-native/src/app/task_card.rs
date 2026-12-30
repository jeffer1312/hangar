//! O pedido de uma tarefa agendada na conversa: um cartão no lugar da bolha. O texto inteiro, que já chega do servidor sem
//! as chaves, fica em "Ver detalhes".
use super::*;
use hangar_api::chat::TaskCard;

/// Altura do cartão fechado no tamanho normal de texto.
const HEAD: f32 = 67.;
const DETAILS_MAX: f32 = 392.;

/// Quando a tarefa roda; `None` em origem ou horário que este app não conhece.
fn frequency(card: &TaskCard) -> Option<String> {
    if card.source == "webhook" { return Some(tr_shared("task_card_service", &[])); }
    if card.source != "schedule" { return None; }
    let schedule = card.schedule.as_ref()?;
    match schedule["kind"].as_str()? {
        "once" => Some(tr_shared("task_card_once", &[])),
        "interval" => Some(match schedule["minutes"].as_u64()? {
            1 => tr_shared("task_card_every_minute", &[]),
            60 => tr_shared("task_card_every_hour", &[]),
            minutes if minutes % 60 == 0 => tr_shared("task_card_every_hours", &[("hours", &(minutes / 60).to_string())]),
            minutes => tr_shared("task_card_every_minutes", &[("minutes", &minutes.to_string())]),
        }),
        "weekly" => {
            let (days, time) = (schedule["weekdays"].as_array()?, schedule["time"].as_str()?);
            if days.len() == 7 { return Some(tr_shared("task_card_every_day", &[("time", time)])); }
            let days: Vec<_> = days.iter().filter_map(Value::as_u64).map(|day| scheduled::weekday(day as usize)).collect();
            let days = days.join(", ");
            // O inglês escreve o dia da semana com maiúscula também no meio da frase.
            let days = if crate::i18n::english() { days } else { days.to_lowercase() };
            Some(tr_shared("scheduled_schedule_weekly", &[("days", &days), ("time", time)]))
        }
        _ => None,
    }
}

/// O que a busca na conversa acha com o cartão fechado.
pub(super) fn visible_text(card: &TaskCard) -> String {
    [Some(card.name.as_str()), card.step.as_deref(), Some(card.title.as_str())].into_iter().flatten().collect::<Vec<_>>().join("\n")
}

/// A posição da caixa de detalhes que deixa `line` à vista.
fn offset_showing(line: Bounds<Pixels>, view: Bounds<Pixels>, mut offset: Point<Pixels>) -> Point<Pixels> {
    if line.bottom() > view.bottom() { offset.y -= line.bottom() - view.bottom(); } else if line.top() < view.top() { offset.y += view.top() - line.top(); }
    offset
}

impl Hangar {
    pub(super) fn render_task_card(&mut self, id: &str, card: &TaskCard, markdown: String, cx: &mut Context<Self>) -> Div {
        let key = format!("{id}#more");
        let open = self.expanded.contains(&key);
        let details = open.then(|| {
            let extensions = citation_extensions(id, cx.weak_entity());
            let view = self.text_view_with_extensions(id, id, markdown, extensions.clone(), cx);
            let (size, _) = scaled_metrics(true);
            let scroll = self.rich.get(id).map(|rich| rich.scroll.clone()).unwrap_or_default();
            let (found, pane) = (scroll.clone(), self.panes.conversation.entity_id());
            div().px(px(14.)).pb(px(14.)).child(div().id(SharedString::from(format!("task-card-text-{id}")))
                .w_full().max_h(px(DETAILS_MAX)).overflow_y_scroll().track_scroll(&scroll).rounded(px(8.)).bg(theme::inset()).px(px(12.)).py(px(10.))
                .text_size(px(size * 13. / 16.)).line_height(relative(1.5)).text_color(theme::muted())
                .child(chat_text(&view, cx).markdown_extensions(extensions).on_reveal(move |line, _, cx| {
                    found.set_offset(offset_showing(line, found.bounds(), found.offset()));
                    // O desenho ainda está em curso: o quadro que mostra a rolagem vem depois dele.
                    cx.defer(move |cx| cx.notify(pane));
                })))
        });
        let label = tr_shared(if open { "session_problem_hide_details" } else { "session_problem_show_details" }, &[]);
        let spoken = format!("{label}. {}", tr_shared("task_card_details_aria", &[("name", &card.name), ("title", &card.title)]));
        let toggle = Button::new(SharedString::from(format!("task-card-{id}"))).ghost().xsmall().flex_shrink_0()
            .aria_expanded(open).accessibility_label(spoken)
            .child(div().flex().items_center().gap(px(5.)).text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(theme::muted())
                .child(label)
                .child(chrome::small_icon(if open { IconName::ChevronUp } else { IconName::ChevronDown }, 14., theme::muted())))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(key.clone(), cx)));
        let origin = match &card.step {
            Some(step) => Some(div().min_w_0().h(px(20.)).px(px(8.)).flex().items_center().rounded_full().bg(theme::accent_dim())
                .text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(theme::accent_text()).child(div().min_w_0().truncate().child(step.clone()))),
            None => frequency(card).map(|text| div().min_w_0().truncate().text_size(px(12.5)).text_color(theme::muted()).child(text)),
        };
        let icon = if card.source == "webhook" { IconName::Link } else { IconName::Clock };
        div().w(relative(0.78)).flex().flex_col().rounded(px(18.)).bg(theme::user_bubble()).font_family(theme::ui_font())
            .child(div().min_h(px(HEAD)).px(px(14.)).py(px(9.)).flex().items_center().gap(px(12.))
                .child(div().size(px(32.)).flex_shrink_0().rounded(px(9.)).bg(theme::accent_dim()).flex().items_center().justify_center()
                    .child(chrome::small_icon(icon, 17., theme::accent_text())))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                    .child(div().min_w_0().flex().items_center().gap(px(9.))
                        .child(div().min_w_0().truncate().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(card.name.clone()))
                        .children(origin))
                    .child(conversation_text(div(), true).min_w_0().truncate().text_color(theme::text()).child(card.title.clone())))
                .child(div().flex_shrink_0().flex().items_center().gap(px(10.))
                    .when_some(stamp(Some(card.sent_at)), |el, at| el.child(div().text_size(px(12.5)).text_color(theme::faint()).child(at)))
                    .child(toggle)))
            .children(details)
    }
}

#[cfg(test)]
mod tests {
    use super::{TaskCard, frequency, offset_showing, visible_text};
    use crate::i18n::tr_shared;
    use serde_json::json;

    fn card(schedule: serde_json::Value) -> TaskCard {
        TaskCard { name: "Relatórios".into(), source: "schedule".into(), title: "Checagem.".into(), schedule: Some(schedule), ..Default::default() }
    }

    #[test]
    fn a_task_card_says_how_often_the_task_runs() {
        let interval = |minutes: u64| frequency(&card(json!({"kind": "interval", "minutes": minutes})));
        assert_eq!(interval(60), Some(tr_shared("task_card_every_hour", &[])));
        assert_eq!(interval(120), Some(tr_shared("task_card_every_hours", &[("hours", "2")])));
        assert_eq!(interval(90), Some(tr_shared("task_card_every_minutes", &[("minutes", "90")])));
        assert_eq!(frequency(&card(json!({"kind": "weekly", "time": "08:00", "weekdays": [0, 1, 2, 3, 4, 5, 6]}))), Some(tr_shared("task_card_every_day", &[("time", "08:00")])));
        let weekly = || frequency(&card(json!({"kind": "weekly", "time": "08:00", "weekdays": [1, 3]}))).unwrap();
        crate::i18n::english_in_this_thread(false);
        assert_eq!(weekly(), "seg, qua às 08:00");
        crate::i18n::english_in_this_thread(true);
        assert_eq!(weekly(), "Mon, Wed at 08:00");
        assert_eq!(frequency(&card(json!({"kind": "lunar"}))), None, "servidor mais novo não derruba o cartão");
        assert_eq!(frequency(&TaskCard { source: "webhook".into(), ..Default::default() }), Some(tr_shared("task_card_service", &[])));
        assert_eq!(frequency(&TaskCard { source: "email".into(), ..card(json!({"kind": "interval", "minutes": 60})) }), None, "origem de um servidor mais novo");
    }

    #[test]
    fn the_details_scroll_only_as_far_as_the_found_line() {
        use gpui::{Bounds, point, px, size};
        let bounds = |top: f32, height: f32| Bounds::new(point(px(0.), px(top)), size(px(300.), px(height)));
        let offset = |top: f32| offset_showing(bounds(top, 20.), bounds(100., 400.), point(px(0.), px(-50.))).y;
        assert_eq!(offset(880.), px(-450.), "abaixo da caixa");
        assert_eq!(offset(80.), px(-30.), "acima dela");
        assert_eq!(offset(300.), px(-50.), "já à vista");
    }

    #[test]
    fn the_closed_card_is_found_by_its_name_step_and_title() {
        let mut card = card(json!({"kind": "once", "at": "2026-12-29T18:00:00Z"}));
        card.step = Some("Fazer o vídeo".into());
        assert_eq!(visible_text(&card), "Relatórios\nFazer o vídeo\nChecagem.");
    }
}
