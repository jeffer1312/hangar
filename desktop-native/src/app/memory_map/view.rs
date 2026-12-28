//! O desenho do mapa e as duas views que o mostram: a prévia do cartão da Central, que só gira, e a da página, que
//! também anda, aproxima e mostra a nota escolhida.
use super::*;
use super::rail::preview;
use super::layout::{Camera, Pos, Pose, Seen, clip_line};
use gpui_kit::{ContentMask, FillOptions, FillRule, PathBuilder, PathStyle, ScrollEvent, TextAlign, TextRun, canvas, fill};
use std::{cell::Cell, rc::Rc};

/// Radianos por segundo: uma volta em cerca de quarenta segundos. Mais devagar, a frente e o fundo mal se separam.
const TURN: f32 = 0.15;
/// Pixels que o ponteiro anda antes de o clique virar arrasto.
const DRAG_AFTER: f32 = 6.;
/// O embalo mais rápido que o mouse dá, em radianos por segundo.
const FASTEST: f32 = 6.;
/// Quanto do embalo se perde por segundo, até o giro voltar ao normal.
const SETTLE: f32 = 2.5;
/// Ponteiro parado por este tempo antes de soltar: sem embalo.
const HELD: Duration = Duration::from_millis(80);
/// Folga em volta da nota para o ponteiro achá-la.
const PICK_SLACK: f32 = 5.;
/// Camadas de profundidade do mapa inteiro, pintadas do fundo para a frente: cada uma cobre a de trás e é mais viva que ela.
const DEPTHS: usize = 8;
/// Com a câmera numa nota do fundo, o mapa fica quase todo à frente dela e pede mais camadas.
const LAYERS: usize = DEPTHS * 2;
/// Menor que isto na tela, a bolinha não leva brilho.
const SHINE_FROM: f32 = 3.;
/// Menor que isto na tela, a bolinha é feita com metade dos arcos: a diferença não chega a um décimo de pixel e o custo cai.
const ROUND_FROM: f32 = 6.;

/// O que a cor de uma nota diz.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Tone { Decision, Solution, Note, Knowledge }

impl Tone {
    const ALL: [Tone; 4] = [Tone::Decision, Tone::Solution, Tone::Note, Tone::Knowledge];

    pub(super) fn of(place: &str, kind: &str) -> Self {
        match kind { "decision" => Tone::Decision, "solution" => Tone::Solution, _ if place == KNOWLEDGE => Tone::Knowledge, _ => Tone::Note }
    }

    fn color(self) -> Hsla {
        rgb(match self { Tone::Decision => 0xe59b30, Tone::Solution => 0x2fae78, Tone::Note => 0x5593ea, Tone::Knowledge => 0xd565ad }).into()
    }

    /// O nome na legenda.
    fn plural(self) -> String {
        tr(match self { Tone::Decision => "memory_page_kind_decisions", Tone::Solution => "memory_page_kind_solutions",
            Tone::Note => "memory_page_kind_notes", Tone::Knowledge => "memory_page_place_knowledge" })
    }

    fn single(self) -> String {
        tr(match self { Tone::Decision => "memory_page_kind_decision", Tone::Solution => "memory_page_kind_solution",
            Tone::Note => "memory_page_kind_note", Tone::Knowledge => "memory_page_place_knowledge" })
    }
}

/// Um quadro do mapa.
pub(crate) struct Scene {
    pub(crate) graph: Arc<Graph>,
    /// Sem câmera, o mapa inteiro na área.
    camera: Option<Camera>,
    pub(crate) pose: Pose,
    /// A nota em destaque: ela, as vizinhas e as ligações dela ficam acesas.
    pub(crate) focus: Option<usize>,
    /// As notas que a busca achou, da mais ligada à menos.
    found: Option<Rc<Vec<usize>>>,
    names: bool,
}

impl Scene {
    /// O mapa inteiro, sem nomes: a prévia do cartão e a miniatura da novidade.
    pub(crate) fn whole(graph: Arc<Graph>, pose: Pose) -> Self { Self { graph, camera: None, pose, focus: None, found: None, names: false } }

    fn highlighted(&self) -> Option<(Option<usize>, &[usize])> { highlighted(&self.graph, self.focus, self.found.as_deref()) }

    pub(crate) fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let size = extent(bounds);
        if size.0 <= 4. || size.1 <= 4. { return; }
        window.with_content_mask(Some(ContentMask { bounds }), |window| self.paint_inside(bounds.origin, size, window, cx));
    }

    fn paint_inside(&self, origin: Point<Pixels>, size: Pos, window: &mut Window, cx: &mut App) {
        let graph = &self.graph;
        let camera = self.camera.unwrap_or_else(|| graph.fit(size, self.pose));
        let seen: Vec<Seen> = (0..graph.at.len()).map(|i| graph.see(camera, i, size)).collect();
        let disc = |i: usize| (seen[i].at, graph.drawn_radius(i, camera.scale, seen[i]));
        match self.highlighted() {
            None => self.paint_layers(&seen, disc, origin, size, window),
            Some((focus, notes)) => {
                let lit = mark(seen.len(), focus.into_iter().chain(notes.iter().copied()));
                let of_focus = |[a, b]: &[usize; 2]| focus.is_some_and(|focus| *a == focus || *b == focus);
                paint_lines(graph.links.iter().filter(|link| !of_focus(link)), &seen, origin, size, 0.8, theme::text().opacity(0.08), window);
                if let Some(focus) = focus {
                    paint_lines(graph.links.iter().filter(|link| of_focus(link)), &seen, origin, size, 1.4, theme::accent().opacity(0.9), window);
                    let (at, radius) = disc(focus);
                    paint_discs([(at, radius + 4.)].into_iter(), origin, size, theme::accent().opacity(0.4), window);
                }
                let (on, off): (Vec<usize>, Vec<usize>) = (0..seen.len()).partition(|&i| lit[i]);
                self.paint_notes(&off, disc, origin, size, 0.14, window);
                for notes in by_depth(&seen, on.into_iter()) {
                    self.paint_notes(&notes, disc, origin, size, 1., window);
                    paint_shine(notes.iter().copied().map(disc), origin, size, 1., window);
                }
            }
        }
        if self.names { self.paint_names(&seen, camera.scale, origin, size, window, cx); }
    }

    /// O mapa sem destaque, do fundo para a frente. Em cada camada, um traço só por cor: uma a uma, cada quadro teria milhares
    /// de peças.
    fn paint_layers(&self, seen: &[Seen], disc: impl Fn(usize) -> (Pos, f32) + Copy, origin: Point<Pixels>, size: Pos, window: &mut Window) {
        let graph = &self.graph;
        let notes = by_depth(seen, 0..seen.len());
        let mut links: [Vec<[usize; 2]>; LAYERS] = Default::default();
        for &[a, b] in &graph.links { links[layer_of((seen[a].near + seen[b].near) / 2.)].push([a, b]); }
        for (layer, (notes, links)) in notes.iter().zip(&links).enumerate() {
            let near = ((layer as f32 + 0.5) / DEPTHS as f32).min(1.);
            paint_lines(links.iter(), seen, origin, size, 0.5 + 0.8 * near, theme::text().opacity(0.08 + 0.5 * near * near), window);
            self.paint_notes(notes, disc, origin, size, 0.2 + 0.8 * near, window);
            paint_shine(notes.iter().copied().map(disc), origin, size, near, window);
        }
    }

    fn paint_notes(&self, notes: &[usize], disc: impl Fn(usize) -> (Pos, f32) + Copy, origin: Point<Pixels>, size: Pos, opacity: f32, window: &mut Window) {
        for tone in Tone::ALL {
            let discs = notes.iter().copied().filter(|&i| self.graph.tones[i] == tone).map(disc);
            paint_discs(discs, origin, size, tone.color().opacity(opacity), window);
        }
    }

    /// Os nomes, da nota mais importante para a menos, enquanto couberem sem um cobrir o outro. Sempre na horizontal.
    fn paint_names(&self, seen: &[Seen], scale: f32, origin: Point<Pixels>, size: Pos, window: &mut Window, cx: &mut App) {
        let graph = &self.graph;
        let narrow = size.0 < 600.;
        let most = if self.focus.is_some() { 18 } else if scale < 1.5 { 6 } else { (10. + scale * 14.) as usize };
        let (first, others) = self.highlighted().unwrap_or((None, &graph.order));
        let mut taken: Vec<[f32; 4]> = Vec::new();
        let mut tries = 0;
        for i in first.into_iter().chain(others.iter().copied()) {
            // Medir texto custa: nota demais no mesmo canto não vira centenas de medidas por quadro.
            if taken.len() >= most || tries >= most * 4 { break; }
            let (focused, (x, y)) = (self.focus == Some(i), seen[i].at);
            if !focused && (x < 0. || y < 0. || x > size.0 || y > size.1) { continue; }
            // O nome some aos poucos com a nota que vai para o fundo.
            let alive = if first.is_some() || self.found.is_some() { 1. } else { (seen[i].near * 4. - 1.6).clamp(0., 1.) };
            if alive == 0. { continue; }
            let text = preview(&graph.place.notes[i].title, if narrow { 28 } else { 44 });
            if text.is_empty() { continue; }
            tries += 1;
            let mut font = window.text_style().font();
            font.weight = if focused { FontWeight::SEMIBOLD } else { FontWeight::NORMAL };
            let run = TextRun { len: text.len(), font, color: theme::text().opacity(alive), ..Default::default() };
            let line = window.text_system().shape_line(text.into(), px(if focused { 14. } else { 12. }), &[run], None);
            let half = f32::from(line.width) / 2.;
            // O nome da nota em destaque encosta na borda em vez de sair dela.
            let x = if focused { x.min(size.0 - half - 6.).max(half + 6.) } else { x };
            let top = y + graph.drawn_radius(i, scale, seen[i]) + 2.;
            let place = [x - half - 3., top, x + half + 3., top + 16.];
            // A faixa de baixo é da legenda.
            let outside = place[0] < 2. || place[2] > size.0 - 2. || place[1] < 2. || place[3] > size.1 - if narrow { 52. } else { 32. };
            if !focused && outside || taken.iter().any(|t| place[0] < t[2] && place[2] > t[0] && place[1] < t[3] && place[3] > t[1]) { continue; }
            taken.push(place);
            let back = Bounds { origin: origin + point(px(place[0]), px(top)), size: gpui_kit::size(px(place[2] - place[0]), px(16.)) };
            window.paint_quad(fill(back, theme::chrome().opacity(0.72 * alive)).corner_radii(px(4.)));
            if let Err(error) = line.paint(origin + point(px(x - half), px(top)), px(16.), TextAlign::Left, None, window, cx) {
                eprintln!("mapa da memória: o nome de uma nota não foi desenhado: {error}");
            }
        }
    }
}

/// As notas acesas: a em destaque e as vizinhas dela ou, sem destaque, as que a busca achou.
fn highlighted<'a>(graph: &'a Graph, focus: Option<usize>, found: Option<&'a Vec<usize>>) -> Option<(Option<usize>, &'a [usize])> {
    match focus {
        Some(focus) => Some((Some(focus), &graph.near[focus])),
        None => found.map(|found| (None, found.as_slice())),
    }
}

/// As notas pela profundidade, do fundo para a frente.
fn by_depth(seen: &[Seen], notes: impl Iterator<Item = usize>) -> [Vec<usize>; LAYERS] {
    let mut layers: [Vec<usize>; LAYERS] = Default::default();
    for i in notes { layers[layer_of(seen[i].near)].push(i); }
    layers
}

fn layer_of(near: f32) -> usize { ((near * DEPTHS as f32) as usize).min(LAYERS - 1) }

fn mark(n: usize, notes: impl Iterator<Item = usize>) -> Vec<bool> {
    let mut lit = vec![false; n];
    for i in notes { lit[i] = true; }
    lit
}

fn paint_lines<'a>(links: impl Iterator<Item = &'a [usize; 2]>, seen: &[Seen], origin: Point<Pixels>, size: Pos, width: f32, color: Hsla, window: &mut Window) {
    let mut path = PathBuilder::stroke(px(width));
    let mut any = false;
    for [from, to] in links.filter_map(|&[a, b]| clip_line(seen[a].at, seen[b].at, size)) {
        path.move_to(origin + point(px(from.0), px(from.1)));
        path.line_to(origin + point(px(to.0), px(to.1)));
        any = true;
    }
    if any && let Ok(path) = path.build() { window.paint_path(path, color); }
}

/// As bolinhas de uma cor, num traço só. Não são `paint_quad`: ele encaixa cada uma no pixel inteiro, e no giro lento elas
/// tremem, cada uma pulando na sua hora.
fn paint_discs(discs: impl Iterator<Item = (Pos, f32)>, origin: Point<Pixels>, size: Pos, color: Hsla, window: &mut Window) {
    let (round, small) = (ring::<16>(), ring::<8>());
    // Sem isto, onde duas bolinhas se cobrem ficaria um buraco.
    let mut path = PathBuilder::default().with_style(PathStyle::Fill(FillOptions { fill_rule: FillRule::NonZero }));
    let mut any = false;
    for ((x, y), radius) in discs {
        if x + radius < 0. || y + radius < 0. || x - radius > size.0 || y - radius > size.1 { continue; }
        let ring: &[Pos] = if radius < ROUND_FROM { &small } else { &round };
        let spot = |k: usize| { let (u, v) = ring[k % ring.len()]; origin + point(px(x + u * radius), px(y + v * radius)) };
        path.move_to(spot(0));
        for k in (0..ring.len()).step_by(2) { path.curve_to(spot(k + 2), spot(k + 1)); }
        path.close();
        any = true;
    }
    if any && let Ok(path) = path.build() { window.paint_path(path, color); }
}

/// Um círculo de raio 1 em `N / 2` arcos: os pontos da volta e, entre eles, os de controle, o bastante para fora para o meio do arco
/// cair no círculo.
fn ring<const N: usize>() -> [Pos; N] {
    let half = std::f32::consts::TAU / N as f32;
    std::array::from_fn(|k| {
        let (sin, cos) = (k as f32 * half).sin_cos();
        let out = if k % 2 == 1 { 2. - half.cos() } else { 1. };
        (cos * out, sin * out)
    })
}

/// O brilho no alto de cada bolinha, que faz dela uma esfera.
fn paint_shine(discs: impl Iterator<Item = (Pos, f32)>, origin: Point<Pixels>, size: Pos, near: f32, window: &mut Window) {
    let spots = discs.filter(|(_, radius)| *radius >= SHINE_FROM).map(|((x, y), radius)| ((x - radius * 0.3, y - radius * 0.32), radius * 0.36));
    paint_discs(spots, origin, size, gpui_kit::white().opacity(0.45 * near), window);
}

fn extent(bounds: Bounds<Pixels>) -> Pos { (f32::from(bounds.size.width), f32::from(bounds.size.height)) }

// ── Girar com o mouse ───────────────────────────────────────────────────────

/// O giro do mapa, em radianos por segundo para a direita e para baixo. O arrasto dá o embalo; solto, ele volta aos poucos ao
/// giro lento, para o lado em que a pessoa jogou.
struct Spin { speed: Pos, way: Pos, moved_at: Instant }

impl Spin {
    fn new(on: bool) -> Self { Self { speed: if on { (TURN, 0.) } else { (0., 0.) }, way: (1., 0.), moved_at: Instant::now() } }

    /// Parado na mão de quem pegou, ou à espera: o embalo de antes não volta depois.
    fn stop(&mut self) { (self.speed, self.moved_at) = ((0., 0.), Instant::now()); }

    fn goal(&self, on: bool) -> Pos { if on { (self.way.0 * TURN, self.way.1 * TURN) } else { (0., 0.) } }

    /// O embalo ainda não passou: até lá, o desenho pede todos os quadros.
    fn coasting(&self, on: bool) -> bool { self.speed != self.goal(on) }

    fn fast(&self) -> bool { self.speed.0.hypot(self.speed.1) > TURN * 1.01 }

    /// O giro de um passo de `dt` segundos.
    fn step(&mut self, dt: f32, on: bool) -> Pos {
        let (goal, keep) = (self.goal(on), (-SETTLE * dt).exp());
        let left = ((self.speed.0 - goal.0) * keep, (self.speed.1 - goal.1) * keep);
        self.speed = if left.0.hypot(left.1) < 0.005 { goal } else { (goal.0 + left.0, goal.1 + left.1) };
        (self.speed.0 * dt, self.speed.1 * dt)
    }

    /// O ponteiro girou o mapa em `by` radianos.
    fn dragged(&mut self, by: Pos) {
        let dt = std::mem::replace(&mut self.moved_at, Instant::now()).elapsed().as_secs_f32().max(0.001);
        let speed = (by.0 / dt, by.1 / dt);
        let slow = (FASTEST / speed.0.hypot(speed.1).max(FASTEST)) * 0.35;
        self.speed = (self.speed.0 * 0.65 + speed.0 * slow, self.speed.1 * 0.65 + speed.1 * slow);
    }

    fn released(&mut self) {
        if self.moved_at.elapsed() > HELD { self.speed = (0., 0.); }
        let speed = self.speed.0.hypot(self.speed.1);
        if speed > 0. { self.way = (self.speed.0 / speed, self.speed.1 / speed); }
    }
}

struct Drag { button: MouseButton, last: Point<Pixels>, moved: f32 }

impl Drag {
    fn new(event: &MouseDownEvent) -> Self { Self { button: event.button, last: event.position, moved: 0. } }

    /// Já não é um clique.
    fn started(&self) -> bool { self.moved > DRAG_AFTER }

    /// O passo do ponteiro, quando o clique já virou arrasto.
    fn step(&mut self, to: Point<Pixels>) -> Option<(Point<Pixels>, Point<Pixels>)> {
        let from = std::mem::replace(&mut self.last, to);
        self.moved += f32::from(to.x - from.x).hypot(f32::from(to.y - from.y));
        self.started().then_some((from, to))
    }
}

/// Quem segue o ponteiro pela janela inteira: o arrasto continua, e termina, fora da área do mapa.
trait Draggable: Sized + 'static {
    fn drag(&mut self) -> &mut Option<Drag>;
    fn spin(&mut self) -> &mut Spin;
    fn dragged(&mut self, from: Point<Pixels>, to: Point<Pixels>, button: MouseButton, cx: &mut Context<Self>);
    fn dropped(&mut self, drag: Drag, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>);
}

fn follow_drag<V: Draggable>(view: &WeakEntity<V>, window: &mut Window) {
    let (moving, releasing) = (view.clone(), view.clone());
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
        if !phase.capture() { return; }
        let _ = moving.update(cx, |view, cx| {
            let Some(drag) = view.drag() else { return };
            // Solto fora da janela: o aviso de soltar não chegou.
            if event.pressed_button != Some(drag.button) { *view.drag() = None; view.spin().stop(); cx.notify(); return; }
            let button = drag.button;
            if let Some((from, to)) = drag.step(event.position) { view.dragged(from, to, button, cx); }
        });
    });
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if !phase.capture() { return; }
        let _ = releasing.update(cx, |view, cx| {
            let Some(drag) = view.drag().take_if(|drag| drag.button == event.button) else { return };
            cx.notify();
            view.dropped(drag, event, window, cx);
        });
    });
}

/// A posição do ponteiro dentro da área.
fn inside(bounds: Bounds<Pixels>, position: Point<Pixels>) -> Pos {
    let at = position - bounds.origin;
    (f32::from(at.x), f32::from(at.y))
}

// ── Prévia da Central ───────────────────────────────────────────────────────

/// O mapa do cartão da Central, pintado fora da área guardada dela (`memory_map_slot`).
#[derive(Clone)]
pub(crate) struct MapLook { pub(crate) graph: Arc<Graph>, pub(crate) paused: bool, pub(crate) hangar: WeakEntity<Hangar> }

#[derive(IntoElement)]
pub(crate) struct MapPreview { key: ElementId, look: MapLook }

impl MapPreview {
    pub(crate) fn new(key: impl Into<ElementId>, look: MapLook) -> Self { Self { key: key.into(), look } }
}

struct PreviewView { look: MapLook, pose: Pose, spin: Spin, drag: Option<Drag>, last: Instant, visible: Rc<Cell<bool>>, bounds: Rc<Cell<Bounds<Pixels>>> }

impl PreviewView {
    fn turning(&self) -> bool { self.visible.get() && self.drag.is_none() && (!self.look.paused || self.spin.coasting(false)) }
}

impl Draggable for PreviewView {
    fn drag(&mut self) -> &mut Option<Drag> { &mut self.drag }

    fn spin(&mut self) -> &mut Spin { &mut self.spin }

    fn dragged(&mut self, from: Point<Pixels>, to: Point<Pixels>, _: MouseButton, cx: &mut Context<Self>) {
        let bounds = self.bounds.get();
        let by = Camera::roll(inside(bounds, from), inside(bounds, to), extent(bounds));
        self.pose = self.pose.rolled(by);
        self.spin.dragged(by);
        cx.notify();
    }

    fn dropped(&mut self, drag: Drag, _: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if drag.started() { self.spin.released(); return; }
        let place = self.look.graph.place.id.clone();
        let _ = self.look.hangar.update(cx, |this, cx| this.open_memory_map(place, window, cx));
    }
}

impl Render for PreviewView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dt = std::mem::replace(&mut self.last, Instant::now()).elapsed().as_secs_f32().min(0.1);
        if chrome::motion_allowed(cx) && self.turning() {
            self.pose = self.pose.rolled(self.spin.step(dt, !self.look.paused));
            if self.spin.coasting(!self.look.paused) { window.request_animation_frame(); }
        }
        let (scene, visible, bounds, view) = (Scene::whole(self.look.graph.clone(), self.pose), self.visible.clone(), self.bounds.clone(), cx.weak_entity());
        div().id("memory-map-preview").size_full()
            .map(|el| if self.drag.as_ref().is_some_and(Drag::started) { el.cursor_grabbing() } else { el.cursor_pointer() })
            .on_mouse_down(MouseButton::Left, cx.listener(|this, event: &MouseDownEvent, _, _| { this.spin.stop(); this.drag = Some(Drag::new(event)); }))
            .child(canvas(move |area, window, _| { visible.set(window.content_mask().bounds.intersects(&area)); bounds.set(area); },
                move |area, _, window, cx| { follow_drag(&view, window); scene.paint(area, window, cx); }).size_full())
    }
}

impl RenderOnce for MapPreview {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = self.look;
        let first = look.clone();
        let view = chrome::keyed_view(self.key, window, cx, |cx| {
            // Nos mesmos quadros dos logos.
            chrome::pulse_every(chrome::SMOOTH_TICK, PreviewView::turning, true, cx);
            PreviewView { spin: Spin::new(!first.paused), look: first, pose: Pose::default(), drag: None, last: Instant::now(), visible: Rc::new(Cell::new(true)), bounds: Rc::default() }
        });
        view.update(cx, |view, cx| {
            if !Arc::ptr_eq(&view.look.graph, &look.graph) || view.look.paused != look.paused { view.look = look; cx.notify(); }
        });
        AnyView::from(view).cached(StyleRefinement::default().size_full())
    }
}

// ── Página ──────────────────────────────────────────────────────────────────

pub(crate) struct MapView {
    hangar: WeakEntity<Hangar>,
    graph: Arc<Graph>,
    camera: Camera,
    /// A câmera acompanha o tamanho da janela até a pessoa mexer nela.
    fitted: bool,
    pub(super) spinning: bool,
    spin: Spin,
    hovered: Option<usize>,
    selected: Option<usize>,
    found: Option<Rc<Vec<usize>>>,
    /// Quantas das escondidas, as sem ligação, têm o nome buscado.
    found_hidden: usize,
    /// Qual das achadas o Enter centralizou por último.
    found_at: Option<usize>,
    drag: Option<Drag>,
    /// A profundidade do que o arrasto pegou (`grow_at`).
    held: f32,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    last: Instant,
}

impl MapView {
    pub(super) fn new(graph: Arc<Graph>, hangar: WeakEntity<Hangar>, cx: &mut Context<Self>) -> Self {
        // O dobro dos passos do cartão: na página inteira, a mesma volta anda mais pixels.
        chrome::pulse_every(chrome::SMOOTH_TICK / 2, Self::turning, true, cx);
        Self { hangar, graph, camera: Camera::default(), fitted: true, spinning: !cx.reduce_motion(), spin: Spin::new(!cx.reduce_motion()), hovered: None, selected: None,
            found: None, found_hidden: 0, found_at: None, drag: None, held: 1., bounds: Rc::default(), last: Instant::now() }
    }

    /// Com uma nota em destaque ou uma busca o giro espera: o alvo não foge do ponteiro.
    fn turning(&self) -> bool { (self.spinning || self.spin.coasting(false)) && self.focus().is_none() && self.found.is_none() && self.drag.is_none() }

    fn focus(&self) -> Option<usize> { self.hovered.or(self.selected) }

    fn size(&self) -> Pos { extent(self.bounds.get()) }

    fn local(&self, position: Point<Pixels>) -> Pos { inside(self.bounds.get(), position) }

    /// A câmera do último quadro.
    fn camera(&self) -> Camera { if self.fitted { self.graph.fit(self.size(), self.camera.pose) } else { self.camera } }

    /// Mexe na câmera a partir de onde ela está; daí em diante ela é da pessoa.
    fn steer(&mut self, change: impl FnOnce(&mut Camera, Pos), cx: &mut Context<Self>) {
        let mut camera = self.camera();
        change(&mut camera, self.size());
        (self.camera, self.fitted) = (camera, false);
        cx.notify();
    }

    /// Outro mapa. O mesmo lugar relido mantém a câmera e a nota escolhida; outro lugar começa inteiro na tela.
    pub(super) fn show(&mut self, graph: Arc<Graph>, needle: &str, cx: &mut Context<Self>) {
        if Arc::ptr_eq(&self.graph, &graph) { return; }
        let same = self.graph.place.id == graph.place.id;
        let kept = self.selected.filter(|_| same).map(|i| self.graph.place.notes[i].id.clone());
        self.selected = kept.and_then(|id| graph.place.notes.iter().position(|note| note.id == id));
        (self.hovered, self.drag, self.fitted) = (None, None, self.fitted || !same);
        self.graph = graph;
        self.search(needle);
        self.found_at = self.found.as_ref().zip(self.selected).and_then(|(found, note)| found.iter().position(|&i| i == note));
        cx.notify();
    }

    /// A busca pelo título, sem ligar para maiúscula nem acento.
    pub(super) fn find(&mut self, text: &str, cx: &mut Context<Self>) {
        self.search(text);
        self.found_at = None;
        // A nota escolhida apagaria as achadas.
        if self.found.is_some() { self.selected = None; }
        cx.notify();
    }

    fn search(&mut self, text: &str) {
        let needle = mention::fold_text(text.trim());
        let graph = &self.graph;
        let named = |note: &Note| mention::fold_text(&note.title).contains(&needle);
        self.found = (!needle.is_empty()).then(|| Rc::new(graph.order.iter().copied().filter(|&i| named(&graph.place.notes[i])).collect::<Vec<_>>()));
        self.found_hidden = self.found.as_ref().filter(|_| !Arc::ptr_eq(&graph.source, &graph.place))
            .map_or(0, |found| graph.source.notes.iter().filter(|note| named(note)).count() - found.len());
    }

    /// Com busca, as achadas no mapa e as achadas entre as escondidas.
    pub(super) fn found_counts(&self) -> Option<(usize, usize)> { self.found.as_ref().map(|found| (found.len(), self.found_hidden)) }

    /// Enter na busca: leva à próxima nota achada e a escolhe.
    pub(super) fn next_found(&mut self, cx: &mut Context<Self>) {
        let Some(found) = self.found.clone().filter(|found| !found.is_empty()) else { return };
        let next = self.found_at.map_or(0, |at| (at + 1) % found.len());
        self.found_at = Some(next);
        self.choose(found[next], cx);
    }

    /// Escolhe a nota e a traz para o meio, de perto o bastante para ler as vizinhas.
    fn choose(&mut self, note: usize, cx: &mut Context<Self>) {
        (self.selected, self.hovered) = (Some(note), None);
        let at = self.graph.at[note];
        self.steer(|camera, _| (camera.target, camera.scale) = (at, camera.scale.max(2.6)), cx);
    }

    /// Solta a nota escolhida; devolve se havia uma.
    pub(super) fn release(&mut self, cx: &mut Context<Self>) -> bool {
        self.hovered = None;
        cx.notify();
        self.selected.take().is_some()
    }

    pub(super) fn toggle_spin(&mut self, cx: &mut Context<Self>) {
        self.spinning = !self.spinning;
        // Pausar para na hora, sem embalo.
        self.spin.stop();
        cx.notify();
    }

    pub(super) fn fit(&mut self, cx: &mut Context<Self>) {
        self.fitted = true;
        cx.notify();
    }

    fn pick(&self, position: Point<Pixels>) -> Option<usize> {
        let graph = &self.graph;
        let lit = highlighted(graph, self.focus(), self.found.as_deref()).map(|(focus, notes)| mark(graph.at.len(), focus.into_iter().chain(notes.iter().copied())));
        graph.pick(self.camera(), self.size(), self.local(position), PICK_SLACK, lit.as_deref())
    }

    /// Quanto a perspectiva aumenta o que está sob o ponteiro: é a profundidade em que mover e aproximar o seguram.
    fn grow_at(&self, position: Point<Pixels>) -> f32 {
        self.pick(position).map_or(1., |note| self.graph.see(self.camera(), note, self.size()).grow)
    }

    fn pointer_moved(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        // No embalo, a nota que passa sob o ponteiro não freia o mapa.
        let thrown = chrome::motion_allowed(cx) && self.turning() && self.spin.fast();
        if self.drag.is_some() || thrown { return; }
        let hovered = self.pick(event.position);
        if hovered != self.hovered { self.hovered = hovered; cx.notify(); }
    }

    fn pointer_pressed(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        self.spin.stop();
        (self.held, self.drag) = (self.grow_at(event.position), Some(Drag::new(event)));
        cx.notify();
    }

    fn open_note(&mut self, note: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (place, note) = (self.graph.place.id.clone(), self.graph.place.notes[note].id.clone());
        let _ = self.hangar.update(cx, |this, cx| this.memory_map_open_note(place, note, window, cx));
    }

    fn legend(&self) -> Div {
        let shown = Tone::ALL.into_iter().filter(|tone| self.graph.tones.contains(tone));
        div().absolute().left(px(14.)).bottom(px(10.)).flex().flex_wrap().gap_x(px(14.)).gap_y(px(4.)).text_size(px(12.5)).text_color(theme::muted())
            .children(shown.map(|tone| div().flex().items_center().gap(px(6.))
                .child(div().size(px(9.)).flex_shrink_0().rounded_full().bg(tone.color())).child(tone.plural())))
    }

    /// O painel da nota escolhida: o nome inteiro, o tipo, as ligadas a ela e o caminho para abri-la.
    fn note_panel(&self, note: usize, cx: &mut Context<Self>) -> Div {
        let (graph, tone) = (&self.graph, self.graph.tones[note]);
        let near = &graph.near[note];
        let linked = if near.is_empty() { tr("memory_map_note_alone") } else { tr("memory_map_note_links").replace("{n}", &dec(near.len() as f64, 0)) };
        div().absolute().top(px(12.)).right(px(12.)).w(px(280.)).max_h(relative(0.8)).occlude().flex().flex_col().gap(px(10.)).p(px(14.))
            .rounded(px(12.)).border_1().border_color(theme::border()).bg(theme::surface()).shadow(theme::panel_shadow())
            .child(div().flex().items_start().gap(px(8.))
                .child(div().flex_1().min_w_0().whitespace_normal().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(graph.place.notes[note].title.clone()))
                .child(chrome::icon_button("memory-map-note-close", IconName::Close, tr("memory_map_note_close"), cx)
                    .on_click(cx.listener(|this, _, _, cx| { this.release(cx); }))))
            .child(div().flex().items_center().gap(px(6.)).text_size(px(12.5)).text_color(theme::muted())
                .child(div().size(px(9.)).flex_shrink_0().rounded_full().bg(tone.color())).child(format!("{} · {linked}", tone.single())))
            .when(!near.is_empty(), |el| el.child(div().id("memory-map-near").min_h_0().overflow_y_scroll().flex().flex_col().gap(px(2.))
                .children(near.iter().map(|&i| div().id(("memory-map-near", i)).flex().flex_shrink_0().items_center().gap(px(8.)).px(px(6.)).py(px(4.)).rounded(px(6.))
                    .cursor_pointer().hover(|s| s.bg(theme::hover())).text_size(px(12.5))
                    .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(graph.tones[i].color()))
                    .child(div().flex_1().min_w_0().truncate().child(preview(&graph.place.notes[i].title, 120)))
                    .on_click(cx.listener(move |this, _, _, cx| this.choose(i, cx)))))))
            .child(Button::new("memory-map-open-note").outline().small().label(tr("tool_memory_open"))
                .on_click(cx.listener(move |this, _, window, cx| this.open_note(note, window, cx))))
    }
}

impl Draggable for MapView {
    fn drag(&mut self) -> &mut Option<Drag> { &mut self.drag }

    fn spin(&mut self) -> &mut Spin { &mut self.spin }

    /// O botão esquerdo gira; o direito e o do meio andam com o mapa.
    fn dragged(&mut self, from: Point<Pixels>, to: Point<Pixels>, button: MouseButton, cx: &mut Context<Self>) {
        self.hovered = None;
        let (from, to) = (self.local(from), self.local(to));
        let held = self.held;
        if button != MouseButton::Left { return self.steer(|camera, size| camera.drag(from, to, size, held), cx); }
        let by = Camera::roll(from, to, self.size());
        self.camera.pose = self.camera.pose.rolled(by);
        self.spin.dragged(by);
        cx.notify();
    }

    fn dropped(&mut self, drag: Drag, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if drag.button != MouseButton::Left { return; }
        if drag.started() { return self.spin.released(); }
        let note = self.pick(event.position);
        if event.click_count >= 2 {
            if let Some(note) = note { self.open_note(note, window, cx); }
            return;
        }
        self.selected = note.filter(|_| note != self.selected);
        if self.selected.is_none() { self.hovered = None; }
    }
}

impl Render for MapView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dt = std::mem::replace(&mut self.last, Instant::now()).elapsed().as_secs_f32().min(0.05);
        if chrome::motion_allowed(cx) && self.turning() {
            self.camera.pose = self.camera.pose.rolled(self.spin.step(dt, self.spinning));
            if self.spin.coasting(self.spinning) { window.request_animation_frame(); }
        } else if self.drag.is_none() { self.spin.stop(); }
        let scene = Scene { graph: self.graph.clone(), camera: (!self.fitted).then_some(self.camera), pose: self.camera.pose, focus: self.focus(),
            found: self.found.clone(), names: true };
        let (bounds, view) = (self.bounds.clone(), cx.weak_entity());
        let panel = self.selected.map(|note| self.note_panel(note, cx));
        div().id("memory-map").relative().size_full().overflow_hidden()
            .map(|el| if self.drag.is_some() { el.cursor_grabbing() } else if self.hovered.is_some() { el.cursor_pointer() } else { el.cursor_grab() })
            .on_mouse_down(MouseButton::Left, cx.listener(|this, event: &MouseDownEvent, _, cx| this.pointer_pressed(event, cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, event: &MouseDownEvent, _, cx| this.pointer_pressed(event, cx)))
            .on_mouse_down(MouseButton::Middle, cx.listener(|this, event: &MouseDownEvent, _, cx| this.pointer_pressed(event, cx)))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| this.pointer_moved(event, cx)))
            .on_hover(cx.listener(|this, inside: &bool, _, cx| if !*inside && this.hovered.take().is_some() { cx.notify(); }))
            .on_scroll_wheel(cx.listener(|this, event: &ScrollEvent, _, cx| {
                let turned = f32::from(event.delta.pixel_delta(px(20.)).y).clamp(-80., 80.);
                let (pointer, grow) = (this.local(event.position), this.grow_at(event.position));
                this.steer(|camera, size| camera.zoom((turned * 0.003).exp(), pointer, size, grow), cx);
                cx.stop_propagation();
            }))
            .child(canvas(move |area, _, _| bounds.set(area), move |area, _, window, cx| { follow_drag(&view, window); scene.paint(area, window, cx); }).absolute().inset_0())
            .child(self.legend())
            .children(panel)
    }
}

#[cfg(test)]
mod tests {
    use super::{Spin, TURN, Tone};

    #[test]
    fn the_color_says_the_kind_and_knowledge_has_its_own() {
        assert_eq!(Tone::of("hangar", "decision"), Tone::Decision);
        assert_eq!(Tone::of("conhecimento", "solution"), Tone::Solution);
        assert_eq!(Tone::of("hangar", "inbox"), Tone::Note);
        assert_eq!(Tone::of("conhecimento", "note"), Tone::Knowledge);
    }

    #[test]
    fn a_throw_slows_down_to_the_slow_turn_of_its_own_side() {
        let mut spin = Spin::new(true);
        spin.speed = (0., -4.);
        spin.released();
        assert!(spin.step(0.1, true).1 < -TURN * 0.1);
        for _ in 0..100 { spin.step(0.1, true); }
        assert!(!spin.coasting(true) && !spin.fast());
        assert_eq!(spin.speed, (0., -TURN));
        for _ in 0..100 { spin.step(0.1, false); }
        assert_eq!(spin.speed, (0., 0.));
    }

    #[test]
    fn a_paused_map_starts_still_and_a_grabbed_one_forgets_its_throw() {
        assert!(!Spin::new(false).coasting(false));
        let mut spin = Spin::new(true);
        spin.speed = (4., 0.);
        spin.stop();
        spin.dragged((-0.1, 0.));
        spin.released();
        assert!(spin.step(0.01, true).0 < 0.);
    }
}
