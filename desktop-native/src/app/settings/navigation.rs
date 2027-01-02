use super::*;

const PROJECTS: (&str, &[Page]) = ("settings_group_projects", &[Page::ProjectFolders, Page::Sessions, Page::Placement, Page::Worktrees, Page::Attachments]);
const AGENTS: (&str, &[Page]) = ("settings_group_agents", &[Page::Assistant, Page::Memory, Page::Harnesses, Page::Scheduled, Page::Orchestration, Page::Windows, Page::Jev, Page::Bench]);
const GROUPS: &[(&str, &[Page])] = &[
    ("settings_group_preferences", &[Page::General, Page::Appearance, Page::Notifications, Page::Shortcuts, Page::Voice]),
    PROJECTS,
    AGENTS,
    ("settings_group_accounts", &[Page::Accounts, Page::LimitSwitch, Page::ApiKeys, Page::Vault]),
    ("settings_group_integrations", &[Page::Integrations, Page::OutsideApps, Page::WhatsApp, Page::Webhooks, Page::Plugins, Page::ResourceCatalog]),
    ("settings_group_machines", &[Page::Servers, Page::HeavyCommands, Page::Connect, Page::Devices, Page::Guests, Page::Company]),
    ("settings_group_system", &[Page::Status, Page::Diary, Page::Updates, Page::Beta, Page::Advanced, Page::Manual]),
];

/// Altura estimada do cabeçalho e do rodapé fixos da barra lateral, fora da área rolável.
const NAV_CHROME_RESERVE: f32 = 200.;
const GROUP_HEADER_HEIGHT: f32 = 38.;
const GROUP_DRAWER_CHROME: f32 = 14.;
const PAGE_ROW_HEIGHT: f32 = 32.;
const SCOPE_LABEL_HEIGHT: f32 = 24.;
const SECTION_DIVIDER_HEIGHT: f32 = 15.;
const GROUP_SEAL_SIZE: f32 = 24.;
pub(super) const ITEM_INSET: f32 = 30.;

/// O traço liga os filhos ao centro do selo sem tirar a área de clique da linha.
fn tree_row(row: Div, last: bool) -> Div {
    row.relative()
        .child(div().absolute().left(px(16.)).top_0().bottom(relative(if last { 0.5 } else { 0. })).w(px(1.)).bg(theme::border_strong()))
        .child(div().absolute().left(px(16.)).top(relative(0.5)).h(px(1.)).w(px(8.)).bg(theme::border_strong()))
}

/// Página representativa que fornece o selo oficial e a cor de cada grupo na barra lateral.
pub(super) fn group_seal_page(key: &str) -> Page {
    match key {
        "settings_group_preferences" => Page::Appearance,
        "settings_group_projects" => Page::Sessions,
        "settings_group_agents" => Page::Assistant,
        "settings_group_accounts" => Page::Accounts,
        "settings_group_integrations" => Page::Integrations,
        "settings_group_machines" => Page::Servers,
        _ => Page::Advanced,
    }
}

/// Páginas que dependem do servidor: Atualizações e Manual (`guides`) e a Bancada, só onde ela já tem uso.
#[derive(Clone, Copy, Debug)]
pub(super) struct Shown { pub(super) guides: bool, pub(super) bench: bool }

impl Shown {
    pub(super) fn keeps(self, page: Page) -> bool {
        (self.guides || !matches!(page, Page::Updates | Page::Manual)) && (self.bench || page != Page::Bench)
    }
}

/// A peça do tour presa à linha da página na barra lateral: linha escondida, dica sem peça.
pub(super) fn nav_anchor(page: Page) -> Option<&'static str> {
    use crate::tour::anchors;
    Some(match page {
        Page::ProjectFolders => anchors::PROJECT_FOLDERS,
        Page::Scheduled => anchors::SCHEDULED_TASKS,
        Page::ResourceCatalog => anchors::RESOURCE_CATALOG,
        Page::LimitSwitch => anchors::LIMIT_SWITCH,
        Page::ApiKeys => anchors::API_KEYS,
        Page::HeavyCommands => anchors::HEAVY_COMMANDS,
        Page::Company => anchors::COMPANY,
        Page::Webhooks => anchors::WEBHOOKS,
        Page::OutsideApps => anchors::OUTSIDE_APPS,
        Page::Bench => anchors::BENCH,
        _ => return None,
    })
}

#[derive(Default)]
pub(super) struct Navigation {
    /// Grupos abertos em ordem de abertura: o mais antigo fica na frente e fecha primeiro se faltar altura.
    expanded: Vec<&'static str>,
    pub(super) scroll: ScrollHandle,
    /// Página que deve ficar visível dentro da lista rolável após abrir ou selecionar; limpa depois de ajustar a rolagem.
    pub(super) reveal: Rc<Cell<Option<Page>>>,
}

impl Hangar {
    pub(in crate::app) fn show_settings_groups(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(Page::Appearance, window, cx);
        // O balão aponta o título Preferências, acima da página selecionada.
        let nav = &mut self.settings_ui.navigation;
        nav.reveal.set(None);
        nav.scroll.scroll_to_top_of_item(0);
    }
}

impl Navigation {
    pub(super) fn select(&mut self, page: Page) {
        if let Some(&(key, _)) = GROUPS.iter().find(|(_, pages)| pages.contains(&page)) {
            self.mark_open(key);
            self.reveal.set(Some(page));
        } else {
            self.reveal.set(None);
        }
    }

    fn mark_open(&mut self, key: &'static str) {
        self.expanded.retain(|&existing| existing != key);
        self.expanded.push(key);
    }

    fn toggle(&mut self, key: &'static str, open: bool) {
        if open {
            self.mark_open(key);
            // Se o grupo estiver no fim da janela, deixa o conteúdo aberto à vista.
            self.reveal.set(GROUPS.iter().find(|(id, _)| *id == key).and_then(|(_, pages)| pages.first()).copied());
        } else {
            self.expanded.retain(|&existing| existing != key);
        }
    }

    /// Fecha os grupos abertos mais antigos quando a lista ultrapassa a altura útil da barra lateral,
    /// mantendo sempre o grupo aberto mais recentemente.
    pub(super) fn trim_to_height(&mut self, viewport_height: f32, shown: Shown) {
        if viewport_height <= 0. { return; }
        let budget = (viewport_height - NAV_CHROME_RESERVE).max(0.);
        while self.expanded.len() > 1 && self.estimated_height(shown) > budget {
            self.expanded.remove(0);
        }
    }

    fn estimated_height(&self, shown: Shown) -> f32 {
        let mut total = GROUPS.len() as f32 * GROUP_HEADER_HEIGHT + SECTION_DIVIDER_HEIGHT;
        for &(key, pages) in GROUPS {
            if !self.expanded.contains(&key) { continue; }
            let visible: Vec<Page> = pages.iter().copied().filter(|p| shown.keeps(*p)).collect();
            let mixed = visible.iter().any(|p| p.scope() != PageScope::Server) && visible.iter().any(|p| p.scope() == PageScope::Server);
            total += GROUP_DRAWER_CHROME + visible.len() as f32 * PAGE_ROW_HEIGHT;
            if mixed { total += 2. * SCOPE_LABEL_HEIGHT; }
        }
        total
    }

    pub(super) fn blocks(&mut self, page: Page, shown: Shown, viewport_height: f32) -> Vec<GroupBlock> {
        self.trim_to_height(viewport_height, shown);
        let mut out = Vec::with_capacity(GROUPS.len());
        let reveal_target = self.reveal.get();
        let mut reveal_visible = false;
        for &(key, pages) in GROUPS {
            let visible: Vec<Page> = pages.iter().copied().filter(|p| shown.keeps(*p)).collect();
            let open = self.expanded.contains(&key);
            let active = visible.contains(&page);
            if open && reveal_target.is_some_and(|target| visible.contains(&target)) {
                reveal_visible = true;
            }
            out.push(GroupBlock { key, open, active, pages: visible });
        }
        if reveal_target.is_some() && !reveal_visible {
            self.reveal.set(None);
        }
        out
    }
}

/// Calcula o deslocamento mínimo para manter a linha selecionada visível dentro da barra lateral.
pub(super) fn reveal_offset_y(offset_y: f32, max_y: f32, area_top: f32, area_bottom: f32, item_top: f32, item_bottom: f32, margin: f32) -> f32 {
    let top_limit = area_top + margin;
    let bottom_limit = area_bottom - margin;
    let next = if item_top < top_limit {
        offset_y + (top_limit - item_top)
    } else if item_bottom > bottom_limit {
        offset_y - (item_bottom - bottom_limit)
    } else {
        offset_y
    };
    next.clamp(-max_y.max(0.), 0.)
}

/// Ajusta a rolagem da barra lateral até a página selecionada dentro da gaveta, sem voltar ao topo do grupo.
pub(super) fn reveal_nav_item(scroll: ScrollHandle, target: Rc<Cell<Option<Page>>>, page: Page) -> impl IntoElement {
    canvas(move |bounds, window, _| {
        if target.get() != Some(page) { return; }
        let area = scroll.bounds();
        if area.size.height <= px(0.) {
            target.set(None);
            return;
        }
        let (offset, max) = (scroll.offset(), scroll.max_offset());
        let y = px(reveal_offset_y(
            f32::from(offset.y), f32::from(max.y),
            f32::from(area.top()), f32::from(area.bottom()),
            f32::from(bounds.top()), f32::from(bounds.bottom()),
            8.,
        ));
        target.set(None);
        if y != offset.y {
            scroll.set_offset(point(offset.x, y));
            // Durante o prepaint `window.refresh()` é ignorado; agenda o redesenho no próximo quadro.
            window.on_next_frame(|window, _| window.refresh());
        }
    }, |_, _, _, _| {}).absolute().inset_0()
}

pub(super) struct GroupBlock {
    pub(super) key: &'static str,
    pub(super) open: bool,
    pub(super) active: bool,
    pub(super) pages: Vec<Page>,
}

/// Rótulo suave de escopo dentro de um grupo misto ("Neste computador", "Em todas as máquinas" ou "Em <servidor>").
pub(super) fn scope_subheading(scope: PageScope, server_dot: Option<Hsla>, server_label: &str, spaced: bool) -> Div {
    let mut row = div().flex().items_center().gap(px(10.)).pl(px(ITEM_INSET)).pr(px(8.)).pt(px(if spaced { 10. } else { 5. })).pb(px(3.))
        .text_size(px(11.5)).font_weight(FontWeight::MEDIUM).text_color(theme::faint());
    let slot = div().w(px(LIST_GLYPH)).flex_shrink_0().flex().justify_center();
    match scope {
        PageScope::App => row = row.child(slot.child(chrome::small_icon(IconName::Monitor, 11., theme::faint()))).child(tr("settings_desktop_scope_app")),
        PageScope::Fleet => row = row.child(slot.child(chrome::small_icon(IconName::Globe, 11., theme::faint()))).child(tr("settings_desktop_scope_fleet")),
        PageScope::Server => {
            row = row.child(slot.when_some(server_dot, |el, color| el.child(div().size(px(6.)).rounded_full().bg(color))));
            if server_label.is_empty() {
                row = row.child(tr("settings_group_server"));
            } else {
                row = row
                    .gap(px(5.)).child(div().ml(px(5.)).child(tr("settings_desktop_scope_in")))
                    .child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).text_color(theme::muted()).child(server_label.to_owned()));
            }
        }
    }
    row
}

/// Bloco de um grupo na barra lateral: fechado é uma linha com selo oficial; aberto vira uma gaveta suave que envolve pai e filhos.
#[allow(clippy::too_many_arguments)]
pub(super) fn group_container(
    block: &GroupBlock,
    dot: Option<Hsla>,
    server_dot: Option<Hsla>,
    server_label: &str,
    render_item: impl Fn(Page, &mut Context<Hangar>) -> Div,
    window: &mut Window,
    cx: &mut Context<Hangar>,
) -> Div {
    let key = block.key;
    let open = block.open;
    let active = block.active;
    let seal_page = group_seal_page(key);
    let focus = window.use_keyed_state(SharedString::from(format!("{key}-focus")), cx, |_, cx| cx.focus_handle().tab_stop(true)).read(cx).clone();
    let weak = cx.entity().downgrade();
    let trigger = AccordionTrigger::new(key).open(open).track_focus(&focus).aria_label(tr(key))
        .flex().items_center().w_full().rounded(px(8.)).cursor_pointer()
        .border_1().border_color(transparent_black()).focus_visible(|el| el.border_color(theme::accent_focus()))
        .when(!open, |el| el.hover(|s| s.bg(theme::hover())))
        .on_change(move |expanded, _, _, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.settings_ui.navigation.toggle(key, expanded);
                cx.notify();
            });
        })
        .child(group_label(key, seal_page, open, active, dot));
    let anchored = div().flex_shrink_0()
        .when(key == "settings_group_preferences", |el| popup::anchor(el, crate::tour::anchors::SETTINGS_GROUPS))
        .child(trigger);

    let mut box_el = div().flex_shrink_0().flex().flex_col().rounded(px(11.))
        .border_1().border_color(if open { theme::settings_card_border() } else { transparent_black() })
        .when(open, |el| el.bg(theme::settings_section_head_bg()).p(px(4.)).mt(px(3.)).mb(px(5.)))
        .when(!open && active, |el| el.bg(theme::hover()))
        .child(anchored);

    if open {
        let non_server: Vec<Page> = block.pages.iter().copied().filter(|p| p.scope() != PageScope::Server).collect();
        let only_server: Vec<Page> = block.pages.iter().copied().filter(|p| p.scope() == PageScope::Server).collect();
        let mixed = !non_server.is_empty() && !only_server.is_empty();
        let mut items = div().flex().flex_col().pt(px(3.));
        let item = |page, last, cx: &mut Context<Hangar>| tree_row(render_item(page, cx).min_h(px(PAGE_ROW_HEIGHT)), last);
        if mixed {
            // O bloco da primeira página do grupo vem na frente, senão ela apareceria no meio.
            let server_first = block.pages[0].scope() == PageScope::Server;
            let mut parts = [(non_server[0].scope(), non_server), (PageScope::Server, only_server)];
            if server_first { parts.reverse(); }
            for (n, (scope, pages)) in parts.into_iter().enumerate() {
                let last = pages.len() - 1;
                items = items
                    .child(tree_row(scope_subheading(scope, server_dot.filter(|_| scope == PageScope::Server), server_label, n > 0), false))
                    .children(pages.into_iter().enumerate().map(|(i, page)| item(page, n == 1 && i == last, cx)));
            }
        } else {
            items = items.children(block.pages.iter().enumerate().map(|(i, &page)| item(page, i + 1 == block.pages.len(), cx)));
        }
        box_el = box_el.child(items);
    }

    box_el
}

fn group_label(key: &str, seal_page: Page, open: bool, active: bool, dot: Option<Hsla>) -> Div {
    let pip = dot.or_else(|| (!open && active).then(|| seal_page.area().list_color()));
    div().w_full().flex().items_center().gap(px(8.)).px(px(if open { 4. } else { 8. })).min_h(px(if open { 34. } else { 36. }))
        .child(seal_page.seal(GROUP_SEAL_SIZE))
        .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).text_color(theme::text()).font_weight(FontWeight::SEMIBOLD).child(tr(key)))
        .when_some(pip, |el, color| el.child(div().size(px(6.)).flex_shrink_0().rounded_full().bg(color)))
        .child(chrome::small_icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 13., if open { theme::muted() } else { theme::faint() }))
}

/// Rótulo de uma página na barra lateral: ícone calmo quando inativo e na cor oficial da área quando ativo.
pub(super) fn page_label(page: Page, active: bool) -> Div {
    let color = if active { page.area().list_color() } else { theme::faint() };
    div().w_full().flex().items_center().gap(px(10.))
        .child(page.icon().render(LIST_GLYPH, color))
        .child(div().flex_1().min_w_0().whitespace_normal().text_size(px(13.)).child(page.title()))
}

pub(crate) fn settings_groups_preview(open: bool) -> Div {
    let (key, pages) = PROJECTS;
    let first = pages.first().copied();
    let mut card = div().flex().flex_col().rounded(px(10.))
        .border_1().border_color(if open { theme::settings_card_border() } else { transparent_black() })
        .when(open, |el| el.bg(theme::settings_section_head_bg()).p(px(4.)))
        .child(group_label(key, group_seal_page(key), open, false, None));
    if open {
        card = card.child(div().flex().flex_col().gap(px(1.)).pt(px(3.)).children(pages.iter().map(|&page| {
            let on = Some(page) == first;
            tree_row(page_label(page, on).min_h(px(30.)).pl(px(ITEM_INSET)).pr(px(10.)).rounded(px(6.))
                .when(on, |el| el.bg(theme::selected_row()).text_color(theme::text())), Some(page) == pages.last().copied())
        })));
    }
    div().flex().flex_col().gap(px(4.)).text_color(theme::muted())
        .child(card)
        .child(div().border_1().border_color(transparent_black()).child(group_label(AGENTS.0, group_seal_page(AGENTS.0), false, false, None)))
}

#[cfg(test)]
mod tests {
    use super::{GROUPS, Navigation, Page, Shown};

    const ALL: Shown = Shown { guides: true, bench: true };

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
    fn multiple_groups_stay_open_when_space_allows_and_oldest_closes_when_tight() {
        let mut nav = Navigation::default();
        nav.select(Page::Appearance);
        nav.toggle("settings_group_accounts", true);

        // Numa janela alta, ambos permanecem abertos.
        let wide = nav.blocks(Page::Appearance, ALL, 1200.);
        assert!(wide.iter().any(|b| b.key == "settings_group_preferences" && b.open));
        assert!(wide.iter().any(|b| b.key == "settings_group_accounts" && b.open));

        // Ao abrir um grupo grande numa janela menor, o grupo mais antigo (Preferências) fecha primeiro.
        nav.toggle("settings_group_agents", true);
        let tight = nav.blocks(Page::Appearance, ALL, 760.);
        assert!(!tight.iter().any(|b| b.key == "settings_group_preferences" && b.open));
        assert!(tight.iter().any(|b| b.key == "settings_group_agents" && b.open));
    }

    #[test]
    fn hidden_guides_stay_out_of_system_group_when_disabled() {
        let mut nav = Navigation::default();
        nav.select(Page::Status);
        let blocks = nav.blocks(Page::Status, Shown { guides: false, bench: true }, 1000.);
        let system = blocks.iter().find(|b| b.key == "settings_group_system").unwrap();
        assert!(system.open);
        assert!(system.pages.contains(&Page::Status));
        assert!(!system.pages.contains(&Page::Updates));
        assert!(!system.pages.contains(&Page::Manual));
    }

    /// A Bancada só aparece no servidor que já a usa; sem a linha, a dica dela não tem peça para aparecer.
    #[test]
    fn the_bench_row_and_its_tip_need_a_server_that_uses_it() {
        let mut nav = Navigation::default();
        nav.select(Page::Assistant);
        let mut agents = |bench| nav.blocks(Page::Assistant, Shown { guides: true, bench }, 1200.)
            .into_iter().find(|b| b.key == "settings_group_agents").unwrap().pages;
        let without = agents(false);
        let with = agents(true);
        assert!(!without.contains(&Page::Bench), "sem bancada, sem a linha");
        assert_eq!(with.len(), without.len() + 1, "a contagem do grupo acompanha");
        assert_eq!(with.last(), Some(&Page::Bench));
        let anchors = |pages: &[Page]| pages.iter().filter_map(|&p| super::nav_anchor(p)).collect::<Vec<_>>();
        assert!(!anchors(&without).contains(&crate::tour::anchors::BENCH));
        assert!(anchors(&with).contains(&crate::tour::anchors::BENCH));
        assert!(crate::tour::steps::TIPS.iter().any(|tip| tip.step.anchor == crate::tour::anchors::BENCH && tip.on_sight),
            "a dica da bancada aparece só com a peça na tela");
    }

    #[test]
    fn mixed_groups_never_mix_app_and_fleet_scopes_together() {
        use super::PageScope;
        for &(key, pages) in GROUPS {
            let non_server: Vec<PageScope> = pages.iter().map(|p| p.scope()).filter(|&s| s != PageScope::Server).collect();
            if let Some(&first) = non_server.first() {
                assert!(non_server.iter().all(|&s| s == first), "{key} mistura App e Fleet no mesmo grupo");
            }
        }
    }

    #[test]
    fn reveal_offset_keeps_selected_page_in_view_without_jumping_when_already_visible() {
        use super::reveal_offset_y;
        // Já visível dentro da área: não mexe na rolagem.
        assert_eq!(reveal_offset_y(-120., 400., 100., 400., 220., 252., 8.), -120.);
        // Abaixo da dobra numa janela baixa: desce o mínimo para mostrar o fim da linha selecionada.
        assert_eq!(reveal_offset_y(-120., 400., 100., 400., 410., 442., 8.), -170.);
        // Acima da dobra: sobe o mínimo para mostrar o topo da linha selecionada.
        assert_eq!(reveal_offset_y(-120., 400., 100., 400., 70., 102., 8.), -82.);
    }
}
