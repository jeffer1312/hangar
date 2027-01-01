//! A folha Aparência do Assistente: personagem, cor, quais peças aparecem e a personalidade. Cada toque já vale na tela e vai
//! para a fila de gravação; a folha usa as cores do app, não as do quadro.
use super::super::super::settings::{page_kit, to_hex};
use super::super::*;
use super::look::{own_picture, ready_picture};
use super::model::Change;
use super::own::{Step, Tile};
use super::piece_title;
use crate::media::MediaState;
use gpui_kit::base::Button as Press;
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use hangar_assistant_look::{Accent, Character, READY_CHARACTERS};

pub(super) const WIDTH: f32 = 372.;
const PAD: f32 = 18.;
/// As cinco cores prontas e o nome de cada uma para o leitor de tela.
const ACCENTS: [(&str, &str); 5] = [("#7c87e8", "assistant_look_color_violet"), ("#ff7a59", "assistant_look_color_orange"), ("#2ec4b6", "assistant_look_color_teal"),
    ("#f0b429", "assistant_look_color_yellow"), ("#e86aa6", "assistant_look_color_pink")];
const SWATCH: f32 = 36.;

fn heading(text: String) -> Div { div().mt(px(17.)).mb(px(9.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::muted()).child(text) }

/// O anel de quem está escolhido, com folga em volta; sem escolha, o mesmo espaço vazio.
fn ring(selected: bool, radius: f32) -> Div {
    div().flex_shrink_0().p(px(2.)).border_2().border_color(if selected { theme::accent() } else { transparent_black() }).rounded(px(radius))
}

/// As cores em volta do círculo: o botão da cor livre.
fn paint_wheel(bounds: Bounds<Pixels>, window: &mut Window) {
    const SLICES: usize = 36;
    let (center, radius) = (bounds.center(), f32::from(bounds.size.width) / 2.);
    let edge = |at: f32| { let angle = at / SLICES as f32 * std::f32::consts::TAU; point(center.x + px(radius * angle.sin()), center.y - px(radius * angle.cos())) };
    for slice in 0..SLICES {
        let mut path = PathBuilder::fill();
        path.move_to(center);
        // Meia fatia a mais: sem fresta entre uma e outra.
        for step in 0..=3 { path.line_to(edge(slice as f32 + step as f32 * 0.5)); }
        path.line_to(center);
        if let Ok(path) = path.build() { window.paint_path(path, hsla(slice as f32 / SLICES as f32, 0.8, 0.64, 1.)); }
    }
}

impl Hangar {
    /// O botão "Aparência". Aberta da conversa, a folha volta ao quadro, que é o que ela muda.
    pub(in crate::app) fn toggle_look_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.close_look_sheet(cx) {
            self.assistant.board.sheet = true;
            self.leave_board_conversation(cx);
            self.assistant.cards_inbox.open = false;
            let accent = self.board_look().accent.rgb();
            let state = cx.new(|cx| {
                let mut state = ColorPickerState::new(window, cx);
                state.set_value(rgb(accent), window, cx);
                state
            });
            let changes = cx.subscribe(&state, |this, _, event: &ColorPickerEvent, cx| {
                let ColorPickerEvent::Change(Some(color)) = event else { return };
                this.choose_accent(&format!("#{:06x}", to_hex(*color)), cx);
            });
            // A página é guardada: o foco do teclado e a aba do seletor só aparecem se ela for redesenhada.
            let moves = cx.observe(&state, |this, _, cx| this.redraw(panes::Area::Assistant, cx));
            self.assistant.board.picker = Some((state, [changes, moves]));
            self.load_look_pictures(cx);
            self.open_personality(window, cx);
            self.read_drawing(window, cx);
        }
        cx.notify();
    }

    fn choose_accent(&mut self, hex: &str, cx: &mut Context<Self>) {
        let Some(accent) = Accent::parse(hex).filter(|accent| *accent != self.board_look().accent) else { return };
        self.change_look(Change::Accent(accent), cx);
    }

    fn choose_character(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(character) = Character::parse(id).filter(|character| *character != self.board_look().character) else { return };
        self.change_look(Change::Character(character), cx);
    }

    pub(in crate::app) fn render_look_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.assistant.board.sheet && self.assistant_board_shown();
        let shown = motion::turn("assistant-look-sheet-turn", open, motion::BOARD_SHEET, window, cx);
        if shown <= 0. { return None; }
        let look = self.board_look();
        let board = &self.assistant.board;
        let owner = self.assistant.owner.as_deref();
        let (loading, known) = (board.look_loading(owner), board.known_view(owner).is_some());
        // Com o arquivo quebrado o servidor recusa tudo até ele ser consertado ou trocado.
        let locked = board.view.as_ref().is_some_and(|view| view.error.is_some());
        // Saindo, a folha já devolveu o aviso ao quadro.
        let notices = if open { self.render_board_notices(cx) } else { None };
        let accent: Hsla = rgb(look.accent.rgb()).into();
        let photo = |image: &Arc<RenderImage>| img(image.clone()).h(px(58.)).w(px(70.)).object_fit(ObjectFit::Contain).into_any_element();
        let face = |key: Option<String>| match key.map(|key| board.pictures.get(&key)) {
            None => AssistantMark::new("assistant-look-orb", 38., MarkMode::Still).colors(accent, accent).into_any_element(),
            Some(Some(MediaState::Image(image))) => photo(image),
            Some(Some(MediaState::Failed(_))) => chrome::small_icon(IconName::ImageOff, 18., theme::faint()).into_any_element(),
            Some(_) => div().into_any_element(),
        };
        let tile = |id: &str, name: String, selected: bool, face: AnyElement| Press::new(SharedString::from(format!("assistant-look-character-{id}")))
            .w(px((WIDTH - 2. * PAD) / 4. - 1.)).flex().flex_col().items_center().gap(px(3.)).cursor_pointer()
            .accessibility_label(name.clone()).aria_selected(selected).disabled(locked)
            .focus_visible(|s| s.opacity(0.8))
            .child(ring(selected, 16.).child(div().w(px(74.)).h(px(70.)).rounded(px(12.)).border_1().border_color(theme::border()).bg(theme::raised())
                .flex().items_center().justify_center().overflow_hidden().child(face)))
            .child(div().w_full().text_center().whitespace_normal().text_size(px(12.)).text_color(theme::text()).child(name));
        let mut characters = div().flex().flex_wrap().gap_y(px(8.)).children(READY_CHARACTERS.into_iter().map(|id| {
            tile(id, tr_shared(&format!("assistant_character_{id}"), &[]), look.character.as_str() == id, face(ready_picture(id)))
                .on_click(cx.listener(move |this, _, _, cx| this.choose_character(id, cx)))
        }));
        let makes = self.makes_characters();
        let own = board.view.as_ref().filter(|_| makes).map_or(&[][..], |view| view.own_characters.as_slice());
        for (at, image) in own.iter().enumerate() {
            let id = Character::own(image);
            let name = tr_shared("assistant_create_mine", &[("n", &(at + 1).to_string())]);
            characters = characters.child(tile(id.as_str(), name, look.character == id, face(Some(own_picture(image))))
                .on_click(cx.listener(move |this, _, _, cx| this.choose_character(id.as_str(), cx))));
        }
        if makes {
            let (face, name) = match board.creator.as_ref().map_or(Tile::New, |(creator, _)| creator.read(cx).tile()) {
                Tile::New => (chrome::small_icon(IconName::Plus, 24., theme::accent()).into_any_element(), "assistant_create_tile"),
                Tile::Drawing => (chrome::Spinner::new("assistant-look-drawing", IconName::LoaderCircle, px(24.), theme::accent()).into_any_element(), "assistant_create_drawing"),
                Tile::Ready(Some(image)) => (photo(&image), "assistant_create_ready"),
                Tile::Ready(None) => (chrome::small_icon(IconName::Sparkles, 22., theme::accent()).into_any_element(), "assistant_create_ready"),
            };
            characters = characters.child(tile("new", tr_shared(name, &[]), false, face).on_click(cx.listener(|this, _, window, cx| this.open_creator(Step::Pick, window, cx))));
        }
        let worn = look.character.image().filter(|image| own.contains(image)).map(|image| div().mt(px(8.)).flex().child(Button::new("assistant-look-delete-character").ghost().small()
            .label(tr_shared("assistant_create_delete", &[])).loading(board.erase.loading).disabled(locked || board.erase.loading)
            .on_click(cx.listener(move |this, _, window, cx| this.ask_delete_character(image.clone(), window, cx)))));
        let erase_failed = board.erase_failure(&look.character).map(|reason| div().id("assistant-look-delete-failed").role(Role::Alert).mt(px(6.)).text_size(px(13.)).text_color(theme::warning_text())
            .whitespace_normal().child(reason));
        let made = board.made_undo().map(|undo| div().mt(px(8.)).child(self.render_look_change(undo, cx)));

        let ready = ACCENTS.iter().any(|(hex, _)| *hex == look.accent.as_str());
        let swatches = div().flex().items_center().gap(px(3.)).children(ACCENTS.into_iter().map(|(hex, name)| {
            let color = Accent::parse(hex).map_or(0, |accent| accent.rgb());
            let selected = look.accent.as_str() == hex;
            Press::new(SharedString::from(format!("assistant-look-color-{hex}"))).cursor_pointer().accessibility_label(tr_shared(name, &[])).aria_selected(selected).disabled(locked)
                .focus_visible(|s| s.opacity(0.8))
                .child(ring(selected, 22.).child(div().size(px(SWATCH)).rounded_full().bg(rgb(color))))
                .on_click(cx.listener(move |this, _, _, cx| this.choose_accent(hex, cx)))
        })).children(board.picker.as_ref().filter(|_| !locked).map(|(state, _)| ring(!ready, 22.).child(div().relative().size(px(SWATCH))
            .child(canvas(|_, _, _| {}, |bounds, _, window, _| paint_wheel(bounds, window)).absolute().inset_0())
            // O gatilho do kit é do tamanho do ícone: transparente, ele cobre o círculo inteiro.
            .child(div().absolute().inset_0().cursor_pointer().child(ColorPicker::new(state).anchor(Anchor::TopRight).accessibility_label(tr_shared("assistant_look_color_free", &[]))
                .icon(Icon::new(IconName::Palette).size(px(SWATCH)).text_color(transparent_black())))))));

        let mut pieces = div().flex().flex_col();
        let drawn = self.board_known();
        for piece in look.pieces.iter().filter(|piece| drawn.contains(&piece.id.as_str())) {
            let (weak, id, title) = (cx.entity().downgrade(), piece.id.clone(), piece_title(&piece.id));
            let toggle = page_kit::toggle(SharedString::from(format!("assistant-look-piece-{id}")), piece.on, locked, title.clone(), window, cx,
                move |on, _, cx| { let _ = weak.update(cx, |this, cx| this.change_look(Change::Show { id: id.clone(), on }, cx)); });
            pieces = pieces.child(div().h(px(36.)).flex().items_center().justify_between().gap(px(12.)).text_size(px(14.5)).font_weight(FontWeight::MEDIUM).child(title).child(toggle));
        }
        let personality = self.render_personality(look.personality, locked, cx);
        let reset = Button::new("assistant-look-reset").outline().label(tr_shared("assistant_look_reset", &[])).disabled(locked)
            .on_click(cx.listener(|this, _, _, cx| this.reset_look(cx)));

        let title = div().flex().items_center().child(div().flex_1().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).child(tr_shared("assistant_look_title", &[])))
            .child(chrome::icon_button("assistant-look-close", IconName::Close, tr("close"), cx).on_click(cx.listener(|this, _, window, cx| this.toggle_look_sheet(window, cx))));
        Some(div().id("assistant-look-sheet").role(Role::Dialog).aria_label(tr_shared("assistant_look_title", &[])).occlude()
            .absolute().top_0().bottom_0().right(px(-60. * (1. - shown))).w(px(WIDTH)).opacity(shown)
            .bg(theme::surface()).border_l_1().border_color(theme::border()).text_color(theme::text())
            .shadow(vec![BoxShadow { color: gpui_kit::black().opacity(0.45), offset: point(px(-30.), px(0.)), blur_radius: px(80.), spread_radius: px(0.), inset: false }])
            .child(self.mark_cover(panes::Area::Assistant))
            .child(div().id("assistant-look-scroll").size_full().overflow_y_scroll().p(px(PAD)).flex().flex_col()
                .child(title).children(notices.map(|notices| div().mt(px(12.)).child(notices)))
                .when(loading, |el| el.child(heading(tr("loading"))))
                // Sem a aparência da dona, o padrão marcado passaria pela escolha dela.
                .when(known, |el| el.child(heading(tr_shared("assistant_look_character", &[]))).child(characters).children(worn).children(erase_failed).children(made)
                    .child(heading(tr_shared("assistant_look_color", &[]))).child(swatches)
                    .child(heading(tr_shared("assistant_look_pieces", &[]))).child(pieces)
                    .children(personality.map(|personality| div().child(heading(tr_shared("assistant_personality_title", &[]))).child(personality)))
                    .child(div().mt(px(22.)).flex().child(reset))))
            .into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{ACCENTS, Accent};
    use hangar_assistant_look::Look;

    #[test]
    fn the_ready_colors_are_valid_and_start_with_the_default() {
        assert!(ACCENTS.iter().all(|(hex, _)| Accent::parse(hex).is_some_and(|accent| accent.as_str() == *hex)));
        assert_eq!(Look::default().accent.as_str(), ACCENTS[0].0);
    }
}
