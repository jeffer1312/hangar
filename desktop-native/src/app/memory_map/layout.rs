//! A física e a câmera do mapa, sem nada de tela: o mesmo modelo do d3-force que o dono aprovou no protótipo, sempre com o
//! mesmo resultado para as mesmas notas.
use super::{Place, view::Tone};
use std::sync::Arc;

pub(super) type Pos = (f32, f32);

const LINK_DISTANCE: f32 = 38.;
const CHARGE: f32 = -95.;
/// O que segura cada grupo no centro dele; mais forte na vertical, o que achata o círculo.
const PULL: Pos = (0.045, 0.06);
/// Para onde vão os grupos menores, num mapa de raio 1: com um centro só, eles fecham um círculo em volta do maior.
const POLES: [Pos; 4] = [(-0.98, -0.38), (1.1, 0.26), (-0.17, 0.9), (0.51, -0.98)];
/// Quanto da velocidade passa de um passo para o outro.
const KEEP: f32 = 0.58;
const ALPHA_MIN: f32 = 0.004;
/// Acima disso o cálculo troca precisão por tempo.
const BIG: usize = 900;
/// Notas no mesmo ponto não dividem a árvore para sempre.
const MAX_DEPTH: u32 = 20;

/// O lugar já arrumado: onde fica cada nota e o que o desenho pergunta a cada quadro.
#[derive(Debug)]
pub(crate) struct Graph {
    /// O lugar como o servidor mandou.
    pub(super) source: Arc<Place>,
    /// O que está no desenho; `source` sem as notas soltas, quando elas ficam escondidas.
    pub(super) place: Arc<Place>,
    /// As soltas estão no desenho.
    pub(super) loose: bool,
    pub(super) at: Vec<Pos>,
    pub(super) radius: Vec<f32>,
    pub(super) tones: Vec<Tone>,
    /// Os pares do servidor que apontam para notas que existem.
    pub(crate) links: Vec<[usize; 2]>,
    /// As vizinhas de cada nota, da mais ligada à menos.
    pub(super) near: Vec<Vec<usize>>,
    /// As notas, da mais ligada à menos.
    pub(super) order: Vec<usize>,
    /// Quantas notas do lugar não têm ligação, no desenho ou não.
    pub(super) unlinked: usize,
    /// Do centro até onde ficam quase todas as notas do desenho: as poucas de fora não encolhem o mapa.
    reach: f32,
}

impl Graph {
    /// Sem `loose`, as notas sem ligação ficam de fora.
    pub(crate) fn build(source: Arc<Place>, loose: bool) -> Self {
        let count = source.notes.len();
        let links: Vec<[usize; 2]> = source.links.iter().copied().filter(|[a, b]| *a < count && *b < count && a != b).collect();
        let mut linked = vec![false; count];
        for &note in links.iter().flatten() { linked[note] = true; }
        let unlinked = linked.iter().filter(|on| !**on).count();
        // Sem ligação nenhuma, as soltas são o mapa.
        let (place, links) = if loose || unlinked == 0 || unlinked == count { (source.clone(), links) } else { linked_only(&source, &links, &linked) };
        let n = place.notes.len();
        let mut near: Vec<Vec<usize>> = vec![Vec::new(); n];
        for &[a, b] in &links {
            near[a].push(b);
            near[b].push(a);
        }
        let degree: Vec<usize> = near.iter().map(Vec::len).collect();
        for list in &mut near { list.sort_by_key(|&i| std::cmp::Reverse(degree[i])); }
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(degree[i]));
        let radius = degree.iter().map(|&d| 3. + (d as f32).sqrt() * 1.7).collect();
        let at = settle(n, &links, &degree);
        let mut far: Vec<f32> = at.iter().map(|p| p.0.hypot(p.1)).collect();
        far.sort_by(f32::total_cmp);
        let reach = far.get(far.len() * 97 / 100).copied().unwrap_or(0.) + 25.;
        let tones = place.notes.iter().map(|note| Tone::of(&place.id, &note.kind)).collect();
        Self { source, place, loose, at, radius, tones, links, near, order, unlinked, reach }
    }

    /// A câmera que mostra o mapa inteiro numa área de `size`.
    pub(super) fn fit(&self, size: Pos, angle: f32) -> Camera {
        Camera { x: 0., y: 0., scale: (size.0.min(size.1) / 2. / self.reach).clamp(MIN_ZOOM, 2.), angle }
    }

    /// O raio da nota na tela.
    pub(super) fn drawn_radius(&self, i: usize, scale: f32) -> f32 { (self.radius[i] * scale.clamp(0.32, 1.7)).max(1.2) }

    /// A nota sob o ponteiro, com `slack` pixels de folga; entre duas, a mais perto.
    pub(super) fn pick(&self, camera: Camera, size: Pos, pointer: Pos, slack: f32) -> Option<usize> {
        (0..self.at.len())
            .map(|i| {
                let (x, y) = camera.to_screen(self.at[i], size);
                (i, (x - pointer.0).hypot(y - pointer.1) - self.drawn_radius(i, camera.scale))
            })
            .filter(|(_, gap)| *gap < slack)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }
}

/// O lugar só com as notas que têm ligação, e as ligações nas posições novas.
fn linked_only(place: &Place, links: &[[usize; 2]], linked: &[bool]) -> (Arc<Place>, Vec<[usize; 2]>) {
    let mut kept = 0;
    let new_at: Vec<usize> = linked.iter().map(|&on| { let at = kept; kept += usize::from(on); at }).collect();
    let notes = place.notes.iter().zip(linked).filter(|(_, on)| **on).map(|(note, _)| note.clone()).collect();
    let links: Vec<[usize; 2]> = links.iter().map(|&[a, b]| [new_at[a], new_at[b]]).collect();
    (Arc::new(Place { id: place.id.clone(), label: place.label.clone(), notes, links: links.clone() }), links)
}

const MIN_ZOOM: f32 = 0.04;
const MAX_ZOOM: f32 = 5.;
/// Pixels em volta do meio da área onde o arrasto não gira.
const PIVOT: f32 = 8.;

/// O ponto do mapa no meio da área, o zoom e o giro.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Camera { pub(super) x: f32, pub(super) y: f32, pub(super) scale: f32, pub(super) angle: f32 }

impl Camera {
    pub(super) fn to_screen(self, at: Pos, size: Pos) -> Pos {
        let (sin, cos) = self.angle.sin_cos();
        let (u, v) = (at.0 - self.x, at.1 - self.y);
        ((u * cos - v * sin) * self.scale + size.0 / 2., (u * sin + v * cos) * self.scale + size.1 / 2.)
    }

    pub(super) fn to_world(self, at: Pos, size: Pos) -> Pos {
        let (sin, cos) = self.angle.sin_cos();
        let (u, v) = ((at.0 - size.0 / 2.) / self.scale, (at.1 - size.1 / 2.) / self.scale);
        (u * cos + v * sin + self.x, v * cos - u * sin + self.y)
    }

    /// O mapa anda junto com o ponteiro.
    pub(super) fn drag(&mut self, from: Pos, to: Pos, size: Pos) {
        let (a, b) = (self.to_world(from, size), self.to_world(to, size));
        (self.x, self.y) = (self.x + a.0 - b.0, self.y + a.1 - b.1);
    }

    /// Quanto o mapa gira em volta do meio da área para acompanhar o ponteiro.
    pub(super) fn turn(from: Pos, to: Pos, size: Pos) -> f32 {
        let (a, b) = ((from.0 - size.0 / 2., from.1 - size.1 / 2.), (to.0 - size.0 / 2., to.1 - size.1 / 2.));
        // Encostado no meio, um pixel de mouse viraria meia volta.
        if a.0.hypot(a.1) < PIVOT || b.0.hypot(b.1) < PIVOT { return 0.; }
        (a.0 * b.1 - a.1 * b.0).atan2(a.0 * b.0 + a.1 * b.1)
    }

    /// Aproxima ou afasta sem tirar do lugar o ponto sob o ponteiro.
    pub(super) fn zoom(&mut self, factor: f32, pointer: Pos, size: Pos) {
        let a = self.to_world(pointer, size);
        self.scale = (self.scale * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        let b = self.to_world(pointer, size);
        (self.x, self.y) = (self.x + a.0 - b.0, self.y + a.1 - b.1);
    }
}

/// O pedaço da linha dentro da área: de perto, as ligações vão muito além dela, e o traço inteiro custaria a cada quadro.
pub(super) fn clip_line(a: Pos, b: Pos, size: Pos) -> Option<[Pos; 2]> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let (mut from, mut to) = (0f32, 1f32);
    for (step, room) in [(-dx, a.0), (dx, size.0 - a.0), (-dy, a.1), (dy, size.1 - a.1)] {
        if step == 0. {
            if room < 0. { return None; }
        } else if step < 0. { from = from.max(room / step); } else { to = to.min(room / step); }
    }
    (from < to).then(|| [(a.0 + dx * from, a.1 + dy * from), (a.0 + dx * to, a.1 + dy * to)])
}

/// Um quadrado da árvore de Barnes-Hut, em pré-ordem: `skip` é o primeiro quadrado depois dos que ele contém.
struct Cell { center: Pos, count: f32, side: f32, start: usize, end: usize, leaf: bool, skip: usize }

fn grow(cells: &mut Vec<Cell>, at: &[Pos], ids: &mut [usize], start: usize, corner: Pos, side: f32, depth: u32) {
    let count = ids.len() as f32;
    let sum = ids.iter().fold((0., 0.), |sum, &i| (sum.0 + at[i].0, sum.1 + at[i].1));
    let leaf = ids.len() <= 1 || depth >= MAX_DEPTH;
    let me = cells.len();
    cells.push(Cell { center: (sum.0 / count, sum.1 / count), count, side, start, end: start + ids.len(), leaf, skip: 0 });
    if !leaf {
        let half = side / 2.;
        let quarter = |i: usize| usize::from(at[i].0 >= corner.0 + half) + 2 * usize::from(at[i].1 >= corner.1 + half);
        ids.sort_unstable_by_key(|&i| quarter(i));
        let mut from = 0;
        for q in 0..4 {
            let to = from + ids[from..].partition_point(|&i| quarter(i) <= q);
            if to > from {
                let inner = (corner.0 + half * (q & 1) as f32, corner.1 + half * (q >> 1) as f32);
                grow(cells, at, &mut ids[from..to], start + from, inner, half, depth + 1);
            }
            from = to;
        }
    }
    cells[me].skip = cells.len();
}

/// Afastamento quase nulo no lugar de zero: duas notas no mesmo ponto precisam de um lado para onde ir. Sorteio de semente fixa.
fn nudge(seed: &mut u32) -> f32 {
    *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    ((*seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 1e-3
}

fn repel(at: &[Pos], speed: &mut [Pos], ids: &mut [usize], cells: &mut Vec<Cell>, alpha: f32, theta2: f32, seed: &mut u32) {
    let (mut min, mut max) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
    for p in at {
        min = (min.0.min(p.0), min.1.min(p.1));
        max = (max.0.max(p.0), max.1.max(p.1));
    }
    cells.clear();
    grow(cells, at, ids, 0, min, (max.0 - min.0).max(max.1 - min.1).max(1.), 0);
    for (i, v) in speed.iter_mut().enumerate() {
        let mut push = |from: Pos, count: f32| {
            let (mut dx, mut dy) = (from.0 - at[i].0, from.1 - at[i].1);
            if dx == 0. { dx = nudge(seed); }
            if dy == 0. { dy = nudge(seed); }
            let mut d2 = dx * dx + dy * dy;
            // Muito perto, a força para de crescer.
            if d2 < 1. { d2 = d2.sqrt(); }
            let force = CHARGE * count * alpha / d2;
            (v.0, v.1) = (v.0 + dx * force, v.1 + dy * force);
        };
        let mut c = 0;
        while let Some(cell) = cells.get(c) {
            let (dx, dy) = (cell.center.0 - at[i].0, cell.center.1 - at[i].1);
            if cell.leaf {
                for &other in &ids[cell.start..cell.end] { if other != i { push(at[other], 1.); } }
            } else if cell.side * cell.side / theta2 < dx * dx + dy * dy {
                push(cell.center, cell.count);
            } else {
                c += 1;
                continue;
            }
            c = cell.skip;
        }
    }
}

/// O centro de cada nota e a força que a puxa para lá, iguais dentro de um grupo ligado e diferentes entre os grupos.
fn anchors(n: usize, links: &[[usize; 2]]) -> Vec<(Pos, f32)> {
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let mut parent: Vec<usize> = (0..n).collect();
    for &[a, b] in links {
        let (a, b) = (root(&mut parent, a), root(&mut parent, b));
        parent[a] = b;
    }
    let group: Vec<usize> = (0..n).map(|i| root(&mut parent, i)).collect();
    let mut count = vec![0usize; n];
    for &g in &group { count[g] += 1; }
    let mut by_size: Vec<usize> = (0..n).filter(|&g| count[g] > 0).collect();
    by_size.sort_by_key(|&g| std::cmp::Reverse(count[g]));
    let spread = 10. * (n as f32).sqrt();
    let mut anchor = vec![((0., 0.), 1.); n];
    for (rank, &g) in by_size.iter().enumerate().skip(1) {
        let pole = POLES[rank % POLES.len()];
        // A razão áurea espalha as forças sem repetir.
        let spot = (rank as f32 * 0.618_034).fract();
        anchor[g] = ((pole.0 * spread, pole.1 * spread), 0.45 + 2.2 * spot * spot);
    }
    group.into_iter().map(|g| anchor[g]).collect()
}

/// Roda a simulação até parar e devolve onde cada nota ficou.
fn settle(n: usize, links: &[[usize; 2]], degree: &[usize]) -> Vec<Pos> {
    if n == 0 { return Vec::new(); }
    // Espiral do girassol: ninguém nasce em cima de ninguém.
    let turn = std::f32::consts::PI * (3. - 5f32.sqrt());
    let mut at: Vec<Pos> = (0..n).map(|i| {
        let (r, a) = (10. * (0.5 + i as f32).sqrt(), i as f32 * turn);
        (r * a.cos(), r * a.sin())
    }).collect();
    let anchors = anchors(n, links);
    let mut speed = vec![(0f32, 0f32); n];
    let mut ids: Vec<usize> = (0..n).collect();
    let mut cells = Vec::new();
    let mut seed = 1;
    let (cooling, theta2) = if n > BIG { (0.03, 1.44) } else { (0.018, 0.81) };
    let mut alpha = 1f32;
    while alpha > ALPHA_MIN {
        alpha -= alpha * cooling;
        for &[a, b] in links {
            let dx = at[b].0 + speed[b].0 - at[a].0 - speed[a].0;
            let dy = at[b].1 + speed[b].1 - at[a].1 - speed[a].1;
            let (dx, dy) = (if dx == 0. { nudge(&mut seed) } else { dx }, if dy == 0. { nudge(&mut seed) } else { dy });
            let length = dx.hypot(dy);
            let (da, db) = (degree[a] as f32, degree[b] as f32);
            let pull = (length - LINK_DISTANCE) / length * alpha / da.min(db);
            // A nota menos ligada é a que mais anda.
            let share = da / (da + db);
            (speed[b].0, speed[b].1) = (speed[b].0 - dx * pull * share, speed[b].1 - dy * pull * share);
            (speed[a].0, speed[a].1) = (speed[a].0 + dx * pull * (1. - share), speed[a].1 + dy * pull * (1. - share));
        }
        repel(&at, &mut speed, &mut ids, &mut cells, alpha, theta2, &mut seed);
        for ((p, v), (center, force)) in at.iter_mut().zip(&mut speed).zip(&anchors) {
            let pull = force * alpha;
            *v = ((v.0 - (p.0 - center.0) * PULL.0 * pull) * KEEP, (v.1 - (p.1 - center.1) * PULL.1 * pull) * KEEP);
            *p = (p.0 + v.0, p.1 + v.1);
        }
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::Note;

    fn graph(n: usize, links: Vec<[usize; 2]>) -> Graph {
        let notes = (0..n).map(|i| Note { id: format!("notes/{i}"), title: format!("Nota {i}"), kind: "note".into() }).collect();
        Graph::build(Arc::new(Place { id: "p".into(), label: "p".into(), notes, links }), true)
    }

    fn gap(g: &Graph, a: usize, b: usize) -> f32 { (g.at[a].0 - g.at[b].0).hypot(g.at[a].1 - g.at[b].1) }

    /// Quatro grupos de dez, cada um em volta da sua primeira nota.
    fn clusters() -> Graph { graph(40, (0..40).filter(|i| i % 10 != 0).map(|i| [i / 10 * 10, i]).collect()) }

    #[test]
    fn it_settles_on_finite_places_and_always_on_the_same_ones() {
        let big = |n: usize| graph(n, (1..n).map(|i| [i * 7 / 11, i]).collect());
        for g in [graph(0, vec![]), graph(1, vec![]), graph(30, vec![]), big(1000)] {
            assert!(g.at.iter().all(|p| p.0.is_finite() && p.1.is_finite()));
            assert!(g.reach.is_finite() && g.reach > 0.);
        }
        assert_eq!(clusters().at, clusters().at);
    }

    #[test]
    fn linked_notes_end_closer_than_the_others() {
        let g = clusters();
        let mean = |pairs: Vec<(usize, usize)>| pairs.iter().map(|&(a, b)| gap(&g, a, b)).sum::<f32>() / pairs.len() as f32;
        let linked = mean(g.links.iter().map(|&[a, b]| (a, b)).collect());
        let apart = mean((0..40).flat_map(|a| (a + 1..40).map(move |b| (a, b))).filter(|(a, b)| a / 10 != b / 10).collect());
        assert!(linked * 1.5 < apart, "ligadas {linked}, sem ligação {apart}");
    }

    #[test]
    fn loose_notes_stay_out_unless_asked_or_when_there_is_nothing_else() {
        let place = |links: Vec<[usize; 2]>| graph(5, links).source;
        let hidden = Graph::build(place(vec![[1, 3]]), false);
        let ids: Vec<&str> = hidden.place.notes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, [hidden.source.notes[1].id.as_str(), hidden.source.notes[3].id.as_str()]);
        assert_eq!((hidden.links.as_slice(), hidden.source.notes.len()), (&[[0, 1]][..], 5));
        assert_eq!(Graph::build(place(Vec::new()), false).place.notes.len(), 5);
    }

    #[test]
    fn a_linked_group_shares_one_center_and_only_the_largest_takes_the_middle() {
        let a = anchors(6, &[[0, 1], [2, 3], [3, 4]]);
        assert_eq!((a[2], a[3], a[4]), (((0., 0.), 1.), a[2], a[2]));
        assert_eq!(a[0], a[1]);
        assert!(a[0].0 != a[2].0 && a[5].0 != a[2].0 && a[5] != a[0]);
    }

    #[test]
    fn links_to_missing_notes_are_dropped() {
        let g = graph(3, vec![[0, 1], [1, 9], [2, 2]]);
        assert_eq!(g.links, [[0, 1]]);
        assert_eq!(g.near, [vec![1], vec![0], vec![]]);
    }

    #[test]
    fn a_point_goes_to_the_screen_and_back() {
        let (camera, size) = (Camera { x: 12., y: -30., scale: 1.7, angle: 0.8 }, (800., 500.));
        let (x, y) = camera.to_world(camera.to_screen((41., 7.), size), size);
        assert!((x - 41.).abs() < 1e-2 && (y - 7.).abs() < 1e-2, "{x} {y}");
    }

    #[test]
    fn zoom_and_drag_keep_the_point_under_the_pointer() {
        let (mut camera, size) = (Camera { x: 5., y: 5., scale: 1., angle: 0.4 }, (800., 500.));
        let held = camera.to_world((200., 100.), size);
        camera.zoom(1.5, (200., 100.), size);
        camera.drag((200., 100.), (320., 260.), size);
        let (x, y) = camera.to_screen(held, size);
        assert!((x - 320.).abs() < 1e-2 && (y - 260.).abs() < 1e-2, "{x} {y}");
    }

    #[test]
    fn turning_takes_the_point_along_with_the_pointer() {
        let size = (800., 500.);
        let mut camera = Camera { x: 5., y: 5., scale: 1.3, angle: 0.4 };
        // Mesma distância do meio, passando pelo lado esquerdo, onde o ângulo dá a volta.
        let (from, to) = ((280., 160.), (280., 340.));
        let held = camera.to_world(from, size);
        camera.angle += Camera::turn(from, to, size);
        let (x, y) = camera.to_screen(held, size);
        assert!((x - to.0).abs() < 1e-2 && (y - to.1).abs() < 1e-2, "{x} {y}");
        assert_eq!(Camera::turn((401., 250.), (399., 250.), size), 0.);
    }

    #[test]
    fn the_note_under_the_pointer_is_the_closest_one() {
        let (g, size) = (clusters(), (900., 700.));
        let camera = g.fit(size, 0.5);
        for i in [0, 13, 39] { assert_eq!(g.pick(camera, size, camera.to_screen(g.at[i], size), 4.), Some(i)); }
        assert_eq!(g.pick(camera, size, (-500., -500.), 4.), None);
    }

    #[test]
    fn a_line_is_cut_at_the_edges_and_dropped_outside() {
        let size = (100., 100.);
        assert_eq!(clip_line((10., 10.), (90., 20.), size), Some([(10., 10.), (90., 20.)]));
        assert_eq!(clip_line((-100., 50.), (300., 50.), size), Some([(0., 50.), (100., 50.)]));
        assert_eq!(clip_line((-10., -10.), (-50., 80.), size), None);
        assert_eq!(clip_line((-10., 200.), (300., 200.), size), None);
    }
}
