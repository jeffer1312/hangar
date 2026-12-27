//! Borda da caixa de conversa da Central: pontinhos do túnel que acendem a partir do logo conforme o texto cresce,
//! esquentando de cor e soltando faíscas na ponta enquanto se digita. View própria, posta fora da área guardada da Central (`glow_slot`).
use super::chrome;
use crate::theme;
use gpui_kit::*;
use std::{
    cell::Cell,
    f32::consts::PI,
    rc::Rc,
    time::{Duration, Instant},
};

const TICK: Duration = Duration::from_millis(33);
/// Folga em volta da caixa onde os pontinhos são desenhados.
pub(crate) const MARGIN: f32 = 12.;
/// O canto da caixa do compositor (`composer_card`).
const RADIUS: f32 = 18.;
const STEP: f32 = 3.2;
/// Caracteres que acendem a volta inteira.
const FULL_AT: f32 = 120.;
/// Altura, a partir do topo da caixa, do centro do logo de onde a luz sai.
const ORIGIN_Y: f32 = 25.;

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct GlowLook {
    pub base: Hsla,
    pub warm: Hsla,
    pub chars: usize,
    pub focused: bool,
    pub paused: bool,
}

#[derive(IntoElement)]
pub(crate) struct ComposerGlow {
    key: ElementId,
    look: GlowLook,
}

impl ComposerGlow {
    pub(crate) fn new(key: impl Into<ElementId>, look: GlowLook) -> Self {
        Self { key: key.into(), look }
    }
}

#[derive(Clone, Copy)]
struct Spark {
    /// Fração da meia volta onde nasceu.
    frac: f32,
    dir: f32,
    back: f32,
    off: f32,
    speed: f32,
    life: f32,
    phase: f32,
}

struct GlowView {
    look: GlowLook,
    t: f32,
    last: Instant,
    fill: f32,
    sparks: Vec<Spark>,
    seed: u32,
    visible: Rc<Cell<bool>>,
}

impl GlowView {
    /// Sem foco e já parada, a borda não pede quadro: só volta a andar quando o campo muda ou ganha foco.
    fn awake(&self) -> bool {
        let settled = (self.fill - target_fill(self.look.chars)).abs() < 0.001 && self.sparks.is_empty();
        self.visible.get() && !self.look.paused && (self.look.focused || !settled)
    }

    fn random(&mut self) -> f32 {
        self.seed = self.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.seed >> 8) as f32 / (1u32 << 24) as f32
    }
}

impl Render for GlowView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let dt = now.saturating_duration_since(self.last).as_secs_f32().min(0.05);
        self.last = now;
        let moving = chrome::motion_allowed(cx) && !self.look.paused;
        let target = target_fill(self.look.chars);
        let prev = self.fill;
        if moving {
            self.t += dt;
            self.fill += (target - self.fill) * (dt * 5.).min(1.);
        } else {
            self.fill = target;
        }
        if moving && self.fill - prev > 0.0004 {
            let lim = lit_fraction(self.fill);
            for dir in [1., -1.] {
                for _ in 0..2 {
                    let (off, speed, phase) = (2. + self.random() * 2., 10. + self.random() * 25., self.random() * 6.);
                    self.sparks.push(Spark { frac: lim, dir, back: 0., off, speed, life: 0., phase });
                }
            }
        }
        if moving {
            for spark in &mut self.sparks {
                spark.life += dt * 1.6;
                spark.off += dt * spark.speed * 0.5;
                spark.back += dt * spark.speed;
            }
            self.sparks.retain(|s| s.life < 1.);
        }

        let (t, fill, look, sparks) = (self.t, self.fill, self.look, self.sparks.clone());
        let visible = self.visible.clone();
        canvas(
            move |bounds, window, _| visible.set(window.content_mask().bounds.intersects(&bounds)),
            move |bounds, _, window, _| paint_glow(bounds, t, fill, look, &sparks, window),
        )
        .size_full()
    }
}

impl RenderOnce for ComposerGlow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = self.look;
        let view = chrome::keyed_view(self.key, window, cx, |cx| {
            chrome::pulse_every(TICK, GlowView::awake, true, cx);
            GlowView {
                look,
                t: 0.,
                last: Instant::now(),
                fill: 0.,
                sparks: Vec::new(),
                seed: 0x9e37_79b9,
                visible: Rc::new(Cell::new(true)),
            }
        });
        view.update(cx, |view, cx| {
            if view.look != look {
                view.look = look;
                cx.notify();
            }
        });
        // Em cache: a janela redesenhando (cada tecla) não repinta a borda fora do tique dela.
        view.cached(StyleRefinement::default().absolute().top(px(-MARGIN)).left(px(-MARGIN)).right(px(-MARGIN)).bottom(px(-MARGIN)))
    }
}

/// Contorno da caixa com canto arredondado, percorrido a partir do topo esquerdo no sentido horário.
struct Outline {
    w: f32,
    h: f32,
    r: f32,
    len: f32,
}

impl Outline {
    fn new(w: f32, h: f32) -> Self {
        let r = RADIUS.min(h / 2.).min(w / 2.);
        let len = 2. * (w - 2. * r) + 2. * (h - 2. * r) + 2. * PI * r;
        Self { w, h, r, len }
    }

    /// Ponto do contorno na distância `s`, afastado `off` para fora.
    fn at(&self, s: f32, off: f32) -> (f32, f32) {
        let (w, h, r) = (self.w, self.h, self.r);
        let (sw, sh, q) = (w - 2. * r, h - 2. * r, PI * r / 2.);
        let mut s = s.rem_euclid(self.len);
        let corner = |cx: f32, cy: f32, a: f32| (cx + a.cos() * (r + off), cy + a.sin() * (r + off));
        if s < sw { return (r + s, -off); }
        s -= sw;
        if s < q { return corner(w - r, r, -PI / 2. + s / r); }
        s -= q;
        if s < sh { return (w + off, r + s); }
        s -= sh;
        if s < q { return corner(w - r, h - r, s / r); }
        s -= q;
        if s < sw { return (w - r - s, h + off); }
        s -= sw;
        if s < q { return corner(r, h - r, PI / 2. + s / r); }
        s -= q;
        if s < sh { return (-off, h - r - s); }
        s -= sh;
        corner(r, r, PI + s / r)
    }

    /// Onde a luz nasce: a lateral esquerda, na altura do logo.
    fn origin(&self) -> f32 {
        let (sw, sh, q) = (self.w - 2. * self.r, self.h - 2. * self.r, PI * self.r / 2.);
        let y = ORIGIN_Y.clamp(self.r, self.h - self.r);
        2. * sw + sh + 3. * q + (self.h - self.r - y)
    }
}

fn target_fill(chars: usize) -> f32 {
    (chars as f32 / FULL_AT).min(1.)
}

/// Quanto da meia volta está aceso: um trecho mínimo junto do logo mesmo com o campo vazio.
fn lit_fraction(fill: f32) -> f32 {
    0.035 + fill * 0.965
}

fn mix(a: Hsla, b: Hsla, f: f32) -> Hsla {
    let (a, b) = (a.to_rgb(), b.to_rgb());
    let f = f.clamp(0., 1.);
    Hsla::from(Rgba { r: a.r + (b.r - a.r) * f, g: a.g + (b.g - a.g) * f, b: a.b + (b.b - a.b) * f, a: 1. })
}

fn dot(window: &mut Window, ox: f32, oy: f32, (x, y): (f32, f32), radius: f32, color: Hsla) {
    let quad = Bounds { origin: point(px(ox + x - radius), px(oy + y - radius)), size: size(px(radius * 2.), px(radius * 2.)) };
    window.paint_quad(fill(quad, color).corner_radii(px(radius)));
}

fn paint_glow(bounds: Bounds<Pixels>, t: f32, fill: f32, look: GlowLook, sparks: &[Spark], window: &mut Window) {
    let w = f32::from(bounds.size.width) - 2. * MARGIN;
    let h = f32::from(bounds.size.height) - 2. * MARGIN;
    if w <= 40. || h <= 20. { return; }
    let (ox, oy) = (f32::from(bounds.origin.x) + MARGIN, f32::from(bounds.origin.y) + MARGIN);
    let outline = Outline::new(w, h);
    let (len, s0) = (outline.len, outline.origin());
    let lim = lit_fraction(fill) * len / 2.;
    let full = fill > 0.97;
    let breath = 0.5 + 0.5 * (t * 2.2).sin();
    let full_pulse = if full { 0.5 + 0.5 * (t * 3.).sin() } else { 0. };
    let presence = if look.focused { 1. } else { 0.55 };
    let tint = mix(look.base, look.warm, fill * 1.2);
    let highlight = theme::text();

    let count = (len / STEP) as usize;
    for i in 0..count {
        let s = i as f32 * STEP;
        let far = (s - s0).abs();
        let dl = far.min(len - far);
        let lane = (i % 2) as f32;
        let th = i as f32 * 2.399_963_1 + t * if lane > 0. { 0.8 } else { -0.8 };
        let z = th.sin();
        let off = 1.8 + lane * 2.2 + th.cos() * 0.9;
        let mut alpha = if dl < lim {
            0.55 + 0.12 * breath + 0.3 * (dl / 22. - t * 5.).sin().max(0.) + 0.2 * full_pulse
        } else {
            0.24 + 0.1 * breath
        };
        let depth = 3. / (3. - z * 0.6);
        alpha *= (0.6 + 0.4 * depth / 1.25) * presence;
        dot(window, ox, oy, outline.at(s, off), (0.55 + 0.25 * (1. + z)) * depth, tint.opacity(alpha.min(1.)));
    }

    if fill > 0.01 {
        for dir in [1., -1.] {
            let head = outline.at(s0 + dir * lim, 3.);
            for (radius, alpha) in [(7., 0.08), (4.5, 0.14), (2.6, 0.3)] {
                dot(window, ox, oy, head, radius, highlight.opacity(alpha * presence));
            }
            dot(window, ox, oy, head, 1.6, highlight.opacity(0.95 * presence));
        }
    }
    for spark in sparks {
        let s = s0 + spark.dir * (spark.frac * len / 2. - spark.back);
        let off = spark.off + (spark.phase + spark.life * 8.).sin() * 1.2;
        dot(window, ox, oy, outline.at(s, off), 0.5 + (1. - spark.life) * 0.7, highlight.opacity((1. - spark.life) * 0.8 * presence));
    }
}
