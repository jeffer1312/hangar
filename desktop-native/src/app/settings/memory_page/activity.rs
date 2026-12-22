//! A Atividade recente, na aba Sonho: as linhas do `/api/memory/activity`, com "O que mudou" na rodada do
//! Sonho. Mostra as quatro mais novas; "Ver tudo" abre as que vieram.
use super::*;
use super::super::page_kit::{Day, Look, day_label, marked, press, s3, svg_icon};
use super::detail::provider_name;
use super::parts::{failed, panel, panel_head, quiet};
use api::{Activity, ActivityItem};
use chrono::{Local, TimeZone};

const ICON_MOON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12.8A9 9 0 1 1 11.2 3a7 7 0 0 0 9.8 9.8z"/></svg>"#;
const ICON_PEN: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 20h9"/><path d="M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4Z"/></svg>"#;
/// Quantas aparecem antes do "Ver tudo".
const FIRST: usize = 4;
/// Quantas a página pede.
const LIMIT: &str = "20";

/// A hora de hoje ("01:02") ou o dia ("ontem", "seg", "10/12").
fn moment(at: i64, now: chrono::DateTime<Local>) -> String {
    Local.timestamp_opt(at, 0).single().map(|at| day_label(at, now, Day::Clock)).unwrap_or_default()
}

/// A frase da linha, com o verbo entre `**`; a rodada do Sonho diz os projetos pelos nomes quando o Sonho os conhece.
fn sentence(item: &ActivityItem, names: &[String]) -> String {
    let agent = item.provider.as_deref().map(provider_name).unwrap_or_else(|| tr("memory_page_act_agent"));
    let title = item.title.clone().unwrap_or_default();
    let hits = item.hits.unwrap_or(0);
    let fill = |key: &str| tr(key).replace("{agente}", &agent).replace("{titulo}", &title).replace("{n}", &hits.to_string());
    match item.kind.as_str() {
        "dream" => match (item.projects, item.notes) {
            (Some(count), Some(notes)) => {
                let projects = if names.is_empty() { tr("memory_page_act_projects").replace("{n}", &count.to_string()) } else { names.join(", ") };
                tr("memory_page_act_dream_counts").replace("{projetos}", &projects).replace("{novas}", &notes.new.to_string())
                    .replace("{corrigidas}", &notes.changed.to_string())
            }
            _ => tr("memory_page_act_dream"),
        },
        "agent_save" => fill("memory_page_act_agent_save"),
        "agent_read" => fill("memory_page_act_agent_read"),
        "agent_search" if hits == 0 => fill("memory_page_act_agent_search_none"),
        "agent_search" => fill("memory_page_act_agent_search"),
        "agent_recall" if hits == 0 => fill("memory_page_act_agent_recall_none"),
        "agent_recall" => fill("memory_page_act_agent_recall"),
        "agent_forget" => fill("memory_page_act_agent_forget"),
        "owner_taught" => fill("memory_page_act_owner_taught"),
        "owner_imported" => match &item.project_label {
            Some(project) => fill("memory_page_act_owner_imported_in").replace("{projeto}", project),
            None => fill("memory_page_act_owner_imported"),
        },
        "owner_forgot" => fill("memory_page_act_owner_forgot"),
        _ => String::new(),
    }
}

/// Quem fez: o logo do agente, a lua do Sonho ou o lápis do dono.
fn who(item: &ActivityItem) -> Div {
    let glyph = |icon: &'static [u8]| svg_icon(icon, 11., theme::body_text()).into_any_element();
    let mark = match item.kind.as_str() {
        "dream" => glyph(ICON_MOON),
        kind if kind.starts_with("owner_") => glyph(ICON_PEN),
        _ => item.provider.as_deref().and_then(|p| chrome::provider_logo(p, 11., theme::provider(p).0))
            .map_or_else(|| glyph(super::places::ICON_USER), |logo| logo.into_any_element()),
    };
    div().size(px(20.)).flex_shrink_0().rounded(px(6.)).bg(s3()).flex().items_center().justify_center().child(mark)
}

impl Hangar {
    pub(super) fn load_memory_activity(&mut self, cx: &mut Context<Self>) {
        let connection = self.connection;
        let page = &mut self.settings_ui.memory_page;
        page.activity_for = Some(connection);
        let seq = page.activity.start();
        self.server_get(vec!["memory".into(), "activity".into()], vec![("limit".into(), LIMIT.into())], 15, cx, move |this, result, cx| {
            let result = result.map_err(|e| if e.status == Some(404) { tr("memory_page_stats_old") } else { Hangar::fetch_failure(&e) })
                .and_then(|value| serde_json::from_value::<Activity>(value).map_err(|_| tr("invalid_response")));
            this.settings_ui.memory_page.activity.finish(seq, result);
            cx.notify();
        });
    }

    pub(super) fn render_memory_activity(&mut self, dream: Option<&Entity<DreamPage>>, cx: &mut Context<Self>) -> Div {
        if self.settings_ui.memory_page.activity_for != Some(self.connection) && self.api.is_some() { self.load_memory_activity(cx); }
        let page = &self.settings_ui.memory_page;
        let all = page.activity_all;
        let activity = page.activity.ok();
        let total = activity.map_or(0, |a| a.items.iter().filter(|i| !sentence(i, &[]).is_empty()).count());
        let more = (total > FIRST).then(|| quiet("memory-activity-all", tr(if all { "memory_page_activity_less" } else { "memory_page_activity_all" }))
            .on_click(cx.listener(|this, _, _, cx| {
                let page = &mut this.settings_ui.memory_page;
                page.activity_all = !page.activity_all;
                cx.notify();
            })).into_any_element());
        let body = match &page.activity.value {
            None => div().text_size(px(13.)).text_color(theme::muted()).child(tr("loading")),
            Some(Err(error)) => failed(tr("memory_page_activity_failed").replace("{erro}", error), press("memory-activity-retry", Look::Plain)
                .disabled(page.activity.loading).on_click(cx.listener(|this, _, _, cx| this.load_memory_activity(cx)))),
            Some(Ok(activity)) => {
                let status = dream.and_then(|d| d.read(cx).status.clone());
                let now = Local::now();
                let strong = HighlightStyle { color: Some(theme::text()), font_weight: Some(FontWeight::MEDIUM), ..Default::default() };
                let items: Vec<Div> = activity.items.iter().filter_map(|item| {
                    let names: Vec<String> = match (&item.run_id, &status) {
                        (Some(run), Some(status)) => status.projects.iter().filter(|p| p.last_run_id.as_ref() == Some(run)).map(|p| p.name.clone()).collect(),
                        _ => Vec::new(),
                    };
                    let text = sentence(item, &names);
                    (!text.is_empty()).then(|| (item, text))
                }).take(if all { usize::MAX } else { FIRST }).map(|(item, text)| {
                    let dreamed = item.kind == "dream";
                    let (mut plain, ranges) = marked(&text, "**");
                    let mut styles: Vec<(std::ops::Range<usize>, HighlightStyle)> = ranges.into_iter().map(|r| (r, strong)).collect();
                    // "O que mudou" fica na mesma linha da frase, como no desenho.
                    let changes = item.run_id.clone().filter(|_| dreamed).zip(dream.cloned()).map(|(run, dream)| {
                        plain.push(' ');
                        let start = plain.len();
                        plain.push_str(&tr("memory_page_dream_changes"));
                        let range = start..plain.len();
                        styles.push((range.clone(), HighlightStyle { color: Some(theme::accent_text()), ..Default::default() }));
                        (range, run, dream)
                    });
                    let styled = StyledText::new(plain).with_highlights(styles);
                    let line: AnyElement = match changes {
                        Some((range, run, dream)) => InteractiveText::new(SharedString::from(format!("memory-activity-{run}")), styled)
                            .on_click(vec![range], move |_, window, cx| dream.update(cx, |d, cx| d.open_changes(run.clone(), None, window, cx)))
                            .into_any_element(),
                        None => styled.into_any_element(),
                    };
                    div().flex().items_start().gap(px(10.)).py(px(8.)).text_size(px(13.))
                        .child(who(item))
                        .child(div().flex_1().min_w_0().whitespace_normal().text_color(theme::body_text()).child(line))
                        .child(div().flex_shrink_0().text_size(px(12.)).text_color(theme::faint()).child(moment(item.at, now)))
                }).collect();
                let empty = items.is_empty();
                div()
                    .when(empty, |el| el.child(div().text_size(px(13.)).text_color(theme::faint()).whitespace_normal().child(tr("memory_page_activity_empty"))))
                    .children(items)
                    .when(activity.dream_unavailable, |el| el.child(div().mt(px(6.)).text_size(px(12.)).text_color(theme::faint()).whitespace_normal()
                        .child(tr("memory_page_activity_dreamer_off"))))
            }
        };
        panel().child(panel_head(tr("memory_page_activity_title"), None, more)).child(div().px(px(16.)).pb(px(12.)).child(body))
    }
}

#[cfg(test)]
mod tests {
    use super::{api::ActivityItem, sentence};
    use super::super::super::memory_dream::NoteCounts;

    fn item(kind: &str, title: Option<&str>, hits: Option<u64>, run_id: Option<&str>) -> ActivityItem {
        ActivityItem { at: 0, kind: kind.into(), provider: Some("claude".into()), project_label: None, title: title.map(Into::into), hits,
            run_id: run_id.map(Into::into), projects: None, notes: None }
    }

    #[test]
    fn each_kind_reads_as_the_mock_sentence() {
        crate::i18n::english_in_this_thread(false);
        assert_eq!(sentence(&item("agent_save", Some("Build pesado"), None, None), &[]), "**Claude guardou** “Build pesado”");
        assert_eq!(sentence(&item("agent_search", Some("token"), Some(2), None), &[]), "**Claude consultou** “token”, achou 2");
        let dream = ActivityItem { projects: Some(1), notes: Some(NoteCounts { new: 3, changed: 5, removed: 0 }), ..item("dream", None, None, Some("r")) };
        assert_eq!(sentence(&dream, &["hangar".into()]), "**Sonhou** · hangar: 3 novas, 5 corrigidas");
        // Servidor de antes manda a rodada sem os números.
        assert_eq!(sentence(&item("dream", None, None, Some("x")), &[]), "**Sonhou**");
        assert!(sentence(&item("unknown", None, None, None), &[]).is_empty());
    }
}
