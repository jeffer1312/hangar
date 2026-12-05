//! Tela grande do cartão de contexto: os painéis de `expand_panes` lado a lado, ocupando a área principal (sem a lista
//! de sessões e sem o painel direito, como o visor de arquivos expandido). Cada coluna usa o mesmo desenhador do painel
//! acima do prompt, então os botões seguem apertando o mod.
use super::*;

/// Qual cartão está aberto na tela grande, de qual sessão, e a coluna em destaque (a do chip clicado).
pub(super) struct PluginExpanded {
    key: SessionKey,
    plugin: String,
    focus: Option<String>,
}

impl Hangar {
    /// Clique no cartão: com painéis de `expand_panes` publicados agora, abre a tela grande (`pane` vira a coluna em
    /// destaque); sem nenhum, segue o comportamento antigo e abre o painel acima do prompt.
    pub(super) fn open_context_card(&mut self, plugin: &str, pane: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(card) = self.plugin_context_cards.iter().find(|card| card.plugin == plugin) else { return };
        let targets = card.expand_targets(&crate::plugin_ui::pane_ids(&self.plugin_panes));
        if targets.is_empty() {
            if let Some(pane) = pane.or_else(|| card.header_pane()) {
                self.open_plugin(Some(&pane), window, cx);
                self.redraw(panes::Area::Bottom, cx);
            }
            return;
        }
        let Some(key) = self.selected_key() else { return };
        let focus = pane.filter(|pane| targets.contains(pane));
        let undrawn = crate::plugin_ui::undrawn_panes(&targets, &self.plugin_panes, &self.plugin_pane_trees);
        self.plugin_expanded = Some(PluginExpanded { key, plugin: plugin.to_owned(), focus });
        self.draw_expand_panes(undrawn);
        cx.notify();
    }

    /// O motor só desenha o painel que está na frente: traz cada painel ainda não desenhado à frente, um de cada vez, e
    /// devolve a frente ao que estava. A árvore de cada um fica guardada em `plugin_pane_trees` quando chega.
    fn draw_expand_panes(&self, undrawn: Vec<String>) {
        if undrawn.is_empty() || self.plugin_source == Some(crate::plugin_ui::UiSource::External)
            || self.selected.as_ref().is_some_and(|s| s.read_only()) { return; }
        let (Some(api), Some(session)) = (self.session_api(), self.selected.clone()) else { return };
        let back = self.plugin_shown.clone().flatten().filter(|id| !undrawn.contains(id));
        let (connection, selection, tx) = (self.connection, self.selection, self.tx.clone());
        self.runtime.spawn(async move {
            let mut outcome = Ok(Value::Null);
            for site in undrawn.into_iter().chain(back) {
                let result = api.act(&session.name, &["plugin", "show"], Some(json!({"site": site})), false, 10).await;
                // Uma recusa (servidor antigo, diálogo aberto) vale para todos: para e avisa uma vez.
                if result.is_err() { outcome = result; break; }
            }
            let _ = tx.send(Envelope { connection, selection: Some(selection), payload: Payload::PluginShown(outcome) }).await;
        });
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

    /// O cartão e os painéis da tela grande, quando ela pertence à sessão aberta e o cartão ainda tem painel publicado.
    fn plugin_expanded_parts(&self) -> Option<(&crate::plugin_ui::ContextCardSpec, Vec<std::borrow::Cow<'_, Value>>, Option<&str>)> {
        let open = self.plugin_expanded.as_ref()?;
        if self.selected_key().as_ref() != Some(&open.key) || !(self.settings.is_none() || self.settings_live()) { return None; }
        let card = self.plugin_context_cards.iter().find(|card| card.plugin == open.plugin)?;
        let panes: Vec<std::borrow::Cow<'_, Value>> = card.expand_panes.iter()
            .filter_map(|id| self.plugin_panes.iter().find(|pane| pane["id"].as_str() == Some(id.as_str())))
            .map(|pane| crate::plugin_ui::with_kept_tree(pane, &self.plugin_pane_trees))
            .collect();
        (!panes.is_empty()).then_some((card, panes, open.focus.as_deref()))
    }

    pub(super) fn plugin_expanded_shown(&self) -> bool { self.plugin_expanded_parts().is_some() }

    /// A área principal coberta por uma tela expandida (arquivos ou cartão): sem a lista e sem o painel direito.
    pub(super) fn main_expanded(&self) -> bool { self.files_expanded() || self.plugin_expanded_shown() }

    pub(super) fn render_plugin_expanded(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (card, panes, focus) = self.plugin_expanded_parts()?;
        let view = self.plugin_view(cx);
        let columns: Vec<AnyElement> = panes.iter()
            .map(|pane| crate::plugin_ui::pane_column(pane, &view, focus == pane["id"].as_str()))
            .collect();
        let header = div().h(px(48.)).flex_shrink_0().px_4().flex().items_center().gap_3()
            .border_b_1().border_color(theme::border())
            .child(div().min_w_0().flex().items_baseline().gap_2()
                .child(div().flex_shrink_0().font_family(theme::CODE_MONO).text_size(px(14.)).font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text()).child(card.title.clone()))
                .when_some(card.subtitle.clone(), |el, subtitle| el.child(div().min_w_0().truncate().text_size(px(12.5))
                    .text_color(theme::muted()).child(subtitle))))
            .child(div().flex_1())
            .child(Button::new("plugin-expanded-close").ghost().small().icon(IconName::Close).label(tr("close"))
                .tooltip(tr("close")).on_click(cx.listener(|this, _, window, cx| this.close_plugin_expanded(window, cx))));
        Some(div().id("plugin-expanded").absolute().inset_0().occlude().flex().flex_col().min_h_0().bg(theme::surface())
            .child(header)
            .child(div().id("plugin-expanded-columns").flex_1().min_h_0().p_3().flex().flex_row().gap_3().overflow_x_scroll()
                .children(columns))
            .into_any_element())
    }
}
