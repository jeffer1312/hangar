//! O desenho da mudança: o palco com as duas máquinas, o caminho e as esferas das sessões; o cartão de quem vai e a linha do
//! andamento. Só dados entram: a janela e a novidade desenham com as mesmas peças.
use super::*;
use super::plan::{Step, StepKind};
use super::super::main_machine::stage::{self, Clock, Curve, Ring, Spot, Stroke, mix, on_curve};
use crate::motion::{MAIN_MACHINE_GLIDE as GLIDE, MAIN_MACHINE_RISE as RISE, MAIN_MACHINE_SHOW as SHOW};
use std::f32::consts::PI;
use std::rc::Rc;

/// Altura do palco; com mais de uma máquina embaixo, os nomes delas pedem `MANY` a mais.
pub(crate) const HEIGHT: f32 = 216.;
const MANY: f32 = 26.;

/// `below`: quantas máquinas ficam embaixo da escolhida.
pub(super) fn height(below: usize) -> f32 { HEIGHT + if below > 1 { MANY } else { 0. } }

/// Abaixo disto os nomes ficam sob as máquinas, como no celular.
const NARROW: f32 = 520.;
/// Quantas esferas cabem em volta de uma máquina; a última vira a conta do resto.
const ORBS: usize = 5;

/// Uma máquina do palco: `lines` é o que se sabe dela.
#[derive(Clone, Debug)]
pub(crate) struct Place { pub icon: IconName, pub name: String, pub lines: Vec<String>, pub usable: bool }

/// A esfera de uma sessão. `slot`: o lugar dela em volta da máquina; `from`: de onde ela veio voando, e quando; `travel`: quanto do caminho já andou, de 0 a 1.
#[derive(Clone, Debug)]
pub(crate) struct Rider { pub slot: usize, pub glyph: SharedString, pub shown: f32, pub from: Option<Anchor>, pub travel: f32, pub sending: bool }

/// Um ponto do palco e a hora em que algo saiu dele.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Anchor { pub at: Spot, pub since: f32 }

type Pick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

pub(crate) struct Stage<'a> {
    pub width: f32,
    /// Segundos desde que o palco abriu; `still`: tudo já no fim.
    pub now: f32,
    pub still: bool,
    pub here: &'a Place,
    pub there: &'a Place,
    /// As outras máquinas, com o índice que `pick` recebe.
    pub others: &'a [(usize, Place)],
    pub route: Option<String>,
    pub riders: &'a [Rider],
    /// Quantas sessões o grupo tem: o lugar de cada uma não muda quando outra entra ou sai.
    pub slots: usize,
    /// Quantos itens fora do git vão, quando a conta mudou, de onde o último veio e quanto já andaram.
    pub files: usize,
    pub files_at: f32,
    pub files_from: Option<Anchor>,
    pub files_travel: f32,
    /// Quanto da escolha já virou a ida, e quanto dela já acabou bem.
    pub go: f32,
    pub done: f32,
    /// Quando a última sessão chegou.
    pub landed: Option<f32>,
    pub pick: Option<Pick>,
}

struct Shape { here: Spot, there: Spot, main: Curve, narrow: bool }

fn shape(width: f32) -> Shape {
    let narrow = width < NARROW;
    let (here, there) = if narrow { ((width * 0.2, 104.), (width * 0.79, 70.)) } else { ((width * 0.197, 104.), (width * 0.676, 72.)) };
    let (from, to) = (here.0 + 42., there.0 - 42.);
    let bend = ((to - from) * 0.34).min(74.);
    Shape { here, there, main: [(from, here.1), (from + bend, here.1 - 6.), (to - bend, there.1 - 34.), (to, there.1)], narrow }
}

/// Onde a máquina `index` das `count` de baixo fica, e a largura do nome dela.
fn below(shape: &Shape, width: f32, count: usize, index: usize) -> (Spot, f32) {
    if count == 1 { return ((shape.there.0, 164.), 150.); }
    let start = shape.here.0 + 40.;
    let room = (width - 14. - start) / count as f32;
    ((start + room * (index as f32 + 0.5), 164.), room - 6.)
}

/// O lugar da esfera `index` de `count` em volta da máquina.
fn fan(index: usize, count: usize) -> Spot {
    match count {
        0 | 1 => (0., -46.),
        2 | 3 => [(-27., -37.), (0., -46.), (27., -37.)][if count == 2 { index * 2 } else { index.min(2) }],
        many => { let part = index as f32 / (many - 1) as f32; (mix(-38., 38., part), -33. - 14. * (PI * part).sin()) }
    }
}

fn plus(a: Spot, b: Spot) -> Spot { (a.0 + b.0, a.1 + b.1) }
fn between(a: Spot, b: Spot, t: f32) -> Spot { (mix(a.0, b.0, t), mix(a.1, b.1, t)) }

/// De `rest` pelo caminho até `end`: a ponta de cada lado sai e entra no lugar da esfera.
fn along(curve: &Curve, rest: Spot, end: Spot, travel: f32) -> Spot {
    const EDGE: f32 = 0.06;
    if travel <= 0. { return rest; }
    if travel < EDGE { return between(rest, curve[0], travel / EDGE); }
    if travel > 1. - EDGE { return between(curve[3], end, (travel - 1. + EDGE) / EDGE); }
    on_curve(curve, (travel - EDGE) / (1. - 2. * EDGE))
}

/// O trecho de `from` a `to` da curva.
fn piece(curve: &Curve, from: f32, to: f32) -> Vec<Vec<Spot>> {
    if to - from < 0.005 { return Vec::new(); }
    vec![(0..=12).map(|i| on_curve(curve, mix(from, to, i as f32 / 12.))).collect()]
}

fn teal() -> Hsla { rgb(0x7ed0c0).into() }
fn teal_ink() -> Hsla { rgb(0x0c2b26).into() }

/// A esfera é clara nos dois temas: a marca do agente leva a tinta que se lê sobre ela.
fn sphere(glyph: &str, side: f32) -> Div {
    let ink: Hsla = match glyph {
        "codex" => rgb(0x1d1b1e).into(),
        "kimi" => rgb(0x7061c2).into(),
        "opencode" => rgb(0x3f3f46).into(),
        glyph => theme::provider(glyph).0,
    };
    div().size(px(side)).flex_shrink_0().rounded_full().bg(rgb(0xf3eff0)).flex().items_center().justify_center()
        .child(chrome::provider_logo(glyph, side * 0.58, ink).unwrap_or_else(|| chrome::hangar_mark(side * 0.58, ink)))
}

fn placed(at: Spot, side: f32) -> Div { div().absolute().left(px(at.0 - side / 2.)).top(px(at.1 - side / 2.)).size(px(side)) }

fn tile(place: &Place, at: Spot, side: f32, shown: f32, lit: f32, done: f32) -> Div {
    let (radius, scale) = (px(side * 0.306), side / 62.);
    let (accent, good) = (theme::accent(), theme::success());
    placed(at, side).opacity(shown)
        .child(div().absolute().inset_0().rounded(radius).border_1().border_color(theme::glass_border())
            .bg(linear_gradient(180., linear_color_stop(theme::elevated(), 0.), linear_color_stop(theme::raised(), 1.))).shadow(theme::card_shadow()))
        .when(lit > 0.01, |el| el.child(div().absolute().inset_0().rounded(radius).opacity(lit).bg(stage::accent_fill())
            .shadow(vec![stage::halo(accent.opacity(0.14), 0., 6. * scale, 0.), stage::halo(accent.opacity(0.42), 34. * scale, 0., 10. * scale)])))
        .when(done > 0.01, |el| el.child(div().absolute().inset_0().rounded(radius).opacity(done).bg(good)
            .shadow(vec![stage::halo(good.opacity(0.14), 0., 6. * scale, 0.), stage::halo(good.opacity(0.35), 34. * scale, 0., 10. * scale)])))
        .child(div().absolute().inset_0().flex().items_center().justify_center()
            .child(chrome::small_icon(place.icon, side * 0.45, if lit.max(done) > 0.5 { theme::on_accent() } else { theme::body_text() })))
}

/// O nome e o que se sabe da máquina: embaixo dela, ou ao lado.
fn label(place: &Place, at: Spot, side: f32, room: f32, beside: bool, small: bool, shown: f32) -> Div {
    let text = div().absolute().w(px(room)).flex().flex_col().opacity(shown)
        .child(div().w_full().truncate().text_size(px(if small { 13. } else { 14. })).font_weight(if small { FontWeight::MEDIUM } else { FontWeight::SEMIBOLD }).child(place.name.clone()))
        .children(place.lines.iter().map(|line| div().w_full().text_size(px(12.5)).line_height(relative(1.3)).text_color(theme::muted()).whitespace_normal().line_clamp(2).child(line.clone())));
    if beside { text.left(px(at.0 + side / 2. + if small { 11. } else { 27. })).top(px(at.1 - if small { 18. } else { 29. })) }
        else { text.left(px(at.0 - room / 2.)).top(px(at.1 + side / 2. + if small { 5. } else { 7. })).text_center() }
}

fn badge(count: String, at: Spot, side: f32) -> Div {
    placed(at, side).rounded(px(side / 3.)).bg(teal()).border(px(1.5)).border_color(theme::raised()).flex().items_center().justify_center()
        .text_size(px(side / 2.)).font_weight(FontWeight::SEMIBOLD).text_color(teal_ink()).child(count)
}

pub(crate) fn stage(s: Stage) -> Div {
    let shape = shape(s.width);
    let clock = Clock { now: s.now, still: s.still };
    let accent = theme::accent();
    let quiet = 1. - s.go;
    let line = clock.run(0.75, GLIDE.lasting(700));
    let usable = s.there.usable;
    let mut strokes = vec![Stroke { parts: stage::dotted(&shape.main, 0.), width: 2., color: theme::accent_text().opacity(0.55 * clock.run(0.65, SHOW)) }];
    if usable { strokes.push(Stroke { parts: stage::solid(&shape.main, line), width: 2.6, color: accent }); }
    for index in 0..s.others.len() {
        let (at, _) = below(&shape, s.width, s.others.len(), index);
        let (from, to) = ((shape.main[0].0, shape.here.1 + 8.), (at.0 - 32., at.1));
        // Com várias embaixo, só a primeira tem espaço para o traço chegar de lado.
        if quiet <= 0.01 || index > 0 || to.0 < from.0 + 20. { continue; }
        let curve = [from, (from.0 + 70., from.1 + 12.), (to.0 - 58., to.1), to];
        strokes.push(Stroke { parts: stage::dotted(&curve, 0.), width: 1.6, color: theme::faint().opacity(0.8 * quiet * clock.run(0.8, SHOW)) });
    }
    // Um brilho corre o caminho enquanto nada acabou.
    if usable && !s.still && s.now > 1.5 && s.done < 0.99 {
        let head = GLIDE.ease((((s.now - 1.5) % 2.2) / 2.2 * 1.4).min(1.)) * 1.09;
        strokes.push(Stroke { parts: piece(&shape.main, (head - 0.09).max(0.), head.min(1.)), width: 3., color: theme::on_accent().opacity(0.75 * (1. - s.done)) });
    }
    let mut rings = Vec::new();
    if let Some(part) = s.landed.filter(|_| !s.still).map(|at| (s.now - at) / 0.8).filter(|part| (0. ..1.).contains(part)) {
        let ease = SHOW.ease(part);
        rings.push(Ring { center: shape.there, radius: mix(34., 66., ease), color: if s.done > 0.5 { theme::success() } else { accent }.opacity(0.8 * (1. - part)), width: 2. });
    }
    let pop = |at: f32, side: f32| side * mix(0.8, 1., clock.spring(at, 0.55));

    let others = s.others.iter().enumerate().filter(|_| quiet > 0.01).map(|(index, (id, place))| {
        let (at, room) = below(&shape, s.width, s.others.len(), index);
        let (beside, id) = (s.others.len() == 1 && !shape.narrow, *id);
        let shown = clock.run(0.54 + index as f32 * 0.05, SHOW.lasting(200)) * quiet * if place.usable { 0.9 } else { 0.5 };
        let area = if beside { (at.0 - 26., at.1 - 26., 52. + room, 52.) } else { (at.0 - room / 2., at.1 - 26., room, 78.) };
        div().child(tile(place, at, pop(0.54 + index as f32 * 0.05, 44.), shown, 0., 0.)).child(label(place, at, 44., room, beside, true, shown))
            .when_some(s.pick.clone().filter(|_| place.usable), |el, pick| el.child(div().id(SharedString::from(format!("machine-move-machine-{id}")))
                .debug_selector(move || format!("machine-move-machine-{id}")).role(Role::Button).aria_label(format!("{} · {}", place.name, place.lines.join(" · ")))
                .focusable().tab_stop(true).absolute().left(px(area.0)).top(px(area.1)).w(px(area.2)).h(px(area.3)).rounded(px(14.)).cursor_pointer()
                .hover(|el| el.bg(theme::text().opacity(0.05))).focus_visible(|el| el.shadow(vec![stage::halo(theme::accent_focus(), 0., 2., 0.)]))
                .on_click(move |_, window, cx| pick(id, window, cx))))
    }).collect::<Vec<_>>();

    let slots = s.slots.min(ORBS);
    let rest = s.riders.iter().filter(|rider| rider.slot + 1 >= ORBS).count().saturating_sub(1);
    let mut orbs = Vec::new();
    let mut folded = false;
    for rider in s.riders {
        let slot = rider.slot.min(ORBS - 1);
        if slot + 1 == ORBS && std::mem::replace(&mut folded, true) { continue; }
        let (home, end) = (plus(shape.here, fan(slot, slots)), plus(shape.there, fan(slot, slots)));
        let mut at = along(&shape.main, home, end, rider.travel);
        let mut scale = 1. - 0.14 * (PI * rider.travel.clamp(0., 1.)).sin();
        if let Some(from) = rider.from.filter(|from| !s.still && s.now - from.since < 0.6) {
            let part = GLIDE.ease((s.now - from.since) / 0.6);
            at = between(from.at, home, part);
            at.1 -= 46. * (PI * part).sin();
            scale = mix(1.1, 1., part) + 0.12 * (PI * part).sin();
        }
        if rider.sending && !s.still {
            for dot in 0..3 {
                let part = ((s.now * 0.8 + dot as f32 / 3.) % 1.) * rider.travel;
                orbs.push(placed(on_curve(&shape.main, part), 6.).rounded_full().bg(theme::accent_text()).opacity(0.75 * (PI * (part / rider.travel.max(0.01))).sin()));
            }
        }
        let side = 36. * scale;
        let last = slot + 1 == ORBS && rest > 0;
        orbs.push(placed(at, side).opacity(rider.shown).rounded_full().shadow(vec![stage::halo(theme::raised(), 0., 3., 0.), stage::halo(gpui_kit::black().opacity(0.4), 16., 0., 6.)])
            .map(|el| if last { el.bg(rgb(0xf3eff0)).flex().items_center().justify_center().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(0x1d1b1e)).child(format!("+{}", rest + 1)) }
                else { el.child(sphere(&rider.glyph, side)) }));
    }

    let corner = (29., 27.);
    let (nest, land) = (plus(shape.here, corner), plus(shape.there, corner));
    let bump = clock.bump(s.files_at, 0.3);
    let files = (s.files > 0).then(|| badge(s.files.to_string(), along(&shape.main, nest, land, s.files_travel), 24. * (mix(0.8, 1., clock.spring(1.35, 0.5)) + 0.18 * bump)).opacity(clock.run(1.35, SHOW.lasting(180))));
    let flying = s.files_from.filter(|from| !s.still && s.now - from.since < 0.58).map(|from| {
        let part = GLIDE.ease((s.now - from.since) / 0.58);
        let at = between(from.at, nest, part);
        badge(String::new(), (at.0, at.1 - 30. * (PI * part).sin()), 24.).child(chrome::small_icon(IconName::FileText, 13., teal_ink()))
    });

    let middle = on_curve(&shape.main, 0.5);
    let route = s.route.map(|route| div().absolute().left(px(middle.0 - 80. + if shape.narrow { 8. } else { 22. })).top(px(middle.1 + if shape.narrow { 18. } else { 24. })).w(px(160.)).flex().justify_center()
        .opacity(clock.run(1.2, SHOW.lasting(300)) * (1. - s.done))
        .child(div().px(px(10.)).py(px(3.)).rounded_full().bg(theme::accent_dim()).border_1().border_color(accent.opacity(0.28)).text_size(px(12.)).font_weight(FontWeight::MEDIUM)
            .text_color(theme::accent_text()).whitespace_nowrap().child(route)));
    let (big, side) = (pop(0.42, 62.), pop(0.25, 62.));
    let room = if shape.narrow { s.width * 0.4 } else { s.width - shape.there.0 - 66. };
    let here = Place { lines: if s.done > 0.5 { Vec::new() } else { s.here.lines.clone() }, ..s.here.clone() };
    div().relative().flex_shrink_0().w(px(s.width)).h(px(height(s.others.len()))).child(stage::drawing(rings, strokes))
        .children(others)
        .child(tile(&here, shape.here, side, clock.run(0.25, SHOW.lasting(180)) * (1. - 0.5 * s.done), 0., 0.))
        .child(label(&here, shape.here, 62., (shape.here.0 * 2.).min(150.), false, false, clock.run(0.3, SHOW.lasting(300)) * (1. - 0.5 * s.done)))
        .child(tile(s.there, shape.there, big, clock.run(0.42, SHOW.lasting(180)) * if usable { 1. } else { 0.55 }, if usable { clock.run(1.15, SHOW.lasting(300)) * (1. - s.done) } else { 0. }, s.done))
        .child(label(s.there, shape.there, 62., room, !shape.narrow, false, clock.run(0.5, SHOW.lasting(300))))
        .children(route).children(files).children(orbs).children(flying)
}

/// O cartão de uma sessão em "Quem vai". `on`: quanto dela está escolhida.
pub(crate) fn rider_card(glyph: &str, name: String, note: String, on: f32) -> Div {
    div().relative().h(px(118.)).rounded(px(16.)).pt(px(14.)).px(px(10.)).flex().flex_col().items_center().bg(theme::text().opacity(0.03))
        .child(div().absolute().inset_0().rounded(px(16.)).border(px(1.5)).border_dashed().border_color(theme::text().opacity(0.17 * (1. - on))))
        .when(on > 0.01, |el| el.child(div().absolute().inset_0().rounded(px(16.)).opacity(on).bg(theme::accent().opacity(0.14)).border(px(1.5)).border_color(theme::accent())))
        .child(sphere(glyph, 40.).opacity(mix(0.5, 1., on)))
        .child(div().mt(px(8.)).max_w_full().truncate().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).opacity(mix(0.6, 1., on)).child(name))
        .child(div().max_w_full().truncate().text_size(px(12.5)).text_color(theme::muted()).child(note))
        .when(on > 0.01, |el| el.child(div().absolute().right(px(9.)).top(px(9.)).size(px(19.)).rounded_full().opacity(on).bg(theme::accent())
            .flex().items_center().justify_center().child(chrome::small_icon(IconName::Check, 12., theme::on_accent()))))
}

/// A linha de uma sessão na ida: `part` enche a linha e o anel; `settled` é quanto do fim já entrou.
pub(crate) fn step_row(glyph: &str, name: String, step: &Step, machine: &str, part: f32, settled: f32) -> Div {
    let (accent, good) = (theme::accent(), theme::success());
    let (done, bad) = (step.kind == StepKind::Done, matches!(step.kind, StepKind::Failed | StepKind::Silent));
    let ink = if done { good } else if bad { theme::warning() } else { theme::muted() };
    let turn = |sweep: f32| vec![stage::arc((13., 13.), 10.5, -90., sweep)];
    let mut ring = vec![Stroke { parts: turn(360.), width: 2.6, color: theme::text().opacity(0.13) }];
    if part > 0.01 { ring.push(Stroke { parts: turn(360. * part), width: 2.6, color: accent }); }
    let live = if step.settled() { 1. - settled } else { 1. };
    div().relative().overflow_hidden().min_h(px(64.)).px(px(14.)).py(px(10.)).rounded(px(16.)).flex().items_center().gap(px(13.)).bg(theme::text().opacity(0.035)).border_1().border_color(theme::border())
        .when(live > 0.01 && part > 0., |el| el.child(div().absolute().left_0().top_0().bottom_0().w(relative(part)).opacity(live)
            .bg(linear_gradient(90., linear_color_stop(accent.opacity(0.06), 0.), linear_color_stop(accent.opacity(0.2), 1.)))))
        .when(done && settled > 0.01, |el| el.child(div().absolute().inset_0().rounded(px(15.)).opacity(settled).bg(good.opacity(0.09)).border_1().border_color(good.opacity(0.28))))
        .child(sphere(glyph, 36.))
        .child(div().relative().flex_1().min_w_0().flex().flex_col()
            .child(div().truncate().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(name))
            .child(div().text_size(px(13.)).text_color(ink).whitespace_normal().line_clamp(3).child(step.text(machine))))
        .child(div().relative().size(px(26.)).flex_shrink_0()
            .when(live > 0.01 && !bad, |el| el.child(div().absolute().inset_0().opacity(live).child(stage::drawing(Vec::new(), ring))))
            .when(done && settled > 0.01, |el| el.child(placed((13., 13.), 26. * mix(0.7, 1., settled)).rounded_full().opacity(settled.clamp(0., 1.)).bg(good)
                .flex().items_center().justify_center().child(chrome::small_icon(IconName::Check, 15., theme::raised()))))
            .when(bad, |el| el.child(div().absolute().inset_0().flex().items_center().justify_center().child(chrome::small_icon(IconName::CircleAlert, 22., theme::warning())))))
}

/// Uma etiqueta de "Fora do git". `on`: vai junto.
pub(super) fn chip_face(icon: IconName, name: String, note: String, on: f32) -> Div {
    let edge = Hsla { a: 0.8, ..teal() };
    div().relative().h(px(36.)).max_w_full().pl(px(10.)).pr(px(12.)).rounded(px(11.)).flex().items_center().gap(px(7.))
        .child(div().absolute().inset_0().rounded(px(11.)).border(px(1.5)).border_dashed().border_color(theme::text().opacity(0.17 * (1. - on))))
        .when(on > 0.01, |el| el.child(div().absolute().inset_0().rounded(px(11.)).opacity(on).bg(teal().opacity(0.13)).border(px(1.5)).border_color(edge)))
        .child(div().relative().size(px(17.)).flex_shrink_0()
            .child(div().absolute().inset_0().opacity(1. - on).child(chrome::small_icon(icon, 16., theme::faint())))
            .child(div().absolute().inset_0().opacity(on).child(chrome::small_icon(IconName::Check, 16., theme::success()))))
        .child(div().min_w_0().truncate().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).child(name))
        .child(div().flex_shrink_0().text_size(px(12.5)).text_color(theme::muted()).child(note))
}

/// A barra do peso: um trecho por sessão e o dos arquivos.
pub(super) fn weight_bar(sessions: &[f32], files: f32) -> Div {
    let accent = theme::accent();
    let count = sessions.len().max(1) as f32;
    let segment = |color: Hsla, part: f32| div().h_full().rounded(px(3.)).bg(color).flex_basis(relative(part)).flex_shrink_1().min_w(px(if part > 0. { 7. } else { 0. }));
    div().h(px(8.)).w_full().rounded(px(9.)).bg(theme::text().opacity(0.08)).overflow_hidden().flex().gap(px(2.))
        .children(sessions.iter().enumerate().map(|(index, part)| segment(Hsla { l: (accent.l + 0.16 * index as f32 / count).min(0.92), ..accent }, *part)))
        .when(files > 0., |el| el.child(segment(teal(), files)))
}

/// Uma peça entrando: sobe 12 px e aparece.
pub(super) fn enter(el: Div, clock: Clock, at: f32) -> Div {
    let shown = clock.run(at, RISE.lasting(340));
    el.relative().opacity(shown).top(px(12. * (1. - shown)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    /// A esfera sai do lugar dela aqui, passa pelo caminho e pousa no lugar dela lá, sem salto no meio.
    #[test]
    fn a_session_travels_from_its_place_here_to_its_place_there_without_a_jump() {
        for width in [598., 360.] {
            let shape = shape(width);
            let (home, end) = (plus(shape.here, fan(0, 3)), plus(shape.there, fan(0, 3)));
            let at = |travel: f32| along(&shape.main, home, end, travel);
            assert_eq!(at(0.), home);
            let last = at(1.);
            assert!((last.0 - end.0).abs() < 0.1 && (last.1 - end.1).abs() < 0.1, "{last:?} {end:?}");
            for step in 0..200 {
                let (a, b) = (at(step as f32 / 200.), at((step + 1) as f32 / 200.));
                assert!((a.0 - b.0).hypot(a.1 - b.1) < 14., "salto em {step}: {a:?} {b:?}");
            }
        }
    }

    #[test]
    fn every_machine_below_fits_the_stage() {
        for (width, count) in [(598., 1), (598., 4), (360., 3)] {
            for index in 0..count {
                let ((x, _), room) = below(&shape(width), width, count, index);
                assert!(x - 22. >= 0. && x + 22. <= width && (count == 1 || x + room / 2. <= width), "{width} {count} {index}: {x} {room}");
            }
        }
    }
}
