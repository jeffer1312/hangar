//! O mapa da memória: as notas de cada lugar e as ligações entre elas, como o grafo do Obsidian. A Central mostra a
//! prévia do lugar com mais notas; o clique abre a página, com busca, zoom e a nota escolhida.
use super::*;
use super::costs::{dec, empty_state, error_state, loading_state, note_box, page_frame};
use super::device::Remote;
use super::memory_card::MemoryLayer;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use serde::Deserialize;

pub(crate) mod layout;
pub(crate) mod view;

use layout::Graph;
use view::MapView;

/// De quanto em quanto tempo a leitura se refaz com o mapa à vista, e quanto espera depois de uma falha.
const FRESH_FOR: Duration = Duration::from_secs(600);
const RETRY_AFTER: Duration = Duration::from_secs(60);

const PERSONAL: &str = "pessoal";
const KNOWLEDGE: &str = "conhecimento";

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub(crate) struct Note { pub(crate) id: String, pub(crate) title: String, #[serde(default)] pub(crate) kind: String }

/// Um lugar da memória; `links` são pares de posições em `notes`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub(crate) struct Place {
    pub(crate) id: String,
    pub(crate) label: String,
    #[serde(default)]
    pub(crate) notes: Vec<Note>,
    #[serde(default)]
    pub(crate) links: Vec<[usize; 2]>,
}

impl Place {
    /// As camadas vêm pelo id delas; os projetos, pelo nome.
    pub(super) fn name(&self) -> String {
        match self.id.as_str() {
            PERSONAL => tr("memory_page_place_personal"),
            KNOWLEDGE => tr("memory_page_place_knowledge"),
            _ => self.label.clone(),
        }
    }
}

#[derive(Deserialize)]
struct Answer { places: Vec<Place>, #[serde(default)] partial: bool }

/// Nenhum lugar lido e algum com falha é falha, não memória vazia.
fn read_answer(value: Value) -> Result<Answer, String> {
    let answer: Answer = serde_json::from_value(value).map_err(|_| tr("invalid_response"))?;
    if answer.partial && answer.places.is_empty() { Err(tr("memory_map_unreadable")) } else { Ok(answer) }
}

/// O id que o explorador da Memória usa: nas camadas ele leva o nome delas na frente.
fn explorer_id(place: &str, note: &str) -> String {
    if matches!(place, PERSONAL | KNOWLEDGE) { format!("{place}:{note}") } else { note.to_owned() }
}

/// O lugar com mais notas; empatados, o primeiro da resposta.
fn biggest(places: &[Arc<Place>]) -> Option<&Arc<Place>> { places.iter().rev().max_by_key(|p| p.notes.len()) }

/// A leitura nova com os lugares que não mudaram no mesmo `Arc`: o mapa deles não é calculado de novo.
fn keep_unchanged(old: &[Arc<Place>], new: Vec<Place>) -> Vec<Arc<Place>> {
    new.into_iter().map(|p| old.iter().find(|o| ***o == p).cloned().unwrap_or_else(|| Arc::new(p))).collect()
}

#[derive(Default)]
pub(super) struct MemoryMap {
    /// A página aberta por cima da janela.
    pub(super) open: bool,
    /// O lugar escolhido na página; sem ele, o com mais notas.
    chosen: Option<String>,
    view: Option<Entity<MapView>>,
    search: Option<Entity<InputState>>,
    _search_events: Option<Subscription>,
    places: Remote<Vec<Arc<Place>>>,
    /// O servidor não leu algum lugar.
    partial: bool,
    /// A releitura falhou e o que está na tela é o de antes.
    outdated: Option<String>,
    /// Servidor de antes desta rota.
    missing: bool,
    /// A memória está desligada no servidor: não há mapa a oferecer.
    off: bool,
    read_at: Option<Instant>,
    graphs: HashMap<String, Arc<Graph>>,
    /// Esconde as notas sem ligação.
    hide_loose: bool,
    /// Os lugares sendo arrumados fora da tela.
    building: HashSet<String>,
}

impl Hangar {
    /// O servidor respondeu, conhece a rota e tem a memória ligada: antes disso, nem o cartão nem a linha do catálogo aparecem.
    pub(super) fn memory_map_offered(&self) -> bool { { let map = &self.memory_map; map.places.value.is_some() && !map.missing && !map.off } }

    /// Lê o mapa quando ainda não leu nesta conexão ou quando a leitura envelheceu. Chamada a cada desenho de quem o mostra.
    pub(super) fn memory_map_wanted(&mut self, cx: &mut Context<Self>) {
        let map = &self.memory_map;
        if map.places.loading { return; }
        let failed = map.outdated.is_some() || matches!(map.places.value, Some(Err(_))) && !map.missing;
        let wait = if failed { RETRY_AFTER } else { FRESH_FOR };
        if map.read_at.is_some_and(|at| at.elapsed() < wait) { return; }
        self.load_memory_map(cx);
    }

    fn load_memory_map(&mut self, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let map = &mut self.memory_map;
        map.read_at = Some(Instant::now());
        let seq = map.places.start();
        self.server_get(vec!["memory".into(), "graph".into()], vec![], 30, cx, move |this, result, cx| {
            let map = &mut this.memory_map;
            if map.places.seq != seq { return; }
            cx.notify();
            map.missing = matches!(&result, Err(e) if matches!(e.status, Some(404 | 405)));
            map.off = matches!(&result, Err(e) if e.code.as_deref() == Some("memory_disabled"));
            let answer = match result {
                Ok(value) => read_answer(value),
                Err(e) if map.missing => { eprintln!("mapa da memória: o servidor não tem a rota ({:?})", e.status); Err(tr("memory_map_old_server")) }
                Err(_) if map.off => Err(tr("memory_map_off")),
                Err(e) => Err(Hangar::fetch_failure(&e)),
            };
            match answer {
                Ok(answer) => {
                    let places = keep_unchanged(map.places.ok().map(Vec::as_slice).unwrap_or_default(), answer.places);
                    map.graphs.retain(|id, _| places.iter().any(|p| &p.id == id));
                    (map.partial, map.outdated) = (answer.partial, None);
                    map.places.finish(seq, Ok(places));
                }
                // O mapa já lido continua na tela, com o aviso.
                Err(error) if !map.missing && !map.off && map.places.ok().is_some() => (map.places.loading, map.outdated) = (false, Some(error)),
                Err(error) => { map.places.finish(seq, Err(error)); }
            }
        });
    }

    /// O mapa do lugar. Sem ele, ou com ele velho, manda calcular fora da tela; o velho fica à vista até o novo ficar pronto.
    fn memory_map_graph(&mut self, place: &Arc<Place>, cx: &mut Context<Self>) -> Option<Arc<Graph>> {
        let known = self.memory_map.graphs.get(&place.id).cloned();
        if known.as_ref().is_some_and(|g| g.loose != self.memory_map.hide_loose && Arc::ptr_eq(&g.source, place)) { return known; }
        if self.memory_map.building.insert(place.id.clone()) {
            let (place, connection, loose) = (place.clone(), self.connection, !self.memory_map.hide_loose);
            let task = cx.background_executor().spawn(async move { Graph::build(place, loose) });
            cx.spawn(async move |this, cx| {
                let graph = Arc::new(task.await);
                let _ = this.update(cx, |this, cx| {
                    if this.connection != connection { return; }
                    let map = &mut this.memory_map;
                    map.building.remove(&graph.place.id);
                    // O lugar ou a escolha das soltas mudou no meio da conta: o próximo desenho pede a do novo.
                    if graph.loose != map.hide_loose && map.places.ok().is_some_and(|places| places.iter().any(|p| Arc::ptr_eq(p, &graph.source))) {
                        map.graphs.insert(graph.place.id.clone(), graph);
                    }
                    cx.notify();
                });
            }).detach();
        }
        known
    }

    /// Para o cartão da Central: o lugar com mais notas e o mapa dele, quando pronto; o erro da leitura no lugar deles.
    pub(super) fn memory_map_preview(&mut self, cx: &mut Context<Self>) -> Result<Option<(Arc<Place>, Option<Arc<Graph>>)>, String> {
        let place = match &self.memory_map.places.value {
            Some(Err(error)) => return Err(error.clone()),
            Some(Ok(places)) => biggest(places).cloned(),
            None => None,
        };
        Ok(place.map(|place| { let graph = self.memory_map_graph(&place, cx); (place, graph) }))
    }

    pub(super) fn retry_memory_map(&mut self, cx: &mut Context<Self>) {
        self.load_memory_map(cx);
        cx.notify();
    }

    /// Abre a página no lugar pedido.
    pub(super) fn open_memory_map(&mut self, place: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.connection_dialog { return; }
        self.close_pages(window, cx);
        self.close_popups();
        self.command_panel = false;
        (self.memory_map.open, self.memory_map.chosen) = (true, Some(place));
        match self.memory_map.search.clone() {
            Some(input) => input.update(cx, |input, cx| input.set_value("", window, cx)),
            None => {
                let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("memory_map_search")).clean_on_escape());
                self.memory_map._search_events = Some(cx.subscribe(&input, |this: &mut Hangar, input, event: &InputEvent, cx| {
                    let Some(view) = this.memory_map.view.clone() else { return };
                    match event {
                        InputEvent::Change => { let text = input.read(cx).value().to_string(); view.update(cx, |view, cx| view.find(&text, cx)); }
                        InputEvent::PressEnter { .. } => view.update(cx, |view, cx| view.next_found(cx)),
                        _ => return,
                    }
                    cx.notify();
                }));
                self.memory_map.search = Some(input);
            }
        }
        self.root_focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn close_memory_map(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.memory_map.open) {
            self.memory_map.view = None;
            self.root_focus.focus(window, cx);
            cx.notify();
        }
    }

    /// Esc: solta a nota escolhida; sem nota, fecha a página.
    pub(super) fn memory_map_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.memory_map.open { return false; }
        let released = self.memory_map.view.clone().is_some_and(|view| view.update(cx, |view, cx| view.release(cx)));
        if !released { self.close_memory_map(window, cx); }
        true
    }

    /// Outra conexão é outra memória; a página aberta fica e lê a nova.
    pub(super) fn reset_memory_map_connection(&mut self) {
        let map = std::mem::take(&mut self.memory_map);
        self.memory_map = MemoryMap { open: map.open, search: map.search, hide_loose: map.hide_loose, _search_events: map._search_events, ..Default::default() };
    }

    /// Abre a nota no explorador da Memória.
    fn memory_map_open_note(&mut self, place: String, note: String, window: &mut Window, cx: &mut Context<Self>) {
        let id = explorer_id(&place, &note);
        let layer = MemoryLayer::of("", Some(&place));
        let project = (layer == MemoryLayer::Project).then_some(place);
        self.close_memory_map(window, cx);
        self.memory_open_note(layer, id, project, None, window, cx);
    }

    fn toggle_map_loose(&mut self, cx: &mut Context<Self>) {
        self.memory_map.hide_loose = !self.memory_map.hide_loose;
        cx.notify();
    }

    fn show_map_place(&mut self, id: String, cx: &mut Context<Self>) {
        self.memory_map.chosen = Some(id);
        cx.notify();
    }

    pub(super) fn render_memory_map(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.memory_map_wanted(cx);
        let places = self.memory_map.places.ok().cloned().unwrap_or_default();
        let place = self.memory_map.chosen.as_ref().and_then(|id| places.iter().find(|p| &p.id == id))
            .or_else(|| biggest(&places)).cloned();
        let graph = place.as_ref().and_then(|place| self.memory_map_graph(place, cx));
        if let Some(graph) = graph.clone() {
            let needle = self.memory_map.search.as_ref().map(|input| input.read(cx).value().to_string()).unwrap_or_default();
            match self.memory_map.view.clone() {
                Some(view) => view.update(cx, |view, cx| view.show(graph, &needle, cx)),
                None => {
                    let hangar = cx.entity().downgrade();
                    self.memory_map.view = Some(cx.new(|cx| {
                        let mut view = MapView::new(graph, hangar, cx);
                        view.find(&needle, cx);
                        view
                    }));
                }
            }
        }
        let header = self.costs_header(tr("memory_map_title"), |this, window, cx| this.close_memory_map(window, cx), Vec::new(), cx);
        let map = &self.memory_map;
        let body = match (&map.places.value, graph, map.view.clone()) {
            (Some(Err(_)), ..) if map.places.loading => loading_state().into_any_element(),
            (Some(Err(error)), ..) if map.missing || map.off => empty_state(error.clone()).into_any_element(),
            (Some(Err(error)), ..) => error_state(error.clone(), cx.listener(|this, _, _, cx| this.retry_memory_map(cx))).into_any_element(),
            (Some(Ok(places)), ..) if places.is_empty() => empty_state(tr("memory_map_empty")).into_any_element(),
            (Some(Ok(_)), Some(graph), Some(view)) => div().size_full().flex().flex_col()
                .child(self.render_map_controls(&places, &graph, &view, cx))
                .when(map.partial, |el| el.child(div().px(px(16.)).pb(px(10.)).child(note_box(tr("memory_map_partial"), theme::warning()))))
                .children(map.outdated.as_ref().map(|error| div().px(px(16.)).pb(px(10.)).child(
                    note_box(tr("memory_map_outdated").replace("{erro}", error), theme::warning()).flex().items_center().justify_between().gap(px(10.))
                        .child(Button::new("memory-map-refresh").outline().xsmall().label(tr("retry"))
                            .on_click(cx.listener(|this, _, _, cx| this.retry_memory_map(cx)))))))
                .child(div().flex_1().min_h_0().child(view))
                .into_any_element(),
            _ => loading_state().into_any_element(),
        };
        page_frame(div().size_full().flex().flex_col().child(header).child(div().flex_1().min_h_0().child(body)))
    }

    /// O lugar, a busca, as contagens e os botões do mapa.
    fn render_map_controls(&self, places: &[Arc<Place>], graph: &Arc<Graph>, view: &Entity<MapView>, cx: &mut Context<Self>) -> Div {
        let current = graph.place.id.clone();
        let items: Vec<(String, String)> = places.iter()
            .map(|p| (p.id.clone(), format!("{} · {}", p.name(), dec(p.notes.len() as f64, 0)))).collect();
        let this = cx.entity().downgrade();
        let picker = Button::new("memory-map-place").outline().small().label(graph.place.name()).icon(IconName::ChevronDown)
            .accessibility_label(tr("memory_map_place"))
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                let mut menu = sidebar::menu_style(menu).min_w(px(260.)).max_h(px(420.)).scrollable(true);
                for (id, label) in items.clone() {
                    let (this, on) = (this.clone(), id == current);
                    menu = menu.item(PopupMenuItem::new(label).checked(on)
                        .on_click(move |_, _, cx| { let _ = this.update(cx, |this, cx| this.show_map_place(id.clone(), cx)); }));
                }
                menu
            });
        let search = self.memory_map.search.as_ref().map(|input| Input::new(input).small().w(px(240.)).cleanable(true)
            .aria_label(tr("memory_map_search")).prefix(chrome::small_icon(IconName::Search, 13., theme::faint())));
        let (found, spin) = { let view = view.read(cx); (view.found_counts(), view.spinning) };
        // Sem ligação nenhuma, as soltas são o mapa: não há o que esconder.
        let loose = graph.unlinked;
        let hideable = loose > 0 && loose < graph.source.notes.len();
        let counts = match found {
            Some((0, 0)) => tr("memory_map_found_none"),
            Some((n, 0)) => tr("memory_map_found").replace("{n}", &dec(n as f64, 0)),
            Some((n, hidden)) => format!("{} · {}", tr("memory_map_found").replace("{n}", &dec(n as f64, 0)),
                tr("memory_map_found_hidden").replace("{n}", &dec(hidden as f64, 0))),
            None => format!("{} · {}", counts_line(&graph.source, graph.links.len()), tr("memory_map_loose").replace("{n}", &dec(loose as f64, 0))),
        };
        let (turning, fitting) = (view.clone(), view.clone());
        div().flex_shrink_0().px(px(16.)).py(px(10.)).flex().flex_wrap().items_center().gap(px(10.))
            .child(picker).children(search)
            .child(div().text_size(px(12.5)).text_color(theme::muted()).child(counts))
            .child(div().flex_1())
            .when(hideable, |el| el.child(Button::new("memory-map-loose").outline().small()
                .icon(if self.memory_map.hide_loose { IconName::Eye } else { IconName::EyeOff })
                .label(tr(if self.memory_map.hide_loose { "memory_map_show_loose" } else { "memory_map_hide_loose" }))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_map_loose(cx)))))
            // Com "reduzir movimento" o mapa não gira: o botão não teria o que fazer.
            .child(Button::new("memory-map-spin").outline().small().disabled(cx.reduce_motion())
                .icon(if spin { IconName::Pause } else { IconName::Play }).label(tr(if spin { "memory_map_pause" } else { "memory_map_spin" }))
                .on_click(cx.listener(move |_, _, _, cx| { turning.update(cx, |view, cx| view.toggle_spin(cx)); cx.notify(); })))
            .child(Button::new("memory-map-fit").outline().small().icon(IconName::Maximize).label(tr("memory_map_fit"))
                .on_click(move |_, _, cx| fitting.update(cx, |view, cx| view.fit(cx))))
    }
}

/// "Notas: 412 · Ligações: 903".
pub(super) fn counts_line(place: &Place, links: usize) -> String {
    tr("memory_map_counts").replace("{notas}", &dec(place.notes.len() as f64, 0)).replace("{ligacoes}", &dec(links as f64, 0))
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    fn place(id: &str, notes: usize) -> Place {
        let notes = (0..notes).map(|i| Note { id: format!("notes/{i}"), title: String::new(), kind: "note".into() }).collect();
        Place { id: id.into(), label: id.into(), notes, links: Vec::new() }
    }

    #[test]
    fn the_answer_of_the_server_is_read() {
        let answer: Answer = serde_json::from_value(json!({"partial": true, "places": [{"id": "hangar", "label": "hangar",
            "notes": [{"id": "notes/a", "title": "A", "kind": "decision"}, {"id": "notes/b", "title": "B", "kind": "note"}], "links": [[0, 1]]}]})).unwrap();
        assert!(answer.partial);
        assert_eq!((answer.places[0].notes[0].kind.as_str(), answer.places[0].links.as_slice()), ("decision", &[[0, 1]][..]));
    }

    #[test]
    fn nothing_read_with_a_failure_is_not_an_empty_memory() {
        assert!(read_answer(json!({"places": [], "partial": true})).is_err());
        assert!(read_answer(json!({"places": [], "partial": false})).is_ok_and(|a| a.places.is_empty()));
    }

    #[test]
    fn the_preview_is_of_the_place_with_most_notes() {
        let places: Vec<_> = [place("a", 2), place("b", 5), place("c", 5)].into_iter().map(Arc::new).collect();
        assert_eq!(biggest(&places).map(|p| p.id.as_str()), Some("b"));
        assert!(biggest(&[]).is_none());
    }

    #[test]
    fn a_place_that_did_not_change_keeps_its_map() {
        let old = vec![Arc::new(place("a", 2)), Arc::new(place("b", 3))];
        let new = keep_unchanged(&old, vec![place("a", 2), place("b", 4)]);
        assert!(Arc::ptr_eq(&new[0], &old[0]) && !Arc::ptr_eq(&new[1], &old[1]));
    }

    #[test]
    fn notes_of_the_layers_open_by_the_qualified_id() {
        assert_eq!(explorer_id("pessoal", "notes/a"), "pessoal:notes/a");
        assert_eq!(explorer_id("conhecimento", "rust/a"), "conhecimento:rust/a");
        assert_eq!(explorer_id("hangar", "notes/a"), "notes/a");
    }
}
