//! Cabeçalho da conversa. O painel lateral muda o espaço do cabeçalho mesmo com a janela parada.
use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum HeaderRows { Inline, PlaceBelow, StatusBelow }

fn header_rows(width: f32, extra_buttons: usize, extra_chips: bool) -> HeaderRows {
    let room = width - extra_buttons as f32 * 38.;
    if room < 500. || extra_chips && room < 740. { HeaderRows::StatusBelow }
    else if room < 720. || extra_chips && room < 980. { HeaderRows::PlaceBelow }
    else { HeaderRows::Inline }
}

impl Hangar {
    pub(super) fn session_header(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let opening = self.opening.clone().filter(|_| self.selected.is_none());
        // Sessão sem conversa não tem stream próprio: o estado é o da lista.
        let header_state = if self.chat_online && self.chat.state.state.is_empty() { "loading".to_owned() }
            else if self.chat_online { self.chat.state.state.clone() }
            else if let Some(s) = self.selected.as_ref().filter(|s| !s.readable()) { s.display_state().to_owned() }
            else if self.selected.is_some() { "reconnecting".to_owned() }
            else if self.list_online { "connected".to_owned() } else { "disconnected".to_owned() };
        // Parada com opções em letras na resposta: o selo diz "Esperando você", como a lista; o chat segue vendo `idle`.
        let header_state = if header_state == "idle" && self.selected.as_ref().is_some_and(|s| s.awaiting_reply) { "awaiting_input".to_owned() } else { header_state };
        let session_chip = matches!(header_state.as_str(), "working" | "idle" | "awaiting_input" | "dead");
        let limited_now = if self.chat.state.state.is_empty() { self.selected.as_ref().and_then(|s| s.limited) == Some(true) } else { self.chat.state.limited };
        let chip_state = if limited_now && session_chip { "limited".to_owned() } else { header_state.clone() };
        let beta_header = appearance::conversation_beta();
        let classic = theme::classic() && (self.selected.is_some() || opening.is_some());
        let scale = appearance::get().text_size as f32 / 100.;
        // O cabeçalho é desenhado pela raiz, fora das áreas guardadas: a animação vai direto nele, numa view própria.
        let header_avatar = self.selected.as_ref().map(|s| {
            let look = sidebar::session_look_as(s, &header_state, limited_now).helper(self.selected_target().and_then(|target| self.helper_of(&target, s)));
            if look.animated() { chrome::LiveAvatar::new("header-avatar", look, 26.).into_any_element() }
            else { chrome::session_avatar(&look, 26., None).into_any_element() }
        });
        // Subagente na tela principal não está em lista nenhuma: a volta a quem o abriu é por aqui.
        let header_parent = self.open_subagent_parent().map(|parent| chrome::icon_button("header-parent", IconName::ArrowLeft, tr_shared("linked_parent_back", &[]), cx)
            .flex_shrink_0().on_click(cx.listener(move |this, _, window, cx| this.open_target(&parent, window, cx))));
        // Ao lado do selo do estado, que segue sendo da sessão: quantos subagentes rodam e há quanto tempo.
        let header_subagents = Some(self.selected_subagents()).filter(|(n, _)| *n > 0 && session_chip)
            .map(|(n, since)| chrome::subagents_chip(n, since.and_then(activity::since_wall), cx.listener(|this, _, window, cx| this.open_agents_drawer(window, cx))));
        let pair_chips = self.render_pair_access_chips(window, cx);
        let hide_central_header = self.new_chat_screen()
            && self.reopen.is_none()
            && opening.is_none()
            && self.central_enabled()
            && header_state == "connected"
            && pair_chips.is_empty();
        if hide_central_header { return None; }

        let column = self.chat_column(window);
        let terminal = self.selected.as_ref().is_some_and(|s| terminal::terminal_offered(s, self.has_shortcut_terms()));
        let activity = self.render_activity_button(window, cx);
        let extra = usize::from(terminal) + usize::from(header_parent.is_some()) + usize::from(activity.is_some());
        let title_room = if classic { (scale - 1.).max(0.) * 220. + 36. } else { 0. };
        let rows = if self.selected.is_none() { HeaderRows::Inline }
            else { header_rows(column.width - title_room, extra, header_subagents.is_some() || !pair_chips.is_empty()) };
        let stacked = rows != HeaderRows::Inline;
        let status_below = rows == HeaderRows::StatusBelow;
        let description = self.render_header_description(stacked, cx);
        let location = self.selected.as_ref().map(|session| {
            let host = self.session_label(cx);
            let label = place(session, &host);
            let (size, ink, icon, separator) = if classic {
                (12.5, theme::muted(), IconName::Server, "·")
            } else if beta_header {
                (if stacked { 12. } else { 14. }, theme::muted(), IconName::Server, "·")
            } else { (12., theme::faint(), IconName::Monitor, "@") };
            div().id("session-place").min_w_0().overflow_hidden().flex().items_center().gap(px(if stacked { 4. } else { 6. }))
                .when(!stacked, |el| el.flex_shrink(1000.))
                .when(status_below, |el| el.flex_grow(1.).flex_basis(px(168.)))
                .text_size(px(size)).text_color(ink).aria_label(label.clone())
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(label.clone()).build(window, cx))
                .when_some(folder_name(session), |el, folder| el
                    .child(chrome::small_icon(IconName::Folder, size, ink))
                    .child(div().min_w_0().truncate().child(folder)).child(separator))
                .child(chrome::small_icon(icon, size, ink))
                .child(div().min_w_0().truncate().child(host))
        });
        let status = (session_chip || header_state != "connected").then(|| if session_chip && (beta_header || classic) {
            // Rodando, o tempo do turno vem junto; o próprio selo redesenha a raiz quando o texto vira.
            let since = (chip_state == "working").then(|| self.turn_start()).flatten();
            let prefix = if beta_header { "beta_chip" } else { "chip" };
            chrome::beta_state_chip(&chip_state, tr(&format!("{prefix}_{chip_state}")), since)
        } else if session_chip { chrome::state_chip(&chip_state, tr(&format!("chip_{chip_state}")), true) }
        else { div().flex_shrink_0().text_xs().text_color(theme::status(&header_state)).child(tr(&header_state)).into_any_element() });
        let mut chips = pair_chips;
        chips.extend(header_subagents);
        chips.extend(status);
        let mut title = div().min_w_0().flex().items_center().gap(px(10.))
            .children(self.selected.as_ref().map(|s| s.name.clone()).or_else(|| opening.as_ref().map(|o| o.name.clone()))
                .map(|name| div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD)
                    .when(beta_header, |el| el.text_size(px(17.)))
                    .when(classic, |el| el.text_size(px(22. * scale)).line_height(px(31. * scale))).child(name)));
        let mut details = div().min_w_0().flex().flex_col().gap(px(2.));
        let mut heading = div().flex_1().min_w_0().flex().flex_col().justify_center();
        if stacked {
            let mut meta = div().w_full().flex().items_center().flex_wrap().gap_x(px(6.)).gap_y(px(2.)).children(location);
            if status_below { meta = meta.children(std::mem::take(&mut chips)); }
            details = details.when(!status_below, |el| el.pl(px(36.))).child(meta).children(description);
            heading = heading.child(title);
        } else {
            title = title.children(location);
            heading = heading.child(title);
            if classic {
                // Sob os botões também há espaço para a descrição e o campo de edição.
                details = details.pl(px(if header_parent.is_some() { 74. } else { 36. })).children(description);
            } else { heading = heading.children(description); }
        }
        let row = div().w_full().flex().items_center().gap(px(10.))
            .children(header_parent)
            .children(header_avatar)
            .when_some(opening.as_ref(), |el, o| el.child(chrome::session_avatar(&chrome::AvatarLook::new(&o.provider, None, "", false), 26., None)))
            .child(heading)
            .when((self.has_older || self.loading) && self.history_in_header(window), |el| el.child(self.history_controls(cx).mr(px(8.))))
            .children(chips)
            .when_some(activity, |el, button| el.child(button))
            .when(self.selected.is_some(), |el| el.child(chrome::icon_button("side-show", IconName::PanelRight,
                    tr(if self.side.open { "side_hide" } else { "side_show" }), cx)
                .selected(self.side.open).on_click(cx.listener(|this, _, _, cx| this.toggle_side(cx)))))
            .when(terminal, |el| el.child(chrome::icon_button("terminal-show", IconName::SquareTerminal,
                    tr("term_toggle"), cx).selected(self.terminal.is_some())
                .on_click(cx.listener(|this, _, window, cx| this.toggle_terminal(window, cx)))));
        Some(div().relative().min_h(px(SESSION_HEADER_HEIGHT)).flex_shrink_0().flex().flex_col().justify_center()
            .map(|el| if stacked { el.px(px(column.inset)).py(px(5.)).gap(px(2.)) }
                else { el.pl(px(20.)).pr(px(12.)).when(theme::is_floating(), |el| el.mx(px(4.))) })
            .when(classic, |el| el.min_h(px(if small_window() { 56. } else { 88. }))
                .when(!stacked, |el| el.pl(px(29.)).pr(px(24.)))
                .border_b_1().border_color(theme::border()))
            .child(row).when(stacked || classic, |el| el.child(details))
            .child(self.cap_measure(&self.panes.header_height)))
    }
}

#[cfg(test)]
mod tests {
    use super::{HeaderRows, header_rows};

    #[test]
    fn the_status_yields_to_the_name_before_the_panel_covers_it() {
        assert_eq!(header_rows(400., 0, false), HeaderRows::StatusBelow);
        assert_eq!(header_rows(533., 0, false), HeaderRows::PlaceBelow);
        assert_eq!(header_rows(533., 1, false), HeaderRows::StatusBelow);
        assert_eq!(header_rows(533., 0, true), HeaderRows::StatusBelow);
        assert_eq!(header_rows(874., 0, false), HeaderRows::Inline);
    }
}
