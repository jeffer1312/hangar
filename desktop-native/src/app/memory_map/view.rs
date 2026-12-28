//! O desenho do mapa e as duas views que o mostram: a prévia do cartão da Central, só para olhar, e a da página, com
//! arrastar, zoom e a nota escolhida.
use super::*;
use super::rail::preview;
use super::layout::{Camera, Pos, clip_line};
use gpui_kit::{ContentMask, PathBuilder, ScrollEvent, TextAlign, TextRun, canvas, fill};
use std::{cell::Cell, rc::Rc};

/// Radianos por segundo: uma volta em cerca de um minuto e meio.
const TURN: f32 = 0.07;
/// Pixels que o ponteiro anda antes de o clique virar arrasto.
const DRAG_AFTER: f32 = 6.;
/// Folga em volta da nota para o ponteiro achá-la.
const PICK_SLACK: f32 = 5.;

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
    pub(crate) angle: f32,
    /// A nota em destaque: ela, as vizinhas e as ligações dela ficam acesas.
    pub(crate) focus: Option<usize>,
    /// As notas que a busca achou, da mais ligada à menos.
    found: Option<Rc<Vec<usize>>>,
    names: bool,
}

impl Scene {
    /// O mapa inteiro, sem nomes: a prévia do cartão e a miniatura da novidade.
    pub(crate) fn whole(graph: Arc<Graph>, angle: f32) -> Self { Self { graph, camera: None, angle, focus: None, found: None, names: false } }

    /// As notas acesas: a em destaque e as vizinhas dela ou, sem destaque, as que a busca achou.
    fn highlighted(&self) -> Option<(Option<usize>, &[usize])> {
        match self.focus {
            Some(focus) => Some((Some(focus), &self.graph.near[focus])),
            None => self.found.as_ref().map(|found| (None, found.as_slice())),
        }
    }

    pub(crate) fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let size = extent(bounds);
        if size.0 <= 4. || size.1 <= 4. { return; }
        window.with_content_mask(Some(ContentMask { bounds }), |window| self.paint_inside(bounds.origin, size, window, cx));
    }

    fn paint_inside(&self, origin: Point<Pixels>, size: Pos, window: &mut Window, cx: &mut App) {
        let graph = &self.graph;
        let camera = self.camera.unwrap_or_else(|| graph.fit(size, self.angle));
        let at: Vec<Pos> = graph.at.iter().map(|&p| camera.to_screen(p, size)).collect();
        let lit = self.highlighted().map(|(focus, notes)| mark(graph.at.len(), focus.into_iter().chain(notes.iter().copied())));
        let is_lit = |i: usize| lit.as_ref().is_none_or(|lit| lit[i]);

        // Todas as ligações num traço só por cor: uma a uma, cada quadro teria milhares de peças.
        let of_focus = |[a, b]: &[usize; 2]| self.focus.is_some_and(|focus| *a == focus || *b == focus);
        let rest = graph.links.iter().filter(|link| !of_focus(link));
        paint_lines(rest, &at, origin, size, 0.8, theme::text().opacity(if lit.is_some() { 0.08 } else { 0.36 }), window);
        if self.focus.is_some() {
            paint_lines(graph.links.iter().filter(|link| of_focus(link)), &at, origin, size, 1.4, theme::accent().opacity(0.9), window);
        }

        let mut disc = |(x, y): Pos, radius: f32, color: Hsla| {
            if x + radius < 0. || y + radius < 0. || x - radius > size.0 || y - radius > size.1 { return; }
            let quad = Bounds { origin: origin + point(px(x - radius), px(y - radius)), size: gpui_kit::size(px(radius * 2.), px(radius * 2.)) };
            window.paint_quad(fill(quad, color).corner_radii(px(radius)));
        };
        if let Some(focus) = self.focus { disc(at[focus], graph.drawn_radius(focus, camera.scale) + 4., theme::accent().opacity(0.4)); }
        for (i, &p) in at.iter().enumerate() {
            disc(p, graph.drawn_radius(i, camera.scale), graph.tones[i].color().opacity(if is_lit(i) { 1. } else { 0.14 }));
        }
        if self.names { self.paint_names(&at, camera.scale, origin, size, window, cx); }
    }

    /// Os nomes, da nota mais importante para a menos, enquanto couberem sem um cobrir o outro. Sempre na horizontal.
    fn paint_names(&self, at: &[Pos], scale: f32, origin: Point<Pixels>, size: Pos, window: &mut Window, cx: &mut App) {
        let graph = &self.graph;
        let narrow = size.0 < 600.;
        let most = if self.focus.is_some() { 18 } else if scale < 0.32 { 5 } else { (10. + scale * 14.) as usize };
        let (first, others) = self.highlighted().unwrap_or((None, &graph.order));
        let mut taken: Vec<[f32; 4]> = Vec::new();
        let mut tries = 0;
        for i in first.into_iter().chain(others.iter().copied()) {
            // Medir texto custa: nota demais no mesmo canto não vira centenas de medidas por quadro.
            if taken.len() >= most || tries >= most * 4 { break; }
            let (focused, (x, y)) = (self.focus == Some(i), at[i]);
            if !focused && (x < 0. || y < 0. || x > size.0 || y > size.1) { continue; }
            let text = preview(&graph.place.notes[i].title, if narrow { 28 } else { 44 });
            if text.is_empty() { continue; }
            tries += 1;
            let mut font = window.text_style().font();
            font.weight = if focused { FontWeight::SEMIBOLD } else { FontWeight::NORMAL };
            let run = TextRun { len: text.len(), font, color: theme::text(), ..Default::default() };
            let line = window.text_system().shape_line(text.into(), px(if focused { 14. } else { 12. }), &[run], None);
            let half = f32::from(line.width) / 2.;
            // O nome da nota em destaque encosta na borda em vez de sair dela.
            let x = if focused { x.min(size.0 - half - 6.).max(half + 6.) } else { x };
            let top = y + graph.drawn_radius(i, scale) + 2.;
            let place = [x - half - 3., top, x + half + 3., top + 16.];
            // A faixa de baixo é da legenda.
            let outside = place[0] < 2. || place[2] > size.0 - 2. || place[1] < 2. || place[3] > size.1 - if narrow { 52. } else { 32. };
            if !focused && outside || taken.iter().any(|t| place[0] < t[2] && place[2] > t[0] && place[1] < t[3] && place[3] > t[1]) { continue; }
            taken.push(place);
            let back = Bounds { origin: origin + point(px(place[0]), px(top)), size: gpui_kit::size(px(place[2] - place[0]), px(16.)) };
            window.paint_quad(fill(back, theme::chrome().opacity(0.72)).corner_radii(px(4.)));
            if let Err(error) = line.paint(origin + point(px(x - half), px(top)), px(16.), TextAlign::Left, None, window, cx) {
                eprintln!("mapa da memória: o nome de uma nota não foi desenhado: {error}");
            }
        }
    }
}

fn mark(n: usize, notes: impl Iterator<Item = usize>) -> Vec<bool> {
    let mut lit = vec![false; n];
    for i in notes { lit[i] = true; }
    lit
}

fn paint_lines<'a>(links: impl Iterator<Item = &'a [usize; 2]>, at: &[Pos], origin: Point<Pixels>, size: Pos, width: f32, color: Hsla, window: &mut Window) {
    let mut path = PathBuilder::stroke(px(width));
    let mut any = false;
    for [from, to] in links.filter_map(|&[a, b]| clip_line(at[a], at[b], size)) {
        path.move_to(origin + point(px(from.0), px(from.1)));
        path.line_to(origin + point(px(to.0), px(to.1)));
        any = true;
    }
    if any && let Ok(path) = path.build() { window.paint_path(path, color); }
}

fn extent(bounds: Bounds<Pixels>) -> Pos { (f32::from(bounds.size.width), f32::from(bounds.size.height)) }

// ── Prévia da Central ───────────────────────────────────────────────────────

/// O mapa do cartão da Central, pintado fora da área guardada dela (`memory_map_slot`).
#[derive(Clone)]
pub(crate) struct MapLook { pub(crate) graph: Arc<Graph>, pub(crate) paused: bool }

#[derive(IntoElement)]
pub(crate) struct MapPreview { key: ElementId, look: MapLook }

impl MapPreview {
    pub(crate) fn new(key: impl Into<ElementId>, look: MapLook) -> Self { Self { key: key.into(), look } }
}

struct PreviewView { look: MapLook, angle: f32, last: Instant, visible: Rc<Cell<bool>> }

impl Render for PreviewView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dt = std::mem::replace(&mut self.last, Instant::now()).elapsed().as_secs_f32().min(0.1);
        if chrome::motion_allowed(cx) && !self.look.paused { self.angle += dt * TURN; }
        let (scene, visible) = (Scene::whole(self.look.graph.clone(), self.angle), self.visible.clone());
        canvas(move |bounds, window, _| visible.set(window.content_mask().bounds.intersects(&bounds)),
            move |bounds, _, window, cx| scene.paint(bounds, window, cx)).size_full()
    }
}

impl RenderOnce for MapPreview {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = self.look;
        let first = look.clone();
        let view = chrome::keyed_view(self.key, window, cx, |cx| {
            // Metade dos passos dos logos: o giro é lento e o mapa tem mil notas. Cai nos mesmos quadros que eles.
            chrome::pulse_every(chrome::SMOOTH_TICK * 2, |view: &PreviewView| view.visible.get() && !view.look.paused, true, cx);
            PreviewView { look: first, angle: 0., last: Instant::now(), visible: Rc::new(Cell::new(true)) }
        });
        view.update(cx, |view, cx| {
            if !Arc::ptr_eq(&view.look.graph, &look.graph) || view.look.paused != look.paused { view.look = look; cx.notify(); }
        });
        AnyView::from(view).cached(StyleRefinement::default().size_full())
    }
}

// ── Página ──────────────────────────────────────────────────────────────────

struct Drag { last: Point<Pixels>, moved: f32 }

pub(crate) struct MapView {
    hangar: WeakEntity<Hangar>,
    graph: Arc<Graph>,
    camera: Camera,
    /// A câmera acompanha o tamanho da janela até a pessoa mexer nela.
    fitted: bool,
    pub(super) spin: bool,
    hovered: Option<usize>,
    selected: Option<usize>,
    found: Option<Rc<Vec<usize>>>,
    /// Quantas das escondidas, as sem ligação, têm o nome buscado.
    found_hidden: usize,
    /// Qual das achadas o Enter centralizou por último.
    found_at: Option<usize>,
    drag: Option<Drag>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    last: Instant,
}

impl MapView {
    pub(super) fn new(graph: Arc<Graph>, hangar: WeakEntity<Hangar>, cx: &mut Context<Self>) -> Self {
        chrome::pulse_every(chrome::SMOOTH_TICK, Self::turning, true, cx);
        Self { hangar, graph, camera: Camera::default(), fitted: true, spin: !cx.reduce_motion(), hovered: None, selected: None,
            found: None, found_hidden: 0, found_at: None, drag: None, bounds: Rc::default(), last: Instant::now() }
    }

    /// Com uma nota em destaque ou uma busca o giro espera: o alvo não foge do ponteiro.
    fn turning(&self) -> bool { self.spin && self.focus().is_none() && self.found.is_none() && self.drag.is_none() }

    fn focus(&self) -> Option<usize> { self.hovered.or(self.selected) }

    fn size(&self) -> Pos { extent(self.bounds.get()) }

    fn local(&self, position: Point<Pixels>) -> Pos {
        let at = position - self.bounds.get().origin;
        (f32::from(at.x), f32::from(at.y))
    }

    /// A câmera do último quadro.
    fn camera(&self) -> Camera { if self.fitted { self.graph.fit(self.size(), self.camera.angle) } else { self.camera } }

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
        self.steer(|camera, _| (camera.x, camera.y, camera.scale) = (at.0, at.1, camera.scale.max(1.2)), cx);
    }

    /// Solta a nota escolhida; devolve se havia uma.
    pub(super) fn release(&mut self, cx: &mut Context<Self>) -> bool {
        self.hovered = None;
        cx.notify();
        self.selected.take().is_some()
    }

    pub(super) fn toggle_spin(&mut self, cx: &mut Context<Self>) {
        self.spin = !self.spin;
        cx.notify();
    }

    pub(super) fn fit(&mut self, cx: &mut Context<Self>) {
        self.fitted = true;
        cx.notify();
    }

    fn pick(&self, position: Point<Pixels>) -> Option<usize> { self.graph.pick(self.camera(), self.size(), self.local(position), PICK_SLACK) }

    fn pointer_moved(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.drag.is_some() && event.pressed_button != Some(MouseButton::Left) { self.drag = None; }
        let Some(drag) = &mut self.drag else {
            let hovered = self.pick(event.position);
            if hovered != self.hovered { self.hovered = hovered; cx.notify(); }
            return;
        };
        let from = std::mem::replace(&mut drag.last, event.position);
        let step = event.position - from;
        drag.moved += f32::from(step.x).hypot(f32::from(step.y));
        if drag.moved <= DRAG_AFTER { return; }
        self.hovered = None;
        let (from, to) = (self.local(from), self.local(event.position));
        self.steer(|camera, size| camera.drag(from, to, size), cx);
    }

    fn pointer_released(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else { return };
        cx.notify();
        if drag.moved > DRAG_AFTER { return; }
        let note = self.pick(event.position);
        if event.click_count >= 2 {
            if let Some(note) = note { self.open_note(note, window, cx); }
            return;
        }
        self.selected = note.filter(|_| note != self.selected);
        if self.selected.is_none() { self.hovered = None; }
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

impl Render for MapView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dt = std::mem::replace(&mut self.last, Instant::now()).elapsed().as_secs_f32().min(0.05);
        if chrome::motion_allowed(cx) && self.turning() { self.camera.angle += dt * TURN; }
        let scene = Scene { graph: self.graph.clone(), camera: (!self.fitted).then_some(self.camera), angle: self.camera.angle, focus: self.focus(),
            found: self.found.clone(), names: true };
        let bounds = self.bounds.clone();
        let panel = self.selected.map(|note| self.note_panel(note, cx));
        div().id("memory-map").relative().size_full().overflow_hidden()
            .map(|el| if self.drag.is_some() { el.cursor_grabbing() } else if self.hovered.is_some() { el.cursor_pointer() } else { el.cursor_grab() })
            .on_mouse_down(MouseButton::Left, cx.listener(|this, event: &MouseDownEvent, _, cx| {
                this.drag = Some(Drag { last: event.position, moved: 0. });
                cx.notify();
            }))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| this.pointer_moved(event, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, event: &MouseUpEvent, window, cx| this.pointer_released(event, window, cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, cx| if this.drag.take().is_some() { cx.notify(); }))
            .on_hover(cx.listener(|this, inside: &bool, _, cx| if !*inside && this.hovered.take().is_some() { cx.notify(); }))
            .on_scroll_wheel(cx.listener(|this, event: &ScrollEvent, _, cx| {
                let turned = f32::from(event.delta.pixel_delta(px(20.)).y).clamp(-80., 80.);
                let pointer = this.local(event.position);
                this.steer(|camera, size| camera.zoom((turned * 0.003).exp(), pointer, size), cx);
                cx.stop_propagation();
            }))
            .child(canvas(move |area, _, _| bounds.set(area), move |area, _, window, cx| scene.paint(area, window, cx)).absolute().inset_0())
            .child(self.legend())
            .children(panel)
    }
}

#[cfg(test)]
mod tests {
    use super::Tone;

    #[test]
    fn the_color_says_the_kind_and_knowledge_has_its_own() {
        assert_eq!(Tone::of("hangar", "decision"), Tone::Decision);
        assert_eq!(Tone::of("conhecimento", "solution"), Tone::Solution);
        assert_eq!(Tone::of("hangar", "inbox"), Tone::Note);
        assert_eq!(Tone::of("conhecimento", "note"), Tone::Knowledge);
    }
}
