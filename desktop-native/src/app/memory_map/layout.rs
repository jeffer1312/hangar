//! A física e a câmera do mapa, sem nada de tela: o modelo do d3-force em três dimensões, sempre com o mesmo resultado para
//! as mesmas notas.
use super::{Place, view::Tone};
use std::sync::Arc;

/// Um ponto da tela.
pub(super) type Pos = (f32, f32);
/// Um ponto do mapa. Visto de frente: x para a direita, y para baixo e z para quem olha.
pub(super) type Spot = [f32; 3];

fn sum(a: Spot, b: Spot) -> Spot { std::array::from_fn(|k| a[k] + b[k]) }
fn minus(a: Spot, b: Spot) -> Spot { std::array::from_fn(|k| a[k] - b[k]) }
fn times(a: Spot, by: f32) -> Spot { a.map(|v| v * by) }
fn dot(a: Spot, b: Spot) -> f32 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
fn length(a: Spot) -> f32 { dot(a, a).sqrt() }

const LINK_DISTANCE: f32 = 38.;
/// Quanto uma nota empurra a outra, pelo quadrado da distância: em volume, a força do d3 espalharia o mapa numa poeira.
const CHARGE: f32 = -5000.;
/// Mais perto que isto, a força para de crescer.
const SOFT: f32 = 10.;
/// O que segura cada grupo no centro dele; desigual nos três eixos, o que tira o mapa da bola perfeita.
const PULL: Spot = [0.045, 0.06, 0.05];
/// Para onde vão os grupos menores, num mapa de raio 1: com um centro só, eles fecham uma casca em volta do maior.
const POLES: [Spot; 6] = [[-0.9, -0.35, 0.45], [0.85, 0.3, -0.6], [-0.2, 0.8, 0.65], [0.45, -0.85, -0.3], [0.5, 0.2, 0.95], [-0.55, 0.1, -0.95]];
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
    pub(super) at: Vec<Spot>,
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
        let mut far: Vec<f32> = at.iter().map(|&p| length(p)).collect();
        far.sort_by(f32::total_cmp);
        let reach = far.get(far.len() * 97 / 100).copied().unwrap_or(0.) + 25.;
        let tones = place.notes.iter().map(|note| Tone::of(&place.id, &note.kind)).collect();
        Self { source, place, loose, at, radius, tones, links, near, order, unlinked, reach }
    }

    /// A câmera que mostra o mapa inteiro numa área de `size`.
    pub(super) fn fit(&self, size: Pos, pose: Pose) -> Camera {
        // A perspectiva aumenta o contorno de uma bola.
        let edge = self.reach * EYE / (EYE * EYE - 1.).sqrt();
        Camera { target: [0.; 3], scale: (size.0.min(size.1) / 2. / edge).clamp(MIN_ZOOM, 2.), pose }
    }

    /// A nota como a câmera a vê.
    pub(super) fn see(&self, camera: Camera, i: usize, size: Pos) -> Seen { camera.see(self.at[i], size, self.reach) }

    /// O raio da nota na tela: a da frente é maior que a do fundo.
    pub(super) fn drawn_radius(&self, i: usize, scale: f32, seen: Seen) -> f32 { (self.radius[i] * scale.clamp(0.32, 1.7) * seen.grow).max(0.9) }

    /// A nota sob o ponteiro, com `slack` pixels de folga: a mais perto dele e, das que ele toca, a pintada por cima. Com
    /// destaque, as acesas (`lit`) cobrem as outras; fora isso, a da frente cobre a de trás.
    pub(super) fn pick(&self, camera: Camera, size: Pos, pointer: Pos, slack: f32, lit: Option<&[bool]>) -> Option<usize> {
        (0..self.at.len())
            .map(|i| {
                let seen = self.see(camera, i, size);
                (i, ((seen.at.0 - pointer.0).hypot(seen.at.1 - pointer.1) - self.drawn_radius(i, camera.scale, seen)).max(0.), lit.is_some_and(|lit| lit[i]), seen.near)
            })
            .filter(|(_, gap, ..)| *gap < slack)
            .min_by(|a, b| a.1.total_cmp(&b.1).then(b.2.cmp(&a.2)).then(b.3.total_cmp(&a.3)))
            .map(|(i, ..)| i)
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
/// De quantos raios do mapa ele é visto: mais perto, a perspectiva é mais forte.
const EYE: f32 = 2.;
/// O maior aumento da perspectiva, para uma nota quase encostada em quem olha.
const MAX_GROW: f32 = 2.6;

/// Para que lado o mapa está virado: onde foi parar cada um dos três eixos dele.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pose([Spot; 3]);

impl Default for Pose {
    fn default() -> Self { Self([[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]]) }
}

impl Pose {
    /// Rola o mapa como uma bola sob a mão: a frente dele anda `by` radianos para a direita e para baixo.
    pub(crate) fn rolled(self, by: Pos) -> Self {
        let angle = by.0.hypot(by.1);
        if angle == 0. { return self; }
        let ((sin, cos), (u, v)) = (angle.sin_cos(), (by.0 / angle, by.1 / angle));
        let [x, y, _] = self.0.map(|[x, y, z]| {
            let along = x * u + y * v;
            let shift = along * (cos - 1.) + z * sin;
            [x + u * shift, y + v * shift, z * cos - along * sin]
        });
        // Horas girando somam erro de arredondamento: os eixos voltam a ser retos entre si a cada passo.
        let x = times(x, 1. / length(x));
        let y = minus(y, times(x, dot(x, y)));
        let y = times(y, 1. / length(y));
        Self([x, y, [x[1] * y[2] - x[2] * y[1], x[2] * y[0] - x[0] * y[2], x[0] * y[1] - x[1] * y[0]]])
    }

    /// Do mapa para quem olha.
    fn turn(self, p: Spot) -> Spot { sum(sum(times(self.0[0], p[0]), times(self.0[1], p[1])), times(self.0[2], p[2])) }

    /// De quem olha para o mapa.
    fn back(self, p: Spot) -> Spot { self.0.map(|axis| dot(axis, p)) }
}

/// Uma nota vista pela câmera: onde fica na tela, quanto a perspectiva a aumenta e quão perto está. Com o mapa inteiro na tela,
/// `near` vai de 0, no fundo, a 1, na frente; com a câmera numa nota da borda, sai dessa faixa.
#[derive(Clone, Copy, Debug)]
pub(super) struct Seen { pub(super) at: Pos, pub(super) grow: f32, pub(super) near: f32 }

/// O ponto do mapa no meio da área, o zoom e o lado para onde ele está virado.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Camera { pub(super) target: Spot, pub(super) scale: f32, pub(super) pose: Pose }

impl Camera {
    /// `reach` é o raio do mapa, a medida da perspectiva.
    fn see(self, p: Spot, size: Pos, reach: f32) -> Seen {
        let [x, y, z] = self.pose.turn(minus(p, self.target));
        let depth = z / reach;
        let grow = EYE / (EYE - depth).max(EYE / MAX_GROW);
        Seen { at: (x * self.scale * grow + size.0 / 2., y * self.scale * grow + size.1 / 2.), grow, near: 0.5 + depth * 0.6 }
    }

    /// Do meio da área até o ponteiro, em medida do mapa, na profundidade de uma nota que a perspectiva aumenta em `grow`.
    fn offset(self, at: Pos, size: Pos, grow: f32) -> Spot {
        let scale = self.scale * grow;
        self.pose.back([(at.0 - size.0 / 2.) / scale, (at.1 - size.1 / 2.) / scale, 0.])
    }

    /// O mapa anda junto com o ponteiro, na profundidade da nota que ele pegou (`grow`; 1 é a do meio).
    pub(super) fn drag(&mut self, from: Pos, to: Pos, size: Pos, grow: f32) {
        self.target = sum(self.target, minus(self.offset(from, size, grow), self.offset(to, size, grow)));
    }

    /// Quanto o mapa rola quando o ponteiro anda: de uma ponta à outra da área, meia volta.
    pub(super) fn roll(from: Pos, to: Pos, size: Pos) -> Pos {
        let by = std::f32::consts::PI / size.0.min(size.1).max(1.);
        ((to.0 - from.0) * by, (to.1 - from.1) * by)
    }

    /// Aproxima ou afasta sem tirar do lugar o que está sob o ponteiro, na profundidade dada por `grow`.
    pub(super) fn zoom(&mut self, factor: f32, pointer: Pos, size: Pos, grow: f32) {
        let held = self.offset(pointer, size, grow);
        self.scale = (self.scale * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        self.target = sum(self.target, minus(held, self.offset(pointer, size, grow)));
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

/// Um cubo da árvore de Barnes-Hut, em pré-ordem: `skip` é o primeiro cubo depois dos que ele contém.
struct Cell { center: Spot, count: f32, side: f32, start: usize, end: usize, leaf: bool, skip: usize }

fn split(cells: &mut Vec<Cell>, at: &[Spot], ids: &mut [usize], start: usize, corner: Spot, side: f32, depth: u32) {
    let count = ids.len() as f32;
    let total = ids.iter().fold([0.; 3], |total, &i| sum(total, at[i]));
    let leaf = ids.len() <= 1 || depth >= MAX_DEPTH;
    let me = cells.len();
    cells.push(Cell { center: times(total, 1. / count), count, side, start, end: start + ids.len(), leaf, skip: 0 });
    if !leaf {
        let half = side / 2.;
        let part = |i: usize| (0..3).map(|k| usize::from(at[i][k] >= corner[k] + half) << k).sum::<usize>();
        ids.sort_unstable_by_key(|&i| part(i));
        let mut from = 0;
        for q in 0..8 {
            let to = from + ids[from..].partition_point(|&i| part(i) <= q);
            if to > from {
                let inner = std::array::from_fn(|k| corner[k] + half * (q >> k & 1) as f32);
                split(cells, at, &mut ids[from..to], start + from, inner, half, depth + 1);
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

fn apart(gap: Spot, seed: &mut u32) -> Spot { gap.map(|v| if v == 0. { nudge(seed) } else { v }) }

fn repel(at: &[Spot], speed: &mut [Spot], ids: &mut [usize], cells: &mut Vec<Cell>, alpha: f32, theta2: f32, seed: &mut u32) {
    let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in at {
        min = std::array::from_fn(|k| min[k].min(p[k]));
        max = std::array::from_fn(|k| max[k].max(p[k]));
    }
    cells.clear();
    let side = minus(max, min).into_iter().fold(1., f32::max);
    split(cells, at, ids, 0, min, side, 0);
    for (i, v) in speed.iter_mut().enumerate() {
        let mut push = |from: Spot, count: f32| {
            let gap = apart(minus(from, at[i]), seed);
            let far = length(gap).max(SOFT);
            *v = sum(*v, times(gap, CHARGE * count * alpha / (far * far * far)));
        };
        let mut c = 0;
        while let Some(cell) = cells.get(c) {
            let gap = minus(cell.center, at[i]);
            if cell.leaf {
                for &other in &ids[cell.start..cell.end] { if other != i { push(at[other], 1.); } }
            } else if cell.side * cell.side / theta2 < dot(gap, gap) {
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
fn anchors(n: usize, links: &[[usize; 2]]) -> Vec<(Spot, f32)> {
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
    let spread = 17. * (n as f32).cbrt();
    let mut anchor = vec![([0.; 3], 1.); n];
    for (rank, &g) in by_size.iter().enumerate().skip(1) {
        let pole = POLES[rank % POLES.len()];
        // A razão áurea espalha as forças sem repetir.
        let spot = (rank as f32 * 0.618_034).fract();
        anchor[g] = (times(pole, spread), 0.9 + 1.8 * spot * spot);
    }
    group.into_iter().map(|g| anchor[g]).collect()
}

/// Roda a simulação até parar e devolve onde cada nota ficou.
fn settle(n: usize, links: &[[usize; 2]], degree: &[usize]) -> Vec<Spot> {
    if n == 0 { return Vec::new(); }
    // Espiral do girassol numa bola: ninguém nasce em cima de ninguém.
    let turn = std::f32::consts::PI * (3. - 5f32.sqrt());
    let mut at: Vec<Spot> = (0..n).map(|i| {
        let (r, a) = (10. * (0.5 + i as f32).cbrt(), i as f32 * turn);
        // A altura de cada uma, espalhada sem repetir.
        let z = 1. - 2. * (i as f32 * 0.754_877_7).fract();
        let flat = (1. - z * z).sqrt();
        [r * flat * a.cos(), r * flat * a.sin(), r * z]
    }).collect();
    let anchors = anchors(n, links);
    let mut speed = vec![[0f32; 3]; n];
    let mut ids: Vec<usize> = (0..n).collect();
    let mut cells = Vec::new();
    let mut seed = 1;
    let (cooling, theta2) = if n > BIG { (0.03, 1.44) } else { (0.018, 0.81) };
    let mut alpha = 1f32;
    while alpha > ALPHA_MIN {
        alpha -= alpha * cooling;
        for &[a, b] in links {
            let gap = apart(minus(sum(at[b], speed[b]), sum(at[a], speed[a])), &mut seed);
            let far = length(gap);
            let (da, db) = (degree[a] as f32, degree[b] as f32);
            let pull = times(gap, (far - LINK_DISTANCE) / far * alpha / da.min(db));
            // A nota menos ligada é a que mais anda.
            let share = da / (da + db);
            speed[b] = minus(speed[b], times(pull, share));
            speed[a] = sum(speed[a], times(pull, 1. - share));
        }
        repel(&at, &mut speed, &mut ids, &mut cells, alpha, theta2, &mut seed);
        for ((p, v), (center, force)) in at.iter_mut().zip(&mut speed).zip(&anchors) {
            *v = std::array::from_fn(|k| (v[k] - (p[k] - center[k]) * PULL[k] * force * alpha) * KEEP);
            *p = sum(*p, *v);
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

    fn gap(g: &Graph, a: usize, b: usize) -> f32 { length(minus(g.at[a], g.at[b])) }

    fn close(a: Pos, b: Pos) -> bool { (a.0 - b.0).abs() < 1e-1 && (a.1 - b.1).abs() < 1e-1 }

    /// Fora do centro, de lado e um pouco de cima.
    fn camera() -> Camera { Camera { target: [5., -12., 30.], scale: 1.3, pose: Pose::default().rolled((0.9, 0.)).rolled((0.2, -0.6)) } }

    /// Quatro grupos de dez, cada um em volta da sua primeira nota.
    fn clusters() -> Graph { graph(40, (0..40).filter(|i| i % 10 != 0).map(|i| [i / 10 * 10, i]).collect()) }

    #[test]
    fn it_settles_on_finite_places_and_always_on_the_same_ones() {
        let big = |n: usize| graph(n, (1..n).map(|i| [i * 7 / 11, i]).collect());
        for g in [graph(0, vec![]), graph(1, vec![]), graph(30, vec![]), big(1000)] {
            assert!(g.at.iter().all(|p| p.iter().all(|v| v.is_finite())));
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
        assert_eq!((a[2], a[3], a[4]), (([0.; 3], 1.), a[2], a[2]));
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
    fn the_notes_fill_a_volume() {
        let g = graph(400, (1..200).map(|i| [i / 3, i]).collect());
        let spread: Spot = std::array::from_fn(|k| (g.at.iter().map(|p| p[k] * p[k]).sum::<f32>() / g.at.len() as f32).sqrt());
        let (least, most) = (spread.into_iter().fold(f32::MAX, f32::min), spread.into_iter().fold(0., f32::max));
        assert!(least > most * 0.6, "{spread:?}");
    }

    #[test]
    fn the_front_follows_the_pointer_both_ways_and_the_back_goes_against_it() {
        let (size, reach) = ((800., 800.), 100.);
        let seen = |p: Spot, by: Pos| Camera { target: [0.; 3], scale: 1., pose: Pose::default().rolled(by) }.see(p, size, reach);
        let (front, back) = ([0., 0., 80.], [0., 0., -80.]);
        for (by, axis) in [((0.3, 0.), 0), ((0., 0.3), 1)] {
            let walked = |p| { let at = seen(p, by).at; [at.0 - 400., at.1 - 400.] };
            assert!(walked(front)[axis] > 1. && walked(back)[axis] < -1.);
            assert!(walked(front)[1 - axis].abs() < 1e-2);
        }
        assert!(seen(front, (0., 0.)).grow > 1. && seen(back, (0., 0.)).grow < 1.);
        assert!(seen(front, (0., 0.)).near > seen(back, (0., 0.)).near);
    }

    #[test]
    fn hours_of_spinning_do_not_bend_the_map() {
        let mut pose = Pose::default();
        for i in 0..200_000 { pose = pose.rolled((0.003, if i % 3 == 0 { 0.002 } else { -0.001 })); }
        let p = [30., -40., 120.];
        assert!((length(pose.turn(p)) - 130.).abs() < 1e-2);
        assert!(length(minus(pose.back(pose.turn(p)), p)) < 1e-2);
    }

    #[test]
    fn zoom_and_drag_keep_the_note_under_the_pointer_at_any_depth() {
        let (size, reach) = ((800., 500.), 200.);
        for note in [[60., 10., 150.], [-40., 30., -160.], [5., -12., 30.]] {
            let mut camera = camera();
            let seen = camera.see(note, size, reach);
            camera.zoom(1.5, seen.at, size, seen.grow);
            assert!(close(camera.see(note, size, reach).at, seen.at));
            let to = (seen.at.0 + 120., seen.at.1 - 60.);
            camera.drag(seen.at, to, size, seen.grow);
            assert!(close(camera.see(note, size, reach).at, to));
        }
    }

    #[test]
    fn the_whole_map_fits_the_area_from_any_side() {
        let (g, size) = (clusters(), (900., 700.));
        for by in [(0., 0.), (0.8, 0.3), (-1.4, 2.)] {
            let camera = g.fit(size, Pose::default().rolled(by));
            for &p in g.at.iter().filter(|&&p| length(p) <= g.reach) {
                let (x, y) = camera.see(p, size, g.reach).at;
                assert!((x - 450.).hypot(y - 350.) <= 350.5, "{x} {y}");
            }
        }
    }

    #[test]
    fn the_picked_note_is_the_one_painted_on_top() {
        let (mut g, size) = (clusters(), (900., 700.));
        for p in &mut g.at { *p = [5000., 0., 0.]; }
        (g.at[0], g.at[1]) = ([0., 0., -50.], [0., 0., 50.]);
        let middle = (450., 350.);
        let camera = g.fit(size, Pose::default());
        assert_eq!(g.pick(camera, size, middle, 4., None), Some(1));
        let mut lit = vec![false; 40];
        lit[0] = true;
        assert_eq!(g.pick(camera, size, middle, 4., Some(&lit)), Some(0));
        assert_eq!(g.pick(camera, size, (-500., -500.), 4., None), None);
        // Com a câmera no fundo do mapa, as da frente continuam em ordem.
        (g.at[0], g.at[1]) = ([0., 0., g.reach * 0.5], [0., 0., g.reach]);
        let behind = Camera { target: [0., 0., -g.reach], ..camera };
        assert_eq!(g.pick(behind, size, middle, 4., None), Some(1));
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
