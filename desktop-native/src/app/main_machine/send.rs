//! O envio para uma máquina, na página dela em Servidores: o que a principal tem e falta ali, a confirmação e o andamento. A regra é
//! de `api::machine_send`; aqui ficam a tela, os pedidos e o que se sabe de cada envio, que continua com ela fechada.
use super::*;
use super::decide::group_icon;
use super::stage::{self, Badge, Curve, Node, Ring, Spot, Stroke, mix};
use crate::{api::machine_send as send, motion::{self, MAIN_MACHINE_GLIDE as GLIDE}};
use gpui_kit::component::switch::Switch;
use rules::Group;
use send::{MachineSendView, SendEntry, SendMemory, SendPhase, SendPicks, SendRow, SendState, Sent, ViewState};
use std::collections::BTreeMap;

/// Depois disso a tela pergunta menos.
const EAGER_FOR: Duration = Duration::from_secs(60);
/// Quanto a tela pede quadros depois de uma mudança, e enquanto algo anda; depois, cada leitura a redesenha.
const LIVELY: f32 = 3.;
const WORKING: f32 = 120.;
const LONG_AGO: f32 = -1000.;
/// O palco: lado e altura, e onde ficam as duas máquinas.
const SCENE: (f32, f32) = (300., 106.);
const MAIN: Spot = (60., 40.);
const MACHINE: Spot = (240., 40.);
/// Uma viagem e o respiro antes da seguinte.
const LAP: f32 = 1.6;
/// A chave da lista dos tipos iguais, entre as linhas que se abrem.
const EQUAL: &str = "equal";

// ---- O que se sabe de um envio ----

#[derive(Clone, Default, PartialEq)]
pub(super) struct Slot {
    memory: SendMemory,
    picks: SendPicks,
    /// Por que o que ficou como estava não voltou a ser perguntado.
    kept_error: String,
    /// As contas, a aparência e os logins já foram pedidos nesta abertura.
    asked: bool,
    /// A principal com que eles foram comparados.
    compared_with: Option<String>,
    /// O interruptor do login do Git.
    login: bool,
    /// Os sites em que só a principal tem login.
    offered: Vec<String>,
    /// Os sites cujo login já foi.
    brought: Vec<String>,
    bringing: bool,
    login_error: String,
    /// Os pedidos ainda não voltaram.
    busy: bool,
    since: Option<Instant>,
}

impl Slot {
    /// O que já terminou sai; o comparado fica até a leitura nova.
    fn start_over(&mut self) {
        let memory = SendMemory { extras: self.memory.extras.take(), extras_error: std::mem::take(&mut self.memory.extras_error), ..Default::default() };
        *self = Self { memory, offered: std::mem::take(&mut self.offered), compared_with: self.compared_with.take(), ..Default::default() };
    }

    fn mark(&mut self, entries: &[SendEntry], waiting: bool, failed: impl Fn(&str) -> String) {
        for one in entries { self.memory.sent.insert(one.entry.clone(), Sent { kind: one.kind, waiting, failed: failed(&one.entry) }); }
    }

    /// Tudo o que foi daqui entrou.
    fn landed(&self) -> bool { !self.busy && !self.memory.sent.is_empty() && self.memory.sent.values().all(|sent| !sent.waiting && sent.failed.is_empty()) }
}

fn phase_of(view: &MachineSendView, slot: &Slot) -> SendPhase {
    match send::send_phase(view, slot.bringing) { phase if slot.busy && phase != SendPhase::Login => SendPhase::Sending, phase => phase }
}

fn moving(phase: SendPhase) -> bool { matches!(phase, SendPhase::Sending | SendPhase::Login) }

/// O que uma confirmação leva.
#[derive(Clone)]
struct Order {
    chosen: Vec<SendEntry>,
    sites: Vec<String>,
    /// Só o login, ou ele antes de repetir o que falhou.
    login: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look { Off, Accent, Busy, Plain }

#[derive(Clone, Debug, PartialEq, Eq)]
struct Foot { label: String, look: Look }

// ---- A tela ----

pub(in crate::app) struct SendPane {
    hangar: WeakEntity<Hangar>,
    server: String,
    view: MachineSendView,
    slot: Slot,
    /// O da principal e o da máquina.
    icons: [IconName; 2],
    phase: SendPhase,
    said: (String, String),
    /// De onde o texto está saindo, e quando a troca começou.
    said_before: Option<(String, String)>,
    said_at: f32,
    foot: Foot,
    foot_before: Option<Foot>,
    foot_at: f32,
    pressed_at: f32,
    /// Quando as linhas entraram, o envio começou e tudo ficou igual.
    listed_at: f32,
    going_at: f32,
    ended_at: f32,
    opened: HashMap<&'static str, Turn>,
    /// A frase de cada linha e quando ela mudou.
    texts: HashMap<String, (String, f32)>,
    created: Instant,
    lively: f32,
    button: FocusHandle,
}

impl SendPane {
    fn new(hangar: WeakEntity<Hangar>, server: String, view: MachineSendView, slot: Slot, icons: [IconName; 2], cx: &mut Context<Self>) -> Self {
        let phase = phase_of(&view, &slot);
        let said = send::send_headline(&view, phase);
        let mut pane = Self {
            hangar, server, view, slot, icons, phase, said, said_before: None, said_at: LONG_AGO, foot: Foot { label: String::new(), look: Look::Off }, foot_before: None,
            foot_at: LONG_AGO, pressed_at: LONG_AGO, listed_at: 0., going_at: 0., ended_at: LONG_AGO, opened: HashMap::new(), texts: HashMap::new(), created: Instant::now(),
            lively: if moving(phase) { WORKING } else { LIVELY }, button: cx.focus_handle().tab_stop(true),
        };
        pane.foot = pane.current_foot();
        pane
    }

    fn clock(&self, cx: &App) -> Clock { Clock { now: self.created.elapsed().as_secs_f32(), still: !chrome::motion_allowed(cx) } }

    fn touched(&mut self, now: f32, cx: &mut Context<Self>) {
        self.lively = self.lively.max(now + if moving(self.phase) { WORKING } else { LIVELY });
        cx.notify();
    }

    /// O que se sabe agora. `true`: algo mudou.
    fn hear(&mut self, view: MachineSendView, slot: Slot, icons: [IconName; 2], cx: &mut Context<Self>) -> bool {
        let now = self.clock(cx).now;
        let phase = phase_of(&view, &slot);
        if self.view == view && self.slot == slot && self.icons == icons {
            if moving(phase) { self.touched(now, cx); }
            return false;
        }
        if self.phase == SendPhase::Comparing && phase != SendPhase::Comparing { self.listed_at = now; }
        if moving(phase) && !moving(self.phase) { self.going_at = now; }
        if phase == SendPhase::Done && self.phase != SendPhase::Done { self.ended_at = now; }
        (self.view, self.slot, self.icons, self.phase) = (view, slot, icons, phase);
        let said = send::send_headline(&self.view, phase);
        if self.said != said { (self.said_before, self.said_at) = (Some(std::mem::replace(&mut self.said, said)), now); }
        let foot = self.current_foot();
        if self.foot != foot { (self.foot_before, self.foot_at) = (Some(std::mem::replace(&mut self.foot, foot)), now); }
        self.touched(now, cx);
        true
    }

    /// O que vem do `Hangar` só depois deste evento: ele responde mexendo nesta mesma tela.
    fn hand(&self, window: &mut Window, cx: &mut Context<Self>, act: impl FnOnce(&mut Hangar, &mut Window, &mut Context<Hangar>) + 'static) {
        let hangar = self.hangar.clone();
        window.defer(cx, move |window, cx| { let _ = hangar.update(cx, |hangar, cx| act(hangar, window, cx)); });
    }

    fn locked(&self) -> bool { moving(self.phase) }

    /// O que o botão leva agora.
    fn order(&self) -> Order {
        // O que ficou sem login só entra com ele: vai junto, e o que falhou é repetido.
        if self.phase == SendPhase::Failed && !self.view.sites.is_empty() {
            let failed = send::send_chosen(&self.view, &self.slot.picks).into_iter().filter(|one| one.state == SendState::Failed).collect();
            return Order { chosen: failed, sites: self.view.sites.clone(), login: true };
        }
        let chosen = send::send_chosen(&self.view, &self.slot.picks);
        let sites = if self.slot.login { self.slot.offered.clone() } else { Vec::new() };
        Order { login: chosen.is_empty() && !sites.is_empty(), chosen, sites }
    }

    fn current_foot(&self) -> Foot {
        let foot = |key: &str, look: Look| Foot { label: tr_shared(key, &[]), look };
        match self.phase {
            SendPhase::Comparing => return foot("main_machine_send_comparing", Look::Off),
            SendPhase::Sending | SendPhase::Login => return foot("main_machine_send_sending", Look::Busy),
            SendPhase::Pending | SendPhase::Failed | SendPhase::Done => {}
        }
        let order = self.order();
        if self.phase == SendPhase::Done && !order.login { return foot("main_machine_send_done", Look::Plain); }
        let look = if order.chosen.is_empty() && !order.login { Look::Off } else { Look::Accent };
        if order.login { return foot(if order.chosen.is_empty() { "main_machine_send_login_confirm" } else { "main_machine_send_button_login" }, look); }
        if !order.chosen.is_empty() && order.chosen.iter().all(|one| one.state == SendState::Failed) { return foot("main_machine_send_button_retry", look); }
        Foot { label: tr_shared("main_machine_send_button", &[("machine", self.view.machine.as_str())]), look }
    }

    fn press(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.clock(cx).now;
        self.pressed_at = now;
        self.touched(now, cx);
        let server = self.server.clone();
        match self.foot.look {
            Look::Accent => {
                let (view, order) = (self.view.clone(), self.order());
                self.hand(window, cx, move |hangar, window, cx| hangar.ask_send(server, &view, order, window, cx));
            }
            Look::Plain => self.hand(window, cx, move |hangar, _, cx| hangar.finish_send(&server, cx)),
            Look::Off | Look::Busy => {}
        }
    }

    fn pick(&mut self, entries: Vec<String>, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let server = self.server.clone();
        self.hand(window, cx, move |hangar, _, cx| hangar.change_send(&server, cx, |slot| slot.picks.extend(entries.into_iter().map(|entry| (entry, on)))));
    }

    fn toggle(&mut self, key: &'static str, cx: &mut Context<Self>) {
        let now = self.clock(cx).now;
        let turn = self.opened.entry(key).or_default();
        turn.set(!turn.on, now);
        self.touched(now, cx);
    }

    // ---- As duas máquinas ----

    /// O que está indo, na ordem da lista.
    fn travelling(&self) -> Vec<IconName> {
        if self.phase == SendPhase::Login { return vec![IconName::GitBranch]; }
        self.view.rows.iter().filter(|row| row.state == SendState::Sending).map(|row| item_icon(row.item)).collect()
    }

    fn scene(&self, clock: Clock) -> Div {
        let shown = clock.run(0.08, RISE.lasting(500));
        let curve: Curve = [(MAIN.0 + 32., MAIN.1 - 8.), (MAIN.0 + 62., MAIN.1 - 34.), (MACHINE.0 - 62., MACHINE.1 - 34.), (MACHINE.0 - 32., MACHINE.1 - 8.)];
        let drawn = clock.run(0.3, GLIDE.lasting(600));
        let strokes = vec![
            Stroke { parts: stage::dotted(&curve, 0.), width: 1.8, color: theme::accent_text().opacity(0.5 * (1. - drawn)) },
            Stroke { parts: stage::solid(&curve, drawn), width: 2.6, color: theme::accent() },
        ];
        let (mut rings, mut parcel, mut left, mut landed) = (Vec::new(), None, 0., 0.);
        let icons = self.travelling();
        if moving(self.phase) && !clock.still && !icons.is_empty() {
            let since = (clock.now - self.going_at - 0.1).max(0.);
            let lap = (since / LAP).floor();
            let now = Clock { now: since - lap * LAP, still: false };
            (left, landed) = (now.bump(0., 0.26), now.bump(0.62, 0.34));
            parcel = stage::flight(now, 0., false, &curve).map(|(at, shown, scale)| stage::parcel(at, scale, shown, icons[lap as usize % icons.len()]));
            let u = (now.now - 0.66) / 0.9;
            if (0. ..1.).contains(&u) { rings.push(Ring { center: MACHINE, radius: 30. + motion::ease_out(u) * 42., color: theme::accent().opacity((1. - u) * 0.6), width: 1.4 }); }
        }
        let side = stage::TILE * mix(0.96, 1., shown);
        let badge = (self.phase == SendPhase::Done).then(|| (Badge::Done, clock.spring(self.ended_at + 0.05, 0.45)));
        let main = stage::node(Node { at: MAIN, size: side * (1. - 0.05 * left), icon: self.icons[0], opacity: shown, lit: 1., ring: 0.,
            label: Some((self.view.main.clone(), 170., 1.)), side: None, badge: None });
        let machine = stage::node(Node { at: (MACHINE.0, MACHINE.1 + (1. - shown) * 10.), size: side * (1. + 0.07 * landed), icon: self.icons[1], opacity: shown, lit: 0., ring: 1.,
            label: Some((self.view.machine.clone(), 170., 1.)), side: None, badge });
        div().relative().flex_shrink_0().w(px(SCENE.0)).h(px(SCENE.1)).child(stage::drawing(rings, strokes)).child(main).child(machine).children(parcel)
    }

    fn title(&self, clock: Clock) -> Stateful<Div> {
        let block = |(title, body): &(String, String)| div().w_full().flex().flex_col().items_center().text_center()
            .child(div().w_full().text_size(px(22.)).line_height(px(26.)).font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(title.clone()))
            .when(!body.is_empty(), |el| el.child(div().mt(px(6.)).w_full().text_size(px(14.)).line_height(px(19.)).text_color(theme::muted()).whitespace_normal().child(body.clone())));
        let (leaving, coming) = (1. - clock.run(self.said_at, SHOW.lasting(160)), clock.run(self.said_at + 0.12, SHOW.lasting(300)));
        // Cada etapa é anunciada.
        div().id("machine-send-step").role(Role::Status).aria_label(format!("{}. {}", self.said.0, self.said.1)).relative().w_full().min_h(px(51.)).mb(px(19.))
            .children(self.said_before.as_ref().filter(|_| leaving > 0.01).map(|before| block(before).absolute().left_0().top(px(-7. * (1. - leaving))).opacity(leaving)))
            .child(block(&self.said).relative().top(px((1. - coming) * 7.)).opacity(coming))
    }

    // ---- As linhas ----

    /// Quanto do texto de agora já entrou no lugar do de antes.
    fn fresh(&mut self, key: &str, text: &str, clock: Clock) -> f32 {
        let seen = self.texts.entry(key.to_owned()).or_insert_with(|| (text.to_owned(), LONG_AGO));
        if seen.0 != text { *seen = (text.to_owned(), clock.now); }
        clock.run(seen.1, SHOW.lasting(250))
    }

    fn turn(&self, key: &str) -> Turn { self.opened.get(key).copied().unwrap_or_default() }

    fn type_row(&mut self, row: &SendRow, index: usize, clock: Clock, cx: &mut Context<Self>) -> Div {
        let (item, locked, turn) = (row.item, self.locked(), self.turn(row.item));
        let shown = self.fresh(item, &row.text, clock);
        let entered = clock.run(self.listed_at + index as f32 * 0.07, SHOW.lasting(300));
        let open = turn.value(clock, 20, GLIDE.lasting(320));
        let failed = row.state == SendState::Failed;
        let mark = if row.state == SendState::Idle {
            let free: Vec<&SendEntry> = row.entries.iter().filter(|one| send::sendable(one)).collect();
            let on = free.iter().filter(|one| send::send_picked(one, &self.slot.picks)).count();
            let all = on == free.len();
            let entries: Vec<String> = free.iter().map(|one| one.entry.clone()).collect();
            check(format!("machine-send-pick-{item}"), &row.name, if on == 0 { Toggled::False } else if all { Toggled::True } else { Toggled::Mixed }, !locked)
                .when(!locked, |el| el.on_click(cx.listener(move |this, _, window, cx| this.pick(entries.clone(), !all, window, cx)))).into_any_element()
        } else { state_mark(format!("machine-send-mark-{item}"), row.state, shown) };
        let entries: Vec<Div> = if open > 0.01 { row.entries.iter().map(|one| self.entry_row(one, locked, cx)).collect() } else { Vec::new() };
        let id = format!("machine-send-row-{item}");
        let head = div().id(SharedString::from(id.clone())).debug_selector(move || id).role(Role::Button).aria_label(format!("{}. {}", row.name, row.text)).aria_expanded(turn.on)
            .focusable().tab_stop(true).flex_1().min_w_0().min_h(px(59.)).pl(px(14.)).py(px(8.)).flex().items_center().gap(px(12.)).cursor_pointer().focus_visible(|el| el.bg(theme::hover()))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(item, cx)))
            .child(square(item_icon(item), theme::accent_text(), theme::accent().opacity(0.17)))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().text_size(px(15.)).line_height(px(20.)).font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(row.name.clone()))
                .child(div().relative().top(px((1. - shown) * 4.)).opacity(shown).flex().items_center().gap(px(3.)).text_size(px(13.)).line_height(px(19.))
                    .text_color(match row.state { SendState::Idle | SendState::Sending => theme::muted(), SendState::Failed => theme::warning_text(), SendState::Done => theme::success_text() })
                    .child(div().min_w_0().whitespace_normal().child(row.text.clone()))
                    .child(chevron(13., theme::muted(), open))));
        div().opacity(entered).when(index > 0, |el| el.border_t_1().border_color(theme::border())).when(failed, |el| el.bg(theme::warning().opacity(0.10 * shown)))
            .child(div().flex().items_center().gap(px(12.)).pr(px(14.)).child(head).child(mark))
            .when(open > 0.01, |el| el.child(div().opacity(open).when(open < 0.99, |el| el.overflow_hidden().max_h(px(open * entries.len() as f32 * 64.))).children(entries)))
    }

    /// Uma entrada do tipo: o nome, o que faz e, na que falhou, por quê.
    fn entry_row(&self, one: &SendEntry, locked: bool, cx: &mut Context<Self>) -> Div {
        let mark = if send::sendable(one) {
            let (entry, on) = (one.entry.clone(), send::send_picked(one, &self.slot.picks));
            check(format!("machine-send-entry-{entry}"), &one.name, if on { Toggled::True } else { Toggled::False }, !locked)
                .when(!locked, |el| el.on_click(cx.listener(move |this, _, window, cx| this.pick(vec![entry.clone()], !on, window, cx)))).into_any_element()
        } else { state_mark(format!("machine-send-mark-{}", one.entry), one.state, 1.) };
        let line = |text: &str, ink: Hsla| (!text.is_empty()).then(|| div().text_size(px(13.)).line_height(px(17.)).text_color(ink).whitespace_normal().child(text.to_owned()));
        div().min_h(px(48.)).pl(px(62.)).pr(px(14.)).py(px(7.)).border_t_1().border_color(theme::border()).flex().items_center().gap(px(12.))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().text_size(px(14.)).line_height(px(18.)).font_weight(FontWeight::MEDIUM).whitespace_normal().child(one.name.clone()))
                .children(line(&one.about, theme::muted()).map(|el| el.line_clamp(2).text_ellipsis()))
                .children(line(&one.reason, theme::warning_text()))
                .children(line(&one.detail, theme::muted())))
            .child(mark)
    }

    /// As linhas no lugar, enquanto as duas se comparam.
    fn skeleton(&self) -> Div {
        settings_box().rounded(px(16.)).children([92., 78., 118.].into_iter().enumerate().map(|(index, width)| {
            let bar = |key: &'static str| chrome::Skeleton::new((key, index)).row(index);
            div().h(px(60.)).px(px(14.)).flex().items_center().gap(px(12.)).when(index > 0, |el| el.border_t_1().border_color(theme::border()))
                .child(bar("machine-send-icon").size(px(36.)).rounded(px(10.)))
                .child(div().flex().flex_col().gap(px(8.)).child(bar("machine-send-name").w(px(width)).h(px(12.)).rounded(px(6.))).child(bar("machine-send-text").secondary().w(px(width * 0.65)).h(px(9.)).rounded(px(5.))))
        }))
    }

    fn equal_line(&self, clock: Clock, cx: &mut Context<Self>) -> Div {
        let (names, turn) = (&self.view.equal, self.turn(EQUAL));
        let open = turn.value(clock, 20, GLIDE.lasting(320));
        let count = names.len().to_string();
        let text = if names.len() == 1 { tr_shared("main_machine_send_equal_one", &[]) } else { tr_shared("main_machine_send_equal_many", &[("count", count.as_str())]) };
        let see = tr_shared("main_machine_send_see", &[]);
        div().opacity(clock.run(self.listed_at + 0.22, SHOW))
            .child(div().id("machine-send-equal").debug_selector(|| "machine-send-equal".into()).role(Role::Button).aria_label(format!("{text}. {see}")).aria_expanded(turn.on)
                .focusable().tab_stop(true).min_h(px(44.)).px(px(14.)).rounded(px(10.)).flex().items_center().gap(px(8.)).cursor_pointer().text_size(px(14.)).text_color(theme::muted())
                .focus_visible(|el| el.bg(theme::hover())).on_click(cx.listener(|this, _, _, cx| this.toggle(EQUAL, cx)))
                .child(chrome::small_icon(IconName::Check, 16., theme::muted()))
                .child(div().flex_1().min_w_0().whitespace_normal().child(text))
                .child(div().flex_shrink_0().text_color(theme::body_text()).child(see))
                .child(chevron(15., theme::body_text(), open)))
            .when(open > 0.01, |el| el.child(div().opacity(open).pl(px(38.)).pr(px(14.)).pb(px(12. * open)).when(open < 0.99, |el| el.overflow_hidden().max_h(px(open * 60.)))
                .text_size(px(13.)).line_height(px(18.)).text_color(theme::muted()).whitespace_normal().child(and_list(names))))
    }

    /// O login do Git só vai se a pessoa ligar. Sem um site que só a principal tem, nem uma falha por isso, a linha não aparece.
    fn login_row(&mut self, clock: Clock, cx: &mut Context<Self>) -> Option<Div> {
        let (asked, error) = (!self.view.sites.is_empty(), self.slot.login_error.clone());
        let gone = !self.slot.brought.is_empty() && !asked && error.is_empty();
        if !gone && !asked && self.slot.offered.is_empty() && error.is_empty() { return None; }
        let name = tr_shared("main_machine_send_login_row", &[]);
        let text = if gone { tr_shared("main_machine_send_login_sent", &[("machine", self.view.machine.as_str())]) }
            else { tr_shared(if self.slot.bringing { "main_machine_send_sending" } else if self.slot.login { "main_machine_send_login_on" } else { "main_machine_send_login_off" }, &[]) };
        let shown = self.fresh("login", &text, clock);
        let locked = self.locked();
        let mark = if gone { state_mark("machine-send-login-mark".to_owned(), SendState::Done, shown) }
            else if self.slot.bringing { state_mark("machine-send-login-mark".to_owned(), SendState::Sending, shown) }
            else {
                let server = self.server.clone();
                Switch::new("machine-send-login").checked(self.slot.login).disabled(locked || self.slot.offered.is_empty()).accessibility_label(format!("{name}. {text}"))
                    .on_click(cx.listener(move |this, on: &bool, window, cx| {
                        let (server, on) = (server.clone(), *on);
                        this.hand(window, cx, move |hangar, _, cx| hangar.change_send(&server, cx, |slot| { slot.login = on; slot.login_error.clear(); }));
                    })).into_any_element()
            };
        Some(settings_box().rounded(px(16.)).relative().opacity(clock.run(self.listed_at + 0.3, SHOW))
            .child(div().min_h(px(66.)).px(px(14.)).py(px(8.)).flex().items_center().gap(px(12.))
                .child(square(IconName::GitBranch, theme::body_text(), theme::text().opacity(0.07)))
                .child(div().flex_1().min_w_0().flex().flex_col()
                    .child(div().text_size(px(15.)).line_height(px(20.)).font_weight(FontWeight::SEMIBOLD).child(name))
                    .child(div().text_size(px(13.)).line_height(px(19.)).opacity(shown).text_color(if gone { theme::success_text() } else { theme::muted() }).whitespace_normal().child(text)))
                .child(mark))
            .when(!error.is_empty(), |el| el.child(div().px(px(14.)).pb(px(12.)).child(settings_alert_banner(theme::Alert::Danger, error).id("machine-send-login-error").role(Role::Alert))))
            .when(asked && !locked, |el| el.child(div().absolute().inset_0().rounded(px(15.)).border(px(1.5)).border_color(theme::accent()))))
    }

    /// O que não é da principal para mandar espera na tela de decidir.
    fn decide_row(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let count = self.view.decide.to_string();
        let text = tr_shared(match self.view.decide { 0 => "main_machine_send_decide_other", 1 => "main_machine_send_decide_row_one", _ => "main_machine_send_decide_row_many" }, &[("count", count.as_str())]);
        link_row("machine-send-decide", text, None).on_click(cx.listener(|this, _, window, cx| this.hand(window, cx, |hangar, window, cx| hangar.open_decider(false, window, cx))))
    }

    fn kept_row(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let (count, server) = (self.view.kept.to_string(), self.server.clone());
        let text = tr_shared(if self.view.kept == 1 { "main_machine_send_kept_row_one" } else { "main_machine_send_kept_row_many" }, &[("count", count.as_str())]);
        link_row("machine-send-kept", text, None).on_click(cx.listener(move |this, _, window, cx| {
            let server = server.clone();
            this.hand(window, cx, move |hangar, _, cx| hangar.ask_kept(server, cx));
        }))
    }

    fn footer(&self, clock: Clock, cx: &mut Context<Self>) -> Stateful<Div> {
        let shown = clock.run(self.foot_at, SHOW.lasting(200));
        let press = clock.bump(self.pressed_at - 0.06, 0.24);
        let enabled = matches!(self.foot.look, Look::Accent | Look::Plain);
        div().id("machine-send-go").debug_selector(|| "machine-send-go".into()).role(Role::Button).aria_label(self.foot.label.clone()).track_focus(&self.button)
            .relative().h(px(50. - 2. * press)).mx(px(8. * press)).my(px(press)).rounded(px(14.)).focus_visible(|el| el.shadow(vec![stage::halo(theme::accent_focus(), 0., 2., 0.)]))
            .children(self.foot_before.as_ref().filter(|_| shown < 0.99).map(face))
            .child(face(&self.foot).opacity(shown))
            .when(enabled, |el| el.cursor_pointer().on_click(cx.listener(|this, _, window, cx| this.press(window, cx))))
    }
}

fn face(foot: &Foot) -> Div {
    let face = div().absolute().inset_0().px(px(12.)).rounded(px(14.)).flex().items_center().justify_center().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD)
        .child(div().min_w_0().truncate().child(foot.label.clone()));
    match foot.look {
        Look::Off => face.bg(theme::text().opacity(0.07)).text_color(theme::faint()),
        Look::Accent => face.bg(stage::accent_fill()).text_color(theme::on_accent()),
        Look::Busy => face.bg(theme::accent_dim()).text_color(theme::accent_text()),
        Look::Plain => face.bg(theme::text()).text_color(theme::raised()),
    }
}

fn item_icon(item: &str) -> IconName {
    match item {
        "claude_plugins" => IconName::Plug,
        "claude_accounts" => IconName::UserRound,
        "hangar_appearance" => IconName::Palette,
        item => group_icon(Group::of(item)),
    }
}

fn square(icon: IconName, ink: Hsla, fill: Hsla) -> Div {
    div().size(px(36.)).flex_shrink_0().rounded(px(10.)).bg(fill).flex().items_center().justify_center().child(chrome::small_icon(icon, 19., ink))
}

fn chevron(size: f32, ink: Hsla, open: f32) -> Icon {
    chrome::small_icon(IconName::ChevronRight, size, ink).flex_shrink_0().transform(Transformation::rotate(percentage(0.25 * open)))
}

/// A caixa de marcar; o clique é de quem chama.
fn check(id: String, label: &str, toggled: Toggled, enabled: bool) -> Stateful<Div> {
    let icon = match toggled { Toggled::False => None, Toggled::True => Some(IconName::Check), Toggled::Mixed => Some(IconName::Minus) };
    div().id(SharedString::from(id.clone())).debug_selector(move || id).role(Role::CheckBox).aria_label(label.to_owned()).aria_toggled(toggled)
        .size(px(24.)).flex_shrink_0().rounded(px(7.)).flex().items_center().justify_center()
        .map(|el| match icon { Some(icon) => el.bg(theme::accent()).child(chrome::small_icon(icon, 15., theme::on_accent())), None => el.border_2().border_color(theme::faint()) })
        .map(|el| if enabled { el.focusable().tab_stop(true).cursor_pointer().focus_visible(|el| el.shadow(vec![stage::halo(theme::accent_focus(), 0., 2., 0.)])) } else { el.opacity(0.45) })
}

fn state_mark(key: String, state: SendState, shown: f32) -> AnyElement {
    let slot = div().size(px(24.)).flex_shrink_0().flex().items_center().justify_center().opacity(shown);
    match state {
        SendState::Sending => slot.child(chrome::SpinRing::new(SharedString::from(key), 20., theme::accent_text())),
        SendState::Failed => slot.child(chrome::small_icon(IconName::CircleAlert, 22., theme::warning())),
        SendState::Done | SendState::Idle => slot.child(chrome::small_icon(IconName::Check, 21., theme::success())),
    }.into_any_element()
}

/// A linha que leva a outro lugar. `open`: a que se abre aqui mesmo, e se está aberta.
pub(in crate::app) fn link_row(id: &'static str, label: String, open: Option<bool>) -> Stateful<Div> {
    settings_box().id(id).debug_selector(move || id.into()).role(Role::Button).aria_label(label.clone()).when_some(open, |el, open| el.aria_expanded(open))
        .focusable().tab_stop(true).rounded(px(16.)).min_h(px(54.)).px(px(14.)).flex_row().items_center().gap(px(12.)).cursor_pointer()
        .hover(|el| el.bg(theme::hover())).focus_visible(|el| el.border_color(theme::accent_focus()))
        .child(div().flex_1().min_w_0().text_size(px(15.)).font_weight(FontWeight::MEDIUM).whitespace_normal().child(label))
        .child(chevron(17., theme::muted(), if open == Some(true) { 1. } else { 0. }))
}

impl Render for SendPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let clock = self.clock(cx);
        if !clock.still && clock.now < self.lively { window.request_animation_frame(); }
        let accent = theme::accent();
        let comparing = self.phase == SendPhase::Comparing;
        let rows = if comparing { Vec::new() } else { self.view.rows.clone() };
        let list = if comparing { Some(self.skeleton()) } else if rows.is_empty() { None } else {
            let rows: Vec<Div> = rows.iter().enumerate().map(|(index, row)| self.type_row(row, index, clock, cx)).collect();
            Some(settings_box().rounded(px(16.)).children(rows))
        };
        let equal = (!comparing && !self.view.equal.is_empty()).then(|| self.equal_line(clock, cx));
        let login = if comparing { None } else { self.login_row(clock, cx) };
        let decide = (!comparing && !self.locked() && self.view.asks).then(|| self.decide_row(cx));
        let kept = (!comparing && !self.locked() && self.view.kept > 0).then(|| self.kept_row(cx));
        let extras_error = [self.slot.memory.extras_error.as_str(), self.slot.kept_error.as_str()].into_iter().filter(|error| !error.is_empty()).collect::<Vec<_>>().join("\n");
        div().id("machine-send").debug_selector(|| "machine-send".into()).relative().flex().flex_col().text_color(theme::text())
            // O clarão vai até a borda do painel, que recua 22.
            .child(div().absolute().left(px(-22.)).right(px(-22.)).top(px(-22.)).h(px(260.)).rounded_t(px(15.))
                .bg(linear_gradient(180., linear_color_stop(accent.opacity(0.2), 0.), linear_color_stop(accent.opacity(0.), 1.))))
            .child(div().flex().justify_center().child(self.scene(clock)))
            .child(self.title(clock))
            .children(list)
            .map(|el| match equal { Some(equal) => el.child(equal), None => el.child(div().h(px(14.))) })
            .children(login)
            .when(!comparing && !extras_error.is_empty(), |el| el.child(settings_alert_banner(theme::Alert::Warning, extras_error).mt(px(12.)).id("machine-send-extras-error").role(Role::Status)))
            .children([decide, kept].into_iter().flatten().map(|row| row.mt(px(12.))))
            .child(div().mt(px(16.)).child(self.footer(clock, cx)))
    }
}

// ---- No Hangar ----

/// O que o painel de uma máquina tem no alto.
#[derive(Clone)]
pub(in crate::app) enum Shown {
    /// Sem envio: a principal, a que fica separada, ou ninguém escolheu a principal.
    Direct,
    /// Não dá para enviar agora, e por quê.
    Blocked(String),
    Pane(Entity<SendPane>),
}

impl Hangar {
    /// `ids`: as entradas deste aparelho que são a máquina aberta.
    pub(in crate::app) fn send_shown(&self, ids: &[String]) -> Shown {
        self.main_machine.shown.as_ref().filter(|(server, _)| ids.contains(server)).map_or(Shown::Direct, |(_, shown)| shown.clone())
    }

    /// A pessoa abriu uma máquina: o que já terminou sai, e as contas, a aparência e os logins são comparados de novo.
    pub(in crate::app) fn machine_picked(&mut self, cx: &mut Context<Self>) {
        let server = self.send_page();
        let m = &mut self.main_machine;
        m.shown = None;
        if let Some(server) = server && !send::machine_receiving(&m.reads, &server) && let Some(slot) = m.sends.get_mut(&server).filter(|slot| !slot.busy) { slot.start_over(); }
        self.inform_send(cx);
        self.translate_abouts(cx);
    }

    /// O envio da máquina aberta ainda anda: sair da página e voltar não a fecha.
    pub(in crate::app) fn open_send_moving(&self) -> bool {
        self.send_page().is_some_and(|server| self.send_moving(&server))
    }

    fn send_moving(&self, server: &str) -> bool {
        self.main_machine.sends.get(server).is_some_and(|slot| slot.busy || (!slot.memory.sent.is_empty() && send::machine_receiving(&self.main_machine.reads, server)))
    }

    /// Acabou de ficar igual por um envio daqui.
    pub(super) fn just_sent(&self, server: &str) -> bool { self.main_machine.sends.get(server).is_some_and(Slot::landed) && !self.send_moving(server) && send::machine_equal(&self.main_machine.reads, server) }

    /// De quantos em quantos segundos ler as máquinas por causa de um envio.
    pub(super) fn sending_pace(&self) -> Option<u64> {
        self.main_machine.sends.iter().filter(|(server, _)| self.send_moving(server))
            .map(|(_, slot)| if slot.since.is_some_and(|at| at.elapsed() < EAGER_FOR) { 1 } else { 3 }).min()
    }

    /// A máquina aberta, entre as que têm lugar na escolha da principal.
    fn send_page(&self) -> Option<String> {
        let ids = self.open_machine_ids();
        self.main_machine.progress.as_ref()?.machines.iter().find(|machine| ids.contains(&machine.server)).map(|machine| machine.server.clone())
    }

    /// Leva à máquina aberta o que se sabe dela agora.
    pub(in crate::app) fn inform_send(&mut self, cx: &mut Context<Self>) {
        let Some(server) = self.send_page() else { self.main_machine.shown = None; return };
        self.compare_extras(&server, cx);
        let m = &self.main_machine;
        let slot = m.sends.get(&server).cloned().unwrap_or_default();
        let view = send::machine_send_view(&self.servers, &m.reads, m.remembered.as_ref(), &server, &slot.memory);
        let shown = match view {
            Some(mut view) if matches!(view.state, ViewState::Comparing | ViewState::Ready) => {
                for one in view.rows.iter_mut().flat_map(|row| &mut row.entries) { if let Some(about) = m.abouts.translated(&one.about) { one.about = about.clone(); } }
                let main = self.main_of().map(|main| self.main_machine_icon(&main)).unwrap_or(IconName::Laptop);
                let icons = [main, self.main_machine_icon(&server)];
                if let Some((_, Shown::Pane(pane))) = m.shown.as_ref().filter(|(open, _)| *open == server) {
                    if pane.update(cx, |pane, cx| pane.hear(view, slot, icons, cx)) { cx.notify(); }
                    return;
                }
                let (hangar, server) = (cx.entity().downgrade(), server.clone());
                Shown::Pane(cx.new(|cx| SendPane::new(hangar, server, view, slot, icons, cx)))
            }
            Some(view) if view.state == ViewState::Blocked => Shown::Blocked(view.reason),
            _ => Shown::Direct,
        };
        self.main_machine.shown = Some((server, shown));
        cx.notify();
    }

    /// A entrada da principal, quando ela está na lista deste app.
    fn main_of(&self) -> Option<String> {
        self.main_machine.progress.as_ref()?.machines.iter().find(|machine| machine.role == MachineRole::Main).map(|machine| machine.server.clone())
    }

    fn send_entry(&self, server: &str) -> Option<ServerEntry> { self.servers.iter().find(|entry| entry.id == server).cloned() }

    /// Compara o que o servidor não compara sozinho: as contas, a aparência e os logins do Git. Uma vez por abertura.
    fn compare_extras(&mut self, server: &str, cx: &mut Context<Self>) {
        let main = self.main_of();
        let m = &mut self.main_machine;
        let receives = m.progress.iter().flat_map(|progress| &progress.machines).any(|machine| machine.server == server && machine.role == MachineRole::Receives);
        // Antes de as duas responderem, o pedido só daria a falha que a página já mostra.
        let ready = matches!(m.reads.get(server), Some(rules::Read::Ok(_))) && main.as_ref().is_none_or(|main| m.reads.contains_key(main));
        if m.sample || !receives || !ready { return; }
        let slot = m.sends.entry(server.to_owned()).or_default();
        if slot.busy { return; }
        if slot.compared_with != main {
            // O que se comparou com a principal de antes não vale para a de agora.
            (slot.asked, slot.memory.extras, slot.compared_with) = (false, None, main.clone());
            slot.offered.clear();
        }
        if slot.asked { return; }
        slot.asked = true;
        let Some((main, machine)) = main.and_then(|main| self.send_entry(&main)).zip(self.send_entry(server)) else {
            // Sem a principal na lista, não há de quem comparar isso; o resto a máquina busca sozinha.
            if let Some(slot) = self.main_machine.sends.get_mut(server) {
                (slot.memory.extras, slot.memory.extras_error) = (Some(Vec::new()), tr_shared("main_machine_send_extras_no_main", &[]));
            }
            return;
        };
        let with = main.id.clone();
        let job = self.runtime.spawn(async move { futures::future::join(send::read_send_extras(&main, &machine), send::read_git_logins(&main, &machine)).await });
        let server = server.to_owned();
        cx.spawn(async move |this, cx| {
            let (extras, logins) = job.await.unwrap_or_else(|_| { let failed = || tr_shared("main_machine_tap_failed", &[]); (Err(failed()), Err(failed())) });
            let _ = this.update(cx, |this, cx| this.change_send(&server, cx, |slot| {
                if slot.compared_with.as_ref() != Some(&with) { return; }
                // Sem saber dos logins, a linha só aparece quando uma falha pedir por ele.
                match logins { Ok(sites) => slot.offered = sites, Err(error) => crate::log_line(&format!("machine_send: logins do Git não lidos: {error}")) }
                if slot.busy { return; }
                (slot.memory.extras, slot.memory.extras_error) = match extras {
                    Ok(extras) => (Some(extras), String::new()),
                    Err(reason) => (Some(Vec::new()), tr_shared("main_machine_send_extras_failed", &[("reason", reason.as_str())])),
                };
            }));
        }).detach();
    }

    fn change_send(&mut self, server: &str, cx: &mut Context<Self>, change: impl FnOnce(&mut Slot)) {
        change(self.main_machine.sends.entry(server.to_owned()).or_default());
        self.inform_send(cx);
        cx.notify();
    }

    fn ask_send(&mut self, server: String, view: &MachineSendView, order: Order, window: &mut Window, cx: &mut Context<Self>) {
        // Com as versões que a tela mostrava: a máquina recusa o que mudar daqui até o envio.
        let request = send::send_body(&self.main_machine.reads, &server, &order.chosen);
        let main = self.main_of();
        let (title, body, ok) = if order.login {
            let body = if order.chosen.is_empty() { send::send_login_text(&view.machine, &order.sites) } else { send::send_confirm_text(view, &order.chosen, &order.sites) };
            (tr_shared("main_machine_send_login_title", &[]), body, "main_machine_send_login_confirm")
        } else {
            (tr_shared("main_machine_send_confirm_title", &[("machine", view.machine.as_str())]), send::send_confirm_text(view, &order.chosen, &order.sites), "main_machine_send_confirm")
        };
        let this = cx.entity().downgrade();
        chrome::confirm_alert_or(window, cx, title, body, tr_shared("main_machine_send_not_now", &[]), tr_shared(ok, &[]), move |_, cx| {
            // Trocada a principal, o que foi escolhido era da outra.
            let _ = this.update(cx, |this, cx| if this.main_of() == main { this.start_send(&server, order.clone(), request.clone(), cx) });
            true
        });
    }

    /// Leva o que foi confirmado, mesmo com a tela fechada. O login do Git vai antes; sem ele guardado lá, o resto não sai.
    fn start_send(&mut self, server: &str, order: Order, body: Option<Value>, cx: &mut Context<Self>) {
        let main = self.main_of().and_then(|main| self.send_entry(&main));
        let Some(machine) = self.send_entry(server).filter(|_| !self.main_machine.sample) else { return };
        let m = &mut self.main_machine;
        let slot = m.sends.entry(server.to_owned()).or_default();
        if slot.busy { return; }
        (slot.busy, slot.since, slot.bringing) = (true, Some(Instant::now()), !order.sites.is_empty());
        slot.login_error.clear();
        if order.sites.is_empty() { slot.mark(&order.chosen, true, |_| String::new()); }
        self.inform_send(cx);
        self.read_main_machine(Duration::from_secs(1), cx);
        let (server, runtime) = (server.to_owned(), self.runtime.clone());
        let failed = || tr_shared("main_machine_tap_failed", &[]);
        cx.spawn(async move |this, cx| {
            let Order { chosen, sites, .. } = order;
            if !sites.is_empty() {
                let (entry, asked) = (machine.clone(), sites.clone());
                let job = runtime.spawn(async move { send::bring_git_logins(&entry, &asked).await });
                let replies = job.await.unwrap_or_else(|_| sites.into_iter().map(|site| (site, failed())).collect());
                if !matches!(this.update(cx, |this, cx| this.logins_brought(&server, replies, &chosen, cx)), Ok(true)) { return; }
            }
            let (extras, rest): (Vec<SendEntry>, Vec<SendEntry>) = chosen.into_iter().partition(send::send_extra);
            if !extras.is_empty() {
                let (entry, asked) = (machine.clone(), extras.clone());
                let refused = match main { Some(main) => runtime.spawn(async move { send::send_extras(&main, &entry, &asked).await }).await.ok(), None => None };
                let refused = refused.unwrap_or_else(|| extras.iter().map(|one| (one.entry.clone(), failed())).collect());
                if this.update(cx, |this, cx| this.extras_sent(&server, &extras, &refused, cx)).is_err() { return; }
            }
            let reply = match body {
                _ if rest.is_empty() => None,
                Some(body) => Some(runtime.spawn(async move { send::send_to_machine(&machine, body).await }).await.unwrap_or_else(|_| Err(failed()))),
                None => Some(Err(tr_shared("main_machine_err_no_answer", &[]))),
            };
            let _ = this.update(cx, |this, cx| this.send_accepted(&server, &rest, reply, cx));
        }).detach();
    }

    /// O que a pessoa deixou como estava volta a esperar por ela.
    fn ask_kept(&mut self, server: String, cx: &mut Context<Self>) {
        let kept = send::kept_entries(&self.main_machine.reads, &server);
        let Some(machine) = self.send_entry(&server).filter(|_| !self.main_machine.sample && !kept.is_empty()) else { return };
        let job = self.runtime.spawn(async move { send::ask_kept(&machine, kept).await });
        cx.spawn(async move |this, cx| {
            let reply = job.await.unwrap_or_else(|_| Err(tr_shared("main_machine_tap_failed", &[])));
            let _ = this.update(cx, |this, cx| {
                let error = match reply { Ok(read) => { this.main_machine.reads.insert(server.clone(), read); String::new() } Err(error) => error };
                this.main_machine.sends.entry(server).or_default().kept_error = error;
                this.refresh_main_machine(cx);
                cx.notify();
            });
        }).detach();
    }

    /// `true`: todos os logins entraram, e o resto pode ir.
    fn logins_brought(&mut self, server: &str, replies: Vec<(String, String)>, chosen: &[SendEntry], cx: &mut Context<Self>) -> bool {
        let (gone, failed): (Vec<_>, Vec<_>) = replies.into_iter().partition(|(_, error)| error.is_empty());
        let go = failed.is_empty();
        self.change_send(server, cx, |slot| {
            for (site, _) in gone {
                slot.offered.retain(|offered| *offered != site);
                if !slot.brought.contains(&site) { slot.brought.push(site); }
            }
            (slot.bringing, slot.login) = (false, false);
            slot.login_error = failed.iter().map(|(site, error)| format!("{site}: {error}")).collect::<Vec<_>>().join("\n");
            if go { slot.mark(chosen, true, |_| String::new()); } else { slot.busy = false; }
        });
        go
    }

    fn extras_sent(&mut self, server: &str, extras: &[SendEntry], refused: &BTreeMap<String, String>, cx: &mut Context<Self>) {
        self.change_send(server, cx, |slot| {
            slot.mark(extras, false, |entry| refused.get(entry).cloned().unwrap_or_default());
            if let Some(known) = &mut slot.memory.extras { known.retain(|one| refused.contains_key(&one.entry) || !extras.iter().any(|sent| sent.entry == one.entry)); }
        });
    }

    /// A leitura entra antes de soltar: sem o envio à vista, a linha voltaria a faltar por um instante.
    fn send_accepted(&mut self, server: &str, rest: &[SendEntry], reply: Option<Result<rules::Read, String>>, cx: &mut Context<Self>) {
        let m = &mut self.main_machine;
        let error = match reply {
            Some(Ok(read)) => { m.reads.insert(server.to_owned(), read); String::new() }
            Some(Err(error)) => error,
            None => String::new(),
        };
        if let Some(slot) = m.sends.get_mut(server) {
            slot.mark(rest, false, |_| error.clone());
            slot.busy = false;
        }
        self.refresh_main_machine(cx);
        // A leitura que já tinha saído não sabe deste envio.
        self.read_main_machine(Duration::from_secs(1), cx);
        cx.notify();
    }

    /// "Concluir": o que foi enviado sai, e a pessoa fica na lista.
    fn finish_send(&mut self, server: &str, cx: &mut Context<Self>) {
        if let Some(slot) = self.main_machine.sends.get_mut(server) { slot.start_over(); }
        self.close_machine_detail(cx);
        self.inform_send(cx);
    }
}

// ---- Prévias e testes ----

/// O PC no ponto que `state` pede: o que a leitura diz e o que o app sabe do envio.
#[cfg(any(test, debug_assertions))]
pub(super) fn sample(state: &str) -> (Reads, Slot) {
    const SKILLS: [(&str, &str); 2] = [("claude_skills/skills/revisar", "Revisa o código"), ("claude_skills/skills/publicar", "Publica o site")];
    const PLUGIN: &str = "claude_plugins/plugin:notas";
    let missing = |entry: &str, about: Option<&str>| json!({"entry": entry, "kind": "only_main", "main_version": "aaaaaaaaaaaa", "about": about});
    let sync = |entry: &str, state: &str| json!({"id": entry, "entry": entry, "state": state, "code": "config_sync_marketplace_login", "detail": "git.exemplo.com"});
    let account = "claude_accounts/trabalho";
    let mut slot = Slot { asked: true, offered: vec!["git.exemplo.com".into()], ..Default::default() };
    slot.memory.extras = (state != "comparing").then(|| vec![send::Extra { entry: account.into(), kind: send::SendKind::New }]);
    let (mut differences, mut syncs) = (vec![missing(PLUGIN, Some("Guarda notas"))], Vec::new());
    if matches!(state, "sending" | "failed" | "done") {
        for entry in [SKILLS[0].0, SKILLS[1].0, PLUGIN, account] { slot.memory.sent.insert(entry.into(), Sent { kind: send::SendKind::New, waiting: false, failed: String::new() }); }
        slot.memory.extras = Some(Vec::new());
        syncs.push(sync(PLUGIN, if state == "sending" { "sending" } else { "failed" }));
    } else { differences.extend(SKILLS.map(|(entry, about)| missing(entry, Some(about)))); }
    if state == "done" { (differences, syncs) = (Vec::new(), Vec::new()); }
    (preview::fleet(true, json!({"sends": true, "can_undo": true}), json!({"sends": true, "can_undo": true, "differences": differences, "syncs": syncs}), json!({"sends": true})), slot)
}

#[cfg(debug_assertions)]
impl Hangar {
    /// A amostra na máquina aberta, no lugar do que o app sabe dela.
    pub(super) fn preview_send(&mut self, slot: Slot, cx: &mut Context<Self>) {
        let Some(server) = self.send_page() else { return };
        self.change_send(&server, cx, |known| *known = slot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;
    use super::super::tests::{draw, window};
    use ::gpui::{TestAppContext, VisualTestContext};

    fn view_of(reads: &Reads, slot: &Slot) -> MachineSendView { send::machine_send_view(&preview::servers(), reads, None, "pc", &slot.memory).unwrap() }

    fn pane(state: &str, cx: &mut VisualTestContext) -> Entity<SendPane> {
        let (reads, slot) = sample(state);
        cx.update(|_, cx| cx.new(|cx| SendPane::new(WeakEntity::new_invalid(), "pc".into(), view_of(&reads, &slot), slot, [IconName::Laptop, IconName::Monitor], cx)))
    }

    #[::gpui::test]
    fn the_button_follows_the_phase(cx: &mut TestAppContext) {
        let cx = window(cx);
        let machine = [("machine", "PC de casa")];
        for (state, key, look) in [
            ("comparing", "main_machine_send_comparing", Look::Off), ("pending", "main_machine_send_button", Look::Accent), ("sending", "main_machine_send_sending", Look::Busy),
            ("failed", "main_machine_send_button_login", Look::Accent), ("done", "main_machine_send_done", Look::Plain),
        ] {
            let pane = pane(state, cx);
            assert_eq!(pane.read_with(cx, |pane, _| pane.foot.clone()), Foot { label: tr_shared(key, &machine), look }, "{state}");
        }
    }

    #[::gpui::test]
    fn the_failed_login_brings_only_what_did_not_get_in(cx: &mut TestAppContext) {
        let cx = window(cx);
        let order = pane("failed", cx).read_with(cx, |pane, _| pane.order());
        assert!(order.login);
        assert_eq!(order.sites, ["git.exemplo.com"]);
        assert_eq!(order.chosen.iter().map(|one| one.entry.as_str()).collect::<Vec<_>>(), ["claude_plugins/plugin:notas"]);
    }

    #[::gpui::test]
    fn unpicking_everything_turns_the_button_off(cx: &mut TestAppContext) {
        let cx = window(cx);
        let pane = pane("pending", cx);
        let (reads, mut slot) = sample("pending");
        let view = view_of(&reads, &slot);
        slot.picks = view.rows.iter().flat_map(|row| &row.entries).map(|one| (one.entry.clone(), false)).collect();
        pane.update(cx, |pane, cx| { pane.hear(view, slot, [IconName::Laptop, IconName::Monitor], cx); });
        draw(cx);
        assert_eq!(pane.read_with(cx, |pane, _| pane.foot.look), Look::Off);
    }

    #[test]
    fn opening_again_keeps_what_was_compared_and_drops_what_was_sent() {
        let (_, mut slot) = sample("done");
        assert!(slot.landed());
        slot.start_over();
        assert!(!slot.landed() && slot.memory.sent.is_empty() && !slot.asked);
        assert_eq!(slot.memory.extras, Some(Vec::new()));
    }
}
