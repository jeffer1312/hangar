use super::*;
use gpui_kit::component::input::AnyInputState;
use crate::appearance::SideTab;

pub(super) fn new_input(secret: bool, window: &mut Window, cx: &mut App) -> AnyInputState {
    if secret {
        cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(tr("ask_placeholder"))).into()
    } else {
        cx.new(|cx| TextareaState::new(window, cx).rows(4).placeholder(tr("ask_placeholder"))).into()
    }
}

pub(super) fn field(input: &AnyInputState, busy: bool) -> AnyElement {
    let field = match input {
        AnyInputState::Input(input) => Input::new(input).small().aria_label(tr("ask_placeholder")).disabled(busy).into_any_element(),
        AnyInputState::Textarea(input) => Textarea::new(input).small().h(rems(6.5)).text_size(rems(0.8125))
            .aria_label(tr("ask_placeholder")).disabled(busy).into_any_element(),
        _ => unreachable!("a resposta é um campo simples ou multilinha"),
    };
    div().id("ask-answer").debug_selector(|| "ask-answer".into()).flex_shrink_0().child(field).into_any_element()
}

/// Onde mora o estado do formulário desenhado. A sessão aberta usa `Hangar::ask_form`.
#[derive(Clone, PartialEq)]
pub(super) enum FormRef { Selected }

/// Para onde vai a resposta. A sessão aberta segue por `act`, que confere o pedido visto no clique.
#[derive(Clone, PartialEq)]
pub(super) enum AnswerTarget { Selected }

/// O formulário sem a moldura: o cartão de cima e o painel o emolduram cada um do seu jeito.
pub(super) struct AskParts { pub progress: String, pub tabs: Option<AnyElement>, pub body: AnyElement, pub footer: AnyElement }

/// Pergunta levada ao painel; ao terminar, o painel e a aba voltam como estavam.
pub(super) struct Dock { fingerprint: String, auto_opened: bool, prev_tab: Option<SideTab> }

/// A pergunta vai ao painel quando está aberta em cima, a conversa foi rolada para longe do fim, a pessoa não a
/// trouxe de volta e o painel cabe na janela.
pub(super) fn dock_wanted(minimized: bool, declined: bool, detached: bool, fits: bool) -> bool {
    !minimized && !declined && detached && fits
}

fn title(minimized: bool, progress: String) -> Div {
    div().flex().items_center().gap_2().px_3().py_2()
        .child(div().flex_1().min_w_0().flex().flex_wrap().items_center().gap_2()
            .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(tr(if minimized { "ask_pending" } else { "ask_title" })))
            .child(div().text_xs().text_color(theme::muted()).child(progress)))
}

/// Moldura comum: cabeçalho, abas e ações ficam parados e só o corpo encolhe e rola.
fn frame(id: &'static str, header: Div, parts: Option<(Option<AnyElement>, AnyElement, AnyElement)>, scroll: &ScrollHandle, max_height: f32) -> Stateful<Div> {
    div().id(id).debug_selector(move || id.into()).max_h(px(max_height)).min_h_0().rounded(px(12.)).border_1()
        .border_color(theme::ask_highlight().opacity(0.55))
        .bg(theme::boxed()).shadow(theme::card_shadow()).flex().flex_col().text_sm()
        .child(header.flex_shrink_0())
        .when_some(parts, |el, (tabs, body, footer)| {
            let body = div().relative().flex_shrink_1().min_h_0().flex().flex_col().border_t_1().border_color(theme::border())
                .child(div().id("ask-body-scroll").flex_shrink_1().min_h_0().overflow_y_scroll().track_scroll(scroll).p_3().pr_6().child(body))
                .child(div().absolute().inset_0().child(Scrollbar::vertical(scroll).mode(ScrollbarMode::Always)));
            el.when_some(tabs, |el, tabs| el.child(div().flex_shrink_0().px_3().child(tabs)))
                .child(body)
                .child(div().flex_shrink_0().border_t_1().border_color(theme::border()).px_3().py_2().child(footer))
        })
}

/// O cartão cabe em `max_height`: cabeçalho, abas e ações ficam parados e só o corpo encolhe e rola.
#[allow(clippy::too_many_arguments)]
pub(super) fn card(
    minimized: bool,
    progress: String,
    tabs: Option<AnyElement>,
    body: AnyElement,
    footer: AnyElement,
    scroll: &ScrollHandle,
    max_height: f32,
    on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let toggle_id = if minimized { "ask-reopen" } else { "ask-minimize" };
    let header = title(minimized, progress)
        .child(Button::new(toggle_id).debug_selector(move || toggle_id.into()).small().ghost()
            .icon(if minimized { IconName::ChevronDown } else { IconName::Minus })
            .label(tr(if minimized { "ask_reopen" } else { "ask_minimize" })).on_click(on_toggle));
    frame("ask-card", header, (!minimized).then_some((tabs, body, footer)), scroll, max_height).into_any_element()
}

/// A mesma pergunta no painel da direita, sem minimizar: lá ela não disputa espaço com a conversa.
pub(super) fn panel(parts: AskParts, scroll: &ScrollHandle, max_height: f32) -> Stateful<Div> {
    frame("ask-panel", title(false, parts.progress), Some((parts.tabs, parts.body, parts.footer)), scroll, max_height)
}

/// Chegada ao painel: desliza da esquerda, aparece e a borda pulsa uma vez.
fn arrive(form: AnyElement, fingerprint: &str, reduce_motion: bool) -> AnyElement {
    let el = div().relative().flex().flex_col().min_h_0().child(form);
    if reduce_motion { return el.into_any_element(); }
    el.with_animation(SharedString::from(format!("ask-dock-in-{fingerprint}")), Animation::new(DOCK_ARRIVAL), |el, t| {
        let enter = motion::ease_out((t * 4.).min(1.));
        el.opacity(enter).left(px(-24. * (1. - enter)))
            .child(div().absolute().inset_0().rounded(px(12.)).border_2()
                .border_color(theme::ask_highlight().opacity((t * std::f32::consts::PI).sin())))
    }).into_any_element()
}

const DOCK_ARRIVAL: Duration = Duration::from_millis(1200);
/// Cabeçalho, rodapé e margens do painel: o resto da altura é da pergunta.
const SIDE_CHROME: f32 = 120.;

impl Hangar {
    pub(super) fn form(&self, form: &FormRef) -> &AskForm { match form { FormRef::Selected => &self.ask_form } }

    pub(super) fn form_mut(&mut self, form: &FormRef) -> &mut AskForm { match form { FormRef::Selected => &mut self.ask_form } }

    /// O formulário na moldura do painel, com a altura da coluna inteira.
    pub(super) fn ask_form_view(&mut self, ask: &Ask, form: FormRef, target: AnswerTarget, max_height: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if form == FormRef::Selected { self.sync_ask_form(window, cx); }
        // Com a coluna inteira, a lista só rola por dentro quando nem ela cabe.
        let options_max = (max_height - 300.).max(64.);
        let parts = self.ask_parts(ask, &form, &target, options_max, cx);
        let scroll = self.form(&form).body_scroll.clone();
        panel(parts, &scroll, max_height).into_any_element()
    }

    /// O que a aba Perguntas conta.
    pub(super) fn question_tab_count(&self) -> usize { usize::from(self.docked_ask().is_some()) }

    fn docked_ask(&self) -> Option<&Ask> {
        let dock = self.question_dock.get(&self.selected_key()?)?;
        self.chat.ask.as_ref().filter(|ask| ask.fingerprint == dock.fingerprint)
    }

    /// A pergunta da sessão aberta está à vista no painel: o espaço de cima do compositor fica só com o aviso.
    pub(super) fn question_docked(&self, window: &Window) -> bool {
        self.docked_ask().is_some() && self.side_width(window).is_some() && !self.side_menu_shown() && !self.subagent_tab_open()
            && self.side_tab() == SideTab::Questions
    }

    pub(super) fn render_side_questions(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let column = f32::from(window.viewport_size().height) - SIDE_CHROME;
        let form = self.docked_ask().cloned().map(|ask| {
            let form = self.ask_form_view(&ask, FormRef::Selected, AnswerTarget::Selected, column, window, cx);
            arrive(form, &ask.fingerprint, cx.reduce_motion())
        });
        div().flex_1().min_h_0().flex().flex_col().gap_3().p_3().children(form).into_any_element()
    }

    /// O aviso de uma linha no lugar da pergunta encaixada; o clique a traz de volta e desce ao fim.
    pub(super) fn render_question_docked(&self, cx: &mut Context<Self>) -> AnyElement {
        in_column(div().py_1().child(Button::new("question-docked-back").debug_selector(|| "question-docked-back".into()).small().ghost()
            .icon(IconName::PanelRight).label(tr("question_docked_back"))
            .on_click(cx.listener(|this, _, _, cx| this.question_dock_back(cx))))).into_any_element()
    }

    /// Avaliado no desenho da conversa: roda, touchpad, barra, teclado e a pergunta que chega com a conversa já rolada
    /// passam todos por aqui.
    pub(super) fn sync_question_dock(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(key) = self.selected_key() else { return };
        let detached = self.follow_detached();
        if !detached { self.question_dock_declined.remove(&key); }
        let answerable = self.selected.as_ref().is_some_and(|s| s.readable() && !s.read_only());
        let Some(ask) = self.chat.ask.as_ref().filter(|_| answerable) else {
            // Respondida de fora com a sessão fora da tela: o encaixe velho sai sem mexer no painel, para a próxima
            // pergunta não herdar o painel e a aba de antes dele. Só com a conversa carregada e ao vivo: logo depois da
            // troca de sessão a pergunta ainda não chegou.
            if self.history_installed && self.chat_online { self.question_dock.remove(&key); }
            return;
        };
        // Encaixe velho (a pergunta trocou com a sessão fora da tela): a nova herda o painel e a aba de antes dele.
        let stale = match self.question_dock.get(&key) {
            Some(dock) if dock.fingerprint == ask.fingerprint => return,
            other => other.map(|dock| (dock.auto_opened, dock.prev_tab)),
        };
        let minimized = self.ask_form.fingerprint == ask.fingerprint && self.ask_form.minimized;
        let declined = self.question_dock_declined.get(&key) == Some(&ask.fingerprint);
        let fits = self.side.fitted(f32::from(window.viewport_size().width), theme::is_floating(), self.nav_width(), false).is_some();
        if !dock_wanted(minimized, declined, detached, fits) { return; }
        let Some(side_key) = self.side_key() else { return };
        let (auto_opened, prev_tab) = stale.unwrap_or((!self.side.open, self.side.tabs.get(&side_key).copied()));
        self.question_dock.insert(key, Dock { fingerprint: ask.fingerprint.clone(), auto_opened, prev_tab });
        if !self.side.open { self.toggle_side(cx); }
        self.show_side_tab_here(side_key, SideTab::Questions, cx);
        self.redraw_question_areas(cx);
    }

    /// Desfaz o encaixe de `key`: a aba de antes volta se a pessoa não escolheu outra, e o painel que o encaixe abriu
    /// fecha, só com a sessão à vista (o painel é um só para todas).
    pub(super) fn undock_question(&mut self, key: &SessionKey, cx: &mut Context<Self>) {
        let Some(dock) = self.question_dock.remove(key) else { return };
        let side_key = format!("{}::{}", super::servers::norm(&key.server), key.name);
        // A pessoa escolheu outra aba durante o encaixe: o painel fica aberto nela.
        let on_questions = self.side.tabs.get(&side_key) == Some(&SideTab::Questions);
        if on_questions {
            match dock.prev_tab {
                Some(tab) => { self.side.tabs.insert(side_key, tab); }
                None => { self.side.tabs.remove(&side_key); }
            }
        }
        if dock.auto_opened && on_questions && self.side.open && self.selected_key().as_ref() == Some(key) { self.toggle_side(cx); }
        self.sync_activity(cx);
        self.redraw_question_areas(cx);
    }

    /// A pergunta da sessão aberta sumiu numa atualização dela: o encaixe acaba. Trocada por outra (perguntas em
    /// sequência, reconexão), o encaixe fica e a nova herda o painel e a aba de antes em `sync_question_dock`.
    pub(super) fn question_changed(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.selected_key() else { return };
        if self.chat.ask.is_none() { self.undock_question(&key, cx); }
        // A pergunta nova pode chegar com a conversa já rolada: o desenho dela decide o encaixe.
        self.redraw(super::panes::Area::Conversation, cx);
    }

    /// "Voltar aqui": a pergunta volta para cima e a conversa para o fim; só encaixa de novo depois de a conversa
    /// passar pelo fim.
    fn question_dock_back(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.selected_key() else { return };
        let Some(fingerprint) = self.question_dock.get(&key).map(|dock| dock.fingerprint.clone()) else { return };
        self.undock_question(&key, cx);
        self.question_dock_declined.insert(key, fingerprint);
        self.follow_engage(cx);
    }

    /// Sessões que saíram de uma lista boa da máquina `server` levam o encaixe e a recusa delas. A aberta fica, como em
    /// `forget_closed`: trocando de conta ela some da lista e volta.
    pub(super) fn forget_closed_questions(&mut self, server: &str, gone: &[String]) {
        if gone.is_empty() { return; }
        let open = self.selected.as_ref().filter(|_| self.open_server() == server).map(|s| s.name.clone());
        let keep = |key: &SessionKey| super::servers::norm(&key.server) != server || open.as_ref() == Some(&key.name) || !gone.contains(&key.name);
        self.question_dock.retain(|key, _| keep(key));
        self.question_dock_declined.retain(|key, _| keep(key));
    }

    fn redraw_question_areas(&self, cx: &mut Context<Self>) {
        self.redraw(super::panes::Area::Side, cx);
        self.redraw(super::panes::Area::Bottom, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{card, field, new_input};
    use gpui::{Context, Entity, IntoElement, Modifiers, Render, ScrollHandle, TestAppContext, VisualTestContext, Window, div, point, px, size, prelude::*};
    use gpui_kit::component::input::{AnyInputState, Textarea, TextareaState};

    struct QuestionSurface {
        minimized: bool,
        input: Entity<TextareaState>,
        scroll: ScrollHandle,
        long_question: bool,
        // A área do app que recebe o cartão: altura máxima e rolagem própria, como `plugin-interaction-space`.
        space: Option<f32>,
        // O teto que o app dá ao cartão; maior que a área quando ela encolheu por falta de espaço.
        card_max: Option<f32>,
    }

    impl Render for QuestionSurface {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let max = self.space.unwrap_or(f32::from(window.viewport_size().height));
            let card = card(self.minimized, "1 de 2 respondidas".into(),
                Some(div().debug_selector(|| "question-tabs".into()).child("Item 1  Item 2").into_any_element()),
                div().debug_selector(|| "question-body".into())
                    .when(self.long_question, |el| el.child(div().h(px(1500.)).child("Pergunta longa")))
                    .child(Textarea::new(&self.input)).into_any_element(),
                div().debug_selector(|| "question-footer".into()).child("Enviar").into_any_element(),
                &self.scroll, self.card_max.unwrap_or(max),
                cx.listener(|this, _, _, cx| { this.minimized = !this.minimized; cx.notify(); }));
            div().id("space").debug_selector(|| "space".into()).w_full().flex().flex_col().max_h(px(max)).overflow_y_scroll()
                .child(crate::app::in_column_with(card, true))
        }
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| { let _ = window.draw(cx); });
    }

    #[gpui::test]
    fn minimizing_questions_preserves_the_draft_and_reopens_the_form(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (view, cx) = cx.add_window_view(|window, cx| {
            window.retain_a11y_tree(true);
            QuestionSurface { minimized: false, scroll: ScrollHandle::new(), long_question: false, space: None, card_max: None,
                input: cx.new(|cx| TextareaState::new(window, cx).default_value("Primeira linha\nSegunda linha")) }
        });
        cx.simulate_resize(size(px(680.), px(800.)));
        draw(cx);
        assert!(cx.debug_bounds("question-body").is_some());
        let minimize = cx.debug_bounds("ask-minimize");
        assert!(minimize.is_some(), "a pergunta precisa oferecer o botão Minimizar");
        cx.simulate_click(minimize.unwrap().center(), Modifiers::default());
        draw(cx);
        assert!(cx.debug_bounds("question-body").is_none());
        assert!(cx.debug_bounds("question-footer").is_none());
        let reopen = cx.debug_bounds("ask-reopen").expect("a faixa precisa permitir reabrir");
        assert!(reopen.size.height <= px(40.), "a faixa minimizada ocupa uma linha");
        cx.simulate_click(reopen.center(), Modifiers::default());
        draw(cx);
        assert!(cx.debug_bounds("question-body").is_some());
        assert!(cx.debug_bounds("question-footer").is_some());
        let snapshot = cx.update(|window, cx| { let _ = window.draw(cx); window.a11y_snapshot(None).unwrap() });
        assert!(snapshot.contains("Primeira linha") && snapshot.contains("Segunda linha"), "o rascunho reaparece inteiro: {snapshot}");
        assert!(!view.read_with(cx, |view, _| view.minimized));
    }

    #[gpui::test]
    fn long_question_scrolls_without_pushing_actions_out_of_a_short_window(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (view, cx) = cx.add_window_view(|window, cx| QuestionSurface {
            minimized: false, scroll: ScrollHandle::new(), long_question: true, space: None, card_max: None,
            input: cx.new(|cx| TextareaState::new(window, cx)),
        });
        cx.simulate_resize(size(px(680.), px(480.)));
        draw(cx);
        let footer = cx.debug_bounds("question-footer").expect("as ações continuam visíveis");
        let body = cx.debug_bounds("question-body").unwrap();
        assert!(footer.bottom() < px(480.), "as ações precisam caber na janela: {footer:?}");
        assert!(body.size.height > px(1500.), "a pergunta não deve ser truncada");
        let position = point(body.left() + px(20.), body.top() + px(20.));
        cx.simulate_event(gpui::ScrollEvent { position, delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-1500.))),
            modifiers: Modifiers::default(), touch_phase: gpui::TouchPhase::Moved, ..Default::default() });
        draw(cx);
        assert!(view.read_with(cx, |view, _| view.scroll.offset().y) < px(0.), "o corpo comprido precisa rolar");
        assert_eq!(cx.debug_bounds("question-footer").unwrap(), footer, "rolar a pergunta não desloca as ações");
    }

    #[gpui::test]
    fn card_fits_the_question_space_and_keeps_header_and_tabs_while_scrolling(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (view, cx) = cx.add_window_view(|window, cx| QuestionSurface {
            minimized: false, scroll: ScrollHandle::new(), long_question: true, space: Some(360.), card_max: None,
            input: cx.new(|cx| TextareaState::new(window, cx)),
        });
        cx.simulate_resize(size(px(680.), px(900.)));
        draw(cx);
        let space = cx.debug_bounds("space").unwrap();
        let card = cx.debug_bounds("ask-card").unwrap();
        assert!(card.size.height <= px(360.), "o cartão cabe na área: {card:?}");
        let (header, tabs, footer) = (cx.debug_bounds("ask-minimize").unwrap(), cx.debug_bounds("question-tabs").unwrap(),
            cx.debug_bounds("question-footer").unwrap());
        assert!(header.top() >= space.top() && footer.bottom() <= space.bottom(), "cabeçalho e ações dentro da área");
        let body = cx.debug_bounds("question-body").unwrap();
        cx.simulate_event(gpui::ScrollEvent { position: point(body.left() + px(20.), footer.top() - px(20.)),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-1500.))), modifiers: Modifiers::default(), touch_phase: gpui::TouchPhase::Moved, ..Default::default() });
        draw(cx);
        assert!(view.read_with(cx, |view, _| view.scroll.offset().y) < px(0.), "o corpo comprido precisa rolar");
        assert_eq!(cx.debug_bounds("ask-minimize").unwrap(), header, "rolar não esconde o cabeçalho");
        assert_eq!(cx.debug_bounds("question-tabs").unwrap(), tabs, "rolar não esconde as abas");
        assert_eq!(cx.debug_bounds("question-footer").unwrap(), footer, "rolar não desloca as ações");
    }

    #[gpui::test]
    fn card_shrinks_with_the_space_and_keeps_its_actions_in_view(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|window, cx| QuestionSurface {
            minimized: false, scroll: ScrollHandle::new(), long_question: true, space: Some(200.), card_max: Some(360.),
            input: cx.new(|cx| TextareaState::new(window, cx)),
        });
        cx.simulate_resize(size(px(680.), px(900.)));
        draw(cx);
        let space = cx.debug_bounds("space").unwrap();
        let card = cx.debug_bounds("ask-card").unwrap();
        let (header, footer) = (cx.debug_bounds("ask-minimize").unwrap(), cx.debug_bounds("question-footer").unwrap());
        assert!(card.bottom() <= space.bottom(), "o cartão encolhe com a área, sem ser cortado: {card:?} {space:?}");
        assert!(header.top() >= space.top() && footer.bottom() <= space.bottom(), "cabeçalho e ações à vista");
    }

    /// A conversa com o espaço de cima do compositor e, ao lado, o painel: a pergunta vai a um ou ao outro conforme a
    /// decisão do encaixe com a largura real que o painel teria.
    struct DockSurface { scroll: ScrollHandle, side: crate::app::side::Side }

    const NAV: f32 = 240.;

    impl Render for DockSurface {
        fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let width = self.side.fitted(f32::from(window.viewport_size().width), false, NAV, false);
            let docked = super::dock_wanted(false, false, true, width.is_some());
            let parts = || super::AskParts {
                progress: "0 de 1 respondidas".into(),
                tabs: None,
                body: div().flex().flex_col().children((0..3).map(|i| div().debug_selector(move || format!("ask-0-{i}")).h(px(48.)).child(format!("Opção {i}"))))
                    .into_any_element(),
                footer: div().debug_selector(|| "question-footer".into()).child("Enviar").into_any_element(),
            };
            let top = (!docked).then(|| { let p = parts(); card(false, p.progress, p.tabs, p.body, p.footer, &self.scroll, 360., |_, _, _| {}) });
            let height = f32::from(window.viewport_size().height);
            let panel = width.filter(|_| docked).map(|width| div().debug_selector(|| "side-panel".into()).w(px(width)).h_full().p_3()
                .child(super::panel(parts(), &self.scroll, height - super::SIDE_CHROME)));
            div().size_full().flex()
                .child(div().w(px(NAV)))
                .child(div().flex_1().flex().flex_col().justify_end()
                    .child(div().debug_selector(|| "top-space".into()).flex().flex_col().children(top)))
                .children(panel)
        }
    }

    #[gpui::test]
    fn docked_question_leaves_the_top_space_and_shows_every_option_in_the_panel(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|_, _| DockSurface { scroll: ScrollHandle::new(), side: Default::default() });
        cx.simulate_resize(size(px(1600.), px(900.)));
        draw(cx);
        assert!(cx.debug_bounds("ask-card").is_none(), "encaixada, a pergunta sai de cima do compositor");
        let panel = cx.debug_bounds("side-panel").expect("o painel cabe na janela larga");
        let form = cx.debug_bounds("ask-panel").expect("o formulário está no painel");
        assert!(form.left() >= panel.left() && form.bottom() <= panel.bottom(), "o formulário fica dentro do painel: {form:?} {panel:?}");
        for id in ["ask-0-0", "ask-0-1", "ask-0-2"] {
            let option = cx.debug_bounds(id).unwrap_or_else(|| panic!("{id} desenhada"));
            assert!(option.top() >= form.top() && option.bottom() <= form.bottom(), "{id} à vista no painel: {option:?}");
        }
        assert!(cx.debug_bounds("question-footer").is_some_and(|footer| footer.bottom() <= form.bottom()), "as ações ficam à vista");
    }

    #[gpui::test]
    fn question_stays_above_the_composer_when_the_panel_does_not_fit(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|_, _| DockSurface { scroll: ScrollHandle::new(), side: Default::default() });
        cx.simulate_resize(size(px(800.), px(900.)));
        draw(cx);
        assert!(cx.debug_bounds("ask-panel").is_none(), "sem espaço para o painel a pergunta não sai de cima");
        let space = cx.debug_bounds("top-space").unwrap();
        let card = cx.debug_bounds("ask-card").expect("o cartão segue em cima do compositor");
        assert!(card.top() >= space.top() && card.bottom() <= space.bottom());
    }

    struct FieldSurface(AnyInputState);

    impl Render for FieldSurface {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().w(px(500.)).child(field(&self.0, false))
        }
    }

    #[gpui::test]
    fn written_answer_has_room_for_multiple_lines_and_keeps_line_breaks(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (view, cx) = cx.add_window_view(|window, cx| FieldSurface(new_input(false, window, cx)));
        draw(cx);
        let bounds = cx.debug_bounds("ask-answer").unwrap();
        assert!(bounds.size.height >= px(96.), "o campo precisa mostrar várias linhas: {bounds:?}");
        cx.simulate_click(bounds.center(), Modifiers::default());
        cx.simulate_input("Primeira linha");
        cx.simulate_keystrokes("enter");
        cx.simulate_input("Segunda linha");
        draw(cx);
        assert_eq!(view.read_with(cx, |view, cx| view.0.value(cx)), "Primeira linha\nSegunda linha");
    }

    #[gpui::test]
    fn secret_answer_is_masked_and_keeps_the_value_for_sending(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (view, cx) = cx.add_window_view(|window, cx| {
            window.retain_a11y_tree(true);
            FieldSurface(new_input(true, window, cx))
        });
        draw(cx);
        let bounds = cx.debug_bounds("ask-answer").unwrap();
        cx.simulate_click(bounds.center(), Modifiers::default());
        cx.simulate_input("resposta-sigilosa-sintética");
        draw(cx);
        let snapshot = cx.update(|window, cx| { let _ = window.draw(cx); window.a11y_snapshot(None).unwrap() });
        assert!(!snapshot.contains("resposta-sigilosa-sintética"));
        assert_eq!(view.read_with(cx, |view, cx| view.0.value(cx)), "resposta-sigilosa-sintética");
    }
}
