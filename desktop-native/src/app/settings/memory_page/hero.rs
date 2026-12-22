//! O topo da página: o selo da memória, o estado numa linha, a frase de propósito e as três ações.
use super::*;
use super::super::page_kit::{Look, head_meta, live_status, page_head_with_badge, press, toggle};
use super::super::scope_chip_fleet;
use chrono::{DateTime, Local, Timelike};
use gpui_kit::component::shimmer::ShimmerText;

impl Hangar {
    pub(super) fn render_memory_hero(&mut self, panel: Option<&Entity<Panel>>, dream: Option<&Entity<DreamPage>>, on: Option<bool>,
        window: &mut Window, cx: &mut Context<Self>) -> Div {
        let failed = panel.is_none_or(|p| p.read(cx).failure().is_some());
        let (dreaming, schedule, can_dream, organizing) = dream.map(|d| {
            let d = d.read(cx);
            (d.dreaming(), d.schedule(), d.ready() && d.has_projects(), d.organizing())
        }).unwrap_or((false, None, false, None));
        let lit = on == Some(true);
        let mark = Page::Memory.seal(HERO_SEAL);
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
                    match schedule {
                        Some((true, hour)) => next_dream(&hour, Local::now()).map(|text| div().child(text).into_any_element()),
                        Some((false, _)) => Some(div().child(tr("memory_page_no_auto_dream")).into_any_element()),
                        None => None,
                    }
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
        let tagline = div().mt(px(6.)).text_size(px(13.)).text_color(theme::body_text()).whitespace_normal().child(tr("memory_page_tagline"));
        let how = press("memory-page-how-open", Look::Ghost).child(tr("memory_page_how"))
            .on_click(cx.listener(|this, _, _, cx| this.show_memory_how(cx)));
        let blocked = !lit || !can_dream;
        let dream_entity = dream.cloned();
        let run = press("memory-page-dream", Look::Ghost).disabled(dreaming || blocked)
            .when(blocked && !dreaming, |el| el.opacity(0.45))
            .when(dreaming, |el| el.text_color(theme::body_text())
                .child(chrome::Spinner::new("memory-page-dream-spin", IconName::LoaderCircle, px(12.), theme::text())))
            .child(tr(if dreaming { "memory_page_dreaming_button" } else { "memory_page_dream_now" }))
            .on_click(cx.listener(move |this, _, window, cx| {
                let Some(dream) = &dream_entity else { return };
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
        page_head_with_badge(mark, tr_shared("dream_title", &[]), Some(scope_chip_fleet().into_any_element()),
            vec![head_meta(parts).into_any_element(), tagline.into_any_element()],
            vec![how.into_any_element(), run.into_any_element(), master.into_any_element()])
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
