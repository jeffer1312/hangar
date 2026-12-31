//! A barra de ações do painel: a principal, as de sempre e o menu com todas, por onde cada uma roda.
use super::*;
use super::parts::Room;
use crate::app::hangar_live::TileState;
use gpui_kit::component::popover::Popover;

const HEIGHT: f32 = 68.;
const MENU_MAX: f32 = 560.;
const EDITORS: [&str; 9] = ["code", "code-insiders", "codium", "cursor", "windsurf", "zed", "zeditor", "subl", "idea"];

/// Um atalho e como ele se apresenta agora.
pub(super) struct Face { pub label: String, pub tip: String, pub action: context::Action, pub disabled: bool, pub missing: bool, pub running: bool }

pub(super) fn shortcut_icon(shortcut: &Shortcut, running: bool, size: f32, ink: Hsla) -> AnyElement {
    let name = match shortcut {
        Shortcut::Attach => IconName::Paperclip,
        Shortcut::Run if running => IconName::SquareTerminal,
        Shortcut::Run => IconName::Play,
        Shortcut::Terminal | Shortcut::External => IconName::SquareTerminal,
        Shortcut::Mode => IconName::GitBranch,
        Shortcut::Browser => IconName::Globe,
        Shortcut::Send { icon, .. } | Shortcut::Shell { icon, .. } => return shortcuts::icon_element(icon.as_deref(), size, ink),
    };
    chrome::small_icon(name, size, ink).into_any_element()
}

/// O atalho de terminal que abre a pasta num editor.
fn opens_editor(shortcut: &Shortcut) -> bool {
    let Shortcut::Shell { command, .. } = shortcut else { return false };
    // Caminho com espaço vem entre aspas.
    let command = command.trim_start();
    let quoted = command.chars().next().filter(|c| matches!(c, '"' | '\'')).and_then(|quote| command[1..].split(quote).next());
    let program = quoted.or_else(|| command.split_whitespace().next()).unwrap_or_default();
    let program = program.rsplit(['/', '\\']).next().unwrap_or(program).to_lowercase();
    EDITORS.contains(&program.strip_suffix(".exe").or_else(|| program.strip_suffix(".cmd")).unwrap_or(&program))
}

/// Na barra e no menu, o editor sem ícone escolhido ganha o de código em vez do raio de todos.
fn dock_icon(shortcut: &Shortcut, running: bool, size: f32, ink: Hsla) -> AnyElement {
    let plain = matches!(shortcut, Shortcut::Shell { icon, .. } if icon.as_deref().is_none_or(|icon| icon == "glifo:bolt"));
    if plain && opens_editor(shortcut) { chrome::small_icon(IconName::CodeXml, size, ink).into_any_element() } else { shortcut_icon(shortcut, running, size, ink) }
}

/// As posições da barra, a principal primeiro. Com ticket, a principal é o pedido ao agente que cita o projeto dele ("Finalizar ABC");
/// sem, Rodar. Depois Terminal, Navegador e o editor, e o que sobrar de lugar vai pela ordem da lista.
fn picks(list: &[&Shortcut], ticket: Option<&str>, room: usize) -> Vec<usize> {
    let find = |test: &dyn Fn(&Shortcut) -> bool| list.iter().position(|shortcut| test(shortcut));
    let project = ticket.and_then(|key| key.split_once('-')).map(|(project, _)| project.to_lowercase());
    let asks = |s: &Shortcut| matches!(s, Shortcut::Send { label, .. } if project.as_deref().is_some_and(|project| label.to_lowercase().split_whitespace().any(|word| word == project)));
    let Some(main) = find(&asks).or_else(|| find(&|s| *s == Shortcut::Run)).or(if list.is_empty() { None } else { Some(0) }) else { return Vec::new() };
    let usual = [find(&|s| *s == Shortcut::Terminal), find(&|s| *s == Shortcut::Browser), find(&opens_editor), find(&|s| *s == Shortcut::Run)];
    let mut out = vec![main];
    for at in usual.into_iter().flatten().chain(0..list.len()) {
        if out.len() > room { break; }
        if !out.contains(&at) { out.push(at); }
    }
    out
}

impl Hangar {
    #[cfg(debug_assertions)]
    pub(in crate::app) fn open_side_actions(&mut self, cx: &mut Context<Self>) {
        self.side.actions_open = true;
        self.notify_areas(panes::AreaSet::SIDE, cx);
    }

    /// Os atalhos que valem para esta sessão, globais e do projeto.
    pub(super) fn shown_shortcuts(&self) -> Vec<(String, Shortcut, bool)> {
        let key = self.selected_key();
        let globals = self.side.shortcuts.as_ref().and_then(|list| list.as_ref().ok()).map_or(&[][..], Vec::as_slice);
        let project = self.side.project.of(key.as_ref());
        let mut list = merged_tiles(globals, project.map_or(&[][..], |p| p.items.as_slice()), project.map_or("", |p| p.key.as_str()));
        // Os internos seguem as regras do "+" e do menu da sessão: some o bloco que não vale para esta sessão.
        let (terminal, browser) = (self.side_menu_terminal(), self.side_menu_browser());
        let mode = self.selected.as_ref().is_some_and(|s| super::super::create::has_surfaces(&s.provider));
        let external = self.external_terminal_available();
        list.retain(|(_, s, _)| match s { Shortcut::Terminal => terminal, Shortcut::Browser => browser, Shortcut::Mode => mode, Shortcut::External => external, _ => true });
        list
    }

    pub(super) fn shortcut_face(&self, shortcut: &Shortcut, own: bool) -> Face {
        let (key, session) = (self.selected_key(), self.selected.as_ref());
        let readable = session.is_some_and(|s| s.readable());
        // O bloco de modo: o OpenCode troca sem reiniciar nada, então vale também no meio do turno.
        let opencode = session.is_some_and(|s| s.provider == "opencode");
        let idle = opencode || session.is_some_and(|s| s.state == "idle");
        let headless = session.is_some_and(|s| s.headless);
        let busy = key.as_ref().is_some_and(|key| self.uploading.contains_key(key));
        let running = *shortcut == Shortcut::Run && self.side.run.as_ref().is_some_and(|(owner, on)| *on && Some(owner) == key.as_ref());
        let live = key.as_ref().map(|key| self.tile_for(&key.server, &key.name, shortcut)).unwrap_or_default();
        let action = context::Action::new(shortcut, running, &live, own);
        let (label, tip) = match shortcut {
            Shortcut::Run if running => (tr("run_running"), tr("run_running_open")),
            Shortcut::Run => (format!("{}…", tr("run_project")), tr("run_project")),
            // O rótulo é o destino, como no menu da sessão; trocar reinicia o processo, então só parada.
            Shortcut::Mode => {
                let label = super::super::activity::web(if headless { "modo_abrir_no_terminal" } else { "modo_continuar_sem_terminal" });
                let tip = super::super::activity::web(if !idle { "modo_so_ociosa" } else if headless { "modo_abrir_no_terminal_detalhe" }
                    else if opencode { "opencode_close_terminal_sub" } else { "modo_continuar_sem_terminal_detalhe" });
                (label, tip)
            }
            _ if own => (shortcut.label(), self.side.project.of(key.as_ref()).map_or_else(|| shortcut.label(), |p| tr("shortcuts_project_tip").replace("{name}", &p.name))),
            _ => (shortcut.label(), shortcut.label()),
        };
        let missing = shortcut.missing_secret();
        let tip = live.tip.clone().unwrap_or(tip);
        let tip = if live.state == TileState::Running && !live.line.is_empty() { format!("{tip} · {}", live.line) } else { tip };
        // A credencial em branco vale mais que a dica: o clique não roda nada.
        let tip = missing.as_ref().map_or(tip, |name| tr("shortcut_secret_missing").replace("{name}", name));
        Face { label, tip, action, disabled: shortcut.disabled(readable, busy, idle), missing: missing.is_some(), running }
    }

    /// Por que uma das listas de atalhos não veio.
    pub(super) fn shortcut_failures(&self) -> Vec<Div> {
        let failure = |key: &str, reason: &str| div().text_xs().text_color(theme::warning()).child(tr(key).replace("{reason}", reason));
        let global = match &self.side.shortcuts { Some(Err(reason)) => Some(failure("side_shortcuts_failed", reason)), _ => None };
        let project = match &self.side.project.list.value {
            Some(Err(reason)) if self.side.project.owner == self.selected_key() => Some(failure("side_project_shortcuts_failed", reason)),
            _ => None,
        };
        global.into_iter().chain(project).collect()
    }

    /// Uma linha por atalho No Hangar vivo que outra sessão abriu, com o nome do atalho em destaque.
    pub(super) fn shortcut_origin_notes(&self, list: &[(String, Shortcut, bool)]) -> Option<Div> {
        let key = self.selected_key()?;
        let notes = self.hangar_notes(&key.server, &key.name, list);
        if notes.is_empty() { return None; }
        Some(div().flex().flex_col().gap(px(8.)).px(px(14.)).py(px(12.)).rounded(px(10.)).bg(theme::raised().opacity(0.5))
            .text_size(px(12.)).line_height(px(18.)).text_color(theme::muted())
            .children(notes.into_iter().map(|(label, origin, asking)| {
                let note = if asking { "atalho_tile_nota_hangar_pergunta" } else { "atalho_tile_nota_hangar" };
                let text = format!("{label} {}", tr_shared(note, &[("sessao", &origin)]));
                let bold = HighlightStyle { color: Some(theme::success_text()), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
                div().w_full().whitespace_normal().child(StyledText::new(text).with_highlights([(0..label.len(), bold)]))
            })))
    }

    /// O que os atalhos têm a dizer sem abrir o menu: falha de leitura, terminal de outra sessão e a última importação.
    pub(super) fn render_shortcut_notes(&self, list: &[(String, Shortcut, bool)]) -> Option<AnyElement> {
        let (failures, origins, transfer) = (self.shortcut_failures(), self.shortcut_origin_notes(list), self.transfer_note_element());
        if failures.is_empty() && origins.is_none() && transfer.is_none() { return None; }
        Some(div().w_full().flex().flex_col().gap(px(8.)).children(failures).children(origins).children(transfer).into_any_element())
    }

    pub(super) fn render_dock(&self, list: &[(String, Shortcut, bool)], width: f32, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let room = Room::new(width);
        let plain: Vec<&Shortcut> = list.iter().map(|(_, s, _)| s).collect();
        let ticket = self.plugin_context_cards.iter().find(|card| card.is_ticket()).map(|card| card.title.clone());
        let picked = picks(&plain, ticket.as_deref(), if room.narrow { 2 } else { 3 });
        // O que está escondido no menu e pede atenção acende o botão dele.
        let hidden = list.iter().enumerate().filter(|(at, _)| !picked.contains(at)).map(|(_, (_, s, own))| self.shortcut_face(s, *own).action)
            .filter(|action| action.state() != TileState::Idle).max_by_key(|action| action.state() == TileState::Asking).map(|action| action.ink());
        let buttons: Vec<Button> = picked.iter().enumerate().map(|(place, &at)| {
            let (id, shortcut, own) = &list[at];
            let face = self.shortcut_face(shortcut, *own);
            let label = if *shortcut == Shortcut::Run && !face.running { shortcut.label() } else { face.label.clone() };
            // Estreito, "Finalizar ABC" não cabe: fica o verbo, e a dica diz o nome inteiro.
            let label = if room.narrow && place == 0 { label.split_whitespace().next().unwrap_or(&label).to_owned() } else { label };
            let ink = match face.action.state() { TileState::Idle if place == 0 => theme::accent_text(), TileState::Idle => theme::muted(), _ => face.action.ink() };
            let mark = (face.action.state() != TileState::Idle).then(|| face.action.ink());
            let run = shortcut.clone();
            dock_button(SharedString::from(format!("dock-{id}")), dock_icon(shortcut, face.running, 18., ink), label, place == 0, mark, cx)
                .tooltip(face.tip).disabled(face.disabled).when(face.missing, |el| el.opacity(0.55))
                .on_click(cx.listener(move |this, _, window, cx| this.run_shortcut(run.clone(), false, window, cx)))
        }).collect();
        let open = self.side.actions_open;
        let trigger = dock_button("dock-actions".into(), chrome::small_icon(IconName::LayoutGrid, 18., theme::muted()).into_any_element(), tr("side_actions"), false, hidden, cx).selected(open);
        let (view, menu_width) = (cx.entity(), room.inner());
        let tall = (f32::from(window.viewport_size().height) * 0.7).min(MENU_MAX);
        let menu = Popover::new("dock-actions-menu").anchor(Anchor::BottomRight).open(open).p(px(8.)).trigger_style(StyleRefinement::default().flex_1().min_w_0())
            .on_open_change({ let view = view.clone(); move |open, _, cx| view.update(cx, |this, cx| { this.side.actions_open = *open; cx.notify(); }) })
            .trigger(trigger)
            .content(move |_, _, cx| view.update(cx, |this, cx| this.render_actions_menu(menu_width, tall, cx)));
        div().flex_shrink_0().w_full().h(px(HEIGHT)).px(px(if room.narrow { 8. } else { 12. })).flex().items_center().gap(px(4.))
            .border_t_1().border_color(theme::border())
            .children(buttons.into_iter().map(|button| div().flex_1().min_w_0().child(button)))
            .child(popup::anchor(div().relative().flex_1().min_w_0(), crate::tour::anchors::SIDE_ACTIONS).child(menu)).into_any_element()
    }

    /// Todas as ações, separadas por onde cada uma roda.
    fn render_actions_menu(&self, width: f32, tall: f32, cx: &mut Context<Self>) -> AnyElement {
        let list = self.shown_shortcuts();
        let count = list.len();
        // "Nenhuma ação" só depois de as duas listas virem.
        let (key, failures) = (self.selected_key(), self.shortcut_failures());
        let read = matches!(self.side.shortcuts, Some(Ok(_))) && (self.open_read_only() || self.side.project.of(key.as_ref()).is_some());
        let empty = div().px(px(8.)).py(px(12.)).text_size(px(12.)).text_color(theme::muted());
        let columns = if width <= 360. { 1. } else { 2. };
        let mut groups: [(&str, Vec<Button>); 3] = [("side_actions_agent", Vec::new()), ("side_actions_hangar", Vec::new()), ("side_actions_computer", Vec::new())];
        for (id, shortcut, own) in list {
            let at = match shortcut { Shortcut::Send { .. } => 0, Shortcut::Shell { .. } => 2, _ => 1 };
            let face = self.shortcut_face(&shortcut, own);
            let ink = face.action.ink();
            let idle = face.action.state() == TileState::Idle;
            let spoken = if idle { face.label.clone() } else { format!("{} · {}", face.label, face.action.line()) };
            let body = div().w_full().min_w_0().flex().items_center().gap(px(8.)).text_left()
                .child(dock_icon(&shortcut, face.running, 16., ink))
                .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).child(face.label))
                .when(!idle, |el| el.child(div().flex_shrink_0().max_w(px(110.)).truncate().text_size(px(12.)).text_color(ink).child(face.action.line().to_owned())))
                .when(own, |el| el.child(chrome::small_icon(IconName::Folder, 13., theme::faint()).flex_shrink_0()))
                .when(face.action.hangar(), |el| el.child(chrome::small_icon(IconName::Globe, 13., theme::faint()).flex_shrink_0()));
            groups[at].1.push(super::parts::quiet_button(SharedString::from(format!("menu-{id}")), theme::text(), cx)
                .w_full().h(px(32.)).px(px(8.)).rounded(px(8.)).tooltip(face.tip).disabled(face.disabled).when(face.missing, |el| el.opacity(0.55))
                .accessibility_label(spoken).child(body)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.side.actions_open = false;
                    this.run_shortcut(shortcut.clone(), false, window, cx);
                    cx.notify();
                })));
        }
        let add = Button::new("side-shortcut-add").ghost().h(px(28.)).px(px(8.)).rounded(px(7.)).accessibility_label(tr("shortcuts_add"))
            .child(div().flex().items_center().gap(px(4.)).text_size(px(12.)).text_color(theme::muted()).child(chrome::small_icon(IconName::Plus, 14., theme::muted())).child(tr("side_action_new")))
            .on_click(cx.listener(|this, _, window, cx| {
                this.side.actions_open = false;
                this.open_settings(super::super::settings::Page::Shortcuts, window, cx);
            }));
        div().w(px(width - 16.)).flex().flex_col()
            .child(div().h(px(32.)).pl(px(8.)).flex().items_center().gap(px(8.))
                .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr("side_actions")))
                .child(div().flex_1().text_size(px(12.)).text_color(theme::faint()).child(count.to_string()))
                .child(add).child(self.transfer_menu_button(cx)))
            .child(div().id("dock-actions-list").max_h(px(tall - 32.)).overflow_y_scroll().flex().flex_col()
                .when(count == 0, |el| el.child(if failures.is_empty() { empty.child(tr(if read { "side_actions_none" } else { "shortcuts_loading" })) } else { empty.children(failures) }))
                .children(groups.into_iter().filter(|(_, rows)| !rows.is_empty()).map(|(title, rows)| div().w_full().flex().flex_col()
                    .child(div().px(px(8.)).pt(px(12.)).pb(px(4.)).text_size(px(12.)).line_height(px(16.)).font_weight(FontWeight::MEDIUM).text_color(theme::faint()).child(tr(title)))
                    .child(div().w_full().flex().flex_wrap().children(rows.into_iter().map(|row| div().w(relative(1. / columns)).min_w_0().child(row)))))))
            .into_any_element()
    }
}

/// Ícone em cima do nome; `mark` é o ponto de quem está rodando ou esperando.
fn dock_button(id: SharedString, icon: AnyElement, label: String, main: bool, mark: Option<Hsla>, cx: &App) -> Button {
    let (fill, ink) = if main { (theme::accent_dim(), theme::accent_text()) } else { (transparent_black(), theme::muted()) };
    let hover = if main { fill.blend(theme::accent().opacity(0.08)) } else { theme::hover() };
    Button::new(id).custom(ButtonCustomVariant::new(cx).color(fill).foreground(ink).hover(hover).active(hover))
        // O botão do kit dilui a cor do estado de repouso; o destaque da principal vai inteiro.
        .when(main, |el| el.bg(fill))
        .w_full().h(px(52.)).px(px(2.)).rounded(px(8.)).accessibility_label(label.clone())
        .child(div().relative().w_full().min_w_0().flex().flex_col().items_center().gap(px(4.))
            .child(div().relative().child(icon).children(mark.map(|color| div().absolute().top(px(-2.)).right(px(-5.)).size(px(7.)).rounded_full().bg(color))))
            .child(div().max_w_full().truncate().text_size(px(12.)).line_height(px(16.)).font_weight(if main { FontWeight::SEMIBOLD } else { FontWeight::NORMAL }).child(label)))
}

#[cfg(test)]
mod tests {
    use super::{Shortcut, opens_editor, picks};
    use crate::app::side::parse_shortcuts;

    fn list() -> Vec<Shortcut> {
        parse_shortcuts(r#"[{"id":"a","type":"send_text","label":"Orquestrar Auto","text":"x"},{"id":"b","type":"send_text","label":"Finalizar Abc","text":"y"},
            {"id":"c","type":"shell","label":"VScode","command":"/usr/bin/code ."},{"id":"d","type":"shell","label":"Decode","command":"decode x"}]"#)
            .into_iter().chain([Shortcut::Run, Shortcut::Terminal, Shortcut::Browser]).collect()
    }

    fn names(list: &[Shortcut], ticket: Option<&str>, room: usize) -> Vec<String> { picks(&list.iter().collect::<Vec<_>>(), ticket, room).into_iter().map(|at| list[at].label()).collect() }

    #[test]
    fn the_main_action_follows_the_ticket_and_the_usual_ones_come_next() {
        crate::i18n::english_in_this_thread(false);
        let list = list();
        assert_eq!(names(&list, Some("ABC-12"), 3), ["Finalizar Abc", "Terminal", "Navegador", "VScode"]);
        assert_eq!(names(&list, None, 3), ["Rodar", "Terminal", "Navegador", "VScode"]);
        assert_eq!(names(&list, Some("XYZ-1"), 2), ["Rodar", "Terminal", "Navegador"], "ticket sem atalho que o cite");
    }

    #[test]
    fn an_editor_path_in_quotes_is_still_an_editor() {
        let editor = |command: &str| {
            let raw = serde_json::json!([{"id": "a", "type": "shell", "label": "x", "command": command}]).to_string();
            opens_editor(&parse_shortcuts(&raw)[0])
        };
        assert!(editor(r#""C:\Program Files\Microsoft VS Code\Code.exe" ."#) && editor("'/opt/my apps/zed' .") && editor("\"/usr/bin/code\" ."));
        assert!(!editor(r#""/opt/code tools/run" ."#) && !editor("\""));
    }

    #[test]
    fn missing_shortcuts_give_their_place_to_the_list_order() {
        let list: Vec<Shortcut> = list().into_iter().take(4).collect();
        assert_eq!(names(&list, None, 3), ["Orquestrar Auto", "VScode", "Finalizar Abc", "Decode"]);
        assert!(picks(&[], None, 3).is_empty());
    }
}
