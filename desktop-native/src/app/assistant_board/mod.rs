//! O quadro do Assistente do Hangar: o personagem com o balão no meio e, dos lados, as peças que a pessoa escolheu, com as
//! cores dela (`hangar-assistant-look`). A conversa continua inteira, aberta pelo balão e pelo botão "Conversa".
use super::*;
use super::inbox::Slot;
use super::suggestion::session_place;
use super::super::links::open_link_later;
use super::super::main_machine::stage::halo;
use super::super::servers::norm;
use super::super::sidebar::{self, Target};
use crate::media::MediaState;
use gpui_kit::base::Button as Press;
use gpui_kit::component::{color_picker::ColorPickerState, input::InputColors};
use hangar_api::assistant::{PendingAsk, RoundTrigger};
use hangar_assistant_look::{Colors, ImageName, Look, Piece, Side, Surface, Tone, View as LookView};
use std::cell::RefCell;

mod agenda;
mod character;
mod kept;
mod look;
mod model;
mod own;
mod personality;
mod sheet;

pub(crate) use character::CharacterFace;
use kept::Kept;
use look::{Remembered, background_picture, character_picture};
pub(crate) use model::mix_colors;
pub(in crate::app) use model::{Decided, Decisions};
use model::{AGENDA, Change, Place, Queue, Step, asking_sessions, asks_now, column, known_at, place_of, place_piece, step_place, waiting_keys};

/// Abaixo disto as três colunas não cabem e o quadro vira uma só.
const THREE_COLUMNS: f32 = 940.;
/// A margem do quadro, a coluna do meio e os limites das peças.
const MARGIN: f32 = 40.;
const MIDDLE: f32 = 340.;
const PIECE_MIN: f32 = 260.;
const PIECE_MAX: f32 = 390.;
const SINGLE_MAX: f32 = 620.;
const GAP: f32 = 16.;
pub(super) const DRAWER: f32 = 440.;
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

/// A mensagem mandada pelo quadro: saindo ou, aceita, o id dela. O balão mostra o que vier depois dela.
#[derive(Debug)]
pub(super) enum Talk { Sending, Sent { id: String, seen: Option<Seen> } }

/// O que já esperava a pessoa quando a resposta `answer` chegou. `settling`: a lista pedida junto com ela ainda não veio.
#[derive(Debug)]
pub(super) struct Seen { answer: String, waiting: HashSet<String>, settling: bool }

impl Talk {
    /// A resposta ainda não apareceu no balão.
    pub(super) fn unanswered(&self) -> bool { matches!(self, Self::Sent { seen: None, .. }) }

    /// `false`: algo passou a esperar a pessoa depois da resposta, e o resumo volta. O que saiu da espera e volta a ela conta como novo.
    fn holds(&mut self, messages: &[Message], rounds: &Rounds, waiting: HashSet<String>, reading: bool) -> bool {
        let Self::Sent { id, seen } = self else { return true };
        let Some(answer) = answers(messages, id, rounds).last().map(|message| message.id.clone()) else { return true };
        match seen {
            Some(seen) if seen.answer == answer && !seen.settling => {
                let holds = waiting.is_subset(&seen.waiting);
                seen.waiting = waiting;
                holds
            }
            _ => { *seen = Some(Seen { answer, waiting, settling: reading }); true }
        }
    }
}

/// As rodadas lidas, pelo id.
type Rounds = HashMap<String, Remote<Option<Round>>>;

fn after<'a>(messages: &'a [Message], id: &str) -> &'a [Message] {
    let asked = messages.iter().position(|m| m.id == id).or_else(|| messages.iter().rposition(|m| m.kind == MessageKind::Owner)).map_or(0, |at| at + 1);
    &messages[asked..]
}

/// As respostas à mensagem `id`. A falha, o limite e a ação feita chegam como `System`. A rodada sem novidade (`Quiet`) só conta sem
/// nenhuma delas e se foi a que atendeu a mensagem: a agendada que acabou no meio não respondeu a ela.
fn answers<'a>(messages: &'a [Message], id: &str, rounds: &Rounds) -> Vec<&'a Message> {
    let after = after(messages, id);
    let said: Vec<&Message> = after.iter().filter(|m| matches!(m.kind, MessageKind::Assistant | MessageKind::System)).collect();
    if !said.is_empty() { return said; }
    let round = |m: &Message| rounds.get(m.round.as_ref()?)?.ok()?.as_ref();
    after.iter().filter(|m| m.kind == MessageKind::Quiet && round(m).is_some_and(|round| attended(round, messages, id))).collect()
}

/// A rodada do dono levou a mensagem `id` no pedido dela.
fn attended(round: &Round, messages: &[Message], id: &str) -> bool {
    let at = |wanted: &str| messages.iter().position(|m| m.id == wanted);
    round.trigger == RoundTrigger::Owner && round.last_owner_message.as_deref().and_then(at).is_some_and(|last| Some(last) >= at(id))
}

#[derive(Default)]
pub(in crate::app) struct Board {
    /// A conversa está no lugar do quadro.
    pub(in crate::app) conversation: bool,
    pub(super) talk: Option<Talk>,
    view: Option<LookView>,
    read_error: Option<String>,
    save_error: Option<String>,
    queue: Queue,
    reading: bool,
    read_seq: u64,
    /// A pessoa pediu a leitura que está por chegar: se falhar, ela precisa saber.
    asked: bool,
    /// A aparência mudou durante uma gravação: lê de novo quando ela acabar.
    reread: bool,
    restoring: bool,
    /// O último `look_rev` do evento da lista.
    seen_rev: Option<String>,
    recalled: bool,
    remembered: Option<Remembered>,
    pictures: HashMap<String, MediaState>,
    kept: Remote<Vec<Kept>>,
    agenda: agenda::Agenda,
    /// As sessões esperando a pessoa que nenhuma pendência mostra, lidas uma vez por desenho do quadro.
    sessions: Vec<(String, SessionInfo)>,
    pub(super) sheet: bool,
    /// Solta as imagens que só a folha mostrava, quando ela acabar de sair.
    leaving: Option<Task<()>>,
    picker: Option<(Entity<ColorPickerState>, [Subscription; 2])>,
    /// O campo da personalidade própria de cada máquina dona.
    editors: HashMap<String, personality::Editor>,
    /// O "Criar o meu" da dona, com quem redesenha a folha quando ele muda.
    creator: Option<(Entity<own::Creator>, Subscription)>,
    /// O personagem que o "Criar o meu" pôs em uso com a folha aberta.
    made: Option<own::Made>,
    /// O apagar de um personagem da pessoa, e qual foi o último pedido.
    erase: Remote<()>,
    erasing: Option<ImageName>,
    /// O "Desfazer" das respostas que mudaram a aparência, pelo id da mudança.
    undo: HashMap<String, Undo>,
    paint: Option<Paint>,
    lifted: Option<Lifted>,
    /// As peças de cada lado (a coluna única usa o primeiro), para as vizinhas deslizarem quando a ordem muda.
    flips: Option<[Rc<RefCell<motion::FlipBook>>; 2]>,
}

/// Em que pé está o "Desfazer" de uma mudança. `Lost`: sem resposta certa, a próxima leitura da aparência diz o que houve.
#[derive(Debug, PartialEq)]
enum Undo { Sending, Lost(String), Done, Refused(String) }

impl Board {
    fn current_undo(&self) -> Option<&str> { self.view.as_ref()?.undo.as_deref() }

    /// O Desfazer `id` ainda aparece: é o da aparência de agora, ou já foi pedido aqui.
    fn undo_shown(&self, id: &str) -> bool { self.current_undo() == Some(id) || self.undo.contains_key(id) }

    /// O Desfazer que `message` mostra: o da aparência de agora, ou um já pedido aqui, na última mensagem com ele.
    pub(super) fn undo_of<'a>(&self, messages: &[Message], message: &'a Message) -> Option<&'a str> {
        let id = message.look_undo.as_deref()?;
        (self.undo_shown(id) && messages.iter().rfind(|m| m.look_undo.as_deref() == Some(id)).is_some_and(|last| last.id == message.id)).then_some(id)
    }

    /// O Desfazer do personagem que acabou de ser criado, enquanto é ele que a dona volta ou se já foi pedido.
    fn made_undo(&self) -> Option<&str> { self.made.as_ref()?.undo().filter(|id| self.undo_shown(id)) }

    /// Chegou uma aparência: o Desfazer sem resposta entrou se ela não espera mais por ele.
    fn settle_undo(&mut self) {
        let current = self.view.as_ref().and_then(|view| view.undo.clone());
        for (id, state) in &mut self.undo {
            if let Undo::Lost(reason) = state { *state = if current.as_ref() == Some(id) { Undo::Refused(std::mem::take(reason)) } else { Undo::Done }; }
        }
    }

    /// A mudança na aparência que chegou sem conversa pelo quadro, como a pedida por voz, também é dita no balão.
    pub(super) fn hear_change(&mut self, messages: &[Message], before: &HashSet<String>) {
        if self.talk.is_some() { return; }
        let Some(at) = messages.iter().rposition(|m| m.look_undo.is_some() && !before.contains(&m.id)) else { return };
        self.talk = Some(Talk::Sent { id: at.checked_sub(1).map(|at| messages[at].id.clone()).unwrap_or_default(), seen: None });
    }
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

/// Desliga um `page_button`: o apagado do kit é o do tema do app, e some numa peça da outra cor.
pub(super) fn page_off(button: Button, off: bool) -> Button {
    let button = button.disabled(off);
    if !off || !theme::in_page() { return button; }
    button.bg(transparent_black()).border_color(theme::border()).text_color(theme::muted())
}

/// O campo de texto com as cores da página, que o kit também leria do tema do app.
pub(super) fn page_field(field: Textarea) -> Textarea {
    if !theme::in_page() { return field; }
    let text = theme::text();
    field.colors(InputColors { text, muted: theme::muted(), caret: text, selection: text.opacity(0.2) })
}

/// A sombra da peça e do balão.
fn card_shadow() -> Vec<BoxShadow> { vec![halo(gpui_kit::black().opacity(0.2), 16., 0., 5.)] }

/// A moldura de uma peça: fundo opaco, para o texto se ler sobre qualquer cor ou imagem do quadro.
pub(crate) fn piece_card(title: String, count: usize, handle: impl FnOnce(Div) -> AnyElement, menu: Option<AnyElement>, body: Vec<AnyElement>) -> Div {
    let head = div().w_full().pl(px(16.)).pr(px(10.)).pt(px(11.)).pb(px(2.)).min_h(px(36.)).flex().items_center().gap(px(7.))
        .text_size(px(14.5)).text_color(theme::text())
        .child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(title))
        .when(count > 0, |el| el.child(div().font_weight(FontWeight::MEDIUM).text_color(theme::muted()).font_features(chrome::tabular()).child(count.to_string())))
        .child(div().flex_1()).children(menu);
    div().w_full().flex_shrink_0().flex().flex_col().pb(px(14.)).rounded(px(16.)).border_1().border_color(theme::border()).bg(theme::surface())
        .shadow(card_shadow()).child(handle(head))
        .children(body.into_iter().enumerate().map(|(at, row)| div().mx(px(16.))
            .map(|el| if at == 0 { el.mt(px(4.)) } else { el.mt(px(11.)).pt(px(11.)).border_t_1().border_color(theme::muted().opacity(0.26)) }).child(row)))
}

/// A fala do Assistente em cima do personagem.
pub(crate) fn speech(text: impl IntoElement) -> Div {
    div().w_full().min_h(px(50.)).px(px(16.)).py(px(13.)).flex().items_center().rounded(px(16.)).border_1().border_color(theme::border()).bg(theme::surface())
        .shadow(card_shadow()).text_size(px(15.5)).font_weight(FontWeight::MEDIUM).text_color(theme::text())
        .child(div().flex_1().min_w_0().whitespace_normal().child(text))
}

/// O nome de um item com a máquina ao lado e, embaixo, o que ele diz, com as ações dele.
pub(crate) fn board_item(title: String, place: Option<String>, line: Option<AnyElement>, ends: Vec<AnyElement>) -> Div {
    board_line(board_words(title, place, line).flex_1(), ends)
}

/// As ações ficam à direita das palavras, ou embaixo quando são várias.
fn board_line(words: impl IntoElement, ends: Vec<AnyElement>) -> Div {
    if ends.len() > 1 { return div().flex().flex_col().gap(px(8.)).child(div().flex().child(words)).child(div().flex().flex_wrap().gap(px(8.)).children(ends)); }
    div().flex().items_center().gap(px(12.)).child(words).children(ends.into_iter().map(|end| div().flex_shrink_0().child(end)))
}

fn board_words(title: String, place: Option<String>, line: Option<AnyElement>) -> Div {
    div().min_w_0().flex().flex_col().gap(px(1.))
        .child(div().min_w_0().flex().flex_wrap().items_baseline().gap_x(px(7.))
            .child(div().min_w_0().whitespace_normal().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(title))
            .children(place.map(|place| div().text_size(px(12.5)).text_color(theme::muted()).child(place))))
        .children(line.map(|line| div().text_size(px(14.)).text_color(theme::body_text()).whitespace_normal().child(line)))
}

fn piece_title(id: &str) -> String { if id == AGENDA { tr_shared("assistant_board_agenda", &[]) } else { tr_shared(&format!("assistant_piece_{id}"), &[]) } }

/// A fala sem marcação, numa linha.
fn plain_speech(text: &str) -> String {
    crate::conversation::one_line(&super::super::capsule_look::strip_markdown_inline(text), SPEECH_MAX)
}

/// O que espera a pessoa: as sessões e as outras coisas.
#[derive(Clone, Copy, Debug, Default)]
struct Waits { sessions: usize, others: usize }

/// O que o balão diz. `Writing`: o Assistente ainda não respondeu; `Card`: a resposta pede uma aprovação, que é na conversa.
#[derive(Debug, PartialEq)]
enum Bubble { Writing, Says(String), Card(Option<String>) }

/// A última fala do Assistente.
fn last_speech(messages: &[Message]) -> Option<&Message> {
    messages.iter().rfind(|m| m.kind == MessageKind::Assistant && !plain_speech(&m.text).is_empty())
}

/// As mensagens por trás do que o balão diz; nenhuma com o resumo do que espera a pessoa.
fn spoken<'a>(messages: &'a [Message], rounds: &Rounds, talk: Option<&Talk>, waits: Waits) -> Vec<&'a Message> {
    match talk {
        Some(Talk::Sending) => Vec::new(),
        Some(Talk::Sent { id, .. }) => answers(messages, id, rounds),
        None if waits.sessions + waits.others > 0 => Vec::new(),
        None => last_speech(messages).into_iter().collect(),
    }
}

/// A resposta a quem falou pelo quadro, enquanto `Talk::holds`; senão, o que espera a pessoa; senão, a última fala.
fn bubble(messages: &[Message], rounds: &Rounds, talk: Option<&Talk>, waits: Waits) -> Bubble {
    let said = |message: &Message| Some(plain_speech(&message.text)).filter(|text| !text.is_empty());
    if let Some(talk) = talk {
        let Talk::Sent { id, .. } = talk else { return Bubble::Writing };
        let answers = answers(messages, id, rounds);
        if answers.is_empty() { return Bubble::Writing; }
        let text = answers.iter().rev().find_map(|m| said(m));
        if answers.iter().any(|m| m.card.as_ref().is_some_and(card_open)) { return Bubble::Card(text); }
        if let Some(text) = text { return Bubble::Says(text); }
    }
    Bubble::Says(if waits.sessions > 0 { inbox::counted("assistant_board_sessions", waits.sessions) }
        else if waits.others > 0 { inbox::counted("assistant_board_waiting", waits.others) }
        else { last_speech(messages).and_then(said).unwrap_or_else(|| tr_shared("assistant_board_quiet", &[])) })
}

/// As pendências de cada peça, na ordem da tela.
fn piece_slots(id: &str) -> &'static [Slot] {
    match id { "needs_you" => &[Slot::Asks, Slot::Singles, Slot::Owed, Slot::Stale], "to_open" => &[Slot::Prs], "reply" => &[Slot::Replies], _ => &[] }
}

/// A peça que mostra `slot` está ligada. A Agenda não mostra pendência.
fn slot_shown(pieces: &[Piece], slot: Slot) -> bool { column(pieces, known_at(None), None).any(|piece| piece_slots(&piece.id).contains(&slot)) }

/// O que uma peça mostra no lugar dos itens, ou depois deles.
enum Note { Loading, Empty(&'static str), Failed(String), NoAgenda { excluded: bool } }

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

    /// O quadro na tela mostra as pendências de `slot`.
    pub(super) fn board_shows(&self, slot: Slot) -> bool { self.assistant_board_shown() && slot_shown(&self.board_look().pieces, slot) }

    pub(super) fn toggle_board_conversation(&mut self, cx: &mut Context<Self>) {
        self.close_look_sheet(cx);
        if self.assistant.board.conversation { self.leave_board_conversation(cx); } else {
            self.assistant.board.conversation = true;
            self.assistant.scroll.scroll_to_bottom();
        }
        cx.notify();
    }

    /// De volta ao quadro: com a conversa na frente ninguém relia as peças.
    fn leave_board_conversation(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.assistant.board.conversation) { return; }
        self.reload_inbox(true, cx);
        self.load_kept_presentations(cx);
        self.assistant.board.agenda.ask_again();
    }

    /// Esc na página: solta a peça no lugar de antes, fecha a folha Aparência e volta da conversa ao quadro, um de cada vez, antes
    /// de fechar a página.
    pub(in crate::app) fn board_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.assistant.board.lifted.take().is_some() && cx.stop_active_drag(window) { cx.notify(); return true; }
        if self.close_look_sheet(cx) { cx.notify(); return true; }
        if self.assistant.board.conversation && self.assistant_supports_look() { self.toggle_board_conversation(cx); return true; }
        false
    }

    /// As cores do quadro agora, para o que fica fora dele e acompanha a cor escolhida (o Enviar do compositor).
    pub(super) fn board_paint(&self) -> Option<Colors> { self.assistant.board.paint.as_ref().filter(|_| self.assistant_board_shown()).map(Paint::now) }

    /// Onde a raiz pode pintar por cima do quadro: a área dele, sem o que a folha Aparência cobre.
    pub(in crate::app) fn board_area(&self) -> Option<Bounds<Pixels>> {
        let mut area = popup::anchor_bounds(BOARD)?;
        if self.assistant.board.sheet { area.size.width -= px(sheet::WIDTH); }
        Some(area)
    }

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
        self.assistant.board.sessions = self.board_sessions(cx);
        self.settle_talk(cx);
        self.keep_agenda(&look, cx);
        let floating = theme::is_floating();
        let taken = if self.assistant.cards_inbox.open && away.is_none() { DRAWER } else { 0. } + if floating { 20. } else { 0. };
        let width = f32::from(window.viewport_size().width) - taken;
        let corner = px(if floating { theme::panel_radius() } else { 0. });
        let background = self.board_background(&look, corner, window, cx);
        let (floor, content) = theme::with_page(&colors, || (theme::page_floor(), self.render_board_content(&look, away.as_deref(), width, window, cx)));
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
        let Some(MediaState::Image(image)) = self.assistant.board.pictures.get(&key) else { return None };
        let shown = motion::enter(SharedString::from(format!("assistant-board-{key}")), motion::BOARD_BACKGROUND, window, cx);
        Some(div().absolute().inset_0().overflow_hidden().opacity(shown)
            .child(img(image.clone()).size_full().object_fit(ObjectFit::Cover).rounded_b(corner)).into_any_element())
    }

    fn render_board_content(&mut self, look: &Look, away: Option<&str>, width: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let single = width < THREE_COLUMNS;
        // Com a folha Aparência aberta, o aviso é dela.
        let notices = if away.is_some() || self.assistant.board.sheet { None } else { self.render_board_notices(cx) };
        let pieces = match &self.assistant.board.lifted { Some(lifted) => place_piece(&look.pieces, self.board_known(), &lifted.id, lifted.place), None => look.pieces.clone() };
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
            let mut column = |id: &'static str, at: Side| {
                let list = self.render_board_column(&pieces, Some(at), single, side, away.is_some(), window, cx);
                div().id(id).w(px(side + MARGIN)).h_full().flex_shrink_0().overflow_y_scroll().px(px(MARGIN / 2.)).pt(px(20.)).pb(px(24.)).child(list)
            };
            let (left, right) = (column("assistant-board-left", Side::Left), column("assistant-board-right", Side::Right));
            div().size_full().flex().flex_col().children(notices.map(|notices| div().px(px(MARGIN)).pt(px(14.)).child(notices)))
                .child(div().flex_1().min_h_0().px(px(MARGIN / 2.)).flex().child(left).child(middle.pt(px(20.))).child(right)).into_any_element()
        };
        popup::anchor(div().id(BOARD).relative().flex_1().min_h_0().w_full(), BOARD)
            .on_drag_move::<PieceDrag>(cx.listener(move |this, event: &DragMoveEvent<PieceDrag>, _, cx| this.drag_piece(event.event.position, single, cx)))
            .on_drop(cx.listener(|this, _: &PieceDrag, _, cx| this.drop_piece(cx)))
            .child(body).into_any_element()
    }

    /// O que deu errado com a aparência: o arquivo quebrado, com a linha e a volta ao último bom; a leitura ou a gravação que
    /// falhou, com o motivo.
    fn render_board_notices(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let board = &self.assistant.board;
        let line = |id: &'static str, text: String, button: Button| div().id(id).role(Role::Alert).w_full().px(px(14.)).py(px(9.)).flex().flex_wrap().items_center().gap(px(10.))
            .rounded(px(12.)).border_1().border_color(theme::warning().opacity(0.5)).bg(theme::surface()).text_size(px(13.5)).text_color(theme::text())
            .child(chrome::small_icon(IconName::TriangleAlert, 15., theme::warning()))
            .child(div().flex_1().min_w(px(180.)).whitespace_normal().child(text)).child(button);
        let broken = board.view.as_ref().and_then(|view| view.error.as_ref()).map(|error| line("assistant-look-broken",
            tr_shared("assistant_look_broken", &[("line", &error.line.to_string()), ("reason", &error.message)]),
            page_off(page_button(Button::new("assistant-look-restore").small().primary().label(tr_shared("assistant_look_restore", &[])), Weight::Full, cx), board.restoring)
                .loading(board.restoring).on_click(cx.listener(|this, _, _, cx| this.restore_look(cx)))));
        let retry = |id: &'static str, cx: &mut Context<Self>| page_button(Button::new(id).small().outline().label(tr("retry")), Weight::Line, cx)
            .on_click(cx.listener(|this, _, _, cx| this.retry_look(cx)));
        let unread = board.read_error.as_ref().map(|error| line("assistant-look-unread", tr_shared("assistant_look_unread", &[("reason", error)]), retry("assistant-look-reread", cx)));
        let unsaved = board.save_error.as_ref().map(|error| line("assistant-look-unsaved", tr_shared("assistant_look_unsaved", &[("reason", error)]), retry("assistant-look-resend", cx)));
        let lines: Vec<_> = [broken, unread, unsaved].into_iter().flatten().collect();
        (!lines.is_empty()).then(|| div().w_full().flex().flex_col().gap(px(8.)).children(lines).into_any_element())
    }

    /// O balão: clicar abre a conversa. Com a dona fora do ar, diz qual é e oferece perguntar de novo; sem ler as mensagens, diz por quê.
    fn render_board_speech(&self, away: Option<&str>, cx: &mut Context<Self>) -> AnyElement {
        if let Some(machine) = away {
            let text = tr_shared("assistant_board_away", &[("machine", machine)]);
            let asking = !self.assistant.pending.is_empty();
            return speech(div().flex().flex_col().items_start().gap(px(10.)).child(text)
                .child(div().flex().flex_wrap().gap(px(8.))
                    .child(page_off(page_button(Button::new("assistant-board-ask-again").small().label(tr("retry")), Weight::Full, cx), asking).loading(asking)
                        .on_click(cx.listener(|this, _, _, cx| this.discover_assistant(cx))))
                    // Outra máquina respondeu: com a dona desligada de vez, o Assistente pode passar para ela.
                    .when(matches!(self.assistant_view(), View::Off), |el| el.child(page_off(page_button(Button::new("assistant-board-enable").small().label(tr("assistant_enable")), Weight::Line, cx), asking)
                        .on_click(cx.listener(|this, _, window, cx| this.enable_assistant(window, cx)))))
                    .children(self.render_assistant_notice()))).into_any_element();
        }
        let messages = &self.assistant.messages;
        if let Some(reason) = messages.failed() {
            return speech(div().id("assistant-board-unread").role(Role::Alert).flex().flex_col().items_start().gap(px(10.))
                .child(tr_shared("assistant_board_unread", &[("reason", &reason)]))
                .child(page_button(Button::new("assistant-board-reread").small().label(tr("retry")), Weight::Line, cx).on_click(cx.listener(|this, _, _, cx| this.load_assistant_messages(false, cx)))))
                .into_any_element();
        }
        let line = |text: String| div().line_clamp(4).child(text);
        let (board, rounds, waits) = (&self.assistant.board, &self.assistant.rounds, self.board_waits());
        let change = messages.ok().and_then(|list| spoken(list, rounds, board.talk.as_ref(), waits).into_iter().rev().find_map(|m| board.undo_of(list, m)))
            .map(|undo| self.render_look_change(undo, cx));
        let said = match messages.ok().map(|list| bubble(list, rounds, board.talk.as_ref(), waits)) {
            None => line(tr("loading")).into_any_element(),
            Some(Bubble::Says(text)) => line(text).into_any_element(),
            Some(Bubble::Writing) => mark::TypingDots::new("assistant-board-typing").color(theme::text()).into_any_element(),
            Some(Bubble::Card(text)) => return speech(div().flex().flex_col().items_start().gap(px(10.)).children(text.map(line)).child(tr_shared("assistant_board_card", &[]))
                .child(page_button(Button::new("assistant-board-see-conversation").small().label(tr_shared("assistant_board_see_conversation", &[])), Weight::Full, cx)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_board_conversation(cx)))).children(change)).into_any_element(),
        };
        let open = Press::new("assistant-board-speech").w_full().rounded(px(16.)).cursor_pointer().text_left().line_height(phi())
            .hover(|s| s.opacity(0.92)).focus_visible(|s| s.border_2().border_color(theme::accent()))
            .accessibility_label(tr_shared("assistant_board_open_conversation", &[]))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_board_conversation(cx)));
        match change {
            // O Desfazer fica fora do botão que abre a conversa.
            Some(change) => speech(div().flex().flex_col().gap(px(8.)).child(open.flex().justify_start().child(div().flex_1().min_w_0().whitespace_normal().child(said))).child(change)).into_any_element(),
            None => open.child(speech(said)).into_any_element(),
        }
    }

    /// "Mudou a aparência", com o Desfazer `id` e, recusado, o motivo: embaixo da resposta e no balão.
    pub(super) fn render_look_change(&self, id: &str, cx: &mut Context<Self>) -> Div {
        let board = &self.assistant.board;
        let state = board.undo.get(id);
        let done = state == Some(&Undo::Done);
        let sending = matches!(state, Some(Undo::Sending)) || matches!(state, Some(Undo::Lost(_))) && board.reading;
        let refused = match state { Some(Undo::Refused(reason)) => Some(reason.clone()), Some(Undo::Lost(reason)) if !sending => Some(reason.clone()), _ => None };
        // Recusado porque outra mudança veio depois, não há mais o que pedir.
        let over = matches!(state, Some(Undo::Refused(_))) && board.current_undo() != Some(id);
        let undo = id.to_owned();
        let button = (!over).then(|| page_off(page_button(Button::new(SharedString::from(format!("assistant-look-undo-{id}"))).small().outline()
            .label(tr_shared(if done { "assistant_look_undone" } else { "comum_desfazer" }, &[])), Weight::Line, cx)
            .when(!done, |el| el.accessibility_label(tr_shared("assistant_look_undo_label", &[]))), sending || done)
            .loading(sending).on_click(cx.listener(move |this, _, _, cx| this.undo_look(undo.clone(), cx))));
        div().w_full().flex().flex_col().gap(px(4.))
            .child(div().flex().flex_wrap().items_center().gap(px(8.)).text_size(px(13.5)).text_color(theme::muted())
                .child(chrome::small_icon(IconName::Palette, 15., theme::muted())).child(tr_shared("assistant_look_changed", &[])).children(button))
            .children(refused.map(|reason| div().id(SharedString::from(format!("assistant-look-undo-refused-{id}"))).role(Role::Alert)
                .text_size(px(13.)).text_color(theme::text()).whitespace_normal().child(reason)))
    }

    /// Quantas sessões esperam a pessoa e quantas outras coisas, sem contar a mesma duas vezes.
    fn board_waits(&self) -> Waits {
        let rows = self.inbox_rows();
        let sessions = asking_sessions(rows.iter().map(|(_, pending)| *pending), &self.assistant.board.sessions, |session| self.assistant_session_home(session));
        Waits { sessions, others: rows.iter().filter(|(_, pending)| pending.ask.is_none()).count() }
    }

    /// Depois da resposta a quem falou pelo quadro: chegou outra coisa esperando a pessoa, e o balão volta ao resumo.
    fn settle_talk(&mut self, cx: &mut Context<Self>) {
        let a = &self.assistant;
        let (Some(Talk::Sent { id, .. }), Some(messages)) = (&a.board.talk, a.messages.ok()) else { return };
        if answers(messages, id, &a.rounds).is_empty() {
            let mut quiet: Vec<String> = after(messages, id).iter().filter(|m| m.kind == MessageKind::Quiet).filter_map(|m| m.round.clone()).collect();
            // Sem ler a rodada não se sabe a quem ela respondeu, e o balão não fica escrevendo para sempre.
            if quiet.iter().filter_map(|round| a.rounds.get(round)).any(|round| !round.loading && !matches!(round.ok(), Some(Some(_)))) {
                self.assistant.board.talk = None;
                return;
            }
            quiet.retain(|round| !a.rounds.contains_key(round));
            for round in quiet { self.load_assistant_round(round, cx); }
        }
        let waiting = waiting_keys(self.inbox_rows().into_iter().map(|(_, pending)| pending), &self.assistant.board.sessions, |session| self.assistant_session_home(session));
        let a = &mut self.assistant;
        let reading = a.inbox.reading();
        let (Some(messages), Some(talk)) = (a.messages.ok(), a.board.talk.as_mut()) else { return };
        if !talk.holds(messages, &a.rounds, waiting, reading) { a.board.talk = None; }
    }

    /// A decisão da pessoa sobre a pergunta que a pendência traz; nenhuma quando a sessão já está noutra.
    pub(super) fn decision(&self, pending: &Pending) -> Option<Decided> {
        let ask = pending.ask.as_ref()?;
        let (server, name) = self.assistant_session_home(&ask.session)?;
        Decided::new(&pending.id, ask, &server, self.session_named(&server, &name)?)
    }

    pub(super) fn decision_of(&self, pending: &str) -> Option<Decided> { self.known_pending(|p| p.id == pending).and_then(|p| self.decision(p)) }

    /// O lugar do personagem: quem o pinta é a raiz, para o balanço dele não refazer a página.
    fn render_board_character(&self, look: &Look, cx: &mut Context<Self>) -> AnyElement {
        let slot = |picture| self.character_slot(picture, look.accent.rgb(), theme::is_dark());
        let drawing = match character_picture(look).map(|key| self.assistant.board.pictures.get(&key)) {
            None => slot(None),
            Some(Some(MediaState::Image(image))) => slot(Some(image.clone())),
            Some(Some(MediaState::Failed(reason))) => div().size_full().flex().flex_col().justify_center().child(speech(div().flex().flex_col().items_start().gap(px(10.))
                .child(tr_shared("assistant_look_picture_failed", &[("reason", reason)]))
                .child(page_button(Button::new("assistant-look-picture-retry").small().label(tr("retry")), Weight::Line, cx).on_click(cx.listener(|this, _, _, cx| this.retry_look(cx)))))).into_any_element(),
            // O desenho chega em instantes: o lugar fica vazio, sem piscar outro personagem.
            Some(_) => div().size_full().into_any_element(),
        };
        self.orb_board_room(drawing)
    }

    // ------------------------------------------------------------------------------------------------- peças

    fn render_board_column(&mut self, pieces: &[Piece], side: Option<Side>, single: bool, width: f32, away: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let shown: Vec<String> = column(pieces, self.board_known(), side).map(|piece| piece.id.clone()).collect();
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
        // A Agenda não espera nada da pessoa: sem número.
        let count = if id == AGENDA { 0 } else { rows.len() };
        if let Some(note) = note { rows.push(self.render_piece_note(id, note, cx)); }
        let menu = placed.and_then(|(pieces, single, _)| self.render_move_menu(id, pieces, single, cx));
        let (key, known) = (id.to_owned(), self.board_known());
        let weak = cx.entity().downgrade();
        let handle = move |head: Div| {
            let Some((pieces, single, width)) = placed else { return head.into_any_element() };
            let Some(place) = place_of(pieces, known, &key, single) else { return head.into_any_element() };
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
            .shadow(vec![halo(gpui_kit::black().opacity(0.45), 50., 0., 22.)]).cursor_grabbing().into_any_element())
    }

    /// "Mover", para quem não arrasta: só os passos que existem.
    fn render_move_menu(&self, id: &str, pieces: &[Piece], single: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let known = self.board_known();
        let steps: Vec<(&'static str, Place)> = [("assistant_move_up", Step::Up), ("assistant_move_down", Step::Down), ("assistant_move_across", Step::Across)].into_iter()
            .filter_map(|(label, step)| Some((label, step_place(pieces, known, id, step, single)?))).collect();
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
        let (pieces, known) = (self.board_look().pieces, self.board_known());
        if place_piece(&pieces, known, id, place) != pieces { self.change_look(Change::Move { id: id.to_owned(), place, known }, cx); }
    }

    /// O ponteiro andou com uma peça: as outras abrem espaço onde ela cairia.
    fn drag_piece(&mut self, at: Point<Pixels>, single: bool, cx: &mut Context<Self>) {
        let Some(id) = self.assistant.board.lifted.as_ref().map(|lifted| lifted.id.clone()) else { return };
        let side = if single { None } else {
            let Some(board) = popup::anchor_peek(BOARD) else { return };
            Some(if at.x < board.center().x { Side::Left } else { Side::Right })
        };
        let pieces = self.board_look().pieces;
        let index = column(&pieces, self.board_known(), side).filter(|piece| piece.id != id)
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
        let agenda = id == AGENDA;
        match note {
            Note::Loading => text(tr("loading")).into_any_element(),
            Note::Empty(key) => text(tr_shared(key, &[])).into_any_element(),
            Note::NoAgenda { excluded } => self.render_no_agenda(excluded, cx),
            Note::Failed(reason) => div().id(SharedString::from(format!("assistant-piece-error-{id}"))).role(Role::Alert).flex().items_center().gap(px(12.))
                // O motivo da agenda já diz o que não deu para ler.
                .child(text(if agenda { reason } else { tr_shared("assistant_piece_failed", &[("reason", &reason)]) }).flex_1().min_w_0())
                .child(page_button(Button::new(SharedString::from(format!("assistant-piece-retry-{id}"))).small().label(tr("retry")), Weight::Line, cx)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if agenda { return this.load_agenda(true, cx); }
                        this.reload_inbox(false, cx);
                        if this.assistant.board.kept.ok().is_none() { this.load_kept_presentations(cx); }
                    }))).into_any_element(),
        }
    }

    /// Os itens de uma peça e o que dizer quando não há, quando ainda não chegaram ou quando a leitura falhou.
    fn piece_rows(&self, id: &str, away: bool, window: &mut Window, cx: &mut Context<Self>) -> (Vec<AnyElement>, Option<Note>) {
        let mut rows: Vec<AnyElement> = Vec::new();
        if !away {
            let waiting = self.inbox_rows();
            for slot in piece_slots(id) {
                for (_, pending) in waiting.iter().filter(|(at, _)| at == slot) { rows.push(self.render_board_row(*slot, pending, window, cx).into_any_element()); }
            }
        }
        if id == "needs_you" {
            // As sessões são das outras máquinas também: valem com a do Assistente fora do ar.
            for (server, session) in &self.assistant.board.sessions { rows.push(self.render_board_session(server, session, cx)); }
        }
        if away { return (rows, Some(Note::Empty("assistant_piece_away"))); }
        if id == AGENDA { return self.agenda_rows(); }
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

    /// As sessões esperando a pessoa cuja pergunta de agora nenhuma pendência de "Precisa de você" já mostra, nem ela acabou de decidir aqui.
    fn board_sessions(&self, cx: &App) -> Vec<(String, SessionInfo)> {
        let rows = self.inbox_rows();
        let asks: Vec<(String, String, &PendingAsk)> = rows.iter().filter(|(slot, _)| !matches!(slot, Slot::Prs | Slot::Replies)).filter_map(|(_, pending)| {
            let ask = pending.ask.as_ref()?;
            let (server, name) = self.assistant_session_home(&ask.session)?;
            Some((norm(&server), name, ask))
        }).collect();
        let mut waiting = self.waiting_sessions(cx);
        let decisions = &self.assistant.inbox.decisions;
        waiting.retain(|(server, session)| !decisions.hides(server, session) && !asks.iter().any(|(home, name, ask)| *home == norm(server) && *name == session.name && asks_now(ask, session)));
        waiting
    }

    /// Uma sessão parada: a pergunta e, no menu de opções do terminal, as respostas; no resto, a resposta é na conversa dela.
    fn render_board_session(&self, server: &str, session: &SessionInfo, cx: &mut Context<Self>) -> AnyElement {
        let target = Target::new(server, &session.name);
        let key = target.id();
        let question = super::super::central::asked_text(session);
        let (status, busy) = self.member_status(&key, session);
        let answers: Vec<AnyElement> = super::super::questions::menu_answers(session).into_iter().enumerate().map(|(at, option)| {
            let (target, session) = (target.clone(), session.clone());
            page_off(page_button(Button::new(SharedString::from(format!("assistant-session-{key}-{at}"))).small().label(inbox::answer_label(&option)), if at == 0 { Weight::Full } else { Weight::Line }, cx), busy)
                .accessibility_label(option).on_click(cx.listener(move |this, _, _, cx| this.answer_session_menu(&target, &session, at, cx))).into_any_element()
        }).collect();
        let weight = if answers.is_empty() { Weight::Full } else { Weight::Quiet };
        let open = page_button(Button::new(SharedString::from(format!("assistant-session-open-{key}"))).small().label(tr_shared("assistant_inbox_open_session", &[])), weight, cx)
            .on_click(cx.listener(move |this, _, window, cx| this.open_assistant_session_on(target.server.clone(), target.name.clone(), window, cx))).into_any_element();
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
        // O botão de base centraliza e aperta a linha: aqui são palavras como as das outras linhas.
        let text = Press::new(id("row")).flex_1().min_w_0().flex().justify_start().text_left().line_height(phi()).rounded(px(6.)).cursor_pointer().hover(|s| s.opacity(0.85)).focus_visible(|s| s.bg(theme::hover()))
            .accessibility_label(title.clone()).aria_expanded(self.inbox_expanded(pending)).child(board_words(title, place, words.line))
            .on_click(cx.listener(move |this, _, window, cx| this.toggle_inbox_row(slot, &toggle, window, cx)));
        div().flex().flex_col().child(board_line(text, ends)).children(self.render_inbox_under(slot, pending, window, cx))
    }
}

/// Só para fotografar no build de debug: `HANGAR_NATIVE_OPEN=assistant` abre a página assim que as máquinas respondem;
/// `assistant#look`, com a folha Aparência aberta; e `assistant#create`, com o "Criar o meu" por cima dela, em `:photo` ou `:describe`.
/// Os outros passos dele são os do desenho que a máquina responder.
#[cfg(debug_assertions)]
impl Hangar {
    pub(in crate::app) fn open_assistant_from_env(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(open) = std::env::var("HANGAR_NATIVE_OPEN") else { return };
        let Some(extra) = open.strip_prefix("assistant") else { return };
        static OPENED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if OPENED.swap(true, std::sync::atomic::Ordering::Relaxed) { return; }
        self.assistant.onboarding_shown = true;
        let create = match extra { "#create" => Some(own::Step::Pick), "#create:photo" => Some(own::Step::Photo), "#create:describe" => Some(own::Step::Describe), _ => None };
        let sheet = extra == "#look" || create.is_some();
        cx.defer_in(window, move |this, window, cx| {
            this.open_assistant(window, cx);
            if !sheet { return; }
            // A dona achada fecha a folha: só abre com a aparência dela lida.
            cx.spawn_in(window, async move |this, cx| {
                for _ in 0..60 {
                    cx.background_executor().timer(Duration::from_millis(200)).await;
                    let opened = this.update_in(cx, |this, window, cx| {
                        let read = this.assistant.board.view.is_some();
                        if read { this.toggle_look_sheet(window, cx); }
                        if read && let Some(step) = create { this.open_creator(step, window, cx); }
                        read
                    });
                    if !matches!(opened, Ok(false)) { return; }
                }
            }).detach();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{Board, Bubble, Look, Message, MessageKind, Pending, Remote, Rounds, SessionInfo, Slot, Talk, Undo, Waits, asking_sessions, bubble, plain_speech, slot_shown, spoken, tr_shared, waiting_keys};
    use serde_json::json;

    fn message(kind: MessageKind, text: &str) -> Message {
        serde_json::from_value(serde_json::json!({ "id": text, "at": "2026-12-31T12:00:00Z", "kind": kind, "text": text })).expect("mensagem válida")
    }

    fn quiet(round: &str) -> Message { Message { id: round.into(), round: Some(round.into()), ..message(MessageKind::Quiet, "Nada novo.") } }

    /// Rodadas lidas: o id, o gatilho e a última mensagem do dono que ela levou.
    fn rounds(list: &[(&str, &str, Option<&str>)]) -> Rounds {
        list.iter().map(|(id, trigger, last)| {
            let round = serde_json::from_value(json!({ "id": id, "trigger": trigger, "started_at": "2026-12-31T12:00:00Z", "status": "done", "last_owner_message": last })).expect("rodada válida");
            let mut remote = Remote::default();
            remote.set(Ok(Some(round)));
            (id.to_string(), remote)
        }).collect()
    }

    fn sent(id: &str) -> Talk { Talk::Sent { id: id.into(), seen: None } }

    fn says(text: &str) -> Bubble { Bubble::Says(plain_speech(text)) }

    #[test]
    fn the_bubble_says_what_waits_before_the_last_speech() {
        let talk = [message(MessageKind::Assistant, "Bom dia"), message(MessageKind::Owner, "põe uma cidade no fundo")];
        let waits = |sessions, others| Waits { sessions, others };
        assert_eq!(bubble(&talk, &Rounds::new(), None, waits(1, 3)), Bubble::Says(tr_shared("assistant_board_sessions_one", &[])), "sessão parada vem antes do resto");
        assert_eq!(bubble(&talk, &Rounds::new(), None, waits(0, 2)), Bubble::Says(tr_shared("assistant_board_waiting_many", &[("count", "2")])));
        assert_eq!(bubble(&talk, &Rounds::new(), None, waits(0, 0)), says("Bom dia"));
        assert_eq!(bubble(&[], &Rounds::new(), None, waits(0, 0)), Bubble::Says(tr_shared("assistant_board_quiet", &[])));
    }

    #[test]
    fn who_spoke_from_the_board_sees_the_answer_in_the_bubble() {
        let asked = sent("põe uma cidade no fundo");
        let waits = Waits { sessions: 2, ..Waits::default() };
        let mut talk = vec![message(MessageKind::Owner, "oi"), message(MessageKind::Assistant, "Bom dia")];
        assert_eq!(bubble(&talk, &Rounds::new(), Some(&Talk::Sending), waits), Bubble::Writing, "saindo, a resposta a outra mensagem não é a desta");
        talk.push(message(MessageKind::Owner, "põe uma cidade no fundo"));
        assert_eq!(bubble(&talk, &Rounds::new(), Some(&asked), waits), Bubble::Writing, "ainda escrevendo: a fala velha não é a resposta");
        talk.push(message(MessageKind::Assistant, "Pronto, **troquei** o fundo."));
        assert_eq!(bubble(&talk, &Rounds::new(), Some(&asked), waits), says("Pronto, **troquei** o fundo."));
    }

    fn changed(text: &str, undo: &str) -> Message { Message { look_undo: Some(undo.into()), ..message(MessageKind::System, text) } }

    /// O quadro com a aparência que `undo` desfaz.
    fn board(undo: Option<&str>) -> Board {
        let view = serde_json::from_value(json!({ "look": {}, "rev": "r1", "error": null, "characters": [], "images": [], "undo": undo })).expect("aparência válida");
        Board { view: Some(view), ..Board::default() }
    }

    #[test]
    fn only_the_last_message_of_the_current_change_offers_the_undo() {
        let talk = [changed("Cor nova.", "u1"), changed("Troquei o fundo.", "u2"), changed("E clareei as peças.", "u2")];
        let shown = |board: &Board| talk.iter().map(|m| board.undo_of(&talk, m)).collect::<Vec<_>>();
        assert_eq!(shown(&board(Some("u2"))), [None, None, Some("u2")]);
        assert_eq!(shown(&board(None)), [None; 3], "mudou na folha ou à mão");
        let mut undone = board(Some("u1"));
        undone.undo.insert("u2".into(), Undo::Done);
        assert_eq!(shown(&undone), [Some("u1"), None, Some("u2")], "o desfeito fica dito, e o anterior volta a valer");
    }

    #[test]
    fn an_undo_without_answer_is_settled_by_the_next_reading() {
        let after = |undo: Option<&str>| {
            let mut board = board(undo);
            board.undo.insert("u2".into(), Undo::Lost("sem resposta".into()));
            board.settle_undo();
            board.undo.remove("u2")
        };
        assert_eq!(after(Some("u1")), Some(Undo::Done));
        assert_eq!(after(Some("u2")), Some(Undo::Refused("sem resposta".into())), "não entrou, e dá para pedir de novo");
    }

    #[test]
    fn a_change_asked_by_voice_is_said_in_the_bubble_until_the_summary_comes_back() {
        let talk = [message(MessageKind::Assistant, "Bom dia"), changed("Mudei a aparência da tela.", "u1")];
        let waits = Waits { sessions: 2, ..Waits::default() };
        let mut board = board(Some("u1"));
        let undo = |board: &Board| spoken(&talk, &Rounds::new(), board.talk.as_ref(), waits).into_iter().rev().find_map(|m| board.undo_of(&talk, m).map(str::to_owned));
        board.hear_change(&talk, &talk.iter().map(|m| m.id.clone()).collect());
        assert!(board.talk.is_none(), "já estava na conversa");
        board.hear_change(&talk, &["Bom dia".to_owned()].into());
        assert_eq!(bubble(&talk, &Rounds::new(), board.talk.as_ref(), waits), says("Mudei a aparência da tela."));
        assert_eq!(undo(&board).as_deref(), Some("u1"));
        board.talk = None;
        assert_eq!(undo(&board), None, "com o resumo no balão, ele sai junto");
    }

    #[test]
    fn a_failure_or_a_card_also_ends_the_typing() {
        let asked = sent("responde a Marina");
        let talk = [message(MessageKind::Owner, "responde a Marina"), message(MessageKind::System, "A rodada falhou: sem cota.")];
        assert_eq!(bubble(&talk, &Rounds::new(), Some(&asked), Waits::default()), says("A rodada falhou: sem cota."));
        let mut card = message(MessageKind::Assistant, "");
        card.card = Some(serde_json::from_value(serde_json::json!({ "id": "c1", "type": "action", "state": "open", "integration": "slack", "tool": "send_message",
            "arguments": {}, "preview": "Sobe na quinta.", "config_fingerprint": "x" })).expect("cartão válido"));
        assert_eq!(bubble(&[talk[0].clone(), card], &Rounds::new(), Some(&asked), Waits::default()), Bubble::Card(None));
    }

    #[test]
    fn a_round_with_nothing_new_also_ends_the_typing() {
        let talk = [message(MessageKind::Owner, "oi"), quiet("r1")];
        assert_eq!(bubble(&talk, &rounds(&[("r1", "owner", Some("oi"))]), Some(&sent("oi")), Waits::default()), says("Nada novo."));
    }

    #[test]
    fn only_the_round_that_took_the_message_answers_it_with_nothing_new() {
        let read = rounds(&[("agendada", "schedule", None), ("anterior", "owner", Some("oi")), ("desta", "owner", Some("e agora?"))]);
        let asked = sent("e agora?");
        let mut talk = vec![message(MessageKind::Owner, "oi"), message(MessageKind::Owner, "e agora?"), quiet("agendada"), quiet("anterior"), quiet("sem ler")];
        assert_eq!(bubble(&talk, &read, Some(&asked), Waits::default()), Bubble::Writing, "acabou no meio, sem ter levado a mensagem");
        talk.push(quiet("desta"));
        assert_eq!(bubble(&talk, &read, Some(&asked), Waits::default()), says("Nada novo."));
        talk.insert(2, message(MessageKind::Assistant, "Agora sim."));
        assert_eq!(bubble(&talk, &read, Some(&asked), Waits::default()), says("Agora sim."), "a resposta dada fica");
    }

    #[test]
    fn a_session_with_a_pr_waiting_counts_once() {
        let session = ("http://casa:8765".to_owned(), serde_json::from_value::<SessionInfo>(json!({ "name": "portal-web", "state": "idle", "last_reply_at": 1_766_000_000.25 })).expect("sessão válida"));
        let home = |name: &str| Some(("http://casa:8765/".to_owned(), name.to_owned()));
        let asked = [pending("p1", Some("1766000000.250")), pending("p2", None)];
        assert_eq!(asking_sessions(asked.iter(), std::slice::from_ref(&session), home), 1);
        assert_eq!(asking_sessions(asked.iter(), &[session], |_| None), 2, "a de máquina desconhecida é outra");
    }

    #[test]
    fn a_pending_of_a_piece_turned_off_is_not_in_sight() {
        let mut pieces = Look::default().pieces;
        assert!([Slot::Asks, Slot::Singles, Slot::Owed, Slot::Stale, Slot::Prs, Slot::Replies].into_iter().all(|slot| slot_shown(&pieces, slot)));
        for piece in &mut pieces { if piece.id == "needs_you" { piece.on = false; } }
        assert!(!slot_shown(&pieces, Slot::Asks) && !slot_shown(&pieces, Slot::Owed));
        assert!(slot_shown(&pieces, Slot::Replies), "a de outra peça continua");
    }

    fn pending(id: &str, reply: Option<&str>) -> Pending {
        let ask = reply.map(|reply| json!({ "session": "portal-web", "question": "Aprova?", "answers": ["Aprovo"], "reply": reply }));
        let mut body = json!({ "id": id, "key": id, "kind": "waiting", "source": "slack", "title": id, "why": "", "at": "2026-12-01T12:00:00Z", "state": "open",
            "created_at": "2026-12-01T12:00:00Z", "updated_at": "2026-12-01T12:00:00Z" });
        if let Some(ask) = ask { body["ask"] = ask; }
        serde_json::from_value(body).expect("pendência válida")
    }

    /// O balão depois de cada leitura do que espera a pessoa, como o quadro o desenha.
    fn read(talk: &mut Option<Talk>, pendings: &[Pending], sessions: &[(String, SessionInfo)], reading: bool) -> Bubble {
        let messages = [message(MessageKind::Owner, "oi"), message(MessageKind::Assistant, "Bom dia")];
        let home = |name: &str| Some(("http://casa:8765".to_owned(), name.to_owned()));
        let keys = waiting_keys(pendings.iter(), sessions, home);
        if talk.as_mut().is_some_and(|talk| !talk.holds(&messages, &Rounds::new(), keys, reading)) { *talk = None; }
        let waits = Waits { sessions: asking_sessions(pendings.iter(), sessions, home), others: pendings.iter().filter(|pending| pending.ask.is_none()).count() };
        bubble(&messages, &Rounds::new(), talk.as_ref(), waits)
    }

    #[test]
    fn the_summary_comes_back_when_something_old_starts_to_wait_again() {
        let (old, other) = (pending("p1", None), pending("p2", None));
        let many = |count: &str| Bubble::Says(tr_shared("assistant_board_waiting_many", &[("count", count)]));
        let mut talk = Some(sent("oi"));
        assert_eq!(read(&mut talk, &[], &[], true), says("Bom dia"));
        assert_eq!(read(&mut talk, std::slice::from_ref(&old), &[], false), says("Bom dia"), "veio na leitura pedida com a resposta");
        assert_eq!(read(&mut talk, std::slice::from_ref(&old), &[], false), says("Bom dia"));
        assert_eq!(read(&mut talk, &[old.clone(), other.clone()], &[], false), many("2"), "reaberta, com a data de criação de antes");
        assert_eq!(read(&mut talk, std::slice::from_ref(&old), &[], false), Bubble::Says(tr_shared("assistant_board_waiting_one", &[])), "a resposta não volta");

        let mut talk = Some(sent("oi"));
        assert_eq!(read(&mut talk, &[old.clone(), other.clone()], &[], false), says("Bom dia"));
        assert_eq!(read(&mut talk, std::slice::from_ref(&other), &[], false), says("Bom dia"), "resolvida não é novidade");
        assert_eq!(read(&mut talk, &[old, other], &[], false), many("2"), "a mesma, reaberta");
    }

    #[test]
    fn a_changed_question_is_new_and_the_same_one_shown_by_the_session_is_not() {
        let one = Bubble::Says(tr_shared("assistant_board_sessions_one", &[]));
        let asked = pending("p1", Some("1766000000.250"));
        let session = |at: f64| ("http://casa:8765".to_owned(), serde_json::from_value::<SessionInfo>(json!({ "name": "portal-web", "state": "idle", "last_reply_at": at })).expect("sessão válida"));
        let mut talk = Some(sent("oi"));
        assert_eq!(read(&mut talk, std::slice::from_ref(&asked), &[], false), says("Bom dia"));
        assert_eq!(read(&mut talk, &[], &[session(1_766_000_000.25)], false), says("Bom dia"), "a mesma pergunta, agora pela linha da sessão");
        assert_eq!(read(&mut talk, &[], &[session(1_766_000_060.0)], false), one, "pergunta nova");
        let mut talk = Some(sent("oi"));
        read(&mut talk, std::slice::from_ref(&asked), &[], false);
        assert_eq!(read(&mut talk, &[pending("p1", Some("1766000060.000"))], &[], false), one, "a mesma pendência com outra pergunta");
    }
}
