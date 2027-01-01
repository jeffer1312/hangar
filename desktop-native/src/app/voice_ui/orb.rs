//! A orbe da voz: os três arcos da marca feitos de 104 pontos, com uma forma por estado da chamada. Aqui ficam a escolha do
//! estado, a conta das formas e a pintura; quem anda, arrasta e responde ao clique é `orb_stage`.
use super::*;
use crate::app::main_machine::stage::{halo, mix};
use std::f32::consts::{PI, TAU};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OrbState { Connecting, Idle, Listening, Thinking, Speaking, Acting, Done, Unfulfilled, Muted, Paused, Error }

impl OrbState {
    /// O nome no recado à página do assistente próprio.
    pub(super) fn wire(self) -> &'static str {
        match self {
            Self::Connecting => "connecting", Self::Idle => "idle", Self::Listening => "listening", Self::Thinking => "thinking",
            Self::Speaking => "speaking", Self::Acting => "acting", Self::Done => "done", Self::Unfulfilled => "unfulfilled",
            Self::Muted => "muted", Self::Paused => "paused", Self::Error => "error",
        }
    }

    /// Anda enquanto dura. Os outros ficam parados depois da entrada, sem pedir quadro.
    pub(crate) fn moves(self) -> bool { matches!(self, Self::Connecting | Self::Listening | Self::Thinking | Self::Speaking | Self::Acting) }

    fn tone(self) -> Tone {
        match self {
            Self::Listening => Tone::You,
            Self::Done => Tone::Good,
            Self::Unfulfilled | Self::Error => Tone::Warn,
            Self::Muted | Self::Paused => Tone::Quiet,
            _ => Tone::Voice,
        }
    }
}

/// O que se sabe da chamada agora.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct OrbFacts {
    pub live: bool,
    pub failed: bool,
    pub unfulfilled: bool,
    /// O que acabou de ser feito: a luz ainda vai até a linha da sessão, e depois o "certo".
    pub lighting: bool,
    /// O servidor diz que uma ação sobre uma sessão corre agora.
    pub doing: bool,
    pub done: bool,
    pub paused: bool,
    pub stalled: bool,
    pub muted: bool,
    pub voice_speaks: bool,
    pub you_speak: bool,
    pub activity: CallActivity,
}

pub(super) fn orb_state(facts: &OrbFacts) -> OrbState {
    let f = facts;
    if !f.live { return if f.failed { OrbState::Error } else { OrbState::Connecting }; }
    if f.unfulfilled { return OrbState::Unfulfilled; }
    if f.lighting { return OrbState::Acting; }
    if f.done { return OrbState::Done; }
    if f.paused { return OrbState::Paused; }
    if f.doing { return OrbState::Acting; }
    if f.voice_speaks { return OrbState::Speaking; }
    if f.you_speak && !f.muted { return OrbState::Listening; }
    match f.activity {
        CallActivity::Working => return OrbState::Acting,
        CallActivity::Thinking | CallActivity::Searching => return OrbState::Thinking,
        CallActivity::Idle if f.stalled => return OrbState::Thinking,
        CallActivity::Idle => {}
    }
    // A falha de uma ação não encerra a chamada: qualquer outro estado vale mais.
    if f.muted { OrbState::Muted } else if f.failed { OrbState::Error } else { OrbState::Idle }
}

/// Há item mais novo que o último visto. O primeiro retrato da chamada só marca o que já estava lá.
pub(super) fn fresh_done(seen: &mut Option<Option<u64>>, newest: Option<u64>) -> bool {
    seen.replace(newest).is_some_and(|before| newest > before)
}

const DOTS: usize = 104;
/// Raio, abertura em graus e pontos de cada arco, na frente e no verso.
const ARCS: [(f32, f32, usize); 3] = [(0.96, 28., 24), (0.65, 19., 17), (0.36, 8., 11)];

/// `x` e `y` em raios, para cima; `z` ordena; `r` em 64 avos do raio; `lit` puxa para a cor clara.
#[derive(Clone, Copy, Debug)]
struct Dot { x: f32, y: f32, z: f32, r: f32, a: f32, lit: f32 }

impl Dot {
    fn mix(self, to: Self, t: f32) -> Self {
        Self { x: mix(self.x, to.x, t), y: mix(self.y, to.y, t), z: mix(self.z, to.z, t), r: mix(self.r, to.r, t), a: mix(self.a, to.a, t), lit: mix(self.lit, to.lit, t) }
    }
}

/// Uma volta que desacelera quando a marca passa de frente.
fn turn(q: f32) -> f32 { let q = q.rem_euclid(1.); TAU * q - 0.72 * (TAU * q).sin() }

/// Os pontos no instante `sec`; `since` é o tempo no estado, e `level`, o volume de quem fala (0 a 1).
fn shape(state: OrbState, sec: f32, since: f32, level: f32) -> Vec<Dot> {
    let level = 0.18 + 0.82 * level.clamp(0., 1.);
    let flat = |make: &dyn Fn(usize) -> Dot| (0..DOTS).map(make).collect::<Vec<_>>();
    match state {
        OrbState::Listening => flat(&|j| {
            let inner = j >= 64;
            let (i, n) = if inner { (j - 64, 40.) } else { (j, 64.) };
            let angle = i as f32 / n * TAU;
            let wave = (0.62 * (angle * 3. + sec * 2.2).sin() + 0.38 * (angle * 7. - sec * 3.4).sin()).abs();
            let radius = if inner { 0.42 + 0.06 * level } else { 0.62 + 0.46 * level * wave };
            Dot { x: angle.cos() * radius, y: angle.sin() * radius, z: 0., r: if inner { 2.1 } else { 2.7 + 3. * level * wave },
                a: if inner { 0.5 } else { 1. }, lit: if inner { 0. } else { 0.2 + 0.8 * level * wave } }
        }),
        OrbState::Speaking => flat(&|j| {
            let (column, row) = ((j % 9) as f32, (j / 9) as f32);
            let rows = if column < 5. { 12. } else { 11. };
            let height = 0.1 + 0.95 * level * (0.4 + 0.6 * ((column + 0.5) / 9. * PI).sin()) * (0.45 + 0.55 * (sec * 6.5 - (column - 4.).abs() * 0.8).sin().abs());
            let along = row / (rows - 1.) * 2. - 1.;
            Dot { x: (column - 4.) * 0.27, y: along * height, z: 0., r: 2.9, a: 1., lit: 0.35 + 0.5 * (1. - along.abs()) }
        }),
        OrbState::Done => flat(&|j| {
            const BEND: f32 = 0.34;
            let (lane, u) = ((j % 3) as f32 - 1., (j / 3) as f32 / 34.);
            let (x, y) = if u < BEND { let v = u / BEND; (mix(-0.72, -0.2, v), mix(0.02, -0.5, v)) }
                else { let v = (u - BEND) / (1. - BEND); (mix(-0.2, 0.76, v), mix(-0.5, 0.56, v)) };
            Dot { x: x + lane * 0.055, y: y + lane * 0.065, z: 0., r: 3.2, a: 1., lit: 0.5 }
        }),
        OrbState::Unfulfilled | OrbState::Error => {
            let shake = if since < 0.6 { 0.12 * (since * 42.).sin() * (1. - since / 0.6) } else { 0. };
            flat(&|j| {
                if j < 78 {
                    let (lane, u) = ((j % 3) as f32 - 1., (j / 3) as f32 / 25.);
                    return Dot { x: lane * mix(0.13, 0.08, u) + shake, y: mix(0.95, -0.28, u), z: 0., r: 3.3, a: 1., lit: 0.5 };
                }
                let (angle, radius) = ((j - 78) as f32 * 2.4, 0.17 * ((j - 78) as f32 / 26.).sqrt());
                Dot { x: angle.cos() * radius + shake, y: -0.74 + angle.sin() * radius, z: 0., r: 3.2, a: 1., lit: 0.5 }
            })
        }
        OrbState::Muted => flat(&|j| Dot { x: mix(-1.05, 1.05, (j % 52) as f32 / 51.), y: if j < 52 { 0.05 } else { -0.05 }, z: 0., r: 3.6, a: 1., lit: 0.1 }),
        OrbState::Connecting | OrbState::Idle | OrbState::Paused | OrbState::Thinking | OrbState::Acting => sphere(state, sec),
    }
}

/// Os arcos em volume: de frente e parados, ou girando. Pensando, dois pontos de luz correm cada arco.
fn sphere(state: OrbState, sec: f32) -> Vec<Dot> {
    let (thinking, acting) = (state == OrbState::Thinking, state == OrbState::Acting);
    let (yaw, pitch, size) = match state {
        OrbState::Thinking => (turn(sec / 2.1), turn(sec / 4.2), 0.82),
        OrbState::Acting => (turn(sec / 1.1), 0.12 * (sec * 0.9).sin(), 0.4),
        OrbState::Connecting => (turn(sec / 4.2), 0.12 * (sec * 0.9).sin(), 1.),
        _ => (0.42, -0.1, 1.),
    };
    let ((sin_yaw, cos_yaw), (sin_pitch, cos_pitch)) = (yaw.sin_cos(), pitch.sin_cos());
    let mut dots = Vec::with_capacity(DOTS);
    for (arc, (radius, gap, n)) in ARCS.into_iter().enumerate() {
        for side in [1., -1.] {
            for i in 0..n {
                let u = i as f32 / (n - 1) as f32;
                let (angle, lean) = ((-gap + (180. + 2. * gap) * u) * PI / 180., radius.asin());
                let (x, y, z) = (lean.sin() * angle.cos(), lean.sin() * angle.sin(), lean.cos() * side);
                let (x, z) = (x * cos_yaw + z * sin_yaw, -x * sin_yaw + z * cos_yaw);
                let (y, z) = (y * cos_pitch - z * sin_pitch, y * sin_pitch + z * cos_pitch);
                let depth = ((z + 1.) / 2.).clamp(0., 1.);
                let mut r = 1.5 + 2.2 * depth;
                let mut glow = 0.;
                if thinking {
                    let way = if arc % 2 == 1 { -1. } else { 1. };
                    let along = if side > 0. { u / 2. } else { 1. - u / 2. };
                    let head = sec * 0.42 * way + arc as f32 * 0.31;
                    glow = [0., 0.5].into_iter().map(|half| (-((head + half - along) * way).rem_euclid(1.) * 8.).exp()).fold(0., f32::max);
                    r *= 0.6 + 1.15 * glow;
                }
                dots.push(Dot { x: x * size, y: y * size, z, r: if acting { r * 0.8 } else { r },
                    a: if thinking { 0.6 + 0.4 * glow } else { 1. } * (0.22 + 0.78 * depth), lit: (0.5 * depth * depth + glow * 0.6).clamp(0., 1.) });
            }
        }
    }
    dots
}

#[derive(Clone, Copy)]
enum Tone { Voice, You, Good, Warn, Quiet }

/// Cores da orbe, da marca, iguais em todo tema: a de base e a clara de cada tom, no escuro e no claro.
fn colors(tone: Tone) -> (Hsla, Hsla) {
    let (base, lit) = match (tone, theme::is_dark()) {
        (Tone::Voice, true) => (0x5cacff, 0xe2f2ff), (Tone::Voice, false) => (0x3460e0, 0x1c38b0),
        (Tone::You, true) => (0x9296fc, 0xe8e8ff), (Tone::You, false) => (0x6062d6, 0x3e40a8),
        (Tone::Good, true) => (0x54d692, 0xceffe2), (Tone::Good, false) => (0x16844a, 0x0e5c32),
        (Tone::Warn, true) => (0xffb048, 0xffe4b0), (Tone::Warn, false) => (0xc8700c, 0x964e00),
        (Tone::Quiet, true) => (0x807e8e, 0xa5a3b2), (Tone::Quiet, false) => (0x8a8896, 0x6e6c7a),
    };
    (rgb(base).into(), rgb(lit).into())
}

/// A luz que corre: a do tom da voz.
pub(super) fn light_color() -> Hsla { let (base, lit) = colors(Tone::Voice); if theme::is_dark() { lit } else { base } }

/// Um instante da orbe.
#[derive(Clone, Copy, Debug)]
pub(crate) struct OrbPose {
    pub state: OrbState,
    /// A forma de antes e quanto da troca já passou (0 a 1).
    pub from: Option<(OrbState, f32)>,
    pub sec: f32,
    pub since: f32,
    pub level: f32,
}

impl OrbPose {
    /// Parada, para o movimento reduzido e a janela sem foco.
    pub(crate) fn still(state: OrbState) -> Self { Self { state, from: None, sec: 1.1, since: 99., level: 0.35 } }
}

fn disc(center: Point<Pixels>, radius: f32) -> Bounds<Pixels> { Bounds::centered_at(center, size(px(radius * 2.), px(radius * 2.))) }

pub(super) fn paint_orb(center: Point<Pixels>, radius: f32, pose: &OrbPose, window: &mut Window) {
    paint_in(center, radius, pose, theme::is_dark(), colors, window);
}

/// Em repouso, na cor que a pessoa escolheu: o personagem do Assistente do Hangar. `dark` é o do fundo em que ela está.
pub(crate) fn paint_rest(center: Point<Pixels>, radius: f32, accent: u32, dark: bool, window: &mut Window) {
    let base: Hsla = rgb(accent).into();
    let lit = Hsla { l: if dark { mix(base.l, 1., 0.75) } else { base.l * 0.6 }, ..base };
    paint_in(center, radius, &OrbPose::still(OrbState::Idle), dark, |_| (base, lit), window);
}

fn paint_in(center: Point<Pixels>, radius: f32, pose: &OrbPose, dark: bool, colors: impl Fn(Tone) -> (Hsla, Hsla), window: &mut Window) {
    let (mut base, mut lit) = colors(pose.state.tone());
    let mut dots = shape(pose.state, pose.sec, pose.since, pose.level);
    let glow_of = |state: OrbState| match state { OrbState::Muted => 0.15, OrbState::Acting => 1.5, _ => 1. };
    let mut glow = glow_of(pose.state);
    if let Some((from, t)) = pose.from {
        let (old_base, old_lit) = colors(from.tone());
        (base, lit) = (old_base.blend(base.alpha(t)), old_lit.blend(lit.alpha(t)));
        glow = mix(glow_of(from), glow, t);
        dots = shape(from, pose.sec, 99., pose.level).into_iter().zip(dots).map(|(old, new)| old.mix(new, t)).collect();
    }
    let glow = glow * if dark { 0.3 } else { 0.13 };
    window.paint_drop_shadows(disc(center, radius * 0.6), Corners::all(px(radius * 0.6)), &[halo(base.alpha(glow), radius * 0.45, 0., 0.)]);
    dots.sort_by(|a, b| a.z.total_cmp(&b.z));
    for dot in dots {
        let at = center + point(px(dot.x * radius * 0.94), px(-dot.y * radius * 0.94));
        working_orb::paint_dot(at, (dot.r * radius / 64.).max(0.35), base.blend(lit.alpha(dot.lit)).opacity(dot.a.clamp(0., 1.)), window);
    }
    let ring = (pose.since - 0.1) / 0.6;
    if pose.state == OrbState::Done && ring > 0. && ring < 1. {
        let r = radius * (0.85 + 0.4 * motion::ease_out(ring));
        window.paint_quad(quad(disc(center, r), px(r), transparent_black(), px(2.4), base.alpha((1. - ring) * 0.8), BorderStyle::Solid));
    }
}

/// Só o desenho, numa caixa de `side` px: a novidade o mostra fora da chamada.
pub(crate) fn orb_face(side: f32, pose: OrbPose) -> impl IntoElement {
    canvas(|_, _, _| {}, move |bounds, _, window, _| paint_orb(bounds.center(), side * 0.42, &pose, window)).size(px(side)).flex_shrink_0()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    const ALL: [OrbState; 11] = [OrbState::Connecting, OrbState::Idle, OrbState::Listening, OrbState::Thinking, OrbState::Speaking, OrbState::Acting,
        OrbState::Done, OrbState::Unfulfilled, OrbState::Muted, OrbState::Paused, OrbState::Error];

    #[test]
    fn the_state_follows_what_matters_most_to_the_person() {
        let live = OrbFacts { live: true, ..Default::default() };
        let state = |facts: OrbFacts| orb_state(&facts);
        assert_eq!(state(OrbFacts::default()), OrbState::Connecting);
        assert_eq!(state(OrbFacts { failed: true, ..Default::default() }), OrbState::Error, "a chamada que não subiu diz por quê");
        assert_eq!(state(live), OrbState::Idle);
        assert_eq!(state(OrbFacts { you_speak: true, ..live }), OrbState::Listening);
        assert_eq!(state(OrbFacts { you_speak: true, muted: true, ..live }), OrbState::Muted, "silenciada não finge que ouve");
        assert_eq!(state(OrbFacts { voice_speaks: true, muted: true, ..live }), OrbState::Speaking);
        assert_eq!(state(OrbFacts { activity: CallActivity::Searching, ..live }), OrbState::Thinking);
        assert_eq!(state(OrbFacts { activity: CallActivity::Working, muted: true, ..live }), OrbState::Acting);
        assert_eq!(state(OrbFacts { stalled: true, ..live }), OrbState::Thinking);
        assert_eq!(state(OrbFacts { paused: true, activity: CallActivity::Thinking, ..live }), OrbState::Paused);
        assert_eq!(state(OrbFacts { done: true, voice_speaks: true, ..live }), OrbState::Done);
        assert_eq!(state(OrbFacts { done: true, lighting: true, ..live }), OrbState::Acting, "a luz vai antes do certo");
        assert_eq!(state(OrbFacts { doing: true, voice_speaks: true, ..live }), OrbState::Acting, "a ação aparece desde o começo");
        assert_eq!(state(OrbFacts { doing: true, done: true, ..live }), OrbState::Done, "a anterior terminou e outra já corre");
        assert_eq!(state(OrbFacts { unfulfilled: true, done: true, voice_speaks: true, ..live }), OrbState::Unfulfilled);
        assert_eq!(state(OrbFacts { failed: true, ..live }), OrbState::Error);
        assert_eq!(state(OrbFacts { failed: true, muted: true, ..live }), OrbState::Muted, "a falha da ação não esconde o microfone fechado");
        assert_eq!(state(OrbFacts { failed: true, you_speak: true, ..live }), OrbState::Listening);
        assert_eq!(state(OrbFacts { failed: true, voice_speaks: true, ..live }), OrbState::Speaking);
    }

    #[test]
    fn only_items_after_the_first_snapshot_count_as_just_done() {
        let mut seen = None;
        assert!(!fresh_done(&mut seen, Some(4)), "já estava feito quando a chamada abriu aqui");
        assert!(!fresh_done(&mut seen, Some(4)));
        assert!(fresh_done(&mut seen, Some(5)));
        let mut empty = None;
        assert!(!fresh_done(&mut empty, None));
        assert!(fresh_done(&mut empty, Some(0)), "o primeiro da chamada conta");
    }

    #[test]
    fn every_shape_has_the_same_dots_inside_the_orb() {
        for state in ALL {
            for sec in [0., 0.7, 3.3, 61.] {
                let dots = shape(state, sec, sec, 1.);
                assert_eq!(dots.len(), DOTS, "{state:?}: a troca de forma liga ponto a ponto");
                assert!(dots.iter().all(|d| d.x.is_finite() && d.y.is_finite() && d.x.hypot(d.y) < 1.5 && (0. ..=1.).contains(&d.a)), "{state:?}");
            }
        }
    }

    #[test]
    fn what_does_not_move_is_the_same_drawing_later() {
        for state in ALL.into_iter().filter(|state| !state.moves()) {
            let (now, later) = (shape(state, 1., 5., 0.), shape(state, 9., 13., 1.));
            assert!(now.iter().zip(&later).all(|(a, b)| a.x == b.x && a.y == b.y && a.r == b.r), "{state:?}");
        }
    }
}
