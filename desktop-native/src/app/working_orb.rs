// A bolinha da linha "trabalhando": os arcos da marca feitos de pontos, em volume, com um movimento por atividade.
// O mesmo desenho do celular (`mobile/src/ui/orbFrame.ts`), conferido pelos quadros de `workingOrb.fixtures.json`.
//
// A projeção, o cubo que se resolve e as ondas são adaptados do Thinking Orbs (github.com/Jakubantalik/thinking-orbs),
// sob esta licença:
//
//   MIT License
//
//   Copyright (c) 2026 Jakub Antalik
//
//   Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
//   documentation files (the "Software"), to deal in the Software without restriction, including without limitation
//   the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and
//   to permit persons to whom the Software is furnished to do so, subject to the following conditions:
//
//   The above copyright notice and this permission notice shall be included in all copies or substantial portions of
//   the Software.
//
//   THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO
//   THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
//   AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF
//   CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS
//   IN THE SOFTWARE.
use gpui_kit::*;
use std::{cell::Cell, f64::consts::{FRAC_PI_2, PI, TAU}, rc::Rc, time::{Duration, Instant}};
use crate::{api::dto::ToolFamily, theme};
use super::chrome::{keyed_view, lit_letters, motion_allowed, pulse};

/// Lado da bolinha: abaixo disso os pontos se juntam e o volume some.
pub const ORB: f32 = 20.;
const SIDE: f64 = ORB as f64;
/// Raio, abertura em graus e pontos de cada arco, na frente e no verso.
const ARCS: [(f64, f64, usize); 2] = [(0.96, 28., 13), (0.5, 14., 7)];
/// Uma volta na horizontal; a vertical leva o dobro.
const TURN: f64 = 3.8;
/// Uma passada da luz pelo ícone e pela palavra.
const LIGHT_PASS: f64 = 2.6;
/// Meia largura da luz no texto, em px.
const LIGHT_HALF: f32 = 38.;
/// Troca de atividade: os pontos andam do desenho antigo para o novo.
const SWITCH: f64 = 0.55;

/// O que a sessão faz agora, em cinco movimentos.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrbActivity { Think, Search, Edit, Run, Write }

impl OrbActivity {
    /// A ferramenta em uso vence; sem ela, o raciocínio ao vivo e a resposta chegando. O que não se conhece é "pensando".
    pub fn of(tool: Option<ToolFamily>, thinking: bool, writing: bool) -> Self {
        match tool {
            Some(ToolFamily::Read | ToolFamily::Search | ToolFamily::Web) => Self::Search,
            Some(ToolFamily::Edit | ToolFamily::Create) => Self::Edit,
            Some(ToolFamily::Run) => Self::Run,
            Some(ToolFamily::Agent | ToolFamily::Mcp | ToolFamily::Other) => Self::Think,
            None if writing && !thinking => Self::Write,
            None => Self::Think,
        }
    }

    /// Ritmo do movimento próprio e do giro.
    fn rates(self) -> (f64, f64) {
        match self {
            Self::Think => (3.9, 1.), Self::Search => (2.665, 1.1), Self::Edit => (1.95, 0.8),
            Self::Run => (3.998, 1.3), Self::Write => (3.12, 0.9),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Dot { x: f64, y: f64, z: f64, r: f64, white: f64, a: f64, l: f64, arc: usize }

impl Dot {
    fn mix(self, to: Self, t: f64) -> Self {
        let m = |a: f64, b: f64| a + (b - a) * t;
        Self { x: m(self.x, to.x), y: m(self.y, to.y), z: m(self.z, to.z), r: m(self.r, to.r), white: m(self.white, to.white),
            a: m(self.a, to.a), l: m(self.l, to.l), arc: to.arc }
    }
}

type P3 = [f64; 3];

fn rotate_x(p: P3, angle: f64) -> P3 { let (s, c) = angle.sin_cos(); [p[0], p[1] * c - p[2] * s, p[1] * s + p[2] * c] }
fn rotate_y(p: P3, angle: f64) -> P3 { let (s, c) = angle.sin_cos(); [p[0] * c + p[2] * s, p[1], -p[0] * s + p[2] * c] }
fn rotate_z(p: P3, angle: f64) -> P3 { let (s, c) = angle.sin_cos(); [p[0] * c - p[1] * s, p[0] * s + p[1] * c, p[2]] }

/// Uma volta inteira que desacelera quando a marca passa de frente.
fn full_turn(q: f64) -> f64 { let q = q.rem_euclid(1.); TAU * (q - 0.6 * (TAU * q).sin() / TAU) }

/// Viradas do cubo: eixo, faixa que gira e sentido.
const MOVES: [(usize, f64, f64, f64); 7] = [(0, 0.5, 1.01, -1.), (2, -0.5, 0., 1.), (2, -1., -0.5, -1.), (2, -0.5, 0., 1.),
    (1, -1., -0.5, 1.), (1, -0.5, 0., 1.), (2, 0.5, 1.01, 1.)];
const SLOT: f64 = 0.42;
const REST: f64 = 2.2;

/// Quanto de cada virada está feito e qual está em curso: embaralha, desfaz na ordem inversa e descansa montado.
fn solve(t: f64) -> ([f64; 7], Option<usize>) {
    let n = MOVES.len();
    let turning = 2. * n as f64 * SLOT;
    let t = (t - 1.6).rem_euclid(turning + REST);
    let mut done = [0.; 7];
    if t >= turning { return (done, None); }
    let slot = (t / SLOT) as usize;
    let eased = 1. - (1. - ((t - slot as f64 * SLOT) / SLOT / 0.7).min(1.)).powi(3);
    let (active, amount) = if slot < n { (slot, eased) } else { (2 * n - 1 - slot, 1. - eased) };
    done[..active].fill(1.);
    done[active] = amount;
    (done, Some(active))
}

fn cube(mut p: P3, done: &[f64; 7], active: Option<usize>) -> (P3, bool) {
    let mut hot = false;
    for (i, &(axis, lo, hi, way)) in MOVES.iter().enumerate() {
        if done[i] <= 0. || p[axis] < lo || p[axis] >= hi { continue; }
        hot |= active == Some(i);
        let angle = way * FRAC_PI_2 * done[i];
        p = match axis { 0 => rotate_x(p, angle), 1 => rotate_y(p, angle), _ => rotate_z(p, angle) };
    }
    (p, hot)
}

/// Os pontos no instante `sec`, numa caixa de `ORB` px. `light` é onde está a luz, em lados da caixa desde a borda esquerda.
fn frame(activity: OrbActivity, sec: f64, light: Option<f64>) -> Vec<Dot> {
    let (own, spin) = activity.rates();
    let et = sec * own;
    let half = SIDE / 2.;
    let scale = (SIDE / 300.).powf(0.6);
    let (st, ct) = (0.1 + 0.07 * (sec * 0.7).sin()).sin_cos();
    let (done, active) = if activity == OrbActivity::Edit { solve(et * 0.8) } else { ([0.; 7], None) };
    let (yaw, pitch) = (full_turn(sec * spin / TURN), full_turn(sec * spin / (2. * TURN)));
    let mut dots = Vec::with_capacity(2 * ARCS.iter().map(|arc| arc.2).sum::<usize>());
    for (k, &(radius, gap, n)) in ARCS.iter().enumerate() {
        let kf = k as f64;
        for side in [1., -1.] {
            for i in 0..n {
                let u = i as f64 / (n - 1) as f64;
                let a = (-gap + (180. + 2. * gap) * u) * PI / 180.;
                let (mut col, mut rad, mut grow, mut ink, mut alpha) = (radius.asin(), 1., 0., 0., 1.);
                match activity {
                    OrbActivity::Run => {
                        let ring = (2. - kf) * 2.2;
                        let w = 0.62 * (et * 2.1 - ring * 0.95).sin() + 0.38 * (et * 1.27 + ring * 0.6).sin();
                        rad = 0.92 + 0.13 * w;
                        (grow, ink) = (0.45 * w.max(0.), 0.12 * w.max(0.));
                    }
                    OrbActivity::Write => {
                        let w = 0.16 * (a * 3. - et * 1.7 + kf * 0.8).sin() + 0.07 * (a * 5. + et * 1.1).sin();
                        col = (col + w * 0.8).max(0.05);
                        grow = 1.4 * w.max(0.);
                    }
                    _ => {}
                }
                let mut p = [col.sin() * a.cos() * rad, col.sin() * a.sin() * rad, col.cos() * side * rad];
                if activity == OrbActivity::Edit {
                    let hot;
                    (p, hot) = cube(p, &done, active);
                    if hot { (grow, ink) = (0.18, 0.14); }
                }
                let p = rotate_x(rotate_y(p, yaw), pitch);
                let (x, y, z) = (half + p[0] * half * 0.86, half + SIDE * 0.01 - (p[1] * ct - p[2] * st) * half * 0.86, p[1] * st + p[2] * ct);
                let depth = ((z + 1.) / 2.).clamp(0., 1.);
                let mut r = (0.6 + 1.7 * depth) * 2. * 1.12;
                match activity {
                    // Dois cometas correm cada arco, um arco para cada lado.
                    OrbActivity::Think => {
                        let way = if k % 2 == 1 { -1. } else { 1. };
                        let along = if side > 0. { u / 2. } else { 1. - u / 2. };
                        let head = et * 0.085 * way + kf * 0.31;
                        let glow = [0., 0.5].into_iter().map(|half| (-((head + half - along) * way).rem_euclid(1.) * 9.).exp()).fold(0., f64::max);
                        r *= 0.68 + glow;
                        alpha = 0.72 + 0.28 * glow;
                        ink = 0.12 * glow;
                    }
                    // Um facho varre a volta.
                    OrbActivity::Search => {
                        let (s, c) = (p[0].atan2(p[2]) - et * 1.5).sin_cos();
                        let beam = (-s.atan2(c).powi(2) / 0.2).exp() * (z + 0.15).max(0.);
                        r *= 0.84 + 0.7 * beam.min(1.);
                        alpha = 0.68 + 0.32 * beam.min(1.);
                        ink = 0.1 * beam;
                    }
                    _ => {}
                }
                let l = light.map_or(0., |light| (-((x / SIDE - light) / 0.17).powi(2)).exp());
                dots.push(Dot { x, y, z, l, r: (r * (1. + grow) * (1. + 0.42 * l) * scale).max(0.26),
                    white: (0.6 - 0.54 * depth - ink - 0.34 * l).clamp(0., 1.), a: alpha + (1. - alpha) * l, arc: k });
            }
        }
    }
    dots
}

/// Quanto o ponto puxa para a cor clara e a opacidade dele: perto é mais claro, e a luz vence.
fn tone(dot: &Dot) -> (f32, f32) {
    let near = (1. - dot.white / 0.62).clamp(0., 1.);
    ((0.42 * near * near).max(0.95 * dot.l) as f32, (dot.a * (0.3 + 0.7 * near)).clamp(0., 1.) as f32)
}

/// As cores do logo correndo pelos arcos, da esquerda para a direita, no passo da luz. O arco de dentro vai um tom à frente.
fn flowing(arcs: [Hsla; 3], dot: &Dot, sec: f64) -> Hsla {
    let at = (dot.x / SIDE * 0.9 + dot.arc as f64 * 0.7 - 3. * sec / (2. * LIGHT_PASS)).rem_euclid(3.);
    let (from, t) = (at as usize % 3, at.fract());
    arcs[from].blend(arcs[(from + 1) % 3].alpha((t * t * (3. - 2. * t)) as f32))
}

/// Um ponto redondo. Caminho, não `paint_quad`: o quad encaixa no pixel da tela, e um ponto deste tamanho tremeria ao andar.
pub(crate) fn paint_dot(center: Point<Pixels>, r: f32, color: Hsla, window: &mut Window) {
    const SIDES: usize = 12;
    static CIRCLE: std::sync::LazyLock<[(f32, f32); SIDES]> = std::sync::LazyLock::new(|| std::array::from_fn(|i| (i as f32 / SIDES as f32 * std::f32::consts::TAU).sin_cos()));
    let mut path = PathBuilder::fill();
    path.add_polygon(&CIRCLE.map(|(s, c)| center + point(px(r * c), px(r * s))), true);
    if let Ok(path) = path.build() { window.paint_path(path, color); }
}

fn paint_dots(origin: Point<Pixels>, dots: &[Dot], colors: (Hsla, Hsla), flow: Option<([Hsla; 3], f64)>, window: &mut Window) {
    for dot in dots {
        let (lit, alpha) = tone(dot);
        let color = flow.map_or_else(|| colors.0.blend(colors.1.alpha(lit)), |(arcs, sec)| flowing(arcs, dot, sec));
        paint_dot(origin + point(px(dot.x as f32), px(dot.y as f32)), dot.r as f32, color.opacity(alpha), window);
    }
}

/// Onde a luz está, em px desde a borda esquerda da bolinha: entra e sai por fora de um conjunto que acaba em `end`.
fn light_x(sec: f64, end: f32) -> f32 { -40. + (sec / LIGHT_PASS).fract() as f32 * (end + 90.) }

/// Medidas da palavra ao lado da bolinha.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrbLabelStyle { pub gap: f32, pub size: f32, pub weight: FontWeight }

/// Bolinha e palavra numa view só, no relógio comum: a mesma luz atravessa as duas. Fora da área visível para de pedir
/// quadro; com movimento reduzido fica de frente e parada, com o texto sem luz.
#[derive(IntoElement)]
pub struct OrbLabel { key: ElementId, activity: OrbActivity, text: SharedString, style: OrbLabelStyle }

impl OrbLabel {
    pub fn new(key: impl Into<ElementId>, activity: OrbActivity, text: SharedString, style: OrbLabelStyle) -> Self {
        Self { key: key.into(), activity, text, style }
    }
}

struct OrbLabelView {
    activity: OrbActivity,
    /// A atividade de antes e quando ela saiu.
    previous: Option<(OrbActivity, Instant)>,
    text: SharedString,
    style: OrbLabelStyle,
    born: Instant,
    visible: Rc<Cell<bool>>,
    /// Largura da palavra no último desenho: a luz vai até o fim dela.
    text_width: Rc<Cell<f32>>,
}

impl Render for OrbLabelView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let still = cx.reduce_motion();
        let sec = if still { 0. } else { self.born.elapsed().as_secs_f64() };
        let text_at = ORB + self.style.gap;
        let text_width = self.text_width.get();
        let light = (!still).then(|| light_x(sec, text_at + text_width));
        let place = light.map(|x| f64::from(x) / SIDE);
        let mut dots = frame(self.activity, sec, place);
        // Sem relógio (janela sem foco, desenho por software) este é o único quadro da troca: já sai no desenho novo.
        if motion_allowed(cx) && let Some((previous, left)) = self.previous {
            let t = left.elapsed().as_secs_f64() / SWITCH;
            if t < 1. {
                let t = t * t * (3. - 2. * t);
                dots = frame(previous, sec, place).into_iter().zip(dots).map(|(from, to)| from.mix(to, t)).collect();
            }
        }
        dots.sort_by(|a, b| a.z.total_cmp(&b.z));
        // Em repouso a palavra fica no tom apagado: com o contraste do texto alto o secundário encosta no claro e a luz some.
        let base = if theme::classic() { theme::accent_text() } else if still { theme::muted() } else { theme::faint() };
        // Tema com as cores do logo: elas passam pela bolinha, e a luz da palavra é o destaque.
        let arcs = theme::logo_arcs(theme::accent(), true);
        let flow = (arcs[1] != arcs[0] || arcs[2] != arcs[0]).then_some((arcs, sec));
        let base = if flow.is_some() { theme::muted() } else { base };
        let lit = if flow.is_some() { theme::accent() } else { theme::text() };
        let highlights = light.map(|light| lit_letters(&self.text, base, lit, |x| 1. - (text_at + x * text_width - light).abs() / LIGHT_HALF))
            .unwrap_or_default();
        let (visible, measured) = (self.visible.clone(), self.text_width.clone());
        let colors = (theme::accent(), lit);
        div().size_full().min_w_0().flex().items_center().gap(px(self.style.gap))
            .child(div().size(px(ORB)).flex_shrink_0().child(canvas(
                move |bounds, window, _| visible.set(window.content_mask().bounds.intersects(&bounds)),
                move |bounds, _, window, _| paint_dots(bounds.origin, &dots, colors, flow, window),
            ).size_full()))
            .child(div().relative().min_w_0().text_size(px(self.style.size)).font_weight(self.style.weight).text_color(base)
                .child(div().min_w_0().truncate().child(StyledText::new(self.text.clone()).with_highlights(highlights)))
                .child(canvas(move |bounds, _, _| measured.set(f32::from(bounds.size.width)), |_, _, _, _| {}).absolute().inset_0()))
    }
}

impl RenderOnce for OrbLabel {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (activity, text, style) = (self.activity, self.text, self.style);
        let view = keyed_view(self.key, window, cx, |cx| {
            pulse(Duration::ZERO, |view: &OrbLabelView| view.visible.get(), cx);
            OrbLabelView { activity, previous: None, text: text.clone(), style, born: Instant::now(), visible: Rc::new(Cell::new(true)),
                text_width: Rc::default() }
        });
        view.update(cx, |view, cx| {
            if view.activity != activity { view.previous = Some((view.activity, Instant::now())); view.activity = activity; cx.notify(); }
            if view.text != text || view.style != style { view.text = text; view.style = style; cx.notify(); }
        });
        view.cached(StyleRefinement::default().size_full())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob traz o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    fn activity(name: &str) -> OrbActivity {
        match name {
            "think" => OrbActivity::Think, "search" => OrbActivity::Search, "edit" => OrbActivity::Edit,
            "run" => OrbActivity::Run, "write" => OrbActivity::Write, other => panic!("atividade {other}"),
        }
    }

    /// Os quadros do mock aprovado, os mesmos que o celular confere.
    #[test]
    fn frames_match_the_approved_drawing() {
        let all: serde_json::Value = serde_json::from_str(include_str!("../../../packages/core/src/workingOrb.fixtures.json")).unwrap();
        for case in all["cases"].as_array().unwrap() {
            let name = case["activity"].as_str().unwrap();
            let dots = frame(activity(name), case["sec"].as_f64().unwrap(), case["light"].as_f64());
            for want in case["dots"].as_array().unwrap() {
                let dot = dots[want["i"].as_u64().unwrap() as usize];
                for (field, got) in [("x", dot.x), ("y", dot.y), ("z", dot.z), ("r", dot.r), ("white", dot.white), ("a", dot.a), ("l", dot.l)] {
                    let want_field = want[field].as_f64().unwrap();
                    assert!((got - want_field).abs() < 1e-4, "{name} {} {field}: {got} != {want_field}", case["sec"]);
                }
            }
        }
    }

    /// A regra que o celular também confere.
    #[test]
    fn the_activity_follows_the_shared_rule() {
        let all: serde_json::Value = serde_json::from_str(include_str!("../../../packages/core/src/workingOrb.fixtures.json")).unwrap();
        for case in all["activities"].as_array().unwrap() {
            let tool: Option<ToolFamily> = serde_json::from_value(case["tool"].clone()).unwrap();
            let want = activity(case["activity"].as_str().unwrap());
            assert_eq!(OrbActivity::of(tool, false, case["writing"].as_bool().unwrap()), want, "{case}");
        }
    }

    #[test]
    fn live_thinking_wins_over_the_answer_but_not_over_the_tool() {
        assert_eq!(OrbActivity::of(None, true, true), OrbActivity::Think);
        assert_eq!(OrbActivity::of(Some(ToolFamily::Run), true, true), OrbActivity::Run);
    }

    #[test]
    fn the_light_enters_before_the_orb_and_leaves_after_the_word() {
        assert_eq!(light_x(0., 120.), -40.);
        assert!(light_x(LIGHT_PASS * 0.999, 120.) > 120. + LIGHT_HALF);
    }
}
