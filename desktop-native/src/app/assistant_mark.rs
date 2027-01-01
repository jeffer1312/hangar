//! A marca viva do Assistente: os dois arcos da marca do Hangar (`hangar-mark.svg`) desenhados no quadro. Parado, o
//! arco de fora respira com um halo no destaque; rodando, os arcos giram em sentidos opostos, como um radar, dentro de
//! um anel de cor; com item novo, um pulso circular sai dela uma vez. A troca entre parada e rodando passa por
//! `motion::ASSISTANT_MODE`, sem salto. Também os três pontos do "lendo…".
use super::*;
use super::chrome::{keyed_view, motion_allowed, pulse, pulse_phase};
use crate::motion;
use std::{cell::Cell, rc::Rc, time::Instant};

/// Os arcos da marca em frações do lado do desenho de 24 px: raio e quanto do círculo cada um cobre (o vão fica embaixo).
const OUTER: (f32, f32) = (8.9 / 24., 232.);
const INNER: (f32, f32) = (5.3 / 24., 204.4);
const STROKE: f32 = 2.05 / 24.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MarkMode {
    /// Sem movimento próprio (o botão da barra parado).
    Still,
    /// Parado: respira.
    Idle,
    /// Rodando: radar.
    Running,
}

/// Um quadro da animação; `None` no desenho é a marca parada (movimento reduzido). `run` é o quanto do radar (0 a 1).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Frame { pub breathe: f32, pub outer: f32, pub inner: f32, pub ring: f32, pub run: f32, pub ping: Option<f32> }

impl Frame {
    /// O quadro de agora: a respiração no relógio comum, o giro de `spin`; `ping` é o começo do pulso de item novo.
    fn now(ping: Option<Instant>, run: f32, [outer, inner, ring]: [f32; 3]) -> Self {
        Self {
            breathe: motion::pulse_wave(pulse_phase(motion::ASSISTANT_BREATHE)),
            outer, inner, ring, run,
            ping: ping.filter(|at| at.elapsed() < motion::ASSISTANT_PING.total()).map(|at| motion::ASSISTANT_PING.ease(motion::ASSISTANT_PING.raw(at))),
        }
    }
}

/// Graus por segundo de uma volta a cada `period`.
fn speed(period: Duration) -> f32 { 360. / period.as_secs_f32() }

/// Hermite cúbica de `from` (saindo com `push`, a velocidade vezes a duração) a `to` (chegando parada), em `s` de 0 a 1.
fn settle_curve(from: f32, push: f32, to: f32, s: f32) -> f32 {
    let (s2, s3) = (s * s, s * s * s);
    (2. * s3 - 3. * s2 + 1.) * from + (s3 - 2. * s2 + s) * push + (3. * s2 - 2. * s3) * to
}

/// O giro da marca guardado entre quadros: o radar entra com os arcos acelerando a partir da marca parada e sai com eles
/// voltando ao descanso, sem salto de posição nem de velocidade.
#[derive(Default)]
struct Spin {
    /// O quanto do radar quando a troca começou, e quando; sem troca em curso, vale o modo.
    from: f32,
    since: Option<Instant>,
    /// Arco de fora, arco de dentro e anel, em graus.
    angles: [f32; 3],
    last: Option<Instant>,
    /// Saindo do radar: os dois arcos, de onde estavam e com a velocidade que tinham, até o descanso mais perto.
    settle: Option<([f32; 2], [f32; 2], [f32; 2])>,
}

impl Spin {
    fn run(&self, running: bool, now: Instant) -> f32 {
        let to = if running { 1. } else { 0. };
        self.since.map_or(to, |at| self.from + (to - self.from) * motion::ASSISTANT_MODE.ease(motion::ASSISTANT_MODE.raw_at(at, now)))
    }

    /// Passou a rodar (`running`) ou a ficar parada: a troca começa de onde o radar está agora.
    fn turn(&mut self, running: bool, now: Instant) {
        let run = self.run(!running, now);
        (self.from, self.since) = (run, Some(now));
        let span = motion::ASSISTANT_MODE.total().as_secs_f32();
        self.settle = (!running).then(|| {
            let from = [self.angles[0], self.angles[1]];
            let speed = [speed(motion::ASSISTANT_SWEEP_OUTER) * run, -speed(motion::ASSISTANT_SWEEP_INNER) * run];
            // O descanso mais perto de onde o arco pararia sozinho: o mínimo de volta extra.
            let to = [0, 1].map(|k| ((from[k] + speed[k] * span / 2.) / 360.).round() * 360.);
            (from, speed, to)
        });
    }

    /// O quanto do radar e os ângulos deste quadro.
    fn frame(&mut self, running: bool, now: Instant) -> (f32, [f32; 3]) {
        let run = self.run(running, now);
        let dt = self.last.map_or(0., |last| now.saturating_duration_since(last).as_secs_f32()).min(0.1);
        self.last = Some(now);
        let raw = self.since.map_or(1., |at| motion::ASSISTANT_MODE.raw_at(at, now));
        let [outer, inner, ring] = &mut self.angles;
        *ring = (*ring + speed(motion::ASSISTANT_RING) * run * dt).rem_euclid(360.);
        match self.settle {
            Some((from, speed, to)) => {
                let span = motion::ASSISTANT_MODE.total().as_secs_f32();
                *outer = settle_curve(from[0], speed[0] * span, to[0], raw);
                *inner = settle_curve(from[1], speed[1] * span, to[1], raw);
            }
            None => {
                *outer = (*outer + speed(motion::ASSISTANT_SWEEP_OUTER) * run * dt).rem_euclid(360.);
                *inner = (*inner - speed(motion::ASSISTANT_SWEEP_INNER) * run * dt).rem_euclid(360.);
            }
        }
        if raw >= 1. {
            self.since = None;
            if self.settle.take().is_some() { (*outer, *inner) = (0., 0.); }
        }
        (run, self.angles)
    }
}

fn circle(center: Point<Pixels>, diameter: f32) -> Bounds<Pixels> { Bounds::centered_at(center, size(px(diameter), px(diameter))) }

/// Um arco de `sweep` graus a partir de `start` (graus com y para baixo: 0 à direita, 90 embaixo, sentido horário),
/// desenhado até `upto` (0 a 1) do caminho.
fn arc(center: Point<Pixels>, radius: f32, start: f32, sweep: f32, width: f32, upto: f32) -> Option<Path> {
    let options = StrokeOptions { line_width: width, line_cap: LineCap::Round, ..Default::default() };
    let mut path = PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(options));
    let steps = ((sweep * upto / 7.5).ceil() as usize).max(2);
    for i in 0..=steps {
        let a = (start + sweep * upto * i as f32 / steps as f32).to_radians();
        let at = point(center.x + px(radius * a.cos()), center.y + px(radius * a.sin()));
        if i == 0 { path.move_to(at) } else { path.line_to(at) }
    }
    path.build().ok()
}

/// Um arco da marca girado `turn` graus: o vão fica embaixo.
fn mark_arc(center: Point<Pixels>, radius: f32, sweep: f32, turn: f32, width: f32) -> Option<Path> {
    arc(center, radius, 90. + (360. - sweep) / 2. + turn, sweep, width, 1.)
}

/// O círculo desenhado do alto, em sentido horário, até `upto` (0 a 1): o check da abertura.
pub(super) fn circle_path(center: Point<Pixels>, radius: f32, width: f32, upto: f32) -> Option<Path> {
    arc(center, radius, -90., 360., width, upto)
}

/// O anel do radar: o destaque com o tom variando para os vizinhos, em fatias que giram, com opacidade `alpha`.
fn paint_ring(center: Point<Pixels>, radius: f32, width: f32, turn: f32, alpha: f32, window: &mut Window) {
    let accent = theme::accent();
    let tone = |shift: f32| Hsla { h: (accent.h + shift).rem_euclid(1.), ..accent };
    let stops = [tone(0.), tone(-0.12), tone(0.12), tone(0.)];
    const SLICES: usize = 24;
    let slice = 360. / SLICES as f32;
    for n in 0..SLICES {
        let at = n as f32 / SLICES as f32 * 3.;
        let (a, b, f) = (stops[at as usize], stops[at as usize + 1], at.fract());
        let color = Hsla { h: a.h + (b.h - a.h) * f, s: a.s + (b.s - a.s) * f, l: a.l + (b.l - a.l) * f, a: alpha };
        // Um grau a mais em cada fatia: sem fresta entre elas.
        if let Some(path) = arc(center, radius, turn + n as f32 * slice, slice + 1., width, 1.) { window.paint_path(path, color); }
    }
}

/// Pinta a marca em `bounds`. Com `plate`, num círculo como o avatar das sessões, a marca em 62% do lado.
pub(super) fn paint_mark(bounds: Bounds<Pixels>, mode: MarkMode, frame: Option<Frame>, plate: bool, colors: (Hsla, Hsla), window: &mut Window) {
    let side = f32::from(bounds.size.width.min(bounds.size.height));
    let center = bounds.center();
    let accent = theme::accent();
    // Parada (movimento reduzido) fica no fim da troca: o radar inteiro rodando, nada dele parada.
    let run = frame.map_or(if mode == MarkMode::Running { 1. } else { 0. }, |f| f.run);
    let breathe = (1. - run) * match (mode, frame) { (MarkMode::Idle, Some(f)) => f.breathe, (MarkMode::Idle, None) => 0.5, _ => 0. };
    if mode == MarkMode::Idle && plate {
        let d = side * (1.02 + 0.12 * breathe);
        window.paint_quad(fill(circle(center, d), accent.opacity((0.08 + 0.16 * breathe) * (1. - run))).corner_radii(px(d / 2.)));
    }
    // O anel entra crescendo e acendendo, e sai ao contrário.
    let ring_scale = 0.8 + 0.2 * run;
    if plate {
        let d = side - 2.;
        window.paint_quad(fill(circle(center, d), accent.opacity(0.14)).corner_radii(px(d / 2.)));
        if run < 1. {
            window.paint_quad(quad(circle(center, d), px(d / 2.), transparent_black(), px(1.), accent.opacity(0.35 * (1. - run)), BorderStyle::Solid));
        }
        if run > 0. {
            match frame {
                Some(f) => paint_ring(center, (side / 2. - 1.25) * ring_scale, 1.7, f.ring, run, window),
                None => window.paint_quad(quad(circle(center, d), px(d / 2.), transparent_black(), px(1.5), accent, BorderStyle::Solid)),
            }
        }
    } else if run > 0. && let Some(f) = frame {
        paint_ring(center, (side / 2. - 0.75) * ring_scale, (side / 14.).max(1.), f.ring, run, window);
    }
    let unit = if plate { side * 0.62 } else { side * (1. - 0.18 * run) };
    let (outer_turn, inner_turn) = frame.map_or((0., 0.), |f| (f.outer, f.inner));
    let scale = 1. + 0.06 * breathe;
    let (outer_color, inner_color) = colors;
    let outer_color = if mode == MarkMode::Idle { outer_color.opacity(0.72 + 0.28 * breathe + (0.28 - 0.28 * breathe) * run) } else { outer_color };
    if let Some(path) = mark_arc(center, unit * OUTER.0 * scale, OUTER.1, outer_turn, unit * STROKE) { window.paint_path(path, outer_color); }
    // O arco de dentro passa da cor dele ao destaque rodando.
    for (color, amount) in [(inner_color, 1. - run), (accent, run)] {
        if amount > 0. && let Some(path) = mark_arc(center, unit * INNER.0, INNER.1, inner_turn, unit * STROKE) {
            window.paint_path(path, color.opacity(amount));
        }
    }
    if let Some(t) = frame.and_then(|f| f.ping) {
        let d = side * (1. + 1.1 * t);
        window.paint_quad(quad(circle(center, d), px(d / 2.), transparent_black(), px(1.5), accent.opacity(0.7 * (1. - t)), BorderStyle::Solid));
    }
}

/// A marca animada numa view própria guardada entre quadros, como o `LiveAvatar`: fora da área visível ou parada não
/// pede quadro, e com movimento reduzido fica no desenho parado.
#[derive(IntoElement)]
pub(super) struct AssistantMark { key: ElementId, size: f32, mode: MarkMode, plate: bool, ping: Option<Instant>, colors: (Hsla, Hsla) }

impl AssistantMark {
    pub(super) fn new(key: impl Into<ElementId>, size: f32, mode: MarkMode) -> Self {
        Self { key: key.into(), size, mode, plate: false, ping: None, colors: (theme::text(), theme::accent()) }
    }
    /// No círculo do avatar.
    pub(super) fn plate(mut self) -> Self { self.plate = true; self }
    pub(super) fn ping(mut self, at: Option<Instant>) -> Self { self.ping = at; self }
    /// Cor dos arcos de fora e de dentro (o de dentro rodando fica no destaque).
    pub(super) fn colors(mut self, outer: Hsla, inner: Hsla) -> Self { self.colors = (outer, inner); self }
}

#[derive(Clone, PartialEq)]
struct Look { size: f32, mode: MarkMode, plate: bool, ping: Option<Instant>, colors: (Hsla, Hsla) }

struct MarkView { look: Look, visible: Rc<Cell<bool>>, spin: Spin }

impl MarkView {
    fn moving(&self) -> bool {
        self.visible.get() && (self.look.mode != MarkMode::Still || self.spin.since.is_some()
            || self.look.ping.is_some_and(|at| at.elapsed() < motion::ASSISTANT_PING.total()))
    }
}

impl Render for MarkView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = self.look.clone();
        let running = look.mode == MarkMode::Running;
        // A troca pede todo quadro: o relógio comum, com a marca parada antes dela, pode estar na espera longa.
        if self.spin.since.is_some() && !cx.reduce_motion() { window.request_animation_frame(); }
        let frame = (!cx.reduce_motion()).then(|| {
            let (run, angles) = self.spin.frame(running, Instant::now());
            Frame::now(look.ping, run, angles)
        });
        let visible = self.visible.clone();
        div().relative().size(px(look.size)).flex_shrink_0()
            .child(canvas(move |bounds, window, _| visible.set(window.content_mask().bounds.intersects(&bounds)),
                move |bounds, _, window, _| paint_mark(bounds, look.mode, frame, look.plate, look.colors, window)).absolute().inset_0())
    }
}

impl RenderOnce for AssistantMark {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = Look { size: self.size, mode: self.mode, plate: self.plate, ping: self.ping, colors: self.colors };
        let size = look.size;
        let view = keyed_view(self.key, window, cx, |cx| {
            pulse(Duration::ZERO, MarkView::moving, cx);
            MarkView { look: look.clone(), visible: Rc::new(Cell::new(true)), spin: Spin::default() }
        });
        let reduce = cx.reduce_motion();
        view.update(cx, |view, cx| if view.look != look {
            let running = look.mode == MarkMode::Running;
            if running != (view.look.mode == MarkMode::Running) {
                // Com movimento reduzido, direto ao fim da troca.
                if reduce { view.spin = Spin::default() } else { view.spin.turn(running, Instant::now()) }
            }
            view.look = look;
            cx.notify();
        });
        view.cached(StyleRefinement::default().size(px(size)))
    }
}

/// Os três pontos pulando do "lendo…", numa view própria.
#[derive(IntoElement)]
pub(super) struct TypingDots { key: ElementId, color: Option<Hsla> }

impl TypingDots {
    pub(super) fn new(key: impl Into<ElementId>) -> Self { Self { key: key.into(), color: None } }

    /// No quadro, que tem cores próprias; sem ela, o destaque do tema.
    pub(super) fn color(mut self, color: Hsla) -> Self { self.color = Some(color); self }
}

struct DotsView { color: Option<Hsla> }

impl Render for DotsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let moving = motion_allowed(cx);
        let phase = pulse_phase(motion::ASSISTANT_DOTS);
        let color = self.color.unwrap_or_else(theme::accent);
        div().h(px(14.)).flex().items_center().gap(px(4.)).children((0..3).map(|n| {
            let wave = if moving { motion::pulse_wave((phase - n as f32 * motion::ASSISTANT_DOTS_LAG).rem_euclid(1.)) } else { 0.6 };
            div().relative().top(px(-3. * wave)).size(px(6.)).rounded_full().bg(color).opacity(0.25 + 0.75 * wave)
        }))
    }
}

impl RenderOnce for TypingDots {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = self.color;
        let view = keyed_view(self.key, window, cx, |cx| { pulse(Duration::ZERO, |_: &DotsView| true, cx); DotsView { color } });
        view.update(cx, |view, cx| if view.color != color { view.color = color; cx.notify(); });
        view.cached(StyleRefinement::default().w(px(26.)).h(px(14.)))
    }
}

#[cfg(test)]
mod tests {
    use super::{INNER, OUTER};

    #[test]
    fn arcs_leave_the_gap_of_the_brand_mark() {
        // hangar-mark.svg: o arco de fora vai de (4; 15,4) a (20; 15,4) e o de dentro de (6,82; 12,6) a (17,18; 12,6).
        let gap = |r: f32, half_chord: f32| 2. * (half_chord / r).acos().to_degrees();
        assert!((360. - OUTER.1 - (180. - gap(8.9, 8.))).abs() < 1.);
        assert!((360. - INNER.1 - (180. - gap(5.3, 5.18))).abs() < 1.);
    }
}
