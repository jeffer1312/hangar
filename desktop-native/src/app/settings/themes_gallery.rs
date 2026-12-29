//! Galeria de temas da Aparência: aplicar com um clique, importar (arquivo ou arrastar), exportar e excluir os do
//! usuário. O tema também chega pelo agente (tool `theme` do MCP), pela pasta que o laço da Aparência relê.
use super::*;
use crate::themes;

impl Hangar {
    /// Aplica o tema pelo id (galeria ou pedido do agente). Tema que não existe vira aviso.
    pub(in crate::app) fn apply_theme(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(theme) = themes::find(id) else {
            return window.push_notification(Notification::warning(tr("themes_missing").replace("{id}", id)), cx);
        };
        self.settings_ui.theme_save_open = false;
        let before = appearance::get();
        // Escolher um tema na galeria é escolher o visual novo, também para quem estava no de antes dos temas: responde o
        // aviso e encerra a experiência dele.
        appearance::set_trial(None);
        let next = Appearance { before_themes: false, new_look_asked: true, ..themes::applied(&theme, before) };
        self.apply_appearance(next, true, cx);
        // Reinstalar o tema já ativo (mesmo id) não muda `before.theme_id`, mas pode trocar cores, sintaxe ou fontes.
        if before.theme_id == next.theme_id && before.palette == next.palette && before.theme == next.theme || before.before_themes != next.before_themes {
            self.restyle_conversation(cx);
        }
        theme::sync_kit(Some(window), cx);
        themes::remember_applied(appearance::get());
        cx.background_spawn(async {
            if let Err(e) = themes::save_applied() {
                crate::log_line(&format!("themes save_applied: {e}"));
            }
        }).detach();
        self.sync_sliders(window, cx);
        // O tema pode ligar o fundo Desktop (Vidro): a imagem do papel de parede é lida agora.
        self.refresh_backdrop(window, cx);
    }

    /// Clique num tema da galeria: o visual que só existe na Aparência é guardado antes, ou a pessoa decide.
    fn choose_theme(&mut self, id: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let now = appearance::get();
        match themes::keep_look(now, appearance::trial(), themes::customized(&now)) {
            themes::KeepLook::Nothing => self.apply_theme(id, window, cx),
            themes::KeepLook::Backup(look) => self.back_up_look(look, Some(id.to_owned()), window, cx),
            themes::KeepLook::Ask => self.ask_keep_look(id, now, window, cx),
        }
    }

    /// Tema aplicado sem a pessoa na galeria (agente, importação): o visual em uso é guardado sem perguntar.
    pub(in crate::app) fn apply_theme_keeping_look(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let now = appearance::get();
        if themes::find(id).is_none() { return self.apply_theme(id, window, cx); }
        match themes::keep_look(now, appearance::trial(), themes::customized(&now)) {
            themes::KeepLook::Nothing => self.apply_theme(id, window, cx),
            themes::KeepLook::Backup(look) => self.back_up_look(look, Some(id.to_owned()), window, cx),
            themes::KeepLook::Ask => self.back_up_look(now, Some(id.to_owned()), window, cx),
        }
    }

    /// Guarda o visual como tema do usuário (o mesmo visual já na galeria não vira cópia) e só depois aplica `then`:
    /// gravação que falha deixa o visual na tela.
    pub(in crate::app) fn back_up_look(&mut self, look: Appearance, then: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let result = cx.background_executor().spawn(async move { themes::save_backup(&tr("themes_previous_name"), &look) }).await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(saved) => {
                    if let Some((id, _)) = saved {
                        themes::load_fonts(cx);
                        let name = themes::find(&id).map_or(id, |theme| theme.name.clone());
                        window.push_notification(Notification::success(tr("themes_previous_saved").replace("{name}", &name)), cx);
                    }
                    if let Some(id) = then { this.apply_theme(&id, window, cx); }
                    cx.notify();
                }
                Err(reason) => window.push_notification(Notification::error(tr("themes_previous_failed").replace("{reason}", &reason)), cx),
            });
        }).detach();
    }

    fn ask_keep_look(&mut self, id: &'static str, now: Appearance, window: &mut Window, cx: &mut Context<Self>) {
        let current = themes::entry_for(themes::active_id(&now)).name.clone();
        let target = themes::find(id).map_or_else(|| id.to_owned(), |theme| theme.name.clone());
        let body = tr("themes_keep_body").replace("{name}", &current).replace("{target}", &target);
        let name = cx.new(|cx| InputState::new(window, cx).default_value(tr("themes_keep_default_name").replace("{name}", &current)));
        let entity = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, _| {
            let (save, discard, input) = (entity.clone(), entity.clone(), name.clone());
            popup::dialog(dialog).w(px(460.)).title(tr("themes_keep_title"))
                .child(div().flex().flex_col().gap(px(12.))
                    .child(div().text_size(px(12.5)).line_height(px(18.)).text_color(theme::muted()).whitespace_normal().child(body.clone()))
                    .child(Input::new(&name).small())
                    .child(div().flex().items_center().gap(px(8.)).child(div().flex_1())
                        .child(Button::new("theme-keep-discard").outline().label(tr("themes_keep_discard")).on_click(move |_, window, cx| {
                            let _ = discard.update(cx, |this, cx| this.apply_theme(id, window, cx));
                            window.close_dialog(cx);
                        }))
                        .child(Button::new("theme-keep-save").primary().label(tr("themes_keep_save")).on_click(move |_, window, cx| {
                            let typed = input.read(cx).value().trim().to_owned();
                            let _ = save.update(cx, |this, cx| this.save_look_then_apply(typed, now, id, window, cx));
                            window.close_dialog(cx);
                        }))))
        });
    }

    /// Salva o visual com o nome dado e só então aplica o tema escolhido: falhou, o visual continua na tela.
    fn save_look_then_apply(&mut self, name: String, look: Appearance, id: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let name = if name.is_empty() { tr("themes_previous_name") } else { name };
        cx.spawn_in(window, async move |this, cx| {
            let saved_name = name.clone();
            let result = cx.background_executor().spawn(async move { themes::save_current_as(&saved_name, &look) }).await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(_) => {
                    themes::load_fonts(cx);
                    this.apply_theme(id, window, cx);
                    window.push_notification(Notification::success(tr("themes_keep_saved").replace("{name}", &name)), cx);
                }
                Err(reason) => window.push_notification(Notification::error(tr("themes_save_failed").replace("{reason}", &reason)), cx),
            });
        }).detach();
    }

    fn open_save_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_ui.theme_save_open = true;
        self.settings_ui.theme_save_name.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn confirm_save_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.settings_ui.theme_save_name.read(cx).value().trim().to_owned();
        if name.is_empty() { return; }
        let snapshot = appearance::get();
        cx.spawn_in(window, async move |this, cx| {
            let saved_name = name.clone();
            let result = cx.background_executor().spawn(async move { themes::save_current_as(&saved_name, &snapshot) }).await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok((id, warnings)) => {
                    this.settings_ui.theme_save_open = false;
                    themes::load_fonts(cx);
                    this.apply_theme(&id, window, cx);
                    let mut text = tr("themes_saved").replace("{name}", &name);
                    for warning in warnings { text.push('\n'); text.push_str(&warning); }
                    window.push_notification(Notification::success(text), cx);
                }
                Err(reason) => window.push_notification(Notification::error(tr("themes_save_failed").replace("{reason}", &reason)), cx),
            });
        }).detach();
    }

    /// Instala o pacote ou o JSON puro e já aplica. A validação recusa o tema com erro e diz o que corrigir.
    pub(in crate::app) fn import_theme_from(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let result = cx.background_executor().spawn(async move { themes::import(&path) }).await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok((id, warnings)) => {
                    themes::load_fonts(cx);
                    this.apply_theme_keeping_look(&id, window, cx);
                    let name = themes::find(&id).map_or(id, |theme| theme.name.clone());
                    let mut text = tr("themes_imported").replace("{name}", &name);
                    for warning in warnings { text.push('\n'); text.push_str(&warning); }
                    window.push_notification(Notification::success(text), cx);
                }
                Err(reason) => window.push_notification(Notification::error(tr("themes_import_failed").replace("{reason}", &reason)), cx),
            });
        }).detach();
    }

    fn pick_theme_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
        cx.spawn_in(window, async move |this, cx| {
            let path = match prompt.await {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => paths.swap_remove(0),
                Ok(Ok(_)) => return,
                _ => { let _ = this.update_in(cx, |_, window, cx| window.push_notification(Notification::error(tr("picker_failed")), cx)); return; }
            };
            let _ = this.update_in(cx, |this, window, cx| this.import_theme_from(path, window, cx));
        }).detach();
    }

    fn export_theme(&mut self, id: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_new_path(&crate::app::downloads_folder(), Some(&format!("{id}.{}", hangar_themes::package::EXTENSION)));
        cx.spawn_in(window, async move |this, cx| {
            let path = match prompt.await {
                Ok(Ok(Some(path))) => path,
                Ok(Ok(None)) => return,
                _ => { let _ = this.update_in(cx, |_, window, cx| window.push_notification(Notification::error(tr("save_dialog_failed")), cx)); return; }
            };
            let target = path.clone();
            let result = cx.background_executor().spawn(async move { themes::export(id, &target) }).await;
            let _ = this.update_in(cx, |_, window, cx| match result {
                Ok(()) => window.push_notification(Notification::success(tr("themes_exported").replace("{path}", &path.display().to_string())), cx),
                Err(reason) => window.push_notification(Notification::error(tr("themes_export_failed").replace("{reason}", &reason)), cx),
            });
        }).detach();
    }

    fn delete_theme(&mut self, id: &'static str, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        chrome::confirm_alert(window, cx, tr("themes_delete_title").replace("{name}", &name), tr("themes_delete_desc"), tr("themes_delete"),
            ButtonVariant::Danger, move |window, cx| {
                let name = name.clone();
                let weak = weak.clone();
                let _ = weak.update(cx, |_, cx| {
                    cx.spawn_in(window, async move |this, cx| {
                        let result = cx.background_executor().spawn(async move { themes::remove(id) }).await;
                        let _ = this.update_in(cx, |this, window, cx| match result {
                            Ok(()) => {
                                if themes::active_id(&appearance::get()) == id {
                                    this.apply_theme(hangar_themes::builtin::CLASSIC, window, cx);
                                }
                                window.push_notification(Notification::success(tr("themes_deleted").replace("{name}", &name)), cx);
                                cx.notify();
                            }
                            Err(reason) => window.push_notification(Notification::error(reason), cx),
                        });
                    }).detach();
                });
                true
            });
    }

    /// Cartão de um tema: miniatura nas cores dele, o nome na fonte dele e a marca de escolhido ou personalizado.
    fn theme_card(&self, entry: &themes::Entry, active: bool, custom: bool, live: bool, cx: &mut Context<Self>) -> AnyElement {
        let s = theme::theme_swatch(entry);
        let art = theme::theme_art(&s, if live { 52. } else { 66. });
        let id = intern_id(&entry.id);
        let family: SharedString = entry.fonts.ui.clone().unwrap_or_else(|| theme::ui_font().to_owned()).into();
        let mark = if active && custom {
            None
        } else if active {
            Some(chrome::small_icon(IconName::Check, 14., theme::accent_text()).into_any_element())
        } else if entry.is_user() {
            Some(div().flex_shrink_0().text_size(px(10.5)).text_color(theme::faint()).child(tr("themes_user")).into_any_element())
        } else { None };
        div().id(SharedString::from(format!("theme-card-{id}"))).min_w_0().when(live, |el| el.w(px(104.))).p(px(6.)).flex().flex_col().gap(px(6.))
            .rounded(px(12.)).border_2().border_color(if active { theme::accent() } else { transparent_black() })
            .when(!active, |el| el.hover(|style| style.bg(theme::hover())))
            .cursor_pointer()
            // Focável, a GPUI entrega Enter e Espaço como clique.
            .focusable().tab_stop(true).role(Role::Button).aria_selected(active).aria_label(entry.name.clone())
            .focus_visible(|el| el.border_color(theme::accent_focus()))
            .tooltip({
                let mut tip = entry.name.clone();
                let description = if active && custom { tr("themes_custom_hint") } else { entry.description.clone() };
                if !description.is_empty() { tip.push_str(&format!("\n{description}")); }
                move |window, cx| Tooltip::new(tip.clone()).build(window, cx)
            })
            .child(art.relative().when(active && custom, |el| el.child(div().absolute().left(px(4.)).bottom(px(4.)).px(px(5.))
                .rounded_full().bg(theme::raised()).text_size(px(10.5)).text_color(theme::text()).child(tr("themes_custom")))))
            .child(div().flex().items_center().gap(px(6.)).px(px(2.))
                .child(div().flex_1().min_w_0().truncate().font_family(family).text_size(px(13.)).font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text()).child(entry.name.clone()))
                .children(mark))
            .on_click(cx.listener(move |this, _, window, cx| this.choose_theme(id, window, cx)))
            .into_any_element()
    }

    /// Corpo da seção Temas: a galeria, as ações e a área que aceita o arquivo arrastado.
    pub(super) fn themes_body(&self, a: &Appearance, inset: Pixels, width: f32, cx: &mut Context<Self>) -> Div {
        let active = themes::active_id(a);
        let custom = themes::customized(a);
        let entries = themes::all();
        let current = themes::find(active);
        let live = self.settings_ui.live;
        let columns = gallery_columns(width - 2. * f32::from(inset) - 2., a.ui_text_offset);
        let cards = div().px(inset)
            .map(|el| if live { el.flex().flex_wrap().gap(px(6.)) } else { el.grid().grid_cols(columns).gap(px(CARD_GAP)) })
            .children(entries.iter().map(|entry| self.theme_card(entry, entry.id == active, custom, live, cx)))
            .when(!live, |el| el.child(Button::new("theme-drop").ghost().w_full().h_auto().min_h(px(108.))
                .rounded(px(12.)).border_1().border_dashed().border_color(theme::border_strong())
                .accessibility_label(tr("themes_import")).on_click(cx.listener(|this, _, window, cx| this.pick_theme_file(window, cx)))
                .child(div().w_full().min_w_0().flex().flex_col().items_center().gap(px(6.))
                    .child(chrome::small_icon(IconName::Download, 18., theme::accent_text()))
                    .child(div().w_full().whitespace_normal().text_center().text_size(px(12.)).text_color(theme::muted()).child(tr("themes_drop_hint"))))));
        let cards = if live { cards } else { popup::anchor(cards, crate::tour::anchors::THEMES_GALLERY) };
        let problems = themes::problems();
        let button = |id: &'static str, key: &'static str, icon: IconName| Button::new(id).outline().small().icon(icon).label(tr(key));
        let save_row = (custom && self.settings_ui.theme_save_open).then(|| {
            div().px(inset).flex().flex_wrap().items_center().gap_2()
                .child(div().flex_1().min_w(px(180.)).max_w(px(300.))
                    .child(Input::new(&self.settings_ui.theme_save_name).small()))
                .child(Button::new("theme-save-confirm").small()
                    .custom(ButtonCustomVariant::new(cx).color(theme::accent()).foreground(theme::on_accent())
                        .hover(theme::accent_press()).active(theme::accent_press()))
                    .bg(theme::accent()).text_color(theme::on_accent())
                    .label(tr("themes_save_confirm"))
                    .on_click(cx.listener(|this, _, window, cx| this.confirm_save_theme(window, cx))))
                .child(Button::new("theme-save-cancel").outline().small().label(tr("cancel"))
                    .on_click(cx.listener(|this, _, _, cx| { this.settings_ui.theme_save_open = false; cx.notify(); })))
        });
        let actions = div().px(inset).flex().flex_wrap().items_center().gap_2()
            .when(custom, |el| el.child(Button::new("theme-save-as").small()
                .custom(ButtonCustomVariant::new(cx).color(theme::accent()).foreground(theme::on_accent())
                    .hover(theme::accent_press()).active(theme::accent_press()))
                .bg(theme::accent()).text_color(theme::on_accent())
                .icon(IconName::Plus).label(tr("themes_save_as"))
                .on_click(cx.listener(|this, _, window, cx| this.open_save_theme(window, cx)))))
            .child(button("theme-import", "themes_import", IconName::Upload)
                .on_click(cx.listener(|this, _, window, cx| this.pick_theme_file(window, cx))))
            .when_some(current.clone(), |el, entry| {
                let id = intern_id(&entry.id);
                el.child(button("theme-export", "themes_export", IconName::Download).tooltip(entry.name.clone())
                    .on_click(cx.listener(move |this, _, window, cx| this.export_theme(id, window, cx))))
                    .when(entry.is_user(), |el| {
                        let name = entry.name.clone();
                        el.child(button("theme-delete", "themes_delete", IconName::Trash).when(!live, |el| el.ml_auto())
                            .on_click(cx.listener(move |this, _, window, cx| this.delete_theme(id, name.clone(), window, cx))))
                    })
            })
            .when(live, |el| el.child(div().flex_1().min_w(px(160.)).text_size(px(12.)).text_color(theme::faint()).whitespace_normal().child(tr("themes_drop_hint"))));
        div().pb(px(14.)).flex().flex_col().gap(px(12.))
            .drag_over::<ExternalPaths>(|style, _, _, _| style.bg(theme::accent_dim()))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                if let Some(path) = paths.paths().first() { this.import_theme_from(path.clone(), window, cx); }
            }))
            .child(cards)
            .child(actions)
            .children(save_row)
            .when(!problems.is_empty(), |el| el.child(div().px(inset).text_size(px(12.)).text_color(theme::warning_text()).whitespace_normal()
                .child(tr("themes_broken").replace("{list}", &problems.join("; ")))))
    }
}

const CARD_GAP: f32 = 12.;

fn gallery_columns(available: f32, text_offset: u8) -> u16 {
    let minimum = 172. + 10. * f32::from(text_offset);
    ((available + CARD_GAP) / (minimum + CARD_GAP)).floor().clamp(1., 6.) as u16
}

#[cfg(test)]
mod tests {
    use super::gallery_columns;
    use super::super::appearance_width;

    #[test]
    fn eleven_themes_and_import_fit_two_rows_beside_the_preview() {
        let inner = appearance_width(1594., true) - 34.;
        assert_eq!(gallery_columns(inner, 0), 6);
        assert_eq!(gallery_columns(inner, 4), 5);
        assert_eq!(gallery_columns(352., 0), 1);
        assert_eq!(gallery_columns(356., 0), 2);
    }
}

/// O id do tema como `&'static`, para os cliques guardarem sem clonar a cada quadro.
fn intern_id(id: &str) -> &'static str { appearance::ThemeId::intern(id).0 }
