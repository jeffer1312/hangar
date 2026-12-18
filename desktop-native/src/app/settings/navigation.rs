use super::*;

const PROJECTS: (&str, &[Page]) = ("settings_group_projects", &[Page::Sessions, Page::Placement, Page::Worktrees, Page::Attachments]);
const AGENTS: (&str, &[Page]) = ("settings_group_agents", &[Page::Assistant, Page::Memory, Page::Harnesses, Page::Scheduled, Page::Orchestration, Page::Windows, Page::Jev, Page::Bench]);
const GROUPS: &[(&str, &[Page])] = &[
    ("settings_group_preferences", &[Page::General, Page::Appearance, Page::Notifications, Page::Shortcuts, Page::Voice]),
    PROJECTS,
    AGENTS,
    ("settings_group_accounts", &[Page::Accounts, Page::LimitSwitch, Page::ApiKeys, Page::Vault]),
    ("settings_group_integrations", &[Page::Integrations, Page::WhatsApp, Page::Webhooks, Page::Plugins, Page::ResourceCatalog]),
    ("settings_group_machines", &[Page::Servers, Page::Connect, Page::Devices, Page::Sync, Page::SharedConfig, Page::Guests, Page::Company]),
    ("settings_group_system", &[Page::Status, Page::Diary, Page::Updates, Page::Beta, Page::Advanced, Page::Manual]),
];

#[derive(Default)]
pub(super) struct Navigation {
    expanded: HashSet<&'static str>,
    pub(super) scroll: ScrollHandle,
    reveal: Option<Page>,
}

impl Hangar {
    pub(in crate::app) fn show_settings_groups(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(Page::Appearance, window, cx);
        // O balão aponta o título Preferências, acima da página selecionada.
        let nav = &mut self.settings_ui.navigation;
        nav.reveal = None;
        nav.scroll.scroll_to_top_of_item(0);
    }
}

impl Navigation {
    pub(super) fn select(&mut self, page: Page) {
        if let Some(&(key, _)) = GROUPS.iter().find(|(_, pages)| pages.contains(&page)) {
            self.expanded.insert(key);
        }
        self.reveal = Some(page);
    }

    fn toggle(&mut self, key: &'static str, open: bool) {
        if open {
            self.expanded.insert(key);
            // Se o título estiver no fim da janela, deixe a primeira opção à vista.
            self.reveal = GROUPS.iter().find(|(id, _)| *id == key).and_then(|(_, pages)| pages.first()).copied();
        } else {
            self.expanded.remove(key);
        }
    }

    pub(super) fn rows(&mut self, page: Page, guides: bool) -> Vec<Row> {
        let mut rows = Vec::new();
        for &(key, pages) in GROUPS {
            let visible = pages.iter().copied().filter(|page| guides || !matches!(page, Page::Updates | Page::Manual));
            let open = self.expanded.contains(key);
            rows.push(Row::Group { key, open, count: visible.clone().count(), active: pages.contains(&page) });
            if open { rows.extend(visible.map(Row::Page)); }
        }
        if let Some(target) = self.reveal.take() && let Some(index) = rows.iter().position(|row| matches!(row, Row::Page(p) if *p == target)) {
            self.scroll.scroll_to_item(index);
        }
        rows
    }
}

pub(super) enum Row {
    Group { key: &'static str, open: bool, count: usize, active: bool },
    Page(Page),
}

pub(super) fn heading(key: &'static str, open: bool, count: usize, active: bool, dot: Option<Hsla>, window: &mut Window, cx: &mut Context<Hangar>) -> Div {
    let focus = window.use_keyed_state(SharedString::from(format!("{key}-focus")), cx, |_, cx| cx.focus_handle().tab_stop(true)).read(cx).clone();
    let weak = cx.entity().downgrade();
    let button = AccordionTrigger::new(key).open(open).track_focus(&focus).aria_label(tr(key))
        .flex().items_center().w_full().rounded(px(6.)).cursor_pointer()
        .border_1().border_color(transparent_black()).focus_visible(|el| el.border_color(theme::accent_focus()))
        .when(active && !open, |el| el.bg(theme::accent_dim()))
        .hover(|el| el.bg(theme::hover()))
        .on_change(move |expanded, _, _, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.settings_ui.navigation.toggle(key, expanded);
                cx.notify();
            });
        })
        .child(group_label(key, open, count, dot));
    div().flex_shrink_0().when(key == "settings_group_preferences", |el| popup::anchor(el, crate::tour::anchors::SETTINGS_GROUPS)).child(button)
}

fn group_label(key: &str, open: bool, count: usize, dot: Option<Hsla>) -> Div {
    div().w_full().flex().items_center().gap(px(6.)).px(px(6.)).min_h(px(34.))
        .child(chrome::small_icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 14., theme::muted()))
        .child(div().flex_1().min_w_0().text_size(px(13.)).text_color(theme::text()).font_weight(FontWeight::SEMIBOLD).child(tr(key)))
        .when_some(dot, |el, color| el.child(div().size(px(7.)).rounded_full().bg(color)))
        .child(div().text_xs().text_color(theme::muted()).child(count.to_string()))
}

pub(super) fn page_label(page: Page) -> Div {
    div().w_full().flex().items_center().gap(px(9.))
        .child(page.icon().render(LIST_GLYPH, page.area().list_color()))
        .child(div().flex_1().min_w_0().whitespace_normal().text_size(px(13.5)).child(page.title()))
}

pub(crate) fn settings_groups_preview(open: bool) -> Div {
    let (key, pages) = PROJECTS;
    div().flex().flex_col().text_color(theme::muted())
        .child(group_label(key, open, pages.len(), None))
        .when(open, |el| el.children(pages.iter().map(|&page| page_label(page).min_h(px(32.)).pl(px(26.)))))
        .child(group_label(AGENTS.0, false, AGENTS.1.len(), None))
}

#[cfg(test)]
mod tests {
    use super::{GROUPS, Navigation, Page, Row};

    #[test]
    fn navigation_matches_the_shared_groups_and_keeps_about_separate() {
        let table: serde_json::Value = serde_json::from_str(include_str!("../../../../packages/core/src/settings-pages.json")).unwrap();
        let mut seen = std::collections::HashSet::from([Page::About.key()]);
        for &(key, pages) in GROUPS {
            let expected = table["groups"][key.trim_start_matches("settings_group_")].as_array().unwrap().iter()
                .map(|id| id.as_str().unwrap()).filter(|&id| id != "orchestration_history").collect::<Vec<_>>();
            assert_eq!(pages.iter().map(|p| p.key()).collect::<Vec<_>>(), expected);
            for page in pages { assert!(seen.insert(page.key()), "{}", page.key()); }
        }
        assert_eq!(seen, Page::sections().map(Page::key).collect());
    }

    #[test]
    fn opening_a_destination_reveals_it_without_closing_other_groups_or_exposing_hidden_guides() {
        let mut nav = Navigation::default();
        nav.select(Page::Memory);
        nav.toggle("settings_group_system", true);
        assert_eq!(nav.reveal, Some(Page::Status));
        nav.toggle("settings_group_system", false);
        assert!(!nav.rows(Page::Memory, true).iter().any(|r| matches!(r, Row::Page(Page::Status))));
        nav.select(Page::Status);
        let visible = nav.rows(Page::Status, false);
        assert!(visible.iter().any(|r| matches!(r, Row::Page(Page::Memory))));
        assert!(visible.iter().any(|r| matches!(r, Row::Page(Page::Status))));
        assert!(!visible.iter().any(|r| matches!(r, Row::Page(Page::Updates | Page::Manual | Page::About))));
    }
}
