//! A janela "Continuar em outra máquina": o palco com as máquinas, quem vai, o que vai fora do git e o peso; depois do pedido,
//! a mesma janela mostra a ida de cada sessão até o fim.
use super::*;
use super::plan::{self, Chip, End, Picks, Step};
use super::scene::{self, Anchor, Place, Rider as Orb};
use super::super::main_machine::stage::{self, Clock, mix};
use crate::motion::{MAIN_MACHINE_GLIDE as GLIDE, MAIN_MACHINE_SHOW as SHOW, Spec};
use gpui_kit::component::switch::Switch;
use std::cell::Cell;
use std::rc::Rc;

const WIDTH: f32 = 600.;
const RADIUS: f32 = 22.;
const TITLE: f32 = 56.;
const PAD: f32 = 26.;
/// O que fica no pé, sempre à vista: a barra, a frase e o botão.
const FOOT: f32 = 170.;
/// Etiquetas à vista antes do "mais N".
const CHIPS: usize = 8;
/// Quanto a janela pede quadros depois da última mudança.
const LIVELY: f32 = 120.;
/// Cada sessão do grupo confere o git daqui e reserva o nome lá antes da resposta.
const START_WAIT: u64 = 90;
const STAGE_ANCHOR: &str = "machine-move-stage";

/// Uma máquina da lista: `id` é o do servidor dela (`None` em servidor sem o evento `tags`, que é versão antiga).
pub(in crate::app) struct Choice {
    pub(in crate::app) key: String,
    pub(in crate::app) id: Option<String>,
    pub(in crate::app) name: String,
    pub(in crate::app) icon: IconName,
    pub(in crate::app) sessions: usize,
    pub(in crate::app) offer: Offer,
}

/// Um valor que vai do antigo ao novo a partir de `at`.
#[derive(Clone, Copy, Default)]
struct Glide { from: f32, to: f32, at: f32 }

impl Glide {
    fn go(&mut self, to: f32, clock: Clock, spec: Spec) {
        if (self.to - to).abs() > 0.001 { *self = Self { from: self.value(clock, spec), to, at: clock.now }; }
    }
    fn value(self, clock: Clock, spec: Spec) -> f32 { mix(self.from, self.to, clock.run(self.at, spec)) }
}

const LIT: Spec = SHOW.lasting(240);
const PART: Spec = SHOW.lasting(700);
const GROW: Spec = GLIDE.lasting(420);

/// Uma sessão da janela; a primeira é a que a abriu.
pub(in crate::app) struct Member {
    slot: usize,
    pub(in crate::app) name: String,
    pub(in crate::app) glyph: SharedString,
    pub(in crate::app) working: bool,
    /// A prévia dela em cada máquina já escolhida; a da primeira mora em `Choice`.
    pub(in crate::app) offers: HashMap<usize, Offer>,
    on: bool,
    lit: Glide,
    flown: Option<Anchor>,
    step: Step,
    id: Option<String>,
    part: Glide,
    settled: Option<f32>,
}

impl Member {
    pub(in crate::app) fn new(session: &SessionInfo, slot: usize) -> Self {
        let first = slot == 0;
        let glyph = chrome::AvatarLook::new(&session.provider, session.engine.as_deref(), "", false).glyph().to_owned();
        let on = if first { 1. } else { 0. };
        Self { slot, name: session.name.clone(), glyph: glyph.into(), working: session.state == "working", offers: HashMap::new(), on: first,
            lit: Glide { from: on, to: on, at: 0. }, flown: None, step: Step::waiting(), id: None, part: Glide::default(), settled: None }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Look { Off, Accent, Busy, Quiet, Plain }

/// Entidade própria: o diálogo é desenhado com o `Hangar` em atualização. `api` `None` é a prévia de debug, sem pedido.
pub(in crate::app) struct MoveDialog {
    hangar: WeakEntity<Hangar>,
    api: Option<Api>,
    runtime: Arc<Runtime>,
    target: Target,
    here: Place,
    machines: Vec<Choice>,
    picked: Option<usize>,
    members: Vec<Member>,
    slots: usize,
    picks: Picks,
    more: bool,
    starting: bool,
    error: Option<String>,
    created: Instant,
    /// Quando a escolha virou a ida, e quando ela acabou.
    go: Option<f32>,
    end: Option<f32>,
    landed: Option<f32>,
    files_at: f32,
    files_from: Option<Anchor>,
    files_sent: usize,
    lively: f32,
    foot: (Look, String),
    foot_before: Option<(Look, String)>,
    foot_at: f32,
    pressed: f32,
    button: FocusHandle,
    /// A altura que o conteúdo pediu no último quadro, e a da janela indo até ela.
    measured: Rc<Cell<f32>>,
    height: Glide,
}

impl MoveDialog {
    #[allow(clippy::too_many_arguments)]
    pub(in crate::app) fn new(hangar: WeakEntity<Hangar>, api: Option<Api>, runtime: Arc<Runtime>, target: Target, here: Place, machines: Vec<Choice>, members: Vec<Member>,
        window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut view = Self { hangar, api, runtime, target, here, machines, picked: None, slots: members.len(), members, picks: Picks::default(), more: false, starting: false, error: None,
            created: Instant::now(), go: None, end: None, landed: None, files_at: -10., files_from: None, files_sent: 0, lively: LIVELY, foot: (Look::Off, String::new()),
            foot_before: None, foot_at: -10., pressed: -10., button: cx.focus_handle(), measured: Rc::default(), height: Glide::default() };
        view.load(window, cx);
        view.settle_pick(window, cx);
        view
    }

    fn clock(&self, cx: &App) -> Clock { Clock { now: self.created.elapsed().as_secs_f32(), still: !chrome::motion_allowed(cx) } }

    fn touch(&mut self, cx: &mut Context<Self>) {
        self.lively = self.clock(cx).now + LIVELY;
        cx.notify();
    }

    fn settle_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picked.is_none() { self.picked = self.machines.iter().position(|m| m.offer.status(m.sessions).1); }
        self.load_members(window, cx);
    }

    /// A máquina em destaque: a escolhida ou, enquanto nenhuma serve, a primeira.
    fn shown(&self) -> usize { self.picked.unwrap_or(0) }

    fn offer(&self, machine: usize, member: usize) -> Option<&Offer> {
        if member == 0 { self.machines.get(machine).map(|m| &m.offer) } else { self.members.get(member)?.offers.get(&machine) }
    }

    fn preview(&self, member: usize) -> Option<&Preview> {
        match self.offer(self.picked?, member)? { Offer::Ready(preview) if preview.usable() => Some(preview), _ => None }
    }

    fn takes_group(&self) -> bool { self.members.len() > 1 && self.preview(0).is_some_and(|preview| preview.ignored.is_some()) }

    /// Quem vai: as escolhidas que esta máquina aceita, com a prévia de cada uma.
    fn going(&self) -> Vec<(&str, &Preview)> {
        let group = self.takes_group();
        self.members.iter().enumerate().filter(|(index, member)| member.on && (*index == 0 || group))
            .filter_map(|(index, member)| Some((member.name.as_str(), self.preview(index)?))).collect()
    }

    /// Os itens fora do git de quem vai, com os que a outra máquina não recebe.
    fn chips(&self) -> Vec<Chip> { plan::chips(self.going()) }

    /// Quem vai, já sem o peso do que fica aqui.
    fn lighter(&self, chips: &[Chip]) -> Vec<(String, Preview)> {
        self.going().into_iter().map(|rider| (rider.0.to_owned(), rider.1.without(plan::left_bytes(rider, chips, &self.picks)))).collect()
    }

    /// O que ainda falta desmarcar para caber lá; `lighter` já sem o que fica aqui.
    fn excess(lighter: &[(String, Preview)]) -> u64 { lighter.iter().filter_map(|(_, preview)| preview.over).max().unwrap_or(0) }

    /// Os arquivos marcados não cabem lá.
    fn over(&self, chips: &[Chip], lighter: &[(String, Preview)]) -> bool {
        let picked: Vec<&Chip> = chips.iter().filter(|chip| self.picks.has(chip)).collect();
        plan::over_room(lighter.iter().map(|(name, preview)| (name.as_str(), preview)), &picked)
    }

    /// Pede a prévia de cada máquina que ainda não tem; cada resposta chega sozinha.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        for index in 0..self.machines.len() {
            if !matches!(self.machines[index].offer, Offer::Loading | Offer::Failed(_)) || self.machines[index].id.is_none() { continue; }
            self.machines[index].offer = Offer::Loading;
            self.ask(index, 0, window, cx);
        }
        for member in &mut self.members { member.offers.retain(|_, offer| !matches!(offer, Offer::Failed(_))); }
        self.load_members(window, cx);
        self.touch(cx);
    }

    /// A prévia das outras do grupo, só na máquina escolhida.
    fn load_members(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(machine) = self.picked.filter(|_| self.takes_group()) else { return };
        for index in 1..self.members.len() {
            if self.members[index].offers.contains_key(&machine) { continue; }
            self.members[index].offers.insert(machine, Offer::Loading);
            self.ask(machine, index, window, cx);
        }
    }

    fn ask(&self, machine: usize, member: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(api), Some(id), Some(name)) = (self.api.clone(), self.machines[machine].id.clone(), self.members.get(member).map(|m| m.name.clone())) else { return };
        let (done, result) = tokio::sync::oneshot::channel();
        self.runtime.spawn(async move { let _ = done.send(api.read(&name, &["move", "preview"], &[("machine", id.as_str())], 60).await); });
        cx.spawn_in(window, async move |this, cx| {
            let result = result.await.unwrap_or_else(|_| Err(Failure::local("network_error")));
            let _ = this.update_in(cx, |this, window, cx| {
                let offer = offer_of(result);
                if member == 0 { this.machines[machine].offer = offer; this.settle_pick(window, cx); } else if let Some(member) = this.members.get_mut(member) { member.offers.insert(machine, offer); }
                this.touch(cx);
            });
        }).detach();
    }

    fn pick_machine(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.starting || self.go.is_some() { return; }
        (self.picked, self.error) = (Some(index), None);
        self.load_members(window, cx);
        self.touch(cx);
    }

    /// O meio da peça `id` nas medidas do palco.
    fn spot_of(&self, id: &str, now: f32) -> Option<Anchor> {
        let (stage, piece) = (popup::anchor_peek(STAGE_ANCHOR)?, popup::anchor_peek(id)?.center());
        Some(Anchor { at: (f32::from(piece.x - stage.origin.x), f32::from(piece.y - stage.origin.y)), since: now })
    }

    fn can_join(&self, index: usize) -> bool { index > 0 && self.takes_group() && self.preview(index).is_some() }

    fn set_member(&mut self, index: usize, on: bool, delay: f32, clock: Clock) {
        let from = self.spot_of(&format!("machine-move-rider-{index}"), clock.now + delay);
        let member = &mut self.members[index];
        if member.on == on { return; }
        member.on = on;
        member.lit.go(if on { 1. } else { 0. }, clock, LIT);
        member.flown = from.filter(|_| on);
    }

    fn toggle_member(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.starting || !self.can_join(index) { return; }
        let (clock, on) = (self.clock(cx), !self.members[index].on);
        self.set_member(index, on, 0., clock);
        self.touch(cx);
    }

    fn whole_group(&self) -> bool { (1..self.members.len()).filter(|index| self.can_join(*index)).all(|index| self.members[index].on) && (1..self.members.len()).any(|index| self.can_join(index)) }

    fn set_group(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.starting { return; }
        let clock = self.clock(cx);
        for index in 1..self.members.len() { if self.can_join(index) { self.set_member(index, on, index as f32 * 0.09, clock); } }
        self.touch(cx);
    }

    fn toggle_chip(&mut self, index: usize, chip: &Chip, cx: &mut Context<Self>) {
        if self.starting { return; }
        let clock = self.clock(cx);
        let on = self.picks.toggle(chip);
        self.files_from = self.spot_of(&format!("machine-move-chip-{index}"), clock.now).filter(|_| on);
        self.files_at = clock.now + if on { 0.5 } else { 0. };
        self.error = None;
        self.touch(cx);
    }

    /// Falta a prévia de alguma sessão marcada.
    fn waiting(&self) -> bool {
        let Some(machine) = self.picked else { return false };
        self.takes_group() && self.members.iter().enumerate().skip(1).any(|(index, member)| member.on && matches!(self.offer(machine, index), None | Some(Offer::Loading)))
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(machine) = self.picked.and_then(|index| self.machines.get(index)) else { return };
        if self.starting || self.waiting() { return; }
        let going = self.going();
        if going.is_empty() { return; }
        let chips = self.chips();
        let lighter = self.lighter(&chips);
        if Self::excess(&lighter) > 0 || self.over(&chips, &lighter) { return; }
        let names: Vec<String> = going.iter().map(|(name, _)| (*name).to_owned()).collect();
        let bytes = lighter[0].1.bytes;
        let Some(id) = machine.id.clone() else { return };
        let body = plan::body(&id, &going, &chips, &self.picks);
        let (key, files) = (machine.key.clone(), chips.iter().filter(|chip| self.picks.has(chip)).count());
        self.pressed = self.clock(cx).now;
        let Some(api) = self.api.clone() else { self.begin(&names, files, None, Vec::new(), cx); return self.play(cx); };
        (self.starting, self.error) = (true, None);
        let (target, name) = (self.target.clone(), self.target.name.clone());
        let (done, result) = tokio::sync::oneshot::channel();
        self.runtime.spawn(async move { let _ = done.send(api.request(&name, reqwest::Method::POST, &["move"], None, Some(body), START_WAIT).await); });
        cx.spawn_in(window, async move |this, cx| {
            let result = result.await.unwrap_or_else(|_| Err(Failure::local("network_error")));
            let _ = this.update_in(cx, |this, _, cx| {
                this.starting = false;
                match result {
                    Ok(value) => {
                        let id = value.get("id").and_then(Value::as_str).map(str::to_owned);
                        let _ = this.hangar.update(cx, |hangar, cx| { hangar.machine_move_started(target, key, id.clone(), bytes); cx.notify(); });
                        let others = value["others"].as_array().cloned().unwrap_or_default();
                        this.begin(&names, files, id, others, cx);
                    }
                    Err(error) => this.error = Some(Hangar::fetch_failure(&error)),
                }
                this.touch(cx);
            });
        }).detach();
        self.touch(cx);
    }

    /// O pedido foi aceito: a janela vira a ida. A recusa de uma do grupo aparece na linha dela.
    fn begin(&mut self, names: &[String], files: usize, id: Option<String>, others: Vec<Value>, cx: &mut Context<Self>) {
        let clock = self.clock(cx);
        self.members.retain(|member| names.contains(&member.name));
        for (index, member) in self.members.iter_mut().enumerate() {
            let answer = others.iter().find(|other| other["session"].as_str() == Some(member.name.as_str()));
            member.id = if index == 0 { id.clone() } else { answer.and_then(|answer| answer["id"].as_str()).map(str::to_owned) };
            if let Some(refusal) = answer.map(|answer| &answer["refusal"]).filter(|refusal| refusal.is_object()) {
                member.step = Step::failed(serde_json::from_value::<Notice>(refusal.clone()).ok().map(|notice| notice.text()));
                member.settled = Some(clock.now);
            } else if index > 0 && member.id.is_none() {
                member.step = Step::failed(None);
                member.settled = Some(clock.now);
            }
        }
        (self.files_sent, self.go) = (files, Some(clock.now));
        self.touch(cx);
    }

    /// As listas das duas máquinas mudaram.
    pub(in crate::app) fn hear(&mut self, here: &[SessionInfo], there: &[SessionInfo], cx: &mut Context<Self>) {
        let clock = self.clock(cx);
        let row = |list: &[SessionInfo], name: &str| list.iter().position(|row| row.name == name);
        if self.go.is_none() {
            for member in &mut self.members { if let Some(at) = row(here, &member.name) { member.working = here[at].state == "working"; } }
            return cx.notify();
        }
        let steps: Vec<Step> = self.members.iter().map(|member| member.step.next(row(here, &member.name).map(|at| &here[at]), row(there, &member.name).is_some(), member.id.as_deref())).collect();
        self.advance(steps, clock, cx);
    }

    fn advance(&mut self, steps: Vec<Step>, clock: Clock, cx: &mut Context<Self>) {
        let mut changed = false;
        for (member, step) in self.members.iter_mut().zip(steps) {
            if member.step == step { continue; }
            changed = true;
            member.part.go(step.part, clock, PART);
            if step.settled() && member.settled.is_none() {
                member.settled = Some(clock.now + 0.35);
                if step.kind == plan::StepKind::Done { self.landed = Some(clock.now + 0.3); }
            }
            member.step = step;
        }
        if self.end.is_none() && self.members.iter().all(|member| member.step.settled()) { self.end = Some(clock.now + 0.6); changed = true; }
        if changed { self.touch(cx); }
    }

    fn open_there(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.picked.and_then(|index| self.machines.get(index)).map(|machine| machine.key.clone()) else { return };
        let name = self.members.iter().find(|member| member.step.kind == plan::StepKind::Done).map_or_else(|| self.target.name.clone(), |member| member.name.clone());
        window.close_dialog(cx);
        let hangar = self.hangar.clone();
        window.defer(cx, move |window, cx| { let _ = hangar.update(cx, |hangar, cx| hangar.open_target(&Target::new(&key, &name), window, cx)); });
    }

    fn press(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pressed = self.clock(cx).now;
        match (self.go, self.ended()) {
            (None, _) => self.start(window, cx),
            (Some(_), Some(End::All | End::Some)) => self.open_there(window, cx),
            _ => window.close_dialog(cx),
        }
    }

    fn ended(&self) -> Option<End> {
        plan::end(self.members.iter().map(|member| &member.step))
    }

    fn there_name(&self) -> String { self.machines.get(self.shown()).map(|machine| machine.name.clone()).unwrap_or_default() }

    /// O botão de agora: o que ele diz e se responde.
    fn foot_now(&self, over: bool) -> (Look, String) {
        let machine = self.there_name();
        let there = [("machine", machine.as_str())];
        if self.go.is_some() {
            return match self.ended() {
                None => (Look::Quiet, tr_shared("machine_move_leave_taking", &[])),
                Some(End::None) => (Look::Quiet, tr("close")),
                Some(_) => (Look::Plain, tr_shared("machine_move_open_there", &there)),
            };
        }
        if self.starting { return (Look::Busy, tr("machine_move_starting")); }
        let count = self.going().len();
        let label = if count > 1 { tr_shared("machine_move_take", &[("n", &count.to_string()), ("machine", &machine)]) } else { tr_shared("machine_move_go_to", &there) };
        (if count == 0 || over || self.waiting() { Look::Off } else { Look::Accent }, label)
    }

    fn footer(&mut self, over: bool, clock: Clock, cx: &mut Context<Self>) -> Stateful<Div> {
        let foot = self.foot_now(over);
        if self.foot != foot { (self.foot_before, self.foot_at) = (Some(std::mem::replace(&mut self.foot, foot)).filter(|(_, label)| !label.is_empty()), clock.now); }
        let (shown, press) = (clock.run(self.foot_at, SHOW.lasting(220)), clock.bump(self.pressed, 0.24));
        let enabled = !matches!(self.foot.0, Look::Off | Look::Busy);
        div().id("machine-move-go").debug_selector(|| "machine-move-go".into()).role(Role::Button).aria_label(self.foot.1.clone()).track_focus(&self.button).relative()
            .h(px(50. - 2. * press)).mx(px(8. * press)).my(px(press)).rounded(px(15.)).focus_visible(|el| el.shadow(vec![stage::halo(theme::accent_focus(), 0., 2., 0.)]))
            .children(self.foot_before.as_ref().filter(|_| shown < 0.99).map(face)).child(face(&self.foot).opacity(shown))
            .when(enabled, |el| el.cursor_pointer().on_click(cx.listener(|this, _, window, cx| this.press(window, cx))))
    }

    fn place(&self, index: usize) -> Place {
        let machine = &self.machines[index];
        let (status, usable) = machine.offer.status(machine.sessions);
        Place { icon: machine.icon, name: machine.name.clone(), lines: status.split(" · ").map(str::to_owned).collect(), usable }
    }

    fn stage(&self, chips: &[Chip], width: f32, clock: Clock, cx: &mut Context<Self>) -> Div {
        let shown = self.shown();
        let go = clock.since(self.go, SHOW.lasting(300));
        let good = matches!(self.ended(), Some(End::All | End::Some));
        let done = clock.since(self.end.filter(|_| good), SHOW.lasting(400));
        let others: Vec<(usize, Place)> = (0..self.machines.len()).filter(|index| *index != shown).map(|index| (index, self.place(index))).collect();
        let orbs: Vec<Orb> = self.members.iter().enumerate().filter(|(index, member)| member.on && (*index == 0 || self.go.is_some() || self.can_join(*index))).map(|(index, member)| {
            let born = member.flown.map_or(if index == 0 { 1.2 } else { 0. }, |from| from.since);
            Orb { slot: member.slot, glyph: member.glyph.clone(), shown: clock.run(born, SHOW.lasting(140)), from: member.flown, travel: member.part.value(clock, PART), sending: member.step.kind == plan::StepKind::Sending }
        }).collect();
        let files = if self.go.is_some() { self.files_sent } else { chips.iter().filter(|chip| self.picks.has(chip)).count() };
        let route = self.preview(0).and_then(Preview::route_name);
        let pick = cx.listener(|this, index: &usize, window, cx| this.pick_machine(*index, window, cx));
        popup::anchor(scene::stage(scene::Stage { width, now: clock.now, still: clock.still, here: &self.here, there: &self.place(shown), others: &others, route, riders: &orbs, slots: self.slots, files,
            files_at: self.files_at, files_from: self.files_from, files_travel: self.members.first().map_or(0., |member| member.part.value(clock, PART)), go, done, landed: self.landed,
            pick: (self.go.is_none() && !self.starting).then(|| Rc::new(move |index: usize, window: &mut Window, cx: &mut App| pick(&index, window, cx)) as Rc<dyn Fn(usize, &mut Window, &mut App)>) }), STAGE_ANCHOR)
    }

    fn note_of(&self, index: usize) -> String {
        let member = &self.members[index];
        let Some(machine) = self.picked else { return String::new() };
        match self.offer(machine, index) {
            Some(Offer::Ready(preview)) if !preview.usable() => tr_shared("machine_move_rider_refused", &[]),
            Some(Offer::Failed(_)) => tr_shared("machine_move_rider_refused", &[]),
            _ if member.working => tr_shared("machine_move_rider_working", &[]),
            Some(Offer::Ready(preview)) if preview.summarized() => tr_shared("machine_move_rider_summary", &[]),
            Some(Offer::Ready(preview)) => plan::short_size(preview.whole_bytes() + preview.bytes),
            _ => tr_shared("machine_move_status_checking", &[]),
        }
    }

    fn who(&self, width: f32, clock: Clock, cx: &mut Context<Self>) -> Div {
        let card = ((width - 20.) / 3.).floor();
        let whole = self.whole_group();
        let any = (1..self.members.len()).any(|index| self.can_join(index));
        let label = tr_shared("machine_move_whole_group", &[]);
        let head = heading(tr_shared("machine_move_who", &[])).child(div().flex().items_center().gap(px(9.)).text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(theme::body_text()).child(label.clone())
            .child(Switch::new("machine-move-group").checked(whole).disabled(!any || self.starting).accessibility_label(label)
                .on_click(cx.listener(|this, on: &bool, _, cx| this.set_group(*on, cx)))));
        let cards = self.members.iter().enumerate().map(|(index, member)| {
            let (note, free) = (self.note_of(index), self.can_join(index) && !self.starting);
            let id = SharedString::from(format!("machine-move-rider-{index}"));
            let spoken = format!("{} · {note}", member.name);
            let face = scene::rider_card(&member.glyph, member.name.clone(), note, member.lit.value(clock, LIT));
            // A esfera sai do logo do cartão, não do meio dele.
            let face = face.child(popup::anchor(div().absolute().top(px(14.)).left(px(card / 2. - 20.)).size(px(40.)), id.clone()));
            div().w(px(card)).child(scene::enter(div(), clock, 0.82 + index as f32 * 0.05).child(div().id(id).role(Role::CheckBox).aria_label(spoken)
                .aria_toggled(if member.on { Toggled::True } else { Toggled::False }).rounded(px(16.)).child(face)
                .when(free, |el| el.focusable().tab_stop(true).cursor_pointer().hover(|el| el.bg(theme::text().opacity(0.03))).active(|el| el.opacity(0.85))
                    .focus_visible(|el| el.shadow(vec![stage::halo(theme::accent_focus(), 0., 2., 0.)]))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_member(index, cx))))))
        }).collect::<Vec<_>>();
        let refused = self.picked.map(|machine| (1..self.members.len()).filter_map(|index| {
            let why = match self.offer(machine, index)? {
                Offer::Failed(text) => text.clone(),
                offer @ Offer::Ready(preview) if !preview.usable() => offer.status(0).0,
                _ => return None,
            };
            Some(line(format!("{}: {why}", self.members[index].name), theme::warning()))
        }).collect::<Vec<_>>()).unwrap_or_default();
        div().child(scene::enter(head, clock, 0.75)).child(div().flex().flex_wrap().gap(px(10.)).children(cards)).children(refused)
    }

    fn outside(&self, chips: &[Chip], clock: Clock, cx: &mut Context<Self>) -> Div {
        let folders = chips.iter().map(|chip| chip.session.as_str()).collect::<std::collections::BTreeSet<_>>().len();
        let head = heading(tr_shared("machine_move_outside", &[])).child(div().text_size(px(13.)).text_color(theme::muted()).child(tr_shared("machine_move_outside_click", &[])));
        let shown = if self.more { chips.len() } else { chips.len().min(CHIPS) };
        let faces = chips.iter().take(shown).enumerate().map(|(index, chip)| {
            let on = self.picks.has(chip);
            let path = chip.item.path.trim_end_matches('/');
            let name = if folders > 1 { format!("{} · {path}", chip.session) } else { path.to_owned() };
            let size = plan::short_size(chip.item.bytes);
            let (icon, note) = match chip.item.hint.as_deref() {
                Some("stays") => (if chip.item.path.ends_with('/') { IconName::Folder } else { IconName::FileText }, format!("{size} · {}", tr_shared("machine_move_hint_stays", &[]))),
                _ if !chip.sendable => (if chip.item.path.ends_with('/') { IconName::Folder } else { IconName::FileText }, tr_shared("machine_move_hint_blocked", &[])),
                Some("secret") => (IconName::Key, tr_shared("machine_move_hint_secret", &[])),
                Some("rebuilt") => (IconName::Folder, format!("{size} · {}", tr_shared("machine_move_hint_rebuilt", &[]))),
                _ if chip.fresh => (if chip.item.path.ends_with('/') { IconName::Folder } else { IconName::FileText }, format!("{size} · {}", tr_shared("machine_move_hint_fresh", &[]))),
                _ => (if chip.item.path.ends_with('/') { IconName::Folder } else { IconName::FileText }, size),
            };
            let id = SharedString::from(format!("machine-move-chip-{index}"));
            let (spoken, pressed) = (format!("{name} · {note}"), chip.clone());
            let face = popup::anchor(scene::chip_face(icon, name, note, if on { 1. } else { 0. }), id.clone());
            div().max_w_full().child(scene::enter(div(), clock, 1.04 + (index.min(CHIPS)) as f32 * 0.045).child(div().id(id).role(Role::CheckBox).aria_label(spoken)
                .aria_toggled(if on { Toggled::True } else { Toggled::False }).rounded(px(11.)).child(face)
                .when(!self.starting && chip.sendable, |el| el.focusable().tab_stop(true).cursor_pointer().hover(|el| el.bg(theme::text().opacity(0.04))).active(|el| el.opacity(0.85))
                    .focus_visible(|el| el.shadow(vec![stage::halo(theme::accent_focus(), 0., 2., 0.)]))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_chip(index, &pressed, cx))))))
        }).collect::<Vec<_>>();
        let rest = chips.len().saturating_sub(CHIPS);
        let more = (rest > 0).then(|| {
            let label = if self.more { tr_shared("machine_move_outside_less", &[]) } else { tr_shared("machine_move_outside_more", &[("n", &rest.to_string())]) };
            div().id("machine-move-chips-more").role(Role::Button).aria_label(label.clone()).focusable().tab_stop(true).h(px(36.)).px(px(12.)).rounded(px(11.)).flex().items_center()
                .text_size(px(13.)).text_color(theme::accent_text()).cursor_pointer().hover(|el| el.bg(theme::hover())).focus_visible(|el| el.bg(theme::hover())).child(label)
                .on_click(cx.listener(|this, _, _, cx| { this.more = !this.more; this.touch(cx); }))
        });
        div().child(scene::enter(head, clock, 1.)).child(div().flex().flex_wrap().gap(px(8.)).children(faces).children(more))
    }

    /// O que a pessoa precisa saber antes de confirmar e não cabe nas peças.
    fn notes(&self, chips: &[Chip], excess: u64, over: bool) -> Vec<Div> {
        let going = self.going();
        let machine = self.there_name();
        let mut out = Vec::new();
        let Some((_, first)) = going.first() else { return out };
        if excess > 0 { out.push(line(tr_shared("machine_move_excess", &[("size", &plan::short_size(excess)), ("machine", &machine)]), theme::warning())); }
        else if over { out.push(line(tr_shared("machine_move_outside_room", &[("machine", &machine)]), theme::warning())); }
        let lost = if first.ignored.is_none() { first.ignored_deleted.clone() } else { plan::lost(chips, &self.picks) };
        if chips.iter().any(|chip| chip.deletes && plan::stays(&chip.folder, chips, &self.picks)) { out.push(line(tr_shared("machine_move_folder_stays", &[]), theme::muted())); }
        if !lost.is_empty() { out.push(line(tr_shared("machine_move_deleted", &[("files", &lost.join(", "))]), theme::danger())); }
        if first.ignored.is_none() { out.extend(first.left_line().map(|text| line(text, theme::muted()))); }
        else if first.files_room.is_none() && first.ignored.as_ref().is_some_and(|items| !items.is_empty()) {
            out.push(line(tr_shared("machine_move_outside_old", &[("machine", &machine)]), theme::muted()));
        }
        if first.clone { out.push(line(tr("machine_move_clone_note"), theme::muted())); }
        let mut said = std::collections::BTreeSet::new();
        for notice in going.iter().flat_map(|(_, preview)| &preview.warnings).filter(|notice| notice.code != "machine_move_ignored_lost") {
            if said.insert(notice.code.clone()) { out.push(line(notice.text(), theme::muted())); }
        }
        out
    }

    fn weight(&self, chips: &[Chip], lighter: &[(String, Preview)]) -> Option<Div> {
        let going: Vec<(&str, &Preview)> = lighter.iter().map(|(name, preview)| (name.as_str(), preview)).collect();
        if going.is_empty() { return None; }
        let files: u64 = chips.iter().filter(|chip| !chip.fresh && self.picks.has(chip)).map(|chip| chip.item.bytes).sum();
        let sessions: Vec<u64> = going.iter().map(|(_, preview)| preview.bytes + preview.whole_bytes()).collect();
        let total = sessions.iter().sum::<u64>() + files;
        let part = |bytes: u64| if total == 0 { 0. } else { (bytes as f64 / total as f64) as f32 };
        Some(div().flex().flex_col().gap(px(8.)).child(scene::weight_bar(&sessions.iter().map(|bytes| part(*bytes)).collect::<Vec<_>>(), part(files)))
            .child(div().flex().items_start().justify_between().gap(px(12.)).text_size(px(13.)).text_color(theme::muted())
                .child(div().flex_1().min_w_0().whitespace_normal().child(plan::weight_text(&going)))
                .child(div().flex_shrink_0().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).font_features(chrome::tabular()).child(plan::short_size(total)))))
    }

    fn choice(&mut self, chips: &[Chip], width: f32, room: f32, clock: Clock, cx: &mut Context<Self>) -> Div {
        let inner = width - 2. * PAD;
        let lighter = self.lighter(chips);
        let (excess, over) = (Self::excess(&lighter), self.over(chips, &lighter));
        let shown: Vec<Chip> = chips.iter().filter(|chip| chip.shown).cloned().collect();
        let git = self.preview(0).map(|preview| {
            let branch = preview.branch.clone().unwrap_or_else(|| tr_shared("machine_move_detached", &[]));
            let rest = plan::git_text(preview);
            div().h(px(20.)).flex().items_center().justify_center().gap(px(7.)).text_size(px(13.)).text_color(theme::muted())
                .child(chrome::small_icon(IconName::GitBranch, 15., theme::faint()))
                .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).text_color(theme::body_text()).child(branch))
                .when(!rest.is_empty(), |el| el.child(div().flex_shrink_0().child(format!("· {rest}"))))
        });
        let who = self.takes_group().then(|| self.who(inner, clock, cx));
        let outside = (!shown.is_empty()).then(|| self.outside(&shown, clock, cx));
        let mut notes = self.notes(chips, excess, over);
        notes.extend(self.machines.iter().filter(|machine| matches!(machine.offer, Offer::Ready(_) | Offer::Failed(_))).filter_map(|machine| {
            let (why, usable) = machine.offer.status(0);
            (!usable).then(|| line(format!("{}: {why}", machine.name), theme::warning()))
        }));
        let retry = self.api.is_some() && (self.machines.iter().any(|m| matches!(m.offer, Offer::Failed(_))) || self.members.iter().any(|m| m.offers.values().any(|offer| matches!(offer, Offer::Failed(_)))));
        let weight = self.weight(chips, &lighter).map(|weight| scene::enter(weight, clock, 1.25));
        let error = self.error.clone().map(|error| div().id("machine-move-error").role(Role::Alert).text_size(px(13.)).text_color(theme::danger()).whitespace_normal().child(error));
        let footer = self.footer(over || excess > 0, clock, cx);
        div().flex().flex_col()
            .child(div().id("machine-move-body").max_h(px(room)).overflow_y_scroll().px(px(PAD)).pb(px(4.)).flex().flex_col()
                .children(git.map(|git| scene::enter(git, clock, 0.65))).children(who).children(outside)
                .when(!notes.is_empty(), |el| el.child(div().mt(px(12.)).flex().flex_col().gap(px(4.)).children(notes))))
            .child(div().px(px(PAD)).pt(px(18.)).pb(px(PAD)).flex().flex_col().gap(px(16.)).children(weight).children(error)
                .when(retry, |el| el.child(div().flex().justify_center().child(Button::new("machine-move-retry").ghost().small().label(tr("retry"))
                    .on_click(cx.listener(|this, _, window, cx| this.load(window, cx))))))
                .child(footer))
    }

    fn journey(&mut self, room: f32, clock: Clock, cx: &mut Context<Self>) -> Div {
        let machine = self.there_name();
        let steps: Vec<Step> = self.members.iter().map(|member| member.step.clone()).collect();
        let (title, sub, _) = plan::headline(&steps, &machine);
        let start = self.go.unwrap_or_default();
        let changed = clock.since(self.end, SHOW.lasting(260));
        let settling = if self.end.is_some_and(|end| clock.now >= end) { changed } else { 1. };
        let rows = self.members.iter().enumerate().map(|(index, member)| {
            let settled = member.settled.map_or(0., |at| clock.spring(at, 0.5));
            scene::enter(div(), clock, start + 0.26 + index as f32 * 0.06).child(scene::step_row(&member.glyph, member.name.clone(), &member.step, &machine, member.part.value(clock, PART), settled))
        }).collect::<Vec<_>>();
        let footer = self.footer(false, clock, cx);
        div().flex().flex_col()
            .child(div().id("machine-move-title").role(Role::Status).aria_label(format!("{title}. {sub}")).px(px(20.)).pb(px(18.)).flex().flex_col().items_center().gap(px(7.)).opacity(settling)
                .child(div().text_center().text_size(px(25.)).line_height(relative(1.15)).font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(title))
                .child(div().text_center().text_size(px(14.)).text_color(theme::muted()).whitespace_normal().child(sub)))
            .child(div().id("machine-move-steps").role(Role::List).max_h(px(room)).overflow_y_scroll().px(px(PAD)).flex().flex_col().gap(px(8.)).children(rows))
            .child(div().px(px(PAD)).pt(px(18.)).pb(px(PAD)).child(footer))
    }

    /// A janela de amostra anda sozinha até o fim, uma sessão por vez.
    fn play(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let count = this.read_with(cx, |this, _| this.members.len()).unwrap_or_default();
            for index in 0..count {
                for tick in 0..=9 {
                    cx.background_executor().timer(Duration::from_millis(if tick == 0 { 700 } else { 190 })).await;
                    let step = match tick {
                        0..=7 => Step::at(plan::StepKind::Sending, 0.08 + 0.115 * tick as f32, Some((tick + 1) * 9 * 1024 * 1024)),
                        8 => Step::at(plan::StepKind::Opening, 0.94, None),
                        _ => Step::at(plan::StepKind::Done, 1., None),
                    };
                    let moved = this.update(cx, |this, cx| {
                        let mut steps: Vec<Step> = this.members.iter().map(|member| member.step.clone()).collect();
                        steps[index] = step;
                        let clock = this.clock(cx);
                        this.advance(steps, clock, cx);
                    });
                    if moved.is_err() { return; }
                }
            }
        }).detach();
    }
}

fn heading(text: String) -> Div {
    div().mt(px(18.)).mb(px(9.)).h(px(28.)).flex().items_center().justify_between().text_size(px(15.)).child(div().font_weight(FontWeight::SEMIBOLD).child(text))
}

fn line(text: String, color: Hsla) -> Div { div().mt(px(4.)).text_size(px(13.)).text_color(color).whitespace_normal().child(text) }

fn face((look, label): &(Look, String)) -> Div {
    let face = div().absolute().inset_0().px(px(12.)).rounded(px(15.)).flex().items_center().justify_center().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD)
        .child(div().min_w_0().truncate().child(label.clone()));
    match look {
        Look::Off => face.bg(theme::text().opacity(0.07)).text_color(theme::faint()),
        Look::Accent => face.bg(stage::accent_fill()).text_color(theme::on_accent()),
        Look::Busy => face.bg(theme::accent_dim()).text_color(theme::accent_text()),
        Look::Quiet => face.bg(theme::text().opacity(0.07)).text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(theme::muted()),
        Look::Plain => face.bg(theme::text()).text_color(theme::raised()),
    }
}

impl Render for MoveDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let clock = self.clock(cx);
        if !clock.still && clock.now < self.lively { window.request_animation_frame(); }
        let viewport = window.viewport_size();
        let width = (WIDTH - 2.).min(f32::from(viewport.width) - 50.);
        let empty = self.machines.is_empty();
        let close = div().id("machine-move-close").role(Role::Button).aria_label(tr("close")).focusable().tab_stop(true).absolute().right(px(14.)).top(px(13.)).size(px(30.)).rounded(px(9.))
            .flex().items_center().justify_center().cursor_pointer().hover(|el| el.bg(theme::hover())).focus_visible(|el| el.bg(theme::hover()))
            .child(chrome::small_icon(IconName::Close, 18., theme::faint())).on_click(cx.listener(|_, _, window, cx| window.close_dialog(cx)));
        let title = div().relative().h(px(TITLE)).flex_shrink_0().flex().items_center().justify_center().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD)
            .child(tr_shared("machine_move_title", &[])).child(close);
        let good = matches!(self.ended(), Some(End::All | End::Some));
        let done = clock.since(self.end.filter(|_| good), SHOW.lasting(400));
        let (accent, success) = (theme::accent(), theme::success());
        let glow = |color: Hsla, part: f32| div().absolute().left_0().right_0().top_0().h(px(330.)).rounded_t(px(RADIUS - 1.)).opacity(part)
            .bg(linear_gradient(180., linear_color_stop(color.opacity(0.18), 0.), linear_color_stop(color.opacity(0.), 1.)));
        let content = if empty {
            div().px(px(PAD)).pb(px(PAD)).child(div().id("machine-move-empty").role(Role::Status).text_size(px(14.)).text_center().text_color(theme::muted()).whitespace_normal().child(tr_shared("machine_move_empty", &[])))
        } else {
            let room = (f32::from(viewport.height) - 64. - TITLE - scene::height(self.machines.len().saturating_sub(1)) - FOOT).max(120.);
            let chips = if self.go.is_some() { Vec::new() } else { self.chips() };
            let stage = self.stage(&chips, width, clock, cx);
            let below = if self.go.is_some() { self.journey(room, clock, cx) } else { self.choice(&chips, width, room, clock, cx) };
            // O palco é desenhado por último: a esfera que sai do cartão passa por cima dele.
            div().relative().child(below.pt(px(scene::height(self.machines.len().saturating_sub(1))))).child(stage.absolute().left_0().top_0())
        };
        let wanted = self.measured.get();
        if wanted > 0. { if self.height.to == 0. { self.height = Glide { from: wanted, to: wanted, at: 0. }; } else { self.height.go(wanted, clock, GROW); } }
        let measured = self.measured.clone();
        let probe = canvas(move |bounds, window, _| {
            let tall = f32::from(bounds.size.height);
            if (measured.replace(tall) - tall).abs() > 0.5 { window.on_next_frame(|window, _| window.refresh()); }
        }, |_, _, _, _| {}).absolute().inset_0();
        let height = self.height.value(clock, GROW);
        div().id("machine-move").debug_selector(|| "machine-move".into()).relative().w_full().overflow_hidden().rounded(px(RADIUS - 1.)).text_color(theme::text())
            .when(self.height.to > 0., |el| el.h(px(height)))
            .child(glow(accent, 1. - done)).when(done > 0.01, |el| el.child(glow(success, done)))
            .child(div().relative().w_full().flex_shrink_0().flex().flex_col().child(probe).child(title).child(content))
    }
}

/// O Esc e o clique fora fecham a janela a qualquer hora: a ida segue sozinha.
pub(in crate::app) fn show(view: Entity<MoveDialog>, window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, _, _| popup::dialog_rounded(dialog, RADIUS).w(px(WIDTH)).p_0().centered().close_button(false).on_ok(enter_to_focused).child(view.clone()));
}
