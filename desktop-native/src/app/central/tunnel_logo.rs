//! Logo do Hangar em Túnel 3D (três arcos concêntricos de `assets/brand/icon.svg` em partículas 3D).
//! Vive numa view própria (`chrome::keyed_view`), a ~30 fps. Uma view suja redesenha as que a contêm: na Central ele é
//! posto fora da área guardada (`tunnel_slot`). Para sozinho fora da tela, sem foco, com movimento reduzido ou quando
//! pausado pela pessoa.
use super::chrome;
use crate::theme;
use gpui_kit::*;
use std::{
    cell::Cell,
    rc::Rc,
    sync::OnceLock,
    time::Instant,
};

#[derive(Clone, Copy)]
struct ArcSpec {
    radius: f32,
    start_deg: f32,
    end_deg: f32,
    z_base: f32,
    count: usize,
    tube: f32,
}

/// Geometria dos três arcos concêntricos de `assets/brand/icon.svg`, projetados com profundidade em túnel.
const ARCS: [ArcSpec; 3] = [
    ArcSpec { radius: 0.94, start_deg: 150., end_deg: 390., z_base: 0.28, count: 112, tube: 0.048 },
    ArcSpec { radius: 0.65, start_deg: 162., end_deg: 378., z_base: 0.00, count: 82, tube: 0.044 },
    ArcSpec { radius: 0.37, start_deg: 174., end_deg: 366., z_base: -0.28, count: 56, tube: 0.038 },
];

#[derive(Clone, Copy)]
struct Particle {
    arc_idx: u8,
    u: f32,
    x: f32,
    y: f32,
    z: f32,
    size: f32,
    phase: f32,
}

fn particles() -> &'static [Particle] {
    static CLOUD: OnceLock<Vec<Particle>> = OnceLock::new();
    CLOUD.get_or_init(|| {
        let mut out = Vec::with_capacity(250);
        for (arc_idx, arc) in ARCS.iter().enumerate() {
            let a0 = arc.start_deg.to_radians();
            let a1 = arc.end_deg.to_radians();
            for i in 0..arc.count {
                let u = i as f32 / (arc.count.saturating_sub(1).max(1) as f32);
                let ang = a0 + u * (a1 - a0);
                // Distribuição volumétrica determinística ao redor do arco (ângulo áureo).
                let ring_a = (i as f32 * 2.399_963_1) % std::f32::consts::TAU;
                let h1 = ((i * 37) % 100) as f32 / 100.;
                let h2 = ((i * 53) % 100) as f32 / 100.;
                let jitter_r = ring_a.cos() * arc.tube * (0.4 + h1 * 0.6);
                let jitter_z = ring_a.sin() * arc.tube * 1.4;
                let rr = arc.radius + jitter_r;
                out.push(Particle {
                    arc_idx: arc_idx as u8,
                    u,
                    x: ang.cos() * rr,
                    y: ang.sin() * rr + 0.11,
                    z: arc.z_base + jitter_z,
                    size: 0.72 + h2 * 0.88,
                    phase: u * std::f32::consts::TAU + arc_idx as f32 * 1.4,
                });
            }
        }
        out
    })
}

/// Estado cinético do Túnel 3D: acompanha o estado real da frota/voz na Central.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct TunnelLook {
    pub color: Hsla,
    /// Falso em aviso e voz: os três arcos ficam em `color`.
    pub own_colors: bool,
    pub speed: f32,
    pub pulse: f32,
    pub paused: bool,
}

#[derive(IntoElement)]
pub(crate) struct TunnelLogo {
    key: ElementId,
    width: f32,
    height: f32,
    look: TunnelLook,
}

impl TunnelLogo {
    pub(crate) fn new(key: impl Into<ElementId>, width: f32, height: f32, look: TunnelLook) -> Self {
        Self { key: key.into(), width, height, look }
    }
}

struct TunnelLogoView {
    width: f32,
    height: f32,
    look: TunnelLook,
    arcs: [Hsla; 3],
    t: f32,
    last: Instant,
    hover_yaw: f32,
    hover_pitch: f32,
    cur_yaw: f32,
    cur_pitch: f32,
    visible: Rc<Cell<bool>>,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl TunnelLogoView {
    fn awake(&self) -> bool {
        self.visible.get() && !self.look.paused
    }
}

impl Render for TunnelLogoView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let dt = now.saturating_duration_since(self.last).as_secs_f32().min(0.05);
        self.last = now;
        let moving = chrome::motion_allowed(cx) && !self.look.paused;
        if moving {
            self.t += dt * self.look.speed;
        }
        let target_yaw = self.hover_yaw + if moving { (self.t * 0.7).sin() * 0.34 } else { 0.14 };
        let target_pitch = self.hover_pitch + if moving { (self.t * 0.5).cos() * 0.16 } else { 0.06 };
        self.cur_yaw += (target_yaw - self.cur_yaw) * 0.12;
        self.cur_pitch += (target_pitch - self.cur_pitch) * 0.12;

        let (t, yaw, pitch, look) = (self.t, self.cur_yaw, self.cur_pitch, self.look);
        let (visible, bounds_cell) = (self.visible.clone(), self.bounds.clone());
        let hover_bounds = self.bounds.clone();

        div()
            .id("central-tunnel-logo")
            .w(px(self.width))
            .h(px(self.height))
            .flex_shrink_0()
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                if let Some(b) = hover_bounds.get() {
                    let w = f32::from(b.size.width).max(1.);
                    let h = f32::from(b.size.height).max(1.);
                    let nx = ((f32::from(event.position.x - b.origin.x) / w) * 2. - 1.).clamp(-1., 1.);
                    let ny = ((f32::from(event.position.y - b.origin.y) / h) * 2. - 1.).clamp(-1., 1.);
                    this.hover_yaw = nx * 0.58;
                    this.hover_pitch = -ny * 0.38;
                    if this.look.paused { cx.notify(); }
                }
            }))
            .on_hover(cx.listener(|this, inside: &bool, _, cx| {
                if !*inside {
                    this.hover_yaw = 0.;
                    this.hover_pitch = 0.;
                    if this.look.paused { cx.notify(); }
                }
            }))
            .child(
                canvas(
                    move |bounds, window, _| {
                        visible.set(window.content_mask().bounds.intersects(&bounds));
                        bounds_cell.set(Some(bounds));
                    },
                    move |bounds, _, window, _| paint_tunnel(bounds, t, yaw, pitch, look, window),
                )
                .size_full(),
            )
    }
}

impl RenderOnce for TunnelLogo {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (width, height, look) = (self.width, self.height, self.look);
        // Parado ele não se redesenha sozinho: tema que muda só as cores dos arcos precisa avisar.
        let arcs = theme::logo_arcs(look.color, look.own_colors);
        let view = chrome::keyed_view(self.key, window, cx, |cx| {
            chrome::pulse_every(chrome::SMOOTH_TICK, TunnelLogoView::awake, true, cx);
            TunnelLogoView {
                width,
                height,
                look,
                arcs,
                t: 0.,
                last: Instant::now(),
                hover_yaw: 0.,
                hover_pitch: 0.,
                cur_yaw: 0.14,
                cur_pitch: 0.06,
                visible: Rc::new(Cell::new(true)),
                bounds: Rc::new(Cell::new(None)),
            }
        });
        view.update(cx, |view, cx| {
            if view.width != width || view.height != height || view.look != look || view.arcs != arcs {
                (view.width, view.height, view.look, view.arcs) = (width, height, look, arcs);
                cx.notify();
            }
        });
        view.cached(StyleRefinement::default().w(px(width)).h(px(height)))
    }
}

#[derive(Clone, Copy)]
struct Projected {
    x: f32,
    y: f32,
    z: f32,
    size: f32,
    arc_idx: u8,
    wave: f32,
}

fn paint_tunnel(bounds: Bounds<Pixels>, t: f32, yaw: f32, pitch: f32, look: TunnelLook, window: &mut Window) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    if w <= 1. || h <= 1. { return; }

    let cx = f32::from(bounds.origin.x) + w * 0.5;
    let cy = f32::from(bounds.origin.y) + h * 0.50;
    let scale = w.min(h) * 0.39;

    // Brilho suave e contido no núcleo do portal, sem borda de disco marcada.
    for (radius_mul, alpha) in [
        (1.05_f32, 0.014_f32),
        (0.84, 0.018),
        (0.66, 0.022),
        (0.48, 0.028),
        (0.32, 0.034),
    ] {
        let r = scale * radius_mul;
        let glow_bounds = Bounds {
            origin: point(px(cx - r), px(cy - r)),
            size: size(px(r * 2.), px(r * 2.)),
        };
        window.paint_quad(fill(glow_bounds, look.color.opacity(alpha)).corner_radii(px(r)));
    }

    let (cos_y, sin_y) = (yaw.cos(), yaw.sin());
    let (cos_x, sin_x) = (pitch.cos(), pitch.sin());

    let cloud = particles();
    let mut projected: Vec<Projected> = Vec::with_capacity(cloud.len());
    for p in cloud {
        let breath = 1. + (t * 2.2 + p.phase).sin() * look.pulse;
        let x = p.x * breath;
        let y = (p.y - 0.11) * breath + 0.11;
        let z = p.z;

        let rx = x * cos_y - z * sin_y;
        let rz = x * sin_y + z * cos_y;
        let ry = y * cos_x - rz * sin_x;
        let rz2 = y * sin_x + rz * cos_x;
        let depth = 3.0 / (3.0 - rz2);
        let wave = 0.5 + 0.5 * (p.u * 7. - t * 3.0 + p.arc_idx as f32).sin();

        projected.push(Projected {
            x: cx + rx * scale * depth,
            y: cy + ry * scale * depth,
            z: rz2,
            size: p.size * depth,
            arc_idx: p.arc_idx,
            wave,
        });
    }

    // Linhas de constelação entre partículas próximas do mesmo arco num único path (um lote de desenho por quadro).
    let max_dist = (scale * 0.28).clamp(9., 15.);
    let max_dist_sq = max_dist * max_dist;
    let options = StrokeOptions { line_width: 0.65, line_cap: LineCap::Round, ..Default::default() };
    let arcs = theme::logo_arcs(look.color, look.own_colors);
    // Um path por cor: com os três arcos iguais, segue um lote só.
    let same = arcs[1] == arcs[0] && arcs[2] == arcs[0];
    let mut paths: [Option<PathBuilder>; 3] = [None, None, None];
    for i in 0..projected.len() {
        let a = projected[i];
        let mut links = 0;
        for b in &projected[i + 1..] {
            if a.arc_idx != b.arc_idx { continue; }
            let dx = a.x - b.x;
            let dy = a.y - b.y;
            if dx * dx + dy * dy < max_dist_sq {
                let path = paths[if same { 0 } else { usize::from(a.arc_idx) }]
                    .get_or_insert_with(|| PathBuilder::stroke(px(0.65)).with_style(PathStyle::Stroke(options)));
                path.move_to(point(px(a.x), px(a.y)));
                path.line_to(point(px(b.x), px(b.y)));
                links += 1;
                if links >= 3 { break; }
            }
        }
    }
    for (path, color) in paths.into_iter().zip(arcs) {
        if let Some(Ok(built)) = path.map(PathBuilder::build) { window.paint_path(built, color.opacity(0.24)); }
    }

    // Partículas ordenadas por profundidade Z (mais distantes atrás).
    projected.sort_by(|a, b| a.z.total_cmp(&b.z));
    // No claro, a tinta do texto entre as partículas coloridas parecia sujeira: o brilho é a própria cor, cheia.
    let highlight = theme::palette_dark().then(theme::text);
    for p in projected {
        let hot = p.wave > 0.80;
        let alpha = (0.34 + (p.z + 0.6) * 0.42 + p.wave * 0.22).clamp(0.20, 0.96);
        let radius = (p.size * if hot { 1.05 } else { 0.82 }).max(0.75);
        let own = arcs[usize::from(p.arc_idx)];
        let color = if hot { highlight.unwrap_or(own).opacity(alpha) } else { own.opacity(alpha) };
        let quad = Bounds {
            origin: point(px(p.x - radius), px(p.y - radius)),
            size: size(px(radius * 2.), px(radius * 2.)),
        };
        window.paint_quad(fill(quad, color).corner_radii(px(radius)));
    }
}
