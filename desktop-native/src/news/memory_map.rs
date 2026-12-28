//! `mapa-da-memoria`: o mapa girando, uma nota que se acende com as ligadas a ela e o mapa inteiro de volta.
use std::{sync::{Arc, OnceLock}, time::Instant};
use gpui_kit::*;
use crate::{app::memory_map::{Note, Place, layout::{Graph, Pose}, view::Scene}, theme};

const CYCLE: f32 = 6.;
const STEP: f32 = 1. / 30.;

/// Uma memória de mentira: cinco assuntos, cada um com as notas em volta, ligados entre si.
fn sample() -> Arc<Graph> {
    static GRAPH: OnceLock<Arc<Graph>> = OnceLock::new();
    GRAPH.get_or_init(|| {
        const HUBS: usize = 5;
        const NOTES: usize = 60;
        let notes = (0..NOTES).map(|i| Note {
            id: i.to_string(), title: String::new(),
            kind: match i % 7 { 0 | 3 => "decision", 1 | 5 => "solution", _ => "note" }.into(),
        }).collect();
        let around = (HUBS..NOTES).map(|i| [i * i % HUBS, i]);
        let across = [[0, 1], [1, 2], [2, 3], [3, 4], [0, 3], [7, 21], [12, 33], [18, 40]];
        Arc::new(Graph::build(Arc::new(Place { id: "news".into(), label: String::new(), notes, links: around.chain(across).collect() }), true))
    }).clone()
}

pub(super) fn render(started: Instant, width: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    let elapsed = started.elapsed().as_secs_f32();
    // Parada, a miniatura mostra a nota acesa, que é o que o mapa ensina.
    let (turned, focused) = if cx.reduce_motion() { (0.3, true) } else {
        super::repaint_in(STEP, window, cx);
        (elapsed * 0.4 % std::f32::consts::TAU, (2.4..4.8).contains(&(elapsed % CYCLE)))
    };
    let mut scene = Scene::whole(sample(), Pose::default().rolled((turned, 0.)).rolled((0., 0.35)));
    scene.focus = focused.then_some(1);
    let height = if width < px(260.) { 74. } else { 220. };
    div().id("news-memory-map").w(width).h(px(height)).rounded(px(9.)).border_1().border_color(theme::border()).bg(theme::background())
        .overflow_hidden()
        .child(canvas(|_, _, _| (), move |bounds, _, window, cx| scene.paint(bounds, window, cx)).size_full())
        .into_any_element()
}
