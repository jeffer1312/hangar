//! O palco: a marca em cima, as máquinas, as linhas entre elas e os ícones que viajam da principal às outras. Tudo é
//! conta do tempo que passou, para o quadro parado, o do meio e o final saírem do mesmo lugar. A GPUI não escala `div`:
//! quem cresce ou encolhe muda de tamanho.
use super::*;
use crate::motion::{self, MAIN_MACHINE_GLIDE as GLIDE, MAIN_MACHINE_HOP as HOP, MAIN_MACHINE_RISE as RISE, MAIN_MACHINE_SHOW as SHOW, Spec};
use rules::{MachineRole, MachineState, Progress, StepState};
use std::f32::consts::PI;

/// A altura do palco na janela inteira, e as alturas onde as máquinas pousam nele.
pub(in crate::app) const HEIGHT: f32 = 338.;
pub(in crate::app) const CHOOSE_Y: f32 = 212.;
pub(in crate::app) const MAIN_Y: f32 = 158.;
pub(in crate::app) const OTHERS_Y: f32 = 272.;
/// A marca, do desenho de 200: topo, lado e a altura de onde saem as linhas.
const MARK_TOP: f32 = 18.;
const MARK: f32 = 92.;
pub(in crate::app) const MOUTH_Y: f32 = 96.;
/// Raio, começo e volta de cada arco da marca, de fora para dentro.
const ARCS: [(f32, f32, f32); 3] = [(76., 150., 240.), (53., 162., 216.), (30., 174., 192.)];
pub(in crate::app) const TILE: f32 = 54.;
pub(super) const STEP_ICONS: [IconName; 3] = [IconName::SlidersHorizontal, IconName::Key, IconName::FileText];
/// Quanto uma etapa fica à vista, no mínimo, e o respiro antes da seguinte.
const STEP: f32 = 1.;
const BETWEEN: f32 = 0.3;
/// As máquinas chegam ao lugar antes do primeiro envio.
const SETTLE: f32 = 1.4;
/// Daqui em diante a pessoa pode seguir, e o resto continua sozinho.
pub(super) const RELEASE: f32 = 20.;
const LONG_AGO: f32 = -1000.;

pub(in crate::app) type Spot = (f32, f32);
pub(in crate::app) type Curve = [Spot; 4];

pub(in crate::app) fn mix(from: f32, to: f32, t: f32) -> f32 { from + (to - from) * t }

/// Os segundos desde que o palco abriu. `still`: movimento reduzido ou janela sem foco, tudo já no fim.
#[derive(Clone, Copy, Debug)]
pub(in crate::app) struct Clock { pub now: f32, pub still: bool }

impl Clock {
    pub(in crate::app) fn run(self, at: f32, spec: Spec) -> f32 {
        if self.still { return 1.; }
        spec.ease(spec.raw_after(Duration::from_secs_f32((self.now - at).max(0.))))
    }

    pub(in crate::app) fn since(self, at: Option<f32>, spec: Spec) -> f32 { at.map_or(0., |at| self.run(at, spec)) }

    pub(in crate::app) fn spring(self, at: f32, secs: f32) -> f32 { if self.still { 1. } else { motion::spring((self.now - at) / secs) } }

    /// Sobe e volta uma vez.
    pub(in crate::app) fn bump(self, at: f32, secs: f32) -> f32 {
        let x = (self.now - at) / secs;
        if self.still || !(0. ..=1.).contains(&x) { 0. } else { (PI * x).sin() }
    }
}

/// Algo que liga e desliga, com a hora da última troca.
#[derive(Clone, Copy, Debug)]
pub(in crate::app) struct Turn { pub on: bool, pub at: f32 }

impl Default for Turn {
    fn default() -> Self { Self { on: false, at: LONG_AGO } }
}

impl Turn {
    pub(in crate::app) fn set(&mut self, on: bool, now: f32) { if self.on != on { *self = Self { on, at: now }; } }

    /// De 0 (desligado) a 1. A espera só vale para ligar: voltar atrás responde na hora.
    pub(in crate::app) fn value(self, clock: Clock, delay: u64, spec: Spec) -> f32 {
        if self.on { clock.run(self.at, spec.after(delay)) } else { 1. - clock.run(self.at, spec) }
    }

    pub(in crate::app) fn spring(self, clock: Clock, delay: f32, secs: f32) -> f32 {
        if self.on { clock.spring(self.at + delay, secs) } else { 1. - clock.run(self.at, SHOW.lasting(200)) }
    }
}

// ---- O envio na tela ----

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Step { pub start: Option<f32>, pub end: Option<f32>, pub failed: bool }

/// Um ícone a caminho de uma máquina. `half`: ela está desligada, e ele para no meio.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Packet { pub step: usize, pub server: String, pub at: f32, pub half: bool }

/// `None`: ela ainda espera, recebe ou ficou de fora.
fn badge_of(state: MachineState) -> Option<Badge> {
    match state {
        MachineState::Done => Some(Badge::Done),
        MachineState::Later => Some(Badge::Later),
        MachineState::Failed | MachineState::Unlinked => Some(Badge::Trouble),
        MachineState::Waiting | MachineState::Sending | MachineState::Apart => None,
    }
}

/// O que a tela já mostrou do envio. O servidor diz o que aconteceu; aqui só se escolhe quando mostrar, sempre depois.
#[derive(Clone, Debug, Default)]
pub(super) struct Flow {
    pub go: Option<f32>,
    pub steps: [Step; 3],
    pub packets: Vec<Packet>,
    pub end: Option<f32>,
    /// Quando o selo de cada máquina entrou: o fim do envio não o faz entrar de novo.
    resolved: Vec<(String, f32)>,
}

fn state_of(steps: rules::Steps, step: usize) -> StepState { [steps.settings, steps.keys, steps.rules][step] }

impl Flow {
    pub(super) fn starting(now: f32) -> Self { Self { go: Some(now), ..Default::default() } }

    /// Um ícone parte quando a etapa daquela máquina começou de verdade, e a etapa fecha quando todas confirmaram e o
    /// último ícone pousou.
    pub(super) fn feed(&mut self, progress: &Progress, clock: Clock) {
        let (Some(go), None) = (self.go, self.end) else { return };
        let pace = if clock.still { 0. } else { 1. };
        let now = clock.now;
        let receivers: Vec<_> = progress.machines.iter().filter(|machine| machine.role == MachineRole::Receives).collect();
        let mut ready = go + SETTLE * pace;
        let mut waiting = false;
        for (index, step) in self.steps.iter_mut().enumerate() {
            let state = state_of(progress.steps, index);
            step.failed = state == StepState::Failed;
            if step.start.is_none() {
                if receivers.is_empty() || state == StepState::Waiting { break; }
                if now < ready { waiting = true; break; }
                step.start = Some(now);
            }
            let start = step.start.unwrap_or(now);
            for (order, machine) in receivers.iter().enumerate() {
                let half = machine.state == MachineState::Later;
                let started = half || state_of(machine.steps, index) != StepState::Waiting;
                if started && !self.packets.iter().any(|packet| packet.step == index && packet.server == machine.server) {
                    self.packets.push(Packet { step: index, server: machine.server.clone(), at: now.max(start + order as f32 * 0.05 * pace), half });
                }
            }
            if step.end.is_none() {
                let last = self.packets.iter().filter(|packet| packet.step == index).map(|packet| packet.at).fold(start, f32::max);
                if !matches!(state, StepState::Done | StepState::Failed) || now < last + STEP * pace { waiting = true; break; }
                step.end = Some(now);
            }
            ready = step.end.unwrap_or(now) + BETWEEN * pace;
        }
        if progress.finished && !waiting && now >= ready + 0.1 * pace { self.end = Some(now); }
        if self.settled(clock).is_none() { return; }
        for machine in progress.machines.iter().filter(|machine| badge_of(machine.state).is_some()) {
            if !self.resolved.iter().any(|(server, _)| *server == machine.server) { self.resolved.push((machine.server.clone(), now)); }
        }
    }

    /// Desde quando o selo desta máquina está à vista.
    fn badge_at(&self, server: &str, clock: Clock) -> Option<f32> {
        let settled = self.settled(clock)?;
        Some(self.resolved.iter().find(|(known, _)| known == server).map_or(settled, |(_, at)| *at))
    }

    /// O botão de seguir: tudo acabou, ou já demorou demais.
    pub(super) fn released(&self, clock: Clock) -> bool { self.settled(clock).is_some() }

    /// Passou do prazo sem acabar; depois do fim, diz como foi, para a frase que está saindo não mudar.
    pub(super) fn late(&self, clock: Clock) -> bool { self.go.is_some_and(|go| self.end.unwrap_or(clock.now) >= go + RELEASE) }

    /// Desde quando cada máquina pode mostrar como ficou.
    fn settled(&self, clock: Clock) -> Option<f32> { self.end.or_else(|| self.go.map(|go| go + RELEASE).filter(|at| clock.now >= *at)) }
}

// ---- Traços ----

/// De `from` a `to`, descendo reto nas duas pontas.
pub(in crate::app) fn hang(from: Spot, to: Spot) -> Curve {
    let middle = (from.1 + to.1) / 2.;
    [from, (from.0, middle), (to.0, middle), to]
}

pub(in crate::app) fn on_curve(curve: &Curve, t: f32) -> Spot {
    let u = 1. - t;
    let at = |pick: fn(&Spot) -> f32| u * u * u * pick(&curve[0]) + 3. * u * u * t * pick(&curve[1]) + 3. * u * t * t * pick(&curve[2]) + t * t * t * pick(&curve[3]);
    (at(|spot| spot.0), at(|spot| spot.1))
}

const SAMPLES: usize = 48;

/// O começo da curva, até a fração `part`.
pub(in crate::app) fn solid(curve: &Curve, part: f32) -> Vec<Vec<Spot>> {
    if part <= 0.002 { return Vec::new(); }
    vec![(0..=SAMPLES).map(|i| on_curve(curve, part * i as f32 / SAMPLES as f32)).collect()]
}

/// Pontinhos de 2 px a cada 9, andando `drift` px na direção da curva.
pub(in crate::app) fn dotted(curve: &Curve, drift: f32) -> Vec<Vec<Spot>> {
    let points: Vec<Spot> = (0..=SAMPLES).map(|i| on_curve(curve, i as f32 / SAMPLES as f32)).collect();
    let mut reach = vec![0.];
    for pair in points.windows(2) { reach.push(reach[reach.len() - 1] + (pair[1].0 - pair[0].0).hypot(pair[1].1 - pair[0].1)); }
    let total = reach[SAMPLES];
    let at = |length: f32| {
        let next = reach.partition_point(|sum| *sum < length).clamp(1, SAMPLES);
        let (from, to) = (reach[next - 1], reach[next]);
        let t = if to > from { ((length - from) / (to - from)).clamp(0., 1.) } else { 0. };
        (mix(points[next - 1].0, points[next].0, t), mix(points[next - 1].1, points[next].1, t))
    };
    let mut dots = Vec::new();
    let mut start = drift.rem_euclid(9.);
    while start < total {
        dots.push(vec![at(start), at((start + 2.).min(total))]);
        start += 9.;
    }
    dots
}

pub(in crate::app) struct Stroke { pub parts: Vec<Vec<Spot>>, pub width: f32, pub color: Hsla }

pub(in crate::app) struct Ring { pub center: Spot, pub radius: f32, pub color: Hsla, pub width: f32 }

/// Anéis e traços atrás das máquinas, a partir do canto do palco.
pub(in crate::app) fn drawing(rings: Vec<Ring>, strokes: Vec<Stroke>) -> impl IntoElement {
    canvas(|_, _, _| {}, move |bounds, _, window, _| {
        let at = |spot: Spot| point(bounds.origin.x + px(spot.0), bounds.origin.y + px(spot.1));
        for ring in rings {
            let side = px(2. * ring.radius);
            window.paint_quad(quad(Bounds::centered_at(at(ring.center), size(side, side)), px(ring.radius), transparent_black(), px(ring.width),
                ring.color, BorderStyle::Solid));
        }
        for stroke in strokes.iter().filter(|stroke| !stroke.parts.is_empty()) {
            let options = StrokeOptions { line_width: stroke.width, line_cap: LineCap::Round, ..Default::default() };
            let mut path = PathBuilder::stroke(px(stroke.width)).with_style(PathStyle::Stroke(options));
            for part in &stroke.parts {
                for (i, spot) in part.iter().enumerate() { if i == 0 { path.move_to(at(*spot)) } else { path.line_to(at(*spot)) } }
            }
            if let Ok(path) = path.build() { window.paint_path(path, stroke.color); }
        }
    }).absolute().inset_0()
}

// ---- Máquina e ícone ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Badge { Done, Later, Trouble }

/// Uma máquina desenhada em volta do ponto `at`.
pub(super) struct Node {
    pub at: Spot,
    pub size: f32,
    pub icon: IconName,
    pub opacity: f32,
    /// Quanto do destaque: a escolhida e a que acabou de receber.
    pub lit: f32,
    /// Quanto do contorno: a máquina aberta, que ainda vai receber.
    pub ring: f32,
    /// O nome embaixo: texto, largura e opacidade.
    pub label: Option<(String, f32, f32)>,
    /// O nome ao lado, com "Principal" embaixo.
    pub side: Option<(String, f32, f32)>,
    /// O selo e quanto da mola dele já passou.
    pub badge: Option<(Badge, f32)>,
}

/// O destaque em degradê, como o do botão que liga as máquinas.
pub(in crate::app) fn accent_fill() -> gpui_kit::Background {
    let accent = theme::accent();
    linear_gradient(180., linear_color_stop(Hsla { l: (accent.l + 0.05).min(1.), ..accent }, 0.), linear_color_stop(Hsla { l: (accent.l - 0.06).max(0.), ..accent }, 1.))
}

pub(in crate::app) fn halo(color: Hsla, blur: f32, spread: f32, down: f32) -> BoxShadow {
    BoxShadow { color, offset: point(px(0.), px(down)), blur_radius: px(blur), spread_radius: px(spread), inset: false }
}

/// O quadrado em volta do ponto `at`, sem nome nem selo; `mark` é o desenho do meio. Os menus da conversa nova usam o mesmo.
pub(in crate::app) fn plate(at: Spot, side: f32, opacity: f32, lit: f32, ring: f32, mark: impl IntoElement) -> Div {
    let (half, scale) = (side / 2., side / TILE);
    let radius = px(16. * scale);
    let accent = theme::accent();
    let mut shadow = theme::card_shadow();
    if ring > 0.01 { shadow.push(halo(accent.opacity(0.14 * ring), 0., 5. * scale, 0.)); }
    div().absolute().left(px(at.0 - half)).top(px(at.1 - half)).size(px(side)).opacity(opacity)
        .child(div().absolute().inset_0().rounded(radius).border_1().border_color(theme::glass_border())
            .bg(linear_gradient(180., linear_color_stop(theme::elevated(), 0.), linear_color_stop(theme::raised(), 1.))).shadow(shadow))
        .when(ring > 0.01, |el| el.child(div().absolute().inset_0().rounded(radius).border_2().border_color(accent.opacity(ring))))
        .when(lit > 0.01, |el| el.child(div().absolute().inset_0().rounded(radius).opacity(lit).bg(accent_fill())
            .shadow(vec![halo(accent.opacity(0.16), 0., 6. * scale, 0.), halo(accent.opacity(0.5), 34. * scale, 0., 10. * scale)])))
        .child(div().absolute().inset_0().flex().items_center().justify_center().child(mark))
}

pub(super) fn node(node: Node) -> Div {
    let Node { at, size, icon, opacity, lit, ring, label, side, badge } = node;
    let mark = chrome::small_icon(icon, 25. * size / TILE, if lit > 0.5 { theme::on_accent() } else { theme::body_text() });
    let side = side.map(|(name, width, shown)| (name, tr_shared("main_machine_badge", &[]), width, shown));
    dress(plate(at, size, opacity, lit, ring, mark), size, Dress { label, side, badge })
}

/// O que vai em volta de um quadrado: o nome embaixo, o nome ao lado com uma linha menor, e o selo. Os números são a largura e a
/// opacidade de cada texto e quanto da mola do selo já passou.
#[derive(Default)]
pub(in crate::app) struct Dress { pub label: Option<(String, f32, f32)>, pub side: Option<(String, String, f32, f32)>, pub badge: Option<(Badge, f32)> }

pub(in crate::app) fn dress(tile: Div, side_px: f32, around: Dress) -> Div {
    let Dress { label, side, badge } = around;
    let (half, scale) = (side_px / 2., side_px / TILE);
    tile
        .children(label.filter(|(_, _, shown)| *shown > 0.01).map(|(text, width, shown)| div().absolute().top(px(half + 35. * scale.max(0.8) - 1.))
            .left(px(half - width / 2.)).w(px(width)).opacity(shown).truncate().text_center().text_size(px(13.)).font_weight(FontWeight::MEDIUM)
            .text_color(theme::body_text()).child(text)))
        .children(side.filter(|(.., shown)| *shown > 0.01).map(|(text, note, width, shown)| div().absolute().left(px(half + 38.)).top(px(half - 20.)).w(px(width))
            .opacity(shown).flex().flex_col()
            .child(div().w_full().truncate().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(text))
            .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(theme::accent_text()).child(note))))
        .children(badge.filter(|(_, spring)| *spring > 0.01).map(|(kind, spring)| {
            // 22 px de selo e o contorno de 3 que o separa da máquina.
            let side = (22. * mix(0.6, 1., spring) + 6.) * scale.max(0.7);
            let center = half + 24. * scale;
            let (icon, fill, ink) = match kind {
                Badge::Done => (IconName::Check, theme::success(), theme::raised()),
                Badge::Later => (IconName::Clock, theme::elevated(), theme::text()),
                Badge::Trouble => (IconName::TriangleAlert, theme::warning(), theme::raised()),
            };
            div().absolute().left(px(center - side / 2.)).top(px(2. * half - center - side / 2.)).size(px(side)).rounded_full()
                .border(px(3.)).border_color(theme::raised()).bg(fill).opacity((spring * 2.).clamp(0., 1.)).flex().items_center().justify_center()
                .child(chrome::small_icon(icon, side * 0.46, ink))
        }))
}

/// O ícone que viaja.
pub(in crate::app) fn parcel(at: Spot, scale: f32, opacity: f32, icon: IconName) -> Div {
    carrier(at, scale, opacity, chrome::small_icon(icon, 16. * scale, theme::raised()))
}

/// O quadradinho claro que leva `mark` de um lado a outro.
pub(in crate::app) fn carrier(at: Spot, scale: f32, opacity: f32, mark: impl IntoElement) -> Div {
    let side = 28. * scale;
    div().absolute().left(px(at.0 - side / 2.)).top(px(at.1 - side / 2.)).size(px(side)).rounded(px(9. * scale)).opacity(opacity)
        .bg(theme::text()).shadow(vec![halo(theme::accent().opacity(0.85), 22., 0., 0.)]).flex().items_center().justify_center()
        .child(mark)
}

/// Onde o ícone que partiu em `at` está, com a opacidade e o tamanho; `None` antes de partir e depois de pousar.
pub(in crate::app) fn flight(clock: Clock, at: f32, half: bool, curve: &Curve) -> Option<(Spot, f32, f32)> {
    if clock.still || clock.now < at { return None; }
    let far = GLIDE.ease(((clock.now - at) / HOP).clamp(0., 1.)) * if half { 0.5 } else { 1. };
    let gone = if half { clock.run(at + 0.7, SHOW.lasting(300)) } else { clock.run(at + 0.72, SHOW.lasting(100)) };
    let shown = clock.run(at, SHOW.lasting(120)) * (1. - gone);
    (shown > 0.01).then(|| (on_curve(curve, far), shown, mix(0.8, 1., clock.run(at, SHOW.lasting(200)))))
}

// ---- O palco inteiro ----

/// Uma máquina do palco, na ordem da lista.
#[derive(Clone, Debug)]
pub(super) struct Machine { pub server: String, pub name: String, pub icon: IconName, pub on: bool, pub apart: Turn }

pub(super) struct Scene<'a> {
    pub width: f32,
    /// As alturas encolhem juntas na janela baixa.
    pub squeeze: f32,
    pub clock: Clock,
    /// O tempo do que se mexe sozinho (a marca respirando, as linhas correndo): para sem parar o resto.
    pub ambient: f32,
    pub machines: &'a [Machine],
    pub main: Option<&'a str>,
    pub picked: Turn,
    pub linked: Turn,
    pub flow: &'a Flow,
    pub progress: Option<&'a Progress>,
}

/// Onde `count` máquinas ficam na largura, de 0 a 1. Poucas ficam mais perto do meio.
pub(in crate::app) fn spread(count: usize) -> Vec<f32> {
    match count {
        0 => Vec::new(),
        1 => vec![0.5],
        2 => vec![0.3, 0.7],
        3 => vec![0.17, 0.5, 0.83],
        many => (0..many).map(|i| 0.13 + 0.74 * i as f32 / (many - 1) as f32).collect(),
    }
}

/// O espaço de cada uma na fila.
pub(in crate::app) fn room(width: f32, count: usize) -> f32 {
    let row = spread(count);
    if row.len() > 1 { (row[1] - row[0]) * width } else { width * 0.6 }
}

pub(in crate::app) fn arc(center: Spot, radius: f32, start: f32, sweep: f32) -> Vec<Spot> {
    let steps = ((sweep / 6.).ceil() as usize).max(2);
    (0..=steps).map(|i| {
        let angle = (start + sweep * i as f32 / steps as f32).to_radians();
        (center.0 + radius * angle.cos(), center.1 + radius * angle.sin())
    }).collect()
}

/// A marca se desenhando de dentro do arco de fora para o de dentro, respirando parada e pulsando durante o envio.
fn mark(scene: &Scene) -> Vec<Stroke> {
    let Scene { clock, ambient, flow, .. } = *scene;
    let mood = match (flow.go, flow.end) { (_, Some(end)) => Mood::Lit(end), (Some(_), None) => Mood::Busy, (None, None) => Mood::Calm };
    mark_strokes(scene.width, scene.squeeze, clock, ambient, flow.end.map_or(1., |end| 1. + 0.09 * clock.bump(end, 0.6)), mood)
}

/// Como a marca está: parada, trabalhando ou acesa desde uma hora.
#[derive(Clone, Copy, Debug)]
pub(in crate::app) enum Mood { Calm, Busy, Lit(f32) }

/// Os três arcos no alto do palco; `flash` é quanto eles crescem.
pub(in crate::app) fn mark_strokes(width: f32, squeeze: f32, clock: Clock, ambient: f32, flash: f32, mood: Mood) -> Vec<Stroke> {
    let unit = MARK / 200. * squeeze;
    let center = (width / 2., MARK_TOP * squeeze + 116. * unit);
    ARCS.into_iter().enumerate().filter_map(|(i, (radius, start, sweep))| {
        let order = i as f32;
        let drawn = clock.run(0.35 + order * 0.16, SHOW.lasting(520 - 40 * i as u64));
        let glow = match mood {
            _ if clock.still => 1.,
            Mood::Lit(at) => mix(0.5, 1., clock.run(at + (2. - order) * 0.11, SHOW)),
            Mood::Busy => 0.42 + 0.58 * (0.5 + 0.5 * (ambient * 5.4 + order * 1.25).sin()).powf(1.6),
            Mood::Calm => mix(1., 0.82 + 0.18 * (ambient * 2.6 - order * 0.7).cos(), clock.run(1.55, SHOW)),
        };
        (drawn > 0.002).then(|| Stroke { parts: vec![arc(center, radius * unit * flash, start, sweep * drawn)], width: 13. * unit,
            color: theme::accent().opacity(glow) })
    }).collect()
}

pub(super) fn stage(scene: &Scene) -> Div {
    let Scene { width, squeeze, clock, ambient, machines, picked, linked, flow, progress, .. } = *scene;
    let main = scene.main.and_then(|id| machines.iter().position(|machine| machine.server == id));
    let moved = linked.value(clock, 350, GLIDE.lasting(850));
    let chosen = picked.value(clock, 80, SHOW);
    let receivers: Vec<usize> = (0..machines.len()).filter(|i| Some(*i) != main && !machines[*i].apart.on).collect();
    let (row, below) = (spread(machines.len()), spread(receivers.len()));
    let spots: Vec<Spot> = machines.iter().enumerate().map(|(i, _)| {
        let from = (row[i] * width, CHOOSE_Y * squeeze);
        let to = if Some(i) == main { (width / 2., MAIN_Y * squeeze) }
            else { receivers.iter().position(|at| *at == i).map_or(from, |order| (below[order] * width, OTHERS_Y * squeeze)) };
        (mix(from.0, to.0, moved), mix(from.1, to.1, moved))
    }).collect();
    let space = mix(room(width, machines.len()), room(width, receivers.len()), moved);
    let tile = TILE.min((space - 14.).max(22.)) * squeeze.max(0.85);
    let edge = tile / 2.;
    let state = |i: usize| progress.and_then(|progress| progress.machines.iter().find(|machine| machine.server == machines[i].server)).map(|machine| machine.state);
    let drift = ambient * 14.;
    let line_color = theme::accent_text();

    let mut strokes = mark(scene);
    let mut rings = Vec::new();
    // Da marca a cada máquina: pontilhada para todas, cheia para a escolhida.
    for (i, spot) in spots.iter().enumerate() {
        let curve = hang((width / 2., MOUTH_Y * squeeze), (spot.0, spot.1 - edge - 3.));
        let faint = 0.5 * clock.run(1.4 + i as f32 * 0.08, SHOW.lasting(500)) * (1. - machines[i].apart.value(clock, 0, SHOW.lasting(200)))
            * if Some(i) == main { 1. - chosen } else { 1. - linked.value(clock, 100, SHOW.lasting(250)) };
        if faint > 0.01 { strokes.push(Stroke { parts: dotted(&curve, drift), width: 1.6, color: line_color.opacity(faint) }); }
        if Some(i) == main { strokes.push(Stroke { parts: solid(&curve, picked.value(clock, 100, GLIDE.lasting(500))), width: 2.4, color: theme::accent() }); }
    }
    let path_to = |i: usize| main.map(|main| hang((spots[main].0, spots[main].1 + edge + 1.), (spots[i].0, spots[i].1 - edge - 1.)));
    for (order, i) in receivers.iter().enumerate() {
        let Some(curve) = path_to(*i).filter(|_| flow.go.is_some()) else { continue };
        // Sem ligação ou desligada, a linha fica pontilhada: nada chegou por ela.
        if matches!(state(*i), Some(MachineState::Later | MachineState::Unlinked)) || (state(*i).is_none() && !machines[*i].on) {
            strokes.push(Stroke { parts: dotted(&curve, drift), width: 1.8, color: line_color.opacity(0.55 * linked.value(clock, 1000, SHOW)) });
        } else {
            strokes.push(Stroke { parts: solid(&curve, linked.value(clock, 950 + 120 * order as u64, GLIDE.lasting(500))), width: 2.6, color: theme::accent() });
        }
    }
    let starts: Vec<f32> = flow.steps.iter().filter_map(|step| step.start).collect();
    if let Some(main) = main.filter(|_| !clock.still) {
        for start in &starts {
            for wave in 0..3 {
                let u = (clock.now - start - wave as f32 * 0.13) / 1.1;
                if !(0. ..1.).contains(&u) { continue; }
                rings.push(Ring { center: spots[main], radius: 30. + motion::ease_out(u) * 120. * squeeze, color: theme::accent().opacity((1. - u) * 0.5), width: 1.4 });
            }
        }
    }

    let nodes = machines.iter().enumerate().map(|(i, machine)| {
        let shown = clock.run(0.95 + i as f32 * 0.08, RISE.lasting(500));
        let apart = machine.apart.value(clock, 0, SHOW.lasting(200));
        let float = if clock.still { 0. } else { (ambient * 1.8 + i as f32 * 1.4).sin() * 2.2 * (1. - moved) * clock.run(1.5, SHOW) };
        let landed = |peak: f32, secs: f32| flow.packets.iter().filter(|packet| packet.server == machine.server && !packet.half)
            .map(|packet| clock.bump(packet.at + peak, secs)).fold(0., f32::max);
        let mut scale = mix(0.9, 1., shown);
        let (lit, opacity);
        if Some(i) == main {
            scale *= 1. + 0.1 * picked.spring(clock, 0.08, 0.7);
            scale *= 1. - 0.05 * starts.iter().map(|start| clock.bump(*start, 0.26)).fold(0., f32::max);
            (lit, opacity) = (chosen, shown);
        } else {
            scale *= 1. + 0.09 * landed(0.72, 0.34);
            lit = 0.55 * landed(0.7, 0.6);
            let base = if machine.on { 1. } else { 0.62 };
            // A separada sai do palco quando as outras se juntam.
            opacity = shown * base * (1. - 0.65 * apart) * mix(1., 0.6, chosen * (1. - moved)) * (1. - apart * moved);
        }
        let order = receivers.iter().position(|at| *at == i).map_or(0., |order| order as f32 + 1.);
        let badge = flow.badge_at(&machine.server, clock).zip(state(i).and_then(badge_of))
            .map(|(at, badge)| (badge, clock.spring(at + if badge == Badge::Later { 0.35 } else { 0.05 + order * 0.1 }, 0.45)));
        let is_main = Some(i) == main;
        node(Node {
            at: (spots[i].0, spots[i].1 + (1. - shown) * 12. + float), size: tile * scale, icon: machine.icon, opacity, lit, ring: 0.,
            label: Some((machine.name.clone(), space - 6., if is_main { 1. - linked.value(clock, 300, SHOW.lasting(200)) } else { 1. })),
            side: is_main.then(|| (machine.name.clone(), width / 2. - 58., linked.value(clock, 1000, SHOW.lasting(300)))),
            badge,
        })
    }).collect::<Vec<_>>();
    let parcels = flow.packets.iter().filter_map(|packet| {
        let i = machines.iter().position(|machine| machine.server == packet.server)?;
        let (at, shown, scale) = flight(clock, packet.at, packet.half, &path_to(i)?)?;
        Some(parcel(at, scale, shown, STEP_ICONS[packet.step]))
    }).collect::<Vec<_>>();
    div().relative().flex_shrink_0().w(px(width)).h(px(HEIGHT * squeeze)).child(drawing(rings, strokes)).children(nodes).children(parcels)
}

#[cfg(test)]
mod tests {
    // Sem glob: o `test` da gpui colide com o atributo padrão.
    use super::{Clock, Flow, MachineRole, MachineState, Progress, RELEASE, StepState, Turn, dotted, flight, hang, spread};
    use super::{SHOW, rules};

    fn at(now: f32) -> Clock { Clock { now, still: false } }

    fn machine(server: &str, state: MachineState, steps: [StepState; 3]) -> rules::MachineProgress {
        rules::MachineProgress { server: server.into(), name: server.into(), role: MachineRole::Receives, state,
            steps: rules::Steps { settings: steps[0], keys: steps[1], rules: steps[2] }, reason: String::new(), differences: 0 }
    }

    fn progress(steps: [StepState; 3], finished: bool, machines: Vec<rules::MachineProgress>) -> Progress {
        Progress { choice: None, machines, steps: rules::Steps { settings: steps[0], keys: steps[1], rules: steps[2] }, finished }
    }

    const WAIT: [StepState; 3] = [StepState::Waiting; 3];
    const DONE: [StepState; 3] = [StepState::Done; 3];

    /// Passa o tempo de quadro em quadro, como a tela.
    fn play(flow: &mut Flow, progress: &Progress, from: f32, to: f32) {
        let frames = ((to - from) * 60.) as usize;
        for frame in 0..=frames { flow.feed(progress, at(from + frame as f32 / 60.)); }
    }

    #[test]
    fn a_packet_leaves_only_when_that_machine_started_the_step() {
        let mut flow = Flow::starting(0.);
        play(&mut flow, &progress(WAIT, false, vec![machine("a", MachineState::Waiting, WAIT)]), 0., 10.);
        assert!(flow.packets.is_empty() && flow.steps[0].start.is_none());
        let sending = [StepState::Sending, StepState::Waiting, StepState::Waiting];
        let two = progress(sending, false, vec![machine("a", MachineState::Sending, sending), machine("b", MachineState::Waiting, WAIT)]);
        play(&mut flow, &two, 10., 12.);
        assert_eq!(flow.packets.iter().map(|packet| packet.server.as_str()).collect::<Vec<_>>(), ["a"]);
        assert!(flow.steps[0].end.is_none());
    }

    #[test]
    fn a_step_shows_for_a_moment_even_when_everything_is_already_confirmed() {
        let mut flow = Flow::starting(0.);
        play(&mut flow, &progress(DONE, true, vec![machine("a", MachineState::Done, DONE)]), 0., 9.);
        for step in flow.steps {
            let (start, end) = (step.start.unwrap(), step.end.unwrap());
            assert!(end - start >= 0.7, "{step:?}");
        }
        assert!(flow.steps[1].start > flow.steps[0].end && flow.end > flow.steps[2].end);
    }

    #[test]
    fn the_end_waits_for_the_last_confirmation() {
        let mut flow = Flow::starting(0.);
        let last = [StepState::Done, StepState::Done, StepState::Sending];
        play(&mut flow, &progress(last, false, vec![machine("a", MachineState::Sending, last)]), 0., 15.);
        assert!(flow.steps[2].start.is_some() && flow.steps[2].end.is_none() && flow.end.is_none());
        assert!(!flow.released(at(15.)));
        assert!(flow.released(at(RELEASE + 0.1)), "a pessoa segue mesmo sem o fim");
    }

    #[test]
    fn a_badge_already_shown_does_not_come_in_again_when_the_sending_ends() {
        let mut flow = Flow::starting(0.);
        let late = [StepState::Done, StepState::Done, StepState::Sending];
        let machines = |state, steps| vec![machine("a", MachineState::Done, DONE), machine("b", state, steps)];
        play(&mut flow, &progress(late, false, machines(MachineState::Sending, late)), 0., RELEASE + 3.);
        let shown = flow.badge_at("a", at(RELEASE + 3.)).unwrap();
        assert!((RELEASE..RELEASE + 0.1).contains(&shown), "{shown}");
        play(&mut flow, &progress(DONE, true, machines(MachineState::Done, DONE)), RELEASE + 3., RELEASE + 6.);
        assert!(flow.end.is_some());
        assert_eq!(flow.badge_at("a", at(RELEASE + 6.)), Some(shown));
        assert!(flow.badge_at("b", at(RELEASE + 6.)) >= Some(RELEASE + 3.), "a que terminou agora entra agora");
    }

    #[test]
    fn a_machine_that_is_off_gets_only_half_of_the_way_and_does_not_hold_the_end() {
        let mut flow = Flow::starting(0.);
        let machines = vec![machine("a", MachineState::Done, DONE), machine("off", MachineState::Later, WAIT)];
        play(&mut flow, &progress(DONE, true, machines), 0., 9.);
        assert!(flow.end.is_some());
        assert!(flow.packets.iter().filter(|packet| packet.server == "off").all(|packet| packet.half));
        let curve = hang((0., 0.), (0., 100.));
        let far = |half| flight(at(0.75), 0., half, &curve).map(|(spot, ..)| spot.1).unwrap_or(100.);
        assert!(far(true) <= 50.5 && far(false) > 90.);
    }

    #[test]
    fn nobody_receiving_ends_without_steps() {
        let mut flow = Flow::starting(0.);
        play(&mut flow, &progress(DONE, true, Vec::new()), 0., 3.);
        assert!(flow.end.is_some() && flow.steps.iter().all(|step| step.start.is_none()));
    }

    #[test]
    fn failed_before_the_first_step_still_ends() {
        let mut flow = Flow::starting(0.);
        play(&mut flow, &progress(WAIT, true, vec![machine("a", MachineState::Unlinked, WAIT)]), 0., 3.);
        assert!(flow.end.is_some() && flow.packets.is_empty());
    }

    #[test]
    fn without_motion_everything_is_already_in_place_and_nothing_travels() {
        let still = Clock { now: 0., still: true };
        let mut flow = Flow::starting(0.);
        flow.feed(&progress(DONE, true, vec![machine("a", MachineState::Done, DONE), machine("b", MachineState::Done, DONE)]), still);
        assert!(flow.end.is_some() && flow.steps.iter().all(|step| step.end.is_some()));
        assert!(flight(still, 0., false, &hang((0., 0.), (0., 100.))).is_none());
        let mut turn = Turn::default();
        turn.set(true, 0.);
        assert_eq!(turn.value(still, 900, SHOW), 1.);
    }

    #[test]
    fn dots_stay_on_the_line_and_the_row_stays_inside() {
        let dots = dotted(&hang((0., 0.), (0., 90.)), 4.);
        assert_eq!(dots.len(), 10);
        assert!(dots.iter().flatten().all(|(_, y)| (0. ..=90.).contains(y)));
        for count in 1..12 { assert!(spread(count).iter().all(|x| (0.1..=0.9).contains(x)) && spread(count).len() == count); }    }
}
