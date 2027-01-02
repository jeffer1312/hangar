// Áreas da janela em views próprias: o que se mexe numa área (streaming, rolagem, digitação, animação do diálogo) não
// redesenha as outras. O estado continua no `Hangar`; cada view só guarda o desenho dela entre quadros.
use std::{cell::{Cell, RefCell}, rc::Rc, sync::OnceLock, time::{Duration, Instant}};
use gpui_kit::{prelude::FluentBuilder, *};
use super::{Hangar, central_parts::{ComposerGlow, GlowLook, TunnelLogo, TunnelLook}, memory_map::view::{MapLook, MapPreview}};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Area { Nav, Conversation, Bottom, Side, Top, Dictation, Assistant }

const ALL_AREAS: [Area; 7] = [Area::Nav, Area::Conversation, Area::Bottom, Area::Side, Area::Top, Area::Dictation, Area::Assistant];

/// Conjunto de áreas a invalidar numa notificação roteada.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct AreaSet(u8);

impl AreaSet {
    pub(super) const NONE: Self = Self(0);
    pub(super) const NAV: Self = Self(1 << 0);
    pub(super) const CONVERSATION: Self = Self(1 << 1);
    pub(super) const BOTTOM: Self = Self(1 << 2);
    pub(super) const SIDE: Self = Self(1 << 3);
    pub(super) const TOP: Self = Self(1 << 4);
    pub(super) const DICTATION: Self = Self(1 << 5);
    pub(super) const ASSISTANT: Self = Self(1 << 6);
    pub(super) const ALL: Self = Self(0b0111_1111);

    pub(super) const fn from_area(area: Area) -> Self {
        match area {
            Area::Nav => Self::NAV,
            Area::Conversation => Self::CONVERSATION,
            Area::Bottom => Self::BOTTOM,
            Area::Side => Self::SIDE,
            Area::Top => Self::TOP,
            Area::Dictation => Self::DICTATION,
            Area::Assistant => Self::ASSISTANT,
        }
    }

    pub(super) const fn contains(self, area: Area) -> bool {
        (self.0 & Self::from_area(area).0) != 0
    }

    pub(super) const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl std::ops::BitOr for AreaSet {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self::Output { self.union(rhs) }
}

impl std::ops::BitOrAssign for AreaSet {
    fn bitor_assign(&mut self, rhs: Self) { self.0 |= rhs.0; }
}

pub(super) struct Pane { hangar: WeakEntity<Hangar>, area: Area }

pub(super) struct Panes {
    pub nav: Entity<Pane>,
    pub conversation: Entity<Pane>,
    pub bottom: Entity<Pane>,
    pub side: Entity<Pane>,
    pub top: Entity<Pane>,
    pub dictation: Entity<Pane>,
    /// A página do Assistente: sem ser área, a animação do personagem a refaria inteira a cada passo.
    pub assistant: Entity<Pane>,
    _router: Subscription,
    /// O `beside` da barra do app no último desenho: vem de medidas da raiz que mudam sem aviso (painel deslizando).
    pub top_beside: Cell<Option<f32>>,
    /// Altura medida da faixa de baixo: a view guardada precisa de altura definida, e o compositor cresce com o texto.
    pub bottom_height: Rc<Cell<f32>>,
    /// Altura da coluna da sessão (cabeçalho, conversa, faixa de baixo e terminal). Não depende da faixa de baixo, por
    /// isso o teto dela, tirado daqui, não volta a si mesmo.
    pub column_height: Rc<Cell<f32>>,
    /// A pasta, o estado e a descrição podem ganhar linhas na conversa estreita.
    pub header_height: Rc<Cell<f32>>,
    /// Espaço que os chips de passos, agentes e tempo deixaram para o mod na última linha.
    pub band_width: Rc<Cell<f32>>,
    /// Altura da faixa do cofre, entre a conversa e a de baixo: sai do teto dela.
    pub vault_height: Rc<Cell<f32>>,
    /// Terminal encaixado no último desenho da raiz: ele muda sem mudar a coluna, e o teto da faixa de baixo depende dele.
    pub docked_term: Cell<f32>,
    /// Lugares que as áreas guardadas deixaram para o que anima dentro delas (`MarkPlace`).
    pub marks: MarkPlaces,
}

/// O que se pinta num lugar: a marca animada, o avatar trabalhando ou os segundos da linha "trabalhando".
#[derive(Clone)]
pub(super) enum Floating { Mark(Hsla), Avatar(super::chrome::AvatarLook), Elapsed(Instant, Option<SharedString>), Ago(Instant, Option<SharedString>, super::chrome::ElapsedLook), Shimmer(SharedString, super::chrome::ShimmerStyle), OrbLabel(super::working_orb::OrbActivity, SharedString, super::working_orb::OrbLabelStyle), BrainPulse(f32), SlideBar(Hsla), SpinRing(Hsla), Tunnel(TunnelLook), Glow(GlowLook), MemoryMap(MapLook), MusicWalk(super::music::Walk), Character(Option<std::sync::Arc<RenderImage>>, u32, bool), AgentMark(usize), BranchPulse(Hsla) }

/// Um lugar vazio deixado por uma área guardada: posição, recorte dela e quando o lugar nasceu. A área que não repinta
/// deixa os lugares do último desenho, que continuam certos; a que redesenha apaga os seus e grava os que aparecerem.
#[derive(Clone)]
pub(super) struct MarkPlace { area: Area, key: SharedString, at: Bounds<Pixels>, clip: Bounds<Pixels>, born: Instant, draw: Floating }

pub(super) type MarkPlaces = Rc<RefCell<Vec<MarkPlace>>>;

impl Panes {
    pub fn new(cx: &mut Context<Hangar>) -> Self {
        let hangar = cx.entity();
        let mut pane = |area: Area| cx.new(|_| Pane { hangar: hangar.downgrade(), area });
        let (nav, conversation, bottom, side, top, dictation, assistant) = (
            pane(Area::Nav), pane(Area::Conversation), pane(Area::Bottom),
            pane(Area::Side), pane(Area::Top), pane(Area::Dictation), pane(Area::Assistant),
        );
        let ids = [nav.entity_id(), conversation.entity_id(), bottom.entity_id(), side.entity_id(), top.entity_id(), dictation.entity_id(), assistant.entity_id()];
        // Um único observador por janela para o broadcast global (`cx.notify()`): notificações seletivas (`notify_areas`)
        // não passam por `cx.notify()` no `Hangar`, então nunca rebaixam um broadcast enfileirado no mesmo ciclo.
        let _router = cx.observe(&hangar, move |_, _, cx| {
            for id in ids {
                App::notify(cx, id);
            }
        });
        Self {
            nav, conversation, bottom, side, top, dictation, assistant, _router, top_beside: Cell::new(None),
            bottom_height: Rc::new(Cell::new(120.)), column_height: Rc::new(Cell::new(0.)), vault_height: Rc::new(Cell::new(0.)),
            header_height: Rc::new(Cell::new(super::SESSION_HEADER_HEIGHT)), band_width: Rc::default(),
            docked_term: Cell::new(0.), marks: Rc::default(),
        }
    }
}

/// Só para medir: HANGAR_NATIVE_PANE_FRAMES=1 escreve no stderr cada desenho de área, com o tempo de montar a árvore dela
/// (µs) e o instante do desenho (ms desde a primeira linha). Sem a variável, nada sai.
pub(super) fn count_frames() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("HANGAR_NATIVE_PANE_FRAMES").is_some())
}

/// Uma linha da medição de `count_frames`: o nome do que foi desenhado, o tempo de montar e o instante.
pub(super) fn log_frame(name: &str, started: Instant) {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    let epoch = *EPOCH.get_or_init(|| started);
    eprintln!("pane {name} {} {}", started.elapsed().as_micros(), started.duration_since(epoch).as_millis());
}

impl Render for Pane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let area = self.area;
        let started = count_frames().then(Instant::now);
        let Some(hangar) = self.hangar.upgrade() else { return div().into_any_element() };
        let element = hangar.update(cx, |this, cx| {
            this.panes.marks.borrow_mut().retain(|place| place.area != area);
            this.render_area(area, window, cx)
        });
        if let Some(started) = started { log_frame(&format!("{area:?}"), started); }
        // Depois do desenho: quem lê as âncoras durante ele ainda vê as do desenho anterior.
        super::popup::area_redrawn(area);
        super::popup::area_scope(area, element)
    }
}

impl Hangar {
    fn render_area(&mut self, area: Area, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // A área pode desenhar sem a raiz: a conta dos subagentes acompanha a conversa de agora.
        self.refresh_open_subagents();
        match area {
            Area::Nav => self.render_nav(window, cx),
            Area::Conversation => self.render_conversation_area(window, cx),
            Area::Bottom => self.render_bottom_area(window, cx),
            Area::Side => {
                // Fechando, o painel ainda desliza para fora com o conteúdo de antes.
                let open = self.side.open;
                self.side.open |= self.side_closing();
                let side = self.render_side(window, cx);
                self.side.open = open;
                side.unwrap_or_else(|| div().into_any_element())
            }
            Area::Top => self.render_topbar(self.panes.top_beside.get(), window, cx),
            Area::Dictation => self.render_dictation_pill(cx),
            Area::Assistant => self.render_assistant(window, cx),
        }
    }

    fn pane(&self, area: Area) -> &Entity<Pane> {
        match area {
            Area::Nav => &self.panes.nav, Area::Conversation => &self.panes.conversation, Area::Bottom => &self.panes.bottom,
            Area::Side => &self.panes.side, Area::Top => &self.panes.top, Area::Dictation => &self.panes.dictation,
            Area::Assistant => &self.panes.assistant,
        }
    }

    /// A área guardada entre quadros.
    pub(super) fn pane_element(&self, area: Area, style: StyleRefinement) -> AnyElement {
        // Na chegada da primeira mensagem a conversa, o painel e a faixa de baixo (que, antes de a sessão nascer, desenha a
        // conversa por vir) desenham a cada quadro: a cópia guardada não acompanha a opacidade de quem a envolve.
        let live = self.landing_active() && matches!(area, Area::Conversation | Area::Side | Area::Bottom)
            // A peça que o editor das linhas acabou de mudar brilha na barra: a cópia guardada não anima.
            || matches!(area, Area::Nav) && self.row_flash().is_some();
        self.pane_element_live(area, style, live)
    }

    /// A área desenhada neste quadro sem a cópia guardada quando `live`.
    pub(super) fn pane_element_live(&self, area: Area, style: StyleRefinement, live: bool) -> AnyElement {
        let pane = self.pane(area);
        let shown = super::popup::area_on_screen(area);
        if live {
            let mut frame = div();
            frame.style().refine(&style);
            return frame.child(shown).child(AnyView::from(pane.clone())).into_any_element();
        }
        let mut frame = div().relative();
        frame.style().refine(&style);
        frame.child(shown).child(AnyView::from(pane.clone()).cached(StyleRefinement::default().size_full())).into_any_element()
    }

    /// Mede algo de que o teto da faixa de baixo depende (a coluna, a faixa do cofre); mudou, só ela, guardada, refaz.
    pub(super) fn cap_measure(&self, height: &Rc<Cell<f32>>) -> impl IntoElement {
        let height = height.clone();
        let bottom = self.panes.bottom.entity_id();
        canvas(move |bounds, _, cx| {
            let measured = f32::from(bounds.size.height);
            if (height.get() - measured).abs() > 0.5 { height.set(measured); App::notify(cx, bottom); }
        }, |_, _, _, _| {}).absolute().inset_0()
    }

    /// Mede a altura da coluna da conversa: avisa a faixa de baixo e, quando o teto dos sites vivos muda, remede esses cartões.
    pub(super) fn column_measure(&self, cx: &Context<Self>) -> impl IntoElement {
        let height = self.panes.column_height.clone();
        let bottom = self.panes.bottom.entity_id();
        let hangar = cx.entity().downgrade();
        canvas(move |bounds, _, cx| {
            let measured = f32::from(bounds.size.height);
            let prev = height.get();
            if (prev - measured).abs() > 0.5 {
                height.set(measured);
                App::notify(cx, bottom);
                if (super::page_card::viewport_cap(prev) - super::page_card::viewport_cap(measured)).abs() > 0.5 {
                    let hangar = hangar.clone();
                    cx.defer(move |cx| { let _ = hangar.update(cx, |this, cx| this.remeasure_live_pages(cx)); });
                }
            }
        }, |_, _, _, _| {}).absolute().inset_0()
    }

    /// Redesenha uma área só, sem acordar as outras: para o que muda só nela (texto chegando, rolagem, digitação).
    pub(super) fn redraw(&self, area: Area, cx: &mut Context<Self>) {
        // Notificar pelo id, sem `update`: chamado de dentro do desenho da própria área, o `update` dela entra em pânico.
        App::notify(cx, self.pane(area).entity_id());
        if area != Area::Side && self.redraws_beside(AreaSet::from_area(area)) { App::notify(cx, self.panes.side.entity_id()); }
        self.redraw_assistant(cx);
    }

    /// A página do Assistente mostra a lista de sessões e o ditado, que avisam só as áreas deles.
    fn redraw_assistant(&self, cx: &mut Context<Self>) {
        if self.assistant.open { App::notify(cx, self.panes.assistant.entity_id()); }
    }

    /// A conversa do subagente é desenhada dentro do painel: o que redesenha a conversa e o compositor dela vale para ele.
    /// Envio, anexo e ditado chegam pela sessão, com a principal no lugar, e só pedem a faixa de baixo.
    fn redraws_beside(&self, areas: AreaSet) -> bool {
        self.subagent_beside() && areas.contains(Area::Bottom) || self.side_in_place() && areas.contains(Area::Conversation)
    }

    /// Redesenha a raiz e apenas as áreas em `areas`, mantendo as demais em cache (e preservando suas âncoras do `tour/`).
    /// Como não chama `cx.notify()` no `Hangar`, uma invalidação global no mesmo ciclo nunca é rebaixada.
    pub(super) fn notify_areas(&self, areas: AreaSet, cx: &mut Context<Self>) {
        let areas = if self.redraws_beside(areas) { areas | AreaSet::SIDE } else { areas };
        for area in ALL_AREAS {
            if areas.contains(area) {
                App::notify(cx, self.pane(area).entity_id());
            }
        }
        self.redraw_assistant(cx);
        if !crate::motion::tick_root(cx) {
            cx.notify();
        }
    }

    /// Invalidação global explícita: dispara o observador de `Hangar` e redesenha a raiz e todas as áreas.
    pub(super) fn notify_all(&self, cx: &mut Context<Self>) {
        cx.notify();
    }

    /// A faixa de baixo ancorada no pé da caixa: crescendo, ela sobe por cima da conversa no mesmo quadro, e a medida
    /// devolve a altura nova à janela no quadro seguinte.
    pub(super) fn measured_bottom(&self, content: AnyElement, max_height: f32) -> AnyElement {
        let height = self.panes.bottom_height.clone();
        // O conteúdo é medido numa caixa da altura do teto, nunca na da faixa: ela tem a altura do quadro anterior, e o
        // que encolhe e rola (avisos, pergunta, faixa do mod) se ajustaria a ela, crescendo aos degraus.
        div().size_full().relative()
            .child(div().absolute().left_0().right_0().bottom_0().h(px(max_height))
                .child(div().absolute().left_0().right_0().bottom_0().max_h_full().flex().flex_col()
                    .child(content)
                    .child(canvas(move |bounds, window, _| {
                        let measured = f32::from(bounds.size.height);
                        if (height.get() - measured).abs() > 0.5 { height.set(measured); window.request_animation_frame(); }
                    }, |_, _, _, _| {}).absolute().inset_0())))
            .into_any_element()
    }
}

/// Guarda uma view entre quadros; o kit mantém selecionável o texto de uma view reusada sem repintar.
pub(super) fn cached_selectable(view: AnyView, style: StyleRefinement) -> AnyElement {
    let mut frame = div().relative();
    frame.style().refine(&style);
    frame.child(view.cached(StyleRefinement::default().size_full())).into_any_element()
}

/// Largura do lugar dos segundos: cabe "59m 59s" sem a linha mudar de medida a cada tique.
const ELAPSED_WIDTH: f32 = 52.;

impl Hangar {
    /// A lista em que os lugares de `area` ficam: os da conversa ao lado são do painel que a desenha.
    fn mark_area(&self, area: Area) -> Area { if self.side_in_place() { Area::Side } else { area } }

    /// Todo lugar das áreas nasce aqui: a conversa ao lado é desenhada pelo painel, e os dela são dele, com chave própria,
    /// senão apagariam os da conversa principal.
    fn place(&self, area: Area, key: impl Into<SharedString>, draw: Floating) -> AnyElement {
        let key = key.into();
        let key = if self.side_in_place() { SharedString::from(format!("beside-{key}")) } else { key };
        let area = self.mark_area(area);
        mark_place(self.panes.marks.clone(), area, key, draw).into_any_element()
    }

    /// O lugar vazio da marca animada `key` na área `area`: a marca é pintada fora da view guardada, no lugar que esta
    /// caixa gravou, pelo `working_mark_float` da mesma área.
    pub(super) fn working_mark_slot(&self, area: Area, key: impl Into<SharedString>, size: f32, color: Hsla) -> AnyElement {
        div().size(px(size)).flex_shrink_0().child(self.place(area, key, Floating::Mark(color))).into_any_element()
    }

    /// Uma parte da posição do player da barra lateral, do tamanho do lugar.
    pub(super) fn music_walk_slot(&self, key: impl Into<SharedString>, walk: super::music::Walk) -> AnyElement {
        self.place(Area::Nav, key, Floating::MusicWalk(walk))
    }

    /// O anel que gira no passo de agora do Computer Use, pintado fora da view guardada como a marca.
    pub(super) fn spin_ring_slot(&self, area: Area, key: impl Into<SharedString>, size: f32, color: Hsla) -> AnyElement {
        div().size(px(size)).flex_shrink_0().child(self.place(area, key, Floating::SpinRing(color))).into_any_element()
    }

    /// O avatar da sessão: trabalhando ou com subagente rodando, ele é pintado fora da view guardada (a animação não
    /// redesenha a área); nos outros estados é parado, dentro dela.
    pub(super) fn avatar_slot(&self, area: Area, key: impl Into<SharedString>, look: super::chrome::AvatarLook, size: f32) -> AnyElement {
        if !look.animated() { return super::chrome::session_avatar(&look, size, None).into_any_element(); }
        div().size(px(size)).flex_shrink_0()
            .child(self.place(area, key, Floating::Avatar(look))).into_any_element()
    }

    /// O lugar dos segundos contados desde `since`, pintados fora da view guardada: o tique de 1 s não redesenha a área.
    /// `suffix` vai depois dos segundos no mesmo texto ("29s · ↓ 1.4k tokens"); com ele o lugar ocupa o resto da linha.
    pub(super) fn elapsed_slot(&self, area: Area, key: impl Into<SharedString>, since: Instant, suffix: Option<SharedString>) -> AnyElement {
        div().h_full().map(|el| if suffix.is_some() { el.flex_1().min_w_0() } else { el.w(px(ELAPSED_WIDTH)).flex_shrink_0() })
            .child(self.place(area, key, Floating::Elapsed(since, suffix)))
            .into_any_element()
    }

    /// O "· há 12 s" da conversa nova, pintado fora da view guardada como os segundos; `width` reserva o lugar.
    /// `suffix` vem depois do tempo no mesmo texto; o lugar ocupa o resto da linha, e o tempo nunca é cortado.
    pub(super) fn ago_slot(&self, area: Area, key: impl Into<SharedString>, since: Instant, suffix: Option<SharedString>, look: super::chrome::ElapsedLook) -> AnyElement {
        div().flex_1().min_w_0().h_full()
            .child(self.place(area, key, Floating::Ago(since, suffix, look)))
            .into_any_element()
    }

    /// `text` com o brilho passando no `style`, pintado fora da view guardada; na área fica o mesmo texto invisível, que
    /// dá a medida e o corte.
    pub(super) fn styled_shimmer_slot(&self, area: Area, key: impl Into<SharedString>, text: String, style: super::chrome::ShimmerStyle) -> AnyElement {
        let text = SharedString::from(text);
        div().relative().min_w_0().truncate().text_size(px(style.size)).font_weight(style.weight)
            .text_color(transparent_black()).child(text.clone())
            .child(div().absolute().inset_0().child(self.place(area, key, Floating::Shimmer(text, style))))
            .into_any_element()
    }

    /// O título com o brilho do grupo que roda.
    pub(super) fn shimmer_slot(&self, area: Area, key: impl Into<SharedString>, text: String) -> AnyElement {
        self.styled_shimmer_slot(area, key, text, super::chrome::ShimmerStyle::default())
    }

    /// A bolinha da atividade e a palavra ao lado, pintadas juntas fora da view guardada; na área ficam a caixa vazia e o
    /// mesmo texto invisível, que dão a medida e o corte. O que anima é pintado por baixo da prévia da aba: nela ficam um
    /// ponto e a palavra parados.
    pub(super) fn orb_label_slot(&self, area: Area, key: impl Into<SharedString>, activity: super::working_orb::OrbActivity, text: String, style: super::working_orb::OrbLabelStyle) -> AnyElement {
        let text = SharedString::from(text);
        let still = self.linked_still();
        div().relative().min_w_0().flex().items_center().gap(px(style.gap))
            .child(div().size(px(super::working_orb::ORB)).flex_shrink_0().flex().items_center().justify_center()
                .when(still, |el| el.child(div().size(px(7.)).rounded_full().bg(crate::theme::accent()))))
            .child(div().min_w_0().truncate().text_size(px(style.size)).font_weight(style.weight)
                .text_color(if still { crate::theme::muted() } else { transparent_black() }).child(text.clone()))
            .when(!still, |el| el.child(div().absolute().inset_0()
                .child(self.place(area, key, Floating::OrbLabel(activity, text, style)))))
            .into_any_element()
    }

    /// O lugar do cérebro animado na cápsula ao vivo, pintado fora da view guardada para não redesenhar a conversa.
    pub(super) fn brain_pulse_slot(&self, area: Area, key: impl Into<SharedString>, icon_size: f32) -> AnyElement {
        self.place(area, key, Floating::BrainPulse(icon_size))
    }

    /// A linha de brilho correndo (`SlideBar`), pintada fora da view guardada; ocupa a caixa de quem a põe.
    pub(super) fn slide_bar_slot(&self, area: Area, key: impl Into<SharedString>, color: Hsla) -> AnyElement {
        self.place(area, key, Floating::SlideBar(color))
    }

    /// O logo do túnel da Central, pintado fora da view guardada: a tela inteira não se refaz a cada passo dele.
    pub(super) fn tunnel_slot(&self, key: impl Into<SharedString>, width: f32, height: f32, look: TunnelLook) -> AnyElement {
        div().w(px(width)).h(px(height)).flex_shrink_0().child(self.place(Area::Bottom, key, Floating::Tunnel(look))).into_any_element()
    }

    /// Os pontinhos em volta do campo da Central; o lugar é a caixa do campo, e o desenho passa dela na folga dele.
    pub(super) fn glow_slot(&self, key: impl Into<SharedString>, look: GlowLook) -> AnyElement {
        div().absolute().inset_0().child(self.place(Area::Bottom, key, Floating::Glow(look))).into_any_element()
    }

    /// O desenho do subagente `n` do lote enquanto ele trabalha; ocupa a caixa de quem o põe.
    pub(super) fn agent_mark_slot(&self, area: Area, key: impl Into<SharedString>, n: usize) -> AnyElement {
        self.place(area, key, Floating::AgentMark(n))
    }

    /// O pulso que desce o ramo de um subagente; ocupa a caixa de quem o põe.
    pub(super) fn branch_pulse_slot(&self, area: Area, key: impl Into<SharedString>, color: Hsla) -> AnyElement {
        self.place(area, key, Floating::BranchPulse(color))
    }

    /// O mapa da memória no cartão da Central; ocupa a caixa de quem o põe.
    pub(super) fn memory_map_slot(&self, key: impl Into<SharedString>, look: MapLook) -> AnyElement {
        self.place(Area::Bottom, key, Floating::MemoryMap(look))
    }

    /// O personagem do quadro do Assistente (`picture` nenhum é a orbe); ocupa a caixa de quem o põe.
    pub(super) fn character_slot(&self, picture: Option<std::sync::Arc<RenderImage>>, accent: u32, dark: bool) -> AnyElement {
        self.place(Area::Assistant, "assistant-board-character", Floating::Character(picture, accent, dark))
    }

    /// As marcas são pintadas depois da área inteira: o que a área abre por cima do conteúdo põe isto como primeiro
    /// filho, ou elas aparecem sobre ele. Recorta as já gravadas; as de dentro de quem cobre vêm depois e ficam inteiras.
    pub(super) fn mark_cover(&self, area: Area) -> impl IntoElement + use<> {
        let (places, area) = (self.panes.marks.clone(), self.mark_area(area));
        canvas(move |cover, _, _| places.borrow_mut().retain_mut(|place| {
            if place.area != area { return true; }
            let clip = uncovered(place.at, place.clip, cover);
            if let Some(clip) = clip { place.clip = clip; }
            clip.is_some()
        }), |_, _, _, _| {}).absolute().inset_0()
    }

    /// O que anima nos lugares da área, desenhado fora da view guardada: a batida suja só isso e a raiz, que redesenha
    /// em todo quadro, e a área segue reusada do cache. Fica depois da área na árvore, para ler os lugares já gravados.
    pub(super) fn working_mark_float(&self, area: Area, fade: Duration, reduce_motion: bool) -> AnyElement {
        float_marks(self.panes.marks.clone(), area, fade, reduce_motion)
    }
}

/// O `working_mark_float` de uma lista de lugares própria: a view guardada dentro de uma área (a aba Atividade) guarda
/// e limpa os seus, e o painel que redesenha sem ela não os apaga.
pub(super) fn float_marks(places: MarkPlaces, area: Area, fade: Duration, reduce_motion: bool) -> AnyElement {
    FloatingMark { places, area, fade, reduce_motion }.into_any_element()
}

/// O mesmo lugar de `working_mark_slot`, na lista de lugares de quem chama.
pub(super) fn mark_slot(places: &MarkPlaces, area: Area, key: impl Into<SharedString>, size: f32, color: Hsla) -> AnyElement {
    div().size(px(size)).flex_shrink_0().child(mark_place(places.clone(), area, key.into(), Floating::Mark(color))).into_any_element()
}

/// O mesmo lugar de `elapsed_slot`, na lista de lugares de quem chama.
pub(super) fn elapsed_place(places: &MarkPlaces, area: Area, key: impl Into<SharedString>, since: Instant) -> AnyElement {
    div().w(px(ELAPSED_WIDTH)).h_full().flex_shrink_0().child(mark_place(places.clone(), area, key.into(), Floating::Elapsed(since, None)))
        .into_any_element()
}

fn mark_place(places: MarkPlaces, area: Area, key: SharedString, draw: Floating) -> impl IntoElement {
    canvas(move |bounds, window, _| {
        // O nascimento do lugar, para o que se pinta nele entrar junto com o fade da linha.
        let born = window.with_global_id(ElementId::Name(format!("{key}-born").into()), |id, window| {
            window.with_element_state(id, |born: Option<Instant>, _| {
                let born = born.unwrap_or_else(Instant::now);
                (born, born)
            })
        });
        let mut places = places.borrow_mut();
        places.retain(|place| place.area != area || place.key != key);
        places.push(MarkPlace { area, key, at: bounds, clip: window.content_mask().bounds, born, draw });
    }, |_, _, _, _| {}).size_full()
}

/// O que sobra de `clip` para a marca em `at` com `cover` por cima, ou `None`. O recorte é um retângulo só: com a
/// cobertura num canto da marca, fica a faixa livre que mostra mais do começo dela.
fn uncovered(at: Bounds<Pixels>, clip: Bounds<Pixels>, cover: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
    if !at.intersects(&cover) { return Some(clip); }
    // Toda marca é uma linha centrada que começa à esquerda; o resto da caixa costuma ser vazio e não decide o recorte.
    let middle = at.center().y;
    let start = at.intersect(&Bounds::from_corners(point(at.left(), middle - px(9.)), point(at.left() + px(120.), middle + px(9.))));
    let seen = |strip: &Bounds<Pixels>, part: &Bounds<Pixels>| {
        let size = strip.intersect(part).size;
        f32::from(size.width) * f32::from(size.height)
    };
    let strip = |left, top, right, bottom| clip.intersect(&Bounds::from_corners(point(left, top), point(right, bottom)));
    [
        strip(clip.left(), clip.top(), cover.left(), clip.bottom()),
        strip(cover.right(), clip.top(), clip.right(), clip.bottom()),
        strip(clip.left(), clip.top(), clip.right(), cover.top()),
        strip(clip.left(), cover.bottom(), clip.right(), clip.bottom()),
    ].into_iter()
        .filter(|strip| seen(strip, &at) > 0.)
        .max_by(|a, b| seen(a, &start).total_cmp(&seen(b, &start)).then(seen(a, &at).total_cmp(&seen(b, &at))))
}

/// Desenha, em cada lugar da área, o que ele pede, no recorte gravado neste quadro pela área, ou no último desenho dela
/// se foi reusada. Posição absoluta, fora do fluxo da janela.
struct FloatingMark { places: MarkPlaces, area: Area, fade: Duration, reduce_motion: bool }

impl Element for FloatingMark {
    type RequestLayoutState = ();
    type PrepaintState = Vec<(AnyElement, Bounds<Pixels>)>;

    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> { None }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App)
        -> (LayoutId, ()) {
        let mut style = Style::default();
        style.position = Position::Absolute;
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (),
        window: &mut Window, cx: &mut App) -> Self::PrepaintState {
        // Cópia dos lugares: desenhar o filho não pode achar a lista emprestada.
        let places: Vec<MarkPlace> = self.places.borrow().iter().filter(|place| place.area == self.area).cloned().collect();
        places.into_iter().map(|place| {
            // Texto em cache nasce visível: sem foco, o relógio não redesenha depois do primeiro quadro. O avatar já estava
            // parado na linha: entrar com o fade apagaria o logo.
            let t = if self.reduce_motion || !matches!(place.draw, Floating::Mark(_) | Floating::SlideBar(_)) { 1. }
                else { crate::motion::ease_out((place.born.elapsed().as_secs_f32() / self.fade.as_secs_f32()).min(1.)) };
            let (width, height) = (f32::from(place.at.size.width), f32::from(place.at.size.height));
            let inner = match place.draw {
                Floating::Mark(color) => super::chrome::WorkingMark::new(place.key.clone(), width, color).into_any_element(),
                Floating::Avatar(look) => super::chrome::LiveAvatar::new(place.key.clone(), look, width).into_any_element(),
                Floating::Elapsed(since, suffix) => super::chrome::Elapsed::new(place.key.clone(), since).suffix(suffix).into_any_element(),
                Floating::Ago(since, suffix, look) => super::chrome::Elapsed::new(place.key.clone(), since).suffix(suffix).look(look).into_any_element(),
                Floating::Shimmer(text, style) => super::chrome::Shimmer::new(place.key.clone(), text).with_style(style).into_any_element(),
                Floating::OrbLabel(activity, text, style) => super::working_orb::OrbLabel::new(place.key.clone(), activity, text, style).into_any_element(),
                Floating::BrainPulse(icon_size) => super::chrome::BrainPulse::new(place.key.clone(), icon_size).into_any_element(),
                Floating::SlideBar(color) => super::chrome::SlideBar::new(place.key.clone(), color).into_any_element(),
                Floating::SpinRing(color) => super::chrome::SpinRing::new(place.key.clone(), width, color).into_any_element(),
                Floating::Tunnel(look) => TunnelLogo::new(place.key.clone(), width, height, look).into_any_element(),
                Floating::Glow(look) => ComposerGlow::new(place.key.clone(), look).into_any_element(),
                Floating::MemoryMap(look) => MapPreview::new(place.key.clone(), look).into_any_element(),
                Floating::MusicWalk(walk) => super::music::Walking::new(place.key.clone(), walk).into_any_element(),
                Floating::AgentMark(n) => super::steps_branches::LiveMark::new(place.key.clone(), n).into_any_element(),
                Floating::BranchPulse(color) => super::steps_branches::BranchPulse::new(place.key.clone(), color).into_any_element(),
                Floating::Character(picture, accent, dark) => super::assistant::CharacterFace::new(place.key.clone(), picture, accent, dark).into_any_element(),
            };
            let mut child = div().size_full().opacity(t).child(inner).into_any_element();
            window.with_content_mask(Some(ContentMask { bounds: place.clip }), |window| {
                child.layout_as_root(place.at.size.map(AvailableSpace::Definite), window, cx);
                child.prepaint_at(place.at.origin, window, cx);
            });
            (child, place.clip)
        }).collect()
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (),
        state: &mut Self::PrepaintState, window: &mut Window, cx: &mut App) {
        for (child, clip) in state {
            window.with_content_mask(Some(ContentMask { bounds: *clip }), |window| child.paint(window, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{uncovered, Area, AreaSet};
    use core::prelude::v1::test;
    use gpui::{Context, Entity, IntoElement, Render, StyleRefinement, TestAppContext, Window, deferred, div, prelude::*};
    use gpui_kit::{point, px, Bounds, Pixels};

    struct Leaf { renders: usize }

    impl Render for Leaf {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.renders += 1;
            div().size_full().child("leaf")
        }
    }

    struct Popover { leaf: Entity<Leaf> }

    impl Render for Popover {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(deferred(div().absolute().top_0().left_0().size(px(40.))
                .child(self.leaf.clone().cached(StyleRefinement::default().size_full()))))
        }
    }

    struct Root { popover: Entity<Popover>, lines: usize }

    impl Render for Root {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full()
                .children((0..self.lines).map(|n| div().child(format!("line {n}"))))
                .child(div().absolute().top_0().left_0().size(px(100.))
                    .child(self.popover.clone().cached(StyleRefinement::default().size_full())))
        }
    }

    struct Slots { places: super::MarkPlaces, renders: usize }

    impl Render for Slots {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.renders += 1;
            let look = super::TunnelLook { color: gpui::red(), own_colors: false, speed: 1., pulse: 0.1, paused: false };
            div().size_full().child(super::mark_place(self.places.clone(), Area::Bottom, "logo".into(), super::Floating::Tunnel(look)))
        }
    }

    struct Stage { slots: Entity<Slots>, renders: usize }

    impl Render for Stage {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.renders += 1;
            let places = self.slots.read(cx).places.clone();
            div().size_full()
                .child(div().absolute().top_0().left_0().size(px(100.)).child(self.slots.clone().cached(StyleRefinement::default().size_full())))
                .child(super::float_marks(places, Area::Bottom, std::time::Duration::from_millis(1), false))
        }
    }

    #[gpui::test]
    fn a_floating_logo_animates_without_redrawing_its_area(cx: &mut TestAppContext) {
        let (stage, cx) = cx.add_window_view(|_, cx| Stage { slots: cx.new(|_| Slots { places: Default::default(), renders: 0 }), renders: 0 });
        cx.run_until_parked();
        let slots = stage.read_with(cx, |stage, _| stage.slots.clone());
        let (frames, area) = (stage.read_with(cx, |stage, _| stage.renders), slots.read_with(cx, |slots, _| slots.renders));
        for _ in 0..5 {
            cx.executor().advance_clock(std::time::Duration::from_millis(40));
            cx.run_until_parked();
        }
        assert!(stage.read_with(cx, |stage, _| stage.renders) > frames, "o logo anda");
        assert_eq!(slots.read_with(cx, |slots, _| slots.renders), area, "a área em cache não redesenha");
    }

    #[gpui::test]
    fn a_cached_view_in_a_popover_redraws_after_its_area_was_reused(cx: &mut TestAppContext) {
        let (root, cx) = cx.add_window_view(|_, cx| {
            let leaf = cx.new(|_| Leaf { renders: 0 });
            Root { popover: cx.new(|_| Popover { leaf }), lines: 8 }
        });
        let popover = root.read_with(cx, |root, _| root.popover.clone());
        let leaf = popover.read_with(cx, |popover, _| popover.leaf.clone());
        let drawn = leaf.read_with(cx, |leaf, _| leaf.renders);
        // A área é reusada inteira num quadro com menos texto que o anterior.
        root.update(cx, |root, cx| { root.lines = 0; cx.notify(); });
        cx.run_until_parked();
        assert_eq!(leaf.read_with(cx, |leaf, _| leaf.renders), drawn, "a área em cache não redesenha");
        // Redesenhada, ela não pode reusar o que a view de dentro gravou dois quadros antes.
        popover.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        assert_eq!(leaf.read_with(cx, |leaf, _| leaf.renders), drawn + 1);
        // Pintada no quadro anterior, volta a ser reusada.
        popover.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        assert_eq!(leaf.read_with(cx, |leaf, _| leaf.renders), drawn + 1);
    }

    fn rect(left: f32, top: f32, right: f32, bottom: f32) -> Bounds<Pixels> {
        Bounds::from_corners(point(px(left), px(top)), point(px(right), px(bottom)))
    }

    #[test]
    fn a_panel_over_the_area_hides_only_the_marks_it_covers() {
        let (area, panel) = (rect(0., 0., 1000., 600.), rect(50., 60., 900., 500.));
        assert_eq!(uncovered(rect(60., 200., 240., 220.), area, panel), None);
        assert_eq!(uncovered(rect(60., 520., 240., 540.), area, panel), Some(area));
        assert_eq!(uncovered(rect(40., 200., 240., 220.), area, panel), Some(rect(0., 0., 50., 600.)));
        assert_eq!(uncovered(rect(60., 50., 240., 70.), area, panel), Some(rect(0., 0., 1000., 60.)));
        assert_eq!(uncovered(rect(60., 490., 240., 510.), area, panel), Some(rect(0., 500., 1000., 600.)));
    }

    #[test]
    fn the_empty_rest_of_a_line_does_not_cut_its_text() {
        // A busca no canto direito: fica o texto à esquerda dela, não a faixa vazia de baixo.
        assert_eq!(uncovered(rect(0., 20., 500., 58.), rect(0., 0., 500., 600.), rect(140., 8., 500., 42.)), Some(rect(0., 0., 140., 600.)));
        // A pílula só encosta no pé da linha: o começo do texto continua inteiro acima dela.
        assert_eq!(uncovered(rect(50., 440., 1000., 478.), rect(0., 0., 1000., 600.), rect(50., 473., 250., 505.)), Some(rect(0., 0., 1000., 473.)));
        // Título mais largo que o painel: sobra o fim dele, à direita.
        assert_eq!(uncovered(rect(60., 200., 700., 220.), rect(0., 0., 1000., 600.), rect(50., 60., 450., 500.)), Some(rect(450., 0., 1000., 600.)));
    }

    #[test]
    fn area_set_accumulates_without_waking_unrelated_areas() {
        let targets = AreaSet::NAV | AreaSet::SIDE;
        assert!(targets.contains(Area::Nav));
        assert!(targets.contains(Area::Side));
        assert!(!targets.contains(Area::Conversation));
        assert!(!targets.contains(Area::Bottom));
        assert!(!targets.contains(Area::Top));
        assert!(!targets.contains(Area::Dictation));
        assert_eq!(AreaSet::NONE | AreaSet::TOP, AreaSet::TOP);
        assert!(AreaSet::ALL.contains(Area::Dictation));
    }
}
