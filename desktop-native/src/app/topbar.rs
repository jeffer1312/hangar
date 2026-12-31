//! Barra do app acima de tudo, igual em qualquer tela: no meio o campo "Buscar conversas" que abre a paleta (Ctrl+K),
//! à direita o botão de Custos e a engrenagem das Configurações. A barra vazia arrasta a janela e o
//! duplo clique maximiza, como a barra de título do Zeron e do Zed: a janela não tem decoração no Linux. No Windows a
//! barra do sistema some e os botões dela são desenhados aqui; no macOS fica a do sistema.
//!
//! Com a lateral à esquerda, a barra começa na borda dela. Nas abas e nas páginas, vai de ponta a ponta.
//! Com painéis flutuantes, fica sem fundo para mostrar o papel de parede.
use std::rc::Rc;

use super::*;
use super::costs::web;
use crate::tour::steps::TourId;
use gpui_kit::component::menu::{DropdownMenu, PopupMenu, PopupMenuItem};

const TOPBAR_HEIGHT: f32 = 38.;
const TOPBAR_FLOATING_HEIGHT: f32 = 44.;
const ICON: f32 = 28.;
const GAP: f32 = 6.;
/// Os vãos em volta da busca.
const SEARCH_GAPS: f32 = 16.;
const SEARCH_MIN: f32 = 140.;
/// Abaixo disto a etiqueta da conta já não diz de quem é: fica só a cota.
const ACCOUNT_MIN: f32 = 160.;
const ACCOUNT_SHORT: f32 = 100.;
/// As pílulas passageiras (limpeza, bancada, servidor desatualizado), pela maior delas.
const PILL: f32 = 190.;
/// A pílula da atualização rodando, com a etapa mais comprida.
const UPDATING: f32 = 240.;
/// A chamada de voz sem o nome da sessão, com o estado mais comprido: o estado troca a cada fala e não pode mexer no degrau.
const CALL: f32 = 510.;
/// A chamada só com as ondas e o tempo.
const CALL_SHORT: f32 = 100.;
const WINDOW_BUTTON: f32 = 46.;
/// Os três botões da janela e o vão até os controles.
const WINDOW_BUTTONS: f32 = 3. * WINDOW_BUTTON + 6.;
/// A cota da pílula da conta é relida de tempos em tempos, além de ao conectar.
const ACCOUNT_EVERY: Duration = Duration::from_secs(300);

#[derive(Default)]
pub(super) struct TopBar {
    /// Só o relógio mais novo relê: reconectar não empilha relógios.
    account_tick: u64,
    /// Botão apertado na barra vazia: o próximo movimento com ele apertado passa o arrasto ao compositor.
    should_move: bool,
}

/// Quanto a barra mostra, do mais folgado ao mais apertado; o que sai vai para o menu "…". Botão novo na barra entra também
/// em `Pieces::need` e, se puder sair, em `render_more_button`.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
enum Room { Full, ShortAccount, PagesInMenu, SearchIcon, Least }

/// As larguras do que disputa a barra. As de texto são estimadas para mais: errar aqui só antecipa o menu.
struct Pieces { left: f32, pills: usize, update: Option<f32>, outdated: bool, call: Option<f32>, account_max: Option<f32>, presence: Option<f32>, night: f32, icons: usize, voice: bool }

impl Pieces {
    fn search(room: Room) -> f32 { if room < Room::SearchIcon { SEARCH_MIN } else { ICON } }

    fn need(&self, room: Room) -> f32 {
        let slot = |width: f32| width + GAP;
        let least = room == Room::Least;
        let mut need = self.left + Self::search(room) + SEARCH_GAPS + self.pills as f32 * slot(PILL) + self.icons as f32 * slot(ICON);
        if let Some(width) = self.update { need += slot(width); }
        if self.outdated { need += slot(if room < Room::PagesInMenu { PILL } else { ICON }); }
        if let Some(width) = self.call { need += slot(if room == Room::Full { width } else { CALL_SHORT }); }
        if self.account_max.is_some() { need += slot(if room == Room::Full { ACCOUNT_MIN } else { ACCOUNT_SHORT }); }
        if room < Room::PagesInMenu { need += 5. * slot(ICON); } else { need += slot(ICON); }
        if let Some(width) = self.presence.filter(|_| !least) { need += slot(if room < Room::PagesInMenu { width } else { ICON }); }
        if !least { need += slot(self.night) + slot(ICON) + if self.voice { slot(ICON) } else { 0. }; }
        need
    }

    /// O primeiro degrau que cabe e a largura da conta nele.
    fn fit(&self, available: f32) -> (Room, f32) {
        let room = [Room::Full, Room::ShortAccount, Room::PagesInMenu, Room::SearchIcon].into_iter()
            .find(|room| self.need(*room) <= available).unwrap_or(Room::Least);
        let account = if room == Room::Full { (ACCOUNT_MIN + available - self.need(room)).min(self.account_max.unwrap_or(ACCOUNT_MIN)) } else { ACCOUNT_SHORT };
        (room, account)
    }

    /// Com o painel direito de largura `side` aberto: os controles cabem no vazio ao lado da busca centrada no chat.
    fn clears_search(&self, available: f32, side: f32, search: f32) -> bool {
        let controls = self.need(Room::Full) - self.left - SEARCH_MIN - SEARCH_GAPS;
        controls <= (available - self.left - side - search) / 2. + side
    }
}

pub(super) fn text_width(text: &str) -> f32 { text.chars().count() as f32 * 7.2 }

/// Item do menu "…": roda depois de o menu fechar, para o foco dele não tirar o que o item abriu.
fn more_item(weak: &WeakEntity<Hangar>, icon: IconName, label: String, off: bool, act: fn(&mut Hangar, &mut Window, &mut Context<Hangar>)) -> PopupMenuItem {
    let weak = weak.clone();
    PopupMenuItem::new(label).icon(icon).disabled(off).on_click(move |_, window, cx| {
        let weak = weak.clone();
        window.defer(cx, move |window, cx| { let _ = weak.update(cx, |this, cx| act(this, window, cx)); });
    })
}

/// Controle dentro da barra: o apertar dele não chega à barra, que senão arrastaria a janela.
fn control(el: impl IntoElement) -> Div {
    div().flex_shrink_0().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(el)
}

/// Controle que cede espaço na janela estreita (busca, conta): encolhe e corta o texto em vez de cobrir o vizinho.
fn shrinking(el: impl IntoElement) -> Div {
    div().min_w_0().flex_shrink(1.).flex().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(el)
}

/// Minimizar, maximizar e fechar do Windows, desenhados na barra do app. A área de cada um é marcada para o sistema, que
/// cuida do clique e do menu de encaixe do Windows 11; por isso não há `on_click` aqui, nem `stop_propagation`: apertar
/// consumido pelo GPUI nunca vira clique de botão do sistema.
pub(super) fn window_buttons(window: &Window, floating: bool) -> Div {
    let button = |id: &'static str, icon: IconName, area: WindowControlArea, close: bool| div().id(id)
        .w(px(WINDOW_BUTTON)).h_full().flex().items_center().justify_center().text_color(theme::muted())
        .hover(move |el| if close { el.bg(gpui::rgb(0xc42b1c)).text_color(gpui::white()) } else { el.bg(theme::hover()).text_color(theme::text()) })
        // Sem tapar a barra, o teste de área do GPUI acha primeiro o Drag dela (pintada antes) e o sistema recebe barra
        // de título em vez de botão.
        .occlude()
        .window_control_area(area)
        .child(Icon::new(icon).size(px(14.)));
    let max = if window.is_maximized() { IconName::WindowRestore } else { IconName::WindowMaximize };
    // Encostados no canto da janela, como os do sistema: desfazem o respiro da barra à direita.
    div().flex_shrink_0().self_stretch().flex().ml(px(4.))
        .mr(px(if floating { -8. } else { -6. }))
        .child(button("window-min", IconName::WindowMinimize, WindowControlArea::Min, false))
        .child(button("window-max", max, WindowControlArea::Max, false))
        .child(button("window-close", IconName::WindowClose, WindowControlArea::Close, true))
}

/// Com abas, a marca e a navegação também disputam o espaço da busca. Numa tela baixa vale preservar a conversa.
fn two_rows() -> bool {
    appearance::get().navigation.tabs() && !small_window() && (680.0..1260.0).contains(&COLUMN_FRAME.get())
}

/// A primeira linha da barra, sem a segunda das abas.
pub(super) fn first_height() -> f32 { if theme::is_floating() { TOPBAR_FLOATING_HEIGHT } else { TOPBAR_HEIGHT } }

/// A raiz e os painéis flutuantes precisam reservar a mesma altura da barra.
pub(super) fn height() -> f32 { first_height() + if two_rows() { 36. } else { 0. } }

impl Hangar {
    pub(super) fn schedule_account_refresh(&mut self, cx: &mut Context<Self>) {
        self.topbar.account_tick += 1;
        let tick = self.topbar.account_tick;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ACCOUNT_EVERY).await;
            let _ = this.update(cx, |this, cx| if this.topbar.account_tick == tick {
                this.refresh_default_account(cx);
                this.schedule_account_refresh(cx);
            });
        }).detach();
    }

    /// Os tours, os tutoriais em vídeo e a opção de mostrar dicas: o menu do "?" e, sem espaço, um submenu do "…". O
    /// submenu é montado junto com o "…", antes de alguém o ver: só o "?" conta como aberto (`own_button`).
    fn tours_menu(&self, own_button: bool, cx: &mut Context<Self>) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + use<> {
        let weak = cx.entity().downgrade();
        let snapshot = self.tour_snapshot(cx);
        let overview = (crate::tour::steps::plan(TourId::Overview, &snapshot).len(), self.tour.seen.tour.is_some());
        let areas: Vec<_> = TourId::AREAS.iter()
            .map(|&which| (which, crate::tour::steps::plan(which, &snapshot).len(), crate::tour::steps::unavailable(which, &snapshot)))
            .collect();
        let tips_on = !self.tour.seen.tips_off();
        move |menu, _, cx| {
            // Abrir o menu é a ação do passo da visão geral que aponta este botão.
            if own_button {
                let opened = weak.clone();
                cx.defer(move |cx| { let _ = opened.update(cx, |this, cx| this.tour_event(crate::tour::TourEvent::ToursOpened, cx)); });
            }
            let item = |which: TourId, sub: String, off: bool| {
                let weak = weak.clone();
                PopupMenuItem::element(move |_, _| div().flex().flex_col().py(px(4.))
                        .child(div().text_color(if off { theme::faint() } else { theme::text() }).child(tr(which.title_key())))
                        .child(div().text_size(px(11.5)).text_color(theme::faint()).child(sub.clone())))
                    .disabled(off)
                    .on_click(move |_, _, cx| { let _ = weak.update(cx, |this, cx| this.start_tour(which, cx)); })
            };
            let (count, seen) = overview;
            let overview_sub = if seen { format!("{} · {}", crate::tour::steps::steps_label(count), tr("tours_seen")) }
                else { crate::tour::steps::steps_label(count) };
            let menu = super::sidebar::menu_style(menu).min_w(px(290.)).label(tr("tours_menu_title"))
                .item(item(TourId::Overview, overview_sub, false));
            let menu = areas.iter().fold(menu, |menu, (which, count, off)| {
                let sub = off.map_or_else(|| crate::tour::steps::steps_label(*count), tr);
                menu.item(item(*which, sub, off.is_some()))
            });
            let toggle = weak.clone();
            menu.separator()
                .item(PopupMenuItem::new(tr_shared("tutorials_all", &[])).icon(IconName::Play)
                    .on_click(|_, window, cx| tutorials::open_gallery(window, cx)))
                .item(PopupMenuItem::new(tr("tour_tips_show")).checked(tips_on)
                    .on_click(move |_, _, cx| { let _ = toggle.update(cx, |this, cx| this.set_tips_shown(!tips_on, cx)); }))
        }
    }

    fn render_tours_button(&self, cx: &mut Context<Self>) -> AnyElement {
        Button::new("topbar-tours").custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::muted())
                .hover(theme::hover()).active(theme::hover()))
            .icon(chrome::small_icon(IconName::CircleQuestionMark, 16., theme::muted())).size(px(28.)).rounded(px(6.))
            .accessibility_label(tr("tours_button")).tooltip(tr("tours_button"))
            .dropdown_menu_with_anchor(Anchor::TopRight, self.tours_menu(true, cx))
            .into_any_element()
    }

    /// O "…" com os botões que não couberam. Ele responde pelas âncoras de quem abre cartão, tem passo no tour ou foi pedido
    /// no "Mostrar no app"; a dica das revisões ("este ícone…") espera o ícone voltar à barra.
    fn render_more_button(&self, room: Room, online: bool, cx: &mut Context<Self>) -> AnyElement {
        use crate::tour::anchors;
        let least = room == Room::Least;
        let weak = cx.entity().downgrade();
        let presence = self.presence_item().filter(|_| least);
        let (night_off, night_on, night_label) = (self.night_unavailable(), least && self.night_running(), self.night_label());
        let voice = least && self.voice.enabled && (self.voice.call.is_none() || self.voice_orb_out());
        let tours = least.then(|| Rc::new(self.tours_menu(false, cx)));
        let open = self.costs.view.is_some() || self.worktrees.view.is_some() || self.reviews.view.is_some() || self.mission.open;
        let button = Button::new("topbar-more").custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::muted())
                .hover(theme::hover()).active(theme::hover()))
            .icon(chrome::small_icon(IconName::Ellipsis, 16., theme::muted())).size(px(ICON)).rounded(px(6.)).selected(open)
            .accessibility_label(tr("topbar_more")).tooltip(tr("topbar_more"))
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, window, cx| {
                let item = |icon, label, off, act| more_item(&weak, icon, label, off, act);
                let mut menu = super::sidebar::menu_style(menu).min_w(px(240.));
                if let Some((icon, label, off)) = presence.clone() { menu = menu.item(item(icon, label, off, |this, _, _| this.toggle_presence())); }
                if least { menu = menu.item(item(IconName::Moon, night_label.clone(), night_off, Hangar::night_click)); }
                menu = menu.item(item(IconName::Clock, tr_shared("orq_history_title", &[]), !online, Hangar::open_orq_history))
                    .item(item(IconName::LayoutDashboard, tr("mission_title"), !online, Hangar::toggle_mission))
                    .item(item(IconName::GitBranch, tr_shared("worktrees_titulo", &[]), !online, Hangar::toggle_worktrees))
                    .item(item(IconName::GitPullRequest, tr("review_title"), !online, Hangar::toggle_reviews))
                    .item(item(IconName::ChartColumn, web("nav_custos"), !online, Hangar::toggle_costs));
                if voice { menu = menu.item(item(IconName::Mic, tr_shared("codex_voice_title", &[]), false, Hangar::toggle_voice_panel)); }
                match tours.clone() {
                    Some(tours) => menu.submenu_with_icon(Some(Icon::new(IconName::CircleQuestionMark)), tr("tours_button"), window, cx,
                        move |menu, window, cx| tours(menu, window, cx)),
                    None => menu,
                }
            });
        let hidden = [(self.tour.shows_news_at(anchors::TOPBAR_REVIEWS), anchors::TOPBAR_REVIEWS), (least, anchors::TOPBAR_NIGHT), (voice, "topbar-voice"), (least, anchors::TOPBAR_TOURS)];
        control(button).relative()
            .when(night_on, |el| el.child(div().absolute().right(px(1.)).top(px(1.)).size(px(8.)).rounded_full().bg(theme::accent())))
            .map(|el| hidden.into_iter().filter(|(hidden, _)| *hidden).fold(el, |el, (_, id)| popup::anchor(el, id))).into_any_element()
    }

    /// `beside`: ao lado da barra lateral, com a largura do painel direito aberto (0 fechado); a busca fica no meio do chat.
    pub(super) fn render_topbar(&mut self, beside: Option<f32>, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let floating = theme::is_floating();
        let online = self.api.is_some();
        let settings_open = self.settings.is_some() && !self.settings_live();
        let updater = cx.try_global::<crate::update::Handle>().map(|handle| handle.0.clone());
        let cleanup = self.render_worktree_cleanup_trigger(cx);
        let bench = self.render_bench_pill(cx);
        let proxy = self.has_proxy_session();
        let focused = self.focused_account().or_else(|| proxy.then(|| ("codex".into(), tr("create_proxy_choose_account"), None)));
        let tabs = appearance::get().navigation.tabs();
        let central_on = self.central_enabled();
        // Os dois juntos: sem o botão do Assistente do Hangar na barra, a dona dele ainda precisa ser descoberta.
        let own = self.own_assistant_active();
        let beta = !(own && self.own_assistant_alone()) && self.assistant_beta(cx);
        let assistant_on = own || beta;
        // Com a orbe na tela, a pílula é só o lugar do botão.
        let in_call = self.voice.call.is_some() && !self.voice_orb_out();
        let cleaning = cleanup.is_some() || bench.is_some();
        let invites = self.render_company_invites_button(online, cx);
        let update = updater.as_ref().map(|u| u.read(cx)).filter(|u| u.shows_button())
            .map(|u| u.idle_label().map_or(UPDATING, |label| 42. + text_width(&label)));
        let pieces = Pieces {
            left: if tabs { 108. } else { 0. } + if central_on { 50. + text_width(&tr("central_title")) } else { 0. } + if own { self.own_assistant_button_width() } else if assistant_on { 130. } else { 0. },
            pills: usize::from(cleanup.is_some()) + usize::from(bench.is_some()),
            update,
            outdated: updater.as_ref().is_some_and(|u| u.read(cx).server_outdated()),
            call: in_call.then(|| CALL + self.voice_target().map_or(0., |name| text_width(&name))),
            account_max: focused.is_some().then_some(if crate::appearance::conversation_beta() && !proxy { 360. } else { 280. }),
            presence: self.presence_item().map(|(_, label, _)| 36. + text_width(&label)),
            night: if self.night_unavailable() || !self.night_running() { ICON } else { 130. },
            // Convites e engrenagem não saem da barra: os dois avisam de coisa pendente.
            icons: 1 + usize::from(invites.is_some()),
            voice: self.voice.enabled && !in_call,
        };
        let available = f32::from(window.viewport_size().width) - if beside.is_some() { self.nav_width() } else { 0. } - 16.
            - if cfg!(target_os = "windows") { WINDOW_BUTTONS } else { 0. };
        let stacked = two_rows();
        // Na segunda linha, a busca e os botões da janela já têm lugar na primeira.
        let controls_room = if stacked { f32::from(window.viewport_size().width) - 16. + pieces.left + SEARCH_MIN + SEARCH_GAPS }
            else { available };
        let (room, account_width) = pieces.fit(controls_room);
        let least = room == Room::Least;
        let search_width = if self.selected.is_some() && appearance::conversation_beta() {
            (f32::from(window.viewport_size().width) * 0.265).clamp(260., 420.)
        } else { 420. };
        let search = Button::new("topbar-search")
            .custom(ButtonCustomVariant::new(cx).color(if theme::classic() { theme::boxed() } else if theme::sheet_layout() { theme::quiet_fill() } else { theme::inset() })
                .foreground(theme::muted()).hover(theme::hover()).active(theme::hover()))
            .w(px(search_width)).max_w_full().min_w_0().h(px(26.)).px(px(10.)).rounded(px(8.)).border_1()
            .border_color(if theme::classic() { theme::border() } else if theme::sheet_layout() { transparent_black() } else { theme::control_border() }).disabled(!online)
            .accessibility_label(web("lista_buscar"))
            .child(div().w_full().flex().items_center().gap(px(8.))
                .child(chrome::small_icon(IconName::Search, 14., theme::faint()))
                .child(div().flex_1().min_w_0().truncate().text_left().text_size(px(13.)).text_color(theme::faint()).child(format!("{}…", web("lista_buscar"))))
                .child(chrome::kbd("Ctrl K").border_0().text_size(px(11.5)).when(theme::classic(), |el| el.text_color(theme::muted()))))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_search(window, cx)));
        let search = if stacked || room < Room::SearchIcon { shrinking(search).min_w(px(SEARCH_MIN)) } else {
            control(Button::new("topbar-search").custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::muted())
                    .hover(theme::hover()).active(theme::hover()))
                .icon(chrome::small_icon(IconName::Search, 16., theme::muted())).size(px(ICON)).rounded(px(6.)).disabled(!online)
                .accessibility_label(web("lista_buscar")).tooltip(web("lista_buscar"))
                .on_click(cx.listener(|this, _, window, cx| this.toggle_search(window, cx))))
        };
        let search = popup::anchor(search, crate::tour::anchors::TOPBAR_SEARCH);
        let pill = Button::new("topbar-cost").custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::muted())
                .hover(theme::hover()).active(theme::hover()))
            .icon(chrome::small_icon(IconName::ChartColumn, 16., theme::muted())).size(px(28.)).rounded(px(6.))
            .selected(self.costs.view.is_some()).disabled(!online)
            .accessibility_label(web("nav_custos")).tooltip_with_action(web("nav_custos"), &OpenCosts, None)
            .on_click(cx.listener(|this, _, window, cx| this.toggle_costs(window, cx)));
        let worktrees = Button::new("topbar-worktrees").custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::muted())
                .hover(theme::hover()).active(theme::hover()))
            .icon(chrome::small_icon(IconName::GitBranch, 16., theme::muted())).size(px(28.)).rounded(px(6.))
            .selected(self.worktrees.view.is_some()).disabled(!online)
            .accessibility_label(tr_shared("worktrees_titulo", &[])).tooltip_with_action(tr_shared("worktrees_titulo", &[]), &OpenWorktrees, None)
            .on_click(cx.listener(|this, _, window, cx| this.toggle_worktrees(window, cx)));
        let reviews = Button::new("topbar-reviews").custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::muted())
                .hover(theme::hover()).active(theme::hover()))
            .icon(chrome::small_icon(IconName::GitPullRequest, 16., theme::muted())).size(px(28.)).rounded(px(6.))
            .selected(self.reviews.view.is_some()).disabled(!online)
            .accessibility_label(tr("review_title")).tooltip(tr("review_title"))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_reviews(window, cx)));
        let mission = Button::new("topbar-mission").custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::muted())
                .hover(theme::hover()).active(theme::hover()))
            .icon(chrome::small_icon(IconName::LayoutDashboard, 16., theme::muted())).size(px(28.)).rounded(px(6.))
            .selected(self.mission.open).disabled(!online)
            .accessibility_label(tr("mission_title")).tooltip_with_action(tr("mission_title"), &OpenMission, None)
            .on_click(cx.listener(|this, _, window, cx| this.toggle_mission(window, cx)));
        // A conta da sessão em foco, como a pílula de cota do web: glifo, anel e "44% 5h · nome"; clique abre o cartão de contas.
        let account = focused.map(|(kind, name, window)| {
            let quota = self.focused_proxy_quota();
            let quota = if quota.is_empty() { tr("no_data") } else { quota };
            // Conversa nova: a etiqueta curta da conta ("claude-7") em mono, e o uso dito pela janela ("na semana").
            let beta = crate::appearance::conversation_beta() && !proxy;
            let beta_name = beta.then(|| self.focused_account_tag()).flatten().unwrap_or_else(|| name.clone());
            let beta_usage = window.as_ref().filter(|_| beta).map(|(label, pct)| beta_quota_text(label, *pct));
            let label = if proxy { format!("{name} · {quota}") } else { match &window {
                Some(_) if beta => format!("{beta_name} · {}", beta_usage.clone().unwrap_or_default()),
                None if beta => format!("{beta_name} · {}", tr("no_data")),
                Some((label, pct)) => format!("{}% {label} · {name}", pct.round()),
                None => format!("{} · {name}", tr("no_data")),
            } };
            let short = (room > Room::Full).then(|| if proxy { quota.clone() } else {
                window.as_ref().map_or_else(|| tr("no_data"), |(label, pct)| format!("{}% {label}", pct.round())) });
            Button::new("topbar-account").ghost().small().selected(self.accounts.card && self.accounts.card_top).disabled(!online)
                .h(px(26.)).px(px(8.)).rounded_full().max_w(px(account_width)).min_w_0()
                .child(div().min_w_0().flex().items_center().gap(px(6.)).text_size(px(12.5))
                    .child(chrome::provider_glyph(&kind, 14.))
                    .child(chrome::ring(window.as_ref().map(|w| chrome::ContextLevel::plain(w.1))))
                    .when_some(short.clone(), |el, short| el.child(div().min_w_0().truncate().text_color(theme::muted()).child(short)))
                    .when(proxy && short.is_none(), |el| el.child(div().min_w_0().truncate().text_color(theme::muted()).child(name))
                        .child(div().flex_shrink_0().text_color(theme::muted()).child(quota)))
                    .when(beta && short.is_none(), |el| el.child(div().min_w_0().truncate().font_family(theme::MONO).text_color(theme::text()).child(beta_name.clone()))
                        // Sem janela de cota, o "sem dados" fica à vista como no desenho de sempre.
                        .child(div().min_w_0().truncate().text_color(theme::muted())
                            .child(format!("· {}", beta_usage.clone().unwrap_or_else(|| tr("no_data"))))))
                    .when(!proxy && !beta && short.is_none(), |el| el.child(div().min_w_0().truncate().text_color(theme::muted()).child(label.clone()))))
                .accessibility_label(format!("{}: {label}", tr("ring_account")))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_top_usage_card(cx)))
        });
        // Algo difere entre as máquinas: o ponto fica na engrenagem, e o clique leva direto a Máquinas.
        let waiting = self.machines_waiting();
        let gear_page = if waiting.is_some() { settings::Page::Servers } else { settings::Page::Appearance };
        let gear_label = waiting.as_ref().map_or_else(|| tr("settings"), |text| format!("{}. {text}", tr("settings")));
        let gear = Button::new("topbar-settings").custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::muted())
                .hover(theme::hover()).active(theme::hover()))
            .icon(chrome::small_icon(IconName::Settings, 16., theme::muted())).size(px(28.)).rounded(px(6.)).selected(settings_open)
            .accessibility_label(gear_label).tooltip_with_action(tr("settings_open"), &OpenSettings, None)
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.settings.is_some() && !this.settings_live() { this.close_settings(window, cx) }
                else { this.open_settings(gear_page, window, cx) }
            }));
        let gear = div().relative().child(gear).when(waiting.is_some(), |el| popup::anchor(el, crate::tour::anchors::MACHINE_DIFFERENCES)
            .child(div().absolute().right(px(1.)).top(px(1.)).size(px(8.)).rounded_full().bg(theme::warning())
                .shadow(vec![BoxShadow { color: theme::background(), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(2.), inset: false }])));
        let tours = (!least).then(|| self.render_tours_button(cx));
        let voice = self.render_voice_pill(room > Room::Full, cx).filter(|_| !least || in_call);
        let presence = self.render_presence_button(room >= Room::PagesInMenu, cx).filter(|_| !least);
        let outdated = updater.as_ref().filter(|u| u.read(cx).server_outdated()).map(|u| {
            let (running, app) = u.read(cx).outdated_versions();
            let tip = tr("app_server_outdated_tip").replace("{server}", &self.server_label(cx)).replace("{running}", &running).replace("{app}", &app);
            Button::new("topbar-server-outdated").ghost().small().h(px(26.)).px(px(10.)).rounded_full().border_1().border_color(theme::warning())
                .child(div().flex().items_center().gap(px(6.)).text_size(px(12.5))
                    .child(Icon::new(IconName::TriangleAlert).size(px(14.)).text_color(theme::warning()))
                    .when(room < Room::PagesInMenu, |el| el.child(tr("app_server_outdated"))))
                .when(room >= Room::PagesInMenu, |el| el.w(px(ICON)).px(px(0.)))
                .accessibility_label(tip.clone()).tooltip(tip)
                .on_click(cx.listener(|this, _, window, cx| this.open_settings(settings::Page::Servers, window, cx)))
        });
        let lifted = theme::lifted();
        let central_active = central_on && self.new_chat_screen() && self.reopen.is_none() && !self.page_open();
        let central_btn = central_on.then(|| {
            let (fill, ink) = match &lifted { Some((fill, _)) => (*fill, theme::text()), None => (theme::accent_dim(), theme::accent_text()) };
            Button::new("topbar-central")
                .custom(ButtonCustomVariant::new(cx)
                    .color(if central_active { fill } else { transparent_black() })
                    .foreground(if central_active { ink } else { theme::muted() })
                    .hover(theme::hover()).active(theme::hover()))
                .h(px(26.)).px(px(8.)).rounded(px(6.)).disabled(!online)
                .when(central_active, |el| match lifted.clone() {
                    Some((_, shadow)) => el.bg(fill).shadow(shadow),
                    None if theme::sheet_layout() => el.bg(fill),
                    None => el.bg(fill).border_1().border_color(theme::accent().opacity(0.35)),
                })
                .accessibility_label(tr("central_open_tip")).tooltip(tr("central_open_tip"))
                .child(div().flex().items_center().gap(px(5.)).text_size(px(12.))
                    .child(svg().path(crate::HANGAR_MARK).size(px(13.)).text_color(if central_active { theme::accent_text() } else { theme::muted() }))
                    .child(tr("central_title")))
                .on_click(cx.listener(|this, _, window, cx| { this.close_assistant(window, cx); this.open_central(window, cx) }))
        });
        // O Assistente fica no Beta: fora dele, nem o botão nem a dica presa a ele.
        let assistant = if self.own_assistant_active() { Some(control(self.render_own_assistant_button(cx)).into_any_element()) } else { self.assistant_beta(cx)
            .then(|| popup::anchor(control(self.render_assistant_button(online, cx)), crate::tour::anchors::TOPBAR_ASSISTANT).into_any_element()) };
        // Colada, a barra tem a cor da lateral: a de conversas tem superfície própria. Na folha única a linha de baixo fica
        // só nas páginas que tomam a janela; na conversa e na Central a borda é a da folha.
        let (page_open, sheet) = (self.page_open(), theme::sheet_layout());
        let wall = if !page_open && appearance::get().navigation == appearance::Navigation::Conversations { theme::conversation_sidebar().0 }
            else { theme::chrome() };
        let bar = div().id("topbar").w_full().flex_shrink_0().flex().items_center().gap(px(8.))
            .h(px(height())).border_b_1()
            .map(|el| if floating { el.px(px(8.)) } else { el.pl(px(10.)).pr(px(6.)) })
            .when(!floating && (sheet || beside.is_none() || theme::classic()), |el| el.bg(wall))
            .border_color(if sheet && !page_open { transparent_black() } else if floating && !sheet { theme::border_strong() } else { theme::border() })
            .window_control_area(WindowControlArea::Drag)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.topbar.should_move = true;
                // No Windows o arrasto da barra é o laço modal do sistema, que engole o soltar: uma seleção de texto
                // começada aqui ficaria presa e o ponteiro solto seguiria selecionando o chat.
                gpui_kit::component::GlobalState::suppress_text_selection(cx);
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.topbar.should_move = false))
            .on_mouse_down_out(cx.listener(|this, _, _, _| this.topbar.should_move = false))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, _| {
                // Só com o botão de fato apertado: um apertar antigo não pode arrastar a janela com o ponteiro solto.
                if this.topbar.should_move && event.pressed_button == Some(MouseButton::Left) {
                    this.topbar.should_move = false;
                    window.start_window_move();
                }
            }))
            // No Windows a barra é legenda do sistema, que já alterna maximizar no duplo clique.
            .on_click(|event, window, _| if event.click_count() == 2 && !cfg!(target_os = "windows") {
                if cfg!(target_os = "macos") { window.titlebar_double_click() } else { window.zoom_window() }
            });
        let over_chat = room == Room::Full && !cleaning && beside.is_some_and(|side| side > 0. && pieces.clears_search(available, side, search_width));
        let fixed_width = if room < Room::PagesInMenu { 1. } else { 2. } * (ICON + GAP);
        let row = div().flex_1().min_w_0().h_full().flex().items_center().gap(px(8.)).overflow_hidden()
            // Com abas não há barra lateral para levar a marca: ela fica no canto da barra de cima, como no topo da lateral.
            .when(tabs, |el| el.child(div().flex_shrink_0().pl(px(4.)).flex().items_center().gap_2()
                .child(control(self.render_health_icon(30., true, cx)))
                .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(tr("brand")))))
            .children(central_btn.map(|btn| popup::anchor(control(btn), crate::tour::anchors::TOPBAR_CENTRAL)))
            .children(assistant);
        let controls = div().flex().justify_end().gap(px(6.))
            .children(cleanup.map(control))
            .children(bench.map(|bench| popup::anchor(control(bench), crate::tour::anchors::TOPBAR_BENCH)))
            .children(account.map(|account| shrinking(popup::anchor(div().min_w_0(), "topbar-account").child(account))
                // Sobre o painel, a conta é a única que encolhe: sem piso, sumiria mesmo com vazio ao lado.
                .when(over_chat, |el| el.justify_end().min_w(px(ACCOUNT_MIN)))))
            .children(presence.map(|presence| popup::anchor(control(presence), crate::tour::anchors::TOPBAR_PRESENCE)))
            .when(!least, |el| el.child(popup::anchor(control(self.render_night_button(cx)), crate::tour::anchors::TOPBAR_NIGHT)))
            .children(invites.map(|invites| popup::anchor(control(invites), crate::tour::anchors::TOPBAR_COMPANY_INVITES)))
            .when(room < Room::PagesInMenu, |el| el
                .child(control(Button::new("topbar-orq-history").ghost().icon(IconName::Clock).size(px(28.)).disabled(!online)
                    .tooltip(tr_shared("orq_history_title", &[])).accessibility_label(tr_shared("orq_history_title", &[]))
                    .on_click(cx.listener(|this, _, window, cx| this.open_orq_history(window, cx)))))
                .child(control(mission))
                .child(control(worktrees))
                .child(popup::anchor(control(reviews), crate::tour::anchors::TOPBAR_REVIEWS))
                .child(control(pill)))
            .children(outdated.map(control))
            .children(updater.map(control))
            .children(voice.map(control))
            .children(tours.map(|tours| popup::anchor(control(tours), crate::tour::anchors::TOPBAR_TOURS)));
        // Fora da fileira que corta: o que não couber some antes da engrenagem, do "…" e dos botões da janela.
        let fixed = div().flex_shrink_0().flex().gap(px(GAP)).ml(px(GAP - 8.)).child(control(gear))
            .when(room >= Room::PagesInMenu, |el| el.child(self.render_more_button(room, online, cx)));
        let bar = if stacked {
            let row = row.child(div().flex_1()).child(search);
            let first = div().w_full().flex_1().flex().items_center().gap(px(8.)).child(row)
                .when(cfg!(target_os = "windows"), |el| el.child(window_buttons(window, floating)));
            let second = div().w_full().h(px(36.)).flex().items_center().gap(px(8.))
                .child(controls.flex_1().min_w_0().overflow_hidden()).child(fixed);
            bar.flex_col().gap_0().child(first).child(second)
        } else {
            let row = match beside {
                // Com o painel direito aberto, a busca centra no chat e os controles ficam sobre o painel; mais largos que
                // ele, invadem o vazio do chat sem empurrar a busca enquanto houver vazio.
                Some(side) if side > 0. => {
                    let beside = px((side.min(available - pieces.left - Pieces::search(room) - SEARCH_GAPS) - fixed_width).max(0.));
                    row.child(div().flex_1().min_w_0().flex().child(div().flex_1()).child(search).child(div().flex_1()))
                        .child(if over_chat { controls.flex_shrink_0().w(beside) } else { controls.flex_shrink_0().min_w(beside) })
                }
                // Sem `min_w_0`: mais estreitos que os botões, os controles avançavam por cima da busca.
                // O espaço da engrenagem, que fica fora da fileira, volta à esquerda: a busca segue no meio.
                _ => row.child(div().flex_1().when(room == Room::Full, |el| el.pl(px(fixed_width)))).child(search).child(controls.flex_1()),
            };
            bar.child(row).child(fixed).when(cfg!(target_os = "windows"), |el| el.child(window_buttons(window, floating)))
        };
        if floating || !sheet && beside.is_some() { bar.into_any_element() } else { chrome::glass_panel(bar, px(0.)) }
    }
}

/// Uso da janela da cota como a conversa nova diz: "23% usado na semana", "40% usado em 5 h".
fn beta_quota_text(window: &str, pct: f64) -> String {
    let pct = pct.round().to_string();
    let key = match window.trim() { "7d" => "beta_quota_week", "5h" => "beta_quota_5h", "30d" => "beta_quota_month", _ => "" };
    if key.is_empty() { tr("beta_quota_used").replace("{pct}", &pct).replace("{window}", window) } else { tr(key).replace("{pct}", &pct) }
}

impl Hangar {
    /// A etiqueta curta da conta da sessão em foco, a mesma da aba ("claude-7"); sem etiqueta, nada.
    fn focused_account_tag(&self) -> Option<String> {
        let conta = self.selected.as_ref()?.conta.as_deref()?;
        // Só a máquina da sessão, pelo endereço normalizado: a etiqueta de outra ficaria ao lado da cota desta.
        self.tags.get(&self.open_server())?.accounts.get(conta).map(|badge| badge.name.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::{ACCOUNT_SHORT, Pieces, Room};

    fn pieces() -> Pieces { Pieces { left: 0., pills: 0, update: None, outdated: false, call: None, account_max: Some(280.), presence: Some(72.), night: 28., icons: 1, voice: true } }

    #[test]
    fn what_does_not_fit_leaves_the_bar_in_order_and_the_account_takes_what_is_left() {
        let pieces = pieces();
        assert_eq!(pieces.fit(1600.), (Room::Full, 280.), "com folga a conta para no teto dela");
        let tight = pieces.need(Room::Full);
        assert_eq!(pieces.fit(tight + 40.), (Room::Full, 200.));
        let rooms: Vec<Room> = [tight - 1., pieces.need(Room::ShortAccount) - 1., pieces.need(Room::PagesInMenu) - 1., pieces.need(Room::SearchIcon) - 1.]
            .into_iter().map(|width| pieces.fit(width).0).collect();
        assert_eq!(rooms, [Room::ShortAccount, Room::PagesInMenu, Room::SearchIcon, Room::Least]);
    }

    #[test]
    fn a_710_window_beside_the_list_keeps_everything_reachable_inside_the_bar() {
        // 268 da lista, 16 de respiro e 144 dos botões da janela no Windows.
        let available = 710. - 268. - 16. - 144.;
        let (room, account) = pieces().fit(available);
        assert_eq!((room, account), (Room::Least, ACCOUNT_SHORT));
        assert!(pieces().need(room) <= available, "{} passa de {available}", pieces().need(room));
    }

    #[test]
    fn a_voice_call_shrinks_before_anything_leaves_the_bar() {
        // 1366 com a lista aberta no Windows.
        let available = 1366. - 268. - 16. - 144.;
        assert_eq!(pieces().fit(available).0, Room::Full);
        let call = Pieces { call: Some(480.), voice: false, ..pieces() };
        assert_eq!(call.fit(available).0, Room::ShortAccount);
    }

    #[test]
    fn two_notices_at_once_fit_a_900_window() {
        let available = 900. - 268. - 16. - 144.;
        // "Atualizar" e "Servidor desatualizado".
        let notices = Pieces { update: Some(107.), outdated: true, ..pieces() };
        let (room, _) = notices.fit(available);
        assert!(notices.need(room) <= available, "{room:?}: {} passa de {available}", notices.need(room));
    }

    #[test]
    fn the_side_panel_pushes_the_search_only_when_the_chat_has_no_room_left() {
        let available = |window: f32| window - 268. - 16. - 144.;
        assert!(pieces().clears_search(available(1920.), 300., 420.), "em Full HD a busca segue no meio do chat");
        assert!(!pieces().clears_search(available(1366.), 300., 420.));
    }
}
