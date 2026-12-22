//! O topo da página, em duas linhas: o selo da memória, o estado com o próximo sonho (ou por que hoje não sonha) e as três
//! ações.
use super::*;
use super::dream::{Quiet, quiet_night};
use super::super::page_kit::{Look, live_status, press, toggle};
use super::super::scope_chip_fleet;
use chrono::{DateTime, Local, Timelike};
use gpui_kit::component::shimmer::ShimmerText;

impl Hangar {
    pub(super) fn render_memory_hero(&mut self, panel: Option<&Entity<Panel>>, dream: Option<&Entity<DreamPage>>, on: Option<bool>,
        window: &mut Window, cx: &mut Context<Self>) -> Div {
        let failed = panel.is_none_or(|p| p.read(cx).failure().is_some());
        let (dreaming, schedule, can_dream, organizing, nothing) = dream.map(|d| {
            let d = d.read(cx);
            (d.dreaming(), d.schedule(), d.ready() && d.has_projects(), d.organizing(), d.nothing_to_dream())
        }).unwrap_or((false, None, false, None, false));
        let lit = on == Some(true);
        let state = match on {
            Some(true) => tr_shared("memory_beta_on", &[]),
            Some(false) => tr_shared("memory_beta_off", &[]),
            None if failed => tr("memory_page_unknown"),
            None => tr("loading"),
        };
        let mut parts = vec![live_status(lit, state).into_any_element()];
        match on {
            Some(true) => {
                let machines = self.memory_machine_count();
                parts.push(div().child(if machines == 1 { tr("memory_page_machines_one") } else { tr("memory_page_machines").replace("{n}", &machines.to_string()) }).into_any_element());
                let next = if dreaming {
                    let text = match organizing {
                        Some((project, Some(n))) => tr("memory_page_dreaming_sessions").replace("{projeto}", &project).replace("{n}", &n.to_string()),
                        Some((project, None)) => tr("memory_page_dreaming_project").replace("{projeto}", &project),
                        None => tr("memory_page_dreaming"),
                    };
                    Some(ShimmerText::new(text).id("memory-page-dreaming").duration(Duration::from_millis(1400)).highlight_color(theme::text()).into_any_element())
                } else {
                    schedule.and_then(|(enabled, hour)| match quiet_night(enabled, nothing, dreaming) {
                        Some(Quiet::Off) => Some(tr("memory_page_no_auto_dream")),
                        Some(Quiet::NoProject) => Some(tr("memory_page_tonight_no_project")),
                        None => next_dream(&hour, Local::now()),
                    }).map(|text| div().child(text).into_any_element())
                };
                parts.extend(next);
            }
            Some(false) => {
                let total = self.settings_ui.memory_page.stats.ok().map(|s| s.notes.total);
                parts.push(div().child(match total {
                    Some(n) => tr("memory_page_kept").replace("{n}", &n.to_string()),
                    None => tr("memory_page_kept_unknown"),
                }).into_any_element());
                parts.push(div().child(tr("memory_page_off_agents")).into_any_element());
            }
            None => {}
        }
        let how = press("memory-page-how-open", Look::Ghost).child(tr("memory_page_how"))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_memory_how(cx)));
        let blocked = !lit || !can_dream;
        let dream_entity = dream.cloned();
        let run = press("memory-page-dream", if blocked || nothing || dreaming { Look::Plain } else { Look::Primary }).disabled(dreaming || blocked)
            .when((blocked || nothing) && !dreaming, |el| el.opacity(0.45))
            .when(dreaming, |el| el.text_color(theme::body_text())
                .child(chrome::Spinner::new("memory-page-dream-spin", IconName::LoaderCircle, px(12.), theme::text())))
            .child(tr(if dreaming { "memory_page_dreaming_button" } else { "memory_page_dream_now" }))
            .on_click(cx.listener(move |this, _, window, cx| {
                let Some(dream) = &dream_entity else { return };
                // O andamento, e o aviso com "Escolher projetos" quando não há o que sonhar, moram na aba Sonho.
                this.memory_show_tab(MemoryTab::Dream, cx);
                if dream.read(cx).nothing_to_dream() {
                    this.memory_page_toast(tr("memory_page_dream_needs_project"), cx);
                    return;
                }
                dream.update(cx, |dream, cx| dream.run_all(window, cx));
            }));
        let busy = panel.is_none_or(|p| p.read(cx).busy()) || on.is_none() || self.settings_ui.memory_page.switching.is_some();
        let weak = cx.entity().downgrade();
        let panel = panel.cloned();
        let master = toggle("memory-page-master".into(), lit, busy, tr("memory_page_master"), window, cx, move |next, window, cx| {
            let Some(panel) = panel.clone() else { return };
            let _ = weak.update(cx, |this, cx| this.switch_memory(next, &panel, window, cx));
        });
        let master = popup::anchor(div().child(master), crate::tour::anchors::PRIVATE_MEMORY);
        div().w_full().flex().flex_wrap().items_center().gap(px(14.))
            .child(Page::Memory.seal(40.))
            .child(div().flex_1().min_w(px(280.)).flex().flex_col()
                .child(div().flex().items_center().gap(px(10.))
                    .child(div().text_size(px(20.)).line_height(relative(1.25)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr_shared("dream_title", &[])))
                    .child(scope_chip_fleet()))
                .child(div().mt(px(2.)).flex().flex_wrap().items_center().gap_x(px(10.)).text_size(px(12.5)).text_color(theme::muted()).children(parts)))
            .child(div().flex_shrink_0().flex().items_center().gap(px(8.))
                .child(how).child(run)
                .child(div().mx(px(4.)).w(px(1.)).h(px(20.)).bg(theme::border_strong()))
                .child(master))
    }
}

/// "próximo sonho hoje às 03:00" ou, passado o horário, "amanhã"; "à 01:00", no singular, para uma hora. Hora inválida:
/// nada.
fn next_dream(hour: &str, now: DateTime<Local>) -> Option<String> {
    let (h, m) = hour.split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    if h > 23 || m > 59 || hour.len() != 5 { return None; }
    let today = h * 60 + m > now.hour() * 60 + now.minute();
    let key = match (today, h == 1) {
        (true, true) => "memory_page_next_dream_today_one",
        (true, false) => "memory_page_next_dream_today",
        (false, true) => "memory_page_next_dream_tomorrow_one",
        (false, false) => "memory_page_next_dream_tomorrow",
    };
    Some(tr_shared(key, &[("time", hour)]))
}

#[cfg(test)]
mod tests {
    use super::next_dream;
    use chrono::{Local, TimeZone};

    #[test]
    fn the_next_dream_says_today_or_tomorrow_and_the_singular_hour() {
        crate::i18n::english_in_this_thread(false);
        let now = Local.with_ymd_and_hms(2026, 12, 16, 0, 30, 0).unwrap();
        assert_eq!(next_dream("01:00", now).as_deref(), Some("próximo sonho hoje à 01:00"));
        assert_eq!(next_dream("00:10", now).as_deref(), Some("próximo sonho amanhã às 00:10"));
        assert_eq!(next_dream("03:00", now).as_deref(), Some("próximo sonho hoje às 03:00"));
        assert_eq!(next_dream("3:00", now), None);
        assert_eq!(next_dream("25:00", now), None);
    }
}
