//! Editor das linhas das sessões: caixa sobre a conversa, com a barra e as abas de verdade à vista, mudando na hora.
use super::*;
use crate::row_layout::{self, AccountLook, GroupLines, Height, Item as RowItem, ItemKind, LabelLook, MarkSize, PIECE_GROUPS, Preset, Refusal, RowOption, Slot, StateShow, SummaryLook, TimeLook, View, ViewLayout};
use gpui_kit::{base::AccordionTrigger, component::switch::Switch};

const WIDTH: f32 = 560.;
/// Quanto a frase de recusa ou de aviso fica no rodapé.
const NOTICE: Duration = Duration::from_millis(2600);
/// Quanto o ajuste fica marcado depois de um clique na peça da prévia.
const HIT: Duration = Duration::from_millis(1200);

/// A peça arrastada: de que vista e de onde saiu.
#[derive(Clone)]
pub(crate) struct RowDrag { view: View, from: (Slot, usize), label: String }

/// O que acompanha o ponteiro durante o arrasto: o nome da peça num chip.
pub(crate) struct RowDragChip { label: String }

impl Render for RowDragChip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().px(px(10.)).py(px(4.)).rounded(px(8.)).bg(theme::raised()).border_1().border_color(theme::accent())
            .shadow(theme::popover_shadow()).text_size(px(12.5)).text_color(theme::text()).child(self.label.clone())
    }
}

fn item_name(kind: ItemKind) -> String { tr(&format!("row_layout_item_{}", kind.key())) }

fn look_name(item: RowItem) -> Option<String> {
    let key = match item {
        RowItem::Account(AccountLook::DotAndName) => "dot_and_name", RowItem::Account(AccountLook::DotOnly) => "dot_only",
        RowItem::Time(TimeLook::Short) => "short", RowItem::Time(TimeLook::Clock) => "clock",
        RowItem::Summary(SummaryLook::OneLine) => "one_line", RowItem::Summary(SummaryLook::TwoLines) => "two_lines",
        RowItem::Machine(look) | RowItem::Folder(look) | RowItem::Branch(look) => match look {
            LabelLook::IconAndName => "icon_and_name", LabelLook::NameOnly => "name_only", LabelLook::IconOnly => "icon_only",
        },
        _ => return None,
    };
    Some(tr(&format!("row_layout_look_{key}")))
}

fn slot_names(view: View, slot: Slot) -> (String, Option<String>) {
    let (name, sub) = match slot {
        Slot::Line1 => ("line1", Some("line1_sub")), Slot::Line2 => ("line2", None), Slot::Line3 => ("line3", None),
        Slot::Line4 => ("line4", Some("extra_sub")), Slot::Line5 => ("line5", Some("extra_sub")),
        Slot::Main => ("main", None), Slot::Below => ("below", None), Slot::Plate => ("plate", Some("plate_sub")),
        Slot::Hidden => ("hidden", Some(if view == View::Tabs { "hidden_tabs_sub" } else { "hidden_sub" })),
    };
    (tr(&format!("row_layout_slot_{name}")), sub.map(|s| tr(&format!("row_layout_slot_{s}"))))
}

fn refusal_text(view: View, refusal: Refusal) -> String {
    match refusal {
        Refusal::NameAlwaysShows => tr("row_layout_refused_name"),
        Refusal::NameStaysInTab => tr("row_layout_refused_tab"),
        Refusal::PlateTakesMachineAndAccount | Refusal::UnknownSlot => tr("row_layout_refused_plate"),
        Refusal::LineFull(n) => tr(if view.is_list() { "row_layout_refused_full_sidebar" } else { "row_layout_refused_full_tabs" })
            .replace("{n}", &n.to_string()),
    }
}

fn new_tag() -> Div { div().flex_shrink_0().text_size(px(11.)).text_color(theme::accent_text()).child(tr("row_layout_new")) }

/// Um botão pequeno de escolha, marcado quando é o de agora.
fn choice(id: String, label: String, spoken: String, on: bool, cx: &App) -> Button {
    Button::new(SharedString::from(id)).xsmall().label(label).accessibility_label(spoken).selected(on)
        .custom(ButtonCustomVariant::new(cx).color(if on { theme::accent_dim() } else { transparent_black() })
            .foreground(if on { theme::accent_text() } else { theme::muted() }).hover(theme::hover()).active(theme::hover()))
}

impl Hangar {
    /// Sai da página de Configurações para a barra e as abas aparecerem atrás do editor.
    pub(in crate::app) fn open_row_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = appearance::get().navigation.row_view();
        self.close_settings(window, cx);
        self.settings_ui.row_editor = Some(view);
        cx.notify();
    }

    /// O atalho do editor na própria barra (lateral ou de abas): é ali que a dica do tour aponta.
    pub(in crate::app) fn row_editor_button(&self, id: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let open = self.settings_ui.row_editor.is_some();
        popup::anchor(div().flex_shrink_0().child(chrome::icon_button(id, IconName::SlidersHorizontal, tr("settings_row_layout_open"), cx).selected(open)
            .on_click(cx.listener(|this, _, window, cx| if this.settings_ui.row_editor.is_some() { this.close_row_editor(cx) } else { this.open_row_editor(window, cx) }))),
            crate::tour::anchors::ROW_LAYOUT).into_any_element()
    }

    fn close_row_editor(&mut self, cx: &mut Context<Self>) {
        self.settings_ui.row_editor = None;
        self.settings_ui.row_flash = None;
        self.settings_ui.row_notice = None;
        self.redraw(panes::Area::Nav, cx);
        cx.notify();
    }

    fn row_notice(&mut self, text: String, cx: &mut Context<Self>) {
        let at = Instant::now();
        self.settings_ui.row_notice = Some((text, at));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTICE).await;
            let _ = this.update(cx, |this, cx| if this.settings_ui.row_notice.as_ref().is_some_and(|(_, t)| *t == at) { this.settings_ui.row_notice = None; cx.notify(); });
        }).detach();
    }

    /// Aplica uma mudança do editor: grava, faz a peça brilhar e avisa quando ela não tem onde aparecer.
    fn edit_rows(&mut self, view: View, edit: impl FnOnce(&mut row_layout::ViewLayout) -> Result<Option<ItemKind>, Refusal>, cx: &mut Context<Self>) {
        let mut next = row_layout::get();
        let piece = match edit(next.view_mut(view)) {
            Ok(piece) => piece,
            Err(refusal) => return self.row_notice(refusal_text(view, refusal), cx),
        };
        let hidden = piece.is_some_and(|kind| next.view(view).find(kind).is_some_and(|(slot, _)| slot == Slot::Hidden));
        let change = self.apply_row_layout(next, piece, cx);
        self.settings_ui.row_flash = piece.filter(|_| !hidden).map(|_| (change, Instant::now()));
        if let Some(kind) = piece {
            let multi = self.multi_server();
            let shown = self.ungrouped_tab_targets().iter().filter_map(|t| self.target_session(t).map(|s| (t, s)))
                .any(|(t, s)| row_pieces::has_data(kind, s, multi) || kind == ItemKind::Children && !super::sidebar::close_children_of(&[(t.server.as_str(), self.sessions_of(&t.server))], t).is_empty());
            let key = if hidden { if view == View::Tabs { "row_layout_left_tabs" } else { "row_layout_left_sidebar" } } else { "row_layout_no_session_has" };
            if hidden || !shown { self.row_notice(tr(key).replace("{piece}", &item_name(kind)), cx); }
        }
        // A barra guardada desenha a cada quadro enquanto a peça brilha; terminado, volta a ser guardada.
        self.redraw(panes::Area::Nav, cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(row_pieces::FLASH).await;
            let _ = this.update(cx, |this, cx| { this.redraw(panes::Area::Nav, cx); cx.notify(); });
        }).detach();
        cx.notify();
    }

    /// Liga ou desliga uma melhoria da lista na vista; grava pelo mesmo caminho das peças.
    fn set_row_option(&mut self, view: View, option: RowOption, on: bool, cx: &mut Context<Self>) {
        let mut next = row_layout::get();
        if !next.set_option(view, option, on) { return; }
        self.apply_row_layout(next, None, cx);
        self.redraw(panes::Area::Nav, cx);
    }

    /// As melhorias que a vista oferece, cada uma com o interruptor dela, e o "Ligar tudo" de todas as vistas.
    fn row_options_section(&self, view: View, layout: &row_layout::RowLayout, cx: &mut Context<Self>) -> Div {
        let current = layout.view(view).options;
        let all_on = View::ALL.into_iter().all(|v| RowOption::enabled_together(v).all(|o| layout.view(v).options.get(o)));
        let enable_all = Button::new("row-editor-options-all").outline().xsmall().label(tr_shared("row_options_enable_all", &[])).disabled(all_on)
            .on_click(cx.listener(|this, _, _, cx| {
                let mut next = row_layout::get();
                next.enable_all_options();
                this.apply_row_layout(next, None, cx);
                this.redraw(panes::Area::Nav, cx);
            }));
        let rows: Vec<AnyElement> = RowOption::offered(view).iter().map(|&option| {
            let key = option.key();
            let title = tr_shared(&format!("row_option_{key}"), &[]);
            div().flex().items_center().gap(px(10.)).py(px(4.))
                .child(div().flex_1().min_w_0().flex().flex_col()
                    .child(div().flex().items_center().gap(px(6.)).text_size(px(12.5)).child(title.clone()).when(option == RowOption::WaitingOnTop, |el| el.child(new_tag())))
                    .child(div().text_size(px(11.)).text_color(theme::faint()).whitespace_normal().child(tr_shared(&format!("row_option_{key}_hint"), &[]))))
                .child(Switch::new(SharedString::from(format!("row-option-{view:?}-{key}"))).checked(current.get(option)).accessibility_label(title)
                    .on_click(cx.listener(move |this, on: &bool, _, cx| this.set_row_option(view, option, *on, cx))))
                .into_any_element()
        }).collect();
        div().flex().flex_col().gap(px(2.)).child(div().flex().justify_end().child(enable_all)).children(rows)
    }

    /// Uma seção do editor que abre e fecha, com quantas peças dela estão à vista.
    fn row_section(&self, key: &'static str, count: Option<(usize, usize)>, content: impl FnOnce(&Self, &mut Context<Self>) -> Div, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let open = self.settings_ui.row_open.contains(key);
        let title = tr(&format!("row_layout_group_{key}"));
        let count = count.map(|(n, total)| tr("row_layout_count").replace("{n}", &n.to_string()).replace("{total}", &total.to_string()));
        let id = SharedString::from(format!("row-section-{key}"));
        let focus = window.use_keyed_state(SharedString::from(format!("{id}-focus")), cx, |_, cx| cx.focus_handle().tab_stop(true)).read(cx).clone();
        let spoken = match &count { Some(count) => format!("{title} · {count}"), None => title.clone() };
        let weak = cx.entity().downgrade();
        let head = AccordionTrigger::new(id).open(open).track_focus(&focus).aria_label(spoken)
            .h(px(36.)).px(px(4.)).rounded(px(8.)).border_1().border_color(transparent_black()).flex().items_center().gap(px(7.)).cursor_pointer()
            .hover(|el| el.bg(theme::hover())).focus_visible(|el| el.border_color(theme::accent_focus()))
            .child(chrome::small_icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 14., theme::faint()))
            .child(div().flex_1().min_w_0().text_size(px(13.)).child(title))
            .children(count.map(|count| div().flex_shrink_0().text_size(px(12.)).text_color(theme::faint()).child(count)))
            .on_change(move |_, _, _, cx| { let _ = weak.update(cx, |this, cx| {
                if !this.settings_ui.row_open.remove(key) { this.settings_ui.row_open.insert(key); }
                cx.notify();
            }); });
        let content = open.then(|| {
            let t = if window.last_input_was_keyboard() { 1. } else { motion::enter(SharedString::from(format!("row-section-{key}-in")), motion::FADE_QUICK, window, cx) };
            content(self, cx).pl(px(18.)).pr(px(4.)).pb(px(10.)).opacity(t)
        });
        div().border_t_1().border_color(theme::border()).py(px(2.)).child(head).children(content).into_any_element()
    }

    /// O ajuste de uma peça: o interruptor, a linha onde ela fica e o jeito dela.
    fn piece_setting(&self, view: View, kind: ItemKind, current: &ViewLayout, cx: &mut Context<Self>) -> AnyElement {
        let name = item_name(kind);
        let shown = current.shown_in(kind);
        let item = current.find(kind).and_then(|(slot, at)| current.items(slot).get(at).copied()).unwrap_or_else(|| kind.first());
        let lines: Vec<(Slot, String, String)> = if shown.is_none() { Vec::new() } else { current.slots.iter().map(|(slot, _)| *slot).filter(|slot| *slot != Slot::Hidden
            && (*slot != Slot::Plate || matches!(kind, ItemKind::Machine | ItemKind::Account))).map(|slot| {
                let n = match slot { Slot::Plate => None, Slot::Main | Slot::Line1 => Some(1), Slot::Below | Slot::Line2 => Some(2), Slot::Line3 => Some(3), Slot::Line4 => Some(4), _ => Some(5) };
                match n {
                    Some(n) => (slot, tr("row_layout_line_short").replace("{n}", &n.to_string()), tr("row_layout_line_label").replace("{piece}", &name).replace("{n}", &n.to_string())),
                    None => (slot, tr("row_layout_edge_short"), tr("row_layout_edge_label").replace("{piece}", &name)),
                }
            }).collect() };
        let line_buttons: Vec<Button> = lines.into_iter().map(|(slot, label, spoken)| choice(format!("row-line-{}-{slot:?}", kind.key()), label, spoken, shown == Some(slot), cx)
            .on_click(cx.listener(move |this, _, _, cx| this.edit_rows(view, |v| v.place(kind, slot).map(Some), cx)))).collect();
        let looks: Vec<Button> = item.looks().into_iter().enumerate().filter(|_| shown.is_some()).map(|(at, look)| {
            let label = look_name(look).unwrap_or_default();
            choice(format!("row-look-{}-{at}", kind.key()), label.clone(), format!("{name}: {label}"), look == item, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.edit_rows(view, |v| Ok(v.find(kind).and_then(|at| v.set_item(at, look))), cx)))
        }).collect();
        let hit = self.settings_ui.row_hit.is_some_and(|(piece, at)| piece == kind && at.elapsed() < HIT);
        div().relative().px(px(6.)).py(px(4.)).rounded(px(8.)).flex().flex_col().gap(px(2.)).when(hit, |el| el.bg(theme::accent_dim()))
            .when(hit, |el| el.child(reveal_here(self.settings_ui.row_scroll.clone(), self.settings_ui.row_reveal.clone())))
            .child(div().flex().items_center().gap(px(10.))
                .child(div().flex_1().min_w_0().flex().flex_col()
                    .child(div().text_size(px(12.5)).child(name.clone()))
                    .child(div().min_w_0().truncate().text_size(px(11.)).text_color(theme::faint()).child(self.sample_text(item))))
                .child(div().flex_shrink_0().flex().gap(px(2.)).children(line_buttons))
                .child(Switch::new(SharedString::from(format!("row-piece-{view:?}-{}", kind.key()))).checked(shown.is_some()).accessibility_label(name)
                    .on_click(cx.listener(move |this, on: &bool, _, cx| { let on = *on; this.edit_rows(view, |v| v.show(view, kind, on).map(Some), cx) }))))
            .when(looks.len() > 1, |el| el.child(div().flex().flex_wrap().gap(px(2.)).children(looks)))
            .into_any_element()
    }

    /// O exemplo de cada peça, na prévia e embaixo do nome dela no ajuste.
    fn sample_text(&self, item: RowItem) -> String {
        match item {
            RowItem::Number => "7".into(), RowItem::Name => tr("row_layout_sample_name"), RowItem::NoTerminal => tr("create_mode_headless"),
            RowItem::Badges => "24/12 04:00".into(), RowItem::Group => "ABC-123".into(), RowItem::Review => tr("row_layout_sample_review"),
            RowItem::Questions => "? 2".into(), RowItem::Orphan => orphan_label("abc-lead"), RowItem::Engine => "⚙ GLM".into(), RowItem::Sync => "↑1 ↓4".into(),
            RowItem::Diff => "+34 −9".into(), RowItem::ContextPercent => "20%".into(), RowItem::Spacer => String::new(),
            RowItem::Account(_) => tr("row_layout_sample_account"),
            RowItem::Time(TimeLook::Short) => tr("row_layout_look_short"), RowItem::Time(TimeLook::Clock) => tr("row_layout_look_clock"),
            RowItem::Summary(_) => tr("row_layout_sample_summary"), RowItem::Machine(_) => tr("row_layout_sample_machine"),
            RowItem::Folder(_) => "hangar".into(), RowItem::Branch(_) => "fix/macos-server-tests".into(), RowItem::Model => tr("row_layout_sample_model"),
            RowItem::Plan => "3/7".into(), RowItem::Loop => "↻ 2/10".into(), RowItem::Limit => tr("side_limited_until").replace("{reset}", "18:00"),
            RowItem::Dirty => "● 3".into(), RowItem::WorkingTime => side::ago(480.), RowItem::Waiting => format!("? {}", side::ago(300.)),
            RowItem::Children => tr("row_layout_children_n").replace("{n}", "3"), RowItem::Ports => ":5173".into(), RowItem::Queue => "⏳ 2".into(),
            RowItem::Cost => self.money(1.8),
        }
    }

    /// A linha de exemplo montada como a de verdade, pelas mesmas faixas; tocar numa peça leva ao ajuste dela.
    fn row_preview(&self, view: View, current: &ViewLayout, cx: &mut Context<Self>) -> AnyElement {
        let mut parts = row_pieces::Parts::default();
        for item in current.slots.iter().filter(|(slot, _)| *slot != Slot::Hidden).flat_map(|(_, items)| items.iter().copied()).filter(|i| *i != RowItem::Spacer) {
            let (kind, text) = (item.kind(), self.sample_text(item));
            let id = SharedString::from(format!("row-preview-{}", kind.key()));
            let part = |color: Hsla| row_pieces::small(text.clone(), color).into_any_element();
            let piece = match item {
                RowItem::Name => { parts.put(kind, Some(row_pieces::name_box(&text).child(div().min_w_0().truncate().text_color(theme::text()).font_weight(FontWeight::MEDIUM).child(text)))); continue; }
                RowItem::Summary(_) => div().text_xs().text_color(theme::muted()).child(text).into_any_element(),
                RowItem::NoTerminal => chrome::no_terminal_mark(12., theme::muted()).into_any_element(),
                RowItem::Badges => div().flex().items_center().gap(px(3.)).child(chrome::small_icon(IconName::Clock, 10., theme::muted())).child(part(theme::muted())).into_any_element(),
                RowItem::Machine(look) => row_pieces::label(SharedString::from("row-preview-machine-look"), IconName::House, text, look, 12., theme::accent()),
                RowItem::Folder(look) => row_pieces::label(SharedString::from("row-preview-folder-look"), IconName::Folder, text, look, 12., theme::faint()),
                RowItem::Branch(look) => row_pieces::label(SharedString::from("row-preview-branch-look"), IconName::GitBranch, text, look, 12., theme::faint()),
                RowItem::Account(look) => account_part("row-preview-account-look".into(), text, theme::accent(), look),
                RowItem::Diff => div().flex().gap(px(6.)).text_size(px(10.5)).child(div().text_color(theme::success()).child("+34")).child(div().text_color(theme::removed()).child("−9")).into_any_element(),
                RowItem::Orphan => badge(text, theme::muted()).into_any_element(),
                RowItem::Plan => div().flex().items_center().gap(px(3.)).child(chrome::small_icon(IconName::ListChecks, 11., theme::faint())).child(part(theme::muted())).into_any_element(),
                RowItem::Engine => row_pieces::small(text, theme::accent()).font_weight(FontWeight::SEMIBOLD).into_any_element(),
                RowItem::Questions | RowItem::Dirty => part(theme::warning()),
                RowItem::Waiting => part(theme::waiting()),
                RowItem::Limit => part(theme::limited()),
                RowItem::Loop | RowItem::Ports | RowItem::Sync => part(theme::accent()),
                RowItem::Time(_) | RowItem::WorkingTime | RowItem::ContextPercent => part(theme::faint()),
                _ => part(theme::muted()),
            };
            parts.put(kind, Some(div().id(id).min_w_0().cursor_pointer().rounded(px(4.)).hover(|el| el.bg(theme::hover()))
                .focusable().tab_stop(true).focus_visible(|el| el.bg(theme::hover())).role(Role::Button).aria_label(item_name(kind)).child(piece)
                .on_click(cx.listener(move |this, _, _, cx| this.jump_to_piece(kind, cx)))));
        }
        parts.yield_to_name(current);
        let sample = SessionInfo { name: tr("row_layout_sample_name"), state: "working".into(), provider: "claude".into(), ..Default::default() };
        let mark = current.mark.side(if view.is_list() { 20. } else { 22. }, 14.).map(|size| {
            let look = row_pieces::look_for(current.state, &sample).calm(theme::inset(), 1., current.state == StateShow::BadgeOnMark);
            let mark = chrome::session_avatar(&look, size, Some((0., 0.))).into_any_element();
            if current.ring { session_tabs::with_context_ring(ring_seat(mark, size + 4.), Some(chrome::ContextLevel::plain(20.)), size + 4.) } else { mark }
        });
        let spinner = chrome::ring_canvas(14., 11., 1.5, [(0., 0.25, theme::accent())]).into_any_element();
        let end = row_pieces::state_end(current.state, &sample, false, Some(spinner));
        let mut lines = row_pieces::assemble(current, parts, self.row_flash());
        // A plaquinha fica em cima da borda da aba, fora das linhas.
        let plate = lines.iter().position(|l| l.slot == Slot::Plate).map(|at| lines.remove(at));
        if let Some((end, first)) = end.zip(lines.first_mut()) { first.elements.push(end); }
        let text = session_row_text().children(lines.into_iter().map(|line| sidebar_line(match line.slot { Slot::Main => Slot::Line1, Slot::Below => Slot::Line2, slot => slot }, false).children(line.elements)));
        let row = div().relative().w_full().flex().items_start().gap(px(10.)).children(mark).child(text)
            .when(!view.is_list(), |el| el.max_w(px(330.)).mx_auto().mt(px(8.)).px(px(10.)).pt(px(12.)).pb(px(9.)).rounded(px(10.)).border_1().border_color(theme::border_strong())
                .children(plate.filter(|p| !p.elements.is_empty()).map(|p| div().absolute().top(px(-9.)).left(px(12.)).h(px(18.)).px(px(6.)).rounded(px(5.)).bg(theme::raised())
                    .flex().items_center().gap(px(8.)).text_size(px(11.)).children(p.elements))));
        div().id("row-editor-preview").role(Role::Group).aria_label(tr("row_layout_preview")).min_h(px(84.)).p(px(12.)).rounded(px(12.)).bg(theme::inset())
            .flex().items_center().child(row).into_any_element()
    }

    /// Abre a seção da peça, rola até o ajuste dela e o marca por um instante.
    fn jump_to_piece(&mut self, kind: ItemKind, cx: &mut Context<Self>) {
        let Some((group, _)) = PIECE_GROUPS.iter().find(|(_, kinds)| kinds.contains(&kind)) else { return };
        let at = Instant::now();
        let ui = &mut self.settings_ui;
        ui.row_arrange = false;
        ui.row_open.insert(group);
        ui.row_hit = Some((kind, at));
        ui.row_reveal.set(true);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HIT).await;
            let _ = this.update(cx, |this, cx| if this.settings_ui.row_hit.is_some_and(|(_, t)| t == at) { this.settings_ui.row_hit = None; cx.notify(); });
        }).detach();
        cx.notify();
    }

    pub(in crate::app) fn render_row_editor(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let layout = row_layout::get();
        let current = layout.view(view).clone();
        let navigation = appearance::get().navigation;
        let top = if navigation == Navigation::Tabs { 112. } else { 56. };
        let bottom = if navigation == Navigation::BottomTabs { 84. } else { 16. };
        let height = (f32::from(window.viewport_size().height) - top - bottom).max(320.);
        let header = div().h(px(44.)).flex_shrink_0().pl(px(16.)).pr(px(8.)).flex().items_center().gap_2().border_b_1().border_color(theme::border())
            .child(div().flex_1().text_sm().font_weight(FontWeight::SEMIBOLD).child(tr("row_layout_title")))
            .child(chrome::icon_button("row-editor-close", IconName::Close, tr("close"), cx).on_click(cx.listener(|this, _, _, cx| this.close_row_editor(cx))));
        let views = segmented("row-editor-view", &View::ALL.map(|v| tr(match v { View::Sidebar => "row_layout_view_sidebar", View::Conversations => "row_layout_view_conversations", View::Tabs => "row_layout_view_tabs" })),
            View::ALL.iter().position(|v| *v == view).unwrap_or(0), true,
            |this: &mut Hangar, index, _: &mut Window, cx| { this.settings_ui.row_editor = Some(View::ALL[index]); cx.notify(); }, cx);
        let arranging = self.settings_ui.row_arrange;
        let content = if arranging { self.row_lanes(view, &current, cx) } else { self.row_sections(view, &layout, window, cx) };
        let fixed = div().flex_shrink_0().px(px(16.)).pt(px(12.)).pb(px(8.)).flex().flex_col().gap(px(10.))
            .child(views).child(self.row_preview(view, &current, cx));
        let body = div().id("row-editor-scroll").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.settings_ui.row_scroll)
            // O conteúdo rola inteiro: na coluna com teto, os itens encolhiam.
            .child(content.px(px(16.)).pb(px(12.)));
        let notice = self.settings_ui.row_notice.as_ref().filter(|(_, at)| at.elapsed() < NOTICE).map(|(text, _)| text.clone());
        let footer = div().flex_shrink_0().px(px(16.)).py(px(10.)).flex().flex_col().gap(px(8.)).border_t_1().border_color(theme::border())
            .child(div().text_size(px(11.5)).text_color(if notice.is_some() { theme::warning() } else { theme::faint() })
                .child(notice.unwrap_or_else(|| tr("row_layout_device"))))
            .child(div().flex().items_center().gap_2()
                .child(Button::new("row-editor-arrange").outline().small().label(tr(if arranging { "row_layout_arrange_back" } else { "row_layout_arrange" }))
                    .on_click(cx.listener(|this, _, _, cx| { this.settings_ui.row_arrange = !this.settings_ui.row_arrange; cx.notify(); })))
                .child(div().flex_1())
                .child(Button::new("row-editor-reset").ghost().small().label(tr("row_layout_reset"))
                    .on_click(cx.listener(move |this, _, _, cx| { let mut next = row_layout::get(); next.reset(view); this.apply_row_layout(next, None, cx); this.redraw(panes::Area::Nav, cx); })))
                .child(Button::new("row-editor-done").primary().small().label(tr("row_layout_done"))
                    .on_click(cx.listener(|this, _, _, cx| this.close_row_editor(cx)))));
        div().id("row-editor").absolute().top(px(top)).right(px(16.)).w(px(WIDTH)).max_w_full().max_h(px(height))
            // Opaca: a conversa atrás não pode atravessar as faixas.
            .flex().flex_col().rounded(px(14.)).border_1().border_color(theme::border_strong()).bg(theme::raised())
            .shadow(theme::popover_shadow()).overflow_hidden().occlude()
            .child(header).child(fixed).child(body).child(footer)
            .into_any_element()
    }

    /// O ajuste peça a peça: os modelos prontos, as peças por assunto, a aparência e o jeito da lista.
    fn row_sections(&self, view: View, layout: &row_layout::RowLayout, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let current = layout.view(view);
        let preset = current.preset(view).and_then(|p| Preset::ALL.iter().position(|x| *x == p)).unwrap_or(Preset::ALL.len());
        let presets = segments_where("row-editor-preset", &["lean", "balanced", "full", "own"].map(|key| tr_shared(&format!("row_preset_{key}"), &[])), &[], preset,
            &[true, true, true, preset == Preset::ALL.len()], false, tr("row_layout_own_hint"),
            move |this: &mut Hangar, index, _: &mut Window, cx| if let Some(preset) = Preset::ALL.get(index).copied() { this.edit_rows(view, |v| { v.apply_preset(view, preset); Ok(None) }, cx) }, cx);
        let mut out = div().flex().flex_col()
            .child(div().pb(px(8.)).text_size(px(12.5)).text_color(theme::muted()).child(tr("row_layout_desc")))
            .child(div().pb(px(10.)).flex().flex_col().gap(px(6.)).child(div().text_size(px(12.)).text_color(theme::muted()).child(tr_shared("row_preset_title", &[]))).child(div().flex().child(presets)));
        for (key, kinds) in PIECE_GROUPS {
            let count = (kinds.iter().filter(|k| current.shown_in(**k).is_some()).count(), kinds.len());
            out = out.child(self.row_section(key, Some(count), |this, cx| div().flex().flex_col().gap(px(2.)).children(kinds.iter().map(|kind| this.piece_setting(view, *kind, current, cx)).collect::<Vec<_>>()), window, cx));
        }
        out.child(self.row_section("appearance", None, |this, cx| this.row_appearance(view, current, cx), window, cx))
            .child(self.row_section("list", None, |this, cx| this.row_options_section(view, layout, cx), window, cx))
    }

    /// As faixas de arrastar, com "+ Linha" e "+ Espaço".
    fn row_lanes(&self, view: View, current: &ViewLayout, cx: &mut Context<Self>) -> Div {
        let add_spacer = Button::new("row-editor-spacer").outline().xsmall().label(tr("row_layout_add_spacer"))
            .on_click(cx.listener(move |this, _, _, cx| this.edit_rows(view, |v| { v.add_spacer(view.slots()[0]); Ok(Some(ItemKind::Spacer)) }, cx)));
        // Só a lista ganha linha: a barra de abas tem altura fixa.
        let can_add_line = view.is_list() && row_layout::EXTRA_LINES.iter().any(|l| !current.slots.iter().any(|(s, _)| s == l));
        let add_line = can_add_line.then(|| Button::new("row-editor-line").outline().xsmall().label(tr("row_layout_add_line"))
            .on_click(cx.listener(move |this, _, _, cx| this.edit_rows(view, |v| { v.add_line(); Ok(None) }, cx))));
        let slots: Vec<AnyElement> = current.slots.iter().map(|(slot, items)| self.render_row_slot(view, *slot, items, cx)).collect();
        div().flex().flex_col().gap(px(10.))
            .child(div().flex().items_center().gap_2()
                .child(div().flex_1().min_w_0().text_size(px(11.5)).text_color(theme::faint()).child(tr("row_layout_hint")))
                .children(add_line)
                .child(add_spacer))
            .child(div().flex().flex_col().children(slots))
    }

    fn row_appearance(&self, view: View, current: &ViewLayout, cx: &mut Context<Self>) -> Div {
        let marks = [MarkSize::Large, MarkSize::Small, MarkSize::None];
        let states = [StateShow::Auto, StateShow::BadgeOnMark, StateShow::IconAtEnd, StateShow::Text];
        let lines = [GroupLines::Tree, GroupLines::Strip, GroupLines::None];
        let mark = segmented("row-editor-mark", &[tr("row_layout_mark_large"), tr("row_layout_mark_small"), tr("row_layout_mark_none")],
            marks.iter().position(|m| *m == current.mark).unwrap_or(0), true,
            move |this: &mut Hangar, index, _: &mut Window, cx| this.edit_rows(view, |v| { v.mark = marks[index]; Ok(None) }, cx), cx);
        let state = segmented("row-editor-state", &[tr("row_layout_state_auto"), tr("row_layout_state_badge"), tr("row_layout_state_end"), tr("row_layout_state_text")],
            states.iter().position(|s| *s == current.state).unwrap_or(0), true,
            move |this: &mut Hangar, index, _: &mut Window, cx| this.edit_rows(view, |v| { v.state = states[index]; Ok(None) }, cx), cx);
        let ring = segmented("row-editor-ring", &[tr("row_layout_ring_off"), tr("row_layout_ring_on")], current.ring as usize, true,
            move |this: &mut Hangar, index, _: &mut Window, cx| this.edit_rows(view, |v| { v.ring = index == 1; Ok(None) }, cx), cx);
        // As abas não têm cabeçalho de grupo de onde a linha desceria.
        let group = view.is_list().then(|| segmented("row-editor-group-lines", &["tree", "strip", "none"].map(|key| tr_shared(&format!("row_group_lines_{key}"), &[])),
            lines.iter().position(|l| *l == current.group_lines).unwrap_or(0), true,
            move |this: &mut Hangar, index, _: &mut Window, cx| this.edit_rows(view, |v| { v.group_lines = lines[index]; Ok(None) }, cx), cx));
        let line = |label: String, new: bool, control: AnyElement| div().flex().flex_wrap().items_center().gap_2()
            .child(div().w(px(120.)).flex_shrink_0().flex().items_center().gap(px(6.)).text_size(px(12.)).text_color(theme::muted()).child(label).when(new, |el| el.child(new_tag())))
            .child(control);
        div().flex().flex_col().gap(px(8.))
            .child(line(tr("row_layout_mark"), false, mark)).child(line(tr("row_layout_state"), false, state)).child(line(tr("row_layout_ring"), false, ring))
            .children(group.map(|group| line(tr_shared("row_group_lines", &[]), true, group)))
            .child(div().text_size(px(12.)).text_color(theme::muted()).child(tr("row_layout_height")))
            .child(div().flex().gap_2()
                .child(self.height_card(view, Height::Fit, current.height, cx))
                .child(self.height_card(view, Height::Same, current.height, cx)))
    }

    fn height_card(&self, view: View, height: Height, current: Height, cx: &mut Context<Self>) -> AnyElement {
        let on = height == current;
        let (title, hint) = match height { Height::Fit => ("row_layout_height_fit", "row_layout_height_fit_hint"), Height::Same => ("row_layout_height_same", "row_layout_height_same_hint") };
        let bar = |w: f32, faint: bool| div().h(px(3.)).w(px(w)).rounded(px(2.)).bg(theme::faint()).when(faint, |el| el.opacity(0.35));
        let art = div().w(px(40.)).flex_shrink_0().flex().flex_col().gap(px(3.)).child(bar(36., false)).child(bar(24., false))
            .when(height == Height::Same, |el| el.child(bar(16., true))).child(bar(30., false));
        // Botão do kit por dentro: recebe foco pelo Tab e escolhe com Enter ou Espaço, como as miniaturas da Aparência.
        div().flex_1().min_w_0().rounded(px(11.)).border_1().border_color(if on { theme::accent() } else { theme::border() })
            .child(Button::new(SharedString::from(format!("row-editor-height-{}", height == Height::Same)))
                .custom(ButtonCustomVariant::new(cx).color(if on { theme::accent_dim() } else { transparent_black() })
                    .foreground(theme::text()).hover(theme::hover()).active(theme::hover()))
                .w_full().h_auto().p(px(10.)).rounded(px(10.)).accessibility_label(tr(title)).selected(on)
                .child(div().w_full().flex().items_center().gap(px(10.))
                    .child(art)
                    .child(div().min_w_0().flex().flex_col().items_start()
                        .child(div().text_size(px(12.5)).child(tr(title)))
                        .child(div().text_size(px(11.)).text_color(theme::faint()).child(tr(hint)))))
                .on_click(cx.listener(move |this, _, _, cx| if !on { this.edit_rows(view, |v| { v.height = height; Ok(None) }, cx) })))
            .into_any_element()
    }

    fn render_row_slot(&self, view: View, slot: Slot, items: &[RowItem], cx: &mut Context<Self>) -> AnyElement {
        let (name, sub) = slot_names(view, slot);
        let chips: Vec<AnyElement> = items.iter().enumerate().map(|(at, item)| self.row_chip(view, slot, at, *item, cx)).collect();
        let end = items.len();
        div().flex().items_start().gap(px(10.)).py(px(6.)).border_t_1().border_color(theme::border())
            .child(div().w(px(96.)).flex_shrink_0().pt(px(6.)).flex().flex_col()
                .child(div().flex().items_center().gap(px(4.)).text_size(px(12.5)).text_color(theme::muted()).child(name)
                    .when(row_layout::EXTRA_LINES.contains(&slot), |el| el.child(Button::new(SharedString::from(format!("row-line-remove-{slot:?}"))).ghost().xsmall()
                        .icon(IconName::Close).accessibility_label(tr("row_layout_remove_line"))
                        .on_click(cx.listener(move |this, _, _, cx| this.edit_rows(view, |v| { v.remove_line(slot); Ok(None) }, cx))))))
                .children(sub.map(|s| div().text_size(px(10.5)).text_color(theme::faint()).child(s))))
            .child(div().id(SharedString::from(format!("row-slot-{slot:?}"))).flex_1().min_w_0().min_h(px(36.)).p(px(4.)).rounded(px(9.))
                .flex().flex_wrap().gap(px(6.)).border_1().border_dashed().border_color(transparent_black())
                .drag_over::<RowDrag>(|style, _, _, _| style.border_color(theme::accent()).bg(theme::accent_dim()))
                .on_drop(cx.listener(move |this, drag: &RowDrag, _, cx| {
                    if drag.view == view { let from = drag.from; this.edit_rows(view, |v| v.move_item(from, (slot, end)).map(Some), cx); }
                }))
                .children(chips))
            .into_any_element()
    }

    fn row_chip(&self, view: View, slot: Slot, at: usize, item: RowItem, cx: &mut Context<Self>) -> AnyElement {
        let kind = item.kind();
        let label = item_name(kind);
        let looks = item.looks();
        let weak = cx.entity().downgrade();
        let id = format!("row-chip-{view:?}-{slot:?}-{at}");
        // Mover pelo menu é a alternativa ao arrasto para quem não consegue arrastar.
        let look = look_name(item);
        let menu = Button::new(SharedString::from(format!("{id}-menu"))).ghost().xsmall().icon(IconName::ChevronDown)
            .accessibility_label(tr("row_layout_piece_menu").replace("{piece}", &label))
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                let mut menu = super::sidebar::menu_style(menu);
                if looks.len() > 1 {
                    for look in &looks {
                        let (weak, look) = (weak.clone(), *look);
                        menu = menu.item(PopupMenuItem::new(look_name(look).unwrap_or_default()).checked(look == item).on_click(move |_, _, cx| {
                            let _ = weak.update(cx, |this, cx| this.edit_rows(view, |v| Ok(v.set_item((slot, at), look)), cx));
                        }));
                    }
                    menu = menu.separator();
                }
                for target in row_layout::get().view(view).slots.iter().map(|(s, _)| *s).filter(|s| *s != slot) {
                    let weak = weak.clone();
                    let text = tr("row_layout_move_to").replace("{slot}", &slot_names(view, target).0);
                    menu = menu.item(PopupMenuItem::new(text).on_click(move |_, _, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            let end = row_layout::get().view(view).items(target).len();
                            this.edit_rows(view, |v| v.move_item((slot, at), (target, end)).map(Some), cx);
                        });
                    }));
                }
                if item == RowItem::Spacer {
                    let weak = weak.clone();
                    menu = menu.separator().item(PopupMenuItem::new(tr("row_layout_remove_spacer")).on_click(move |_, _, cx| {
                        let _ = weak.update(cx, |this, cx| this.edit_rows(view, |v| { v.remove_spacer((slot, at)); Ok(None) }, cx));
                    }));
                }
                menu
            });
        div().id(SharedString::from(id)).flex().items_center().gap(px(4.)).h(px(28.)).pl(px(4.)).pr(px(2.)).rounded(px(8.)).border_1()
            .border_color(if kind == ItemKind::Name { theme::accent().opacity(0.5) } else { theme::border() })
            .when(item == RowItem::Spacer, |el| el.border_dashed())
            .bg(theme::hover()).cursor_grab().text_size(px(12.5))
            .when(slot == Slot::Hidden, |el| el.opacity(0.6))
            .on_drag(RowDrag { view, from: (slot, at), label: label.clone() }, |drag, _, _, cx| cx.new(|_| RowDragChip { label: drag.label.clone() }))
            .drag_over::<RowDrag>(|style, _, _, _| style.border_color(theme::accent()))
            .on_drop(cx.listener(move |this, drag: &RowDrag, _, cx| {
                cx.stop_propagation();
                if drag.view == view { let from = drag.from; this.edit_rows(view, |v| v.move_item(from, (slot, at)).map(Some), cx); }
            }))
            .child(chrome::small_icon(IconName::GripVertical, 13., theme::faint()))
            .child(div().child(label))
            .children(look.map(|look| div().text_size(px(11.5)).text_color(theme::faint()).child(look)))
            .child(menu)
            .into_any_element()
    }
}
