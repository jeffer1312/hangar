//! O palco de conectar um app, no diálogo da máquina principal: escolher, os três passos, autorizar e conectado.
use super::*;
use super::main_machine::{RADIUS, TITLE, WIDTH, bands};
use gpui_kit::component::{WindowExt, dialog::DialogId};
use parts::{Look, StepEnd};
use scene::{CAPS, Flow, Scene, Step, lands};
use stage::Clock;

/// Quanto a tela ainda se mexe sozinha depois do último toque, e enquanto a ligação anda, em segundos.
const LIVELY: f32 = 20.;
const LIVELY_LINKING: f32 = 120.;
/// Daqui em diante a tela diz que o app ainda não terminou.
const SLOW: f32 = 20.;
/// Quanto "Copiado" fica no botão de copiar de novo.
const COPIED_FOR: f32 = 1.6;

/// Abre o palco. `kind`: o app já escolhido na página, que vai direto aos passos.
pub(super) fn open(page: &Entity<OutsidePage>, kind: Option<Kind>, window: &mut Window, cx: &mut App) {
    page.update(cx, |page, cx| page.stage_opened(cx));
    let view = cx.new(|cx| Connector::new(page.clone(), window, cx));
    if let Some(kind) = kind { view.update(cx, |connector, cx| connector.direct(kind, cx)); }
    show(view, window, cx);
}

/// O clique fora não fecha: quem volta do outro app clica na janela, e isso cancelaria a ligação. O Esc e o X fecham.
pub(super) fn show(view: Entity<Connector>, window: &mut Window, cx: &mut App) {
    let shown = view.clone();
    let dialog = window.open_dialog(cx, move |dialog, _, _| {
        let closing = shown.clone();
        popup::dialog_rounded(dialog, RADIUS).w(px(WIDTH)).p_0().centered().overlay_closable(false).close_button(false).on_ok(enter_to_focused)
            .on_close(move |_, _, cx| closing.update(cx, |connector, cx| connector.left(cx))).child(shown.clone())
    });
    let first = view.update(cx, |connector, _| {
        connector.dialog = Some(dialog);
        if connector.flow.step == Step::Choose { connector.focus[0].clone() } else { connector.button.clone() }
    });
    // O diálogo toma o foco ao abrir; a lista vem depois dele.
    window.defer(cx, move |window, cx| window.focus(&first, cx));
}

/// O que o botão grande faz.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Act { Nothing, Start, Copy, Open, Allow, Close, Connect }

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Foot { pub act: Act, look: Look, label: String }

/// O que fica entre o título e o botão.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Panel { Apps, Steps, Caps, Asks, Empty }

pub(super) struct Connector {
    page: Entity<OutsidePage>,
    /// A máquina principal, por onde o app entra.
    machine: String,
    dialog: Option<DialogId>,
    pub(super) flow: Flow,
    /// O último pedido visto, para a frase que está saindo não mudar.
    asks: Vec<Ask>,
    /// Como "Outro app" se apresentou.
    other: Option<String>,
    /// Sem o Hangar Connect não há endereço para dar ao app.
    unreachable: bool,
    /// O id do que acabou de conectar: a página abre nele.
    connected: Option<String>,
    again: Option<f32>,
    /// `None`: nada a fazer além do que já está ao lado ou na lista.
    pub(super) foot: Option<Foot>,
    foot_before: Option<Foot>,
    foot_at: f32,
    pressed_at: f32,
    opened: Instant,
    /// Hora parada, das prévias e dos testes.
    pub(super) frozen: Option<f32>,
    /// O relógio do que se mexe sozinho anda só até `lively`: tela esquecida aberta não gasta quadro.
    ambient: f32,
    frame_at: f32,
    lively: f32,
    focus: Vec<FocusHandle>,
    button: FocusHandle,
    scroll: ScrollHandle,
    wake: Option<Task<()>>,
    closed: bool,
    _subscriptions: [Subscription; 2],
}

impl Connector {
    pub(super) fn new(page: Entity<OutsidePage>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let count = rules::catalog().len();
        let _subscriptions = [
            // Cada leitura redesenha: sem movimento, é ela que faz a tela andar.
            cx.observe(&page, |_, _, cx| cx.notify()),
            // Os quadros param com a janela sem foco; na volta é preciso pedir o primeiro.
            cx.observe_window_activation(window, |_, _, cx| cx.notify()),
        ];
        Self {
            machine: page.read(cx).machine.clone(), page, dialog: None, flow: Flow::new(count), asks: Vec::new(), other: None, unreachable: false, connected: None, again: None, foot: None, foot_before: None,
            foot_at: 0., pressed_at: -1., opened: Instant::now(), frozen: None, ambient: 0., frame_at: 0., lively: LIVELY,
            focus: (0..count).map(|_| cx.focus_handle().tab_stop(true)).collect(), button: cx.focus_handle().tab_stop(true), scroll: ScrollHandle::new(), wake: None,
            closed: false, _subscriptions,
        }
    }

    fn clock(&self, cx: &App) -> Clock {
        Clock { now: self.frozen.unwrap_or_else(|| self.opened.elapsed().as_secs_f32()), still: self.frozen.is_none() && !chrome::motion_allowed(cx) }
    }

    fn entry(&self) -> Option<&'static Entry> { self.flow.picked().map(|index| &rules::catalog()[index]) }

    fn name(&self) -> String {
        let Some(entry) = self.entry() else { return String::new() };
        self.other.clone().filter(|name| entry.kind == Kind::Other && !name.is_empty()).unwrap_or_else(|| entry.name())
    }

    fn touched(&mut self, now: f32, cx: &mut Context<Self>) { self.lively = self.lively.max(now + LIVELY); cx.notify(); }

    /// Um redesenho daqui a `secs`: sem movimento nada mais acordaria a tela.
    fn wake_in(&mut self, secs: f32, cx: &mut Context<Self>) {
        self.wake = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs_f32(secs)).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        }));
    }

    // ---- Toques ----

    pub(super) fn pick(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.flow.step != Step::Choose { return; }
        let now = self.clock(cx).now;
        self.flow.pick(index, now);
        self.page.update(cx, |page, _| page.failed = None);
        self.touched(now, cx);
    }

    /// A página já disse o app: o palco abre nos passos dele, sem passar pela escolha.
    pub(super) fn direct(&mut self, kind: Kind, cx: &mut Context<Self>) {
        let Some(index) = rules::catalog().iter().position(|entry| entry.kind == kind) else { return };
        self.pick(index, cx);
        self.start(cx);
        self.flow.before = None;
    }

    pub(super) fn start(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.entry() else { return };
        let now = self.clock(cx).now;
        self.flow.start(now);
        (self.pressed_at, self.again, self.other, self.connected) = (now, None, None, None);
        self.page.update(cx, |page, cx| page.open_window(entry.kind, cx));
        self.touched(now, cx);
    }

    fn address(&self, cx: &App) -> Option<String> { self.page.read(cx).view.as_ref()?.address.clone() }

    pub(super) fn copy(&mut self, cx: &mut Context<Self>) {
        let (Some(entry), Some(address)) = (self.entry(), self.address(cx)) else { return };
        cx.write_to_clipboard(ClipboardItem::new_string(entry.copy_text(&address)));
        let now = self.clock(cx).now;
        if self.flow.copied.is_some() {
            self.again = Some(now);
            self.wake_in(COPIED_FOR, cx);
        } else { self.flow.copied = Some(now); }
        self.touched(now, cx);
    }

    fn open_app(&mut self, cx: &mut Context<Self>) {
        let (Some(entry), Some(address)) = (self.entry(), self.address(cx)) else { return };
        let Some(link) = entry.link(&address) else { return };
        cx.open_url(&link);
        let now = self.clock(cx).now;
        // Aqui abrir é o primeiro passo; nos outros, a pessoa já copiou.
        if entry.handoff == Handoff::Open { self.flow.copied.get_or_insert(now); }
        self.touched(now, cx);
    }

    fn answer(&mut self, ids: Vec<String>, allow: bool, cx: &mut Context<Self>) {
        let now = self.clock(cx).now;
        self.pressed_at = now;
        self.page.update(cx, |page, cx| if page.pending.is_none() { page.answer(ids, allow, cx); });
        self.touched(now, cx);
    }

    fn press(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.foot.as_ref().map(|foot| foot.act) {
            Some(Act::Start) => self.start(cx),
            Some(Act::Copy) => self.copy(cx),
            Some(Act::Open) => self.open_app(cx),
            Some(Act::Allow) => self.answer(self.asks.iter().map(|ask| ask.id.clone()).collect(), true, cx),
            Some(Act::Close) => self.close(window, cx),
            Some(Act::Connect) => {
                self.close(window, cx);
                let (hangar, server) = { let page = self.page.read(cx); (page.hangar.clone(), page.server.clone()) };
                let _ = hangar.update(cx, |hangar, cx| hangar.open_connect_of(&server, window, cx));
            }
            Some(Act::Nothing) | None => {}
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(dialog) = self.dialog { window.close_dialog_by_id(dialog, cx); }
        self.left(cx);
    }

    /// O diálogo saiu, pelo botão, pelo X ou pelo Esc.
    fn left(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.closed, true) { return; }
        let abandoned = !matches!(self.flow.step, Step::Choose | Step::Done);
        let connected = self.connected.take();
        self.page.update(cx, |page, cx| page.stage_closed(abandoned, connected, cx));
    }

    /// Setas andam pela lista.
    fn move_focus(&self, by: isize, window: &mut Window, cx: &mut App) {
        let at = self.focus.iter().position(|focus| focus.is_focused(window));
        let next = at.map_or(0, |at| (at as isize + by).clamp(0, self.focus.len() as isize - 1) as usize);
        window.focus(&self.focus[next], cx);
        self.scroll.scroll_to_item(next);
    }

    // ---- Leitura ----

    /// O que a última leitura muda na tela.
    fn hear(&mut self, clock: Clock, cx: &mut Context<Self>) {
        let (view, pending, failed) = { let page = self.page.read(cx); (page.view.clone(), page.pending, page.failed) };
        if failed == Some(Pending::Opening) && self.flow.step == Step::Steps { self.flow.give_up(clock.now); }
        let Some(view) = view else { return };
        self.unreachable = view.address.is_none() && self.flow.step != Step::Done;
        // Até a espera abrir, a leitura é de antes dela e diria que o tempo acabou.
        if pending == Some(Pending::Opening) || self.flow.step == Step::Choose { return; }
        let Some(kind) = self.entry().map(|entry| entry.kind) else { return };
        let phase = rules::phase(&view, kind);
        let window = view.window.as_ref().filter(|window| window.kind == kind);
        if phase == Phase::Allow { self.asks = view.requests.clone(); }
        if let Some(app) = window.and_then(|window| window.app_id.as_ref()).and_then(|id| view.apps.iter().find(|app| app.id == *id)) {
            (self.other, self.connected) = (Some(app.name.clone()), Some(app.id.clone()));
        } else if phase == Phase::Allow { self.other = self.asks.first().filter(|_| self.asks.len() == 1).map(|ask| ask.name.clone()); }
        let found = window.is_some_and(|window| window.stage == rules::Stage::Found);
        if self.flow.feed(phase, found, clock) {
            self.lively = self.lively.max(clock.now + if self.flow.step == Step::Linking { LIVELY_LINKING } else { LIVELY });
            if self.flow.step == Step::Linking { self.wake_in(SLOW, cx); }
            if self.flow.step == Step::Done { self.lively = clock.now + 2.5; }
        }
    }

    /// Passa o tempo de quadro em quadro até `until`, com a leitura que está na página.
    #[cfg(debug_assertions)]
    pub(super) fn play(&mut self, until: f32, cx: &mut Context<Self>) {
        let mut now = self.frozen.unwrap_or_default();
        while now < until {
            now += 1. / 60.;
            self.frozen = Some(now);
            let clock = self.clock(cx);
            self.hear(clock, cx);
        }
        // Com a hora parada, a troca do botão ficaria no primeiro quadro.
        self.foot = self.current_foot(None);
    }

    fn slow(&self, clock: Clock) -> bool { self.flow.granted.is_some_and(|at| clock.now >= at + SLOW) }

    // ---- Textos ----

    fn texts(&self, step: Step, clock: Clock) -> (String, String) {
        let name = self.name();
        let app: &[(&str, &str)] = &[("app", &name)];
        let text = |title: &str, body: &str| (tr_shared(title, app), tr_shared(body, app));
        if self.unreachable { return (tr_shared("outside_apps_need_connect_title", &[]), tr_shared("outside_apps_need_connect_body", &[("machine", &self.machine)])); }
        match step {
            Step::Choose => text("outside_apps_intro_title", "outside_apps_intro_body"),
            Step::Steps if self.entry().is_some_and(|entry| entry.handoff == Handoff::Open) => text("outside_apps_steps_title", "outside_apps_steps_body_open"),
            Step::Steps => text("outside_apps_steps_title", "outside_apps_steps_body"),
            Step::Allow if self.asks.len() > 1 => text("outside_apps_allow_title", "outside_apps_allow_many"),
            Step::Allow => (tr_shared("outside_apps_allow_title", app), tr_shared("outside_apps_allow_body", &[("code", self.code())])),
            Step::Linking if self.slow(clock) => text("outside_apps_linking_title", "outside_apps_linking_slow"),
            Step::Linking => text("outside_apps_linking_title", "outside_apps_linking_body"),
            Step::Done => text("outside_apps_done_title", "outside_apps_done_body"),
            Step::Declined => text("outside_apps_declined_title", "outside_apps_declined_body"),
            Step::Expired => text("outside_apps_expired_title", "outside_apps_expired_body"),
        }
    }

    fn code(&self) -> &str { self.asks.first().map(|ask| ask.code.as_str()).unwrap_or_default() }

    /// Como o app está, ao lado dele no palco.
    fn status(&self) -> String {
        let name = self.name();
        let app: &[(&str, &str)] = &[("app", &name)];
        tr_shared(match self.flow.step {
            Step::Allow => "outside_apps_state_asking",
            Step::Linking => "outside_apps_linking_title",
            Step::Done => "outside_apps_connected",
            Step::Steps if self.flow.found.is_some() => "outside_apps_step_found",
            Step::Steps if self.flow.copied.is_some() => "outside_apps_step_waiting",
            _ => "outside_apps_state_missing",
        }, app)
    }

    fn title(&self, clock: Clock) -> Stateful<Div> {
        let block = |step: Step, shown: f32, from: f32| {
            let (title, body) = self.texts(step, clock);
            // O código é o que a pessoa compara: em destaque no meio da frase, em qualquer idioma.
            let code = if step == Step::Allow && self.asks.len() == 1 && !self.code().is_empty() { body.rfind(self.code()).map(|at| at..at + self.code().len()) } else { None };
            let style = HighlightStyle { color: Some(theme::text()), font_weight: Some(FontWeight::BOLD), ..Default::default() };
            let body = StyledText::new(body).with_highlights(code.map(|code| (code, style)));
            parts::headline(title, body).absolute().left(px(24.)).right(px(24.)).top(px((1. - shown) * from)).opacity(shown)
        };
        let leaving = 1. - clock.run(self.flow.step_at, SHOW.lasting(200));
        let (title, body) = self.texts(self.flow.step, clock);
        // A etapa é anunciada a cada troca.
        div().id("outside-apps-step").role(Role::Status).aria_label(format!("{title}. {body}")).relative().h(px(TITLE)).flex_shrink_0()
            .children(self.flow.before.filter(|_| leaving > 0.01).map(|before| block(before, leaving, -8.)))
            .child(block(self.flow.step, clock.run(self.flow.step_at + 0.15, SHOW), 8.))
    }

    // ---- As listas ----

    fn panel(&self, step: Step) -> Panel {
        match step {
            _ if self.unreachable => Panel::Empty,
            Step::Choose => Panel::Apps,
            // Recusado ou vencido, os passos voltam ao começo: é o que a nova tentativa faz.
            Step::Steps | Step::Declined | Step::Expired => Panel::Steps,
            Step::Allow if self.asks.len() > 1 => Panel::Asks,
            Step::Allow | Step::Linking | Step::Done => Panel::Caps,
        }
    }

    fn panel_list(&self, panel: Panel, clock: Clock, shown: f32, connected: &[bool], busy: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let list = |id: &'static str| div().id(id).absolute().inset_0().px(px(26.)).opacity(shown).overflow_y_scroll().flex().flex_col();
        match panel {
            Panel::Apps => list("outside-apps-list").role(Role::RadioGroup).aria_label(tr_shared("outside_apps_pick", &[])).track_scroll(&self.scroll)
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    let by = match event.keystroke.key.as_str() { "up" => -1, "down" => 1, _ => return };
                    this.move_focus(by, window, cx);
                    cx.stop_propagation();
                }))
                .children((0..self.focus.len()).map(|index| self.app_row(index, clock, connected[index], cx)).collect::<Vec<_>>()),
            Panel::Steps => list("outside-apps-steps").role(Role::List).pt(px(10.)).children((0..3).map(|index| self.step_row(index, clock)).collect::<Vec<_>>()),
            Panel::Caps => list("outside-apps-caps").role(Role::List).children((0..CAPS.len()).map(|index| self.cap_row(index, clock)).collect::<Vec<_>>()),
            Panel::Asks => list("outside-apps-asks").role(Role::List).children(self.asks.iter().map(|ask| self.ask_row(ask, busy, cx)).collect::<Vec<_>>()),
            Panel::Empty => list("outside-apps-empty"),
        }
    }

    fn app_row(&self, index: usize, clock: Clock, connected: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let (entry, pick) = (&rules::catalog()[index], self.flow.picks[index]);
        let (name, place) = (entry.name(), tr_shared(entry.kind.place_key(), &[]));
        let shown = clock.run(1.25 + index as f32 * 0.06, RISE);
        let marked = pick.value(clock, 30, SHOW.lasting(180));
        let seal = tr_shared("outside_apps_connected", &[]);
        let said = if connected { format!("{name}. {seal}. {place}") } else { format!("{name}. {place}") };
        row(SharedString::from(format!("outside-apps-row-{}", entry.kind.key()))).role(Role::RadioButton).aria_toggled(if pick.on { Toggled::True } else { Toggled::False })
            .aria_label(said).track_focus(&self.focus[index]).top(px((1. - shown) * 12.)).opacity(shown)
            .when(self.flow.step == Step::Choose, |el| el.cursor_pointer().hover(|el| el.bg(theme::hover())).on_click(cx.listener(move |this, _, _, cx| this.pick(index, cx))))
            .focus_visible(|el| el.border_color(theme::accent_focus()))
            .when(marked > 0.01, |el| el.child(parts::row_mark(marked)))
            .child(div().w(px(26.)).flex_shrink_0().flex().justify_center().child(logo(entry.kind, if entry.kind == Kind::Other { 44. } else { 26. }, 7., theme::body_text())))
            .child(row_text(name, place))
            .when(connected, |el| el.child(parts::good_pill(seal)))
            .child(div().relative().size(px(22.)).flex_shrink_0().child(parts::radio(1., pick.value(clock, 50, SHOW.lasting(150)), pick.spring(clock, 0.05, 0.45))))
    }

    /// Um passo: ícone, título, a frase de antes, a de enquanto e a de pronto. `more`: a segunda linha, com a primeira ainda à vista.
    fn step_row(&self, index: usize, clock: Clock) -> Stateful<Div> {
        let name = self.name();
        let args: &[(&str, &str)] = &[("app", &name), ("machine", &self.machine)];
        let text = |key: &str| tr_shared(key, args);
        let (handoff, kind) = self.entry().map_or((Handoff::Message, Kind::Other), |entry| (entry.handoff, entry.kind));
        let opens = handoff == Handoff::Open;
        let Flow { copied, found, granted, .. } = self.flow;
        let (icon, title, hint, done_text, start, end) = match index {
            0 => match handoff {
                Handoff::Message => (IconName::Copy, "outside_apps_step_copy_message", "outside_apps_step_copy_hint", "outside_apps_step_copied", Some(self.flow.joined.at), copied),
                Handoff::Address => (IconName::Copy, "outside_apps_step_copy_address", "outside_apps_step_address_hint", "outside_apps_step_copied", Some(self.flow.joined.at), copied),
                Handoff::Open => (IconName::ExternalLink, "outside_apps_step_open", "outside_apps_step_open_hint", "outside_apps_step_opened", Some(self.flow.joined.at), copied),
            },
            1 => {
                let hint = match (handoff, kind) {
                    (Handoff::Open, _) => "outside_apps_step_add_hint",
                    (Handoff::Message, _) => "outside_apps_step_paste_hint",
                    (Handoff::Address, Kind::Chatgpt) => "outside_apps_step_paste_chatgpt",
                    (Handoff::Address, _) => "outside_apps_step_paste_other",
                };
                (if opens { IconName::Plus } else { IconName::MessageCircle }, if opens { "outside_apps_step_add" } else { "outside_apps_step_paste" }, hint,
                    "outside_apps_step_found", copied.map(|at| at + 0.15), found)
            }
            _ => (IconName::Lock, "outside_apps_step_allow", "outside_apps_step_allow_hint", "outside_apps_step_allow_hint", found.map(|at| at + 0.15), granted),
        };
        let active = matches!(self.flow.step, Step::Steps | Step::Allow);
        let now = if active { clock.since(start, SHOW.lasting(200)) } else { 0. };
        let done = clock.since(end, SHOW.lasting(300));
        let grown = end.map_or(0., |end| clock.spring(if index == 0 { self.again.unwrap_or(end) } else { end }, 0.5));
        let end_look = StepEnd::good();
        // Quem cola nos ajustes do app ainda precisa saber onde enquanto espera: a espera vai numa linha a mais.
        let waits = if index == 1 { now * (1. - done) } else { 0. };
        let stays = index != 1 || handoff != Handoff::Message;
        let enter = clock.run(self.flow.joined.at + 0.25 + 0.07 * index as f32, RISE);
        let line = |key: &str, shown: f32, top: f32, color: Hsla| div().absolute().left_0().right_0().top(px(top)).truncate().opacity(shown).text_color(color).child(text(key));
        let said = if end.is_some() { text(done_text) } else if waits > 0. && !stays { text("outside_apps_step_waiting") } else { text(hint) };
        div().id(("outside-apps-step", index)).role(Role::ListItem).aria_label(format!("{}. {said}", text(title))).relative().top(px((1. - enter) * 14.)).opacity(enter)
            .h(px(72.)).flex_shrink_0().pl(px(8.)).flex().gap(px(16.))
            .child(parts::step_mark(icon, end_look, now, done, grown))
            .when(index < 2, |el| el.child(parts::step_line(clock.since(end.map(|end| end + 0.05), SHOW.lasting(250)), end_look.ink)))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().truncate().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(text(title)))
                .child(div().relative().h(px(40.)).text_size(px(14.))
                    .child(line(hint, (1. - done) * if stays { 1. } else { 1. - now }, 0., theme::muted()))
                    .when(waits > 0.01, |el| el.child(line("outside_apps_step_waiting", waits, if stays { 19. } else { 0. }, if stays { theme::accent_text() } else { theme::muted() })))
                    .child(line(done_text, done, 0., end_look.ink))))
    }

    /// O que o app vai poder fazer. O certo fica verde quando a chave dele pousa no palco.
    fn cap_row(&self, index: usize, clock: Clock) -> Stateful<Div> {
        let (icon, title, hint) = CAPS[index];
        let (title, hint) = (tr_shared(title, &[]), tr_shared(hint, &[]));
        // Saindo da tela, a linha fica onde está.
        let enter = if self.flow.asked.on { clock.run(self.flow.asked.at + 0.15 + 0.06 * index as f32, RISE) } else { 1. };
        let landed = self.flow.granted.map(|at| lands(at, index)).filter(|at| clock.still || clock.now >= *at);
        let (on, grown) = (clock.since(landed, SHOW.lasting(200)), landed.map_or(0., |at| clock.spring(at, 0.45)));
        let side = 26. * (0.7 + 0.3 * grown);
        row(SharedString::from(format!("outside-apps-cap-{index}"))).role(Role::ListItem).aria_label(format!("{title}. {hint}")).top(px((1. - enter) * 12.)).opacity(enter)
            .child(chrome::small_icon(icon, 21., theme::body_text()))
            .child(row_text(title, hint))
            .child(div().relative().size(px(26.)).flex_shrink_0().rounded_full().bg(theme::text().opacity(0.07)).flex().items_center().justify_center()
                .child(chrome::small_icon(IconName::Check, 15., theme::faint()).opacity(1. - on))
                .when(on > 0.01, |el| el.child(div().absolute().left(px(13. - side / 2.)).top(px(13. - side / 2.)).size(px(side)).rounded_full().opacity(on)
                    .bg(theme::success().opacity(0.2)).flex().items_center().justify_center().child(chrome::small_icon(IconName::Check, 15., theme::success_text())))))
    }

    /// Com mais de um pedido, a pessoa reconhece o dela pelo código.
    fn ask_row(&self, ask: &Ask, busy: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let code = tr_shared("outside_apps_code", &[("code", &ask.code)]);
        let back = tr_shared("outside_apps_returns_to", &[("host", &ask.returns_to)]);
        let from = if ask.name.is_empty() { back } else { format!("{} · {back}", ask.name) };
        let id = ask.id.clone();
        let allow = tr_shared("outside_apps_allow", &[]);
        row(SharedString::from(format!("outside-apps-ask-{}", ask.id))).role(Role::ListItem).aria_label(format!("{code}. {from}"))
            .child(row_text(code.clone(), from))
            .child(Button::new(SharedString::from(format!("outside-apps-allow-{}", ask.id))).primary().small().label(allow.clone()).accessibility_label(format!("{allow}. {code}"))
                .disabled(busy).on_click(cx.listener(move |this, _, _, cx| this.answer(vec![id.clone()], true, cx))))
    }

    // ---- O rodapé ----

    fn current_foot(&self, pending: Option<Pending>) -> Option<Foot> {
        let name = self.name();
        let app: &[(&str, &str)] = &[("app", &name)];
        let foot = |act: Act, look: Look, key: &str| Some(Foot { act, look, label: tr_shared(key, app) });
        if self.unreachable { return foot(Act::Connect, Look::Go, "outside_apps_need_connect_open"); }
        let Some(entry) = self.entry() else { return foot(Act::Nothing, Look::Off, "outside_apps_pick") };
        let copy = if entry.handoff == Handoff::Message { "outside_apps_copy_message" } else { "outside_apps_copy_address" };
        match self.flow.step {
            Step::Choose => foot(Act::Start, Look::Go, "outside_apps_connect_app"),
            Step::Steps if pending == Some(Pending::Opening) => foot(Act::Nothing, Look::Busy, if entry.handoff == Handoff::Open { "outside_apps_open_app" } else { copy }),
            Step::Steps => match (entry.handoff, self.flow.copied.is_some()) {
                (Handoff::Open, false) => foot(Act::Open, Look::Go, "outside_apps_open_app"),
                (Handoff::Open, true) => foot(Act::Nothing, Look::Busy, "outside_apps_step_waiting"),
                (_, false) => foot(Act::Copy, Look::Go, copy),
                // Sem página conhecida, só resta copiar de novo, no botão ao lado.
                (_, true) => foot(Act::Open, Look::Go, "outside_apps_open_app").filter(|_| entry.has_page()),
            },
            Step::Allow if self.asks.len() > 1 => None,
            Step::Allow if matches!(pending, Some(Pending::Answering(_))) => foot(Act::Nothing, Look::Busy, "outside_apps_allow"),
            Step::Allow => foot(Act::Allow, Look::Go, "outside_apps_allow"),
            Step::Linking => foot(Act::Nothing, Look::Busy, "outside_apps_linking_title"),
            Step::Done => foot(Act::Close, Look::Next, "outside_apps_continue"),
            Step::Declined | Step::Expired => foot(Act::Start, Look::Go, "outside_apps_retry"),
        }
    }

    fn footer(&self, clock: Clock, error: Option<&str>, busy: bool, cx: &mut Context<Self>) -> Div {
        let shown = clock.run(self.foot_at, SHOW.lasting(200));
        let press = clock.bump(self.pressed_at - 0.06, 0.24);
        let button = self.foot.as_ref().map(|foot| {
            let enabled = foot.act != Act::Nothing;
            div().id("outside-apps-go").debug_selector(|| "outside-apps-go".into()).role(Role::Button).aria_label(foot.label.clone()).track_focus(&self.button)
                .relative().flex_1().h(px(50. - 2. * press)).mx(px(8. * press)).rounded(px(14.))
                .focus_visible(|el| el.shadow(vec![stage::halo(theme::accent_focus(), 0., 2., 0.)]))
                .children(self.foot_before.as_ref().filter(|_| shown < 0.99).map(|foot| parts::button_face(foot.look, foot.label.clone())))
                .child(parts::button_face(foot.look, foot.label.clone()).opacity(shown))
                .when(enabled, |el| el.cursor_pointer().on_click(cx.listener(|this, _, window, cx| this.press(window, cx))))
        });
        let name = self.name();
        let handed = self.flow.step == Step::Steps && !self.unreachable && self.flow.copied.is_some();
        let side = self.entry().filter(|_| handed).map(|entry| if entry.handoff == Handoff::Open {
            parts::side_button("outside-apps-reopen", tr_shared("outside_apps_open_app", &[("app", &name)])).on_click(cx.listener(|this, _, _, cx| this.open_app(cx)))
        } else {
            let fresh = self.again.is_some_and(|at| clock.now < at + COPIED_FOR);
            parts::side_button("outside-apps-again", tr_shared(if fresh { "outside_apps_step_copied" } else { "outside_apps_copy_again" }, &[]))
                .on_click(cx.listener(|this, _, _, cx| this.copy(cx)))
        });
        let hint = match self.flow.step {
            _ if self.unreachable => None,
            Step::Choose | Step::Steps => Some("outside_apps_find_later"),
            Step::Done => Some("outside_apps_done_hint"),
            _ => None,
        };
        let decline = (self.flow.step == Step::Allow && !self.unreachable).then(|| {
            let label = tr_shared("outside_apps_decline", &[]);
            div().id("outside-apps-decline").debug_selector(|| "outside-apps-decline".into()).role(Role::Button).aria_label(label.clone()).focusable().tab_stop(true)
                .px(px(14.)).py(px(3.)).rounded(px(8.)).text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(theme::body_text())
                .focus_visible(|el| el.bg(theme::hover())).opacity(if busy { 0.5 } else { 1. }).child(label)
                .when(!busy, |el| el.cursor_pointer().hover(|el| el.bg(theme::hover()))
                    .on_click(cx.listener(|this, _, _, cx| this.answer(this.asks.iter().map(|ask| ask.id.clone()).collect(), false, cx))))
        });
        div().flex_shrink_0().px(px(26.)).pb(px(22.)).flex().flex_col().text_center().opacity(clock.run(if self.flow.joined.on { 0.3 } else { 1.5 }, SHOW))
            .child(div().h(px(50.)).flex().items_center().gap(px(10.)).children(side).children(button))
            .children(error.map(|error| div().id("outside-apps-error").debug_selector(|| "outside-apps-error".into()).role(Role::Alert).mt(px(10.)).text_size(px(13.))
                .text_color(theme::danger_text()).whitespace_normal().child(error.to_owned())))
            .map(|el| match (decline, hint) {
                (Some(decline), _) => el.child(div().mt(px(7.)).flex().justify_center().child(decline)),
                (None, Some(hint)) => el.child(div().mt(px(12.)).text_size(px(13.)).text_color(theme::faint()).whitespace_normal().child(tr_shared(hint, &[]))),
                (None, None) => el,
            })
    }
}

/// Uma linha da lista, como as da máquina principal.
fn row(id: SharedString) -> Stateful<Div> {
    let selector = id.to_string();
    div().id(id).debug_selector(move || selector).relative().mb(px(8.)).min_h(px(58.)).px(px(15.)).py(px(8.)).flex_shrink_0().rounded(px(14.))
        .border_1().border_color(theme::border()).bg(theme::text().opacity(0.035)).flex().items_center().gap(px(13.))
}

fn row_text(name: String, hint: String) -> Div {
    div().flex_1().min_w_0().flex().flex_col()
        .child(div().truncate().text_size(px(15.)).line_height(px(20.)).font_weight(FontWeight::SEMIBOLD).child(name))
        .child(div().text_size(px(13.)).line_height(px(19.)).text_color(theme::muted()).whitespace_normal().child(hint))
}

impl Render for Connector {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let clock = self.clock(cx);
        self.hear(clock, cx);
        let (pending, error, connected) = {
            let page = self.page.read(cx);
            let error = if page.failed.is_some() { Some("outside_apps_action_failed") } else if page.unread { Some("outside_apps_load_failed") } else { None };
            let connected: Vec<bool> = rules::catalog().iter().map(|entry| page.view.as_ref().is_some_and(|view| view.apps.iter().any(|app| app.kind == entry.kind))).collect();
            (page.pending, error.map(|key| tr_shared(key, &[])), connected)
        };
        let busy = pending.is_some();
        let foot = self.current_foot(pending);
        if foot.as_ref().map(|foot| (foot.act, foot.look)) != self.foot.as_ref().map(|foot| (foot.act, foot.look)) {
            self.foot_before = std::mem::replace(&mut self.foot, foot);
            self.foot_at = clock.now;
        } else { self.foot = foot; }
        if self.frozen.is_none() && !clock.still && clock.now < self.lively {
            self.ambient += (clock.now - self.frame_at).clamp(0., 0.1);
            window.request_animation_frame();
        }
        self.frame_at = clock.now;

        let viewport = window.viewport_size();
        let width = (WIDTH - 2.).min(f32::from(viewport.width) - 50.);
        // Em janela baixa quem encolhe é o palco e a lista rola; o botão está sempre à vista.
        let (height, squeeze) = bands(f32::from(viewport.height), self.focus.len(), error.is_some());
        let glow = clock.run(0.35, SHOW.lasting(900)) * if clock.still { 1. } else { 0.8 + 0.2 * (self.ambient * 1.7).sin() };
        let (name, status) = (self.name(), self.status());
        let scene = Scene { width, squeeze, clock, ambient: self.ambient, flow: &self.flow, connected: &connected, name: &name, status: &status };
        let panel = self.panel(self.flow.step);
        let before = self.flow.before.map(|step| self.panel(step)).filter(|before| *before != panel);
        // A lista de antes sai enquanto a nova entra.
        let shown = if before.is_some() { clock.run(self.flow.step_at, SHOW.lasting(220)) } else { 1. };
        let leaving = before.filter(|_| shown < 0.99).map(|before| self.panel_list(before, clock, 1. - shown, &connected, true, cx));
        div().id("outside-apps").debug_selector(|| "outside-apps".into()).relative().w_full().h(px(height)).flex().flex_col().text_color(theme::text())
            .children(parts::backlight(squeeze, glow))
            .map(|el| if squeeze > 0. { el.child(div().flex_shrink_0().flex().justify_center().child(scene::draw(&scene))) } else { el.child(div().flex_shrink_0().h(px(22.))) })
            .child(self.title(clock))
            .child(div().relative().flex_1().min_h_0().children(leaving).child(self.panel_list(panel, clock, shown, &connected, busy, cx)))
            .child(self.footer(clock, error.as_deref(), busy, cx))
            .child(div().absolute().top(px(12.)).right(px(12.))
                .child(chrome::icon_button("outside-apps-close", IconName::Close, tr("close"), cx).on_click(cx.listener(|this, _, window, cx| this.close(window, cx)))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;
    use ::gpui::{Modifiers, TestAppContext, VisualTestContext, size};

    struct Host;
    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { div().size_full() }
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| { let _ = window.draw(cx); });
    }

    /// O palco aberto por cima de uma janela vazia, com o movimento reduzido e sem servidor.
    fn open_stage(kind: Option<Kind>, cx: &mut TestAppContext) -> (Entity<OutsidePage>, &mut VisualTestContext) {
        cx.update(|cx| { gpui_kit::init(cx); cx.set_reduce_motion(true); });
        let (_, cx) = cx.add_window_view(|window, cx| { let view = cx.new(|_| Host); gpui_kit::component::Root::new(view, window, cx) });
        cx.simulate_resize(size(px(1280.), px(960.)));
        let page = cx.update(|window, cx| {
            let page = preview::page(preview::view(&[], None), window, cx);
            open(&page, kind, window, cx);
            page
        });
        draw(cx);
        draw(cx);
        (page, cx)
    }

    fn hear(page: &Entity<OutsidePage>, view: OutsideView, cx: &mut VisualTestContext) {
        page.update(cx, |page, cx| { page.receive(Ok(view), cx); });
        draw(cx);
        draw(cx);
    }

    fn click(id: &'static str, cx: &mut VisualTestContext) {
        let at = cx.debug_bounds(id).unwrap_or_else(|| panic!("{id} fora da tela")).center();
        cx.simulate_click(at, Modifiers::default());
        draw(cx);
    }

    fn shown(id: &'static str, cx: &mut VisualTestContext) -> bool { cx.debug_bounds(id).is_some() }

    fn copied(cx: &mut VisualTestContext) -> Option<String> { cx.read_from_clipboard().and_then(|item| item.text()) }

    #[::gpui::test]
    fn choosing_copies_the_message_with_the_address(cx: &mut TestAppContext) {
        let (page, cx) = open_stage(None, cx);
        click("outside-apps-go", cx);
        assert!(!shown("outside-apps-cap-0", cx) && copied(cx).is_none(), "sem app escolhido, o botão não faz nada");
        click("outside-apps-row-muse", cx);
        click("outside-apps-go", cx);
        hear(&page, preview::view(&[], Some((Kind::Muse, rules::Stage::Waiting))), cx);
        click("outside-apps-go", cx);
        assert!(copied(cx).is_some_and(|text| text.contains(preview::ADDRESS)));
        assert!(shown("outside-apps-again", cx), "depois de copiar, dá para copiar de novo");
    }

    #[::gpui::test]
    fn the_request_shows_what_the_app_can_do_and_ends_connected(cx: &mut TestAppContext) {
        let (page, cx) = open_stage(Some(Kind::Muse), cx);
        let mut view = preview::view(&[], Some((Kind::Muse, rules::Stage::Found)));
        view.requests = preview::asks(1);
        hear(&page, view, cx);
        assert!(shown("outside-apps-cap-3", cx) && shown("outside-apps-decline", cx));
        let mut view = preview::view(&[Kind::Muse], Some((Kind::Muse, rules::Stage::Linked)));
        view.window.as_mut().unwrap().app_id = Some("muse".into());
        hear(&page, view, cx);
        click("outside-apps-go", cx);
        assert!(!shown("outside-apps", cx));
        assert_eq!(page.read_with(cx, |page, _| page.selected.clone()).as_deref(), Some("muse"), "a página abre no que acabou de conectar");
    }

    #[::gpui::test]
    fn with_more_than_one_request_each_has_its_own_button(cx: &mut TestAppContext) {
        let (page, cx) = open_stage(Some(Kind::Muse), cx);
        let mut view = preview::view(&[], Some((Kind::Muse, rules::Stage::Found)));
        view.requests = preview::asks(2);
        hear(&page, view, cx);
        assert!(shown("outside-apps-ask-0", cx) && shown("outside-apps-ask-1", cx) && !shown("outside-apps-go", cx));
    }

    #[::gpui::test]
    fn a_wait_the_server_refused_goes_back_to_the_choice_with_the_error(cx: &mut TestAppContext) {
        let (page, cx) = open_stage(Some(Kind::Claude), cx);
        hear(&page, preview::view(&[], Some((Kind::Claude, rules::Stage::Waiting))), cx);
        page.update(cx, |page, cx| { page.failed = Some(Pending::Opening); cx.notify(); });
        draw(cx);
        draw(cx);
        assert!(shown("outside-apps-row-claude", cx) && shown("outside-apps-error", cx));
    }

    #[::gpui::test]
    fn without_the_connect_the_stage_asks_for_it(cx: &mut TestAppContext) {
        let (page, cx) = open_stage(None, cx);
        hear(&page, OutsideView { address: None, ..preview::view(&[], None) }, cx);
        assert!(!shown("outside-apps-row-muse", cx) && shown("outside-apps-go", cx));
    }

    #[::gpui::test]
    fn the_need_for_the_connect_names_the_main_machine(cx: &mut TestAppContext) {
        let (page, cx) = open_stage(None, cx);
        hear(&page, OutsideView { address: None, ..preview::view(&[], None) }, cx);
        let stage = cx.update(|window, cx| cx.new(|cx| Connector::new(page.clone(), window, cx)));
        stage.update(cx, |stage, cx| {
            let clock = stage.clock(cx);
            stage.hear(clock, cx);
            assert!(stage.texts(Step::Choose, clock).1.contains(preview::MACHINE));
        });
    }

    #[::gpui::test]
    fn escape_closes_and_a_click_outside_does_not(cx: &mut TestAppContext) {
        let (page, cx) = open_stage(Some(Kind::Muse), cx);
        cx.simulate_click(point(px(40.), px(480.)), Modifiers::default());
        draw(cx);
        assert!(shown("outside-apps", cx));
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(!shown("outside-apps", cx) && !page.read_with(cx, |page, _| page.connecting));
    }
}
