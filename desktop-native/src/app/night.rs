//! Modo noite (`/api/night`, só do dono): o retrato de cada máquina própria, ligar, desligar e mudar a noite em curso.
//! A pílula da barra, o popover, a página do relatório e a nota da conversa moram nos arquivos de dentro.
use super::*;
use super::sidebar::Target;
use crate::night as calc;
use chrono::{DateTime, Local};
use hangar_api::night::{NightAction, NightChoice, NightReport, NightSession, NightStart, NightView, NightWaiting};
use std::{cell::Cell, rc::Rc};

mod dial;
mod note;
mod popover;
mod report;
use super::chrome::tabular;
use dial::{night_button, round_button};
pub(crate) use dial::{Dial, dial_view, pill_face};
pub(super) use dial::outside_tag;
pub(super) use note::is_night_choice;

/// O ritmo do sinal de presença: quem muda pelo celular aparece aqui em até meio minuto.
const READ_EVERY: Duration = Duration::from_secs(30);
/// Com o relatório sendo montado a leitura aperta, para o "Bom dia" não esperar a volta inteira.
const CLOSING_EVERY: Duration = Duration::from_secs(10);
/// Máquina que caiu com o modo ligado: passado isto do fim, ela não segura mais a pílula.
const OVERDUE: f64 = 120.;
/// Ligar instala a trava dos agentes antes de responder.
const START_WAIT: u64 = 30;

#[derive(Clone, Debug, PartialEq)]
enum Trouble { Outdated, Offline, Refused(String) }

/// `at` é quando `view` chegou aqui.
#[derive(Default)]
struct Machine { key: String, label: String, view: Option<NightView>, at: Option<Instant>, trouble: Option<Trouble> }

impl Machine {
    /// O relógio da máquina agora: o dela na última leitura mais o tempo que passou aqui.
    fn now(&self) -> f64 { self.view.as_ref().map_or(0., |view| view.now) + self.at.map_or(0., |at| at.elapsed().as_secs_f64()) }

    /// Ligado sem hora de fim é estado que o servidor não leu: segue ligado, para poder desligar.
    fn on(&self) -> bool {
        self.view.as_ref().is_some_and(|view| view.on && !view.closing && view.ends_at.is_none_or(|end| self.now() < end + OVERDUE))
    }

    /// Parou de responder e a hora do fim já passou: a última leitura não segura o relatório nem o Ligar das outras.
    fn lost(&self) -> bool {
        self.trouble.is_some() && self.view.as_ref().and_then(|view| view.ends_at).is_some_and(|end| self.now() >= end + OVERDUE)
    }

    fn closing(&self) -> bool { !self.lost() && self.view.as_ref().is_some_and(|view| view.closing) }

    fn closing_failed(&self) -> bool { self.closing() && self.view.as_ref().is_some_and(|view| view.closing_failed) }

    fn ready(&self) -> bool { self.view.is_some() && self.trouble.is_none() }

    fn sessions(&self) -> &[NightSession] { self.view.as_ref().map_or(&[], |view| &view.sessions) }

    /// Por que esta máquina fica fora.
    fn trouble_text(&self) -> Option<String> {
        self.trouble.as_ref().map(|trouble| match trouble {
            Trouble::Outdated => tr_shared("night_machine_outdated", &[]),
            Trouble::Offline => tr_shared("night_machine_offline", &[]),
            Trouble::Refused(why) => why.clone(),
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Panel { #[default] Main, Sessions, Machines }

/// A página: a lista das noites ou uma delas.
#[derive(Clone, Debug, PartialEq)]
enum Page { History, Night(String) }

/// Os relatórios de uma máquina.
struct Shelf { key: String, label: String, loading: bool, error: Option<String>, list: Vec<NightReport> }

/// Autorizar ou trocar em curso.
#[derive(Clone, Debug, PartialEq)]
enum Acting { Busy, Done, Failed(String) }

#[derive(Default)]
pub(super) struct Night {
    machines: Vec<Machine>,
    seq: u64,
    pending: usize,
    /// Uma releitura rápida já marcada, com alguma máquina fechando a noite.
    following: bool,
    was_on: bool,

    pub(super) open: bool,
    panel: Panel,
    opened_at: Option<Instant>,
    /// O minuto escolhido no mostrador; sem ele vale o fim da noite em curso ou o padrão.
    minute: Option<u32>,
    excluded: HashSet<Target>,
    can_merge: HashSet<Target>,
    /// A chave "todas podem mesclar" mexida aqui; sem ela, vale a de cada máquina. `can_merge` segue com a escolha de cada sessão.
    merge_all: Option<bool>,
    /// Máquinas desmarcadas antes de ligar.
    left_out: HashSet<String>,
    pub(super) dragging: bool,
    dial: Rc<Cell<Option<Bounds<Pixels>>>>,
    focus: Option<FocusHandle>,
    search: Option<Entity<InputState>>,
    /// A última atividade de cada sessão, `None` na oculta. Lida ao abrir a lista: a linha que trocasse de lugar sob o
    /// ponteiro liberaria o merge da sessão errada.
    places: HashMap<Target, Option<f64>>,
    _search_events: Option<Subscription>,

    busy: bool,
    /// Mudou com um pedido em curso: sai outro quando ele voltar.
    dirty: bool,
    /// Desligar pedido com um pedido em curso.
    stop_after: bool,
    joining: HashSet<String>,
    /// Quem manda o aviso do fim.
    holder: Option<String>,
    /// O que falhou no último pedido, por máquina: não esconde as que ligaram.
    errors: Vec<(String, String)>,

    page: Option<Page>,
    from_history: bool,
    /// O anel desenha uma vez por relatório aberto.
    drawn: Option<(String, Instant)>,
    reports: Vec<Shelf>,
    /// `reports` juntos por noite; refeito quando eles mudam, porque o anel desenha a página a cada quadro.
    nights: Vec<calc::Joined>,
    reports_seq: u64,
    /// Relatórios que já abriram neste app.
    shown: HashSet<String>,
    /// Por máquina, relatório e item: o servidor numera os itens de novo em cada relatório.
    acting: HashMap<(String, String, String), Acting>,
    /// Os pedidos com o comando à mostra inteiro.
    unfolded: HashSet<String>,
    /// Uma conversa guardada sendo procurada.
    finding: bool,
    _change_events: Option<Subscription>,

    /// As áreas que o relógio da contagem redesenha no segundo seguinte; vazio, ele está parado.
    ticking: panes::AreaSet,
    /// Quando cada pergunta desta noite apareceu: prazo lido antes disso é de outra.
    asked: HashMap<String, Instant>,
}

impl Night {
    fn on(&self) -> bool { self.machines.iter().any(Machine::on) }

    fn closing(&self) -> bool { self.machines.iter().any(Machine::closing) }

    fn views(&self) -> impl Iterator<Item = &NightView> { self.machines.iter().filter(|machine| !machine.lost()).filter_map(|machine| machine.view.as_ref()) }

    fn acting(&self, server: &str, report: &str, item: &str) -> Option<&Acting> {
        self.acting.get(&(server.to_owned(), report.to_owned(), item.to_owned()))
    }

    /// As máquinas da noite em curso. A primeira manda o aviso do fim, e quem já o mandava segue mandando.
    fn members(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.machines.iter().filter(|machine| machine.on() || self.joining.contains(&machine.key))
            .map(|machine| machine.key.clone()).collect();
        keys.sort_by_key(|key| self.holder.as_deref() != Some(key.as_str()));
        keys
    }

    /// O que o Desligar alcança: quem está na noite e quem não consegue fechar o relatório dela.
    fn stoppable(&self, only: Option<&str>) -> HashSet<String> {
        self.machines.iter().filter(|machine| (machine.on() || machine.closing_failed()) && only.is_none_or(|key| key == machine.key))
            .map(|machine| machine.key.clone()).collect()
    }

    /// `key` saiu da noite: se o aviso do fim era dela, ou se não se sabe de quem é, a noite vai de novo às que ficaram.
    fn hand_over(&mut self, key: &str) {
        if self.holder.as_deref().is_none_or(|holder| holder == key) { (self.holder, self.dirty) = (None, true); }
    }

    fn join_reports(&mut self) { self.nights = calc::join(self.reports.iter().map(|shelf| (shelf.key.as_str(), shelf.list.as_slice()))); }

    fn machine(&self, key: &str) -> Option<&Machine> { self.machines.iter().find(|machine| machine.key == key) }

    /// A máquina que diz o começo e o fim: a primeira ligada que tem hora.
    fn clocked(&self) -> Option<&Machine> {
        self.machines.iter().find(|machine| machine.on() && machine.view.as_ref().is_some_and(|view| view.ends_at.is_some()))
    }

    /// Esta máquina está (ou vai entrar) na noite.
    fn joins(&self, machine: &Machine) -> bool {
        if self.on() { machine.on() || self.joining.contains(&machine.key) } else { machine.ready() && !self.left_out.contains(&machine.key) }
    }

    fn end(&self, now: &DateTime<Local>) -> DateTime<Local> {
        let running = || self.clocked().and_then(|machine| local(machine.view.as_ref()?.ends_at?));
        self.minute.map(|minute| calc::end_at(now, minute)).or_else(running).unwrap_or_else(|| calc::default_end(now))
    }

    /// Segundos até o fim; da noite em curso, pelo relógio da máquina dela.
    fn left(&self, now: &DateTime<Local>) -> f64 {
        match self.clocked().filter(|_| self.minute.is_none()) {
            Some(machine) => (machine.view.as_ref().and_then(|view| view.ends_at).unwrap_or_default() - machine.now()).max(0.),
            None => (self.end(now) - *now).num_seconds().max(0) as f64,
        }
    }

    fn started(&self) -> Option<DateTime<Local>> {
        self.machines.iter().filter(|machine| machine.on()).find_map(|machine| local(machine.view.as_ref()?.started_at?))
    }

    fn excludes(&self, server: &str, name: &str) -> bool { self.excluded.contains(&Target::new(server, name)) }

    /// Todas liberadas nesta máquina. A que não conhece a chave fica de fora: mandar todas pelo nome apagaria a escolha de
    /// cada uma, e desligar não a traria de volta.
    fn releases(&self, machine: &Machine) -> bool {
        machine.view.as_ref().and_then(|view| view.merge_all).is_some_and(|now| self.merge_all.unwrap_or(now))
    }

    /// A chave da tela. A leitura guardada de quem caiu só fala quando ninguém da noite responde.
    fn all_released(&self) -> bool {
        self.merge_all.unwrap_or_else(|| {
            let answering = self.machines.iter().any(|machine| machine.on() && machine.ready());
            self.machines.iter().any(|machine| machine.on() && (machine.ready() || !answering) && self.releases(machine))
        })
    }

    fn merges(&self, server: &str, name: &str) -> bool {
        !self.excludes(server, name) && (self.can_merge.contains(&Target::new(server, name)) || self.machine(server).is_some_and(|machine| self.releases(machine)))
    }

    /// As sessões da lista, das mais recentes, sem as ocultas; a oculta que já tem ajuste fica no fim, para o merge
    /// liberado não sumir de vista.
    fn listed<'a>(&self, machine: &'a Machine) -> Vec<&'a NightSession> {
        let mut rows: Vec<(f64, &NightSession)> = machine.sessions().iter().filter_map(|session| {
            let target = Target::new(&machine.key, &session.name);
            let place = self.places.get(&target);
            let shown = !matches!(place, Some(None)) || self.excluded.contains(&target) || self.can_merge.contains(&target);
            shown.then(|| (place.copied().flatten().unwrap_or(-1.), session))
        }).collect();
        rows.sort_by(|a, b| b.0.total_cmp(&a.0));
        rows.into_iter().map(|(_, session)| session).collect()
    }

    /// A oculta em que se mexeu fica à vista até a lista fechar: sumir ao desfazer poria outra linha sob o ponteiro.
    fn keep(&mut self, target: &Target) {
        if let Some(place @ None) = self.places.get_mut(target) { *place = Some(-1.); }
    }

    /// Tirar uma de "todas" deixa as outras liberadas, agora uma a uma.
    fn release(&mut self, target: Target, can: bool) {
        if !can && self.machine(&target.server).is_some_and(|machine| self.releases(machine)) {
            let released: Vec<Target> = self.machines.iter().filter(|machine| self.releases(machine))
                .flat_map(|machine| machine.sessions().iter().map(|s| Target::new(&machine.key, &s.name)))
                .filter(|target| !self.excluded.contains(target)).collect();
            self.can_merge.extend(released);
            self.merge_all = Some(false);
        }
        if can { self.can_merge.insert(target); } else { self.can_merge.remove(&target); }
    }

    /// Sessões das máquinas da noite: quantas há, quantas ficam fora e quantas podem mesclar.
    fn counts(&self) -> (usize, usize, usize) {
        self.machines.iter().filter(|machine| self.joins(machine)).flat_map(|machine| machine.sessions().iter().map(move |s| (machine, s)))
            .fold((0, 0, 0), |(all, out, merge), (machine, s)| (all + 1, out + usize::from(self.excludes(&machine.key, &s.name)),
                merge + usize::from(self.merges(&machine.key, &s.name))))
    }

    /// Com o modo ligado, o que vale é o que as máquinas dizem; ao acabar, a escolha daquela noite sai junto.
    fn absorb(&mut self) {
        if self.busy || self.dirty { return; }
        let on = self.on();
        if on {
            // Ligada por outro aparelho: a hora marcada aqui era de uma noite que não começou.
            if !self.was_on { self.minute = None; }
            self.merge_all = None;
            for machine in self.machines.iter().filter(|machine| machine.on()) {
                for session in machine.sessions() {
                    let target = Target::new(&machine.key, &session.name);
                    if session.included { self.excluded.remove(&target); } else { self.excluded.insert(target.clone()); }
                    if session.can_merge { self.can_merge.insert(target); } else { self.can_merge.remove(&target); }
                }
            }
        } else if self.was_on {
            self.excluded.clear();
            self.can_merge.clear();
            self.asked.clear();
            (self.minute, self.holder, self.merge_all) = (None, None, None);
        }
        self.was_on = on;
    }

    /// O pedido de ligar ou mudar a noite em `machine`; o aviso do fim entra na hora de mandar.
    fn request(&self, machine: &Machine, id: &str, ends_at: f64) -> NightStart {
        let names = |pick: &dyn Fn(&str) -> bool| machine.sessions().iter().map(|s| s.name.clone()).filter(|name| pick(name)).collect();
        let picked = |name: &str| !self.excludes(&machine.key, name) && self.can_merge.contains(&Target::new(&machine.key, name));
        // Sem mexer na chave, a máquina da noite fica com a que tem: outro aparelho pode tê-la trocado. Quem entra segue a da tela.
        let merge_all = machine.view.as_ref().and_then(|view| view.merge_all).and_then(|_| if machine.on() { self.merge_all } else { Some(self.all_released()) });
        NightStart { id: id.to_owned(), ends_at, excluded: names(&|name| self.excludes(&machine.key, name)),
            can_merge: names(&picked), merge_all, notify: false, known: Some(names(&|_| true)) }
    }
}

fn local(at: f64) -> Option<DateTime<Local>> { DateTime::from_timestamp(at as i64, 0).map(|at| at.with_timezone(&Local)) }

fn decode<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, Failure> {
    serde_json::from_value(value).map_err(|_| Failure::local("invalid_response"))
}

fn trouble_of(error: &Failure) -> Trouble {
    if api::route_missing(error) { Trouble::Outdated }
    else if error.status.is_none() && error.detail != "invalid_response" { Trouble::Offline }
    else { Trouble::Refused(failure_text(error)) }
}

fn failure_text(error: &Failure) -> String {
    if api::route_missing(error) { tr_shared("night_machine_outdated", &[]) } else { Hangar::fetch_failure(error) }
}

/// Muda algo que se vê: o relógio da máquina anda em toda leitura e não conta.
fn differs(old: Option<&NightView>, new: &NightView) -> bool { old.is_none_or(|old| NightView { now: new.now, ..old.clone() } != *new) }

/// A contagem de uma pergunta espera esta leitura: a anterior (`read`) é de antes dela, e a nova pode vir igual.
fn awaited<T: PartialOrd>(read: Option<T>, asked: impl IntoIterator<Item = T>) -> bool {
    asked.into_iter().any(|since| read.as_ref().is_none_or(|at| *at <= since))
}

type Job = (String, Api, NightStart);

async fn start_one((key, api, mut start): Job, notify: bool) -> (String, Result<NightView, Failure>) {
    start.notify = notify;
    let body = serde_json::to_value(&start).unwrap_or_default();
    let answer = api.server_send(reqwest::Method::POST, &["night"], Some(body), START_WAIT).await;
    (key, answer.and_then(decode))
}

/// A resposta pode ter se perdido com o modo já ligado lá: outra dona do aviso do fim mandaria um segundo.
async fn lit(api: &Api, id: &str) -> bool {
    api.server_read(&["night"], &[], 10).await.and_then(decode::<NightView>).is_ok_and(|view| view.on && view.id.as_deref() == Some(id))
}

/// Só uma máquina manda o aviso do fim: a primeira que ligar; as outras seguem juntas, sem ele.
/// `already` são as que já estavam nesta noite: ligada, nelas, não prova que o pedido chegou.
async fn start_all(jobs: Vec<Job>, already: HashSet<String>) -> (Option<String>, Vec<(String, Result<NightView, Failure>)>) {
    let (mut holder, mut out, mut rest) = (None, Vec::new(), jobs.into_iter());
    for job in rest.by_ref() {
        let (key, api, id) = (job.0.clone(), job.1.clone(), job.2.id.clone());
        let answer = start_one(job, true).await;
        let holds = answer.1.is_ok() || !already.contains(&key) && lit(&api, &id).await;
        out.push(answer);
        if holds { holder = Some(key); break; }
    }
    out.extend(futures::future::join_all(rest.map(|job| start_one(job, false))).await);
    (holder, out)
}

impl Hangar {
    pub(super) fn start_night(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| loop {
            let read = this.update_in(cx, |this, window, cx| if !this.window_tray.hidden && !this.night.busy { this.night_read(window, cx); });
            if read.is_err() { break; }
            cx.background_executor().timer(READ_EVERY).await;
        }).detach();
    }

    /// Lê o retrato de toda máquina própria; cada uma aparece quando responde, e a que não responde guarda o último.
    fn night_read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.night.seq += 1;
        let seq = self.night.seq;
        let sources = self.worktree_sources();
        let mut before: HashMap<String, Machine> = self.night.machines.drain(..).map(|machine| (machine.key.clone(), machine)).collect();
        self.night.machines = sources.iter().map(|(key, label, _)| match before.remove(key) {
            Some(machine) => Machine { label: label.clone(), ..machine },
            None => Machine { key: key.clone(), label: label.clone(), ..Default::default() },
        }).collect();
        self.night.pending = sources.len();
        for (key, _, api) in sources {
            let answer = spawn_request(&self.runtime, async move { api.server_read(&["night"], &[], 10).await.and_then(decode::<NightView>) });
            cx.spawn_in(window, async move |this, cx| {
                let answer = answer.await;
                let _ = this.update_in(cx, |this, window, cx| this.night_received(seq, &key, answer, window, cx));
            }).detach();
        }
    }

    fn night_received(&mut self, seq: u64, key: &str, answer: Result<NightView, Failure>, window: &mut Window, cx: &mut Context<Self>) {
        if self.night.seq != seq { return; }
        self.night.pending = self.night.pending.saturating_sub(1);
        let mut changed = self.night.open;
        if let Some(machine) = self.night.machines.iter_mut().find(|machine| machine.key == key) {
            match answer {
                Ok(view) => {
                    changed |= machine.trouble.is_some() || awaited(machine.at, self.night.asked.values().copied()) || differs(machine.view.as_ref(), &view);
                    (machine.view, machine.at, machine.trouble) = (Some(view), Some(Instant::now()), None);
                }
                Err(error) => {
                    let trouble = Some(trouble_of(&error));
                    changed |= machine.trouble != trouble;
                    if trouble == Some(Trouble::Outdated) { machine.view = None; }
                    machine.trouble = trouble;
                }
            }
        }
        let was_on = self.night.was_on;
        self.night.absorb();
        if changed || was_on != self.night.was_on { self.night_redraw(cx); }
        if self.night.pending == 0 { self.night_round_done(window, cx); }
    }

    fn night_round_done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.night.closing() { self.night_follow(window, cx); return; }
        // Na volta, o relatório abre uma vez, sem passar por cima do que a pessoa já abriu.
        if !window.is_window_active() || self.connection_dialog || window.has_active_dialog(cx) || self.page_open() || self.search.open
            || self.setup.is_some() || self.popup_open() { return; }
        if let Some(id) = calc::to_open(self.night.views(), &self.night.shown) { self.open_night(id, false, window, cx); }
    }

    fn night_follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.night.following, true) { return; }
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(CLOSING_EVERY).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.night.following = false;
                if !this.night.busy { this.night_read(window, cx); }
            });
        }).detach();
    }

    /// A pílula, as linhas das sessões, a pergunta com contagem e o popover, que é da raiz.
    fn night_redraw(&self, cx: &mut Context<Self>) {
        let areas = panes::AreaSet::TOP | panes::AreaSet::NAV;
        self.notify_areas(if self.night.asked.is_empty() { areas } else { areas | panes::AreaSet::BOTTOM | panes::AreaSet::SIDE }, cx);
    }

    /// A sessão ficou fora da noite em curso.
    pub(super) fn night_outside(&self, server: &str, name: &str) -> bool {
        self.night.was_on && self.night.machine(server).is_some_and(Machine::on) && self.night.excludes(server, name)
    }

    /// Com a sessão no modo, o aviso dela espera o relatório: o dono está dormindo.
    pub(super) fn night_quiet(&self, server: &str, name: &str) -> bool {
        let included = |machine: &Machine| machine.on() && machine.sessions().iter().any(|session| session.name == name && session.included);
        self.night.was_on && self.night.machine(server).is_some_and(included)
    }

    /// O clique na lua: o relatório que ninguém viu vem antes do popover.
    pub(super) fn night_click(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.night.open { self.close_night_popover(window, cx); return; }
        match calc::to_open(self.night.views(), &HashSet::new()) {
            Some(id) => self.open_night(id, false, window, cx),
            None => self.open_night_popover(window, cx),
        }
    }

    fn night_turn_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.night.busy || self.night.closing() { return; }
        let mut raw = [0u8; 4];
        if ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut raw).is_err() {
            crate::log_line("modo noite: sem número aleatório para o id; não ligou");
            window.push_notification(Notification::error(format!("{}: {}", tr_shared("night_title", &[]), tr_shared("erro_desconhecido", &[]))), cx);
            return;
        }
        let now = Local::now();
        let id = calc::new_id(now.timestamp_millis().max(0) as u64, u32::from_le_bytes(raw));
        let ends_at = self.night.end(&now).timestamp() as f64;
        let keys = self.night.machines.iter().filter(|machine| self.night.joins(machine)).map(|machine| machine.key.clone()).collect();
        self.night_send(id, ends_at, keys, window, cx);
    }

    /// A hora, as sessões ou as máquinas mudaram: com o modo ligado, a noite em curso muda junto, com o mesmo id.
    fn night_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.night_redraw(cx);
        if !self.night.on() { return; }
        if self.night.busy { self.night.dirty = true; return; }
        // Sem hora de fim não há o que repetir ao servidor: só dá para desligar.
        let Some((id, ends_at)) = self.night.clocked().and_then(|machine| machine.view.as_ref()).and_then(|view| Some((view.id.clone()?, view.ends_at?))) else { return };
        let ends_at = match self.night.minute { Some(_) => self.night.end(&Local::now()).timestamp() as f64, None => ends_at };
        let keys = self.night.members();
        self.night_send(id, ends_at, keys, window, cx);
    }

    fn night_send(&mut self, id: String, ends_at: f64, keys: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let mut apis: HashMap<String, Api> = self.worktree_sources().into_iter().map(|(key, _, api)| (key, api)).collect();
        let jobs: Vec<Job> = keys.iter().filter_map(|key| {
            let machine = self.night.machine(key)?;
            Some((key.clone(), apis.remove(key)?, self.night.request(machine, &id, ends_at)))
        }).collect();
        if jobs.is_empty() { return; }
        let already = self.night.machines.iter().filter(|machine| machine.on() && machine.view.as_ref().is_some_and(|view| view.id.as_ref() == Some(&id)))
            .map(|machine| machine.key.clone()).collect();
        // A leitura que saiu antes deste pedido traria o estado velho por cima do novo.
        (self.night.seq, self.night.pending) = (self.night.seq + 1, 0);
        (self.night.busy, self.night.dirty) = (true, false);
        self.night.errors.clear();
        self.night_redraw(cx);
        let answers = spawn_request(&self.runtime, async move { Ok(start_all(jobs, already).await) });
        cx.spawn_in(window, async move |this, cx| {
            let (holder, answers) = answers.await.unwrap_or_default();
            let _ = this.update_in(cx, |this, window, cx| { this.night.holder = holder; this.night_answered(answers, window, cx); });
        }).detach();
    }

    fn night_stop(&mut self, only: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.night.busy { self.night.stop_after = true; return; }
        let keys = self.night.stoppable(only.as_deref());
        let jobs: Vec<(String, Api)> = self.worktree_sources().into_iter().filter(|(key, _, _)| keys.contains(key)).map(|(key, _, api)| (key, api)).collect();
        if jobs.is_empty() { return; }
        (self.night.seq, self.night.pending) = (self.night.seq + 1, 0);
        self.night.busy = true;
        self.night.errors.clear();
        self.night_redraw(cx);
        let answers = spawn_request(&self.runtime, async move {
            Ok(futures::future::join_all(jobs.into_iter().map(|(key, api)| async move {
                let answer = api.server_send(reqwest::Method::POST, &["night", "stop"], Some(json!({})), START_WAIT).await;
                (key, answer.and_then(decode::<NightView>))
            })).await)
        });
        cx.spawn_in(window, async move |this, cx| {
            let answers = answers.await.unwrap_or_default();
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(key) = &only && answers.iter().any(|(_, answer)| answer.is_ok()) { this.night.hand_over(key); }
                this.night_answered(answers, window, cx);
            });
        }).detach();
    }

    /// A volta de ligar, mudar ou desligar: só fica ligado onde a máquina disse que ligou.
    fn night_answered(&mut self, answers: Vec<(String, Result<NightView, Failure>)>, window: &mut Window, cx: &mut Context<Self>) {
        self.night.busy = false;
        self.night.joining.clear();
        for (key, answer) in answers {
            let Some(machine) = self.night.machines.iter_mut().find(|machine| machine.key == key) else { continue };
            match answer {
                Ok(view) => (machine.view, machine.at, machine.trouble) = (Some(view), Some(Instant::now()), None),
                Err(error) => self.night.errors.push((machine.label.clone(), failure_text(&error))),
            }
        }
        if !self.night.open {
            for (server, error) in &self.night.errors {
                window.push_notification(Notification::error(tr_shared("night_failed_on", &[("server", server), ("error", error)])), cx);
            }
        }
        // O segundo toque no Desligar não acha mais o que desligar: segue adiante para o resultado aparecer.
        if std::mem::take(&mut self.night.stop_after) && !self.night.stoppable(None).is_empty() {
            self.night.dirty = false;
            self.night_stop(None, window, cx);
            return;
        }
        if self.night.dirty && self.night.on() { self.night.dirty = false; self.night_changed(window, cx); return; }
        self.night.dirty = false;
        // A hora escolhida já está na noite em curso; onde nada ligou, ela continua no mostrador.
        if self.night.on() { self.night.minute = None; }
        self.night.absorb();
        self.night_redraw(cx);
        if self.night.closing() { self.night_follow(window, cx); }
    }

    pub(super) fn night_unavailable(&self) -> bool { self.night.machines.is_empty() }

    pub(super) fn night_running(&self) -> bool { self.night.on() }

    /// O nome no menu "…": ligado, diz até quando.
    pub(super) fn night_label(&self) -> String {
        let night = &self.night;
        night.clocked().filter(|_| night.on()).map_or_else(|| tr_shared("night_title", &[]),
            |_| tr_shared("night_until_long", &[("time", &calc::clock(&night.end(&Local::now())))]))
    }

    /// A lua da barra do topo; ligada, a pílula com a hora do fim.
    pub(super) fn render_night_button(&self, cx: &mut Context<Self>) -> Button {
        let night = &self.night;
        let click = cx.listener(|this, _: &ClickEvent, window, cx| this.night_click(window, cx));
        if night.on() {
            let until = |key: &'static str| match night.clocked() {
                Some(_) => tr_shared(key, &[("time", &calc::clock(&night.end(&Local::now())))]),
                None => tr_shared("night_title", &[]),
            };
            return Button::new("topbar-night").custom(ButtonCustomVariant::new(cx).color(theme::accent_dim()).foreground(theme::accent_text())
                    .hover(theme::hover()).active(theme::hover()))
                .bg(theme::accent_dim()).h(px(26.)).pl(px(8.)).pr(px(10.)).rounded_full()
                .child(pill_face(until("night_until"))).accessibility_label(until("night_until_long")).tooltip(until("night_until_long"))
                .on_click(click);
        }
        Button::new("topbar-night").custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::muted())
                .hover(theme::hover()).active(theme::hover()))
            .icon(chrome::small_icon(IconName::Moon, 16., theme::muted())).size(px(28.)).rounded(px(6.))
            .selected(night.open || night.page.is_some()).disabled(night.machines.is_empty())
            .accessibility_label(tr_shared("night_title", &[])).tooltip(tr_shared("night_title", &[]))
            .on_click(click)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn session(name: &str, included: bool, can_merge: bool) -> NightSession {
        NightSession { name: name.into(), included, can_merge, ..Default::default() }
    }

    fn machine(key: &str, view: NightView) -> Machine { Machine { key: key.into(), label: key.into(), view: Some(view), ..Default::default() } }

    fn running(sessions: Vec<NightSession>) -> NightView {
        NightView { on: true, id: Some("n-1".into()), started_at: Some(100.), ends_at: Some(4000.), now: 1000., sessions, ..Default::default() }
    }

    #[test]
    fn releasing_everyone_keeps_each_choice_and_taking_one_out_leaves_the_others() {
        let view = NightView { sessions: ["site", "docs"].map(|name| session(name, true, false)).to_vec(), merge_all: Some(false), ..Default::default() };
        let old = NightView { merge_all: None, ..view.clone() };
        let mut night = Night { machines: vec![machine("a", view), machine("velha", old)], merge_all: Some(true), ..Default::default() };
        night.can_merge.insert(Target::new("a", "site"));
        let start = night.request(&night.machines[0], "n-1", 50.);
        assert!(start.merge_all == Some(true) && start.can_merge == ["site"]);
        assert!(night.request(&night.machines[1], "n-1", 50.).can_merge.is_empty(), "no servidor que não conhece a chave ela não vale");
        night.release(Target::new("a", "site"), false);
        let start = night.request(&night.machines[0], "n-1", 50.);
        assert!(start.merge_all == Some(false) && start.can_merge == ["docs"]);
    }

    #[test]
    fn a_machine_that_dropped_does_not_release_the_others_again() {
        let view = |all| NightView { merge_all: Some(all), ..running(vec![session("site", true, false)]) };
        let mut night = Night { machines: vec![machine("a", view(false)), machine("b", view(true))], ..Default::default() };
        assert!(night.all_released());
        night.machines[1].trouble = Some(Trouble::Offline);
        assert!(!night.all_released());
        assert_eq!(night.request(&night.machines[0], "n-1", 50.).merge_all, None, "o ajuste da hora não mexe na chave");
    }

    #[test]
    fn a_machine_that_joins_follows_the_switch_on_screen() {
        let idle = |merge_all| NightView { merge_all, sessions: vec![session("docs", true, false)], ..Default::default() };
        let lit = NightView { merge_all: Some(true), ..running(vec![session("site", true, false)]) };
        let night = Night { machines: vec![machine("a", lit), machine("b", idle(Some(false))), machine("antiga", idle(None))], ..Default::default() };
        let sent: Vec<_> = night.machines.iter().map(|machine| night.request(machine, "n-1", 50.).merge_all).collect();
        assert_eq!(sent, [None, Some(true), None]);
    }

    #[test]
    fn each_machine_gets_only_its_own_names() {
        let idle = |names: [&str; 2]| NightView { sessions: names.map(|name| session(name, true, false)).to_vec(), ..Default::default() };
        let mut night = Night { machines: vec![machine("a", idle(["site", "docs"])), machine("b", idle(["site", "fotos"]))], ..Default::default() };
        night.excluded.insert(Target::new("a", "site"));
        night.can_merge.extend([Target::new("a", "site"), Target::new("b", "site")]);
        let (a, b) = (night.request(&night.machines[0], "n-1", 50.), night.request(&night.machines[1], "n-1", 50.));
        assert_eq!((a.excluded, a.can_merge), (vec!["site".to_owned()], vec![]), "quem fica fora não mescla");
        assert_eq!((b.excluded, b.can_merge), (vec![], vec!["site".to_owned()]));
        assert_eq!(night.counts(), (4, 1, 1));
        night.left_out.insert("b".into());
        assert_eq!(night.counts(), (2, 1, 0));
    }

    #[test]
    fn the_list_shows_the_recent_ones_first_and_skips_the_hidden_without_a_choice() {
        let names = ["old", "hidden", "merge", "new", "unknown"];
        let view = NightView { sessions: names.map(|name| session(name, true, false)).to_vec(), ..Default::default() };
        let mut night = Night { machines: vec![machine("a", view)], ..Default::default() };
        night.places = [("old", Some(10.)), ("hidden", None), ("merge", None), ("new", Some(30.))].map(|(name, at)| (Target::new("a", name), at)).into();
        night.can_merge.insert(Target::new("a", "merge"));
        let listed: Vec<&str> = night.listed(&night.machines[0]).iter().map(|s| s.name.as_str()).collect();
        assert_eq!(listed, ["new", "old", "merge", "unknown"]);
        night.keep(&Target::new("a", "merge"));
        night.can_merge.clear();
        assert_eq!(night.listed(&night.machines[0]).len(), 4, "desfazer não tira a linha da lista aberta");
    }

    #[test]
    fn the_running_night_is_what_the_machines_say_and_leaves_with_it() {
        let mut night = Night { machines: vec![machine("a", running(vec![session("site", false, false), session("docs", true, true)]))], ..Default::default() };
        night.excluded.insert(Target::new("a", "docs"));
        night.absorb();
        assert!(night.excludes("a", "site") && !night.excludes("a", "docs") && night.merges("a", "docs"));
        night.machines[0].view = Some(NightView { closing: true, ..running(vec![]) });
        night.absorb();
        assert!(!night.on() && night.excluded.is_empty() && night.can_merge.is_empty());
    }

    #[test]
    fn a_night_turned_on_elsewhere_drops_the_hour_picked_here() {
        let mut night = Night { machines: vec![machine("a", running(vec![]))], minute: Some(300), ..Default::default() };
        night.absorb();
        assert_eq!(night.minute, None);
        night.minute = Some(420);
        night.absorb();
        assert_eq!(night.minute, Some(420), "mudada com o modo ligado, ela espera o envio");
    }

    #[test]
    fn a_choice_made_before_turning_on_survives_the_reads() {
        let mut night = Night { machines: vec![machine("a", NightView { sessions: vec![session("site", true, false)], ..Default::default() })], ..Default::default() };
        night.excluded.insert(Target::new("a", "site"));
        night.absorb();
        assert!(night.excludes("a", "site"));
    }

    #[test]
    fn a_machine_without_an_end_stays_on_and_an_overdue_one_does_not() {
        assert!(machine("a", NightView { on: true, ..Default::default() }).on());
        assert!(!machine("a", NightView { on: true, ends_at: Some(100.), now: 100. + OVERDUE, ..Default::default() }).on());
        assert!(!machine("a", NightView { on: true, closing: true, ..running(vec![]) }).on());
    }

    #[test]
    fn a_machine_lost_during_the_night_does_not_hold_the_report_nor_the_next_night() {
        let ready = machine("b", NightView { unseen: Some("n-1".into()), ..Default::default() });
        for closing in [false, true] {
            let view = NightView { on: !closing, closing, now: 4000. + OVERDUE, ..running(vec![]) };
            let mut night = Night { machines: vec![machine("a", view), machine("b", ready.view.clone().unwrap())], ..Default::default() };
            assert_eq!(calc::to_open(night.views(), &night.shown), None, "respondendo, ela ainda segura");
            night.machines[0].trouble = Some(Trouble::Offline);
            assert_eq!(calc::to_open(night.views(), &night.shown).as_deref(), Some("n-1"));
            assert!(!night.closing() && !night.on());
            night.machines[0].view.as_mut().unwrap().now = 3000.;
            assert_eq!(calc::to_open(night.views(), &night.shown), None, "antes do fim a queda não encerra a noite");
        }
    }

    #[test]
    fn a_night_that_cannot_close_can_still_be_turned_off() {
        let closing = |closing_failed| NightView { on: false, closing: true, closing_failed, ..running(vec![]) };
        let night = Night { machines: vec![machine("a", closing(true)), machine("b", closing(false)), machine("c", NightView::default())], ..Default::default() };
        assert!(!night.on() && night.closing());
        assert_eq!(night.stoppable(None), HashSet::from(["a".to_owned()]), "quem ainda monta o relatório termina sozinha");
        let mixed = Night { machines: vec![machine("a", closing(true)), machine("b", running(vec![]))], ..Default::default() };
        assert_eq!(mixed.stoppable(None).len(), 2);
        assert_eq!(mixed.stoppable(Some("b")), HashSet::from(["b".to_owned()]));
    }

    #[test]
    fn the_end_notice_passes_on_when_its_machine_leaves() {
        let night = |holder: Option<&str>| Night { machines: vec![machine("a", running(vec![])), machine("b", running(vec![])), machine("c", running(vec![]))],
            holder: holder.map(str::to_owned), ..Default::default() };
        assert_eq!(night(Some("b")).members(), ["b", "a", "c"], "a primeira é a que avisa");
        for holder in [Some("a"), None] {
            let mut night = night(holder);
            night.machines[0].view = Some(NightView::default());
            night.hand_over("a");
            assert!(night.dirty && night.on(), "a noite vai de novo às que ficaram");
            assert_eq!(night.members(), ["b", "c"]);
        }
        let mut other = night(Some("b"));
        other.hand_over("a");
        assert!(!other.dirty && other.holder.as_deref() == Some("b"));
    }

    #[test]
    fn the_same_item_number_in_another_report_is_another_item() {
        let mut night = Night::default();
        night.acting.insert(("a".into(), "n-1".into(), "w1".into()), Acting::Done);
        assert_eq!(night.acting("a", "n-1", "w1"), Some(&Acting::Done));
        assert!(night.acting("a", "n-2", "w1").is_none() && night.acting("b", "n-1", "w1").is_none());
    }

    #[test]
    fn an_old_server_is_not_an_error() {
        let failure = |status, code: Option<&str>| Failure { status, code: code.map(str::to_owned), ..Failure::local("x") };
        assert_eq!(trouble_of(&failure(Some(404), None)), Trouble::Outdated);
        assert_eq!(trouble_of(&failure(None, None)), Trouble::Offline);
        assert!(matches!(trouble_of(&failure(Some(503), Some("erro_night_unavailable"))), Trouble::Refused(_)));
    }

    #[test]
    fn only_the_clock_moving_is_not_a_change() {
        let view = running(vec![]);
        assert!(!differs(Some(&view), &NightView { now: 1030., ..view.clone() }));
        assert!(differs(Some(&view), &NightView { ends_at: Some(5000.), ..view.clone() }) && differs(None, &view));
    }

    #[test]
    fn the_first_read_after_a_question_counts_even_when_nothing_changed() {
        assert!(awaited(Some(10), [5, 20]) && awaited(None, [20]), "a pergunta apareceu depois da última leitura");
        assert!(!awaited(Some(30), [5, 20]) && !awaited(Some(30), []), "já lida, a leitura igual não redesenha");
    }
}
