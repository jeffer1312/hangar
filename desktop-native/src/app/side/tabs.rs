//! As abas do painel de estado numa linha só: a que não cabe vai para o "…", e a escolhida fica sempre à vista.
use super::*;
use super::parts::{self, Room};
use crate::app::activity::web;
use crate::app::agent_group::text_width;
use crate::app::sidebar::Target;

const HEIGHT: f32 = 44.;
const TEXT: f32 = 13.;
/// O ícone da aba escolhida com o vão até o rótulo, o selo da Revisão e o × de quem fecha.
const LEAD: f32 = 22.;
const BADGE: f32 = 30.;
const CLOSE: f32 = 26.;
/// O título da conversa de um subagente corta aqui.
const NAME_MAX: f32 = 150.;
const MORE: f32 = 28.;

#[derive(Clone, PartialEq)]
enum Place { Tab(SideTab), Agent(Target) }

#[derive(Clone)]
struct Item { id: &'static str, label: String, icon: IconName, place: Place, anchor: Option<&'static str>, closes: Option<&'static str> }

impl Item {
    fn new(id: &'static str, label: String, icon: IconName, tab: SideTab) -> Self { Self { id, label, icon, place: Place::Tab(tab), anchor: None, closes: None } }
}

/// Quais abas ficam à vista: as primeiras que cabem na ordem, com a escolhida sempre entre elas.
fn fit_tabs(widths: &[f32], chosen: Option<usize>, gap: f32, room: f32) -> Vec<usize> {
    let mut left = room - chosen.map_or(0., |at| widths[at]);
    let mut shown = Vec::new();
    let mut full = false;
    for (at, width) in widths.iter().enumerate() {
        if Some(at) == chosen { shown.push(at); continue; }
        full |= width + gap > left;
        if full { continue; }
        left -= width + gap;
        shown.push(at);
    }
    shown
}

/// O título cede para o ícone e o × da aba do subagente caberem na linha.
fn name_max(limit: f32) -> f32 { NAME_MAX.min(limit - LEAD - CLOSE).max(0.) }

impl Hangar {
    fn state_tabs(&self) -> Vec<Item> {
        let session = self.selected.as_ref();
        let readable = session.is_some_and(|s| s.readable());
        let own = readable && !self.open_read_only();
        let first = if session.is_some_and(SessionInfo::orq) { tr_shared("orq_tab_title", &[]) } else { tr("side_context") };
        let questions = self.question_tab_count();
        let mut tabs = vec![Item::new("side-tab-context", first, IconName::PanelsTopLeft, SideTab::Context)];
        if questions > 0 {
            tabs.push(Item { anchor: Some(crate::tour::anchors::SIDE_QUESTIONS), ..Item::new("side-tab-questions", format!("{} · {questions}", tr("questions_tab")), IconName::MessageCircleQuestionMark, SideTab::Questions) });
        }
        if readable { tabs.push(Item::new("side-tab-files", web("arq_aba"), IconName::Folder, SideTab::Files)); }
        if readable && session.is_some_and(super::super::sidebar::has_git) { tabs.push(Item::new("side-tab-git", web("git_coluna_abrir"), IconName::GitBranch, SideTab::Git)); }
        if self.work_review_tab_shown() {
            tabs.push(Item { anchor: Some(crate::tour::anchors::SIDE_REVIEW), ..Item::new("side-tab-review", tr_shared("work_review_tab", &[]), IconName::FileDiff, SideTab::Review) });
        }
        if self.has_activity() { tabs.push(Item::new("side-tab-activity", self.background_label(), IconName::ListChecks, SideTab::Activity)); }
        if own { tabs.push(Item { anchor: Some(crate::tour::anchors::SIDE_MEDIA), ..Item::new("side-tab-media", tr("media_tab"), IconName::Image, SideTab::Media) }); }
        if self.side_key().is_some_and(|key| self.side.browser_open.contains(&key)) {
            tabs.push(Item { closes: Some("browser_close"), ..Item::new("side-tab-browser", tr("browser"), IconName::Globe, SideTab::Browser) });
        }
        if self.ports_tab_open() { tabs.push(Item { closes: Some("ports_close"), ..Item::new("side-tab-ports", tr("ports_title"), IconName::Plug, SideTab::Ports) }); }
        if let Some((target, (_, title))) = self.linked_tab().cloned().zip(self.linked_tab_face()) {
            tabs.push(Item { id: "side-tab-subagent", label: title, icon: IconName::Bot, place: Place::Agent(target), anchor: None, closes: Some("subagent_close_tab") });
        }
        tabs
    }

    fn choose_state_tab(&mut self, place: &Place, window: &mut Window, cx: &mut Context<Self>) {
        match place { Place::Tab(tab) => self.choose_side_tab(*tab, window, cx), Place::Agent(target) => self.show_linked_tab(target.clone(), cx) }
    }

    fn close_state_tab(&mut self, place: &Place, window: &mut Window, cx: &mut Context<Self>) {
        match place {
            Place::Tab(SideTab::Browser) => self.close_browser(window, cx),
            Place::Tab(SideTab::Ports) => self.close_ports(cx),
            Place::Agent(_) => self.close_linked_tab(window, cx),
            Place::Tab(_) => {}
        }
    }

    /// `extra` é a largura que outra peça da mesma linha já tomou.
    pub(super) fn render_state_tabs(&self, width: f32, extra: Option<(Div, f32)>, window: &Window, cx: &mut Context<Self>) -> Div {
        let room = Room::new(width);
        let gap = if room.narrow { 16. } else { 20. };
        let tabs = self.state_tabs();
        let current = if self.linked_tab_shown().is_some() { tabs.iter().position(|item| matches!(item.place, Place::Agent(_))) }
            else if self.subagent_tab_open() || self.side_menu_shown() { None }
            else { let tab = Place::Tab(self.side_tab()); tabs.iter().position(|item| item.place == tab) };
        let mut badge = self.work_review_tab_badge(cx);
        let taken = extra.as_ref().map_or(0., |(_, width)| width + gap);
        let limit = room.inner() - MORE - gap - taken;
        let widths: Vec<f32> = tabs.iter().enumerate().map(|(at, item)| {
            let text = text_width(&item.label, TEXT, window).ceil();
            let text = if matches!(item.place, Place::Agent(_)) { text.min(name_max(limit)) } else { text };
            text + if Some(at) == current { LEAD } else { 0. } + if item.closes.is_some() { CLOSE } else { 0. }
                + if badge.is_some() && item.place == Place::Tab(SideTab::Review) { BADGE } else { 0. }
        }).collect();
        let shown = fit_tabs(&widths, current, gap, limit);
        let hidden: Vec<Item> = tabs.iter().enumerate().filter(|(at, _)| !shown.contains(at)).map(|(_, item)| item.clone()).collect();
        let row = div().id("side-tabs").role(Role::TabList).aria_label(tr("side_tabs")).flex_1().min_w_0().h_full().flex().gap(px(gap))
            .children(shown.into_iter().map(|at| {
                let item = &tabs[at];
                let badge = if item.place == Place::Tab(SideTab::Review) { badge.take() } else { None };
                self.render_state_tab(item, Some(at) == current, badge, name_max(limit), cx)
            }));
        div().flex_shrink_0().w_full().h(px(HEIGHT)).px(px(room.pad())).flex().items_center().gap(px(gap)).border_b_1().border_color(theme::border())
            .child(row).children(extra.map(|(slot, _)| slot)).child(self.render_tabs_menu(hidden, cx))
    }

    fn render_state_tab(&self, item: &Item, selected: bool, badge: Option<AnyElement>, name_max: f32, cx: &mut Context<Self>) -> Div {
        let (place, closing) = (item.place.clone(), item.place.clone());
        let agent = matches!(item.place, Place::Agent(_));
        let lead = selected.then(|| match self.linked_tab_face().filter(|_| agent) {
            Some((provider, _)) => chrome::provider_glyph(&provider, 16.).into_any_element(),
            None => chrome::small_icon(item.icon.clone(), 16., theme::accent_text()).into_any_element(),
        });
        let close = item.closes.map(|key| {
            let label = if agent { tr_shared(key, &[]) } else { tr(key) };
            let spoken = if agent { format!("{label}: {}", item.label) } else { label.clone() };
            Button::new(SharedString::from(format!("{}-close", item.id))).ghost().xsmall().icon(IconName::Close).tooltip(label).accessibility_label(spoken)
                .on_click(cx.listener(move |this, _, window, cx| { cx.stop_propagation(); this.close_state_tab(&closing, window, cx); }))
        });
        let button = parts::quiet_button(item.id, if selected { theme::text() } else { theme::muted() }, cx)
            .h(px(28.)).px(px(6.)).mx(px(-6.)).rounded(px(6.)).role(Role::Tab).aria_selected(selected).accessibility_label(item.label.clone())
            .child(div().flex().items_center().gap(px(6.)).children(lead)
                .child(div().when(agent, |el| el.max_w(px(name_max))).truncate().text_size(px(TEXT)).line_height(px(20.)).font_weight(FontWeight::MEDIUM).child(item.label.clone()))
                .children(badge).children(close))
            .on_click(cx.listener(move |this, _, window, cx| this.choose_state_tab(&place, window, cx)));
        let slot = div().relative().flex_shrink_0().h_full().flex().items_center().child(button)
            .when(selected, |el| el.child(div().absolute().left_0().right_0().bottom_0().h(px(2.)).rounded_full().bg(theme::accent())));
        match item.anchor { Some(id) => popup::anchor(slot, id), None => slot }
    }

    /// O "…": as abas que não couberam, a aba nova, a releitura e o recolher.
    fn render_tabs_menu(&self, hidden: Vec<Item>, cx: &mut Context<Self>) -> Div {
        let (weak, tools, own) = (cx.weak_entity(), self.side_tools(), !self.open_read_only());
        // Pergunta esperando resposta não some atrás do menu sem sinal.
        let waiting = hidden.iter().any(|item| item.place == Place::Tab(SideTab::Questions));
        let anchors: Vec<&'static str> = hidden.iter().filter_map(|item| item.anchor).collect();
        let button = chrome::icon_button("side-more", IconName::Ellipsis, tr("side_more_tabs"), cx).size(px(MORE)).selected(self.side_menu_shown())
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let menu = hidden.iter().fold(super::super::sidebar::menu_style(menu), |menu, item| {
                    let (weak, place) = (weak.clone(), item.place.clone());
                    menu.item(PopupMenuItem::new(item.label.clone()).icon(item.icon.clone())
                        .on_click(move |_, window, cx| { let _ = weak.update(cx, |this, cx| this.choose_state_tab(&place, window, cx)); }))
                });
                let menu = if hidden.is_empty() { menu } else { menu.separator() };
                let act = |run: fn(&mut Self, &mut Context<Self>)| { let weak = weak.clone(); move |_: &ClickEvent, _: &mut Window, cx: &mut App| { let _ = weak.update(cx, |this, cx| run(this, cx)); } };
                let menu = if tools { menu.item(PopupMenuItem::new(tr("side_new_tab")).icon(IconName::Plus).on_click(act(|this, cx| this.toggle_side_menu(cx)))) } else { menu };
                let menu = if own { menu.item(PopupMenuItem::new(tr("side_files_reload")).icon(IconName::RefreshCw).on_click(act(|this, cx| this.reread_side(cx)))) } else { menu };
                menu.item(PopupMenuItem::new(tr("side_hide")).icon(IconName::PanelRight).on_click(act(|this, cx| this.toggle_side(cx))))
            });
        anchors.into_iter().fold(div().relative().flex_shrink_0().mr(px(-6.)).child(button), |el, id| popup::anchor(el, id))
            .when(waiting, |el| el.child(div().absolute().top(px(2.)).right(px(2.)).size(px(7.)).rounded_full().bg(theme::warning())))
    }
}

#[cfg(test)]
mod tests {
    use super::{CLOSE, LEAD, NAME_MAX, fit_tabs, name_max};

    #[test]
    fn a_long_agent_title_shrinks_before_the_close_button_leaves_the_row() {
        assert_eq!(name_max(400.), NAME_MAX);
        assert_eq!(name_max(169.) + LEAD + CLOSE, 169.);
    }

    #[test]
    fn tabs_that_do_not_fit_leave_in_order_and_the_chosen_one_stays() {
        let widths = [80., 60., 30., 120., 40.];
        assert_eq!(fit_tabs(&widths, Some(0), 20., 420.), [0, 1, 2, 3, 4]);
        assert_eq!(fit_tabs(&widths, Some(0), 20., 300.), [0, 1, 2], "a que vem depois da cortada não pula na frente dela");
        assert_eq!(fit_tabs(&widths, Some(4), 20., 200.), [0, 4]);
        assert_eq!(fit_tabs(&widths, Some(3), 20., 90.), [3], "mais larga que a linha, ainda aparece");
        assert_eq!(fit_tabs(&widths, None, 20., 105.), [0]);
    }
}
