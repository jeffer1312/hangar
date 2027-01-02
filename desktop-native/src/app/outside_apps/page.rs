//! A página: sem app conectado, a apresentação do palco e a lista; com um, a lista e o cartão dele, com o caminho do pedido,
//! a sessão que ele abriu, o que ele fez (`history`), o que pedir e os recados.
use super::*;
use super::settings::{page_column_width, settings_alert_banner, settings_box};
use scene::{Flow, Scene};
use stage::Clock;

/// A lista ao lado do cartão; numa coluna mais estreita que isto os dois ficam um embaixo do outro.
const LIST: f32 = 330.;
const GAP: f32 = 22.;
const SIDE_BY_SIDE: f32 = 720.;
const CARD_PAD: f32 = 22.;
/// O palco da página divide a tela com a lista.
const INTRO_SQUEEZE: f32 = 0.86;
/// Quanto a apresentação se mexe sozinha.
const LIVELY: f32 = 20.;
const EXAMPLES: [&str; 3] = ["outside_apps_example_session", "outside_apps_example_memory", "outside_apps_example_agenda"];

/// Uma linha por app do catálogo; "Outro app" repete uma por conectado e continua oferecendo mais um.
fn lines(view: &OutsideView) -> Vec<(&'static Entry, Option<&ConnectedApp>)> {
    let mut lines = Vec::new();
    for entry in rules::catalog() {
        let before = lines.len();
        lines.extend(view.apps.iter().filter(|app| app.kind == entry.kind).map(|app| (entry, Some(app))));
        if lines.len() == before || entry.kind == Kind::Other { lines.push((entry, None)); }
    }
    lines
}

fn used(app: &ConnectedApp) -> String {
    match app.last_seen {
        None => tr_shared("outside_apps_never_used", &[]),
        Some(_) if app.used_now(side::now_seconds()) => tr_shared("outside_apps_used_now", &[]),
        Some(at) => tr_shared("outside_apps_used_ago", &[("time", &side::since(at as f64))]),
    }
}

/// O nome da sessão sem a máquina na frente.
fn session_name(session: &str) -> String { session.split_once("::").map_or(session, |(_, name)| name).to_owned() }

/// A apresentação, numa view própria: a batida redesenha só ela, e não as Configurações.
#[derive(IntoElement)]
struct Intro { opened: Instant, width: f32 }

struct IntroView { opened: Instant, width: f32 }

impl RenderOnce for Intro {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { opened, width } = self;
        let view = chrome::keyed_view("outside-apps-intro".into(), window, cx, |cx| {
            chrome::pulse(Duration::ZERO, |view: &IntroView| view.opened.elapsed().as_secs_f32() < LIVELY, cx);
            IntroView { opened, width }
        });
        view.update(cx, |view, cx| if view.opened != opened || view.width != width { (view.opened, view.width) = (opened, width); cx.notify(); });
        view.cached(StyleRefinement::default().w(px(width)).h(px(stage::HEIGHT * INTRO_SQUEEZE)))
    }
}

impl Render for IntroView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = self.opened.elapsed().as_secs_f32().min(LIVELY);
        let flow = Flow::new(rules::catalog().len());
        scene::draw(&Scene { width: self.width, squeeze: INTRO_SQUEEZE, clock: Clock { now, still: !chrome::motion_allowed(cx) }, ambient: now, flow: &flow,
            connected: &[], name: "", status: "" })
    }
}

pub(super) fn card() -> Div { div().rounded(px(16.)).border_1().border_color(theme::settings_card_border()).bg(theme::settings_card()).overflow_hidden() }

pub(super) fn loading() -> Stateful<Div> {
    div().id("outside-apps-loading").role(Role::Status).aria_label(tr("loading")).child(popup::skeleton("outside-apps-skeleton", 5))
}

/// O que falta fazer antes de conectar um app, com o botão que leva lá.
fn first_step(title: &str, body: String, id: &'static str, action: &str, act: impl Fn(&mut Window, &mut App) + 'static) -> Div {
    settings_box().p(px(16.)).flex().flex_col().gap(px(4.))
        .child(card_title(tr_shared(title, &[]), 15.))
        .child(div().text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(body))
        .child(div().pt(px(8.)).flex().child(Button::new(id).primary().small().label(tr_shared(action, &[])).on_click(move |_, window, cx| act(window, cx))))
}

/// Com mais de uma máquina e nenhuma principal, não se sabe por onde o app entra.
pub(super) fn choose_host(hangar: WeakEntity<Hangar>) -> Div {
    first_step("outside_apps_host_choose_title", tr_shared("outside_apps_host_choose_body", &[]), "outside-apps-choose-host", "outside_apps_host_choose",
        move |window, cx| { let _ = hangar.update(cx, |hangar, cx| hangar.choose_main_machine(window, cx)); })
}

pub(super) fn host_off(machine: &str) -> Stateful<Div> { vault::alert_banner("outside-apps-host-off", tr_shared("outside_apps_host_off", &[("machine", machine)])) }

pub(super) fn host_missing() -> Div { settings_alert_banner(theme::Alert::Warning, tr_shared("outside_apps_host_missing", &[])) }

/// Pergunta antes de tirar o acesso do app.
fn confirm_disconnect(app: &str, window: &mut Window, cx: &mut App, agreed: impl Fn(&mut App) + 'static) {
    chrome::confirm_alert(window, cx, tr_shared("outside_apps_disconnect_title", &[("app", app)]), tr_shared("outside_apps_disconnect_body", &[]),
        tr_shared("outside_apps_disconnect", &[]), ButtonVariant::Danger, move |_, cx| { agreed(cx); true });
}

pub(super) fn card_title(title: String, size: f32) -> Div { div().text_size(px(size)).font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(title) }

impl OutsidePage {
    fn line(&self, entry: &'static Entry, app: Option<&ConnectedApp>, intro: bool, ready: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let (name, connected) = (app.map_or_else(|| entry.name(), ConnectedApp::name), app.is_some());
        let connect = tr_shared("outside_apps_connect", &[]);
        let text = match app {
            Some(app) => used(app),
            None if intro => tr_shared(entry.kind.place_key(), &[]),
            None => connect.clone(),
        };
        let selected = app.is_some_and(|app| self.shown().is_some_and(|shown| shown.id == app.id));
        let seal = tr_shared("outside_apps_connected", &[]);
        let said = if connected { format!("{name}. {seal}. {text}") } else { format!("{}. {text}", tr_shared("outside_apps_connect_app", &[("app", &name)])) };
        let id = SharedString::from(format!("outside-apps-line-{}", app.map_or(entry.kind.key(), |app| app.id.as_str())));
        let selector = id.to_string();
        let (page, kind, app_id) = (cx.entity(), entry.kind, app.map(|app| app.id.clone()));
        div().id(id).debug_selector(move || selector).role(Role::Button).aria_label(said).aria_selected(selected).focusable().tab_stop(true)
            .relative().min_h(px(66.)).px(px(11.)).py(px(11.)).flex_shrink_0().rounded(px(10.)).border_1().border_color(transparent_black())
            .flex().items_center().gap(px(13.)).when(selected, |el| el.bg(theme::accent_dim()))
            .focus_visible(|el| el.border_color(theme::accent_focus()))
            .when(connected || ready, |el| el.cursor_pointer().when(!selected, |el| el.hover(|el| el.bg(theme::hover()))).on_click(move |_, window, cx| match &app_id {
                Some(id) => page.update(cx, |page, cx| page.select(id.clone(), cx)),
                None => connector::open(&page, Some(kind), window, cx),
            }))
            .when(!connected && !ready, |el| el.opacity(0.5))
            .child(div().relative().size(px(42.)).flex_shrink_0().rounded(px(11.)).bg(theme::inset()).flex().items_center().justify_center()
                .child(logo(kind, 42., 11., theme::body_text()))
                .child(div().absolute().right(px(-4.)).bottom(px(-4.)).size(px(14.)).rounded_full().border(px(2.)).border_color(theme::raised())
                    .bg(if connected { theme::success() } else { theme::faint() })))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().truncate().text_size(px(16.)).line_height(px(21.)).font_weight(FontWeight::SEMIBOLD).child(name))
                .child(div().text_size(px(13.5)).line_height(px(19.)).text_color(theme::muted()).whitespace_normal().child(text)))
            .when(connected, |el| el.child(parts::good_pill(seal)))
            .when(!connected && intro, |el| el.child(div().flex_shrink_0().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::accent_text()).child(connect)))
    }

    fn list(&self, view: &OutsideView, intro: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let ready = self.ready();
        div().id("outside-apps-apps").role(Role::Group).aria_label(tr_shared("outside_apps_title", &[])).p(px(7.)).flex().flex_col().gap(px(2.))
            .children(lines(view).into_iter().map(|(entry, app)| self.line(entry, app, intro, ready, cx)).collect::<Vec<_>>())
    }

    /// Sem nenhum app, a página é a apresentação, e a lista já conecta.
    fn intro(&self, view: &OutsideView, width: f32, cx: &mut Context<Self>) -> Div {
        let stage = (width - 2.).min(main_machine::WIDTH);
        card().relative().flex().flex_col().children(parts::backlight(INTRO_SQUEEZE, 1.))
            .child(div().relative().flex().justify_center().child(Intro { opened: self.opened, width: stage }))
            .child(parts::headline(tr_shared("outside_apps_intro_title", &[]), tr_shared("outside_apps_intro_body", &[])).relative().px(px(20.)).pb(px(18.)))
            .child(div().relative().w_full().max_w(px(560.)).mx_auto().pb(px(12.)).child(self.list(view, true, cx)))
    }

    fn need_connect(&self) -> Div {
        let (hangar, server) = (self.hangar.clone(), self.server.clone());
        first_step("outside_apps_need_connect_title", tr_shared("outside_apps_need_connect_body", &[("machine", &self.machine)]), "outside-apps-open-connect",
            "outside_apps_need_connect_open", move |window, cx| { let _ = hangar.update(cx, |hangar, cx| hangar.open_connect_of(&server, window, cx)); })
    }

    /// Por qual máquina os apps entram. Com uma só não há o que dizer.
    fn host_line(&self) -> Option<Div> {
        self.several.then(|| div().debug_selector(|| "outside-apps-host".into()).flex().items_center().justify_center().gap(px(7.)).px(px(7.))
            .child(chrome::small_icon(IconName::Server, 14., theme::muted()))
            .child(div().min_w_0().text_size(px(13.)).line_height(px(18.)).text_color(theme::muted()).whitespace_normal()
                .child(tr_shared("outside_apps_host", &[("machine", &self.machine)]))))
    }

    /// O app que ficou na máquina que era a principal.
    fn stray(&self, stray: &Stray, cx: &mut Context<Self>) -> Div {
        let (name, key) = (stray.app.name(), stray.key());
        let (page, leaving) = (cx.entity(), self.leaving.as_deref() == Some(key.as_str()));
        let (title, hint) = (tr_shared("outside_apps_stray", &[("app", &name), ("machine", &stray.machine)]), tr_shared("outside_apps_stray_hint", &[("machine", &stray.machine)]));
        let id = SharedString::from(format!("outside-apps-stray-{key}"));
        settings_box().debug_selector(|| "outside-apps-stray".into()).px(px(14.)).py(px(12.)).flex().items_center().gap(px(13.))
            .child(div().size(px(42.)).flex_shrink_0().rounded(px(11.)).bg(theme::inset()).flex().items_center().justify_center().child(logo(stray.app.kind, 42., 11., theme::body_text())))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(card_title(title, 15.))
                .child(div().text_size(px(13.5)).line_height(px(19.)).text_color(theme::muted()).whitespace_normal().child(hint)))
            .child(Button::new(id).outline().small().label(tr_shared("outside_apps_disconnect", &[])).loading(leaving).disabled(self.leaving.is_some())
                .on_click(move |_, window, cx| {
                    let (page, key) = (page.clone(), key.clone());
                    confirm_disconnect(&name, window, cx, move |cx| page.update(cx, |page, cx| page.disconnect_stray(key.clone(), cx)));
                }))
    }

    /// O cartão do app: o caminho do pedido, a sessão mais nova e o que fazer com ela.
    fn app_card(&self, app: &ConnectedApp, width: f32, cx: &mut Context<Self>) -> Div {
        let name = app.name();
        let session = app.session();
        let working = match session.map(|session| session.state) {
            Some(SessionState::Working) => theme::accent_text(),
            Some(SessionState::Asking) => theme::waiting(),
            Some(SessionState::Done) => theme::success_text(),
            _ => theme::muted(),
        };
        let line = rules::session_line(&name, session);
        let title = session.map_or_else(|| tr_shared("outside_apps_session", &[]), |session| session_name(&session.session));
        let item = div().id("outside-apps-session").role(Role::Status).aria_label(format!("{title}. {line}")).min_h(px(74.)).p(px(15.)).rounded(px(13.))
            .border_1().border_color(theme::border()).bg(theme::text().opacity(0.035)).flex().items_center().gap(px(14.)).when(session.is_none(), |el| el.opacity(0.6))
            .child(div().size(px(44.)).flex_shrink_0().rounded(px(10.)).bg(theme::accent_dim()).flex().items_center().justify_center()
                .child(chrome::small_icon(IconName::Terminal, 20., theme::accent_text())))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().truncate().text_size(px(16.)).line_height(px(21.)).font_weight(FontWeight::SEMIBOLD).child(title))
                .child(div().text_size(px(14.)).line_height(px(20.)).text_color(working).whitespace_normal().child(line)));

        let leaving = self.leaving.as_deref() == Some(app.id.as_str());
        let (page, id, ask) = (cx.entity(), app.id.clone(), name.clone());
        let disconnect = parts::side_button("outside-apps-disconnect", tr_shared("outside_apps_disconnect", &[])).max_w(px(210.)).when(leaving, |el| el.opacity(0.5))
            .when(!leaving, |el| el.on_click(move |_, window, cx| {
                let (page, id) = (page.clone(), id.clone());
                confirm_disconnect(&ask, window, cx, move |cx| page.update(cx, |page, cx| page.disconnect(id.clone(), cx)));
            }));
        let (hangar, server) = (self.hangar.clone(), self.server.clone());
        let open = session.filter(|session| !matches!(session.state, SessionState::Closed | SessionState::Unknown)).map(|session| {
            let (target, label) = (session.session.clone(), tr_shared("outside_apps_open_session", &[]));
            div().id("outside-apps-open-session").debug_selector(|| "outside-apps-open-session".into()).role(Role::Button).aria_label(label.clone()).focusable().tab_stop(true)
                .relative().flex_1().h(px(50.)).rounded(px(14.)).cursor_pointer().focus_visible(|el| el.shadow(vec![stage::halo(theme::accent_focus(), 0., 2., 0.)]))
                .child(parts::button_face(parts::Look::Go, label))
                // Fora do `listener`: fechar as Configurações avisa esta página.
                .on_click(move |_, window, cx| { let _ = hangar.update(cx, |hangar, cx| {
                    hangar.close_settings(window, cx);
                    // O nome sem máquina é da principal, que pode não ser a da tela.
                    hangar.open_session_mention_target(&target, Some(&server), window, cx);
                }); })
        });
        let inner = width - 2. * CARD_PAD - 2.;
        card().p(px(CARD_PAD)).flex().flex_col()
            .child(card_title(tr_shared("outside_apps_idea_title", &[("app", &name)]), 20.))
            .child(div().mt(px(5.)).text_size(px(14.5)).line_height(px(21.)).text_color(theme::muted()).whitespace_normal().child(tr_shared("outside_apps_idea_body", &[("app", &name)])))
            .child(div().mt(px(10.)).child(route::Route { kind: app.kind, name, session: session.cloned(), width: inner }))
            .child(item)
            .child(div().mt(px(14.)).flex().gap(px(11.)).child(disconnect).children(open))
    }

    /// Pedidos prontos: tocar copia, para colar na conversa do app.
    fn examples(&self, app: &ConnectedApp, cx: &mut Context<Self>) -> Div {
        let rows = EXAMPLES.into_iter().enumerate().map(|(index, key)| {
            let (text, copied) = (tr_shared(key, &[]), self.copied == Some(index));
            let example = text.clone();
            div().id(("outside-apps-example", index)).role(Role::Button).aria_label(text.clone()).focusable().tab_stop(true).min_h(px(48.)).px(px(CARD_PAD)).py(px(11.))
                .border_t_1().border_color(theme::border()).flex().items_center().gap(px(12.)).cursor_pointer().hover(|el| el.bg(theme::hover())).focus_visible(|el| el.bg(theme::hover()))
                .on_click(cx.listener(move |this, _, _, cx| this.copy_example(index, example.clone(), cx)))
                .child(div().flex_1().min_w_0().text_size(px(14.)).line_height(px(20.)).whitespace_normal().child(text))
                .when(copied, |el| el.child(div().flex_shrink_0().text_size(px(13.)).text_color(theme::success_text()).child(tr_shared("outside_apps_example_copied", &[]))))
                .child(if copied { chrome::small_icon(IconName::Check, 16., theme::success_text()) } else { chrome::small_icon(IconName::Copy, 16., theme::muted()) })
        }).collect::<Vec<_>>();
        card().flex().flex_col().child(card_title(tr_shared("outside_apps_examples_title", &[("app", &app.name())]), 15.).px(px(CARD_PAD)).py(px(14.))).children(rows)
    }

    fn notes(&mut self, app: &ConnectedApp, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let input = self.draft(&app.id, window, cx);
        let (busy, empty) = (self.noting.is_some(), input.read(cx).value().trim().is_empty());
        let title = tr_shared("outside_apps_notes_title", &[("app", &app.name())]);
        let (id, failed) = (app.id.clone(), self.note_failed.as_ref().filter(|(at, _)| *at == app.id).map(|(_, text)| text.clone()));
        let rows = app.notes.iter().map(|note| self.note(&app.id, note, cx)).collect::<Vec<_>>();
        card().flex().flex_col()
            .child(div().px(px(CARD_PAD)).pt(px(14.)).pb(px(16.)).flex().flex_col()
                .child(card_title(title.clone(), 15.))
                .child(div().mt(px(2.)).text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(tr_shared("outside_apps_notes_hint", &[])))
                .child(div().mt(px(11.)).px(px(4.)).py(px(3.)).rounded(px(10.)).border_1().border_color(theme::border_strong()).bg(theme::inset()).text_size(px(14.))
                    .child(Textarea::new(&input).appearance(false).aria_label(title)))
                .children(failed.map(|text| vault::field_error("outside-apps-note-error", text).mt(px(8.))))
                .child(div().mt(px(10.)).flex().justify_end().child(Button::new("outside-apps-leave-note").primary().small().loading(busy).disabled(busy || empty)
                    .label(tr_shared("outside_apps_notes_leave", &[])).on_click(cx.listener(move |this, _, window, cx| this.leave_note(id.clone(), window, cx))))))
            .children(rows)
    }

    fn note(&self, app: &str, note: &rules::Note, cx: &mut Context<Self>) -> Stateful<Div> {
        let read = note.read_at.is_some();
        let state = tr_shared(if read { "outside_apps_notes_read" } else { "outside_apps_notes_unread" }, &[]);
        let from = note.from.as_ref().map(|session| tr_shared("outside_apps_notes_from", &[("session", session)]));
        let removing = self.removing.as_deref() == Some(note.id.as_str());
        let (app, id) = (app.to_owned(), note.id.clone());
        let remove = tr_shared("outside_apps_notes_remove", &[]);
        div().id(SharedString::from(format!("outside-apps-note-{}", note.id))).role(Role::ListItem)
            .aria_label([Some(note.text.clone()), Some(state.clone()), from.clone()].into_iter().flatten().collect::<Vec<_>>().join(". "))
            .pl(px(CARD_PAD)).pr(px(14.)).py(px(11.)).border_t_1().border_color(theme::border()).flex().items_start().gap(px(10.)).when(removing, |el| el.opacity(0.5))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                .child(div().text_size(px(14.)).line_height(px(20.)).whitespace_normal().child(note.text.clone()))
                .child(div().flex().flex_wrap().gap(px(7.)).text_size(px(12.5)).text_color(theme::muted())
                    .child(div().text_color(if read { theme::success_text() } else { theme::accent_text() }).child(state)).children(from.map(|from| div().child(from)))))
            .child(chrome::icon_button(SharedString::from(format!("outside-apps-note-remove-{}", note.id)), IconName::Trash, remove, cx).disabled(self.removing.is_some())
                .on_click(cx.listener(move |this, _, _, cx| this.remove_note(app.clone(), id.clone(), cx))))
    }
}

impl Render for OutsidePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = div().id("outside-apps-page").debug_selector(|| "outside-apps-page".into()).w_full().flex().flex_col().gap(px(14.)).text_color(theme::text());
        if self.outdated { return page.child(settings_alert_banner(theme::Alert::Info, tr_shared("outside_apps_outdated", &[("machine", &self.machine)]))); }
        let unread = self.unread.then(|| vault::alert_banner("outside-apps-unread", tr_shared("outside_apps_load_failed", &[])));
        let Some(view) = self.view.clone() else {
            return match unread {
                Some(unread) => page.child(unread).child(div().flex().child(Button::new("outside-apps-retry").outline().small().label(tr_shared("outside_apps_retry", &[]))
                    .on_click(cx.listener(|this, _, _, cx| { this.unread = false; this.watch(cx); cx.notify(); })))),
                None => page.child(loading()),
            };
        };
        let width = page_column_width(f32::from(window.viewport_size().width));
        let strays = self.strays.iter().map(|stray| self.stray(stray, cx)).collect::<Vec<_>>();
        let page = page.children(unread)
            .when(view.fault, |el| el.child(vault::alert_banner("outside-apps-fault", tr_shared("outside_apps_fault", &[]))))
            .when(self.action_failed, |el| el.child(vault::alert_banner("outside-apps-action-error", tr_shared("outside_apps_action_failed", &[]))))
            .when(view.address.is_none() && !view.fault, |el| el.child(self.need_connect()))
            .children(strays);
        let Some(app) = self.shown().cloned() else { return page.child(self.intro(&view, width, cx)).children(self.host_line()) };
        let beside = width >= SIDE_BY_SIDE;
        let right = if beside { width - LIST - GAP } else { width };
        let list = div().flex_shrink_0().flex().flex_col().gap(px(10.)).map(|el| if beside { el.w(px(LIST)) } else { el.w_full() })
            .child(card().child(self.list(&view, false, cx))).children(self.host_line());
        let cards = div().flex().flex_col().gap(px(14.)).min_w_0().map(|el| if beside { el.w(px(right)) } else { el.w_full() })
            .child(self.app_card(&app, right, cx)).children(self.history(&app, window, cx)).child(self.examples(&app, cx)).child(self.notes(&app, window, cx));
        page.child(div().flex().gap(px(GAP)).map(|el| if beside { el.items_start() } else { el.flex_col() }).child(list).child(cards))
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;
    use ::gpui::{Modifiers, TestAppContext, VisualTestContext, size};

    struct Host(Entity<OutsidePage>);
    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { div().size_full().child(self.0.clone()) }
    }

    pub(in crate::app::outside_apps) fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| { let _ = window.draw(cx); });
    }

    pub(in crate::app::outside_apps) fn show(view: OutsideView, cx: &mut TestAppContext) -> (Entity<OutsidePage>, &mut VisualTestContext) {
        cx.update(|cx| { gpui_kit::init(cx); cx.set_reduce_motion(true); });
        let mut page = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = preview::page(view, window, cx);
            page = Some(view.clone());
            let host = cx.new(|_| Host(view));
            gpui_kit::component::Root::new(host, window, cx)
        });
        cx.simulate_resize(size(px(1280.), px(1600.)));
        draw(cx);
        (page.unwrap(), cx)
    }

    #[test]
    fn every_app_has_a_line_and_another_one_is_always_offered() {
        let keys = |apps: &[Kind]| lines(&preview::view(apps, None)).iter().map(|(entry, app)| (entry.kind, app.is_some())).collect::<Vec<_>>();
        assert_eq!(keys(&[]).len(), 5);
        assert_eq!(keys(&[Kind::Muse])[0], (Kind::Muse, true));
        assert_eq!(keys(&[Kind::Other, Kind::Other])[4..], [(Kind::Other, true), (Kind::Other, true), (Kind::Other, false)]);
    }

    #[test]
    fn the_machine_stays_out_of_the_session_name() {
        assert_eq!((session_name("vps::precos"), session_name("precos")), ("precos".to_owned(), "precos".to_owned()));
    }

    #[::gpui::test]
    fn without_apps_a_line_opens_the_stage_on_its_steps(cx: &mut TestAppContext) {
        let (page, cx) = show(preview::view(&[], None), cx);
        let at = cx.debug_bounds("outside-apps-line-claude").expect("linha do Claude").center();
        cx.simulate_click(at, Modifiers::default());
        draw(cx);
        assert!(cx.debug_bounds("outside-apps").is_some() && page.read_with(cx, |page, _| page.connecting));
    }

    #[::gpui::test]
    fn the_main_machine_is_named_only_when_there_is_another_one(cx: &mut TestAppContext) {
        for apps in [&[][..], &[Kind::Muse][..]] {
            let (page, cx) = show(preview::view(apps, None), cx);
            assert!(cx.debug_bounds("outside-apps-host").is_some());
            page.update(cx, |page, cx| { page.several = false; cx.notify(); });
            draw(cx);
            assert!(cx.debug_bounds("outside-apps-host").is_none());
        }
    }

    #[::gpui::test]
    fn an_app_left_on_another_machine_has_its_own_line(cx: &mut TestAppContext) {
        let (page, cx) = show(preview::view(&[], None), cx);
        assert!(cx.debug_bounds("outside-apps-stray").is_none());
        page.update(cx, |page, cx| { page.strays.push(preview::stray(Kind::Muse)); cx.notify(); });
        draw(cx);
        assert!(cx.debug_bounds("outside-apps-stray").is_some());
        page.update(cx, |page, cx| { page.look_for_strays(Vec::new(), cx); cx.notify(); });
        draw(cx);
        assert!(cx.debug_bounds("outside-apps-stray").is_none(), "a máquina saiu da lista da pessoa");
    }

    #[::gpui::test]
    fn a_closed_session_has_nothing_to_open(cx: &mut TestAppContext) {
        let mut view = preview::view(&[Kind::Muse], None);
        view.apps[0].opened = vec![OpenedSession { session: "precos".into(), state: SessionState::Closed, delivered: false }];
        let (page, cx) = show(view.clone(), cx);
        assert!(cx.debug_bounds("outside-apps-open-session").is_none());
        view.apps[0].opened[0].state = SessionState::Working;
        page.update(cx, |page, cx| { page.receive(Ok(view), cx); });
        draw(cx);
        assert!(cx.debug_bounds("outside-apps-open-session").is_some());
    }
}
