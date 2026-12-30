//! Barra do app acima de tudo, igual em qualquer tela: no meio o campo "Buscar conversas" que abre a paleta (Ctrl+K),
//! à direita o botão de Custos e a engrenagem das Configurações. A barra vazia arrasta a janela e o
//! duplo clique maximiza, como a barra de título do Zeron e do Zed: a janela não tem decoração no Linux. No Windows a
//! barra do sistema some e os botões dela são desenhados aqui; no macOS fica a do sistema.
//!
//! Colados, ela é a barra de título do Zeron: sem linha embaixo e o conteúdo um pouco abaixo do meio. Com a barra
//! lateral à esquerda, a lateral sobe até o topo e esta começa na borda dela, com a cor do chat; nas abas e nas páginas
//! vai de ponta a ponta com o material da lateral. Soltos, é a faixa do web: sem fundo, o papel de parede passa por
//! trás, só uma linha fina embaixo, e os painéis flutuam abaixo dela com a margem deles.
use super::*;
use super::costs::web;
use crate::tour::steps::TourId;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};

/// Colada, a altura e o respiro de cima da barra de título do Zeron.
const TOPBAR_HEIGHT: f32 = 38.;
const TOPBAR_TOP_PAD: f32 = 4.;
/// Solta, a altura da faixa de abas do web.
const TOPBAR_FLOATING_HEIGHT: f32 = 44.;
/// A cota da pílula da conta é relida de tempos em tempos, além de ao conectar.
const ACCOUNT_EVERY: Duration = Duration::from_secs(300);

#[derive(Default)]
pub(super) struct TopBar {
    /// Só o relógio mais novo relê: reconectar não empilha relógios.
    account_tick: u64,
    /// Botão apertado na barra vazia: o próximo movimento com ele apertado passa o arrasto ao compositor.
    should_move: bool,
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
        .w(px(46.)).h_full().flex().items_center().justify_center().text_color(theme::muted())
        .hover(move |el| if close { el.bg(gpui::rgb(0xc42b1c)).text_color(gpui::white()) } else { el.bg(theme::hover()).text_color(theme::text()) })
        // Sem tapar a barra, o teste de área do GPUI acha primeiro o Drag dela (pintada antes) e o sistema recebe barra
        // de título em vez de botão.
        .occlude()
        .window_control_area(area)
        .child(Icon::new(icon).size(px(14.)));
    let max = if window.is_maximized() { IconName::WindowRestore } else { IconName::WindowMaximize };
    // Encostados no canto da janela, como os do sistema: desfazem o respiro da barra à direita e em cima.
    div().flex_shrink_0().self_stretch().flex().ml(px(4.))
        .mr(px(if floating { -8. } else { -6. })).mt(px(if floating { 0. } else { -TOPBAR_TOP_PAD }))
        .child(button("window-min", IconName::WindowMinimize, WindowControlArea::Min, false))
        .child(button("window-max", max, WindowControlArea::Max, false))
        .child(button("window-close", IconName::WindowClose, WindowControlArea::Close, true))
}

/// Altura da barra, para a view guardada que a desenha.
pub(super) fn height() -> f32 { if theme::is_floating() { TOPBAR_FLOATING_HEIGHT } else { TOPBAR_HEIGHT } }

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

    /// O "?" reúne os tours, os tutoriais em vídeo e a opção de mostrar dicas.
    fn render_tours_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.entity().downgrade();
        let snapshot = self.tour_snapshot(cx);
        let overview = (crate::tour::steps::plan(TourId::Overview, &snapshot).len(), self.tour.seen.tour.is_some());
        let areas: Vec<_> = TourId::AREAS.iter()
            .map(|&which| (which, crate::tour::steps::plan(which, &snapshot).len(), crate::tour::steps::unavailable(which, &snapshot)))
            .collect();
        let tips_on = !self.tour.seen.tips_off();
        Button::new("topbar-tours").custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::muted())
                .hover(theme::hover()).active(theme::hover()))
            .icon(chrome::small_icon(IconName::CircleQuestionMark, 16., theme::muted())).size(px(28.)).rounded(px(6.))
            .accessibility_label(tr("tours_button")).tooltip(tr("tours_button"))
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, cx| {
                // Abrir o menu é a ação do passo da visão geral que aponta este botão.
                let opened = weak.clone();
                cx.defer(move |cx| { let _ = opened.update(cx, |this, cx| this.tour_event(crate::tour::TourEvent::ToursOpened, cx)); });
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
            })
            .into_any_element()
    }

    /// `beside`: ao lado da barra lateral, com a largura do painel direito aberto (0 fechado); a busca fica no meio do chat.
    pub(super) fn render_topbar(&mut self, beside: Option<f32>, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let floating = theme::is_floating();
        let online = self.api.is_some();
        let settings_open = self.settings.is_some() && !self.settings_live();
        let search_width = if self.selected.is_some() && appearance::conversation_beta() {
            (f32::from(window.viewport_size().width) * 0.265).clamp(260., 420.)
        } else { 420. };
        let search = Button::new("topbar-search")
            .custom(ButtonCustomVariant::new(cx).color(theme::inset()).foreground(theme::muted()).hover(theme::hover()).active(theme::hover()))
            .w(px(search_width)).max_w_full().min_w_0().h(px(26.)).px(px(10.)).rounded(px(8.)).border_1().border_color(theme::control_border()).disabled(!online)
            .accessibility_label(web("lista_buscar"))
            .child(div().w_full().flex().items_center().gap(px(8.))
                .child(chrome::small_icon(IconName::Search, 14., theme::faint()))
                .child(div().flex_1().min_w_0().truncate().text_left().text_size(px(13.)).text_color(theme::faint()).child(format!("{}…", web("lista_buscar"))))
                .child(chrome::kbd("Ctrl K")))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_search(window, cx)));
        let search = popup::anchor(shrinking(search), crate::tour::anchors::TOPBAR_SEARCH);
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
        let proxy = self.has_proxy_session();
        let account = self.focused_account().or_else(|| proxy.then(|| ("codex".into(), tr("create_proxy_choose_account"), None)))
            .map(|(kind, name, window)| {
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
            Button::new("topbar-account").ghost().small().selected(self.accounts.card && self.accounts.card_top).disabled(!online)
                .h(px(26.)).px(px(8.)).rounded_full().max_w(px(if beta { 360. } else { 280. })).min_w_0()
                .child(div().min_w_0().flex().items_center().gap(px(6.)).text_size(px(12.5))
                    .child(chrome::provider_glyph(&kind, 14.))
                    .child(chrome::ring(window.as_ref().map(|w| chrome::ContextLevel::plain(w.1))))
                    .when(proxy, |el| el.child(div().min_w_0().truncate().text_color(theme::muted()).child(name))
                        .child(div().flex_shrink_0().text_color(theme::muted()).child(quota)))
                    .when(beta, |el| el.child(div().min_w_0().truncate().font_family(theme::MONO).text_color(theme::text()).child(beta_name.clone()))
                        // Sem janela de cota, o "sem dados" fica à vista como no desenho de sempre.
                        .child(div().min_w_0().truncate().text_color(theme::muted())
                            .child(format!("· {}", beta_usage.clone().unwrap_or_else(|| tr("no_data"))))))
                    .when(!proxy && !beta, |el| el.child(div().min_w_0().truncate().text_color(theme::muted()).child(label.clone()))))
                .accessibility_label(format!("{}: {label}", tr("ring_account")))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_top_usage_card(cx)))
        });
        // Algo difere entre as máquinas: o ponto fica na engrenagem, e o clique leva direto a Máquinas.
        let differing = self.machines_differ();
        let gear_page = if differing { settings::Page::Servers } else { settings::Page::Appearance };
        let gear_label = if differing { format!("{}. {}", tr("settings"), crate::api::main_machine::pending_text()) } else { tr("settings") };
        let gear = Button::new("topbar-settings").custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::muted())
                .hover(theme::hover()).active(theme::hover()))
            .icon(chrome::small_icon(IconName::Settings, 16., theme::muted())).size(px(28.)).rounded(px(6.)).selected(settings_open)
            .accessibility_label(gear_label).tooltip_with_action(tr("settings_open"), &OpenSettings, None)
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.settings.is_some() && !this.settings_live() { this.close_settings(window, cx) }
                else { this.open_settings(gear_page, window, cx) }
            }));
        let gear = div().relative().child(gear).when(differing, |el| popup::anchor(el, crate::tour::anchors::MACHINE_DIFFERENCES)
            .child(div().absolute().right(px(1.)).top(px(1.)).size(px(8.)).rounded_full().bg(theme::warning())
                .shadow(vec![BoxShadow { color: theme::background(), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(2.), inset: false }])));
        let tours = self.render_tours_button(cx);
        let voice = self.render_voice_pill(cx);
        let presence = self.render_presence_button(cx);
        let invites = self.render_company_invites_button(online, cx);
        let cleanup = self.render_worktree_cleanup_trigger(cx);
        let bench = self.render_bench_pill(cx);
        let cleaning = cleanup.is_some() || bench.is_some();
        let updater = cx.try_global::<crate::update::Handle>().map(|handle| handle.0.clone());
        let outdated = updater.as_ref().filter(|u| u.read(cx).server_outdated()).map(|u| {
            let (running, app) = u.read(cx).outdated_versions();
            let tip = tr("app_server_outdated_tip").replace("{server}", &self.server_label(cx)).replace("{running}", &running).replace("{app}", &app);
            Button::new("topbar-server-outdated").ghost().small().h(px(26.)).px(px(10.)).rounded_full().border_1().border_color(theme::warning())
                .child(div().flex().items_center().gap(px(6.)).text_size(px(12.5))
                    .child(Icon::new(IconName::TriangleAlert).size(px(14.)).text_color(theme::warning()))
                    .child(tr("app_server_outdated")))
                .accessibility_label(tip.clone()).tooltip(tip)
                .on_click(cx.listener(|this, _, window, cx| this.open_settings(settings::Page::Servers, window, cx)))
        });
        let central_on = self.central_enabled();
        let central_active = central_on && self.new_chat_screen() && self.reopen.is_none() && !self.page_open();
        let central_btn = central_on.then(|| {
            Button::new("topbar-central")
                .custom(ButtonCustomVariant::new(cx)
                    .color(if central_active { theme::accent_dim() } else { transparent_black() })
                    .foreground(if central_active { theme::accent_text() } else { theme::muted() })
                    .hover(theme::hover()).active(theme::hover()))
                .h(px(26.)).px(px(8.)).rounded(px(6.)).disabled(!online)
                .when(central_active, |el| el.bg(theme::accent_dim()).border_1().border_color(theme::accent().opacity(0.35)))
                .accessibility_label(tr("central_open_tip")).tooltip(tr("central_open_tip"))
                .child(div().flex().items_center().gap(px(5.)).text_size(px(12.))
                    .child(svg().path(crate::HANGAR_MARK).size(px(13.)).text_color(if central_active { theme::accent_text() } else { theme::muted() }))
                    .child(tr("central_title")))
                .on_click(cx.listener(|this, _, window, cx| { this.close_assistant(window, cx); this.open_central(window, cx) }))
        });
        // O Assistente fica no Beta: fora dele, nem o botão nem a dica presa a ele.
        let assistant = if self.own_assistant_active() { Some(control(self.render_own_assistant_button(cx)).into_any_element()) } else { self.assistant_beta(cx)
            .then(|| popup::anchor(control(self.render_assistant_button(online, cx)), crate::tour::anchors::TOPBAR_ASSISTANT).into_any_element()) };
        // Colada, a barra continua a lateral que está embaixo dela: a de conversas tem superfície própria.
        let page_open = self.page_open();
        let wall = if !page_open && appearance::get().navigation == appearance::Navigation::Conversations { theme::conversation_sidebar().0 }
            else { theme::chrome() };
        let bar = div().id("topbar").w_full().flex_shrink_0().flex().items_center().gap(px(8.))
            .map(|el| if floating { el.h(px(TOPBAR_FLOATING_HEIGHT)).px(px(8.)).border_b_1().border_color(theme::border_strong()) }
                else { el.h(px(TOPBAR_HEIGHT)).pt(px(TOPBAR_TOP_PAD)).pl(px(10.)).pr(px(6.)) })
            // Ao lado da lateral, sem fundo próprio: o que está atrás é o do chat.
            .when(!floating && beside.is_none(), |el| el.bg(wall))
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
            })
            // Com abas não há barra lateral para levar a marca: ela fica no canto da barra de cima, como no topo da lateral.
            .when(appearance::get().navigation.tabs(), |el| el.child(div().flex_shrink_0().pl(px(4.)).flex().items_center().gap_2()
                .child(control(self.render_health_icon(30., true, cx)))
                .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(tr("brand")))))
            .children(central_btn.map(|btn| popup::anchor(control(btn), crate::tour::anchors::TOPBAR_CENTRAL)))
            .children(assistant)
            .map(|el| {
                let controls = div().flex().justify_end().gap(px(6.))
                    .children(cleanup.map(control))
                    .children(bench.map(|bench| popup::anchor(control(bench), crate::tour::anchors::TOPBAR_BENCH)))
                    .children(account.map(|account| shrinking(popup::anchor(div().min_w_0(), "topbar-account").child(account))))
                    .children(presence.map(|presence| popup::anchor(control(presence), crate::tour::anchors::TOPBAR_PRESENCE)))
                    .child(popup::anchor(control(self.render_night_button(cx)), crate::tour::anchors::TOPBAR_NIGHT))
                    .children(invites.map(|invites| popup::anchor(control(invites), crate::tour::anchors::TOPBAR_COMPANY_INVITES)))
                    .child(control(Button::new("topbar-orq-history").ghost().icon(IconName::Clock).size(px(28.)).disabled(!online)
                        .tooltip(tr_shared("orq_history_title", &[])).accessibility_label(tr_shared("orq_history_title", &[]))
                        .on_click(cx.listener(|this, _, window, cx| this.open_orq_history(window, cx)))))
                    .child(control(mission))
                    .child(control(worktrees))
                    .child(popup::anchor(control(reviews), crate::tour::anchors::TOPBAR_REVIEWS))
                    .child(control(pill))
                    .children(outdated.map(control))
                    .children(updater.map(control))
                    .children(voice.map(control))
                    .child(popup::anchor(control(tours), crate::tour::anchors::TOPBAR_TOURS))
                    .child(control(gear));
                match beside {
                    // Com o painel direito aberto, a busca centra no chat e os controles ficam sobre o painel; mais largos que
                    // ele, invadem o vazio do chat sem empurrar a busca.
                    Some(side) if side > 0. => el.child(div().flex_1().min_w_0().flex().child(div().flex_1()).child(search.min_w(px(140.))).child(div().flex_1()))
                        .child(if cleaning { controls.flex_shrink_0().min_w(px(side)) } else { controls.flex_shrink_0().w(px(side)) }),
                    // Sem `min_w_0`: mais estreitos que os botões, os controles avançavam por cima da busca.
                    _ => el.child(div().flex_1()).child(search.min_w(px(140.)))
                        .child(if cleaning { controls.flex_shrink_0() } else { controls.flex_1() }),
                }
            })
            .when(cfg!(target_os = "windows"), |el| el.child(window_buttons(window, floating)));
        if floating || beside.is_some() { bar.into_any_element() } else { chrome::glass_panel(bar, px(0.)) }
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
