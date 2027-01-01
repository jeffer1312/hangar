//! O quadro do Assistente do Hangar: o personagem com o balão no meio e, dos lados, as peças que a pessoa escolheu, com as
//! cores dela (`hangar-assistant-look`). A conversa continua inteira, aberta pelo balão e pelo botão "Conversa".
use super::*;
use super::inbox::Slot;
use super::suggestion::session_place;
use super::super::links::open_link_later;
use super::super::sidebar::{self, Target};
use gpui_kit::base::Button as Press;
use gpui_kit::component::color_picker::ColorPickerState;
use hangar_assistant_look::{Colors, Look, Patch, Piece, Side, Surface, Tone, View as LookView};
use std::cell::RefCell;

mod character;
mod kept;
mod look;
mod model;
mod sheet;

pub(crate) use character::CharacterFace;
use kept::Kept;
use look::{Picture, Remembered, background_picture, character_picture};
pub(crate) use model::mix_colors;
use model::{Place, Queue, Step, column, no_change, place_of, place_piece, sessions_left, step_place};

/// Abaixo disto as três colunas não cabem e o quadro vira uma só.
const THREE_COLUMNS: f32 = 940.;
/// A margem do quadro, a coluna do meio e os limites das peças.
const MARGIN: f32 = 40.;
const MIDDLE: f32 = 340.;
const PIECE_MIN: f32 = 260.;
const PIECE_MAX: f32 = 390.;
const SINGLE_MAX: f32 = 620.;
const GAP: f32 = 16.;
const DRAWER: f32 = 440.;
/// A fala do Assistente que cabe no balão; a conversa tem o resto.
const SPEECH_MAX: usize = 180;

const BOARD: &str = "assistant-board";

fn piece_anchor(id: &str) -> String { format!("assistant-piece:{id}") }

/// A peça no ar: onde ela cairia agora e a altura do lugar que as outras abrem.
struct Lifted { id: String, place: Place, height: f32 }

/// As cores que a tela mostra, no caminho entre as de antes e as escolhidas.
#[derive(Clone, Copy)]
struct Paint { from: Colors, to: Colors, at: Instant }

impl Paint {
    fn now(&self) -> Colors {
        let t = motion::BOARD_COLOR.ease(motion::BOARD_COLOR.raw(self.at));
        if t >= 1. { self.to } else { mix_colors(self.from, self.to, t) }
    }
}

#[derive(Default)]
pub(in crate::app) struct Board {
    /// A conversa está no lugar do quadro.
    pub(in crate::app) conversation: bool,
    /// A pessoa falou pelo quadro: o balão mostra a resposta no lugar do resumo.
    pub(super) talking: bool,
    view: Option<LookView>,
    read_error: Option<String>,
    save_error: Option<String>,
    queue: Queue,
    reading: bool,
    read_seq: u64,
    /// A aparência mudou durante uma gravação: lê de novo quando ela acabar.
    reread: bool,
    restoring: bool,
    /// O último `look_rev` do evento da lista.
    seen_rev: Option<String>,
    recalled: bool,
    remembered: Option<Remembered>,
    pictures: HashMap<String, Picture>,
    kept: Remote<Vec<Kept>>,
    pub(super) sheet: bool,
    picker: Option<(Entity<ColorPickerState>, Subscription)>,
    paint: Option<Paint>,
    lifted: Option<Lifted>,
    /// As peças de cada lado (a coluna única usa o primeiro), para as vizinhas deslizarem quando a ordem muda.
    flips: Option<[Rc<RefCell<motion::FlipBook>>; 2]>,
}

/// O que se arrasta: o nome da peça está em `Board::lifted`.
struct PieceDrag;

/// A peça no ponteiro. Lida do app a cada quadro: uma resposta que chega no meio do arraste já aparece nela.
struct PieceGhost { hangar: WeakEntity<Hangar>, id: String, width: f32 }

impl Render for PieceGhost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (id, width) = (self.id.clone(), self.width);
        self.hangar.update(cx, |this, cx| this.render_lifted_piece(&id, width, window, cx)).unwrap_or_else(|_| div().into_any_element())
    }
}

/// O peso de um botão dentro de uma peça: cheio na cor escolhida, só contorno ou só texto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Weight { Full, Line, Quiet }

/// Veste o botão do kit com as cores da página; fora dela devolve o botão como veio. O kit lê o tema do app ao desenhar, e a
/// peça pode ser clara num app escuro.
pub(crate) fn page_button(button: Button, weight: Weight, cx: &App) -> Button {
    if !theme::in_page() { return button; }
    let full = weight == Weight::Full;
    let (back, ink) = if full { (theme::accent(), theme::on_accent()) } else { (transparent_black(), theme::text()) };
    let over = if full { theme::accent().opacity(0.85) } else { theme::hover() };
    button.custom(ButtonCustomVariant::new(cx).color(back).foreground(ink).hover(over).active(over))
        .when(weight == Weight::Line, |el| el.outline())
        // O kit dilui a cor do botão próprio: fundo e contorno vão ditos.
        .border_color(if weight == Weight::Line { theme::border_strong() } else { back }).bg(back).h(px(31.)).px(px(13.)).rounded(px(9.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD)
}

/// A moldura de uma peça: fundo opaco, para o texto se ler sobre qualquer cor ou imagem do quadro.
pub(crate) fn piece_card(title: String, count: usize, handle: impl FnOnce(Div) -> AnyElement, menu: Option<AnyElement>, body: Vec<AnyElement>) -> Div {
    let head = div().w_full().pl(px(16.)).pr(px(10.)).pt(px(11.)).pb(px(2.)).min_h(px(36.)).flex().items_center().gap(px(7.))
        .text_size(px(14.5)).text_color(theme::text())
        .child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(title))
        .when(count > 0, |el| el.child(div().font_weight(FontWeight::MEDIUM).text_color(theme::muted()).font_features(chrome::tabular()).child(count.to_string())))
        .child(div().flex_1()).children(menu);
    div().w_full().flex_shrink_0().flex().flex_col().pb(px(14.)).rounded(px(16.)).border_1().border_color(theme::border()).bg(theme::surface())
        .shadow(vec![chrome_shadow(0.2, 30., 10.)]).child(handle(head))
        .children(body.into_iter().enumerate().map(|(at, row)| div().mx(px(16.))
            .map(|el| if at == 0 { el.mt(px(4.)) } else { el.mt(px(11.)).pt(px(11.)).border_t_1().border_color(theme::muted().opacity(0.26)) }).child(row)))
}

fn chrome_shadow(alpha: f32, blur: f32, down: f32) -> BoxShadow {
    BoxShadow { color: gpui_kit::black().opacity(alpha), offset: point(px(0.), px(down)), blur_radius: px(blur), spread_radius: px(0.), inset: false }
}

/// A fala do Assistente em cima do personagem.
pub(crate) fn speech(text: impl IntoElement) -> Div {
    div().w_full().min_h(px(50.)).px(px(16.)).py(px(13.)).flex().items_center().rounded(px(16.)).border_1().border_color(theme::border()).bg(theme::surface())
        .shadow(vec![chrome_shadow(0.2, 30., 10.)]).text_size(px(15.5)).font_weight(FontWeight::MEDIUM).text_color(theme::text())
        .child(div().flex_1().min_w_0().whitespace_normal().child(text))
}

/// O nome de um item com a máquina ao lado e, embaixo, o que ele diz; as ações ficam à direita, ou embaixo quando são várias.
pub(crate) fn board_item(title: String, place: Option<String>, line: Option<AnyElement>, ends: Vec<AnyElement>) -> Div {
    let words = board_words(title, place, line);
    if ends.len() > 1 { return div().flex().flex_col().gap(px(8.)).child(words).child(div().flex().flex_wrap().gap(px(8.)).children(ends)); }
    div().flex().items_center().gap(px(12.)).child(words.flex_1()).children(ends.into_iter().map(|end| div().flex_shrink_0().child(end)))
}

pub(super) fn board_words(title: String, place: Option<String>, line: Option<AnyElement>) -> Div {
    div().min_w_0().flex().flex_col().gap(px(1.))
        .child(div().min_w_0().flex().flex_wrap().items_baseline().gap_x(px(7.))
            .child(div().min_w_0().whitespace_normal().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(title))
            .children(place.map(|place| div().text_size(px(12.5)).text_color(theme::muted()).child(place))))
        .children(line.map(|line| div().text_size(px(14.)).text_color(theme::body_text()).whitespace_normal().child(line)))
}

fn piece_title(id: &str) -> String { tr_shared(&format!("assistant_piece_{id}"), &[]) }

/// A fala sem marcação, numa linha.
fn plain_speech(text: &str) -> String {
    crate::conversation::one_line(&super::super::capsule_look::strip_markdown_inline(text), SPEECH_MAX)
}

/// "3 …" ou "1 …", do par `<key>_one|many`.
fn counted(key: &str, n: usize) -> String {
    if n == 1 { tr_shared(&format!("{key}_one"), &[]) } else { tr_shared(&format!("{key}_many"), &[("count", &n.to_string())]) }
}

/// O que o balão diz: a resposta a quem falou por ele; senão, o que espera a pessoa; senão, a última fala. `None` é o
/// Assistente ainda escrevendo.
fn speech_text(messages: &[Message], talking: bool, sessions: usize, others: usize) -> Option<String> {
    let last = |list: &[Message]| list.iter().rev().find(|m| m.kind == MessageKind::Assistant && !m.text.trim().is_empty()).map(|m| plain_speech(&m.text));
    if talking {
        let asked = messages.iter().rposition(|m| m.kind == MessageKind::Owner).map_or(0, |at| at + 1);
        return last(&messages[asked..]);
    }
    Some(if sessions > 0 { counted("assistant_board_sessions", sessions) }
        else if others > 0 { counted("assistant_board_waiting", others) }
        else { last(messages).unwrap_or_else(|| tr_shared("assistant_board_quiet", &[])) })
}

/// O que uma peça mostra no lugar dos itens, ou depois deles.
enum Note { Loading, Empty(&'static str), Failed(String) }

impl Hangar {
    /// O quadro está na tela, com a dona respondendo; a conversa aberta por ele não conta.
    pub(in crate::app) fn assistant_board_shown(&self) -> bool {
        self.assistant.open && !self.assistant.board.conversation && self.assistant_supports_look() && matches!(self.assistant_view(), View::Ready(..))
    }

    /// A dona da última aparência conhecida não responde e nenhuma outra máquina roda o Assistente: o nome dela, com o motivo.
    pub(super) fn board_away(&self) -> Option<String> {
        if self.assistant.owner.is_some() || self.assistant_probing() { return None; }
        let kept = self.assistant.board.remembered.as_ref()?;
        let machine = self.assistant.machines.iter().find(|m| m.key == kept.key)?;
        match &machine.status { Probe::Failed(reason) => Some(with_reason(&machine.label, reason)), _ => None }
    }

    pub(super) fn toggle_board_conversation(&mut self, cx: &mut Context<Self>) {
        let board = &mut self.assistant.board;
        board.conversation = !board.conversation;
        board.sheet = false;
        if board.conversation { self.assistant.scroll.scroll_to_bottom(); } else { self.reload_inbox(true, cx); }
        cx.notify();
    }

    /// Esc na página: fecha a folha Aparência e volta da conversa ao quadro antes de fechar a página.
    pub(in crate::app) fn board_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if std::mem::take(&mut self.assistant.board.sheet) { cx.notify(); return true; }
        if self.assistant.board.conversation && self.assistant_supports_look() { self.toggle_board_conversation(cx); return true; }
        false
    }

    /// As cores do quadro agora, para o que fica fora dele e acompanha a cor escolhida (o Enviar do compositor).
    pub(super) fn board_paint(&self) -> Option<Colors> { self.assistant.board.paint.as_ref().filter(|_| self.assistant_board_shown()).map(Paint::now) }

    fn paint_board(&mut self, look: &Look, window: &Window, cx: &App) -> Colors {
        let tone = match look.surface {
            Surface::Dark => Tone::Dark,
            Surface::Light => Tone::Light,
            Surface::Auto => if theme::is_dark() { Tone::Dark } else { Tone::Light },
        };
        let to = Colors::of(&look.accent, tone);
        let paint = self.assistant.board.paint.get_or_insert(Paint { from: to, to, at: Instant::now() });
        if paint.to != to { *paint = Paint { from: if chrome::motion_allowed(cx) { paint.now() } else { to }, to, at: Instant::now() }; }
        let now = paint.now();
        if now != to { motion::request_frame(window, cx); }
        now
    }

    /// `composer`: o campo de mensagem; sem ele, a dona está fora do ar (`away`, a máquina e o motivo).
    pub(super) fn render_board(&mut self, composer: Option<AnyElement>, away: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // Solta fora do quadro, a peça volta ao lugar.
        if !cx.has_active_drag() { self.assistant.board.lifted = None; }
        let look = self.board_look();
        let colors = self.paint_board(&look, window, cx);
        let floating = theme::is_floating();
        let taken = if self.assistant.cards_inbox.open && away.is_none() { DRAWER } else { 0. } + if floating { 20. } else { 0. };
        let width = f32::from(window.viewport_size().width) - taken;
        let corner = px(if floating { theme::panel_radius() } else { 0. });
        let floor = theme::with_page(&colors, theme::page_floor);
        let background = self.board_background(&look, corner, window, cx);
        let content = theme::with_page(&colors, || self.render_board_content(&look, away.as_deref(), width, window, cx));
        // Os avisos com Desfazer são do app, nas cores dele; com a gaveta aberta, ela os mostra.
        let drawer_closed = !self.assistant.cards_inbox.open;
        let undo = self.render_suggestion_undo(cx);
        let batch_undo = drawer_closed.then(|| self.render_cards_inbox_undo(cx)).flatten();
        let toasts = if drawer_closed { self.render_inbox_toasts(cx) } else { Vec::new() };
        div().relative().size_full().flex().flex_col().bg(floor).rounded_b(corner).children(background)
            .child(div().relative().flex_1().min_h_0().flex().flex_col().child(content).children(undo).children(batch_undo).children(toasts))
            .children(composer).into_any_element()
    }

    /// A imagem de fundo, atrás de tudo, entrando de leve quando troca.
    fn board_background(&self, look: &Look, corner: Pixels, window: &mut Window, cx: &App) -> Option<AnyElement> {
        let key = background_picture(look)?;
        let Some(Picture::Ready(image)) = self.assistant.board.pictures.get(&key) else { return None };
        let shown = motion::enter(SharedString::from(format!("assistant-board-{key}")), motion::BOARD_BACKGROUND, window, cx);
        Some(div().absolute().inset_0().overflow_hidden().opacity(shown)
            .child(img(image.clone()).size_full().object_fit(ObjectFit::Cover).rounded_b(corner)).into_any_element())
    }

    fn render_board_content(&mut self, look: &Look, away: Option<&str>, width: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let single = width < THREE_COLUMNS;
        let notices = self.render_board_notices(away.is_some(), cx);
        let pieces = match &self.assistant.board.lifted { Some(lifted) => place_piece(&look.pieces, &lifted.id, lifted.place), None => look.pieces.clone() };
        let bubble = self.render_board_speech(away, cx);
        let middle = |this: &mut Self, height: Option<f32>, cx: &mut Context<Self>| {
            let character = this.render_board_character(look, cx);
            let room = div().w_full().max_w(px(MIDDLE)).flex().justify_center().child(character);
            div().flex().flex_col().items_center().child(div().w(px(MIDDLE - 20.)).max_w_full().child(bubble))
                .map(|el| match height {
                    Some(height) => el.w_full().child(room.h(px(height)).mt(px(14.))),
                    None => el.flex_1().min_w_0().h_full().pb(px(20.)).child(div().flex_1().min_h_0().w_full().flex().flex_col().items_center().justify_end().child(room.h_full().max_h(px(430.)))),
                })
        };
        let body = if single {
            let middle = middle(self, Some(260.), cx);
            let list = self.render_board_column(&pieces, None, single, (width - 2. * 20.).min(SINGLE_MAX), away.is_some(), window, cx);
            div().id("assistant-board-single").size_full().overflow_y_scroll().px(px(20.)).pt(px(20.)).pb(px(20.)).flex().flex_col().items_center().gap(px(GAP))
                .children(notices).child(middle).child(list).into_any_element()
        } else {
            let side = ((width - 2. * MARGIN - MIDDLE - 2. * GAP) / 2.).clamp(PIECE_MIN, PIECE_MAX);
            let middle = middle(self, None, cx);
            // A coluna rola sozinha; a folga dos lados deixa a sombra da peça inteira dentro do recorte da rolagem.
            let mut columns = [Side::Left, Side::Right].map(|at| {
                let list = self.render_board_column(&pieces, Some(at), single, side, away.is_some(), window, cx);
                Some(div().id(if at == Side::Left { "assistant-board-left" } else { "assistant-board-right" }).w(px(side + MARGIN)).h_full().flex_shrink_0()
                    .overflow_y_scroll().px(px(MARGIN / 2.)).pt(px(20.)).pb(px(24.)).child(list))
            });
            div().size_full().flex().flex_col().children(notices.map(|notices| div().px(px(MARGIN)).pt(px(14.)).child(notices)))
                .child(div().flex_1().min_h_0().px(px(MARGIN / 2.)).flex()
                    .children(columns[0].take()).child(middle.pt(px(20.))).children(columns[1].take())).into_any_element()
        };
        popup::anchor(div().id(BOARD).relative().flex_1().min_h_0().w_full(), BOARD)
            .on_drag_move::<PieceDrag>(cx.listener(move |this, event: &DragMoveEvent<PieceDrag>, _, cx| this.drag_piece(event.event.position, single, cx)))
            .on_drop(cx.listener(|this, _: &PieceDrag, _, cx| this.drop_piece(cx)))
            .child(body).into_any_element()
    }

    /// O que deu errado com a aparência: o arquivo quebrado, com a linha e a volta ao último bom; a leitura ou a gravação que
    /// falhou, com o motivo.
    fn render_board_notices(&self, away: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let board = &self.assistant.board;
        if away { return None; }
        let line = |id: &'static str, text: String, button: Button| div().id(id).role(Role::Alert).w_full().px(px(14.)).py(px(9.)).flex().flex_wrap().items_center().gap(px(10.))
            .rounded(px(12.)).border_1().border_color(theme::warning().opacity(0.5)).bg(theme::surface()).text_size(px(13.5)).text_color(theme::text())
            .child(chrome::small_icon(IconName::TriangleAlert, 15., theme::warning()))
            .child(div().flex_1().min_w(px(180.)).whitespace_normal().child(text)).child(button);
        let broken = board.view.as_ref().and_then(|view| view.error.as_ref()).map(|error| line("assistant-look-broken",
            tr_shared("assistant_look_broken", &[("line", &error.line.to_string()), ("reason", &error.message)]),
            page_button(Button::new("assistant-look-restore").small().label(tr_shared("assistant_look_restore", &[])), Weight::Full, cx)
                .loading(board.restoring).disabled(board.restoring).on_click(cx.listener(|this, _, _, cx| this.restore_look(cx)))));
        let retry = |id: &'static str, cx: &mut Context<Self>| page_button(Button::new(id).small().label(tr("retry")), Weight::Line, cx)
            .on_click(cx.listener(|this, _, _, cx| this.retry_look(cx)));
        let unread = board.read_error.as_ref().map(|error| line("assistant-look-unread", tr_shared("assistant_look_unread", &[("reason", error)]), retry("assistant-look-reread", cx)));
        let unsaved = board.save_error.as_ref().map(|error| line("assistant-look-unsaved", tr_shared("assistant_look_unsaved", &[("reason", error)]), retry("assistant-look-resend", cx)));
        let lines: Vec<_> = [broken, unread, unsaved].into_iter().flatten().collect();
        (!lines.is_empty()).then(|| div().w_full().flex().flex_col().gap(px(8.)).children(lines).into_any_element())
    }

    /// O balão: clicar abre a conversa. Com a dona fora do ar, diz qual é e oferece perguntar de novo.
    fn render_board_speech(&self, away: Option<&str>, cx: &mut Context<Self>) -> AnyElement {
        if let Some(machine) = away {
            let text = tr_shared("assistant_board_away", &[("machine", machine)]);
            let asking = !self.assistant.pending.is_empty();
            return speech(div().flex().flex_col().items_start().gap(px(10.)).child(text)
                .child(div().flex().flex_wrap().gap(px(8.))
                    .child(page_button(Button::new("assistant-board-ask-again").small().label(tr("retry")), Weight::Full, cx).loading(asking).disabled(asking)
                        .on_click(cx.listener(|this, _, _, cx| this.discover_assistant(cx))))
                    // Outra máquina respondeu: com a dona desligada de vez, o Assistente pode passar para ela.
                    .when(matches!(self.assistant_view(), View::Off), |el| el.child(page_button(Button::new("assistant-board-enable").small().label(tr("assistant_enable")), Weight::Line, cx)
                        .disabled(asking).on_click(cx.listener(|this, _, window, cx| this.enable_assistant(window, cx)))))
                    .children(self.render_assistant_notice()))).into_any_element();
        }
        let (sessions, others) = self.board_waiting(cx);
        let messages = self.assistant.messages.ok().map(|list| list.as_slice()).unwrap_or_default();
        let text = match speech_text(messages, self.assistant.board.talking, sessions, others) {
            Some(text) => div().line_clamp(4).child(text).into_any_element(),
            None => mark::TypingDots::new("assistant-board-typing").into_any_element(),
        };
        Press::new("assistant-board-speech").w_full().rounded(px(16.)).cursor_pointer().text_left()
            .hover(|s| s.opacity(0.92)).focus_visible(|s| s.border_2().border_color(theme::accent()))
            .accessibility_label(tr_shared("assistant_board_open_conversation", &[]))
            .child(speech(text)).on_click(cx.listener(|this, _, _, cx| this.toggle_board_conversation(cx))).into_any_element()
    }

    /// Quantas sessões esperam a pessoa e quantas outras coisas, sem contar a mesma duas vezes.
    fn board_waiting(&self, cx: &App) -> (usize, usize) {
        let rows = self.inbox_rows();
        let asks = rows.iter().filter(|(_, pending)| pending.ask.is_some()).count();
        (asks + self.board_sessions(cx).len(), rows.len() - asks)
    }

    fn render_board_character(&self, look: &Look, cx: &mut Context<Self>) -> AnyElement {
        if let Some(room) = self.orb_board_room() { return room; }
        let accent = look.accent.rgb();
        let face = |picture: Option<Arc<RenderImage>>| CharacterFace::new("assistant-board-character", picture, accent, theme::is_dark()).into_any_element();
        let Some(key) = character_picture(look) else { return face(None) };
        match self.assistant.board.pictures.get(&key) {
            Some(Picture::Ready(image)) => face(Some(image.clone())),
            Some(Picture::Failed(reason)) => div().size_full().flex().flex_col().justify_center().child(speech(div().flex().flex_col().items_start().gap(px(10.))
                .child(tr_shared("assistant_look_picture_failed", &[("reason", reason)]))
                .child(page_button(Button::new("assistant-look-picture-retry").small().label(tr("retry")), Weight::Line, cx).on_click(cx.listener(|this, _, _, cx| this.retry_look(cx)))))).into_any_element(),
            // O desenho chega em instantes: o lugar fica vazio, sem piscar outro personagem.
            _ => div().size_full().into_any_element(),
        }
    }

    // ------------------------------------------------------------------------------------------------- peças

    fn render_board_column(&mut self, pieces: &[Piece], side: Option<Side>, single: bool, width: f32, away: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let shown: Vec<String> = column(pieces, side).map(|piece| piece.id.clone()).collect();
        let flips = self.assistant.board.flips.get_or_insert_with(|| [(); 2].map(|()| Rc::new(RefCell::new(motion::FlipBook::paced(motion::BOARD_SLIDE)))));
        let book = flips[usize::from(side == Some(Side::Right))].clone();
        let keyed: Vec<(String, String)> = shown.iter().map(|id| (id.clone(), String::new())).collect();
        {
            let mut book = book.borrow_mut();
            book.sections(&keyed, Instant::now(), !chrome::motion_allowed(cx));
            book.order(&shown);
        }
        let first = if side == Some(Side::Right) { 1 } else { 0 };
        let mut list = div().w(px(width)).max_w_full().flex().flex_col().gap(px(GAP));
        for (at, id) in shown.iter().enumerate() {
            // As duas colunas entram alternadas, de cima para baixo. Contado também com a peça no ar: solta, ela não entra de novo.
            let delay = motion::BOARD_STEP * (at * 2 + first) as u64;
            let entered = motion::enter(SharedString::from(format!("assistant-piece-in-{id}")), motion::BOARD_IN.after(delay), window, cx);
            let hole = self.assistant.board.lifted.as_ref().filter(|lifted| lifted.id == *id).map(|lifted| lifted.height);
            let piece = match hole {
                Some(height) => div().w_full().h(px(height)).rounded(px(16.)).border_2().border_dashed().border_color(theme::accent().opacity(0.7)).into_any_element(),
                None => {
                    let piece = self.render_piece(id, Some((pieces, single, width)), away, window, cx);
                    div().relative().opacity(entered).top(px(16. * (1. - entered))).child(piece).into_any_element()
                }
            };
            // A âncora fica fora do deslize: o arraste mede o lugar de cada peça, não onde ela passa a caminho dele.
            list = list.child(popup::anchor(div().relative().w_full().child(motion::Flip::new(id.clone(), piece, book.clone())), piece_anchor(id)));
        }
        list
    }

    /// Uma peça. `placed`: a lista, se é coluna única e a largura, para o arraste e o menu "Mover"; nenhum é a peça no ar.
    fn render_piece(&self, id: &str, placed: Option<(&[Piece], bool, f32)>, away: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (mut rows, note) = self.piece_rows(id, away, window, cx);
        let count = rows.len();
        if let Some(note) = note { rows.push(self.render_piece_note(id, note, cx)); }
        let menu = placed.and_then(|(pieces, single, _)| self.render_move_menu(id, pieces, single, cx));
        let key = id.to_owned();
        let weak = cx.entity().downgrade();
        let handle = move |head: Div| {
            let Some((pieces, single, width)) = placed else { return head.into_any_element() };
            let Some(place) = place_of(pieces, &key, single) else { return head.into_any_element() };
            head.id(SharedString::from(format!("assistant-piece-head-{key}"))).cursor_grab().on_drag(PieceDrag, move |_, _, _, cx| {
                let height = popup::anchor_peek(&piece_anchor(&key)).map_or(120., |at| f32::from(at.size.height));
                let _ = weak.update(cx, |this, cx| { this.assistant.board.lifted = Some(Lifted { id: key.clone(), place, height }); cx.notify(); });
                let (hangar, id) = (weak.clone(), key.clone());
                cx.new(|_| PieceGhost { hangar, id, width })
            }).into_any_element()
        };
        piece_card(piece_title(id), count, handle, menu, rows)
    }

    /// A peça que acompanha o ponteiro: a mesma, um pouco maior e com a sombra de quem saiu do lugar.
    fn render_lifted_piece(&mut self, id: &str, width: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(colors) = self.assistant.board.paint.as_ref().map(Paint::now) else { return div().into_any_element() };
        let away = self.board_away().is_some();
        theme::with_page(&colors, || self.render_piece(id, None, away, window, cx).w(px(width * 1.03)).border_color(theme::accent().opacity(0.7))
            .shadow(vec![chrome_shadow(0.45, 50., 22.)]).cursor_grabbing().into_any_element())
    }

    /// "Mover", para quem não arrasta: só os passos que existem.
    fn render_move_menu(&self, id: &str, pieces: &[Piece], single: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let steps: Vec<(&'static str, Place)> = [("assistant_move_up", Step::Up), ("assistant_move_down", Step::Down), ("assistant_move_across", Step::Across)].into_iter()
            .filter_map(|(label, step)| Some((label, step_place(pieces, id, step, single)?))).collect();
        if steps.is_empty() { return None; }
        let (weak, id) = (cx.entity().downgrade(), id.to_owned());
        let label = tr_shared("assistant_move", &[("piece", &piece_title(&id))]);
        Some(chrome::icon_button(SharedString::from(format!("assistant-piece-move-{id}")), IconName::Ellipsis, label, cx)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                steps.iter().fold(sidebar::menu_style(menu), |menu, (label, place)| {
                    let (weak, id, place) = (weak.clone(), id.clone(), *place);
                    menu.item(PopupMenuItem::new(tr_shared(label, &[])).on_click(move |_, _, cx| { let _ = weak.update(cx, |this, cx| this.move_piece(&id, place, cx)); }))
                })
            }).into_any_element())
    }

    fn move_piece(&mut self, id: &str, place: Place, cx: &mut Context<Self>) {
        let pieces = self.board_look().pieces;
        let moved = place_piece(&pieces, id, place);
        if moved != pieces { self.change_look(Patch { pieces: Some(moved), ..no_change() }, cx); }
    }

    /// O ponteiro andou com uma peça: as outras abrem espaço onde ela cairia.
    fn drag_piece(&mut self, at: Point<Pixels>, single: bool, cx: &mut Context<Self>) {
        let Some(id) = self.assistant.board.lifted.as_ref().map(|lifted| lifted.id.clone()) else { return };
        let side = if single { None } else {
            let Some(board) = popup::anchor_peek(BOARD) else { return };
            Some(if at.x < board.center().x { Side::Left } else { Side::Right })
        };
        let pieces = self.board_look().pieces;
        let index = column(&pieces, side).filter(|piece| piece.id != id)
            .filter(|piece| popup::anchor_peek(&piece_anchor(&piece.id)).is_some_and(|bounds| bounds.center().y < at.y)).count();
        let Some(lifted) = &mut self.assistant.board.lifted else { return };
        let place = Place { side, index };
        if lifted.place != place { lifted.place = place; cx.notify(); }
    }

    fn drop_piece(&mut self, cx: &mut Context<Self>) {
        let Some(Lifted { id, place, .. }) = self.assistant.board.lifted.take() else { return };
        self.move_piece(&id, place, cx);
        cx.notify();
    }

    fn render_piece_note(&self, id: &str, note: Note, cx: &mut Context<Self>) -> AnyElement {
        let text = |text: String| div().text_size(px(14.)).text_color(theme::muted()).whitespace_normal().child(text);
        match note {
            Note::Loading => text(tr("loading")).into_any_element(),
            Note::Empty(key) => text(tr_shared(key, &[])).into_any_element(),
            Note::Failed(reason) => div().id(SharedString::from(format!("assistant-piece-error-{id}"))).role(Role::Alert).flex().items_center().gap(px(12.))
                .child(text(tr_shared("assistant_piece_failed", &[("reason", &reason)])).flex_1().min_w_0())
                .child(page_button(Button::new(SharedString::from(format!("assistant-piece-retry-{id}"))).small().label(tr("retry")), Weight::Line, cx)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.reload_inbox(false, cx);
                        if this.assistant.board.kept.ok().is_none() { this.load_kept_presentations(cx); }
                    }))).into_any_element(),
        }
    }

    /// Os itens de uma peça e o que dizer quando não há, quando ainda não chegaram ou quando a leitura falhou.
    fn piece_rows(&self, id: &str, away: bool, window: &mut Window, cx: &mut Context<Self>) -> (Vec<AnyElement>, Option<Note>) {
        let slots: &[Slot] = match id { "needs_you" => &[Slot::Asks, Slot::Singles, Slot::Owed, Slot::Stale], "to_open" => &[Slot::Prs], _ => &[Slot::Replies] };
        let mut rows: Vec<AnyElement> = Vec::new();
        if !away {
            let waiting = self.inbox_rows();
            for slot in slots {
                for (_, pending) in waiting.iter().filter(|(at, _)| at == slot) { rows.push(self.render_board_row(*slot, pending, window, cx).into_any_element()); }
            }
        }
        if id == "needs_you" {
            // As sessões são das outras máquinas também: valem com a do Assistente fora do ar.
            for (server, session) in self.board_sessions(cx) { rows.push(self.render_board_session(&server, &session, cx)); }
        }
        if away { return (rows, Some(Note::Empty("assistant_piece_away"))); }
        // O cartão diz quais rascunhos ainda valem: sem ele, a lista de mensagens sairia errada.
        let (pendings, cards) = (&self.assistant.inbox.items, &self.assistant.cards_inbox.items);
        let mut failed = pendings.failed().or_else(|| cards.failed());
        let mut loading = pendings.ok().is_none() || cards.ok().is_none();
        if id == "to_open" {
            let kept = &self.assistant.board.kept;
            for item in kept.ok().into_iter().flatten() { rows.push(self.render_board_kept(item, cx)); }
            failed = failed.or_else(|| kept.failed());
            loading |= kept.ok().is_none();
        }
        let note = match failed {
            Some(reason) => Some(Note::Failed(reason)),
            None if loading => Some(Note::Loading),
            None if rows.is_empty() => Some(Note::Empty(match id { "needs_you" => "assistant_piece_needs_you_empty", "to_open" => "assistant_piece_to_open_empty", _ => "assistant_piece_reply_empty" })),
            None => None,
        };
        (rows, note)
    }

    /// As sessões esperando a pessoa que nenhuma pendência de "Precisa de você" já mostra.
    fn board_sessions(&self, cx: &App) -> Vec<(String, SessionInfo)> {
        let rows = self.inbox_rows();
        let cited: HashSet<(String, String)> = rows.iter().filter(|(slot, _)| !matches!(slot, Slot::Prs | Slot::Replies))
            .filter_map(|(_, pending)| self.assistant_session_home(&inbox::inbox_session(pending)?))
            .map(|(server, name)| (super::super::servers::norm(&server), name)).collect();
        sessions_left(self.waiting_sessions(cx), |(server, session): &(String, SessionInfo)| (super::super::servers::norm(server), session.name.clone()), &cited)
    }

    /// Uma sessão parada: a pergunta e, no menu de opções do terminal, as respostas; no resto, a resposta é na conversa dela.
    fn render_board_session(&self, server: &str, session: &SessionInfo, cx: &mut Context<Self>) -> AnyElement {
        let target = Target::new(server, &session.name);
        let key = target.id();
        let question = session.question.as_deref().map(str::trim).filter(|q| !q.is_empty()).map(str::to_owned).unwrap_or_else(|| tr("central_attention_question_default"));
        let (status, busy) = self.member_status(&key);
        let answers: Vec<AnyElement> = super::super::questions::menu_answers(session).into_iter().enumerate().map(|(at, option)| {
            let (target, session) = (target.clone(), session.clone());
            page_button(Button::new(SharedString::from(format!("assistant-session-{key}-{at}"))).small().label(inbox::answer_label(&option)), if at == 0 { Weight::Full } else { Weight::Line }, cx)
                .accessibility_label(option).disabled(busy).on_click(cx.listener(move |this, _, _, cx| this.answer_session_menu(&target, &session, at, cx))).into_any_element()
        }).collect();
        let weight = if answers.is_empty() { Weight::Full } else { Weight::Quiet };
        let open = page_button(Button::new(SharedString::from(format!("assistant-session-open-{key}"))).small().label(tr_shared("assistant_inbox_open_session", &[])), weight, cx)
            .on_click(cx.listener(move |this, _, window, cx| this.open_target(&target, window, cx))).into_any_element();
        let machine = self.machine_tag_of(server).name;
        let line = div().whitespace_normal().line_clamp(4).child(question).into_any_element();
        let item = board_item(session.name.clone(), Some(machine).filter(|name| !name.is_empty()), Some(line), answers.into_iter().chain([open]).collect());
        div().flex().flex_col().gap(px(6.)).child(item)
            .children(status.map(|(text, error)| div().text_size(px(12.5)).text_color(if error { theme::danger_text() } else { theme::muted() }).whitespace_normal().child(text)))
            .into_any_element()
    }

    fn render_board_kept(&self, item: &Kept, cx: &mut Context<Self>) -> AnyElement {
        let line = (!item.session.is_empty()).then(|| div().truncate().child(tr_shared("assistant_piece_from_session", &[("session", &item.session)])).into_any_element());
        let kept = item.clone();
        let open = page_button(Button::new(SharedString::from(format!("assistant-kept-{}", item.id))).small().label(tr_shared("assistant_piece_open", &[])), Weight::Full, cx)
            .on_click(cx.listener(move |this, _, window, cx| this.open_kept_presentation(kept.clone(), window, cx))).into_any_element();
        board_item(item.title.clone(), None, line, vec![open]).into_any_element()
    }

    /// Uma pendência na peça: as mesmas ações, resposta e detalhe da gaveta, no desenho do quadro.
    fn render_board_row(&self, slot: Slot, pending: &Pending, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let id = |what: &str| SharedString::from(format!("assistant-board-{what}-{}", pending.id));
        let words = self.inbox_words(slot, pending);
        let place = match (slot, &pending.ask) { (Slot::Asks, Some(ask)) => session_place(&ask.session, None).0.map(str::to_owned), _ => None };
        let title = if slot == Slot::Replies { self.inbox_sender(pending).unwrap_or(words.title) } else { words.title };
        let mut ends = self.render_inbox_ends(slot, pending, words.answers, words.review, cx);
        if slot == Slot::Prs && let Some(link) = pending.link.clone() {
            let weight = if ends.is_empty() { Weight::Full } else { Weight::Line };
            ends.push(page_button(Button::new(id("open-pr")).small().label(tr_shared("assistant_piece_open", &[])), weight, cx)
                .on_click(cx.listener(move |_, _, window, cx| open_link_later(window.window_handle(), link.clone(), false, false, cx))).into_any_element());
        }
        let toggle = pending.id.clone();
        let text = Press::new(id("row")).flex_1().min_w_0().flex().text_left().rounded(px(6.)).cursor_pointer().hover(|s| s.opacity(0.85)).focus_visible(|s| s.bg(theme::hover()))
            .accessibility_label(title.clone()).aria_expanded(self.inbox_expanded(pending)).child(board_words(title, place, words.line))
            .on_click(cx.listener(move |this, _, window, cx| this.toggle_inbox_row(slot, &toggle, window, cx)));
        let row = if ends.len() > 1 { div().flex().flex_col().gap(px(8.)).child(div().flex().child(text)).child(div().flex().flex_wrap().gap(px(8.)).children(ends)) }
            else { div().flex().items_center().gap(px(12.)).child(text).children(ends.into_iter().map(|end| div().flex_shrink_0().child(end))) };
        div().flex().flex_col().child(row).children(self.render_inbox_under(slot, pending, window, cx))
    }
}

/// Só para fotografar no build de debug: `HANGAR_NATIVE_OPEN=assistant` abre a página assim que as máquinas respondem, e
/// `assistant#look`, com a folha Aparência aberta.
#[cfg(debug_assertions)]
impl Hangar {
    pub(in crate::app) fn open_assistant_from_env(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(open) = std::env::var("HANGAR_NATIVE_OPEN") else { return };
        let Some(extra) = open.strip_prefix("assistant") else { return };
        static OPENED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if OPENED.swap(true, std::sync::atomic::Ordering::Relaxed) { return; }
        self.assistant.onboarding_shown = true;
        let sheet = extra == "#look";
        cx.defer_in(window, move |this, window, cx| {
            this.open_assistant(window, cx);
            if sheet { this.toggle_look_sheet(window, cx); }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{Message, MessageKind, plain_speech, speech_text, tr_shared};

    fn message(kind: MessageKind, text: &str) -> Message {
        serde_json::from_value(serde_json::json!({ "id": text, "at": "2026-12-31T12:00:00Z", "kind": kind, "text": text })).expect("mensagem válida")
    }

    #[test]
    fn the_bubble_says_what_waits_before_the_last_speech() {
        let talk = [message(MessageKind::Assistant, "Bom dia"), message(MessageKind::Owner, "põe uma cidade no fundo")];
        assert_eq!(speech_text(&talk, false, 1, 3), Some(tr_shared("assistant_board_sessions_one", &[])), "sessão parada vem antes do resto");
        assert_eq!(speech_text(&talk, false, 0, 2), Some(tr_shared("assistant_board_waiting_many", &[("count", "2")])));
        assert_eq!(speech_text(&talk, false, 0, 0).as_deref(), Some("Bom dia"));
        assert_eq!(speech_text(&[], false, 0, 0), Some(tr_shared("assistant_board_quiet", &[])));
    }

    #[test]
    fn who_spoke_from_the_board_sees_the_answer_in_the_bubble() {
        let mut talk = vec![message(MessageKind::Assistant, "Bom dia"), message(MessageKind::Owner, "põe uma cidade no fundo")];
        assert_eq!(speech_text(&talk, true, 2, 0), None, "ainda escrevendo: a fala velha não é a resposta");
        talk.push(message(MessageKind::Assistant, "Pronto, **troquei** o fundo."));
        assert_eq!(speech_text(&talk, true, 2, 0), Some(plain_speech("Pronto, **troquei** o fundo.")));
    }
}
