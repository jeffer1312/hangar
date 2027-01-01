//! As abas da página: Notas, Sonho, Hábitos, Projetos, Gasto e Ajustes, com as contagens, e para qual delas vai cada link, novidade e
//! resultado da busca das configurações.
use super::*;
use super::super::page_kit::{thousands, usd};
use super::folders::split_outside;
use super::parts::line;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum MemoryTab { #[default] Notes, Dream, Habits, Projects, Spend, Settings }

impl MemoryTab {
    pub(super) const ALL: [MemoryTab; 6] = [MemoryTab::Notes, MemoryTab::Dream, MemoryTab::Habits, MemoryTab::Projects, MemoryTab::Spend, MemoryTab::Settings];

    fn label(self) -> String {
        tr(match self {
            MemoryTab::Notes => "memory_page_tab_notes",
            MemoryTab::Dream => "memory_page_tab_dream",
            MemoryTab::Habits => "habits_tab",
            MemoryTab::Projects => "memory_page_tab_projects",
            MemoryTab::Spend => "memory_page_tab_spend",
            MemoryTab::Settings => "memory_page_tab_settings",
        })
    }

    /// A aba onde mora o cartão que um link pede.
    pub(super) fn of_target(target: &str) -> Self {
        match target {
            TARGET_DREAM => MemoryTab::Dream,
            TARGET_EXPLORER => MemoryTab::Notes,
            TARGET_HABITS => MemoryTab::Habits,
            _ => MemoryTab::Settings,
        }
    }

    /// A aba de um resultado da busca das configurações; `None` = o ajuste fica no topo, visível em todas.
    pub(super) fn of_row(row: &str) -> Option<Self> {
        Some(match row {
            "memory_beta_title" | "memory_page_stats" | "memory_page_transfer_title" | "memory_page_files_title" => MemoryTab::Notes,
            "dream_enabled" | "dream_hour" | "dream_machine" | "dream_user_memory" | "dream_suggestions" => MemoryTab::Dream,
            "habits_title" => MemoryTab::Habits,
            "dream_projects" => MemoryTab::Projects,
            "dream_key" | "dream_project_cap" | "dream_month_cap" | "dream_month_spent" => MemoryTab::Spend,
            _ => return row_target(row).map(Self::of_target),
        })
    }
}

/// O cartão de um resultado da busca das configurações que tem cartão próprio para rolar até ele.
fn row_target(row: &str) -> Option<&'static str> {
    Some(match row {
        "memory_page_sum_title" => TARGET_SUMMARY,
        "memory_page_search_title" => TARGET_SEARCH,
        "memory_page_machines_title" => TARGET_SYNC,
        "habits_title" => TARGET_HABITS,
        _ => return None,
    })
}

impl Hangar {
    /// Troca de aba; a nova abre do topo.
    pub(super) fn memory_show_tab(&mut self, tab: MemoryTab, cx: &mut Context<Self>) {
        let page = &mut self.settings_ui.memory_page;
        page.jump = None;
        if page.tab != tab {
            (page.tab, page.scrolling) = (tab, None);
            // As posições medidas eram dos cartões da outra aba.
            page.targets.borrow_mut().clear();
            self.settings_ui.scroll.set_offset(point(px(0.), px(0.)));
        }
        cx.notify();
    }

    /// Leva ao cartão, trocando de aba quando ele mora em outra: aí a rolagem espera o primeiro desenho dela.
    pub(super) fn memory_go(&mut self, target: &'static str, cx: &mut Context<Self>) {
        let tab = MemoryTab::of_target(target);
        let page = &self.settings_ui.memory_page;
        if page.tab == tab && page.targets.borrow().contains_key(target) { self.memory_jump(target, cx); return; }
        self.memory_show_tab(tab, cx);
        self.settings_ui.memory_page.jump = Some(target);
    }

    /// O resultado escolhido na busca das configurações abre a aba do ajuste.
    pub(in crate::app::settings) fn memory_search_result(&mut self, row: &str, cx: &mut Context<Self>) {
        if row == "memory_page_how" { self.show_memory_how(cx); return; }
        match (row_target(row), MemoryTab::of_row(row)) {
            (Some(target), _) => self.memory_go(target, cx),
            (None, Some(tab)) => self.memory_show_tab(tab, cx),
            (None, None) => {}
        }
    }

    /// O cartão pedido de outra aba: rola até ele quando ela já foi desenhada; ainda carregando, espera o próximo desenho.
    pub(super) fn settle_memory_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_ui.memory_page.jump.is_none() { return; }
        let owner = cx.entity().downgrade();
        window.on_next_frame(move |_, cx| {
            let _ = owner.update(cx, |this, cx| {
                let page = &mut this.settings_ui.memory_page;
                let Some(target) = page.jump else { return };
                if !page.targets.borrow().contains_key(target) { return; }
                page.jump = None;
                this.memory_jump(target, cx);
            });
        });
    }

    fn memory_tab_count(&self, tab: MemoryTab, dream: Option<&Entity<DreamPage>>, cx: &App) -> Option<String> {
        let page = &self.settings_ui.memory_page;
        let status = dream.and_then(|d| d.read(cx).status.as_ref());
        match tab {
            MemoryTab::Notes => page.stats.ok().map(|s| thousands(s.notes.total)),
            MemoryTab::Projects => status.map(|s| {
                let main = split_outside(&s.projects).0;
                tr("memory_page_tab_projects_count").replace("{on}", &main.iter().filter(|p| p.enabled).count().to_string())
                    .replace("{total}", &main.len().to_string())
            }),
            MemoryTab::Spend => status.map(|s| usd(s.month.key_usd)),
            MemoryTab::Habits => page.habits.view.ok().and_then(|h| h.tab_count()),
            MemoryTab::Dream | MemoryTab::Settings => None,
        }
    }

    pub(super) fn render_memory_tabs(&self, dream: Option<&Entity<DreamPage>>, cx: &mut Context<Self>) -> Div {
        let current = self.settings_ui.memory_page.tab;
        let tabs = MemoryTab::ALL.map(|tab| {
            let on = tab == current;
            let label = tab.label();
            let count = self.memory_tab_count(tab, dream, cx);
            let spoken = match &count { Some(count) => format!("{label}, {count}"), None => label.clone() };
            let button = Button::new(SharedString::from(format!("memory-tab-{tab:?}")))
                .role(Role::Tab).aria_selected(on).accessibility_label(spoken)
                .custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(if on { theme::text() } else { theme::muted() })
                    .hover(theme::hover()).active(theme::hover()))
                .h(px(38.)).px(px(12.)).rounded(px(8.))
                .child(div().flex().items_baseline().gap(px(8.)).text_size(px(13.5)).font_weight(FontWeight::MEDIUM).whitespace_nowrap()
                    .child(label)
                    .children(count.map(|c| div().text_size(px(12.)).font_weight(FontWeight::NORMAL).text_color(theme::faint()).child(c))))
                .on_click(cx.listener(move |this, _, _, cx| this.memory_show_tab(tab, cx)));
            div().relative().flex_shrink_0().child(button)
                .when(on, |el| el.child(div().absolute().left(px(12.)).right(px(12.)).bottom(px(-1.)).h(px(2.)).rounded_full().bg(theme::text())))
        });
        div().w_full().border_b_1().border_color(line())
            .child(div().id("memory-tabs").role(Role::TabList).aria_label(tr_shared("dream_title", &[])).flex().flex_wrap().items_center().gap(px(4.)).children(tabs))
    }
}

#[cfg(test)]
mod tests {
    use super::super::{TARGET_DREAM, TARGET_EXPLORER, TARGET_SEARCH, TARGET_SUMMARY, TARGET_SYNC, news_place};
    use super::MemoryTab;
    use crate::tour::anchors::{MEMORY_EACH_MESSAGE, MEMORY_FIRST_PROMPT, MEMORY_SEMANTIC, MEMORY_SYNC, MEMORY_TEAM, PRIVATE_MEMORY};

    #[test]
    fn notes_come_first_and_open_first() {
        assert_eq!(MemoryTab::default(), MemoryTab::Notes);
        assert_eq!(MemoryTab::ALL, [MemoryTab::Notes, MemoryTab::Dream, MemoryTab::Habits, MemoryTab::Projects, MemoryTab::Spend, MemoryTab::Settings]);
    }

    #[test]
    fn each_link_opens_the_tab_of_its_card() {
        assert_eq!([TARGET_SUMMARY, TARGET_DREAM, TARGET_SEARCH, TARGET_SYNC, TARGET_EXPLORER].map(MemoryTab::of_target),
            [MemoryTab::Settings, MemoryTab::Dream, MemoryTab::Settings, MemoryTab::Settings, MemoryTab::Notes]);
    }

    #[test]
    fn each_news_anchor_lands_on_its_tab() {
        let tab = |anchor: &str| news_place(anchor).map(|target| target.map(MemoryTab::of_target));
        assert_eq!(tab(MEMORY_SEMANTIC), Some(Some(MemoryTab::Settings)));
        assert_eq!(tab(MEMORY_FIRST_PROMPT), Some(Some(MemoryTab::Settings)));
        assert_eq!(tab(MEMORY_EACH_MESSAGE), Some(Some(MemoryTab::Settings)));
        assert_eq!(tab(MEMORY_SYNC), Some(Some(MemoryTab::Settings)));
        assert_eq!(tab(MEMORY_TEAM), Some(Some(MemoryTab::Notes)));
        // O interruptor do topo aparece em todas as abas.
        assert_eq!(tab(PRIVATE_MEMORY), Some(None));
        assert_eq!(tab("another-page"), None);
    }

    #[test]
    fn every_search_row_of_the_page_knows_where_it_went() {
        let (_, rows) = super::super::super::PAGE_ROWS.iter().find(|(page, _)| *page == super::Page::Memory).expect("Memória na busca");
        let on_top = ["memory_page_master", "memory_page_how"];
        for (row, _) in rows.iter() {
            assert_eq!(MemoryTab::of_row(row).is_none(), on_top.contains(row), "{row}");
        }
        assert_eq!(MemoryTab::of_row("dream_key"), Some(MemoryTab::Spend));
        assert_eq!(MemoryTab::of_row("dream_projects"), Some(MemoryTab::Projects));
    }
}
