//! "O que ela guardou": de onde ver à esquerda (as camadas, a empresa e os projetos), as notas do lugar no meio e a nota
//! aberta à direita. Tudo pelas rotas do dono, sem sessão: `/api/memory/places`, `/api/memory/place` e `/api/memory/team`.
use super::*;
use super::super::page_kit::{HoldState, grid_columns};
use super::api::{ListedNote, Note, PlaceList, PlaceRead, Places};
use super::team::TeamView;
use crate::app::folder_picker::{folder_key, root_of};
use crate::app::memory_card::MemoryLayer;
use serde_json::{Value, json};

/// Uma página de notas por pedido, como o servidor aceita.
pub(super) const PAGE: u64 = 30;

/// O lugar escolhido à esquerda.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum PlaceKey { Personal, Knowledge, Team, Project(String) }

impl PlaceKey {
    /// Como `/api/memory/place` o recebe; a empresa tem rota própria.
    pub(super) fn wire(&self) -> Option<String> {
        match self {
            PlaceKey::Personal => Some("pessoal".into()),
            PlaceKey::Knowledge => Some("conhecimento".into()),
            PlaceKey::Project(id) => Some(format!("projeto:{id}")),
            PlaceKey::Team => None,
        }
    }
}

/// A ordem da lista.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Sort { #[default] Recent, Used, Never }

impl Sort {
    pub(super) const ALL: [Sort; 3] = [Sort::Recent, Sort::Used, Sort::Never];

    fn wire(self) -> &'static str {
        match self { Sort::Recent => "recent", Sort::Used => "used", Sort::Never => "never" }
    }

    pub(super) fn label(self) -> String {
        tr(match self { Sort::Recent => "memory_page_sort_recent", Sort::Used => "memory_page_sort_used", Sort::Never => "memory_page_sort_never" })
    }
}

/// O filtro por tipo: o valor do servidor (nenhum = todas), o rótulo e a dica.
pub(super) const KINDS: [(Option<&str>, &str, Option<&str>); 5] = [
    (None, "memory_page_kind_all", None),
    (Some("decision"), "memory_page_kind_decisions", Some("memory_page_kind_decisions_tip")),
    (Some("solution"), "memory_page_kind_solutions", Some("memory_page_kind_solutions_tip")),
    (Some("note"), "memory_page_kind_notes", Some("memory_page_kind_notes_tip")),
    (Some("summary"), "memory_page_kind_summaries", Some("memory_page_kind_summaries_tip")),
];

/// As notas do lugar já lidas, página a página.
#[derive(Default)]
pub(super) struct Listing {
    pub(super) notes: Vec<ListedNote>,
    pub(super) total: u64,
    pub(super) capped: bool,
    pub(super) next: Option<u64>,
    pub(super) paused: Option<bool>,
    pub(super) loading: bool,
    pub(super) more: bool,
    pub(super) loaded: bool,
    pub(super) error: Option<String>,
    seq: u64,
}

/// Os campos do explorador, criados no primeiro desenho.
pub(super) struct Inputs {
    pub(super) filter: Entity<InputState>,
    pub(super) search: Entity<InputState>,
    pub(super) teach: Entity<InputState>,
    pub(super) topic: Entity<InputState>,
    /// O texto de dica que cada campo mostra agora: o filtro (0) e "Ensinar algo" (1) mudam com o lugar.
    pub(super) hints: [String; 2],
    _subs: Vec<Subscription>,
}

/// A ação da nota esperando o servidor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Busy { Teach, Save, Pin, History, Share, Pause, Forget, Publish, Discard }

#[derive(Default)]
pub(super) struct Explorer {
    pub(super) places: Remote<Places>,
    places_for: Option<u64>,
    pub(super) place: Option<PlaceKey>,
    pub(super) show_all: bool,
    pub(super) inputs: Option<Inputs>,
    pub(super) sort: Sort,
    pub(super) kind: Option<&'static str>,
    pub(super) query: String,
    query_seq: u64,
    pub(super) list: Listing,
    pub(super) selected: Option<String>,
    pub(super) read: Remote<PlaceRead>,
    pub(super) editor: Option<Entity<TextareaState>>,
    /// A nota como estava ao abrir "Corrigir": a revisão dela vai na gravação, para uma leitura
    /// que chegue depois não transformar o texto antigo editado em sobrescrita sem conflito.
    pub(super) fix_base: Option<Note>,
    pub(super) history: Option<Result<Vec<Note>, String>>,
    pub(super) busy: Option<Busy>,
    /// O servidor disse que o projeto já tem rascunho: a nota espera "Substituir".
    pub(super) ask_replace: bool,
    pub(super) failure: Option<String>,
    /// O que deu errado ao ensinar: fica embaixo da caixa "Ensinar algo".
    pub(super) teach_failure: Option<String>,
    /// Segurar para esquecer, descartar ou retirar.
    pub(super) hold: HoldState<()>,
    /// A linha que sai depois de esquecida e a que acabou de entrar.
    pub(super) leaving: Option<(String, Instant)>,
    pub(super) fresh: Option<(String, Instant)>,
    /// Limpar a caixa "Ensinar algo" no próximo desenho (a resposta chega sem janela).
    clear_teach: bool,
    /// Limpar a busca no próximo desenho: a nota pedida pela conversa abre com a lista inteira do lugar.
    clear_search: bool,
    pub(super) team: TeamView,
    /// A nota que a conversa pediu para abrir, esperando os lugares chegarem.
    wanted: Option<(Wanted, String)>,
    /// Essa nota fica na lista mesmo fora da primeira página do lugar.
    keep_open: Option<String>,
    /// A rolagem de cada coluna, para a roda ficar na coluna enquanto ela tem para onde ir. A da nota aberta
    /// é refeita quando a nota muda: outra nota começa do topo.
    pub(super) places_scroll: ScrollHandle,
    pub(super) notes_head_scroll: ScrollHandle,
    pub(super) notes_list_scroll: ScrollHandle,
    detail_scroll: (String, ScrollHandle),
}

/// O lugar da nota pedida pela conversa: o projeto pelo id que o resultado da ferramenta trouxe; sem ele, pela pasta
/// da sessão.
#[derive(Clone, Debug, PartialEq)]
enum Wanted { Place(PlaceKey), Project { id: Option<String>, cwd: Option<String> } }

impl Explorer {
    pub(super) fn clear_teach_later(&mut self) { self.clear_teach = true; }

    /// O nome, o caminho e a quantidade do lugar escolhido.
    pub(super) fn project(&self, id: &str) -> Option<&super::api::Project> {
        self.places.ok()?.projects.iter().find(|p| p.id == id)
    }

    pub(super) fn layer_count(&self, id: &str) -> Option<u64> {
        self.places.ok()?.layers.iter().find(|l| l.id == id).map(|l| l.count)
    }

    pub(super) fn team_supported(&self) -> bool { self.places.ok().is_some_and(|p| p.team_supported) }

    /// A resposta de "Ensinar algo" chegou. Se o dono trocou de lugar no meio do pedido, a lista e o "ocupado" já são
    /// do outro lugar: devolve `false` e não mexe neles.
    fn teach_answered(&mut self, taught_in: &PlaceKey) -> bool {
        if self.place.as_ref() != Some(taught_in) { return false; }
        if self.busy == Some(Busy::Teach) { self.busy = None; }
        true
    }

    /// Põe a nota ensinada no topo da lista; a lista relida no meio do pedido pode já trazê-la.
    fn add_taught(&mut self, note: Note) -> String {
        let id = note.id.clone();
        if !self.list.notes.iter().any(|n| n.note.id == id) {
            self.list.notes.insert(0, ListedNote { note, uses: Default::default() });
            self.list.total += 1;
        }
        self.fresh = Some((id.clone(), Instant::now()));
        id
    }

    /// A página da lista chegou: só depois de marcada como lida a nota pedida pela conversa pode entrar nela.
    /// A nota posta antes no topo (pedida pela conversa ou ensinada) não se repete quando a página dela chega.
    fn list_page(&mut self, page: PlaceList, more: bool) {
        if more {
            let listed: std::collections::HashSet<String> = self.list.notes.iter().map(|n| n.note.id.clone()).collect();
            self.list.notes.extend(page.notes.into_iter().filter(|n| !listed.contains(&n.note.id)));
        } else {
            self.list.notes = page.notes;
        }
        (self.list.total, self.list.capped, self.list.next, self.list.loaded, self.list.error) = (page.total, page.total_capped, page.next_offset, true, None);
        if page.paused.is_some() { self.list.paused = page.paused; }
        self.keep_listed();
    }

    /// A nota aberta pela conversa entra no topo quando a página do lugar não a trouxe: sem estar na lista, ela não abre.
    /// Lista filtrada não a recebe: a nota pedida não passou pelo filtro.
    fn keep_listed(&mut self) {
        let Some(id) = self.keep_open.as_deref() else { return };
        if !self.query.is_empty() || self.kind.is_some() { return; }
        if !self.list.loaded || self.list.notes.iter().any(|n| n.note.id == id) { return; }
        let Some(read) = self.read.ok().filter(|r| r.note.id == id) else { return };
        self.list.notes.insert(0, ListedNote { note: read.note.clone(), uses: read.uses.uses.clone() });
    }

    /// A nota pedida pela conversa não abriu: o motivo fica no detalhe e a lista volta a ser só a do lugar.
    fn wanted_read_failed(&mut self, id: &str) {
        if self.keep_open.as_deref() != Some(id) { return; }
        let Some(Err(error)) = &self.read.value else { return };
        (self.failure, self.selected, self.keep_open) = (Some(error.clone()), None, None);
    }

    /// A nota aberta: a da lista, com o que a leitura trouxe por cima quando já chegou.
    pub(super) fn current(&self) -> Option<(&ListedNote, Option<&PlaceRead>)> {
        let id = self.selected.as_deref()?;
        let listed = self.list.notes.iter().find(|n| n.note.id == id)?;
        Some((listed, self.read.ok().filter(|r| r.note.id == id)))
    }
}

/// O projeto da pasta da sessão: o de caminho igual ou que a contém (o mais fundo); sem caminho que bata, o de mesmo nome
/// da pasta.
fn project_of(places: &Places, cwd: &str) -> Option<PlaceKey> {
    let paths = places.projects.iter().filter_map(|p| p.path.as_ref()).filter(|path| !folder_key(path).is_empty());
    let base = crate::composer::basename(cwd);
    root_of(cwd, paths).and_then(|root| places.projects.iter().find(|p| p.path.as_ref() == Some(root)))
        .or_else(|| places.projects.iter().find(|p| !base.is_empty() && p.label == base))
        .map(|p| PlaceKey::Project(p.id.clone()))
}

/// O lugar da nota pedida, se a página o conhece; projeto que ela não conhece não abre nota de outro lugar.
fn wanted_place(places: &Places, wanted: Wanted) -> Option<PlaceKey> {
    let key = match wanted {
        Wanted::Place(key) => Some(key),
        Wanted::Project { id, cwd } => id.map(PlaceKey::Project).filter(|key| place_exists(places, key))
            .or_else(|| cwd.and_then(|cwd| project_of(places, &cwd))),
    };
    key.filter(|key| place_exists(places, key))
}

/// O lugar padrão: o projeto mexido por último; sem projeto, Pessoal.
fn default_place(places: &Places) -> PlaceKey {
    places.projects.first().map_or(PlaceKey::Personal, |p| PlaceKey::Project(p.id.clone()))
}

/// O lugar escolhido ainda existe na resposta nova.
fn place_exists(places: &Places, key: &PlaceKey) -> bool {
    match key {
        PlaceKey::Project(id) => places.projects.iter().any(|p| &p.id == id),
        PlaceKey::Team => places.team_supported,
        _ => true,
    }
}

impl Hangar {
    /// Abrir a página relê os lugares; o lugar e a nota escolhidos ficam.
    pub(super) fn memory_explorer_opened(&mut self) {
        self.settings_ui.memory_page.explorer.places_for = None;
    }

    /// Abre a página na nota que a conversa mostrou; o projeto é `project` (o id do resultado) ou sai de `cwd`, a pasta
    /// da sessão.
    pub(in crate::app) fn memory_open_note(&mut self, layer: MemoryLayer, id: String, project: Option<String>, cwd: Option<String>,
        window: &mut Window, cx: &mut Context<Self>) {
        let wanted = match layer {
            MemoryLayer::Personal => Wanted::Place(PlaceKey::Personal),
            MemoryLayer::Knowledge => Wanted::Place(PlaceKey::Knowledge),
            MemoryLayer::Project => Wanted::Project { id: project, cwd },
        };
        self.settings_ui.memory_page.explorer.wanted = Some((wanted, id));
        self.open_settings(Page::Memory, window, cx);
    }

    pub(super) fn render_memory_explorer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let ex = &mut self.settings_ui.memory_page.explorer;
        // Outra conexão é outro servidor: os projetos, a nota aberta e o que esperava resposta eram do anterior.
        if ex.places_for.is_some_and(|seen| seen != self.connection) {
            let inputs = ex.inputs.take();
            *ex = Explorer { inputs, ..Default::default() };
        }
        self.memory_explorer_inputs(window, cx);
        if self.settings_ui.memory_page.explorer.places_for != Some(self.connection) && self.api.is_some() { self.load_memory_places(cx); }
        let viewport = window.viewport_size();
        let columns = grid_columns(f32::from(viewport.width));
        let tall = f32::from(viewport.height);
        // Altura fixa pela janela e cada coluna rola sozinha: nota longa não estica a página nem empurra as outras colunas.
        let pane_h = explorer_heights(columns, tall);
        let places = self.render_memory_places(columns, pane_h.cap, window, cx);
        let notes = self.render_memory_notes(window, cx);
        // A rolagem é da nota aberta: outra nota ou outro lugar começa do topo; a mesma nota relida fica onde estava.
        let ex = &self.settings_ui.memory_page.explorer;
        let open = if ex.place == Some(PlaceKey::Team) { format!("{:?}", ex.team.selected) } else { format!("{:?}", ex.selected) };
        let scroll_id = SharedString::from(format!("memory-detail-scroll-{:?}-{open}", ex.place));
        let ex = &mut self.settings_ui.memory_page.explorer;
        if ex.detail_scroll.0 != scroll_id.as_ref() {
            ex.detail_scroll = (scroll_id.to_string(), ScrollHandle::new());
        }
        let detail_scroll = ex.detail_scroll.1.clone();
        let detail = self.render_memory_detail(window, cx);
        let detail = div().relative().flex().flex_col().min_w_0().min_h_0().child(crate::app::nested_scroll::stop_wheel_when_scrollable(div().id(scroll_id).min_w_0().overflow_y_scroll()
            .track_scroll(&detail_scroll)
            .map(|el| match (columns, pane_h.detail) {
                (3, _) => el.flex_1().min_h_0(),
                (_, Some(h)) => el.h(px(h)),
                _ => el.max_h(px(pane_h.cap)),
            }).child(detail), detail_scroll.clone()))
            .child(div().absolute().inset_0().child(Scrollbar::vertical(&detail_scroll).mode(ScrollbarMode::Always)));
        let line = theme::settings_card_border();
        let grow = |mut el: Div, by: f32| { el.style().flex_grow = Some(by); el.style().flex_basis = Some(relative(0.).into()); el.min_w_0() };
        let panes = match columns {
            3 => div().flex().h(px(pane_h.top))
                .child(places.w(px(260.)).flex_shrink_0())
                .child(grow(notes, 1.15).border_l_1().border_color(line))
                .child(grow(detail, 1.).border_l_1().border_color(line)),
            2 => div().flex().flex_col()
                .child(div().flex().h(px(pane_h.top)).child(places.w(px(230.)).flex_shrink_0()).child(notes.flex_1().min_w_0().border_l_1().border_color(line)))
                .child(detail.border_t_1().border_color(line)),
            _ => div().flex().flex_col().child(places).child(notes.h(px(pane_h.top)).border_t_1().border_color(line)).child(detail.border_t_1().border_color(line)),
        };
        div().flex().flex_col().min_w_0()
            .child(div().mx(px(2.)).mb(px(12.)).flex().flex_wrap().items_baseline().gap_x(px(12.))
                .child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr("memory_page_kept_title")))
                .child(div().text_size(px(13.)).text_color(theme::muted()).child(tr("memory_page_kept_hint"))))
            .child(panes.w_full().min_w_0().rounded(px(16.)).overflow_hidden().border_1().border_color(line)
                .bg(theme::settings_card()).shadow(theme::card_shadow()))
    }

    /// Os campos nascem com a janela; a caixa "Ensinar algo" se limpa aqui depois de guardar.
    fn memory_explorer_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ex = &mut self.settings_ui.memory_page.explorer;
        if let Some(inputs) = &ex.inputs {
            if std::mem::take(&mut ex.clear_teach) {
                let teach = inputs.teach.clone();
                teach.update(cx, |input, cx| input.set_value("", window, cx));
            }
            if std::mem::take(&mut ex.clear_search) {
                let search = inputs.search.clone();
                search.update(cx, |input, cx| input.set_value("", window, cx));
            }
            return;
        }
        let filter = cx.new(|cx| InputState::new(window, cx));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(tr("memory_page_search")));
        let teach = cx.new(|cx| InputState::new(window, cx));
        let topic = cx.new(|cx| InputState::new(window, cx).placeholder(tr("memory_page_teach_topic")));
        let subs = vec![
            cx.subscribe(&filter, |_: &mut Hangar, _, event: &InputEvent, cx| if matches!(event, InputEvent::Change) { cx.notify(); }),
            cx.subscribe(&search, |this: &mut Hangar, input, event: &InputEvent, cx| if matches!(event, InputEvent::Change) {
                let text = input.read(cx).value().trim().to_owned();
                this.memory_search_changed(text, cx);
            }),
            cx.subscribe_in(&teach, window, |this: &mut Hangar, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.memory_teach(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }),
            cx.subscribe_in(&topic, window, |this: &mut Hangar, _, event: &InputEvent, window, cx| if matches!(event, InputEvent::PressEnter { .. }) {
                this.memory_teach(window, cx);
            }),
        ];
        ex.inputs = Some(Inputs { filter, search, teach, topic, hints: Default::default(), _subs: subs });
    }

    /// Troca a dica de um campo só quando ela mudou: trocar a cada desenho faria o campo se redesenhar sem parar.
    pub(super) fn memory_hint(&mut self, slot: usize, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(inputs) = self.settings_ui.memory_page.explorer.inputs.as_mut() else { return };
        if inputs.hints[slot] == text { return; }
        inputs.hints[slot] = text.clone();
        let field = if slot == 0 { inputs.filter.clone() } else { inputs.teach.clone() };
        field.update(cx, |input, cx| input.set_placeholder(text, window, cx));
    }

    /// POST numa rota da memória; a resposta só vale para a conexão que pediu.
    pub(super) fn memory_post(&mut self, path: &'static [&'static str], body: Value, seconds: u64, cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Result<Value, Failure>, &mut Context<Self>) + 'static) {
        let Some(api) = self.api.clone() else { return };
        let connection = self.connection;
        let task = self.runtime.spawn(async move { api.server_send(reqwest::Method::POST, path, Some(body), seconds).await });
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|error| Err(Failure::local(error.to_string())));
            let _ = this.update(cx, |this, cx| if this.connection == connection { done(this, result, cx) });
        }).detach();
    }

    /// O pedido `/api/memory/place` do lugar escolhido.
    pub(super) fn memory_place_post(&mut self, mut body: Value, cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Result<Value, Failure>, &mut Context<Self>) + 'static) {
        let Some(wire) = self.settings_ui.memory_page.explorer.place.as_ref().and_then(PlaceKey::wire) else { return };
        body["place"] = json!(wire);
        self.memory_post(&["memory", "place"], body, 30, cx, done);
    }

    pub(in crate::app::settings) fn load_memory_places(&mut self, cx: &mut Context<Self>) {
        let connection = self.connection;
        let ex = &mut self.settings_ui.memory_page.explorer;
        ex.places_for = Some(connection);
        let seq = ex.places.start();
        self.server_get(vec!["memory".into(), "places".into()], vec![], 20, cx, move |this, result, cx| {
            let result = result.map_err(|e| if e.status == Some(404) { tr("memory_page_stats_old") } else { Hangar::fetch_failure(&e) })
                .and_then(|value| serde_json::from_value::<Places>(value).map_err(|_| tr("invalid_response")));
            let ex = &mut this.settings_ui.memory_page.explorer;
            if !ex.places.finish(seq, result) { return; }
            // Lugares que falharam também gastam o pedido: senão a nota abriria num recarregar qualquer, mais tarde.
            let wanted = ex.wanted.take();
            let Some(places) = ex.places.ok() else { cx.notify(); return };
            if let Some((wanted, id)) = wanted {
                match wanted_place(places, wanted.clone()) {
                    Some(key) => {
                        // A nota pedida abre com a lista inteira do lugar: sem o tipo filtrado nem a busca.
                        this.settings_ui.memory_page.explorer.kind = None;
                        this.memory_start_place(key, cx);
                        let ex = &mut this.settings_ui.memory_page.explorer;
                        (ex.keep_open, ex.clear_search) = (Some(id.clone()), true);
                        this.load_memory_note(id, cx);
                        return;
                    }
                    None => {
                        eprintln!("memória: a nota {id} pedida pela conversa não está nos lugares desta máquina ({wanted:?})");
                        this.memory_page_toast(tr("tool_memory_note_elsewhere"), cx);
                    }
                }
            }
            let ex = &mut this.settings_ui.memory_page.explorer;
            let Some(places) = ex.places.ok() else { cx.notify(); return };
            let keep = ex.place.as_ref().filter(|key| place_exists(places, key)).cloned();
            if keep.is_none() {
                let key = default_place(places);
                this.memory_start_place(key, cx);
            }
            cx.notify();
        });
    }

    /// Trocar de lugar pela lista: zera a busca e abre a primeira nota do lugar.
    pub(super) fn memory_choose_place(&mut self, key: PlaceKey, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_ui.memory_page.explorer.place.as_ref() == Some(&key) { return; }
        if let Some(inputs) = &self.settings_ui.memory_page.explorer.inputs {
            let search = inputs.search.clone();
            search.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.memory_start_place(key, cx);
    }

    fn memory_start_place(&mut self, key: PlaceKey, cx: &mut Context<Self>) {
        let ex = &mut self.settings_ui.memory_page.explorer;
        ex.place = Some(key);
        ex.keep_open = None;
        ex.query.clear();
        ex.list = Listing { seq: ex.list.seq + 1, ..Default::default() };
        ex.selected = None;
        ex.read.reset();
        (ex.editor, ex.history, ex.busy, ex.failure) = (None, None, None, None);
        ex.hold.clear();
        (ex.ask_replace, ex.teach_failure) = (false, None);
        ex.team.reset();
        self.load_memory_list(false, cx);
        cx.notify();
    }

    /// A busca relê a lista um instante depois da última tecla.
    fn memory_search_changed(&mut self, text: String, cx: &mut Context<Self>) {
        let ex = &mut self.settings_ui.memory_page.explorer;
        // A limpeza que abre a nota pedida já chega com a busca vazia e para aqui, sem soltar a nota.
        if ex.query == text { return; }
        (ex.query, ex.keep_open) = (text, None);
        ex.query_seq += 1;
        let seq = ex.query_seq;
        if ex.place == Some(PlaceKey::Team) { cx.notify(); return; }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            let _ = this.update(cx, |this, cx| if this.settings_ui.memory_page.explorer.query_seq == seq { this.load_memory_list(false, cx) });
        }).detach();
    }

    pub(super) fn memory_set_sort(&mut self, sort: Sort, cx: &mut Context<Self>) {
        let ex = &mut self.settings_ui.memory_page.explorer;
        if ex.sort == sort { return; }
        (ex.sort, ex.keep_open) = (sort, None);
        self.load_memory_list(false, cx);
    }

    pub(super) fn memory_set_kind(&mut self, kind: Option<&'static str>, cx: &mut Context<Self>) {
        let ex = &mut self.settings_ui.memory_page.explorer;
        if ex.kind == kind { return; }
        (ex.kind, ex.keep_open) = (kind, None);
        self.load_memory_list(false, cx);
    }

    /// A primeira página do lugar (ou a seguinte, com `more`).
    pub(super) fn load_memory_list(&mut self, more: bool, cx: &mut Context<Self>) {
        let ex = &mut self.settings_ui.memory_page.explorer;
        let Some(place) = ex.place.clone() else { return };
        if place == PlaceKey::Team { self.load_memory_team(cx); return; }
        let offset = if more { match ex.list.next { Some(next) => next, None => return } } else { 0 };
        ex.list.seq += 1;
        let seq = ex.list.seq;
        if more { ex.list.more = true; } else { (ex.list.loading, ex.list.error) = (true, None); }
        let mut body = json!({"action": "list", "sort": ex.sort.wire(), "query": ex.query, "offset": offset, "limit": PAGE});
        if let Some(kind) = ex.kind { body["kind"] = json!(kind); }
        cx.notify();
        self.memory_place_post(body, cx, move |this, result, cx| {
            let ex = &mut this.settings_ui.memory_page.explorer;
            if ex.list.seq != seq { return; }
            (ex.list.loading, ex.list.more) = (false, false);
            match result.map_err(|e| Hangar::fetch_failure(&e)).and_then(|v| serde_json::from_value::<PlaceList>(v).map_err(|_| tr("invalid_response"))) {
                Ok(page) => {
                    ex.list_page(page, more);
                    // Sem nota aberta por falha da pedida, o erro fica à vista até o dono escolher outra.
                    if ex.selected.is_none() && ex.failure.is_none() && let Some(first) = ex.list.notes.first().map(|n| n.note.id.clone()) {
                        this.load_memory_note(first, cx);
                    }
                }
                Err(error) => ex.list.error = Some(error),
            }
            cx.notify();
        });
    }

    /// Abre a nota: a lista já mostra o texto; a leitura traz o arquivo, o uso por dia e a revisão atual.
    pub(super) fn load_memory_note(&mut self, id: String, cx: &mut Context<Self>) {
        let ex = &mut self.settings_ui.memory_page.explorer;
        ex.selected = Some(id.clone());
        (ex.editor, ex.history, ex.failure) = (None, None, None);
        ex.hold.clear();
        ex.ask_replace = false;
        if ex.busy.is_some_and(|b| b != Busy::Teach && b != Busy::Pause) { ex.busy = None; }
        let seq = ex.read.start();
        cx.notify();
        self.memory_place_post(json!({"action": "read", "id": id}), cx, move |this, result, cx| {
            let result = result.map_err(|e| if e.code.as_deref() == Some("memory_not_found") { tr("tool_memory_note_missing") } else { Hangar::fetch_failure(&e) })
                .and_then(|v| serde_json::from_value::<PlaceRead>(v).map_err(|_| tr("invalid_response")));
            let ex = &mut this.settings_ui.memory_page.explorer;
            if let Ok(read) = &result && let Some(listed) = ex.list.notes.iter_mut().find(|n| n.note.id == read.note.id) {
                listed.note = read.note.clone();
            }
            if ex.read.finish(seq, result) { ex.wanted_read_failed(&id); }
            ex.keep_listed();
            cx.notify();
        });
    }

    /// Depois de ensinar ou esquecer: as contagens à esquerda e os números da semana mudam.
    pub(super) fn memory_counts_changed(&mut self, cx: &mut Context<Self>) {
        (self.settings_ui.memory_page.stats_for, self.settings_ui.memory_page.activity_for) = (None, None);
        self.load_memory_places(cx);
    }

    /// Ensinar pelo campo de baixo do título: vira nota do lugar (ou rascunho da equipe).
    pub(super) fn memory_teach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ex = &self.settings_ui.memory_page.explorer;
        let Some(inputs) = &ex.inputs else { return };
        if ex.busy.is_some() { return; }
        let text = inputs.teach.read(cx).value().trim().to_owned();
        if text.is_empty() { return; }
        let Some(place) = ex.place.clone() else { return };
        if place == PlaceKey::Team { self.memory_team_teach(text, cx); return; }
        let title = teach_title(&text);
        let mut note = json!({"title": title, "body": text, "kind": "note"});
        if place == PlaceKey::Knowledge {
            let topic = inputs.topic.read(cx).value().trim().to_owned();
            if topic.is_empty() {
                let field = inputs.topic.clone();
                self.settings_ui.memory_page.explorer.teach_failure = Some(tr("memory_page_teach_topic_needed"));
                field.update(cx, |input, cx| input.focus(window, cx));
                cx.notify();
                return;
            }
            note["topic"] = json!(topic);
        }
        let ex = &mut self.settings_ui.memory_page.explorer;
        (ex.busy, ex.teach_failure) = (Some(Busy::Teach), None);
        cx.notify();
        self.memory_place_post(json!({"action": "save", "note": note}), cx, move |this, result, cx| {
            let ex = &mut this.settings_ui.memory_page.explorer;
            let here = ex.teach_answered(&place);
            match result.map_err(|e| Hangar::fetch_failure(&e)).and_then(|v| serde_json::from_value::<Note>(v["note"].clone()).map_err(|_| tr("invalid_response"))) {
                Ok(note) => {
                    ex.clear_teach = true;
                    if here {
                        let id = ex.add_taught(note);
                        this.load_memory_note(id, cx);
                    }
                    this.memory_page_toast(tr("memory_page_taught"), cx);
                    this.memory_counts_changed(cx);
                }
                Err(error) => ex.teach_failure = Some(tr("memory_page_teach_failed").replace("{erro}", &error)),
            }
            cx.notify();
        });
    }

    /// "Anotando" do projeto: pausa só a captura deste projeto; o que já guardou fica.
    pub(super) fn memory_set_paused(&mut self, paused: bool, label: String, cx: &mut Context<Self>) {
        let ex = &mut self.settings_ui.memory_page.explorer;
        if ex.busy == Some(Busy::Pause) { return; }
        let before = ex.list.paused;
        (ex.busy, ex.list.paused) = (Some(Busy::Pause), Some(paused));
        cx.notify();
        self.memory_place_post(json!({"action": "pause", "paused": paused}), cx, move |this, result, cx| {
            let ex = &mut this.settings_ui.memory_page.explorer;
            ex.busy = None;
            match result {
                Ok(value) => {
                    ex.list.paused = value["paused"].as_bool().or(Some(paused));
                    let key = if paused { "memory_page_paused_toast" } else { "memory_page_resumed_toast" };
                    this.memory_page_toast(tr(key).replace("{projeto}", &label), cx);
                }
                Err(error) => {
                    ex.list.paused = before;
                    this.memory_page_toast(Hangar::fetch_failure(&error), cx);
                }
            }
            cx.notify();
        });
    }

    /// Abre a pasta ou o arquivo quando o servidor é esta máquina e o caminho existe aqui; senão, copia o caminho.
    pub(super) fn memory_open_or_copy(&mut self, path: String, cx: &mut Context<Self>) {
        match self.memory_local_path(&path) {
            Some(local) => cx.open_with_system(&local),
            None => {
                cx.write_to_clipboard(ClipboardItem::new_string(path));
                self.memory_page_toast(tr("memory_page_path_copied"), cx);
            }
        }
    }

    pub(super) fn memory_local_path(&self, path: &str) -> Option<std::path::PathBuf> {
        let local = std::path::PathBuf::from(path);
        (self.api.as_ref().is_some_and(Api::is_loopback) && local.exists()).then_some(local)
    }

    /// Segurar para esquecer, descartar ou retirar: ao fim do tempo, `finish` roda com o que estava segurado.
    pub(super) fn memory_start_hold(&mut self, key: String, focus: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        let ex = &mut self.settings_ui.memory_page.explorer;
        // A tecla segurada se repete: a espera que já corre segue.
        if ex.hold.holding(&key) || ex.busy.is_some() { return; }
        ex.hold.start(key, (), focus, window, cx, |this, key, cx| this.memory_finish_hold(key, cx), |this, cx| this.memory_stop_hold(cx));
    }

    pub(super) fn memory_stop_hold(&mut self, cx: &mut Context<Self>) {
        if self.settings_ui.memory_page.explorer.hold.stop() { cx.notify(); }
    }

    fn memory_finish_hold(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.settings_ui.memory_page.explorer.hold.finish(key).is_none() { return; }
        cx.notify();
        // Fora da página, a nota segurada já não está à vista: não apaga.
        if self.settings != Some(Page::Memory) { return; }
        if let Some(id) = key.strip_prefix("note:") { self.memory_forget(id.to_owned(), cx); }
        else if let Some(team) = key.strip_prefix("team:") { self.memory_team_hold_done(team.to_owned(), cx); }
    }
}

/// As alturas do explorador pela janela: a faixa de cima (as três colunas, ou lugares e notas), a nota aberta quando ela
/// tem altura própria (duas colunas) e o teto de cada painel empilhado (uma coluna).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PaneHeights { pub(super) top: f32, pub(super) detail: Option<f32>, pub(super) cap: f32 }

pub(super) fn explorer_heights(columns: u16, window_h: f32) -> PaneHeights {
    let cap = window_h * 0.6;
    match columns {
        3 => PaneHeights { top: (window_h * 0.74).clamp(560., 820.), detail: None, cap },
        2 => PaneHeights { top: (window_h * 0.6).clamp(420., 640.), detail: Some((window_h * 0.55).clamp(360., 640.)), cap },
        _ => PaneHeights { top: (window_h * 0.6).clamp(420., 640.), detail: None, cap },
    }
}

/// O título da nota ensinada: o próprio texto, cortado em 70 caracteres.
pub(super) fn teach_title(text: &str) -> String {
    let line = text.lines().next().unwrap_or(text).trim();
    if line.chars().count() > 70 { format!("{}…", line.chars().take(68).collect::<String>().trim_end()) } else { line.to_owned() }
}

#[cfg(test)]
mod tests {
    use super::{Busy, Explorer, Note, PaneHeights, PlaceKey, PlaceList, PlaceRead, Places, Wanted, explorer_heights, project_of, teach_title,
        wanted_place};

    fn note_json(id: &str) -> serde_json::Value {
        serde_json::json!({"id": id, "revision": 1, "title": "t", "body": "b", "kind": "note",
            "validity": "current", "pinned": false, "updated_at": "2026-01-01T00:00:00Z"})
    }

    fn note(id: &str) -> Note { serde_json::from_value(note_json(id)).unwrap() }

    #[test]
    fn a_note_taught_before_switching_places_stays_out_of_the_new_list() {
        let mut ex = Explorer { place: Some(PlaceKey::Project("b".into())), busy: Some(Busy::Teach), ..Default::default() };
        assert!(!ex.teach_answered(&PlaceKey::Project("a".into())));
        // O "ocupado" é do lugar novo: a resposta do antigo não o solta.
        assert_eq!(ex.busy, Some(Busy::Teach));
        assert!(ex.list.notes.is_empty());

        assert!(ex.teach_answered(&PlaceKey::Project("b".into())));
        assert_eq!(ex.busy, None);
    }

    #[test]
    fn the_taught_note_enters_once_even_if_the_reread_list_has_it() {
        let mut ex = Explorer::default();
        assert_eq!(ex.add_taught(note("n1")), "n1");
        assert_eq!(ex.add_taught(note("n1")), "n1");
        assert_eq!((ex.list.notes.len(), ex.list.total), (1, 1));
        assert_eq!(ex.fresh.as_ref().map(|(id, _)| id.as_str()), Some("n1"));
    }

    #[test]
    fn the_taught_title_is_the_first_line_cut_at_70() {
        assert_eq!(teach_title("build pesado é um por vez"), "build pesado é um por vez");
        assert_eq!(teach_title("primeira\nsegunda"), "primeira");
        let long = "a".repeat(80);
        assert_eq!(teach_title(&long), format!("{}…", "a".repeat(68)));
    }

    #[test]
    fn the_explorer_height_follows_the_window_within_its_limits() {
        assert_eq!(explorer_heights(3, 1000.).top, 740.);
        assert_eq!(explorer_heights(3, 600.).top, 560.);
        assert_eq!(explorer_heights(3, 1400.).top, 820.);
        assert_eq!(explorer_heights(3, 1000.).detail, None);
        assert_eq!(explorer_heights(2, 1000.), PaneHeights { top: 600., detail: Some(550.), cap: 600. });
        assert_eq!(explorer_heights(2, 500.), PaneHeights { top: 420., detail: Some(360.), cap: 300. });
        assert_eq!(explorer_heights(1, 2000.).top, 640.);
    }

    #[test]
    fn the_session_folder_finds_its_project_also_on_windows() {
        let project = |id: &str, label: &str, path: Option<&str>| serde_json::json!({"id": id, "label": label, "path": path, "dir": "", "count": 0});
        let places: Places = serde_json::from_value(serde_json::json!({"layers": [], "storage_dir": "", "projects": [
            project("raiz", "raiz", Some("/")),
            project("home", "j", Some("/home/j")),
            project("hangar", "hangar", Some("/home/j/hangar/")),
            project("win", "App", Some("C:\\Src\\App")),
            project("solto", "solto", None),
        ]})).unwrap();
        let of = |cwd: &str| project_of(&places, cwd);
        assert_eq!(of("/home/j/hangar/crates"), Some(PlaceKey::Project("hangar".into())), "o mais fundo");
        assert_eq!(of("/home/jx"), None, "prefixo de nome não é a mesma pasta, e a raiz / não conta");
        assert_eq!(of("c:\\src\\app\\web"), Some(PlaceKey::Project("win".into())), "Windows sem distinguir maiúsculas");
        assert_eq!(of("/outra/solto"), Some(PlaceKey::Project("solto".into())), "sem caminho que bata, o nome da pasta");
        assert_eq!(of("D:\\x\\solto\\"), Some(PlaceKey::Project("solto".into())));
    }

    #[test]
    fn the_note_opened_from_the_chat_enters_the_list_when_the_read_arrives_first() {
        let mut ex = Explorer { keep_open: Some("n9".into()), ..Default::default() };
        let read: PlaceRead = serde_json::from_value(serde_json::json!({"note": note_json("n9"), "file": "/x.md", "uses": {"reads": 0}})).unwrap();
        let seq = ex.read.start();
        ex.read.finish(seq, Ok(read));
        // A leitura chegou com a lista ainda vazia: não entra agora.
        ex.keep_listed();
        assert!(ex.list.notes.is_empty());
        let page: PlaceList = serde_json::from_value(serde_json::json!({"notes": [note_json("n1")], "total": 40})).unwrap();
        ex.list_page(page, false);
        let ids: Vec<&str> = ex.list.notes.iter().map(|n| n.note.id.as_str()).collect();
        assert_eq!(ids, ["n9", "n1"], "a página sem a nota pedida a recebe no topo");
        assert!(ex.list.loaded);
    }

    #[test]
    fn the_note_kept_on_top_is_not_repeated_when_its_page_arrives() {
        let mut ex = Explorer { keep_open: Some("n35".into()), ..Default::default() };
        let read: PlaceRead = serde_json::from_value(serde_json::json!({"note": note_json("n35"), "file": "/x.md", "uses": {"reads": 0}})).unwrap();
        let seq = ex.read.start();
        ex.read.finish(seq, Ok(read));
        let first: PlaceList = serde_json::from_value(serde_json::json!({"notes": [note_json("n1"), note_json("n2")], "total": 4, "next_offset": 2})).unwrap();
        ex.list_page(first, false);
        let second: PlaceList = serde_json::from_value(serde_json::json!({"notes": [note_json("n35"), note_json("n4")], "total": 4})).unwrap();
        ex.list_page(second, true);
        let ids: Vec<&str> = ex.list.notes.iter().map(|n| n.note.id.as_str()).collect();
        assert_eq!(ids, ["n35", "n1", "n2", "n4"], "a nota do topo não ganha uma segunda linha");
        assert_eq!(ex.list.next, None, "o deslocamento é o do servidor");
    }

    #[test]
    fn a_filtered_list_does_not_get_the_note_opened_from_the_chat() {
        let read: PlaceRead = serde_json::from_value(serde_json::json!({"note": note_json("n9"), "file": "/x.md", "uses": {"reads": 0}})).unwrap();
        for (query, kind) in [("rota", None), ("", Some("decision"))] {
            let mut ex = Explorer { keep_open: Some("n9".into()), query: query.into(), kind, ..Default::default() };
            let seq = ex.read.start();
            ex.read.finish(seq, Ok(read.clone()));
            let page: PlaceList = serde_json::from_value(serde_json::json!({"notes": [note_json("n1")], "total": 1})).unwrap();
            ex.list_page(page, false);
            let ids: Vec<&str> = ex.list.notes.iter().map(|n| n.note.id.as_str()).collect();
            assert_eq!(ids, ["n1"], "query {query:?}, kind {kind:?}");
        }
    }

    #[test]
    fn a_failed_read_of_the_note_from_the_chat_shows_why_and_frees_the_list() {
        let mut ex = Explorer { keep_open: Some("n9".into()), selected: Some("n9".into()), ..Default::default() };
        // Outra nota que falhou não mexe na pedida.
        let seq = ex.read.start();
        ex.read.finish(seq, Err("x".into()));
        ex.wanted_read_failed("n1");
        assert_eq!((ex.selected.as_deref(), ex.keep_open.as_deref(), ex.failure.as_deref()), (Some("n9"), Some("n9"), None));

        ex.wanted_read_failed("n9");
        assert_eq!((ex.selected, ex.keep_open, ex.failure.as_deref()), (None, None, Some("x")));
    }

    #[test]
    fn the_wanted_project_comes_from_the_result_id_and_falls_back_to_the_session_folder() {
        let places: Places = serde_json::from_value(serde_json::json!({"layers": [], "storage_dir": "", "projects": [
            {"id": "p1", "label": "hangar", "path": "/home/j/hangar", "dir": "", "count": 1},
            {"id": "p2", "label": "outro", "path": "/home/j/outro", "dir": "", "count": 1},
        ]})).unwrap();
        let project = |id: Option<&str>, cwd: Option<&str>| wanted_place(&places, Wanted::Project { id: id.map(Into::into), cwd: cwd.map(Into::into) });
        assert_eq!(project(Some("p2"), Some("/home/j/hangar")), Some(PlaceKey::Project("p2".into())), "o id do resultado vence a pasta");
        assert_eq!(project(Some("sumiu"), Some("/home/j/hangar")), Some(PlaceKey::Project("p1".into())), "id desconhecido: a pasta");
        assert_eq!(project(None, Some("/home/j/hangar/crates")), Some(PlaceKey::Project("p1".into())), "servidor antigo: a pasta");
        assert_eq!(project(None, Some("/tmp/x")), None);
        assert_eq!(wanted_place(&places, Wanted::Place(PlaceKey::Personal)), Some(PlaceKey::Personal));
        assert_eq!(wanted_place(&places, Wanted::Place(PlaceKey::Team)), None, "servidor sem empresa");
    }

    #[test]
    fn each_place_goes_to_the_server_by_its_name() {
        assert_eq!(PlaceKey::Personal.wire().as_deref(), Some("pessoal"));
        assert_eq!(PlaceKey::Knowledge.wire().as_deref(), Some("conhecimento"));
        assert_eq!(PlaceKey::Project("ab".into()).wire().as_deref(), Some("projeto:ab"));
        assert_eq!(PlaceKey::Team.wire(), None);
    }
}
