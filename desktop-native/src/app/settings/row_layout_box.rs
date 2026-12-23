//! Editor das linhas das sessões: caixa sobre a conversa, com a barra e as abas de verdade à vista, mudando na hora.
use super::*;
use crate::row_layout::{self, AccountLook, Height, Item as RowItem, ItemKind, LabelLook, MarkSize, Refusal, RowOption, Slot, StateShow, SummaryLook, TimeLook, View};
use gpui_kit::component::switch::Switch;

const WIDTH: f32 = 560.;
/// Quanto a frase de recusa ou de aviso fica no rodapé.
const NOTICE: Duration = Duration::from_millis(2600);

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
        Refusal::LineFull(n) => tr(if view == View::Sidebar { "row_layout_refused_full_sidebar" } else { "row_layout_refused_full_tabs" })
            .replace("{n}", &n.to_string()),
    }
}

impl Hangar {
    /// Sai da página de Configurações para a barra e as abas aparecerem atrás do editor.
    pub(in crate::app) fn open_row_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = if appearance::get().navigation.tabs() { View::Tabs } else { View::Sidebar };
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

    /// As melhorias que a vista oferece, cada uma com o interruptor dela, e o "Ligar tudo" das duas vistas.
    fn row_options_section(&self, view: View, layout: &row_layout::RowLayout, cx: &mut Context<Self>) -> AnyElement {
        let current = layout.view(view).options;
        let all_on = [View::Sidebar, View::Tabs].into_iter().all(|v| RowOption::enabled_together(v).all(|o| layout.view(v).options.get(o)));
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
                    .child(div().text_size(px(12.5)).child(title.clone()))
                    .child(div().text_size(px(11.)).text_color(theme::faint()).whitespace_normal().child(tr_shared(&format!("row_option_{key}_hint"), &[]))))
                .child(Switch::new(SharedString::from(format!("row-option-{view:?}-{key}"))).checked(current.get(option)).accessibility_label(title)
                    .on_click(cx.listener(move |this, on: &bool, _, cx| this.set_row_option(view, option, *on, cx))))
                .into_any_element()
        }).collect();
        div().pt(px(4.)).flex().flex_col().gap(px(2.)).border_t_1().border_color(theme::border())
            .child(div().flex().items_center().gap_2()
                .child(div().flex_1().min_w_0().text_size(px(12.)).text_color(theme::muted()).child(tr_shared("row_options_title", &[])))
                .child(enable_all))
            .children(rows)
            .into_any_element()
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
        let views = segmented("row-editor-view", &[tr("row_layout_view_sidebar"), tr("row_layout_view_tabs")], (view == View::Tabs) as usize, true,
            |this: &mut Hangar, index, _: &mut Window, cx| { this.settings_ui.row_editor = Some(if index == 1 { View::Tabs } else { View::Sidebar }); cx.notify(); }, cx);
        let add_spacer = Button::new("row-editor-spacer").outline().xsmall().label(tr("row_layout_add_spacer"))
            .on_click(cx.listener(move |this, _, _, cx| this.edit_rows(view, |v| { v.add_spacer(view.slots()[0]); Ok(Some(ItemKind::Spacer)) }, cx)));
        // Só a barra lateral ganha linha: a barra de abas tem altura fixa.
        let can_add_line = view == View::Sidebar && row_layout::EXTRA_LINES.iter().any(|l| !current.slots.iter().any(|(s, _)| s == l));
        let add_line = can_add_line.then(|| Button::new("row-editor-line").outline().xsmall().label(tr("row_layout_add_line"))
            .on_click(cx.listener(move |this, _, _, cx| this.edit_rows(view, |v| { v.add_line(); Ok(None) }, cx))));
        let slots: Vec<AnyElement> = current.slots.iter().map(|(slot, items)| self.render_row_slot(view, *slot, items, cx)).collect();
        let marks = [MarkSize::Large, MarkSize::Small, MarkSize::None];
        let states = [StateShow::Auto, StateShow::BadgeOnMark, StateShow::IconAtEnd, StateShow::Text];
        let mark = segmented("row-editor-mark", &[tr("row_layout_mark_large"), tr("row_layout_mark_small"), tr("row_layout_mark_none")],
            marks.iter().position(|m| *m == current.mark).unwrap_or(0), true,
            move |this: &mut Hangar, index, _: &mut Window, cx| this.edit_rows(view, |v| { v.mark = marks[index]; Ok(None) }, cx), cx);
        let state = segmented("row-editor-state", &[tr("row_layout_state_auto"), tr("row_layout_state_badge"), tr("row_layout_state_end"), tr("row_layout_state_text")],
            states.iter().position(|s| *s == current.state).unwrap_or(0), true,
            move |this: &mut Hangar, index, _: &mut Window, cx| this.edit_rows(view, |v| { v.state = states[index]; Ok(None) }, cx), cx);
        let ring = segmented("row-editor-ring", &[tr("row_layout_ring_off"), tr("row_layout_ring_on")], current.ring as usize, true,
            move |this: &mut Hangar, index, _: &mut Window, cx| this.edit_rows(view, |v| { v.ring = index == 1; Ok(None) }, cx), cx);
        let fixed = |label: &str, control: AnyElement| div().flex().items_center().gap_2()
            .child(div().w(px(110.)).flex_shrink_0().text_size(px(12.)).text_color(theme::muted()).child(tr(label))).child(control);
        let notice = self.settings_ui.row_notice.as_ref().filter(|(_, at)| at.elapsed() < NOTICE).map(|(text, _)| text.clone());
        let options = self.row_options_section(view, &layout, cx);
        let body = div().id("row-editor-scroll").flex_1().min_h_0().overflow_y_scroll()
            // O conteúdo rola inteiro: na coluna com teto, os itens encolhiam e o seletor de vista sumia.
            .child(div().px(px(16.)).py(px(12.)).flex().flex_col().gap(px(10.))
            .child(div().text_size(px(12.5)).text_color(theme::muted()).child(tr("row_layout_desc")))
            .child(views)
            .child(div().flex().items_center().gap_2()
                .child(div().flex_1().min_w_0().text_size(px(11.5)).text_color(theme::faint()).child(tr("row_layout_hint")))
                .children(add_line)
                .child(add_spacer))
            .child(div().flex().flex_col().children(slots))
            .child(div().pt(px(4.)).flex().flex_col().gap(px(8.)).border_t_1().border_color(theme::border())
                .child(fixed("row_layout_mark", mark)).child(fixed("row_layout_state", state)).child(fixed("row_layout_ring", ring)))
            .child(div().text_size(px(12.)).text_color(theme::muted()).child(tr("row_layout_height")))
            .child(div().flex().gap_2()
                .child(self.height_card(view, Height::Fit, current.height, cx))
                .child(self.height_card(view, Height::Same, current.height, cx)))
            .child(options));
        let footer = div().flex_shrink_0().px(px(16.)).py(px(10.)).flex().items_center().gap_2().border_t_1().border_color(theme::border())
            .child(div().flex_1().min_w_0().text_size(px(11.5)).text_color(if notice.is_some() { theme::warning() } else { theme::faint() })
                .child(notice.unwrap_or_else(|| tr("row_layout_device"))))
            .child(Button::new("row-editor-reset").ghost().small().label(tr("row_layout_reset"))
                .on_click(cx.listener(move |this, _, _, cx| { let mut next = row_layout::get(); next.reset(view); this.apply_row_layout(next, None, cx); })))
            .child(Button::new("row-editor-done").primary().small().label(tr("row_layout_done"))
                .on_click(cx.listener(|this, _, _, cx| this.close_row_editor(cx))));
        div().id("row-editor").absolute().top(px(top)).right(px(16.)).w(px(WIDTH)).max_w_full().max_h(px(height))
            // Opaca: a conversa atrás não pode atravessar as faixas.
            .flex().flex_col().rounded(px(14.)).border_1().border_color(theme::border_strong()).bg(theme::raised())
            .shadow(theme::popover_shadow()).overflow_hidden().occlude()
            .child(header).child(body).child(footer)
            .into_any_element()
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
