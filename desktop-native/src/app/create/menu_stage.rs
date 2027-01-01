//! O palco dos menus de máquina, conta e onde o agente trabalha, com as peças da máquina principal (`main_machine/stage.rs`):
//! quadrados ligados por arcos, o que viaja entre eles e o brilho do alto. Tudo é conta do tempo desde a abertura do menu
//! e desde a última escolha; o que foi escolhido é do `NewSession`, aqui só se desenha.
use super::*;
use crate::app::main_machine::{arch, slots, stage::{self, Clock, Spot, Stroke, mix}};
use crate::motion::{self, MAIN_MACHINE_GLIDE as GLIDE, MAIN_MACHINE_SHOW as SHOW, Spec};
use std::f32::consts::PI;

pub(in crate::app) const WIDTH: f32 = 430.;
pub(in crate::app) const RADIUS: f32 = 16.;
/// A largura por dentro da borda.
const INNER: f32 = WIDTH - 2.;
const PAD: f32 = 12.;
/// As faixas do alto: o palco, a altura dos quadrados nele, e o título com a frase.
const STAGE: f32 = 118.;
const FLOOR: f32 = 58.;
const HEAD: f32 = 52.;
const TILE: f32 = 50.;
/// Quanto o palco ainda se mexe sozinho depois do último toque, em segundos; sem palco, só o bastante para as trocas.
const LIVELY: f32 = 12.;
const SETTLE: f32 = 1.5;
/// A escolha que fecha o menu anda mais depressa que o desenho original, para o menu não segurar a pessoa.
const QUICK: f32 = 1.9;
const LONG_AGO: f32 = -1000.;
/// Quanto o menu fica à vista depois da escolha, em ms: o bastante para o desenho dela terminar.
pub(super) const MACHINE_HOLD: u64 = 700;
pub(super) const ACCOUNT_HOLD: u64 = 550;
pub(super) const PLACE_HOLD: u64 = 950;
pub(super) const FOLDER_HOLD: u64 = 700;
pub(super) const BARE_HOLD: u64 = 300;

/// Onde o agente trabalha, como chave do palco; qualquer outra chave é o caminho de uma cópia que já existe.
pub(super) const HERE: &str = "here";
pub(super) const NEW: &str = "new";

/// O que o menu mostra: o começo dele ou uma das páginas internas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Page { #[default] Menu, Base, Existing, Git }

/// Um texto trocando no lugar.
struct Swap { old: String, text: String, at: f32 }

/// O relógio do menu aberto e a última escolha nele.
pub(super) struct MenuMotion {
    opened: Instant,
    menu: Option<Menu>,
    /// A escolhida de quando o menu abriu: a máquina dela não muda de lado enquanto a escolha anda.
    lead: String,
    from: String,
    to: Option<String>,
    at: f32,
    /// A branch de partida escrita no arco.
    tag: Swap,
    page: Page,
    page_at: f32,
    touched: f32,
    ambient: f32,
    frame_at: f32,
    /// A altura do conteúdo no último desenho, e de onde para onde a do menu está indo, desde quando.
    height: Rc<Cell<f32>>,
    grow: (f32, f32, f32),
    pub(super) staged: bool,
    /// O menu de máquina traz também onde o agente trabalha. Decidido ao abrir: a troca de máquina esvazia a pasta, e o menu
    /// não muda de forma no meio dela.
    pub(super) shared: Option<bool>,
    closing: Option<Task<()>>,
    walk: Walk,
    /// A largura do palco: a do menu, menos na miniatura da novidade.
    width: f32,
}

impl Default for MenuMotion {
    fn default() -> Self {
        Self { opened: Instant::now(), menu: None, lead: String::new(), from: String::new(), to: None, at: LONG_AGO,
            tag: Swap { old: String::new(), text: String::new(), at: LONG_AGO }, page: Page::Menu, page_at: LONG_AGO, touched: 0., ambient: 0., frame_at: 0.,
            height: Rc::default(), grow: (0., 0., LONG_AGO), staged: false, shared: None, closing: None, walk: Walk::default(), width: INNER }
    }
}

impl MenuMotion {
    pub(super) fn open(menu: Menu) -> Self { Self { menu: Some(menu), ..Default::default() } }

    /// Quem voltou a mexer no menu não quer mais que ele se feche com a escolha anterior.
    pub(super) fn stay(&mut self) { (self.closing, self.walk.landing) = (None, None); }

    pub(super) fn shows(&self, menu: Menu) -> bool { self.menu == Some(menu) }

    pub(super) fn clock(&self, cx: &App) -> Clock {
        Clock { now: self.opened.elapsed().as_secs_f32(), still: !chrome::motion_allowed(cx) }
    }

    /// O que está escolhido, a branch de partida e a página deste quadro: o que mudou desde o anterior começa a andar agora.
    pub(super) fn follow(&mut self, key: &str, tag: String, page: Page, clock: Clock) {
        let now = clock.now;
        // Vazia: a lista ainda não chegou, e o que vier não é troca.
        if !key.is_empty() {
            match &mut self.to {
                None => { (self.lead, self.from) = (key.to_owned(), key.to_owned()); self.to = Some(key.to_owned()); }
                Some(to) if to.as_str() != key => {
                    self.from = std::mem::replace(to, key.to_owned());
                    (self.at, self.touched) = (now, now);
                }
                _ => {}
            }
        }
        if self.tag.text != tag {
            let at = if self.tag.text.is_empty() { LONG_AGO } else { now };
            self.tag = Swap { old: std::mem::take(&mut self.tag.text), text: tag, at };
        }
        if self.page != page { (self.page, self.page_at, self.touched) = (page, now, now); }
        if self.active(clock) { self.ambient += (now - self.frame_at).clamp(0., 0.1); }
        self.frame_at = now;
    }

    /// Ainda há o que andar: o palco, as trocas ou a última barra de conta enchendo, que existe também sem palco.
    fn active(&self, clock: Clock) -> bool {
        !clock.still && (clock.now < self.touched + (if self.staged { LIVELY } else { SETTLE }) || self.filled(SEATS, clock) < 0.999)
    }

    fn chosen(&self, key: &str) -> bool { self.to.as_deref() == Some(key) }

    /// A escolha saiu de um lado para outro, e não só abriu assim.
    fn moved(&self) -> bool { self.to.as_ref().is_some_and(|to| *to != self.from) }

    fn quick(&self, clock: Clock) -> Clock { Clock { now: self.at + (clock.now - self.at) * QUICK, ..clock } }

    /// Quanto `key` está escolhida: a de agora acende em `arrive`, a de antes apaga em `leave`.
    fn lit(&self, key: &str, clock: Clock, arrive: Spec, leave: Spec) -> f32 {
        if self.chosen(key) { clock.run(self.at, arrive) } else if self.from == key { 1. - clock.run(self.at, leave) } else { 0. }
    }

    /// O destaque do cartão e a mola do visto dele.
    pub(super) fn mark(&self, key: &str, clock: Clock) -> (f32, f32) {
        let on = self.lit(key, clock, SHOW.lasting(300).after(100), SHOW.lasting(300).after(100));
        (on, if self.chosen(key) { clock.spring(self.at + 0.1, 0.4) } else { on })
    }

    /// A frase que está saindo e quanto da nova já entrou; `None` parada.
    pub(super) fn crossing(&self, clock: Clock) -> Option<(&str, f32)> {
        let t = clock.run(self.at, SHOW.lasting(400).after(150));
        (self.moved() && t < 1.).then_some((self.from.as_str(), t))
    }

    /// A parte do anel (e da barrinha) da conta `order` já preenchida.
    pub(super) fn filled(&self, order: usize, clock: Clock) -> f32 { clock.run(0.5 + order.min(SEATS) as f32 * 0.1, GLIDE.lasting(1100)) }

    /// A altura do menu neste quadro: a medida anterior, indo até a nova.
    fn grown(&mut self, clock: Clock) -> Option<f32> {
        let natural = self.height.get();
        if natural <= 0. { return None; }
        let (from, to, at) = self.grow;
        if clock.still || to <= 0. { self.grow = (natural, natural, LONG_AGO); return Some(natural); }
        let here = mix(from, to, clock.run(at, GLIDE.lasting(360)));
        if (natural - to).abs() > 0.5 { (self.grow, self.touched) = ((here, natural, clock.now), clock.now); }
        Some(here)
    }

    /// O menu inteiro: o brilho no alto, parado, e o conteúdo, que rola quando não cabe. `live`: aberto, não saindo.
    pub(super) fn sheet(&mut self, id: &'static str, room: Pixels, clock: Clock, live: bool, body: Div) -> AnyElement {
        let height = self.grown(clock);
        let turned = clock.run(self.page_at, SHOW.lasting(420));
        let (side, glow) = if self.page == Page::Menu { (-1., turned) } else { (1., 1. - turned) };
        let accent = theme::accent();
        let light = |top: f32, height: f32, from: f32, to: f32| div().absolute().left_0().right_0().top(px(top)).h(px(height)).opacity(glow)
            .bg(linear_gradient(180., linear_color_stop(accent.opacity(from), 0.), linear_color_stop(accent.opacity(to), 1.)));
        let measured = self.height.clone();
        let measure = canvas(move |bounds, window, cx| {
            let height = f32::from(bounds.size.height);
            if (measured.get() - height).abs() > 0.5 { measured.set(height); motion::request_frame(window, cx); }
        }, |_, _, _, _| {}).absolute().inset_0();
        let running = live && self.active(clock);
        // Pedido daqui, e não de quem monta o menu: a janela só existe no desenho.
        let frames = canvas(move |_, window, cx| if running { motion::request_frame(window, cx); }, |_, _, _, _| {}).absolute().size_0();
        div().relative().w_full().overflow_hidden().rounded(px(RADIUS - 1.))
            .when(glow > 0.01, |el| el.child(light(0., 112., 0.20, 0.13).rounded_t(px(RADIUS - 1.))).child(light(112., 138., 0.13, 0.)))
            .child(div().id(id).w_full().max_h(room).when_some(height, |el, height| el.h(px(height))).overflow_y_scroll()
                .child(body.relative().left(px((1. - turned) * 26. * side)).opacity(turned).child(measure)))
            .child(frames)
            .into_any_element()
    }
}

impl NewSession {
    /// A escolha já vale; o menu só espera o desenho dela. Escolher outra recomeça a espera, e fechar por fora a encerra.
    pub(super) fn settle_menu(&mut self, changed: bool, hold: u64, cx: &mut Context<Self>) {
        let menu = self.menu.get();
        if !changed || !chrome::motion_allowed(cx) { self.menu.set(None); cx.notify(); return; }
        let hold = Duration::from_millis(if self.motion.staged { hold } else { BARE_HOLD });
        self.motion.closing = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(hold).await;
            let _ = this.update(cx, |this, cx| if this.menu.get() == menu { this.menu.set(None); cx.notify(); });
        }));
        cx.notify();
    }
}

/// O palco cabe sem empurrar os cartões para fora: em janela baixa é ele que sai.
pub(super) fn fits(room: Pixels, cards: f32) -> bool { room >= px(STAGE + HEAD + cards + 20.) }

// ---- Os palcos ----

fn floor() -> Div { floor_of(INNER) }

fn floor_of(width: f32) -> Div { div().relative().flex_shrink_0().mx(px(-PAD)).w(px(width)).h(px(STAGE)) }

/// O nome embaixo de um quadrado.
fn caption(at: Spot, width: f32, text: String, shown: f32) -> Div {
    div().absolute().left(px(at.0 - width / 2.)).top(px(at.1 + 31.)).w(px(width)).opacity(shown).truncate().text_center().text_size(px(12.))
        .font_weight(FontWeight::MEDIUM).text_color(theme::body_text()).child(text)
}

fn ink(lit: f32, idle: Hsla) -> Hsla { if lit > 0.5 { theme::on_accent() } else { idle } }

pub(super) struct Spotted { pub key: String, pub name: String, pub icon: IconName, pub off: bool }

/// A conversa com a máquina de agora de um lado e as outras do outro; a escolhida recebe a conversa.
pub(super) fn machines(motion: &MenuMotion, list: &[Spotted], clock: Clock) -> Div {
    if list.is_empty() { return floor(); }
    let lead = list.iter().position(|machine| machine.key == motion.lead).unwrap_or(0);
    let row = slots(list.len() + 1);
    let spot = |slot: usize| (row[slot] * INNER, FLOOR);
    let slot = |index: usize| if index == lead { 0 } else { 2 + index - usize::from(index > lead) };
    let room = (row[1] - row[0]) * INNER;
    let side = TILE.min((room - 14.).max(22.));
    let scale = side / TILE;
    let (chat, quick, moved) = (spot(1), motion.quick(clock), motion.moved());
    let path = |index: usize| arch(chat, spot(slot(index)), side / 2., room);
    let enter = |order: usize| clock.run(0.2 + order as f32 * 0.08, SHOW.lasting(500));
    let drawn = clock.run(0.4, GLIDE.lasting(500));

    let mut strokes = Vec::new();
    for (index, machine) in list.iter().enumerate() {
        let on = motion.lit(&machine.key, quick, GLIDE.lasting(550).after(150), GLIDE.lasting(550).after(150));
        let path = path(index);
        strokes.push(Stroke { parts: stage::dotted(&path, motion.ambient * 14.), width: 1.7, color: theme::accent_text().opacity(0.55 * (1. - on) * drawn) });
        strokes.push(Stroke { parts: stage::solid(&path, drawn * on), width: 2.7, color: theme::accent() });
    }
    let mut pieces = Vec::new();
    for (index, machine) in list.iter().enumerate() {
        let lit = motion.lit(&machine.key, quick, SHOW.lasting(350).after(900), SHOW.lasting(300).after(100));
        let gone = if moved && motion.from == machine.key { 1. - lit } else { 0. };
        let float = if clock.still { 0. } else { (motion.ambient * 1.8 + index as f32 * 1.4).sin() * 1.6 * (1. - lit) };
        let landed = if moved && motion.chosen(&machine.key) { quick.bump(motion.at + 0.97, 0.34) } else { 0. };
        let shown = enter(if index == lead { 1 } else { 2 + index }) * (1. - 0.3 * gone) * if machine.off { 0.62 } else { 1. };
        let (x, y) = spot(slot(index));
        pieces.push(stage::plate((x, y + float), side * (1. + 0.1 * landed), shown, lit, 0., chrome::small_icon(machine.icon, 23. * scale, ink(lit, theme::text()))));
        pieces.push(caption((x, y + float), room - 6., machine.name.clone(), shown));
    }
    let left = if moved { quick.bump(motion.at + 0.3, 0.26) } else { 0. };
    pieces.push(stage::plate(chat, side * (1. - 0.05 * left), enter(0), 0., 0., chrome::small_icon(IconName::MessageSquare, 23. * scale, theme::text())));
    pieces.push(caption(chat, room - 6., tr_shared("new_chat_machine_node", &[]), enter(0)));
    let parcel = list.iter().position(|machine| moved && motion.chosen(&machine.key))
        .and_then(|index| stage::flight(quick, motion.at + 0.35, false, &path(index)))
        .map(|(at, shown, scale)| stage::carrier(at, scale, shown, chrome::small_icon(IconName::MessageSquare, 15. * scale, theme::raised())));
    floor().child(stage::drawing(Vec::new(), strokes)).children(pieces).children(parcel)
}

/// O desenho da conta: o ícone e a cor da etiqueta ou, sem ela, o logo do agente.
#[derive(Clone)]
pub(super) struct Mark { pub icon: Option<IconName>, pub provider: &'static str, pub color: Hsla }

impl Mark {
    fn draw(&self, size: f32, color: Hsla) -> AnyElement {
        match self.icon {
            Some(icon) => chrome::small_icon(icon, size, color).into_any_element(),
            None => super::super::tags::provider_mark(self.provider, size, color),
        }
    }
}

pub(super) struct Gauge { pub key: String, pub pct: Option<f32>, pub warn: bool, pub mark: Mark }

/// A cor do uso: folga ou perto do limite.
pub(super) fn usage_color(warn: bool) -> Hsla { if warn { theme::warning() } else { theme::success() } }

/// Quantas contas cabem lado a lado; passando disso, a última vaga conta as que faltam.
const SEATS: usize = 8;

/// As contas à vista no palco, com a escolhida sempre entre elas.
fn on_stage(count: usize, chosen: Option<usize>) -> Vec<usize> {
    if count <= SEATS { return (0..count).collect(); }
    let mut seen: Vec<usize> = (0..SEATS - 1).collect();
    if let Some(chosen) = chosen.filter(|chosen| *chosen >= SEATS - 1) { seen[SEATS - 2] = chosen; }
    seen
}

/// Onde a vaga `order` de `count` fica, e quanto os anéis encolhem para não se tocarem.
fn seat(order: usize, count: usize) -> (f32, f32) {
    let gaps = count.saturating_sub(1).max(1) as f32;
    let gap = 0.23_f32.min(0.8 / gaps) * INNER;
    (INNER / 2. + (order as f32 - count.saturating_sub(1) as f32 / 2.) * gap, ((gap - 8.) / 64.).min(1.))
}

/// Um quadrado por conta, com o anel do uso da semana enchendo ao abrir.
pub(super) fn accounts(motion: &MenuMotion, list: &[Gauge], clock: Clock) -> Div {
    let seen = on_stage(list.len(), list.iter().position(|gauge| motion.chosen(&gauge.key)));
    let extra = list.len() - seen.len();
    let count = seen.len() + usize::from(extra > 0);
    let (mut strokes, mut pieces) = (Vec::new(), Vec::new());
    for (order, gauge) in seen.iter().map(|index| &list[*index]).enumerate() {
        let (x, fit) = seat(order, count);
        let enter = clock.run(0.25 + order as f32 * 0.09, SHOW.lasting(500));
        let on = motion.lit(&gauge.key, clock, SHOW.lasting(350).after(100), SHOW.lasting(350).after(100));
        let landed = if motion.moved() && motion.chosen(&gauge.key) { clock.bump(motion.at + 0.19, 0.34) } else { 0. };
        let scale = fit * (1. + 0.08 * on) * (1. + 0.07 * landed);
        let at = (x, FLOOR - 2. + (1. - enter) * 10.);
        let shown = enter * if gauge.pct.is_some() { 1. } else { 0.65 };
        let ring = outline(at, 60. * scale, 20. * scale);
        let total = length(&ring);
        let track = theme::text().opacity(0.16 * shown);
        match gauge.pct {
            Some(pct) => {
                let filled = motion.filled(order, clock);
                strokes.push(Stroke { parts: vec![stretch(&ring, 0., total)], width: 3. * scale, color: track });
                let part = total * (pct / 100.).clamp(0., 1.) * filled;
                if part > 0.5 { strokes.push(Stroke { parts: vec![stretch(&ring, 0., part)], width: 3.4 * scale, color: usage_color(gauge.warn).opacity(enter) }); }
                pieces.push(caption(at, 64. * scale, format!("{}%", (pct * filled).round()), shown));
            }
            None => {
                let step = total / (total / 10.).floor().max(1.);
                let parts = (0..(total / step).round() as usize).map(|dash| stretch(&ring, dash as f32 * step, dash as f32 * step + 3.)).collect();
                strokes.push(Stroke { parts, width: 3. * scale, color: track });
                pieces.push(caption(at, 64. * scale, "—".into(), shown));
            }
        }
        pieces.push(stage::plate(at, 46. * scale, shown, on, 0., gauge.mark.draw(19.5 * scale, ink(on, gauge.mark.color))));
    }
    let more = (extra > 0).then(|| {
        let (x, _) = seat(count - 1, count);
        div().absolute().left(px(x - 24.)).top(px(FLOOR - 11.)).w(px(48.)).text_center().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::muted()).child(format!("+{extra}"))
    });
    floor().child(stage::drawing(Vec::new(), strokes)).children(pieces).children(more)
}

/// O contorno arredondado em volta de `center`, do alto à esquerda no sentido do relógio.
fn outline(center: Spot, side: f32, radius: f32) -> Vec<Spot> {
    let inner = side / 2. - radius;
    let mut points = vec![(center.0 - inner, center.1 - side / 2.)];
    for (x, y, start) in [(inner, -inner, -90.), (inner, inner, 0.), (-inner, inner, 90.), (-inner, -inner, 180.)] {
        points.extend(stage::arc((center.0 + x, center.1 + y), radius, start, 90.));
    }
    points
}

fn length(points: &[Spot]) -> f32 { points.windows(2).map(|pair| (pair[1].0 - pair[0].0).hypot(pair[1].1 - pair[0].1)).sum() }

/// O trecho de `points` entre dois comprimentos.
fn stretch(points: &[Spot], from: f32, to: f32) -> Vec<Spot> {
    let (mut part, mut walked) = (Vec::new(), 0.);
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let span = (b.0 - a.0).hypot(b.1 - a.1);
        let (start, end) = ((from - walked).max(0.), (to - walked).min(span));
        if start < end {
            let at = |far: f32| (mix(a.0, b.0, far / span), mix(a.1, b.1, far / span));
            if part.is_empty() { part.push(at(start)); }
            part.push(at(end));
        }
        walked += span;
    }
    part
}

/// A sua pasta e, com uma cópia escolhida, a cópia ao lado, para onde o agente vai. `name` diz o que se lê embaixo da cópia.
pub(super) fn places(motion: &MenuMotion, provider: &'static str, name: impl Fn(&str) -> String, clock: Clock) -> Div {
    let width = motion.width;
    let Some(to) = motion.to.as_deref() else { return floor_of(width) };
    let (from, at) = (motion.from.as_str(), motion.at);
    // No menu os nomes têm folga; na miniatura param antes do vizinho.
    let named = |most: f32| most.min(0.46 * width - 6.);
    let away = |key: &str| if key == HERE { 0. } else { 1. };
    let (was, is) = (away(from), away(to));
    let (going, back) = (is > was, was > is);
    // Só a cópia nova fica com o menu aberto; as outras escolhas o fecham.
    let clock_of = if to == NEW { clock } else { motion.quick(clock) };
    let entered = clock.run(0.25, SHOW.lasting(500));
    let apart = mix(was, is, clock_of.run(at, GLIDE.lasting(600).after(150)));
    let (left, right) = (mix(0.5, 0.27, apart) * width, 0.73 * width);
    let path = arch((left, FLOOR), (right, FLOOR), TILE / 2., width);
    let line = clock.run(0.3, GLIDE.lasting(500)) * if going { clock_of.run(at, GLIDE.lasting(500).after(500)) }
        else if back { 1. - clock_of.run(at, SHOW.lasting(250)) } else { is };

    // Quanto do caminho até a cópia o agente já fez.
    let leg = |after: f32| if clock.still { 1. } else { ((clock_of.now - at - after) / 0.75).clamp(0., 1.) };
    let way = if going { leg(0.8) } else if back { 1. - leg(0.1) } else { is };
    let far = if back { 1. - GLIDE.ease(1. - way) } else { GLIDE.ease(way) };
    let (here_lit, copy_lit) = if back { (((0.2 - way) * 5.).clamp(0., 1.), (way * 3. - 2.).clamp(0., 1.)) }
        else { ((1. - way * 3.).clamp(0., 1.), ((way - 0.8) * 5.).clamp(0., 1.)) };
    let born = if going { clock_of.spring(at + 0.4, 0.7) } else if back { 1. - clock_of.run(at, SHOW.lasting(250).after(100)) } else { is };
    let landed = if going { clock_of.bump(at + 1.45, 0.34) } else if motion.moved() && !back { clock_of.bump(at + 0.1, 0.34) } else { 0. };
    let left_behind = if going { clock_of.bump(at + 0.75, 0.26) } else { 0. };

    let here_shown = entered * (1. - 0.25 * way);
    let mut pieces = vec![
        stage::plate((left, FLOOR), TILE * (1. - 0.05 * left_behind), here_shown, here_lit, 0., chrome::small_icon(IconName::Folder, 23., ink(here_lit, theme::text()))),
        caption((left, FLOOR), named(150.), tr_shared("new_chat_where_node_folder", &[]), here_shown),
    ];
    let copy_shown = entered * (born * 2.).clamp(0., 1.);
    if copy_shown > 0.01 {
        let size = (0.6 + 0.4 * born) * (1. + 0.09 * landed);
        pieces.push(stage::plate((right, FLOOR), TILE * size, copy_shown, copy_lit, 0., chrome::small_icon(IconName::Copy, 23. * size, ink(copy_lit, theme::text()))));
        // De uma cópia a outra só o nome troca; indo embora, fica o da que sai.
        let renamed = if motion.moved() && !going && !back { clock_of.run(at, SHOW.lasting(300).after(100)) } else { 1. };
        if renamed < 1. { pieces.push(caption((right, FLOOR), named(170.), name(from), copy_shown * (1. - renamed))); }
        pieces.push(caption((right, FLOOR), named(170.), name(if back { from } else { to }), copy_shown * renamed));
    }
    let tagged = entered * if to != NEW { 0. } else if going { clock_of.run(at, SHOW.lasting(300).after(1450)) } else { clock.run(at, SHOW.lasting(300).after(300)) };
    if tagged > 0.01 {
        let middle = stage::on_curve(&path, 0.5).0;
        let swap = clock.run(motion.tag.at, SHOW.lasting(350));
        let pill = |text: &str, shown: f32| div().absolute().left(px(middle - 66.)).top(px(FLOOR + 5.)).w(px(132.)).flex().justify_center().opacity(shown)
            .child(div().max_w_full().rounded_full().bg(theme::raised()).child(div().px(px(9.)).py(px(2.)).rounded_full().bg(theme::accent().opacity(0.14)).truncate().text_size(px(11.5)).line_height(px(16.))
                .font_weight(FontWeight::SEMIBOLD).text_color(theme::accent_text()).child(text.to_owned())));
        if swap < 0.5 && !motion.tag.old.is_empty() { pieces.push(pill(&motion.tag.old, tagged * (1. - swap * 2.))); }
        else if !motion.tag.text.is_empty() { pieces.push(pill(&motion.tag.text, tagged * if motion.tag.old.is_empty() { 1. } else { swap * 2. - 1. })); }
    }
    let over = on_the_way(&path, left, right, far);
    let hover = if clock.still { 0. } else { (motion.ambient * 2.2).sin() * 1.5 * (1. - (PI * far).sin()) };
    let arrived = clock.spring(0.55, 0.45);
    let (color, _) = theme::provider(provider);
    let agent = (arrived > 0.01).then(|| stage::carrier((over.0, over.1 + hover), arrived, 1., super::super::tags::provider_mark(provider, 17. * arrived, color)));
    let strokes = vec![Stroke { parts: stage::solid(&path, line), width: 2.7, color: theme::accent() }];
    floor_of(width).child(stage::drawing(Vec::new(), strokes)).children(pieces).children(agent)
}

/// O agente na quina de um quadrado, ou passando por cima do arco até a do outro.
fn on_the_way(path: &stage::Curve, left: f32, right: f32, far: f32) -> Spot {
    let swing = (PI * far).sin();
    (mix(left + 21., right + 21., far), mix(FLOOR - 25., stage::on_curve(path, far).1 - 8., swing) - 10. * swing)
}

// ---- O caminho até a pasta ----

/// Quantos quadrados o caminho mostra, contando a máquina.
const STOPS: usize = 4;
/// A chave do quadrado que fica no lugar dos níveis do meio.
const MIDDLE: &str = "…";

/// Uma parada do caminho: a máquina (sem `path`), a raiz ou uma pasta dentro dela.
#[derive(Clone)]
pub(super) struct Stop { pub key: String, pub path: Option<String>, pub name: String, pub icon: IconName }

/// As paradas que cabem. No caminho fundo, os níveis entre a raiz e a pasta aberta viram um quadrado só, que leva ao último deles.
pub(super) fn short_trail(stops: Vec<Stop>) -> Vec<Stop> {
    if stops.len() <= STOPS { return stops; }
    let last = stops.len() - 1;
    stops.into_iter().enumerate().filter_map(|(index, stop)| match index {
        0 | 1 => Some(stop),
        index if index == last => Some(stop),
        index if index + 1 == last => Some(Stop { key: MIDDLE.to_owned(), name: String::new(), icon: IconName::Ellipsis, ..stop }),
        _ => None,
    }).collect()
}

/// Onde a parada `index` de `count` fica na largura, de 0 a 1.
fn stop_at(index: usize, count: usize) -> f32 {
    match count { 0 | 1 => 0.5, 2 => [0.3, 0.7][index], 3 => [0.2, 0.5, 0.8][index], _ => [0.125, 0.37, 0.61, 0.838][index.min(STOPS - 1)] }
}

/// A largura de um nome embaixo do quadrado: não encosta no vizinho nem passa da borda.
fn stop_room(count: usize) -> f32 {
    let at = |index: usize| stop_at(index, count) * INNER;
    let gap = (1..count).map(|index| at(index) - at(index - 1)).fold(f32::MAX, f32::min);
    gap.min(2. * at(0)).min(2. * (INNER - at(count.saturating_sub(1)))) - 8.
}

/// O caminho no palco e o que a última andança mudou nele.
struct Walk {
    stops: Vec<Stop>,
    /// As paradas de antes, com o lugar de cada uma na hora da mudança.
    from: Vec<(Stop, f32)>,
    depth: usize,
    at: f32,
    pace: f32,
    forward: bool,
    slide_at: f32,
    searching: bool,
    search_at: f32,
    /// A pasta recém-escolhida, mostrada no fim do caminho enquanto o menu fecha, e a pasta aberta na hora da escolha.
    landing: Option<(String, String)>,
    land_at: f32,
}

impl Default for Walk {
    fn default() -> Self {
        Self { stops: Vec::new(), from: Vec::new(), depth: 0, at: LONG_AGO, pace: 1., forward: true, slide_at: LONG_AGO, searching: false, search_at: LONG_AGO,
            landing: None, land_at: LONG_AGO }
    }
}

impl Walk {
    fn paced(&self, clock: Clock) -> Clock { Clock { now: self.at + (clock.now - self.at) * self.pace, ..clock } }

    fn before(&self, key: &str) -> Option<usize> { self.from.iter().position(|(stop, _)| stop.key == key) }

    fn place(&self, index: usize, clock: Clock) -> f32 {
        let to = stop_at(index, self.stops.len());
        self.before(&self.stops[index].key).map_or(to, |old| mix(self.from[old].1, to, self.paced(clock).run(self.at, GLIDE.lasting(700))))
    }
}

/// O que o palco empresta à lista de pastas neste quadro: de que lado ela entra, quanto já se vê, quanto as raízes apagaram e quanto
/// a linha recém-escolhida acendeu.
#[derive(Clone, Copy)]
pub(in crate::app) struct ListMotion { pub shift: f32, pub rise: f32, pub shown: f32, pub dimmed: f32, pub landed: f32 }

impl MenuMotion {
    /// A pasta foi escolhida com `dir` aberta: o caminho vai até ela.
    pub(super) fn land(&mut self, path: &str, dir: &str) {
        let now = self.opened.elapsed().as_secs_f32();
        (self.walk.landing, self.walk.land_at, self.touched) = (Some((path.to_owned(), dir.to_owned())), now, now);
    }

    pub(super) fn landing(&self) -> Option<&str> { self.walk.landing.as_ref().map(|(path, _)| path.as_str()) }

    /// Depois da escolha a pessoa abriu outra pasta: ela ainda está procurando.
    pub(super) fn astray(&self, dir: &str) -> bool { self.walk.landing.as_ref().is_some_and(|(_, chosen_in)| chosen_in != dir) }

    pub(super) fn stops(&self) -> &[Stop] { &self.walk.stops }

    /// O caminho deste quadro. `depth`: quantos níveis ele tem, também os que não aparecem.
    pub(super) fn walk(&mut self, stops: Vec<Stop>, depth: usize, searching: bool, clock: Clock) {
        let (now, first) = (clock.now, self.walk.stops.is_empty());
        if self.walk.searching != searching {
            self.walk.searching = searching;
            if !first { (self.walk.search_at, self.touched) = (now, now); }
        }
        let same = self.walk.stops.iter().map(|stop| &stop.key).eq(stops.iter().map(|stop| &stop.key)) && self.walk.depth == depth;
        if !same && !first {
            self.walk.from = (0..self.walk.stops.len()).map(|index| (self.walk.stops[index].clone(), self.walk.place(index, clock))).collect();
            (self.walk.forward, self.walk.at, self.touched) = (depth >= self.walk.depth, now, now);
            self.walk.pace = if self.walk.landing.is_some() { QUICK } else { 1. };
            // Escolher não troca a lista: só o caminho anda.
            if self.walk.landing.is_none() { self.walk.slide_at = now; }
        }
        (self.walk.stops, self.walk.depth) = (stops, depth);
        if first { self.walk.from = self.walk.stops.iter().enumerate().map(|(index, stop)| (stop.clone(), stop_at(index, self.walk.stops.len()))).collect(); }
    }

    pub(super) fn list(&self, clock: Clock) -> ListMotion {
        let (slid, swapped) = (clock.run(self.walk.slide_at, SHOW.lasting(450)), clock.run(self.walk.search_at, SHOW.lasting(350)));
        ListMotion { shift: (1. - slid) * if self.walk.forward { INNER } else { -INNER }, rise: (1. - swapped) * 10., shown: slid.min(swapped),
            dimmed: if self.walk.searching { swapped } else { 1. - swapped }, landed: clock.run(self.walk.land_at, SHOW.lasting(300)) }
    }
}

/// O lugar de toque da parada `index`: o quadrado e o nome dela.
pub(super) fn stop_seat(index: usize, count: usize) -> Div {
    let width = stop_room(count).min(96.);
    div().absolute().left(px(stop_at(index, count) * INNER - width / 2.)).top(px(FLOOR - 30.)).w(px(width)).h(px(82.)).rounded(px(14.))
}

/// A máquina, a raiz e as pastas até a aberta, que é a acesa. Abrir acrescenta um quadrado e os outros se reacomodam; voltar tira.
pub(super) fn trail(motion: &MenuMotion, clock: Clock) -> Div {
    let walk = &motion.walk;
    let (count, quick, at) = (walk.stops.len(), walk.paced(clock), walk.at);
    if count == 0 { return floor(); }
    let moving = quick.run(at, GLIDE.lasting(700)) < 0.999;
    let width = if moving { stop_room(count).min(stop_room(walk.from.len())) } else { stop_room(count) };
    let enter = |index: usize| clock.run(0.2 + index as f32 * 0.1, SHOW.lasting(500));
    let opened = clock.run(0.65, SHOW.lasting(350));
    let led = walk.from.last().map(|(stop, _)| stop.key.as_str());
    let spots: Vec<f32> = (0..count).map(|index| walk.place(index, clock) * INNER).collect();
    let line = |from: f32, to: f32, part: f32, shown: f32| Stroke { parts: stage::solid(&arch((from, FLOOR), (to, FLOOR), TILE / 2., INNER), part), width: 2.7,
        color: theme::accent().opacity(shown) };

    let (mut strokes, mut pieces) = (Vec::new(), Vec::new());
    // O que saiu do caminho apaga onde estava.
    let leaving = 1. - quick.run(at, SHOW.lasting(250));
    if leaving > 0.01 {
        let stays = |key: &str| walk.stops.iter().position(|stop| stop.key == key);
        for pair in walk.from.windows(2) {
            let joined = matches!((stays(&pair[0].0.key), stays(&pair[1].0.key)), (Some(a), Some(b)) if b == a + 1);
            if !joined { strokes.push(line(pair[0].1 * INNER, pair[1].1 * INNER, 1., leaving)); }
        }
        for (stop, x) in walk.from.iter().filter(|(stop, _)| stays(&stop.key).is_none()) {
            let (spot, size) = ((x * INNER, FLOOR), 0.6 + 0.4 * leaving);
            let lit = if led == Some(stop.key.as_str()) { leaving } else { 0. };
            pieces.push(stage::plate(spot, TILE * size, leaving, lit, 0., chrome::small_icon(stop.icon, 23. * size, ink(lit, theme::text()))));
            pieces.push(caption(spot, width, stop.name.clone(), leaving));
        }
    }
    for (index, stop) in walk.stops.iter().enumerate() {
        let known = walk.before(&stop.key);
        if index > 0 {
            let joined = known.is_some_and(|known| known > 0 && walk.from[known - 1].0.key == walk.stops[index - 1].key);
            let drawn = if joined { 1. } else { quick.run(at, GLIDE.lasting(450).after(400)) };
            strokes.push(line(spots[index - 1], spots[index], drawn * clock.run(0.5, GLIDE.lasting(500)), 1.));
        }
        let born = if known.is_some() { 1. } else { quick.spring(at + 0.35, 0.7) };
        let (was, is) = (led == Some(stop.key.as_str()), index > 0 && index + 1 == count);
        let lit = opened * match (was, is) {
            (true, true) => 1.,
            (false, true) => quick.run(at, SHOW.lasting(350).after(if known.is_some() { 200 } else { 650 })),
            (true, false) if index > 0 => 1. - quick.run(at, SHOW.lasting(300).after(300)),
            _ => 0.,
        };
        let float = if clock.still { 0. } else { (motion.ambient * 1.8 + index as f32 * 1.4).sin() * 1.3 };
        let (spot, size, shown) = ((spots[index], FLOOR + float), 0.6 + 0.4 * born, enter(index) * (born * 2.).clamp(0., 1.));
        pieces.push(stage::plate(spot, TILE * size, shown, lit, 0., chrome::small_icon(stop.icon, 23. * size, ink(lit, theme::text()))));
        pieces.push(caption(spot, width, stop.name.clone(), shown));
    }
    floor().child(stage::drawing(Vec::new(), strokes)).children(pieces)
}

// ---- A miniatura da novidade ----

/// Um quadro dos palcos fora do menu. Sai inteiro de `now`, o tempo do roteiro, refeito do começo a cada desenho: o laço recomeça
/// limpo.
pub(crate) struct StageSample { pub now: f32, pub still: bool, pub width: f32 }

impl StageSample {
    /// A largura do palco no menu.
    pub(crate) const FULL: f32 = INNER;

    fn motion(&self) -> MenuMotion { MenuMotion { width: self.width, ..Default::default() } }

    fn at(&self, now: f32) -> Clock { Clock { now, still: self.still } }

    fn scene(&self, stage: Div, text: Option<Div>) -> Div { div().w(px(self.width)).px(px(PAD)).flex().flex_col().text_color(theme::text()).child(stage).children(text) }

    /// Da sua pasta para a cópia nova, escolhida em `chosen_at`, com `base` no arco. Sem `titled`, só o palco.
    pub(crate) fn copy(&self, chosen_at: f32, base: &str, titled: bool) -> Div {
        let (mut motion, clock) = (self.motion(), self.at(self.now));
        motion.follow(HERE, base.to_owned(), Page::Menu, self.at(0.));
        if self.still || self.now >= chosen_at { motion.follow(NEW, base.to_owned(), Page::Menu, self.at(chosen_at)); }
        motion.ambient = self.now;
        let body = |key: &str| tr_shared(if key == HERE { "new_chat_where_here_body" } else { "new_chat_where_copy_body" }, &[]);
        let text = titled.then(|| heading(true, tr_shared("worktree_menu_titulo", &[]), body(motion.to.as_deref().unwrap_or(HERE)),
            motion.crossing(clock).map(|(key, t)| (body(key), t))));
        self.scene(places(&motion, "claude", |_| tr_shared("new_chat_where_node_copy", &[]), clock), text)
    }

    /// O caminho `path` (a máquina primeiro), com uma pasta dele aberta em cada instante de `opens`.
    pub(crate) fn folder(&self, path: &[(&str, IconName)], opens: &[f32]) -> Div {
        let (mut motion, clock) = (self.motion(), self.at(self.now));
        let stops = |count: usize| path[..count].iter().map(|(name, icon)| Stop { key: (*name).to_owned(), path: None, name: (*name).to_owned(), icon: *icon }).collect::<Vec<_>>();
        let start = path.len() - opens.len();
        motion.walk(stops(start), start, false, self.at(0.));
        for (order, at) in opens.iter().enumerate().filter(|(_, at)| self.still || self.now >= **at) {
            motion.walk(stops(start + order + 1), start + order + 1, false, self.at(*at));
        }
        motion.ambient = self.now;
        self.scene(trail(&motion, clock), Some(heading(true, tr_shared("new_chat_folder_title", &[]), tr_shared("new_chat_folder_body", &[]), None)))
    }
}

// ---- As peças embaixo do palco ----

/// O conteúdo de um menu ou de uma página interna.
pub(super) fn pane() -> Div { div().w_full().px(px(PAD)).pt(px(4.)).pb(px(12.)).flex().flex_col() }

/// O título e a frase do menu; `leaving`: a frase de antes e quanto da nova já entrou.
pub(super) fn heading(staged: bool, title: String, body: String, leaving: Option<(String, f32)>) -> Div {
    let line = |text: String, shown: f32| div().absolute().inset_0().truncate().text_center().opacity(shown).child(text);
    let t = leaving.as_ref().map_or(1., |(_, t)| *t);
    div().relative().flex_shrink_0().when(!staged, |el| el.pt(px(10.))).pb(px(10.))
        .child(div().w_full().text_center().text_size(px(17.)).line_height(px(23.)).font_weight(FontWeight::SEMIBOLD).child(title))
        .child(div().relative().mt(px(1.)).h(px(18.)).text_size(px(12.5)).line_height(px(18.)).text_color(theme::muted())
            .children(leaving.filter(|_| t < 0.5).map(|(old, t)| line(old, 1. - t * 2.)))
            .when(t >= 0.5, |el| el.child(line(body, t * 2. - 1.))))
}

/// O cartão de uma escolha; `on`: quanto do destaque dela. Quem recebe o clique é a `card_head` dentro dele.
pub(super) fn card(on: f32) -> Div {
    div().relative().flex_shrink_0().mb(px(7.)).rounded(px(12.)).border_1().border_color(theme::border()).bg(theme::text().opacity(0.035))
        .children(chosen_outline(on, 12.))
}

/// O contorno da escolhida, por cima da borda do cartão; `on`: quanto dele já entrou.
pub(in crate::app) fn chosen_outline(on: f32, radius: f32) -> Option<Div> {
    (on > 0.01).then(|| div().absolute().left(px(-1.)).top(px(-1.)).right(px(-1.)).bottom(px(-1.)).rounded(px(radius)).opacity(on)
        .border(px(1.5)).border_color(theme::accent()).bg(theme::accent().opacity(0.15)))
}

pub(super) fn card_head(id: impl Into<ElementId>, aria: String, disabled: bool) -> Stateful<Div> {
    pressable(div().id(id).relative().w_full().px(px(11.)).py(px(9.)).rounded(px(11.)).flex().items_center().gap(px(12.)).aria_label(aria), disabled)
}

/// O que é comum a tudo que se clica nestes menus: teclado, ponteiro, realce e o apagado de quem não pode ser escolhido.
pub(super) fn pressable(el: Stateful<Div>, disabled: bool) -> Stateful<Div> { pressable_over(el, disabled, 0.06) }

/// O mesmo com outro realce sob o ponteiro, para o que já tem fundo.
pub(in crate::app) fn pressable_over(el: Stateful<Div>, disabled: bool, shade: f32) -> Stateful<Div> {
    reachable(el, disabled).when(!disabled, |el| el.hover(move |el| el.bg(theme::text().opacity(shade))))
}

/// Só o teclado, o ponteiro e o apagado, para quem tem o próprio realce.
pub(in crate::app) fn reachable(el: Stateful<Div>, disabled: bool) -> Stateful<Div> {
    if disabled { return el.opacity(0.45); }
    el.focusable().tab_stop(true).cursor_pointer().focus_visible(|el| el.shadow(vec![stage::halo(theme::accent_focus(), 0., 2., 0.)]))
}

/// O quadrado à esquerda do cartão.
pub(super) fn tile(icon: IconName, color: Hsla) -> Div {
    div().size(px(34.)).flex_shrink_0().rounded(px(10.)).bg(color.opacity(0.14)).flex().items_center().justify_center().child(chrome::small_icon(icon, 20., color))
}

pub(super) fn card_title(text: String) -> Div { div().truncate().text_size(px(14.)).line_height(px(19.)).font_weight(FontWeight::SEMIBOLD).child(text) }

/// O visto à direita: vazio, ou cheio com a mola de quem acabou de ser escolhido.
pub(super) fn radio((on, spring): (f32, f32)) -> Div {
    let side = 22. * (0.4 + 0.6 * spring);
    div().relative().size(px(22.)).flex_shrink_0().child(div().absolute().inset_0().rounded_full().border(px(1.6)).border_color(theme::faint()))
        .when(on > 0.01, |el| el.child(div().absolute().left(px(11. - side / 2.)).top(px(11. - side / 2.)).size(px(side)).rounded_full().bg(theme::accent())
            .opacity((on * 2.).clamp(0., 1.)).flex().items_center().justify_center().child(chrome::small_icon(IconName::Check, 13. * side / 22., theme::on_accent()))))
}

#[cfg(test)]
mod tests {
    // Sem glob: o `test` da gpui colide com o atributo padrão.
    use super::{Clock, FLOOR, HERE, INNER, IconName, MIDDLE, MenuMotion, NEW, Page, SEATS, STOPS, Stop, TILE, arch, fits, length, on_stage, on_the_way, outline, seat,
        short_trail, stop_at, stop_room, stretch};
    use super::super::Menu;
    use gpui_kit::px;

    fn at(now: f32) -> Clock { Clock { now, still: false } }

    #[test]
    fn only_a_change_after_opening_moves_the_choice() {
        let mut motion = MenuMotion::open(Menu::Branch);
        motion.follow("", String::new(), Page::Menu, at(0.));
        assert!(motion.to.is_none(), "a lista que ainda não chegou não é escolha");
        motion.follow(HERE, "main".into(), Page::Menu, at(0.1));
        assert!(!motion.moved() && motion.mark(HERE, at(0.1)).0 > 0.99);
        motion.follow(NEW, "main".into(), Page::Menu, at(2.));
        assert!(motion.moved());
        assert!(motion.mark(NEW, at(2.)).0 < 0.01 && motion.mark(HERE, at(2.)).0 > 0.99);
        assert!(motion.mark(NEW, at(4.)).0 > 0.99 && motion.mark(HERE, at(4.)).0 < 0.01);
        assert_eq!(motion.mark(NEW, Clock { now: 2., still: true }), (1., 1.), "sem movimento a escolha já chega no lugar");
        assert_eq!(motion.lead, HERE);
    }

    #[test]
    fn frames_stop_after_a_while_and_without_motion() {
        let mut motion = MenuMotion::open(Menu::Machine);
        motion.staged = true;
        motion.follow("a", String::new(), Page::Menu, at(0.));
        assert!(motion.active(at(5.)) && !motion.active(at(60.)) && !motion.active(Clock { now: 5., still: true }));
        motion.follow("b", String::new(), Page::Menu, at(60.));
        assert!(motion.active(at(61.)));
    }

    #[test]
    fn without_the_stage_frames_last_until_every_account_bar_is_full() {
        let motion = MenuMotion::open(Menu::Account);
        assert!(!motion.staged);
        let last = (0..400).map(|step| at(step as f32 * 0.05)).find(|clock| !motion.active(*clock)).expect("os quadros nunca param");
        for order in 0..SEATS * 2 { assert!(motion.filled(order, last) > 0.99, "{order}: os quadros param antes de a barra encher"); }
    }

    #[test]
    fn many_accounts_stay_inside_and_the_chosen_one_is_always_seen() {
        for count in 1..40 {
            let chosen = count - 1;
            let seen = on_stage(count, Some(chosen));
            assert!(seen.len() <= SEATS && seen.contains(&chosen));
            let seats = seen.len() + usize::from(seen.len() < count);
            assert!(seats <= SEATS);
            for order in 0..seats {
                let (x, scale) = seat(order, seats);
                assert!(scale > 0.5 && x - 32. * scale >= 0. && x + 32. * scale <= INNER, "{count}: {order}");
            }
        }
    }

    #[test]
    fn the_ring_closes_and_a_part_of_it_has_that_length() {
        let ring = outline((100., 58.), 60., 20.);
        let (first, last) = (ring[0], ring[ring.len() - 1]);
        assert!((first.0 - last.0).abs() < 0.01 && (first.1 - last.1).abs() < 0.01);
        let total = length(&ring);
        assert!((length(&stretch(&ring, 0., total)) - total).abs() < 0.1);
        assert!((length(&stretch(&ring, total * 0.2, total * 0.7)) - total * 0.5).abs() < 0.1);
        assert!(stretch(&ring, 0., 0.).is_empty());
    }

    #[test]
    fn the_agent_goes_from_one_corner_to_the_other_without_leaving_the_stage() {
        let (left, right) = (0.27 * INNER, 0.73 * INNER);
        let path = arch((left, FLOOR), (right, FLOOR), TILE / 2., INNER);
        let spot = |far: f32| on_the_way(&path, left, right, far);
        assert!((spot(0.).0 - left - 21.).abs() < 0.01 && (spot(1.).0 - right - 21.).abs() < 0.01);
        assert!((0..=20).all(|step| spot(step as f32 / 20.).1 >= 14.));
    }

    fn path_of(names: &[&str]) -> Vec<Stop> {
        names.iter().enumerate().map(|(index, name)| Stop { key: (*name).into(), path: (index > 0).then(|| format!("/{name}")), name: (*name).into(), icon: IconName::Folder }).collect()
    }

    fn keys(stops: &[Stop]) -> Vec<&str> { stops.iter().map(|stop| stop.key.as_str()).collect() }

    #[test]
    fn a_deep_path_keeps_the_machine_the_root_and_the_open_folder() {
        assert_eq!(keys(&short_trail(path_of(&["pc", "casa", "a", "b"]))), ["pc", "casa", "a", "b"]);
        let short = short_trail(path_of(&["pc", "casa", "a", "b", "c", "d"]));
        assert_eq!(keys(&short), ["pc", "casa", MIDDLE, "d"]);
        assert_eq!(short[2].path.as_deref(), Some("/c"), "o quadrado do meio volta à pasta de cima");
    }

    #[test]
    fn names_on_the_path_never_touch_each_other_or_the_edge() {
        for count in 1..=STOPS {
            let half = stop_room(count) / 2.;
            assert!(half * 2. > TILE);
            for index in 0..count {
                let x = stop_at(index, count) * INNER;
                assert!(x - half >= 0. && x + half <= INNER, "{count}: {index}");
                assert!(index == 0 || stop_at(index - 1, count) * INNER + half < x - half, "{count}: {index}");
            }
        }
    }

    #[test]
    fn opening_a_folder_brings_the_list_from_one_side_and_going_back_from_the_other() {
        let mut motion = MenuMotion::open(Menu::Folder);
        motion.walk(path_of(&["pc", "casa"]), 2, false, at(0.));
        assert!(motion.list(at(0.)).shift.abs() < 0.01 && motion.list(at(0.)).shown > 0.99, "ao abrir o menu a lista já está no lugar");
        motion.walk(path_of(&["pc", "casa", "a"]), 3, false, at(2.));
        assert!(motion.list(at(2.)).shift > 1. && motion.list(at(4.)).shift.abs() < 0.01);
        assert!((motion.walk.place(1, at(2.)) - stop_at(1, 2)).abs() < 0.001 && (motion.walk.place(1, at(4.)) - stop_at(1, 3)).abs() < 0.001);
        motion.walk(path_of(&["pc", "casa"]), 2, false, at(4.));
        assert!(motion.list(at(4.)).shift < -1.);
        assert!(motion.list(Clock { now: 4., still: true }).shift.abs() < 0.01, "sem movimento a lista já chega no lugar");
    }

    #[test]
    fn the_chosen_folder_joins_the_path_without_moving_the_list() {
        let mut motion = MenuMotion::open(Menu::Folder);
        motion.walk(path_of(&["pc", "casa"]), 2, true, at(0.));
        assert!(motion.list(at(0.)).dimmed > 0.99);
        motion.land("/a", "/casa");
        assert_eq!(motion.landing(), Some("/a"));
        motion.walk(path_of(&["pc", "casa", "a"]), 3, true, at(2.));
        assert!(motion.list(at(2.)).shift.abs() < 0.01);
        assert!(!motion.astray("/casa") && motion.astray("/outra"));
        motion.stay();
        assert_eq!(motion.landing(), None);
    }

    #[test]
    fn the_stage_leaves_before_the_cards() {
        assert!(fits(px(420.), 211.) && !fits(px(380.), 211.));
    }
}
