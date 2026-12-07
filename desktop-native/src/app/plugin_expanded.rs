//! Tela grande do cartão de contexto: os painéis de `expand_panes` em abas, um por vez, ocupando a área principal (sem a
//! lista de sessões e sem o painel direito, como o visor de arquivos expandido). A página usa o mesmo desenhador do
//! painel acima do prompt, em escala maior, então os botões seguem apertando o mod.
use super::*;

/// Qual cartão está aberto na tela grande, de qual sessão, e a aba à vista.
pub(super) struct PluginExpanded {
    key: SessionKey,
    plugin: String,
    tab: String,
    /// Última aba pedida ao motor por `show`: enquanto a resposta não chega, `plugin_shown` ainda diz a anterior.
    sent: Option<String>,
}

/// Aba seguinte (`step` 1) ou anterior (-1), dando a volta; `None` sem abas.
pub(super) fn step_tab(tabs: &[String], current: &str, step: isize) -> Option<String> {
    if tabs.is_empty() { return None; }
    let at = tabs.iter().position(|tab| tab == current).unwrap_or(0) as isize;
    let len = tabs.len() as isize;
    Some(tabs[(at + step).rem_euclid(len) as usize].clone())
}

/// A aba que entra quando a da tela saiu da publicação: a primeira. `None` quando ela continua ou não há abas.
pub(super) fn replacement_tab(ids: &[String], tab: &str) -> Option<String> {
    if ids.iter().any(|id| id == tab) { None } else { ids.first().cloned() }
}

/// Precisa pedir `show`: o motor não tem a aba na frente, ou um `show` de outra aba ainda vai chegar depois.
pub(super) fn needs_show(shown: Option<&str>, sent: Option<&str>, tab: &str) -> bool {
    shown != Some(tab) || sent.is_some_and(|sent| sent != tab)
}

impl Hangar {
    /// Clique no cartão: abre a tela grande na aba do chip clicado ou o painel acima do prompt, como decide
    /// `ContextCardSpec::open_target`.
    pub(super) fn open_context_card(&mut self, plugin: &str, pane: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(card) = self.plugin_context_cards.iter().find(|card| card.plugin == plugin) else { return };
        let tab = match card.open_target(pane, &crate::plugin_ui::pane_ids(&self.plugin_panes)) {
            None => return,
            Some(crate::plugin_ui::CardOpen::Panel(pane)) => {
                self.open_plugin(Some(&pane), window, cx);
                self.redraw(panes::Area::Bottom, cx);
                return;
            }
            Some(crate::plugin_ui::CardOpen::Expanded(tab)) => tab,
        };
        let Some(key) = self.selected_key() else { return };
        self.plugin_expanded = Some(PluginExpanded { key, plugin: plugin.to_owned(), tab: tab.clone(), sent: None });
        // Fora do campo de mensagem: as teclas 1, 2, 3 trocam de aba sem virar texto.
        self.root_focus.focus(window, cx);
        self.bring_expanded_tab(tab);
        cx.notify();
    }

    /// Troca a aba à vista e traz o painel dela à frente no motor, que só desenha (e atualiza) o painel da frente.
    pub(super) fn select_expanded_tab(&mut self, tab: String, cx: &mut Context<Self>) {
        let Some(open) = self.plugin_expanded.as_mut() else { return };
        if open.tab != tab {
            open.tab = tab.clone();
            cx.notify();
        }
        // Também na aba à vista: um `show` que falhou se repete aqui, e o motor que já a tem na frente não recebe outro.
        self.bring_expanded_tab(tab);
    }

    /// Aba que saiu da publicação: a tela grande passa à primeira e o motor a traz à frente, senão ela mostraria um
    /// painel que o motor não atualiza.
    /// Também com outra página por cima: ao fechar ela, a tela grande já mostra uma aba que o motor atualiza.
    pub(super) fn keep_expanded_tab(&mut self) {
        if self.plugin_expanded.is_none() { return; }
        let ids = self.plugin_expanded_card()
            .map(|(card, _)| card.expand_targets(&crate::plugin_ui::pane_ids(&self.plugin_panes))).unwrap_or_default();
        // Cartão ou painéis que saíram fecham a tela: guardada, ela voltaria sozinha por cima da conversa depois.
        if ids.is_empty() { self.plugin_expanded = None; return; }
        let Some(open) = self.plugin_expanded.as_mut() else { return };
        let Some(next) = replacement_tab(&ids, &open.tab) else { return };
        open.tab = next.clone();
        self.bring_expanded_tab(next);
    }

    fn bring_expanded_tab(&mut self, tab: String) {
        let external = self.plugin_panes.iter().any(|p| p["id"].as_str() == Some(tab.as_str()) && p["external"].as_bool() == Some(true));
        if external || self.plugin_source == Some(crate::plugin_ui::UiSource::External)
            || self.selected.as_ref().is_some_and(|s| s.read_only()) { return; }
        let Some(open) = self.plugin_expanded.as_mut() else { return };
        if !needs_show(self.plugin_shown.as_ref().and_then(Option::as_deref), open.sent.as_deref(), &tab) { return; }
        open.sent = Some(tab.clone());
        self.spawn_plugin("show", json!({"site": tab}), Payload::PluginShown);
    }

    /// Link para outro painel dentro da tela grande: aba dela vira a aba à vista; painel fora dela fecha a tela e abre
    /// acima do prompt, como na conversa.
    fn expanded_navigate(&self, tabs: Vec<String>, cx: &mut Context<Self>) -> crate::plugin_ui::Show {
        let view = cx.entity().downgrade();
        std::rc::Rc::new(move |site: &str, window: &mut Window, cx: &mut App| {
            let (site, own) = (site.to_owned(), tabs.iter().any(|tab| tab == site));
            let _ = view.update(cx, |this, cx| {
                if own { return this.select_expanded_tab(site, cx); }
                this.close_plugin_expanded(window, cx);
                this.open_plugin(Some(&site), window, cx);
            });
        })
    }

    pub(super) fn close_plugin_expanded(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.plugin_expanded.take().is_none() { return; }
        if self.selected.as_ref().is_some_and(|session| session.takes_messages()) {
            self.composer.update(cx, |input, cx| input.focus(window, cx));
        } else { self.root_focus.focus(window, cx); }
        cx.notify();
    }

    /// Esc com a tela grande à vista: fecha e devolve o foco à conversa.
    pub(super) fn plugin_expanded_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.plugin_expanded_shown() { return false; }
        self.close_plugin_expanded(window, cx);
        true
    }

    /// Ctrl+Tab e Ctrl+Shift+Tab andam pelas abas; 1 a 9, fora de um campo de texto, vão direto à aba.
    pub(super) fn plugin_expanded_key(&mut self, event: &KeyDownEvent, window: &Window, cx: &mut Context<Self>) -> bool {
        let m = &event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        let ctrl_tab = key == "tab" && m.control && !m.alt && !m.platform;
        let digit = if !m.modified() && self.root_focus.is_focused(window) { key.parse::<usize>().ok() } else { None };
        // Toda tecla da janela passa aqui: só as de aba olham a tela grande.
        if !ctrl_tab && digit.is_none() { return false; }
        let Some((tabs, tab)) = self.plugin_expanded_tabs() else { return false };
        let next = if ctrl_tab { step_tab(&tabs, &tab, if m.shift { -1 } else { 1 }) }
            else { digit.and_then(|n| n.checked_sub(1)).and_then(|index| tabs.get(index).cloned()) };
        let Some(next) = next else { return false };
        self.select_expanded_tab(next, cx);
        true
    }

    /// O cartão da tela grande e os painéis dele ainda publicados, quando ela pertence à sessão aberta, à vista ou não.
    fn plugin_expanded_card(&self) -> Option<(&crate::plugin_ui::ContextCardSpec, impl Iterator<Item = &Value>)> {
        let open = self.plugin_expanded.as_ref()?;
        if self.selected_key().as_ref() != Some(&open.key) { return None; }
        let card = self.plugin_context_cards.iter().find(|card| card.plugin == open.plugin)?;
        Some((card, card.expand_panes.iter()
            .filter_map(|id| self.plugin_panes.iter().find(|pane| pane["id"].as_str() == Some(id.as_str())))))
    }

    /// Como `plugin_expanded_card`, só com a tela à vista: outra página por cima a guarda, sem desenho nem atalhos.
    fn plugin_expanded_published(&self) -> Option<(&crate::plugin_ui::ContextCardSpec, impl Iterator<Item = &Value>)> {
        if self.page_open() { return None; }
        self.plugin_expanded_card()
    }

    /// As abas da tela à vista e a aba mostrada, sem montar os painéis.
    fn plugin_expanded_tabs(&self) -> Option<(Vec<String>, String)> {
        let (card, _) = self.plugin_expanded_published()?;
        let tabs = card.expand_targets(&crate::plugin_ui::pane_ids(&self.plugin_panes));
        let open = self.plugin_expanded.as_ref()?;
        let tab = if tabs.contains(&open.tab) { open.tab.clone() } else { tabs.first()?.clone() };
        Some((tabs, tab))
    }

    /// O cartão, os painéis e a aba à vista, quando o cartão ainda tem painel publicado. Aba que saiu da publicação cai
    /// na primeira.
    fn plugin_expanded_parts(&self) -> Option<(&crate::plugin_ui::ContextCardSpec, Vec<std::borrow::Cow<'_, Value>>, String)> {
        let open = self.plugin_expanded.as_ref()?;
        let (card, published) = self.plugin_expanded_published()?;
        let panes: Vec<std::borrow::Cow<'_, Value>> = published
            .map(|pane| crate::plugin_ui::with_kept_tree(pane, &self.plugin_pane_trees))
            .collect();
        let first = panes.first()?["id"].as_str()?.to_owned();
        let tab = if panes.iter().any(|pane| pane["id"].as_str() == Some(open.tab.as_str())) { open.tab.clone() } else { first };
        Some((card, panes, tab))
    }

    /// Sem montar os painéis: é perguntado a cada desenho da raiz.
    pub(super) fn plugin_expanded_shown(&self) -> bool { self.plugin_expanded_published().is_some_and(|(_, mut panes)| panes.next().is_some()) }

    /// A área principal coberta por uma tela expandida (arquivos ou cartão): sem a lista e sem o painel direito.
    pub(super) fn main_expanded(&self) -> bool { self.files_expanded() || self.plugin_expanded_shown() }

    /// Os botões do topo (`top_action` dos painéis), fora da área que rola: valem em qualquer aba.
    fn render_top_bar(&self, buttons: Vec<crate::plugin_ui::TopButton>, cx: &mut Context<Self>) -> Option<AnyElement> {
        if buttons.is_empty() { return None; }
        // Encolhe e rola com muitos painéis: as abas e o Fechar continuam à vista.
        Some(popup::anchor(div().id("plugin-expanded-top").relative().min_w_0().max_w(relative(0.5)).overflow_x_scroll()
            .flex().items_center().gap(px(6.)),
            crate::tour::anchors::EXPANDED_TOP_ACTIONS)
            .children(buttons.into_iter().map(|button| top_button(button, cx)))
            .into_any_element())
    }

    pub(super) fn render_plugin_expanded(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let started = super::panes::count_frames().then(std::time::Instant::now);
        let (card, panes, tab) = self.plugin_expanded_parts()?;
        let mut view = self.plugin_view(cx);
        let navigate = self.expanded_navigate(card.expand_targets(&crate::plugin_ui::pane_ids(&self.plugin_panes)), cx);
        (view.show, view.toggle) = (navigate.clone(), navigate);
        let mut tab_bar = div().id("plugin-expanded-tabs").min_w_0().flex().items_center().gap_1().overflow_x_scroll();
        let mut page = None;
        for (index, pane) in panes.iter().enumerate() {
            let id = pane["id"].as_str().unwrap_or("").to_owned();
            let active = id == tab;
            if active { page = Some(crate::plugin_ui::pane_page(pane, &view, f32::from(window.viewport_size().width))); }
            let name = crate::plugin_ui::pane_title(pane);
            let name = match card.tab_detail(&id) { Some(detail) => format!("{name} {detail}"), None => name };
            let target = id.clone();
            tab_bar = tab_bar.child(crate::plugin_ui::expanded_tab(&id, name, card.tab_badge(&id), active, cx)
                // Só as nove primeiras têm tecla: 1 a 9.
                .when(index < 9, |button| button.tooltip(format!("{} {}", tr("plugin_expanded_tab_key"), index + 1)))
                .on_click(cx.listener(move |this, _, _, cx| this.select_expanded_tab(target.clone(), cx))));
        }
        let header = div().h(px(56.)).flex_shrink_0().px_4().flex().items_center().gap_4()
            .border_b_1().border_color(theme::border())
            .child(div().flex_shrink_0().flex().flex_col()
                .child(div().font_family(theme::CODE_MONO).text_size(px(14.)).font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text()).child(card.title.clone()))
                .when_some(card.subtitle.clone(), |el, subtitle| el.child(div().max_w(px(320.)).truncate().text_size(px(12.))
                    .text_color(theme::muted()).child(subtitle))))
            .child(div().flex_1().min_w_0().flex().justify_center().child(tab_bar))
            .children(self.render_top_bar(crate::plugin_ui::top_bar(panes.iter().map(|pane| pane.as_ref()), &tab), cx))
            .child(Button::new("plugin-expanded-close").ghost().small().icon(IconName::Close).label(tr("close"))
                .tooltip(tr("close")).on_click(cx.listener(|this, _, window, cx| this.close_plugin_expanded(window, cx))));
        let element = div().id("plugin-expanded").absolute().inset_0().occlude().flex().flex_col().min_h_0().bg(theme::surface())
            .child(header)
            .children(page)
            .into_any_element();
        if let Some(started) = started { super::panes::log_frame("Expanded", started); }
        Some(element)
    }
}

/// Um botão do topo: abre o endereço, abre o menu dos itens ou fica apagado com a dica. O da aba à vista fica destacado.
fn top_button(button: crate::plugin_ui::TopButton, cx: &mut Context<Hangar>) -> AnyElement {
    use crate::plugin_ui::TopOpen;
    let base = button.face(cx);
    let crate::plugin_ui::TopButton { pane, action, .. } = button;
    match action.open {
        TopOpen::Url(url) => base.tooltip(url.clone()).on_click(move |_, _, cx| cx.open_url(&url)).into_any_element(),
        TopOpen::One(item) => base.tooltip(item.title()).on_click(move |_, _, cx| cx.open_url(&item.url)).into_any_element(),
        TopOpen::Off(hint) => base.when_some(hint, |button, hint| button.tooltip(hint)).into_any_element(),
        TopOpen::Menu(items) => base.dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            let id = format!("plugin-expanded-top-{pane}");
            items.iter().enumerate().fold(sidebar::menu_style(menu).min_w(px(300.)).scrollable(true), |menu, (i, item)| {
                let (row, url, row_id) = (item.clone(), item.url.clone(), format!("{id}-item-{i}"));
                menu.item(PopupMenuItem::element(move |_, _| row.row(&row_id)).on_click(move |_, _, cx| cx.open_url(&url)))
            })
        }).into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::{needs_show, replacement_tab, step_tab};

    #[test]
    fn tabs_step_around_both_ways() {
        let tabs = ["pm-pm".to_owned(), "pm-mr".to_owned(), "pm-jenkins".to_owned()];
        assert_eq!(step_tab(&tabs, "pm-pm", 1).as_deref(), Some("pm-mr"));
        assert_eq!(step_tab(&tabs, "pm-jenkins", 1).as_deref(), Some("pm-pm"));
        assert_eq!(step_tab(&tabs, "pm-pm", -1).as_deref(), Some("pm-jenkins"));
        assert_eq!(step_tab(&[], "pm-pm", 1), None);
    }

    #[test]
    fn a_tab_that_left_falls_to_the_first() {
        let tabs = ["pm-pm".to_owned(), "pm-mr".to_owned()];
        assert_eq!(replacement_tab(&tabs, "pm-mr"), None);
        assert_eq!(replacement_tab(&tabs, "pm-jenkins").as_deref(), Some("pm-pm"));
        assert_eq!(replacement_tab(&[], "pm-pm"), None);
    }

    #[test]
    fn quick_switch_back_asks_the_engine_again() {
        // Motor com A na frente; a pessoa vai a B e volta a A antes de o `show(B)` chegar.
        assert!(needs_show(Some("a"), None, "b"));
        assert!(needs_show(Some("a"), Some("b"), "a"), "senão o motor fica em B com a tela em A");
        // Já na frente e sem pedido de outra aba no caminho: nada a pedir.
        assert!(!needs_show(Some("a"), Some("a"), "a"));
        assert!(!needs_show(Some("a"), None, "a"));
        // `show` que falhou: a aba pedida não chegou à frente, e escolhê-la de novo pede outra vez.
        assert!(needs_show(Some("a"), Some("b"), "b"));
    }
}
