//! O seletor no menu de pasta da conversa nova e do aceite de par: a busca, as raízes em pílulas, as linhas em cartão (tocar escolhe,
//! "Abrir" entra) e "Usar". O caminho no alto, com a máquina, é desenhado por quem abre o menu (`create/menu_stage.rs`).
use super::*;
use crate::app::create::{ListMotion, choice, chosen_outline, found_in, pressable_over, reachable};
use crate::app::main_machine::stage;
use gpui_kit::{HighlightStyle, StyledText, component::tooltip::Tooltip};

/// A altura de uma linha com o espaço até a próxima: a lista virtual pede todas iguais.
const ROW: f32 = 51.;

/// Um nível do caminho até a pasta aberta.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::app) struct Level { pub name: String, pub path: String, pub git: bool }

/// Os níveis da raiz até `path`; fora dela (caminho digitado, pasta do computador) só a própria pasta.
fn levels_of(root: &Root, path: &str) -> Vec<(String, String)> {
    if super::super::worktrees::inside(path, &root.path) { crumbs(root, path) } else { vec![(basename(path).to_owned(), path.to_owned())] }
}

/// A pasta que contém `path`, pelo nome que a pessoa vê: o da raiz, quando é ela.
fn parent_name(root: &Root, path: &str) -> String {
    let levels = crumbs(root, path);
    levels.len().checked_sub(2).map_or_else(|| root.name.clone(), |index| levels[index].0.clone())
}

impl FolderPicker {
    /// A pasta listada.
    pub(in crate::app) fn dir(&self) -> &str { &self.dir }

    /// O caminho da raiz até a pasta aberta ou, com `to`, até ela.
    pub(in crate::app) fn levels(&self, to: Option<&str>) -> Vec<Level> {
        let Some(root) = &self.root else { return Vec::new() };
        levels_of(root, to.unwrap_or(&self.dir)).into_iter().map(|(name, path)| {
            Level { git: self.git_seen.contains(&path) || self.copy_paths.contains(&super::super::worktrees::cmp_path(&path)), name, path }
        }).collect()
    }

    /// A pasta acima da aberta; na raiz e fora dela, nenhuma.
    fn parent(&self) -> Option<Level> {
        let mut levels = self.levels(None);
        levels.pop()?;
        levels.pop()
    }

    /// O menu abriu de novo: os campos que ficaram abertos da outra vez fecham, menos o que espera resposta.
    pub(in crate::app) fn menu_opened(&mut self) {
        self.manual_open = false;
        if !self.new_folder.busy { self.new_folder.close(); }
        if !self.new_root.busy { self.new_root.close(); }
    }

    /// Lista `path` do começo, com o foco de volta na busca.
    pub(in crate::app) fn go_to(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked { return; }
        self.drill(path, window, cx);
        self.folder_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.focus_search(window, cx);
    }

    /// `height`: a altura da lista, que é quem cede na janela baixa. `back`: sem o caminho do alto, a volta à pasta de cima fica aqui.
    pub(in crate::app) fn render_menu(&self, motion: ListMotion, height: f32, back: bool, cx: &mut Context<Self>) -> Div {
        let searching = !self.query.read(cx).value().trim().is_empty();
        let input = Input::new(&self.query).h(px(38.)).rounded(px(10.)).text_size(px(14.)).cleanable(true)
            .prefix(chrome::small_icon(IconName::Search, 16., theme::muted()));
        let mut search = self.folder_search(input, cx).into_iter();
        let (field, everywhere, feedback) = (search.next(), search.next(), search.next());
        div().w_full().flex().flex_col()
            .child(div().flex_shrink_0().children(field))
            .child(self.menu_roots(motion.dimmed, back, cx))
            .when(self.new_root.open, |el| el.child(div().flex_shrink_0().pb(px(10.)).child(self.render_add_root(None, cx).w_full())))
            // Com a busca vazia a opção não muda nada na lista.
            .children(everywhere.filter(|_| searching).map(|everywhere| div().flex_shrink_0().pb(px(10.)).child(everywhere)))
            .children(feedback)
            .when(self.new_folder.open, |el| el.child(div().flex_shrink_0().pb(px(8.)).child(self.render_new_folder(cx))))
            .child(self.menu_list(motion, height, cx))
            .when(self.manual_open, |el| el.child(div().flex_shrink_0().pt(px(8.)).child(self.render_typed(cx))))
            .child(self.menu_use(cx))
            .child(self.menu_footer(cx))
            .when_some(self.choose_error.clone(), |el, error| el.child(alert("new-chat-choose-error", error).pt(px(8.))))
    }

    /// As raízes em pílulas, com adicionar e gerenciar no fim. Muitas: duas linhas à vista, e o resto rola.
    fn menu_roots(&self, dimmed: f32, back: bool, cx: &mut Context<Self>) -> AnyElement {
        let listed = self.roots.ok().filter(|list| !self.roots.loading && !list.is_empty());
        let notice = listed.is_none().then(|| self.render_roots(None, cx));
        let round = |id: &'static str, icon: IconName, name: String, cx: &App| choice(id, false, cx).size(px(28.)).p_0().rounded_full().disabled(self.locked)
            .tooltip(name.clone()).accessibility_label(name).icon(chrome::small_icon(icon, 14., theme::body_text()));
        let back = self.parent().filter(|_| back).map(|up| div().flex_shrink_0().debug_selector(|| "new-chat-folder-up".into())
            .child(round("new-chat-folder-up", IconName::ChevronLeft, tr("create_open").replace("{nome}", &up.name), cx)
                .on_click(cx.listener(move |this, _, window, cx| this.go_to(up.path.clone(), window, cx)))));
        let add = self.add_row.then(|| round("new-chat-add-folder", IconName::Plus, tr("create_add_root"), cx).loading(self.choosing || self.new_root.busy)
            .on_click(cx.listener(|this, _, window, cx| this.add_from_menu(window, cx))));
        let manage = (self.add_row && self.manage_row).then(|| round("new-chat-manage-folders", IconName::Settings, tr("project_folders_manage"), cx)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(FolderPickerEvent::Manage))));
        let pills: Vec<AnyElement> = listed.into_iter().flatten().map(|root| {
            let on = self.root.as_ref().is_some_and(|open| open.path == root.path);
            let pick = root.clone();
            choice(SharedString::from(format!("create-root-{}", root.path)), on, cx).h(px(28.)).px(px(11.)).rounded_full().selected(on).disabled(self.locked)
                .tooltip(root.path.clone()).accessibility_label(root.name.clone())
                .child(div().max_w(px(180.)).truncate().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).child(root.name.clone()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_root(pick.clone(), cx);
                    this.folder_scroll.scroll_to_item(0, ScrollStrategy::Top);
                })).into_any_element()
        }).collect();
        div().id("create-roots").role(Role::Group).aria_label(tr("create_roots")).flex_shrink_0().my(px(10.)).max_h(px(63.)).overflow_y_scroll()
            .flex().flex_wrap().items_center().gap(px(7.)).opacity(1. - 0.55 * dimmed)
            .children(back).children(notice).children(pills).children(add).children(manage).into_any_element()
    }

    fn menu_list(&self, motion: ListMotion, height: f32, cx: &mut Context<Self>) -> Div {
        let notice = self.rows_notice(cx);
        // O esmaecido diz que há mais embaixo; sobre o vidro ele viraria uma faixa.
        let fade = notice.is_none() && self.folders.len() as f32 * ROW > height + 1. && appearance::get().surface_material != appearance::SurfaceMaterial::Glass;
        let landed = motion.landed;
        let rows = match notice {
            Some(notice) => div().id("new-chat-folder-notice").size_full().overflow_y_scroll().child(notice).into_any_element(),
            // Só as linhas visíveis são montadas.
            None => uniform_list("create-folder-list", self.folders.len(), cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range.filter_map(|ix| this.menu_row(ix, landed, cx)).collect::<Vec<_>>()
            })).track_scroll(&self.folder_scroll).size_full().into_any_element(),
        };
        div().relative().w_full().flex_shrink_0().h(px(height)).overflow_hidden()
            .child(div().absolute().left(px(motion.shift)).top(px(motion.rise)).size_full().opacity(motion.shown).child(rows))
            .when(fade, |el| el.child(div().absolute().left_0().right_0().bottom_0().h(px(34.))
                .bg(linear_gradient(180., linear_color_stop(theme::raised().opacity(0.), 0.), linear_color_stop(theme::raised(), 1.)))))
    }

    /// O cartão de uma linha; `on`: quanto do destaque da escolhida. O ponteiro que passa leva o realce: teclado e mouse nunca acendem
    /// duas linhas.
    fn menu_card(&self, key: Option<String>, on: f32, nested: bool, cx: &mut Context<Self>) -> (Div, Div) {
        let active = on < 0.01 && key.is_some() && self.folder_active == key;
        let row = div().w_full().h(px(ROW)).pb(px(5.)).when(nested, |el| el.pl(px(24.)))
            .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                if this.folder_active != key { this.folder_active = key.clone(); cx.notify(); }
            }));
        let card = div().relative().size_full().rounded(px(11.)).border_1().border_color(theme::border()).bg(theme::text().opacity(if active { 0.09 } else { 0.035 }))
            .flex().items_center().gap(px(8.)).pr(px(6.))
            .children(chosen_outline(on, 11.));
        (row, card)
    }

    /// A parte da linha que escolhe a pasta, com o caminho inteiro na dica.
    fn menu_pick(&self, id: String, aria: String, on: bool, path: &str) -> Stateful<Div> {
        let tip = path.to_owned();
        reachable(div().id(SharedString::from(id)).relative().role(Role::RadioButton).aria_toggled(if on { Toggled::True } else { Toggled::False }).aria_label(aria), self.locked)
            .flex_1().min_w_0().h_full().pl(px(10.)).rounded(px(10.)).flex().items_center().gap(px(12.))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
    }

    fn menu_row(&self, ix: usize, landed: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        match self.folders.get(ix)? {
            FolderIndex::Copy { path, .. } => return Some(self.menu_copy(ix, path, landed, cx)),
            FolderIndex::Merged { count, .. } => return Some(self.menu_merged(ix, *count, cx)),
            _ => {}
        }
        let (root, entry) = self.folder_at(ix)?;
        let on = self.picked.as_deref() == Some(entry.path.as_str());
        let query = self.query.read(cx).value().trim().to_lowercase();
        let about = if self.global_search(cx) { tr_shared("new_chat_folder_in", &[("pasta", &parent_name(root, &entry.path))]) } else {
            [entry.is_git.then(|| tr_shared("new_chat_folder_git", &[])), entry.mtime.map(folder_time)].into_iter().flatten().collect::<Vec<_>>().join(", ")
        };
        let about = [Some(about).filter(|about| !about.is_empty()), entry.has_claude_md.then(|| "CLAUDE.md".to_owned())].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let (icon, color) = if entry.is_git { (IconName::GitBranch, theme::success()) } else { (IconName::Folder, theme::accent_text()) };
        let mark = found_in(&entry.name, &query).map(|range| (range, HighlightStyle { background_color: Some(theme::accent().opacity(0.3)), ..Default::default() }));
        let (pick_root, pick, open_root, open) = (root.clone(), entry.path.clone(), root.clone(), entry.path.clone());
        let pick = self.menu_pick(format!("create-folder-{}", entry.path), if about.is_empty() { entry.name.clone() } else { format!("{}, {about}", entry.name) }, on, &entry.path)
            .child(div().size(px(30.)).flex_shrink_0().rounded(px(10.)).bg(color.opacity(0.14)).flex().items_center().justify_center().child(chrome::small_icon(icon, 17., color)))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().truncate().text_size(px(14.)).line_height(px(18.)).font_weight(FontWeight::SEMIBOLD).child(StyledText::new(entry.name.clone()).with_highlights(mark)))
                .when(!about.is_empty(), |el| el.child(div().truncate().text_size(px(12.5)).line_height(px(16.)).text_color(theme::muted()).child(about))))
            .when(!self.locked, |el| el.on_click(cx.listener(move |this, _, _, cx| this.pick_folder(pick_root.clone(), pick.clone(), cx))));
        let enter = pressable_over(div().id(SharedString::from(format!("create-open-{}", entry.path))).relative().role(Role::Button)
                .aria_label(tr("create_open").replace("{nome}", &entry.name)).bg(theme::text().opacity(0.07)), self.locked, 0.14)
            .h(px(30.)).flex_shrink_0().pl(px(9.)).pr(px(6.)).rounded(px(10.)).flex().items_center().gap(px(3.))
            .text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(theme::body_text())
            .child(tr_shared("new_chat_folder_open", &[])).child(chrome::small_icon(IconName::ChevronRight, 14., theme::body_text()))
            .when(!self.locked, |el| el.on_click(cx.listener(move |this, _, window, cx| {
                this.enter_root(open_root.clone(), cx);
                this.go_to(open.clone(), window, cx);
            })));
        let copies = self.menu_copies(&entry.path, &entry.name, cx);
        let (row, card) = self.menu_card(self.row_key(ix), if on { landed } else { 0. }, false, cx);
        Some(row.child(card.child(pick).children(copies).child(enter)).into_any_element())
    }

    /// "N cópias" no repositório com worktrees: abre e fecha as cópias logo abaixo.
    fn menu_copies(&self, path: &str, name: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (visible, merged) = recents::copies_of(self.repos.ok()?, path);
        let n = visible.len() + merged.len();
        if n == 0 { return None; }
        let open = self.copies_open.contains(path);
        let repo = path.to_owned();
        let text = if n == 1 { tr("create_copies_1") } else { tr("create_copies").replace("{n}", &n.to_string()) };
        Some(Button::new(SharedString::from(format!("new-chat-copies-{path}")))
            .custom(ButtonCustomVariant::new(cx).color(theme::accent_dim()).foreground(theme::accent()).hover(theme::accent_focus()).active(theme::accent_focus()))
            .xsmall().rounded_full().flex_shrink_0().selected(open).disabled(self.locked)
            .accessibility_label(format!("{name}: {text}"))
            .child(div().flex().items_center().gap(px(4.)).text_size(px(11.)).font_weight(FontWeight::SEMIBOLD)
                .child(text).child(chrome::small_icon(if open { IconName::ChevronUp } else { IconName::ChevronDown }, 11., theme::accent())))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_copies(repo.clone(), cx)))
            .into_any_element())
    }

    /// Uma cópia aberta sob o repositório: o ponto aceso quando tem sessão, a branch e se está em uso.
    fn menu_copy(&self, ix: usize, path: &str, landed: f32, cx: &mut Context<Self>) -> AnyElement {
        let status = self.repos.ok().and_then(|repos| repos.iter().flat_map(|r| &r.worktrees).find(|w| recents::same_path(&w.path, path)));
        let used = status.is_some_and(|w| !w.sessions.is_empty());
        let on = self.picked.as_deref() == Some(path);
        let detail = [status.and_then(|w| w.branch.clone()), used.then(|| tr("accounts_in_use"))].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let name = basename(path).to_owned();
        let pick = self.menu_pick(format!("new-chat-copy-{path}"), if detail.is_empty() { name.clone() } else { format!("{name}, {detail}") }, on, path)
            .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(if used { theme::accent() } else { theme::faint() }))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().truncate().text_size(px(13.5)).line_height(px(18.)).font_weight(FontWeight::MEDIUM).child(name))
                .when(!detail.is_empty(), |el| el.child(div().truncate().text_size(px(12.5)).line_height(px(16.)).text_color(theme::muted()).child(detail))))
            .when(!self.locked, |el| el.on_click(cx.listener(move |this, _, _, cx| this.pick_row(ix, cx))));
        let (row, card) = self.menu_card(Some(path.to_owned()), if on { landed } else { 0. }, true, cx);
        row.child(card.child(pick)).into_any_element()
    }

    fn menu_merged(&self, ix: usize, count: usize, cx: &mut Context<Self>) -> AnyElement {
        let text = tr("create_worktrees_merged").replace("{n}", &count.to_string());
        let (row, card) = self.menu_card(self.row_key(ix), 0., true, cx);
        let show = pressable_over(div().id(SharedString::from(format!("new-chat-merged-{ix}"))).role(Role::Button).aria_label(text.clone()), self.locked, 0.)
            .size_full().pl(px(10.)).rounded(px(10.)).flex().items_center().text_size(px(12.5)).text_color(theme::muted()).child(div().truncate().child(text))
            .when(!self.locked, |el| el.on_click(cx.listener(move |this, _, _, cx| this.pick_row(ix, cx))));
        row.child(card.child(show)).into_any_element()
    }

    /// "Usar <pasta aberta>": o botão diz qual, que nem sempre é a da pílula.
    fn menu_use(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let off = self.dir.is_empty() || self.locked;
        let label = Some(basename(&self.dir)).filter(|name| !name.is_empty()).map_or_else(|| tr("create_use_folder"), |name| tr("create_use_named").replace("{nome}", name));
        reachable(div().id("new-chat-use-folder").role(Role::Button).aria_label(label.clone()), off).flex_shrink_0().mt(px(8.)).w_full().h(px(40.)).px(px(14.)).rounded(px(11.))
            .bg(stage::accent_fill()).flex().items_center().justify_center().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::on_accent())
            .child(div().min_w_0().truncate().child(label))
            .when(!off, |el| el.hover(|el| el.opacity(0.92)).on_click(cx.listener(|this, _, _, cx| this.choose(this.dir.clone(), cx))))
    }

    /// As outras entradas: criar uma pasta aqui, digitar o caminho e o seletor deste computador.
    fn menu_footer(&self, cx: &mut Context<Self>) -> Div {
        let item = |id: &'static str, icon: IconName, label: String, off: bool| pressable_over(div().id(id).role(Role::Button).aria_label(label.clone()), off, 0.06)
            .h(px(28.)).px(px(8.)).rounded(px(8.)).flex().items_center().gap(px(7.)).child(chrome::small_icon(icon, 16., theme::body_text())).child(label);
        let (no_new, no_browse) = (self.locked || self.root.is_none() || self.global_search(cx), self.locked || self.choosing);
        div().flex_shrink_0().mt(px(4.)).mb(px(-6.)).flex().flex_wrap().items_center().justify_center().gap_x(px(8.))
            .text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(theme::body_text())
            .child(item("create-new-folder", IconName::FolderPlus, tr("create_new_folder"), no_new).when(!no_new, |el| el.on_click(cx.listener(|this, _, window, cx| {
                this.manual_open = false;
                this.open_new_folder(window, cx);
            }))))
            .child(item("new-chat-type-path", IconName::Type, tr_shared("new_chat_folder_type", &[]), self.locked).aria_expanded(self.manual_open)
                .when(!self.locked, |el| el.on_click(cx.listener(|this, _, window, cx| {
                    this.manual_open = !this.manual_open;
                    if this.manual_open {
                        if !this.new_folder.busy { this.new_folder.close(); }
                        this.manual.update(cx, |input, cx| input.focus(window, cx));
                    } else { this.focus_search(window, cx); }
                    cx.notify();
                }))))
            .when(self.computer, |el| el.child(item("new-chat-computer-folder", IconName::FolderOpen, tr("create_computer_folder"), no_browse)
                .when(!no_browse, |el| el.on_click(cx.listener(|this, _, window, cx| this.choose_folder(window, cx))))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;
    use ::gpui::{Modifiers, TestAppContext};

    /// O seletor do menu sozinho na janela; `back`: sem o caminho do alto.
    struct Shown { picker: Entity<FolderPicker>, back: bool }

    impl Render for Shown {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let (motion, back) = (ListMotion { shift: 0., rise: 0., shown: 1., dimmed: 0., landed: 1. }, self.back);
            div().w(px(430.)).child(self.picker.update(cx, |picker, cx| picker.render_menu(motion, 206., back, cx)))
        }
    }

    #[::gpui::test]
    fn without_the_path_on_top_a_button_goes_up_and_keeps_the_choice(cx: &mut TestAppContext) {
        cx.update(|cx| { gpui_kit::init(cx); cx.set_reduce_motion(true); });
        let cx = cx.add_empty_window();
        let (picker, host) = cx.update(|window, cx| {
            let picker = cx.new(|cx| FolderPicker::new(Api::new("http://127.0.0.1:1", "fixture-owner").unwrap(), Arc::new(Runtime::new().unwrap()), Rc::new(|_| {}), window, cx));
            picker.update(cx, |picker, _| {
                picker.roots.set(Ok(vec![home()]));
                (picker.root, picker.dir, picker.picked) = (Some(home()), "/home/x/projetos/app".into(), Some("/home/x/projetos/app".into()));
            });
            let host = cx.new(|_| Shown { picker: picker.clone(), back: false });
            let root = host.clone();
            window.replace_root(cx, |window, cx| gpui_kit::component::Root::new(root, window, cx));
            (picker, host)
        });
        cx.update(|window, cx| { let _ = window.draw(cx); });
        assert!(cx.debug_bounds("new-chat-folder-up").is_none(), "com o caminho no alto a volta é por ele");
        cx.update(|_, cx| host.update(cx, |host, cx| { host.back = true; cx.notify(); }));
        for dir in ["/home/x/projetos", "/home/x"] {
            cx.update(|window, cx| { let _ = window.draw(cx); });
            let at = cx.debug_bounds("new-chat-folder-up").unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            assert_eq!(cx.update(|_, cx| (picker.read(cx).dir.clone(), picker.read(cx).picked.clone())), (dir.to_owned(), Some("/home/x/projetos/app".to_owned())));
        }
        cx.update(|window, cx| { let _ = window.draw(cx); });
        assert!(cx.debug_bounds("new-chat-folder-up").is_none(), "na raiz não há para onde subir");
    }

    fn home() -> Root { Root { name: "Casa".into(), path: "/home/x".into() } }

    #[test]
    fn the_path_goes_from_the_root_and_a_folder_outside_it_stands_alone() {
        let names = |path: &str| levels_of(&home(), path).into_iter().map(|(name, _)| name).collect::<Vec<_>>();
        assert_eq!(names("/home/x"), ["Casa"]);
        assert_eq!(names("/home/x/projetos/app"), ["Casa", "projetos", "app"]);
        assert_eq!(names("/mnt/fora"), ["fora"]);
        assert_eq!(names("/home/xis"), ["xis"], "nome parecido com o da raiz não é pasta dela");
    }

    #[test]
    fn a_found_folder_says_where_it_is() {
        assert_eq!(parent_name(&home(), "/home/x/app"), "Casa");
        assert_eq!(parent_name(&home(), "/home/x/projetos/app"), "projetos");
        let windows = Root { name: "Projetos".into(), path: r"C:\Projetos".into() };
        assert_eq!(parent_name(&windows, r"C:\Projetos\web\app"), "web");
    }
}
