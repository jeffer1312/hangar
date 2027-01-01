//! Onde a orbe da voz fica e como ela anda. A lista de sessões e o painel da direita deixam um lugar vazio no pé (`orb_room`),
//! e a orbe é pintada pela raiz por cima dele: a animação não redesenha a área, e a viagem atravessa a janela inteira.
use super::*;
use super::orb::{OrbFacts, OrbPose, OrbState, fresh_done, light_color, orb_state, paint_orb};
use crate::app::main_machine::stage::mix;
use crate::appearance::OrbPlace;
use gpui_kit::base::Placement;
use std::time::Instant;

/// Raio da orbe parada no lugar dela.
const RADIUS: f32 = 46.;
/// Do topo do lugar ao centro da orbe, e do centro ao texto.
const CENTER: f32 = 58.;
const TEXT: f32 = 50.;
/// Altura que a área cede: sem os botões do aviso, com eles lado a lado e com um embaixo do outro.
const ROOM: f32 = 212.;
const ROOM_ASKING: f32 = 256.;
const ROOM_STACKED: f32 = 296.;
/// Abaixo disto a lista ou o painel ficariam sem altura útil, e vale a pílula da barra de cima.
const MIN_WINDOW: f32 = 560.;
/// Quanto o ponteiro anda antes de o clique virar arrasto.
const DRAG_FROM: f32 = 4.;
/// O "certo" na tela, contado depois de a luz chegar à linha da sessão.
const DONE_FOR: Duration = Duration::from_millis(1400);
/// Quando a luz chega, e quando o rastro dela termina de apagar.
const LIGHT_LANDS: f32 = 0.55;
const LIGHT_ENDS: f32 = 0.825;
/// O nível vai à página no máximo a cada tanto.
const PAGE_LEVEL_EVERY: Duration = Duration::from_millis(66);

/// Raio no lugar do personagem do Assistente, a largura da fala ali e a altura que ela e os botões pedem embaixo da orbe.
const BOARD_RADIUS: f32 = 104.;
const BOARD_WIDTH: f32 = 340.;
const BOARD_WORDS: f32 = 190.;
/// O espaço e a base que a fala ganha ali, além do que ocupa nas áreas.
const BOARD_FRAME: f32 = 32.;

/// Onde a orbe pousa: numa das duas áreas, à escolha da pessoa, ou no lugar do personagem na página do Assistente.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Seat { Area(OrbPlace), Board }

fn room_id(seat: Seat) -> &'static str {
    match seat { Seat::Area(OrbPlace::Side) => "voice-orb-side", Seat::Area(OrbPlace::List) => "voice-orb-list", Seat::Board => "voice-orb-board" }
}

/// O lugar escolhido, se ele existe agora; senão o outro.
fn orb_place(chosen: OrbPlace, side: bool, list: bool) -> Option<OrbPlace> {
    match chosen {
        OrbPlace::Side if side => Some(OrbPlace::Side),
        OrbPlace::List if list => Some(OrbPlace::List),
        _ if side => Some(OrbPlace::Side),
        _ if list => Some(OrbPlace::List),
        _ => None,
    }
}

/// O lugar cujo centro está mais perto de `at`.
fn nearest(at: Point<Pixels>, side: Option<Bounds<Pixels>>, list: Option<Bounds<Pixels>>) -> Option<OrbPlace> {
    let far = |room: Bounds<Pixels>| f32::from(room.center().x - at.x).hypot(f32::from(room.center().y - at.y));
    match (side, list) {
        (Some(side), Some(list)) => Some(if far(list) < far(side) { OrbPlace::List } else { OrbPlace::Side }),
        (Some(_), None) => Some(OrbPlace::Side),
        (None, Some(_)) => Some(OrbPlace::List),
        (None, None) => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Spot { x: f32, y: f32, r: f32 }

impl Spot {
    fn seat(seat: Seat, at: Bounds<Pixels>) -> Self {
        let (x, top) = (at.center().x.into(), f32::from(at.top()));
        if seat != Seat::Board { return Self { x, y: top + CENTER, r: RADIUS }; }
        // A fala e os botões ficam embaixo dela: a orbe cresce com o que sobra.
        let r = ((f32::from(at.size.height) - BOARD_WORDS) / 2.).clamp(RADIUS, BOARD_RADIUS);
        Self { x, y: top + r, r }
    }
    fn button(at: Bounds<Pixels>) -> Self { Self { x: at.center().x.into(), y: at.center().y.into(), r: 7. } }
    fn page(at: Bounds<Pixels>) -> Self {
        Self { x: at.center().x.into(), y: at.center().y.into(), r: (f32::from(at.size.width).min(f32::from(at.size.height)) / 2.).clamp(8., 120.) }
    }
    fn center(self) -> Point<Pixels> { point(px(self.x), px(self.y)) }
}

/// A orbe no lugar do personagem, com a fala e os botões embaixo dela, cabe inteira em `area`.
fn board_fits(room: Bounds<Pixels>, ask: Option<&Ask>, area: Bounds<Pixels>) -> bool {
    let spot = Spot::seat(Seat::Board, room);
    let (half, words) = ((f32::from(room.size.width) / 2.).max(spot.r), room_height(ask) - CENTER - RADIUS + BOARD_FRAME);
    Bounds::from_corners(point(px(spot.x - half), px(spot.y - spot.r)), point(px(spot.x + half), px(spot.y + spot.r + words))).is_contained_within(&area)
}

/// Uma ida até onde a orbe fica; `bow` é o arco da subida, em px.
#[derive(Clone, Copy)]
struct Trip { from: Spot, start: Instant, spec: motion::Spec, bow: f32 }

impl Trip {
    fn over(&self, now: Instant) -> bool { self.spec.raw_at(self.start, now) >= 1. }
    fn at(&self, to: Spot, now: Instant) -> Spot { along(self.from, to, self.bow, self.spec.ease(self.spec.raw_at(self.start, now))) }
}

/// O ponto do arco em `t`, de 0 a 1.
fn along(from: Spot, to: Spot, bow: f32, t: f32) -> Spot {
    Spot { x: mix(from.x, to.x, t), y: mix(from.y, to.y, t) + (std::f32::consts::PI * t).sin() * bow, r: mix(from.r, to.r, t) }
}

/// De onde a orbe nasceu: a volta é ao mesmo tipo de lugar, com o arco de cada um.
#[derive(Clone, Copy, PartialEq)]
enum Home { Button, Page }

/// O aviso do que a voz disse e não fez, com os botões dele.
#[derive(Clone, PartialEq)]
struct Ask { id: u64, action: Option<SharedString>, dismiss: SharedString, stacked: bool }

/// Os dois botões não cabem lado a lado em `width` px: a conta sobra, para nunca faltar altura.
fn stacks(action: Option<&str>, dismiss: &str, width: f32) -> bool {
    action.is_some_and(|action| topbar::text_width(action) + topbar::text_width(dismiss) + 2. * 20. + 8. > width - 24.)
}

fn room_height(ask: Option<&Ask>) -> f32 {
    match ask { None => ROOM, Some(ask) if ask.stacked => ROOM_STACKED, Some(_) => ROOM_ASKING }
}

/// Por que a linha da sessão está acesa.
#[derive(Clone, Copy, Debug, PartialEq)]
enum RowTone { Working, Closing, Warning }

impl RowTone {
    fn of(doing: &Doing) -> Self { if doing.closes() { Self::Closing } else { Self::Working } }
    fn color(self) -> Hsla { match self { Self::Working => theme::accent(), Self::Closing => theme::danger(), Self::Warning => theme::warning() } }
}

/// O que a orbe diz agora.
#[derive(Clone, PartialEq)]
struct Look { state: OrbState, text: SharedString, sub: Option<SharedString>, ask: Option<Ask>, muted: bool, live: bool,
    /// A linha da sessão de que se fala, se está à vista: a da ação que corre ou a do aviso.
    row: Option<(Bounds<Pixels>, RowTone)> }

struct Press { from: Point<Pixels>, moved: bool }

pub(super) struct OrbStage {
    hangar: WeakEntity<Hangar>,
    focus: FocusHandle,
    born: Instant,
    look: Look,
    /// A forma de antes e quando ela saiu.
    before: Option<OrbState>,
    changed: Instant,
    level: f32,
    place: Option<Seat>,
    width: f32,
    /// A área do quadro do Assistente: pousada nele, a orbe rola e some com ele.
    clip: Option<Bounds<Pixels>>,
    to: Spot,
    trip: Option<Trip>,
    /// Chegou ao lugar: o texto e os botões entram a partir daqui.
    landed: Instant,
    home: Home,
    /// Já esteve num lugar: a próxima ida é de um para o outro.
    settled: bool,
    leaving: bool,
    press: Option<Press>,
    light: Option<(Instant, Bounds<Pixels>, RowTone)>,
    /// Mudou no desenho da raiz: o aviso feito ali só valeria no quadro seguinte, então este sai sem a cópia guardada.
    touched: bool,
}

impl OrbStage {
    fn new(hangar: WeakEntity<Hangar>, look: Look, from: Spot, home: Home, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| {
            chrome::pulse_every(chrome::SMOOTH_TICK, |stage: &OrbStage| stage.look.state.moves(), true, cx);
            let now = Instant::now();
            Self { hangar, focus: cx.focus_handle().tab_index(0).tab_stop(true), born: now, look, before: None, changed: now, level: 0., place: None, width: 0., clip: None,
                to: from, trip: None, landed: now, home, settled: false, leaving: false, press: None, light: None, touched: true }
        })
    }

    fn touch(&mut self, cx: &mut Context<Self>) { self.touched = true; cx.notify(); }

    fn fit(&mut self, clip: Option<Bounds<Pixels>>, cx: &mut Context<Self>) {
        if self.clip != clip { self.clip = clip; self.touch(cx); }
    }

    fn dragged(&self) -> bool { self.press.as_ref().is_some_and(|press| press.moved) }

    fn spot(&self, now: Instant) -> Spot { self.trip.as_ref().map_or(self.to, |trip| trip.at(self.to, now)) }

    /// Fora de qualquer empréstimo desta view: o que se pede ao Hangar pode mexer nela.
    fn ask_hangar(&self, window: &mut Window, cx: &mut App, action: impl FnOnce(&mut Hangar, &mut Window, &mut Context<Hangar>) + 'static) {
        let hangar = self.hangar.clone();
        window.defer(cx, move |window, cx| { let _ = hangar.update(cx, |this, cx| action(this, window, cx)); });
    }

    fn wear(&mut self, look: Look, cx: &mut Context<Self>) {
        if self.look == look { return; }
        if self.look.state != look.state { (self.before, self.changed) = (Some(self.look.state), Instant::now()); }
        self.look = look;
        self.touch(cx);
    }

    /// Vai para o lugar; no mesmo lugar, acompanha a área que mudou de tamanho.
    fn go(&mut self, place: Seat, room: Bounds<Pixels>, cx: &mut Context<Self>) {
        if self.dragged() { return; }
        let to = Spot::seat(place, room);
        let width = f32::from(room.size.width);
        if self.place == Some(place) && !self.leaving {
            if self.to != to || self.width != width { (self.to, self.width) = (to, width); self.touch(cx); }
            return;
        }
        let (now, from) = (Instant::now(), self.spot(Instant::now()));
        let (spec, bow) = match (self.settled, self.home) {
            (true, _) => (motion::ORB_SLIDE, 40.),
            (false, Home::Page) => (motion::ORB_TRAVEL, -150.),
            (false, Home::Button) => (motion::ORB_TRAVEL.lasting(800), -170.),
        };
        (self.place, self.to, self.width, self.settled, self.leaving, self.landed) = (Some(place), to, width, true, false, now);
        self.trip = chrome::motion_allowed(cx).then_some(Trip { from, start: now, spec, bow });
        self.touch(cx);
    }

    /// Volta para de onde se fala; diz se já chegou e a orbe pode sair da tela.
    fn leave(&mut self, home: Option<(Spot, Home)>, cx: &mut Context<Self>) -> bool {
        if self.leaving { return !chrome::motion_allowed(cx) || self.trip.as_ref().is_none_or(|trip| trip.over(Instant::now())); }
        let Some((to, home)) = home.filter(|_| chrome::motion_allowed(cx)) else { return true };
        let (now, from) = (Instant::now(), self.spot(Instant::now()));
        let (spec, bow) = match home { Home::Page => (motion::ORB_TRAVEL, -120.), Home::Button => (motion::ORB_TRAVEL.lasting(600), -130.) };
        self.wear(Look { state: OrbState::Connecting, text: SharedString::default(), sub: None, ask: None, muted: false, live: false, row: None }, cx);
        (self.place, self.to, self.home, self.leaving, self.press, self.light) = (None, to, home, true, None, None);
        self.trip = Some(Trip { from, start: now, spec, bow });
        self.touch(cx);
        false
    }

    /// A luz que vai até a linha da sessão.
    fn shine(&mut self, row: Bounds<Pixels>, tone: RowTone, cx: &mut Context<Self>) { self.light = Some((Instant::now(), row, tone)); self.touch(cx); }

    fn drag_to(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) { return self.release(event.position, window, cx); }
        let Some(press) = &mut self.press else { return };
        let far = f32::from(event.position.x - press.from.x).hypot(f32::from(event.position.y - press.from.y));
        if !press.moved && far < DRAG_FROM { return; }
        press.moved = true;
        (self.to, self.trip) = (Spot { x: event.position.x.into(), y: event.position.y.into(), r: RADIUS }, None);
        let at = event.position;
        self.ask_hangar(window, cx, move |this, _, cx| this.orb_dragging(at, cx));
        cx.notify();
    }

    fn release(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(press) = self.press.take() else { return };
        cx.notify();
        if !press.moved { return self.ask_hangar(window, cx, |this, window, cx| this.toggle_voice_panel(window, cx)); }
        // Sem lugar até o Hangar dizer qual: a ida parte de onde ela foi solta.
        self.place = None;
        self.ask_hangar(window, cx, move |this, _, cx| this.drop_orb(at, cx));
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "enter" | "space" => self.ask_hangar(window, cx, |this, window, cx| this.toggle_voice_panel(window, cx)),
            "left" | "right" if self.place == Some(Seat::Board) => return,
            "left" => self.ask_hangar(window, cx, |this, _, cx| this.choose_orb_place(OrbPlace::List, cx)),
            "right" => self.ask_hangar(window, cx, |this, _, cx| this.choose_orb_place(OrbPlace::Side, cx)),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Texto e botões embaixo da orbe.
    fn render_words(&self, shown: f32, turned: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let look = &self.look;
        let color = match look.state {
            OrbState::Listening => theme::accent_text(),
            OrbState::Done => theme::success(),
            OrbState::Unfulfilled => theme::warning_text(),
            OrbState::Error => theme::danger(),
            OrbState::Muted | OrbState::Paused => theme::muted(),
            _ => theme::text(),
        };
        // Largura dita em número: em porcentagem, a quebra mede a frase mais larga que o painel e corta as pontas.
        let text = div().w(px(self.width - 24.)).text_center().font_weight(FontWeight::SEMIBOLD).text_color(color);
        // A falha é a única que precisa caber inteira; da fala vale o fim, que é o que se acabou de dizer.
        let text = match look.state {
            OrbState::Error => text.text_size(px(12.5)).line_height(px(16.)).whitespace_normal().line_clamp(3),
            OrbState::Listening | OrbState::Speaking => text.text_size(px(16.)).line_height(px(21.)).overflow_hidden().whitespace_nowrap().text_ellipsis_start(),
            _ => text.text_size(px(16.)).line_height(px(21.)).whitespace_normal().line_clamp(2),
        }.child(look.text.clone());
        let sub = look.sub.clone().map(|sub| div().w_full().text_center().text_size(px(13.)).line_height(px(18.)).text_color(theme::muted())
            .map(|el| if look.ask.is_some() { el.whitespace_normal().line_clamp(2) } else { el.truncate() }).child(sub));
        let ask = look.ask.clone().map(|ask| {
            let answer = |run: bool, id: u64| cx.listener(move |stage: &mut Self, _: &ClickEvent, window, cx| stage.ask_hangar(window, cx, move |this, _, cx| this.answer_unfulfilled(id, run, cx)));
            div().flex().justify_center().gap(px(8.)).when(ask.stacked, |el| el.w_full().flex_col())
                .children(ask.action.map(|action| Button::new("voice-orb-run").primary().small().h(px(32.)).label(action).on_click(answer(true, ask.id))))
                .child(Button::new("voice-orb-dismiss").outline().small().h(px(32.)).label(ask.dismiss).on_click(answer(false, ask.id)))
        });
        let round = |id: &'static str, icon: IconName, label: String, fill: Hsla, ink: Hsla, cx: &App| Button::new(id)
            .custom(ButtonCustomVariant::new(cx).color(fill).foreground(ink).hover(fill.opacity(0.85)).active(fill.opacity(0.75)))
            // O kit dilui a cor do botão próprio a 20%: sem o fundo dito aqui, o ícone escuro some.
            .bg(fill).icon(chrome::small_icon(icon, 16., ink)).size(px(36.)).rounded_full().accessibility_label(label.clone()).tooltip(label);
        let (mic, mute, fill, ink) = if look.muted { (IconName::MicOff, "live_voice_unmute", theme::text(), theme::background().alpha(1.)) }
            else { (IconName::Mic, "live_voice_mute", theme::raised(), theme::text()) };
        let controls = div().flex().justify_center().gap(px(16.))
            .child(round("voice-orb-mute", mic, tr_shared(mute, &[]), fill, ink, cx).disabled(!look.live)
                .on_click(cx.listener(|stage, _, window, cx| stage.ask_hangar(window, cx, |this, _, cx| this.toggle_voice_mute(cx)))))
            .child(round("voice-orb-stop", IconName::X, tr_shared("live_voice_stop", &[]), theme::danger(), gpui_kit::white(), cx)
                .on_click(cx.listener(|stage, _, window, cx| stage.ask_hangar(window, cx, |this, _, cx| this.stop_voice(cx)))));
        // Com id próprio: solto na janela, o texto é numerado junto com os das outras views, e o número de uma view guardada repete o dele.
        div().id("voice-orb-words").role(Role::Group).absolute().left(px(self.to.x - self.width / 2.)).top(px(self.to.y + self.to.r + TEXT - RADIUS)).w(px(self.width)).px(px(12.)).opacity(shown)
            // Na página do Assistente o fundo é da pessoa (cor ou imagem): a fala leva base própria.
            .when(self.place == Some(Seat::Board), |el| el.mt(px(10.)).py(px(10.)).rounded(px(16.)).bg(theme::surface()).border_1().border_color(theme::border()))
            .flex().flex_col().items_center().gap(px(7.))
            .child(div().w_full().relative().top(px(6. * (1. - turned))).opacity(turned).child(text).children(sub))
            .children(ask).child(controls)
    }
}

/// O traço da luz da orbe até a linha, com o rastro apagando atrás.
fn paint_light(from: Spot, row: Bounds<Pixels>, elapsed: f32, window: &mut Window) {
    let u = elapsed / LIGHT_LANDS;
    if u > 1.5 { return; }
    let (a, b) = ((from.x, from.y), (f32::from(row.right()) - 20., f32::from(row.center().y)));
    let bend = ((a.0 + b.0) / 2., a.1.min(b.1) - 70.);
    let at = |v: f32| {
        let mix = |a: f32, m: f32, b: f32| (1. - v) * (1. - v) * a + 2. * (1. - v) * v * m + v * v * b;
        point(px(mix(a.0, bend.0, b.0)), px(mix(a.1, bend.1, b.1)))
    };
    let (head, tail) = (motion::ORB_MORPH.ease(u.min(1.)), motion::ORB_MORPH.ease((u - 0.42).clamp(0., 1.)));
    let fade = 1. - ((u - 1.) / 0.5).clamp(0., 1.);
    let color = light_color();
    const PARTS: usize = 46;
    for i in 0..PARTS {
        let part = |i: usize| at(tail + (head - tail) * i as f32 / PARTS as f32);
        let f = (i + 1) as f32 / PARTS as f32;
        for (width, alpha) in [(9., 0.1), (3.4, 0.75)] {
            let mut path = PathBuilder::stroke(px(width * (0.3 + 0.7 * f)));
            path.move_to(part(i));
            path.line_to(part(i + 1));
            if let Ok(path) = path.build() { window.paint_path(path, color.alpha(alpha * f * f * fade)); }
        }
    }
    if u < 1.02 {
        let dot = Bounds::centered_at(at(head), size(px(6.8), px(6.8)));
        window.paint_quad(fill(dot, if theme::is_dark() { gpui_kit::white() } else { color }).corner_radii(px(3.4)));
    }
}

/// O contorno na linha da sessão: a que a luz alcançou e a do aviso.
fn paint_row(row: Bounds<Pixels>, color: Hsla, alpha: f32, window: &mut Window) {
    window.paint_quad(quad(row.dilate(px(-2.)), px(9.), color.alpha(0.12 * alpha), px(1.5), color.alpha(alpha), BorderStyle::Solid));
}

/// O rastro da viagem: os lugares dos últimos quadros, cada vez mais apagados.
fn paint_trail(trip: Trip, to: Spot, now: Instant, window: &mut Window) {
    const STEPS: usize = 22;
    let spots: Vec<Spot> = (0..=STEPS).map_while(|i| now.checked_sub(Duration::from_micros(8500 * i as u64)).filter(|at| *at >= trip.start)).map(|at| trip.at(to, at)).collect();
    let (Some(first), Some(last)) = (spots.first(), spots.last()) else { return };
    if (first.x - last.x).hypot(first.y - last.y) <= 12. { return; }
    let color = light_color();
    for (width, alpha) in [(1.25, 0.035), (0.5, 0.09)] {
        for (i, pair) in spots.windows(2).enumerate() {
            let f = 1. - (i + 1) as f32 / (spots.len() + 1) as f32;
            let mut path = PathBuilder::stroke(px((first.r * width * f).max(0.5)));
            path.move_to(pair[1].center());
            path.line_to(pair[0].center());
            if let Ok(path) = path.build() { window.paint_path(path, color.alpha(alpha * f * f * 2.)); }
        }
    }
}

impl Render for OrbStage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (now, moving) = (Instant::now(), chrome::motion_allowed(cx));
        self.touched = false;
        // Sem relógio (movimento reduzido, janela sem foco) este pode ser o único quadro: já sai no fim de tudo.
        if !moving { (self.trip, self.light, self.before) = (if self.leaving { self.trip } else { None }, None, None); }
        if !self.leaving && self.trip.as_ref().is_some_and(|trip| trip.over(now)) { (self.trip, self.landed) = (None, now); }
        if self.light.is_some_and(|(at, ..)| (now - at).as_secs_f32() > LIGHT_ENDS) { self.light = None; }
        let since = (now - self.changed).as_secs_f32();
        let morph = self.before.map(|before| (before, motion::ORB_MORPH.ease(motion::ORB_MORPH.raw_at(self.changed, now))));
        if morph.is_some_and(|(_, t)| t >= 1.) { self.before = None; }
        let turned = if moving { motion::ORB_TEXT.ease(motion::ORB_TEXT.raw_at(self.changed, now)) } else { 1. };
        let shown = if self.leaving || self.trip.is_some() || self.dragged() || self.place.is_none() { 0. }
            else if moving { motion::ORB_WORDS.ease(motion::ORB_WORDS.raw_at(self.landed, now)) } else { 1. };
        let entrance = matches!(self.look.state, OrbState::Done | OrbState::Unfulfilled | OrbState::Error) && since < 0.75;
        if moving && (self.trip.is_some() || self.light.is_some() || self.before.is_some() || turned < 1. || (shown > 0. || self.place.is_some()) && shown < 1. && !self.dragged() || entrance) {
            motion::request_frame(window, cx);
        }
        let pose = if moving { OrbPose { state: self.look.state, from: self.before.and(morph), sec: (now - self.born).as_secs_f32(), since, level: self.level } }
            else { OrbPose::still(self.look.state) };
        let (spot, to, trip, light, named) = (self.spot(now), self.to, self.trip, self.light, self.look.row);
        let drawing = canvas(|_, _, _| {}, move |_, _, window, _| {
            // A luz em voo acende a linha ao chegar.
            if let Some((row, tone)) = named.filter(|(_, tone)| *tone == RowTone::Warning || light.is_none()) { paint_row(row, tone.color(), 1., window); }
            if let Some((at, row, tone)) = light {
                let elapsed = (now - at).as_secs_f32();
                paint_light(spot, row, elapsed, window);
                let lit = ((elapsed - LIGHT_LANDS + 0.03) / 0.14).clamp(0., 1.);
                if lit > 0. { paint_row(row, tone.color(), lit, window); }
            }
            if let Some(trip) = trip { paint_trail(trip, to, now, window); }
            paint_orb(spot.center(), spot.r, &pose, window);
        }).absolute().inset_0();
        let (dragged, pressed) = (self.dragged(), self.press.is_some());
        let spoken = [tr_shared("codex_voice_title", &[]), self.look.text.to_string()].into_iter().chain(self.look.sub.as_ref().map(ToString::to_string)).filter(|t| !t.is_empty())
            .collect::<Vec<_>>().join(" · ");
        let press = cx.listener(|stage, _: &(), window, cx| stage.ask_hangar(window, cx, |this, window, cx| this.toggle_voice_panel(window, cx)));
        let handle = (!self.leaving).then(|| div().id("voice-orb").absolute().left(px(spot.x - spot.r)).top(px(spot.y - spot.r)).size(px(spot.r * 2.)).rounded_full()
            .role(Role::Button).aria_label(spoken).track_focus(&self.focus)
            .when(self.focus.is_focused(window) && window.last_input_was_keyboard(), |el| el.border_2().border_color(theme::accent()))
            .map(|el| if dragged { el.cursor_grabbing() } else { el.cursor_grab() })
            .on_mouse_down(MouseButton::Left, cx.listener(|stage, event: &MouseDownEvent, _, cx| {
                stage.press = Some(Press { from: event.position, moved: false });
                cx.stop_propagation();
                cx.notify();
            }))
            // Clique curto: solta antes de a camada do arrasto existir.
            .on_mouse_up(MouseButton::Left, cx.listener(|stage, event: &MouseUpEvent, window, cx| stage.release(event.position, window, cx)))
            .on_key_down(cx.listener(Self::key))
            .on_a11y_action(AccessibleAction::Click, move |_, window, cx| press(&(), window, cx)));
        let words = (shown > 0.).then(|| self.render_words(shown, turned, cx));
        let catcher = pressed.then(|| div().id("voice-orb-drag").absolute().inset_0().occlude().cursor_grabbing()
            .on_mouse_move(cx.listener(|stage, event: &MouseMoveEvent, window, cx| stage.drag_to(event, window, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|stage, event: &MouseUpEvent, window, cx| stage.release(event.position, window, cx))));
        let clip = self.clip.filter(|_| self.place == Some(Seat::Board) && self.trip.is_none() && !pressed);
        let layer = div().size_full().relative().child(drawing).children(words).children(handle).children(catcher);
        let Some(area) = clip else { return layer };
        let whole = window.viewport_size();
        div().size_full().relative().child(div().absolute().left(area.left()).top(area.top()).w(area.size.width).h(area.size.height).overflow_hidden()
            .child(layer.absolute().left(-area.left()).top(-area.top()).w(whole.width).h(whole.height)))
    }
}

/// O que já foi dito à página do assistente próprio.
struct Told { page: EntityId, state: &'static str, text: Option<String>, ask: Option<u64>, level: f32, at: Instant }

/// O item que acabou de ser feito, com o que a luz ainda leva para chegar à linha antes do "certo".
struct Flash { at: Instant, wait: Duration }

impl Flash {
    fn lighting(&self) -> bool { self.at.elapsed() < self.wait }
    fn shown(&self) -> bool { self.at.elapsed() < self.span() }
    fn span(&self) -> Duration { self.wait + DONE_FOR }
}

/// Quanto o "certo" espera pela luz. `flown`: há quanto tempo ela saiu, no começo da ação; `now`: ela sai só agora, porque o
/// servidor antigo não conta o começo.
fn light_before_done(flown: Option<Duration>, now: bool) -> Duration {
    let whole = Duration::from_secs_f32(LIGHT_LANDS);
    match flown {
        Some(flown) => whole.saturating_sub(flown),
        None if now => whole,
        None => Duration::ZERO,
    }
}

#[derive(Default)]
pub(in crate::app) struct OrbUi {
    stage: Option<Entity<OrbStage>>,
    /// Onde ela está agora.
    place: Option<Seat>,
    height: f32,
    /// Os lugares que existem agora: painel, lista.
    rooms: (bool, bool),
    /// Arrastando, com o lugar em que ela encaixaria.
    drag: Option<OrbPlace>,
    /// A página desenha a orbe neste retângulo.
    page: Option<Bounds<Pixels>>,
    /// Onde a página a desenhava quando saiu da tela: a viagem parte dali.
    from_page: Option<Bounds<Pixels>>,
    /// O item mais novo que o último retrato trouxe; `None` antes do primeiro.
    seen: Option<Option<u64>>,
    flash: Option<Flash>,
    /// A última ação em curso vista, e quando a luz saiu por ela.
    doing: Option<u64>,
    light_left: Option<Instant>,
    told: Option<Told>,
    /// Só para fotografar: a orbe na tela sem chamada.
    pub(super) demo: bool,
}

impl OrbUi {
    pub(super) fn call_over(&mut self) { (self.seen, self.flash, self.drag, self.doing, self.light_left) = (None, None, None, None, None); }

    /// Segura o "certo" na tela, para a foto.
    #[cfg(debug_assertions)]
    pub(super) fn hold_done(&mut self) { self.flash = Some(Flash { at: Instant::now() + Duration::from_secs(3600), wait: Duration::ZERO }); }
}

/// O fim da última fala de quem está falando agora, entre aspas.
fn live_words(lines: &[BackstageLine], voice: bool) -> Option<SharedString> {
    let line = lines.last().filter(|line| line.live)?;
    let text = match &line.line { Backstage::You(text) if !voice => text, Backstage::Voice(text) if voice => text, _ => return None };
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then(|| format!("“{text}”").into())
}

impl Hangar {
    fn voice_alive(&self) -> bool { self.voice.call.is_some() || self.voice.orb.demo }

    /// A orbe do app está na tela: a pílula da barra de cima só guarda o lugar do botão. Com a orbe da página ela fica, porque é
    /// por ela que se chega ao cartão e ao aviso.
    pub(in crate::app) fn voice_orb_out(&self) -> bool { self.voice_alive() && self.voice.orb.place.is_some() }

    /// O tempo e as barras da chamada estão na tela: a pílula ou o cartão.
    pub(super) fn voice_meter_shown(&self) -> bool { self.voice.open || !self.voice_orb_out() }

    /// Onde o cartão da voz se prende, e de que lado dele.
    pub(in crate::app) fn voice_panel_anchor(&self) -> (&'static str, Placement) {
        match self.voice.orb.place.filter(|place| popup::anchor_peek(room_id(*place)).is_some()) {
            Some(place) => (room_id(place), if place == Seat::Area(OrbPlace::Side) { Placement::Left } else { Placement::Right }),
            None => ("topbar-voice", Placement::Bottom),
        }
    }

    /// O lugar vazio da orbe no pé da área; arrastando, os dois aparecem, com o contorno de onde ela encaixa.
    pub(in crate::app) fn orb_room(&self, place: OrbPlace) -> Option<AnyElement> {
        let orb = &self.voice.orb;
        let there = if place == OrbPlace::Side { orb.rooms.0 } else { orb.rooms.1 };
        let here = orb.place == Some(Seat::Area(place));
        if !here && !(orb.drag.is_some() && there) { return None; }
        let near = orb.drag == Some(place);
        let room = div().relative().w_full().flex_shrink_0().h(px(if here { orb.height } else { ROOM }))
            .when(orb.drag.is_some(), |el| el.child(div().absolute().inset(px(8.)).rounded(px(18.)).border_1().border_dashed()
                .border_color(if near { theme::accent() } else { theme::border_strong() }).when(near, |el| el.bg(theme::accent_dim()))));
        let room = popup::anchor(room, room_id(Seat::Area(place)));
        Some(if here { popup::anchor(room, crate::tour::anchors::VOICE_ORB) } else { room }.into_any_element())
    }

    /// O lugar do personagem do Assistente, vazio enquanto a orbe da chamada o ocupa. Medido com um ou com outro: é por ele que a orbe
    /// sabe se cabe ali.
    pub(in crate::app) fn orb_board_room(&self, character: AnyElement) -> AnyElement {
        let room = popup::anchor(div().relative().size_full(), room_id(Seat::Board));
        if self.voice.orb.place == Some(Seat::Board) { popup::anchor(room, crate::tour::anchors::VOICE_ORB).into_any_element() } else { room.child(character).into_any_element() }
    }

    /// Uma vez por quadro da raiz, antes das áreas: decide quem mostra a orbe e a leva até lá. `rows` diz se há lista de sessões
    /// na tela; `side`, se o painel da direita está aberto e parado.
    pub(in crate::app) fn frame_orb(&mut self, rows: bool, side: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.tell_voice_page(cx);
        let alive = self.voice_alive();
        if !alive && self.voice.orb.stage.is_none() && self.voice.orb.place.is_none() && self.voice.orb.page.is_none() { return; }
        let page = self.own_orb_rect(cx).filter(|_| alive);
        // A faixa do assistente próprio cobre o pé da janela, com os dois lugares.
        let tall = f32::from(window.viewport_size().height) >= MIN_WINDOW && !self.own_strip_up();
        let list = rows && !appearance::get().navigation.tabs() && !self.rail() && self.rail_progress().is_none();
        let rooms = (side && tall, list && tall);
        // No quadro, só com o lugar inteiro à vista: rolado para fora ou embaixo da folha Aparência, vale a pílula.
        let board = (alive && tall && self.assistant_board_shown()).then(|| self.board_area()).flatten();
        let seated = board.zip(popup::anchor_bounds(room_id(Seat::Board))).is_none_or(|(area, room)| board_fits(room, self.orb_ask(BOARD_WIDTH).as_ref(), area));
        let place = (alive && page.is_none()).then(|| if tall && self.assistant_board_shown() && seated { Some(Seat::Board) }
            else { orb_place(appearance::get().voice_orb, rooms.0, rooms.1).map(Seat::Area) }).flatten();
        let drag = self.voice.orb.drag.filter(|_| place.is_some());
        let width = match place {
            Some(Seat::Board) => BOARD_WIDTH,
            Some(Seat::Area(OrbPlace::Side)) => self.side_width(window).unwrap_or_default(),
            _ => self.nav_width(),
        };
        let ask = self.orb_ask(width);
        let height = room_height(ask.as_ref());
        let orb = &mut self.voice.orb;
        if (orb.place, orb.rooms, orb.height, orb.drag) != (place, rooms, height, drag) {
            (orb.place, orb.rooms, orb.height, orb.drag) = (place, rooms, height, drag);
            for area in [panes::Area::Nav, panes::Area::Side, panes::Area::Top] { self.redraw(area, cx); }
            // O aviso feito durante o desenho não pede quadro sozinho.
            motion::request_frame(window, cx);
        }
        let orb = &mut self.voice.orb;
        orb.page = page;
        if page.is_some() { orb.from_page = page; } else if !alive { orb.from_page = None; }
        let from_page = orb.from_page;
        let button = popup::anchor_bounds("topbar-voice").map(|at| (Spot::button(at), Home::Button));
        let room = place.and_then(|place| Some((place, popup::anchor_bounds(room_id(place))?)));
        match (room, self.voice.orb.stage.clone()) {
            (Some((place, at)), stage) => {
                let look = self.orb_look(ask, cx);
                let stage = stage.unwrap_or_else(|| {
                    let (from, home) = from_page.map(|at| (Spot::page(at), Home::Page)).or(button).unwrap_or((Spot::seat(place, at), Home::Button));
                    OrbStage::new(cx.entity().downgrade(), look.clone(), from, home, cx)
                });
                let level = self.orb_level(look.state);
                stage.update(cx, |stage, cx| {
                    stage.go(place, at, cx);
                    stage.fit(board, cx);
                    stage.wear(look, cx);
                    stage.level = level;
                });
                (self.voice.orb.stage, self.voice.orb.from_page) = (Some(stage), None);
            }
            (None, Some(stage)) if place.is_none() => {
                let home = page.map(|at| (Spot::page(at), Home::Page)).or(button);
                if stage.update(cx, |stage, cx| stage.leave(home, cx)) { self.voice.orb.stage = None; }
            }
            _ => {}
        }
    }

    /// Por cima das áreas e abaixo dos menus.
    pub(in crate::app) fn render_orb(&self, cx: &App) -> Option<AnyElement> {
        let stage = self.voice.orb.stage.clone()?;
        let touched = stage.read(cx).touched;
        let (frame, stage) = (div().absolute().inset_0(), AnyView::from(stage));
        Some(if touched { frame.child(stage) } else { frame.child(stage.cached(StyleRefinement::default().size_full())) }.into_any_element())
    }

    fn orb_facts(&self) -> OrbFacts {
        let flash = self.voice.orb.flash.as_ref().filter(|flash| flash.shown());
        OrbFacts {
            live: self.voice_is_live(),
            failed: self.voice.error.is_some() || self.voice.call_error.is_some(),
            unfulfilled: self.voice.unfulfilled.is_some(),
            lighting: flash.is_some_and(Flash::lighting),
            doing: self.voice.doing.is_some(),
            done: flash.is_some(),
            paused: self.voice.speech_paused,
            stalled: self.voice.stalled,
            muted: self.voice.muted,
            voice_speaks: self.shown_speaker() == Speaker::Voice,
            you_speak: self.shown_speaker() == Speaker::You,
            activity: self.voice.activity,
        }
    }

    /// O texto do estado e a linha de baixo.
    fn orb_words(&self, state: OrbState) -> (SharedString, Option<SharedString>) {
        let v = &self.voice;
        let doing = || v.action.as_ref().map(action_text);
        let done = || v.done.first().map(|item| item.text.clone());
        match state {
            OrbState::Connecting => (tr_shared("codex_voice_connecting", &[]).into(), None),
            OrbState::Idle => (tr("voice_orb_ready").into(), None),
            OrbState::Listening => match live_words(&v.backstage, false) {
                Some(words) => (words, Some(tr("voice_backstage_you").into())),
                None => (tr("voice_you_speaking").into(), None),
            },
            OrbState::Speaking => (live_words(&v.backstage, true).unwrap_or_else(|| tr("voice_assistant_speaking").into()), None),
            OrbState::Thinking if v.stalled => (tr("voice_thinking").into(), Some(tr_shared("codex_voice_stalled", &[]).into())),
            OrbState::Thinking if v.activity == CallActivity::Searching => (doing().unwrap_or_else(|| tr("voice_searching")).into(), None),
            OrbState::Thinking => (tr("voice_thinking").into(), None),
            OrbState::Acting if v.orb.flash.as_ref().is_some_and(Flash::lighting) => (done().unwrap_or_default().into(), None),
            OrbState::Acting if v.doing.is_some() => (v.doing.as_ref().map(|item| item.text.clone()).unwrap_or_default().into(), v.progress.clone().map(Into::into)),
            OrbState::Acting => (doing().unwrap_or_else(|| tr("voice_working")).into(), v.progress.clone().map(Into::into)),
            OrbState::Done => (done().unwrap_or_default().into(), None),
            OrbState::Unfulfilled => (tr_shared("live_voice_unfulfilled_title", &[]).into(), v.unfulfilled.as_ref().map(|item| item.text().to_owned().into())),
            OrbState::Muted => (tr("voice_orb_muted").into(), Some(tr("voice_orb_muted_hint").into())),
            OrbState::Paused => (tr_shared("codex_voice_paused", &[]).into(), None),
            OrbState::Error => (v.call_error.clone().or_else(|| v.error.clone()).unwrap_or_default().into(), None),
        }
    }

    fn orb_ask(&self, width: f32) -> Option<Ask> {
        let (id, action, dismiss) = self.voice.unfulfilled.as_ref()?.buttons();
        Some(Ask { id, stacked: stacks(action.as_deref(), &dismiss, width), action: action.map(Into::into), dismiss: dismiss.into() })
    }

    fn orb_look(&self, ask: Option<Ask>, cx: &App) -> Look {
        let facts = self.orb_facts();
        let state = orb_state(&facts);
        let (text, sub) = self.orb_words(state);
        let row = match &self.voice.unfulfilled {
            Some(item) => item.session().and_then(|session| self.orb_row(session, cx)).map(|row| (row, RowTone::Warning)),
            None => self.voice.doing.as_ref().and_then(|item| Some((self.orb_row(item.session.as_ref()?, cx)?, RowTone::of(item)))),
        };
        Look { state, text, sub, ask, muted: self.voice.muted, live: facts.live, row }
    }

    fn orb_level(&self, state: OrbState) -> f32 {
        match state { OrbState::Listening => self.voice.levels.0, OrbState::Speaking => self.voice.levels.1, _ => 0. }
    }

    /// A linha da sessão na lista ou nas abas, se está à vista. `server` vazio é a máquina da voz.
    fn orb_row(&self, session: &VoiceSession, cx: &App) -> Option<Bounds<Pixels>> {
        let key = if session.server.is_empty() { self.voice.server.clone().unwrap_or_else(|| self.active_key()) } else { self.voice_machine(&session.server, None, cx)? };
        let view = self.rows_viewport();
        popup::anchor_bounds(&crate::tour::anchors::session_row(&key, &session.name)).filter(|row| view.contains(&row.center()))
    }

    /// A luz sai da orbe para a linha da sessão; diz se ela saiu.
    fn light_row(&mut self, session: Option<VoiceSession>, tone: RowTone, cx: &mut Context<Self>) -> bool {
        if !chrome::motion_allowed(cx) { return false; }
        let Some(row) = session.and_then(|session| self.orb_row(&session, cx)) else { return false };
        let Some(stage) = self.voice.orb.stage.clone().filter(|_| self.voice.orb.place.is_some()) else { return false };
        stage.update(cx, |stage, cx| stage.shine(row, tone, cx));
        true
    }

    /// O retrato novo chegou: a ação que começou manda a luz até a linha dela, e o item que ainda não estava nele vira o
    /// "certo" por um instante.
    pub(super) fn orb_heard_state(&mut self, cx: &mut Context<Self>) {
        let doing = self.voice.doing.as_ref().map(|item| (item.id, item.session.clone(), RowTone::of(item)));
        if let Some((id, session, tone)) = doing && self.voice.orb.doing.replace(id) != Some(id) {
            self.voice.orb.light_left = self.light_row(session, tone, cx).then(Instant::now);
        }
        let newest = self.voice.done.iter().map(|item| item.id).max();
        if !fresh_done(&mut self.voice.orb.seen, newest) { return; }
        let flown = self.voice.orb.light_left.take().map(|left| left.elapsed());
        let session = self.voice.done.first().and_then(|item| item.session.clone());
        let lit = flown.is_none() && self.light_row(session, RowTone::Working, cx);
        let flash = Flash { at: Instant::now(), wait: light_before_done(flown, lit) };
        let (wait, span) = (flash.wait, flash.span());
        self.voice.orb.flash = Some(flash);
        cx.spawn(async move |this, cx| {
            // Um quadro quando a luz chega, outro quando o "certo" sai.
            for rest in [wait, span - wait] {
                if rest.is_zero() { continue; }
                cx.background_executor().timer(rest + Duration::from_millis(5)).await;
                if this.update(cx, |_, cx| if !motion::tick_root(cx) { cx.notify(); }).is_err() { return; }
            }
        }).detach();
    }

    /// O nível do microfone e da voz. A orbe só o guarda: enquanto anda, ela já se redesenha no relógio dela.
    pub(super) fn orb_heard_level(&mut self, cx: &mut Context<Self>) {
        if let Some(stage) = self.voice.orb.stage.clone() {
            let level = self.orb_level(orb_state(&self.orb_facts()));
            stage.update(cx, |stage, _| stage.level = level);
        }
        self.tell_voice_page(cx);
    }

    fn orb_rooms(&self) -> (Option<Bounds<Pixels>>, Option<Bounds<Pixels>>) {
        let at = |there: bool, place| popup::anchor_peek(room_id(Seat::Area(place))).filter(|_| there);
        (at(self.voice.orb.rooms.0, OrbPlace::Side), at(self.voice.orb.rooms.1, OrbPlace::List))
    }

    fn orb_dragging(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let (side, list) = self.orb_rooms();
        let near = nearest(at, side, list).or(match self.voice.orb.place { Some(Seat::Area(place)) => Some(place), _ => None });
        if self.voice.orb.drag == near { return; }
        self.voice.orb.drag = near;
        self.notify_areas(panes::AreaSet::NAV | panes::AreaSet::SIDE, cx);
    }

    fn drop_orb(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let (side, list) = self.orb_rooms();
        self.voice.orb.drag = None;
        if let Some(place) = nearest(at, side, list) { self.choose_orb_place(place, cx); }
        self.notify_areas(panes::AreaSet::NAV | panes::AreaSet::SIDE, cx);
        // Solta na página do Assistente, ela volta ao lugar do personagem: quem a leva é a raiz.
        cx.notify();
    }

    /// A escolha fica salva neste aparelho.
    fn choose_orb_place(&mut self, place: OrbPlace, cx: &mut Context<Self>) {
        let look = appearance::get();
        if look.voice_orb != place { self.apply_appearance(appearance::Appearance { voice_orb: place, ..look }, true, cx); }
    }

    pub(super) fn answer_unfulfilled(&mut self, id: u64, run: bool, cx: &mut Context<Self>) {
        if let Some(call) = &self.voice.call { call.resolve_unfulfilled(id, run); }
        cx.notify();
    }

    /// Conta à página do assistente próprio que está na tela em que pé está a conversa, só quando muda.
    fn tell_voice_page(&mut self, cx: &mut Context<Self>) {
        let Some(page) = self.own_page_listening(cx) else { self.voice.orb.told = None; return };
        let state = self.voice_alive().then(|| orb_state(&self.orb_facts()));
        let (name, text) = match state {
            Some(state) => {
                let (text, sub) = self.orb_words(state);
                // O aviso só se entende com o que não foi feito.
                let text = if state == OrbState::Unfulfilled { sub.unwrap_or(text) } else { text };
                (state.wire(), Some(text.to_string()))
            }
            None => match &self.voice.error { Some(error) => (OrbState::Error.wire(), Some(error.clone())), None => ("off", None) },
        };
        let level = state.map_or(0., |state| (self.orb_level(state).clamp(0., 1.) * 100.).round() / 100.);
        let ask = self.voice.unfulfilled.as_ref().filter(|_| state == Some(OrbState::Unfulfilled)).map(Unfulfilled::buttons);
        let asked = ask.as_ref().map(|(id, ..)| *id);
        if let Some(told) = &self.voice.orb.told && told.page == page && told.state == name && told.text == text && told.ask == asked
            && (told.level == level || told.at.elapsed() < PAGE_LEVEL_EVERY) { return; }
        let mut detail = json!({"type": "voice", "state": name, "text": text, "level": level});
        if let Some((_, action, dismiss)) = ask { (detail["action"], detail["dismiss"]) = (action.into(), dismiss.into()); }
        self.own_page_voice(&detail, cx);
        self.voice.orb.told = Some(Told { page, state: name, text, ask: asked, level, at: Instant::now() });
    }

    /// A página recarregou: o que ela sabia foi embora.
    pub(in crate::app) fn voice_page_forgot(&mut self, cx: &mut Context<Self>) { self.voice.orb.told = None; cx.notify(); }

    /// A página pediu: a conversa é a do app, e continua quando ela sai da tela.
    pub(in crate::app) fn voice_page_asked(&mut self, start: bool, cx: &mut Context<Self>) {
        match (start, self.voice.call.is_some()) {
            (true, false) if !self.voice.enabled => { self.voice.error = Some(tr("voice_gate_off")); cx.notify(); }
            (true, false) => self.start_voice(cx),
            (false, true) => self.stop_voice(cx),
            _ => {}
        }
    }

    /// Responde ao aviso que a página recebeu por último: outro que tenha chegado no meio não leva a resposta deste.
    pub(in crate::app) fn voice_page_answered(&mut self, run: bool, cx: &mut Context<Self>) {
        if let Some(id) = self.voice.orb.told.as_ref().and_then(|told| told.ask) { self.answer_unfulfilled(id, run, cx); }
    }

    /// Sem como ver o gesto da pessoa na página, o cartão da voz abre para ela clicar.
    pub(in crate::app) fn voice_page_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.voice.enabled && self.voice.call.is_none() { return self.voice_page_asked(true, cx); }
        if !self.voice.open { self.toggle_voice_panel(window, cx); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn room(x: f32, y: f32) -> Bounds<Pixels> { Bounds::new(point(px(x), px(y)), size(px(300.), px(ROOM))) }

    #[test]
    fn the_orb_uses_the_chosen_place_and_falls_back_to_the_other() {
        assert_eq!(orb_place(OrbPlace::Side, true, true), Some(OrbPlace::Side));
        assert_eq!(orb_place(OrbPlace::List, true, true), Some(OrbPlace::List));
        assert_eq!(orb_place(OrbPlace::Side, false, true), Some(OrbPlace::List), "painel fechado");
        assert_eq!(orb_place(OrbPlace::List, true, false), Some(OrbPlace::Side), "lista recolhida ou em abas");
        assert_eq!(orb_place(OrbPlace::Side, false, false), None, "fica a pílula");
    }

    #[test]
    fn in_the_character_seat_the_orb_shrinks_to_leave_room_for_the_words() {
        let at = |height: f32| Spot::seat(Seat::Board, Bounds::new(point(px(470.), px(212.)), size(px(340.), px(height))));
        assert_eq!(at(430.), Spot { x: 640., y: 212. + BOARD_RADIUS, r: BOARD_RADIUS });
        let low = at(330.);
        assert!(low.r < BOARD_RADIUS && low.y + low.r + BOARD_WORDS <= 212. + 330., "a fala e os botões continuam dentro do lugar");
        assert_eq!(at(120.).r, RADIUS, "nunca menor que nas áreas");
    }

    #[test]
    fn in_the_character_seat_the_orb_needs_room_for_the_buttons_too() {
        let board = Bounds::new(point(px(0.), px(100.)), size(px(1280.), px(600.)));
        let room = |y: f32| Bounds::new(point(px(470.), px(y)), size(px(340.), px(430.)));
        assert!(board_fits(room(212.), None, board));
        assert!(!board_fits(room(212.), None, Bounds::new(board.origin, size(px(640.), px(600.)))), "a folha Aparência cobre metade: fica a pílula");
        assert!(!board_fits(room(430.), None, board), "rolado: a orbe ainda cabe, os botões não");
        assert!(!board_fits(room(90.), None, board), "cortada em cima");
        let ask = Ask { id: 1, action: Some("Interromper agora".into()), dismiss: "Deixar trabalhando".into(), stacked: true };
        assert!(board_fits(room(330.), None, board) && !board_fits(room(330.), Some(&ask), board), "o aviso pede mais altura");
    }

    #[test]
    fn a_drop_in_the_middle_snaps_to_the_nearest_place() {
        let (side, list) = (room(980., 700.), room(0., 700.));
        assert_eq!(nearest(point(px(300.), px(400.)), Some(side), Some(list)), Some(OrbPlace::List));
        assert_eq!(nearest(point(px(900.), px(400.)), Some(side), Some(list)), Some(OrbPlace::Side));
        assert_eq!(nearest(point(px(900.), px(400.)), None, Some(list)), Some(OrbPlace::List));
        assert_eq!(nearest(point(px(0.), px(0.)), None, None), None);
    }

    #[test]
    fn the_buttons_of_the_warning_always_have_room() {
        let ask = |stacked| Ask { id: 1, action: Some("Fechar agora".into()), dismiss: "Deixar aberta".into(), stacked };
        assert!(stacks(Some("Interromper agora"), "Deixar trabalhando", 300.), "painel na largura comum");
        assert!(!stacks(Some("Fechar agora"), "Deixar aberta", 300.));
        assert!(!stacks(None, "Entendi", 200.), "um botão só");
        assert!(room_height(None) < room_height(Some(&ask(false))) && room_height(Some(&ask(false))) < room_height(Some(&ask(true))));
    }

    #[test]
    fn a_trip_starts_where_it_was_and_lands_on_the_place_even_if_it_moved() {
        let (from, to) = (Spot { x: 0., y: 0., r: 7. }, Spot::seat(Seat::Area(OrbPlace::Side), room(980., 700.)));
        assert_eq!(along(from, to, -150., 0.), from);
        let landed = along(from, to, -150., 1.);
        assert!((landed.x - to.x).abs() < 0.1 && (landed.y - to.y).abs() < 0.1 && landed.r == to.r);
        assert!((along(from, Spot { x: 400., ..to }, -150., 1.).x - 400.).abs() < 0.1);
        assert!(along(from, to, -150., 0.5).y < (from.y + to.y) / 2., "sobe no meio do caminho");
    }

    #[test]
    fn a_quick_action_still_waits_for_the_light_before_the_check() {
        let whole = Duration::from_secs_f32(LIGHT_LANDS);
        assert_eq!(light_before_done(Some(Duration::from_millis(100)), false), whole - Duration::from_millis(100));
        assert_eq!(light_before_done(Some(Duration::from_secs(9)), false), Duration::ZERO, "a luz já tinha chegado");
        assert_eq!(light_before_done(None, true), whole, "servidor antigo: a luz sai com o item feito");
        assert_eq!(light_before_done(None, false), Duration::ZERO, "sem linha à vista, só o certo");
    }

    #[test]
    fn only_the_words_still_being_spoken_are_quoted() {
        let line = |line, live| BackstageLine { line, at: None, live };
        assert_eq!(live_words(&[line(Backstage::You("fecha a\n sessão".into()), true)], false).as_deref(), Some("“fecha a sessão”"));
        assert_eq!(live_words(&[line(Backstage::You("fecha".into()), false)], false), None, "fala que já terminou");
        assert_eq!(live_words(&[line(Backstage::You("fecha".into()), true)], true), None, "não é a voz falando");
        assert_eq!(live_words(&[line(Backstage::Voice(" ".into()), true)], true), None);
    }
}
