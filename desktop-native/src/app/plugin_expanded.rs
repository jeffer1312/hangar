//! Tela grande do cartão de contexto: os painéis de `expand_panes` em abas, um por vez, ocupando a área principal (sem a
//! lista de sessões e sem o painel direito, como o visor de arquivos expandido). A página usa o mesmo desenhador do
//! painel acima do prompt, em escala maior, então os botões seguem apertando o mod.
use super::*;

/// Qual cartão está aberto na tela grande, de qual sessão, e a aba à vista.
pub(super) struct PluginExpanded {
    key: SessionKey,
    plugin: String,
    tab: String,
}

/// Aba seguinte (`step` 1) ou anterior (-1), dando a volta; `None` sem abas.
pub(super) fn step_tab(tabs: &[String], current: &str, step: isize) -> Option<String> {
    if tabs.is_empty() { return None; }
    let at = tabs.iter().position(|tab| tab == current).unwrap_or(0) as isize;
    let len = tabs.len() as isize;
    Some(tabs[(at + step).rem_euclid(len) as usize].clone())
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
        self.plugin_expanded = Some(PluginExpanded { key, plugin: plugin.to_owned(), tab: tab.clone() });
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
    pub(super) fn keep_expanded_tab(&mut self) {
        let Some(ids) = self.plugin_expanded_published()
            .map(|(_, panes)| panes.filter_map(|pane| pane["id"].as_str().map(str::to_owned)).collect::<Vec<_>>()) else { return };
        let (Some(open), Some(first)) = (self.plugin_expanded.as_mut(), ids.first()) else { return };
        if ids.contains(&open.tab) { return; }
        open.tab = first.clone();
        self.bring_expanded_tab(first.clone());
    }

    fn bring_expanded_tab(&self, tab: String) {
        let external = self.plugin_panes.iter().any(|p| p["id"].as_str() == Some(tab.as_str()) && p["external"].as_bool() == Some(true));
        if external || self.plugin_source == Some(crate::plugin_ui::UiSource::External)
            || self.selected.as_ref().is_some_and(|s| s.read_only()) || self.plugin_shown.as_ref().and_then(Option::as_deref) == Some(tab.as_str()) { return; }
        self.spawn_plugin("show", json!({"site": tab}), Payload::PluginShown);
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
        let Some((_, panes, tab)) = self.plugin_expanded_parts() else { return false };
        let tabs: Vec<String> = panes.iter().filter_map(|pane| pane["id"].as_str().map(str::to_owned)).collect();
        let m = &event.keystroke.modifiers;
        let next = match event.keystroke.key.as_str() {
            "tab" if m.control && !m.alt && !m.platform => step_tab(&tabs, &tab, if m.shift { -1 } else { 1 }),
            digit if !m.modified() && self.root_focus.is_focused(window) => digit.parse::<usize>().ok()
                .and_then(|n| n.checked_sub(1)).and_then(|index| tabs.get(index).cloned()),
            _ => None,
        };
        let Some(next) = next else { return false };
        self.select_expanded_tab(next, cx);
        true
    }

    /// O cartão da tela grande e os painéis dele ainda publicados, quando ela pertence à sessão aberta.
    fn plugin_expanded_published(&self) -> Option<(&crate::plugin_ui::ContextCardSpec, impl Iterator<Item = &Value>)> {
        let open = self.plugin_expanded.as_ref()?;
        // Outra página por cima: a tela grande fica guardada, sem desenho nem atalhos, até ela fechar.
        if self.selected_key().as_ref() != Some(&open.key) || self.page_open() { return None; }
        let card = self.plugin_context_cards.iter().find(|card| card.plugin == open.plugin)?;
        Some((card, card.expand_panes.iter()
            .filter_map(|id| self.plugin_panes.iter().find(|pane| pane["id"].as_str() == Some(id.as_str())))))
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

    pub(super) fn render_plugin_expanded(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (card, panes, tab) = self.plugin_expanded_parts()?;
        let view = self.plugin_view(cx);
        let mut tab_bar = div().id("plugin-expanded-tabs").min_w_0().flex().items_center().gap_1().overflow_x_scroll();
        let mut page = None;
        for (index, pane) in panes.iter().enumerate() {
            let id = pane["id"].as_str().unwrap_or("").to_owned();
            let active = id == tab;
            if active { page = Some(crate::plugin_ui::pane_page(pane, &view, f32::from(window.viewport_size().width))); }
            let name = crate::plugin_ui::pane_title(pane);
            let name = match card.tab_detail(&id) { Some(detail) => format!("{name} {detail}"), None => name };
            let target = id.clone();
            tab_bar = tab_bar.child(Button::new(SharedString::from(format!("plugin-expanded-tab-{id}")))
                .custom(ButtonCustomVariant::new(cx)
                    .color(if active { theme::hover() } else { transparent_black() })
                    .foreground(if active { theme::text() } else { theme::muted() })
                    .hover(theme::hover()).active(theme::hover()))
                .h(px(32.)).px(px(12.)).rounded(px(8.)).toggled(active)
                .tooltip(format!("{} {}", tr("plugin_expanded_tab_key"), index + 1))
                .child(div().flex().items_center().gap(px(8.)).text_size(px(13.5))
                    .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                    .child(name)
                    .children(card.tab_badge(&id)))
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
            .child(Button::new("plugin-expanded-close").ghost().small().icon(IconName::Close).label(tr("close"))
                .tooltip(tr("close")).on_click(cx.listener(|this, _, window, cx| this.close_plugin_expanded(window, cx))));
        Some(div().id("plugin-expanded").absolute().inset_0().occlude().flex().flex_col().min_h_0().bg(theme::surface())
            .child(header)
            .children(page)
            .into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::step_tab;

    #[test]
    fn tabs_step_around_both_ways() {
        let tabs = ["pm-pm".to_owned(), "pm-mr".to_owned(), "pm-jenkins".to_owned()];
        assert_eq!(step_tab(&tabs, "pm-pm", 1).as_deref(), Some("pm-mr"));
        assert_eq!(step_tab(&tabs, "pm-jenkins", 1).as_deref(), Some("pm-pm"));
        assert_eq!(step_tab(&tabs, "pm-pm", -1).as_deref(), Some("pm-jenkins"));
        assert_eq!(step_tab(&[], "pm-pm", 1), None);
    }
}
