//! Decidir o que fazer com o que é diferente entre as máquinas: um cartão por tipo, o resumo, o andamento e o Desfazer. A
//! regra é de `api::main_machine`; aqui ficam a tela e o acompanhamento, que continua com ela fechada.
use super::*;
use super::differences::{card, icon_box, not_received, press};
use super::stage::{self, Badge, Curve, Node, Spot, Stroke, mix};
use crate::{api::machine_send::machine_decides, motion::MAIN_MACHINE_GLIDE as GLIDE};
use rules::{Batch, BatchState, CardKind, Choices, Decision, DecisionCard, DecisionItem, DecisionTask, Difference, Effect, EffectLine, Group, Keep, MachineDifference, SyncState, TaskPath};
use std::{collections::{BTreeMap, BTreeSet}, rc::Rc};

/// O servidor guarda os envios só na memória: reiniciado, ele os esquece. A folga é a volta em que o fim de um envio chega
/// antes de a diferença sair da lista.
const LOST_AFTER: Duration = Duration::from_secs(15);
/// Passa da volta de um minuto das máquinas: quem não terminou até aqui não alcança a principal, e a pessoa pode decidir de novo.
const APPLY_FOR: Duration = Duration::from_secs(90);
/// Depois disso a tela pergunta menos.
const EAGER_FOR: Duration = Duration::from_secs(60);

// ---- O acompanhamento ----

/// Em que pé está uma entrada.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Fate {
    Going,
    Done,
    /// A máquina responde e não sabe mais do envio.
    Lost,
    Failed(Vec<MachineFailure>),
}

struct Sent {
    entry: String,
    group: Group,
    /// A máquina que recebeu o pedido.
    server: String,
    keep: Keep,
    /// As que o pedido muda. A que não listava a diferença, ou fica com a versão própria, não segura o fim.
    changes: Vec<String>,
    fate: Fate,
    lost: Option<Duration>,
    /// A última vez em que ele, ou outro da mesma máquina, estava andando.
    active: Duration,
    /// Os envios desta entrada que já tinham falhado na hora de confirmar: não são este.
    old: Vec<String>,
}

/// Tudo o que saiu de uma confirmação. As horas são as da tela (`Decider::now`).
pub(super) struct Run {
    batch: Option<String>,
    lines: Vec<EffectLine>,
    sent: Vec<Sent>,
    /// O "deixar" que alguma máquina não aceitou.
    kept: Vec<MachineFailure>,
    /// Os pedidos ainda não voltaram.
    busy: bool,
    at: Duration,
}

impl Run {
    /// `cards`: os que a pessoa viu ao confirmar.
    fn new(batch: Option<String>, lines: Vec<EffectLine>, cards: &[DecisionCard], tasks: &[DecisionTask], reads: &Reads, now: Duration) -> Self {
        let group = |entry: &str| lines.iter().flat_map(|line| &line.items).find(|(known, ..)| known == entry).map_or(Group::Other, |(_, group, _)| *group);
        let mut sent = Vec::new();
        for task in tasks {
            for (entry, keep) in &task.entries {
                let Some(keep) = *keep else { continue };
                let changes = cards.iter().flat_map(|card| &card.items).find(|item| item.entry == *entry).map(|item| item.changed_by(task.path)).unwrap_or_default();
                sent.push(Sent { entry: entry.clone(), group: group(entry), server: task.server.clone(), keep, changes, fate: Fate::Going, lost: None, active: now,
                    old: rules::failed_syncs(reads, entry) });
            }
        }
        Self { batch, lines, sent, kept: Vec::new(), busy: true, at: now }
    }

    /// Os pedidos voltaram; `failed`: a posição dos que a máquina não aceitou.
    fn answered(&mut self, tasks: &[DecisionTask], failed: Vec<(usize, MachineFailure)>) {
        self.busy = false;
        for (index, failure) in failed {
            let Some(task) = tasks.get(index) else { continue };
            if task.path == TaskPath::Ignore { self.kept.push(failure); continue; }
            for sent in self.sent.iter_mut().filter(|sent| task.entries.iter().any(|(entry, _)| *entry == sent.entry)) {
                sent.fate = Fate::Failed(vec![failure.clone()]);
            }
        }
    }

    /// Junta uma leitura nova. `true`: algo mudou na tela.
    fn follow(&mut self, servers: &[ServerEntry], reads: &Reads, differences: &[Difference], now: Duration) -> bool {
        let syncs: Vec<Option<rules::Sync>> = self.sent.iter().map(|sent| rules::sync_of(servers, reads, &sent.entry, &sent.old)).collect();
        // Com outro envio andando na mesma máquina, este pode só esperar a vez.
        let moving: Vec<String> = self.sent.iter().zip(&syncs).filter(|(sent, sync)| sent.fate == Fate::Going && sync.as_ref().is_some_and(|sync| sync.state == SyncState::Sending))
            .map(|(sent, _)| sent.server.clone()).collect();
        // Quem acabou de subir ainda não lista nada: isso não é fim nem envio perdido.
        let comparing = rules::comparing(servers, reads);
        let answers = |server: &str| matches!(reads.get(server), Some(rules::Read::Ok(_)));
        let (busy, mut changed) = (self.busy, false);
        for (sent, sync) in self.sent.iter_mut().zip(syncs) {
            let state = sync.as_ref().map(|sync| sync.state);
            let differs: Vec<&MachineDifference> = differences.iter().filter(|difference| difference.entry == sent.entry).flat_map(|difference| &difference.machines)
                .filter(|machine| sent.changes.contains(&machine.server)).collect();
            let blind = comparing.iter().any(|server| *server == sent.server || sent.changes.contains(server));
            // Das que o pedido muda, as que não têm como dizer agora se ainda veem a diferença.
            let silent: Vec<&ServerEntry> = servers.iter().filter(|entry| sent.changes.contains(&entry.id) && (!answers(&entry.id) || comparing.contains(&entry.id))).collect();
            let fate = if sent.fate == Fate::Done {
                // A principal terminou, mas outra máquina ainda aplica, falhou ou voltou a mostrar a diferença.
                if state == Some(SyncState::Failed) { Fate::Failed(sync.map(|sync| sync.failures).unwrap_or_default()) }
                else if state == Some(SyncState::Sending) || !differs.is_empty() {
                    (sent.active, sent.lost) = (now, None);
                    Fate::Going
                } else { continue }
            }
                // Só com a confirmação: fora da lista porque a máquina caiu não é feito. A que falhou ainda pode terminar bem.
                else if !blind && differs.is_empty() && state == Some(SyncState::Done) { Fate::Done }
                else if sent.fate != Fate::Going { continue }
                else if state == Some(SyncState::Failed) { Fate::Failed(sync.map(|sync| sync.failures).unwrap_or_default()) }
                else if busy || state == Some(SyncState::Sending) || moving.contains(&sent.server) {
                    (sent.active, sent.lost) = (now, None);
                    continue;
                } else if !blind && state.is_none() && answers(&sent.server) && (silent.is_empty() || !differs.is_empty()) {
                    if now.saturating_sub(*sent.lost.get_or_insert(now)) < LOST_AFTER { continue; }
                    // Todas as que o pedido muda respondem e não veem mais a diferença: terminou antes de o servidor reiniciar.
                    if differs.is_empty() { Fate::Done } else { Fate::Lost }
                } else {
                    sent.lost = None;
                    if now.saturating_sub(sent.active) < APPLY_FOR { continue; }
                    Fate::Failed(unreached(servers, &sent.server, if answers(&sent.server) { &differs[..] } else { &[] }, &silent))
                };
            sent.fate = fate;
            changed = true;
        }
        changed
    }

    fn over(&self) -> bool { !self.busy && self.sent.iter().all(|sent| sent.fate != Fate::Going) }

    fn failed(&self) -> bool { !self.kept.is_empty() || self.sent.iter().any(|sent| matches!(sent.fate, Fate::Lost | Fate::Failed(_))) }

    fn fate(&self, entry: &str) -> Option<&Fate> { self.sent.iter().find(|sent| sent.entry == entry).map(|sent| &sent.fate) }

    fn done(&self, line: &EffectLine) -> usize { line.items.iter().filter(|(entry, ..)| self.fate(entry) == Some(&Fate::Done)).count() }

    /// O que não foi numa linha, com o motivo e o que o programa respondeu: as entradas de mesmo motivo juntas.
    fn trouble(&self, line: &EffectLine) -> Vec<(String, String)> {
        if line.effect == Effect::Stay { return self.kept.iter().map(|failure| (not_received(failure), failure.detail.clone())).collect(); }
        let (mut lost, mut found): (Vec<&str>, Vec<(Vec<&str>, String, String)>) = (Vec::new(), Vec::new());
        for (entry, _, name) in &line.items {
            let name = name.as_str();
            let failures = match self.fate(entry) {
                Some(Fate::Lost) => { lost.push(name); continue }
                Some(Fate::Failed(failures)) => failures,
                _ => continue,
            };
            for failure in failures {
                let text = not_received(failure);
                match found.iter_mut().find(|(_, known, detail)| *known == text && *detail == failure.detail) {
                    Some((names, ..)) => names.push(name),
                    None => found.push((vec![name], text, failure.detail.clone())),
                }
            }
        }
        let mut lines: Vec<(String, String)> = found.into_iter().map(|(names, text, detail)| (format!("{}: {text}", few(&names)), detail)).collect();
        if !lost.is_empty() { lines.push((tr_shared("main_machine_send_lost", &[("name", few(&lost).as_str())]), String::new())); }
        lines
    }

    /// As máquinas que não ficaram como a pessoa pediu.
    fn troubled(&self) -> BTreeSet<&str> {
        let failed = self.sent.iter().flat_map(|sent| match &sent.fate {
            Fate::Failed(failures) => failures.iter().map(|failure| failure.server.as_str()).collect::<Vec<_>>(),
            Fate::Lost => vec![sent.server.as_str()],
            Fate::Going | Fate::Done => Vec::new(),
        });
        failed.chain(self.kept.iter().map(|failure| failure.server.as_str())).collect()
    }

    /// As viagens da tela, uma por origem e tipo: de quem tem para a principal, ou direto dela (`None`). Apagar não leva nada.
    fn trips(&self) -> Vec<(Option<&str>, IconName)> {
        let mut trips: Vec<(Option<&str>, Group)> = Vec::new();
        for sent in self.sent.iter().filter(|sent| sent.keep != Keep::Delete) {
            let trip = ((sent.keep == Keep::Here).then_some(sent.server.as_str()), sent.group);
            if !trips.contains(&trip) { trips.push(trip); }
        }
        trips.into_iter().map(|(from, group)| (from, group_icon(group))).collect()
    }
}

/// Quem não terminou no prazo: as que ainda veem a diferença e as que não responderam. Sem nenhuma, a que recebeu o pedido.
fn unreached(servers: &[ServerEntry], server: &str, differs: &[&MachineDifference], silent: &[&ServerEntry]) -> Vec<MachineFailure> {
    let failure = |server: &str, name: &str, key: &str| MachineFailure { server: server.to_owned(), name: name.to_owned(), reason: tr_shared(key, &[]), detail: String::new() };
    let found: Vec<MachineFailure> = differs.iter().map(|machine| failure(&machine.server, &machine.name, "main_machine_err_main_unreachable"))
        .chain(silent.iter().map(|entry| failure(&entry.id, &entry.label, "main_machine_err_no_answer"))).collect();
    if !found.is_empty() { return found; }
    let name = servers.iter().find(|entry| entry.id == server).map(|entry| entry.label.as_str()).unwrap_or_default();
    vec![failure(server, name, "main_machine_err_no_answer")]
}

/// Os três primeiros nomes: um lote inteiro encheria a tela.
fn few(names: &[&str]) -> String {
    let mut shown: Vec<String> = names.iter().take(3).map(|name| (*name).to_owned()).collect();
    if names.len() > 3 { shown.push(format!("+{}", names.len() - 3)); }
    and_list(&shown)
}

/// O Desfazer que a pessoa pediu.
struct Undo {
    batch: String,
    busy: bool,
    at: Duration,
    /// O que já tinha falhado em cada máquina quando ele foi pedido de novo.
    stale: BTreeMap<String, Vec<rules::EntryFailure>>,
}

impl Undo {
    /// A máquina que ainda mostra a falha de antes não soube do pedido novo: até mudar, ou até o prazo, ela conta como esperando.
    fn awaited(&mut self, mut batch: Batch, now: Duration) -> Batch {
        self.stale.retain(|server, failures| batch.again.get(server) == Some(&*failures));
        if self.stale.is_empty() || now.saturating_sub(self.at) >= APPLY_FOR { return batch; }
        batch.waiting.extend(self.stale.values().filter_map(|failures| Some(failures.first()?.machine.name.clone())));
        batch.failures.retain(|failure| !self.stale.contains_key(&failure.machine.server));
        batch.state = BatchState::Undoing;
        batch
    }
}

/// O que cada item faz, no idioma da tela: descrição original → traduzida.
#[derive(Default)]
pub(super) struct Abouts { english: bool, known: HashMap<String, String>, asking: bool }

impl Abouts {
    pub(super) fn translated(&self, about: &str) -> Option<&String> { self.known.get(about) }

    /// Noutro idioma, o que se tinha não serve.
    fn speak(&mut self, english: bool) {
        if self.english != english { (self.english, self.known) = (english, HashMap::new()); }
    }

    /// `false`: pedido no idioma de antes, e fica de fora.
    fn arrived(&mut self, english: bool, texts: Option<HashMap<String, String>>) -> bool {
        self.asking = false;
        if self.english != english { return false; }
        self.known.extend(texts.unwrap_or_default());
        true
    }
}

// ---- A tela ----

const WIDTH: f32 = 560.;
const HEIGHT: f32 = 760.;
const RADIUS: f32 = 22.;
/// As faixas, de cima para baixo: máquinas, título, lista e rodapé.
const STAGE: f32 = 124.;
const TITLE: f32 = 88.;
const FOOT: f32 = 136.;
/// Onde as máquinas ficam na faixa de cima.
const ROW_Y: f32 = 58.;
/// Quanto "Fazendo…" fica à vista, no mínimo: o ícone termina a viagem.
const HELD: f32 = 1.;
/// Uma viagem: até a principal, dela às outras, e o respiro antes da seguinte.
const HOP: f32 = 0.45;
const LAP: f32 = 1.5;
/// Quanto a tela pede quadros depois de um toque, e durante a execução; depois, cada leitura a redesenha.
const LIVELY: f32 = 3.;
const WORKING: f32 = 120.;
const LONG_AGO: f32 = -1000.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step { Choose, Summary, Doing, Done, Undoing, Undone }

/// Uma máquina na faixa de cima.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Tile { pub server: String, pub name: String, pub icon: IconName, pub main: bool, pub off: bool }

/// De quem é a escolha tocada: do cartão ou de um item dele.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Control { Card(CardKind), Item(String) }

impl Control {
    fn key(&self) -> String { match self { Self::Card(kind) => format!("{kind:?}"), Self::Item(entry) => entry.clone() } }
}

/// O destaque andando de uma escolha a outra.
#[derive(Clone, Copy)]
struct Slide { from: usize, to: usize, at: f32 }

/// Uma linha de texto trocando no lugar.
struct Swap { old: String, text: String, at: f32 }

/// A parte já feita de uma linha, indo de um valor ao outro.
#[derive(Clone, Copy)]
struct Fill { from: f32, to: f32, at: f32 }

pub(super) struct Decider {
    hangar: WeakEntity<Hangar>,
    /// Aberta agora; fechada, o acompanhamento continua aqui.
    pub(super) dialog: Option<DialogId>,
    tiles: Vec<Tile>,
    main: String,
    cards: Rc<Vec<DecisionCard>>,
    choices: Choices,
    /// Os cartões e as escolhas do resumo: o que chega depois não entra no que a pessoa leu, e continua como pergunta.
    frozen: Option<(Rc<Vec<DecisionCard>>, Choices)>,
    /// Descrição original → no idioma da tela; sem a tradução, vale a original.
    translated: HashMap<String, String>,
    /// As ligadas que não sabem desfazer.
    cannot_undo: Vec<String>,
    step: Step,
    /// De onde a tela está saindo, e quando a troca começou.
    before: Option<Step>,
    step_at: f32,
    summary_at: f32,
    cards_at: f32,
    /// Quando o palco da pergunta encolhe até a faixa de cima; `None`: já nasce encolhido.
    shrink_at: Option<f32>,
    opened: HashMap<CardKind, Turn>,
    item_open: HashMap<String, Turn>,
    slides: HashMap<String, Slide>,
    swaps: HashMap<String, Swap>,
    ends: Vec<Turn>,
    fills: Vec<Fill>,
    run: Option<Run>,
    undo: Option<Undo>,
    /// O lote desta tela, na última leitura.
    batch: Option<Batch>,
    ended: Option<Batch>,
    undo_error: Option<String>,
    pressed_at: f32,
    created: Instant,
    lively: f32,
    /// A tela trocou de passo: o foco vai ao botão dele.
    refocus: bool,
    focus: HashMap<String, FocusHandle>,
    primary: FocusHandle,
    secondary: FocusHandle,
    leave: FocusHandle,
    scroll: ScrollHandle,
    summary_scroll: ScrollHandle,
    _active: Subscription,
}

impl Decider {
    pub(super) fn new(hangar: WeakEntity<Hangar>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            hangar, dialog: None, tiles: Vec::new(), main: String::new(), cards: Rc::default(), choices: Choices::default(), frozen: None, translated: HashMap::new(),
            cannot_undo: Vec::new(), step: Step::Choose, before: None, step_at: LONG_AGO, summary_at: LONG_AGO, cards_at: LONG_AGO, shrink_at: None,
            opened: HashMap::new(), item_open: HashMap::new(), slides: HashMap::new(), swaps: HashMap::new(), ends: Vec::new(), fills: Vec::new(), run: None, undo: None,
            batch: None, ended: None, undo_error: None, pressed_at: LONG_AGO, created: Instant::now(), lively: LIVELY, refocus: false, focus: HashMap::new(),
            primary: cx.focus_handle().tab_stop(true), secondary: cx.focus_handle().tab_stop(true), leave: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(), summary_scroll: ScrollHandle::new(),
            // Os quadros param com a janela sem foco; na volta é preciso pedir o primeiro.
            _active: cx.observe_window_activation(window, |_, _, cx| cx.notify()),
        }
    }

    /// O tempo desde que a tela existe, aberta ou não.
    fn now(&self) -> Duration { self.created.elapsed() }

    pub(super) fn clock(&self, cx: &App) -> Clock {
        Clock { now: self.now().as_secs_f32(), still: !chrome::motion_allowed(cx) }
    }

    /// Confirmado ou desfazendo: não se fecha com o Esc, e as leituras não param.
    pub(super) fn working(&self) -> bool { matches!(self.step, Step::Doing | Step::Undoing) }

    /// De quantos em quantos segundos ler as máquinas por causa desta tela.
    pub(super) fn pace(&self) -> Option<u64> {
        let since = self.undo.as_ref().map(|undo| undo.at).or(self.run.as_ref().map(|run| run.at));
        if self.working() { return Some(if since.is_some_and(|at| self.now().saturating_sub(at) < EAGER_FOR) { 1 } else { 3 }); }
        self.dialog.map(|_| 5)
    }

    fn go_to(&mut self, step: Step, now: f32) {
        (self.before, self.step, self.step_at, self.refocus) = (Some(self.step), step, now, true);
        self.frozen = (step == Step::Summary).then(|| (self.cards.clone(), self.choices.clone()));
        if step == Step::Summary {
            self.summary_at = now;
            self.summary_scroll.set_offset(point(px(0.), px(0.)));
        }
        self.lively = now + if self.working() { WORKING } else { LIVELY };
    }

    fn touched(&mut self, now: f32, cx: &mut Context<Self>) { self.lively = self.lively.max(now + LIVELY); cx.notify(); }

    /// A tela abre. `question`: logo depois da escolha da principal, com o palco dela encolhendo.
    pub(super) fn enter(&mut self, question: bool, cx: &mut Context<Self>) {
        if self.settled() && !self.cards.is_empty() { self.reset(); }
        let now = self.clock(cx).now;
        (self.shrink_at, self.cards_at, self.before) = (question.then_some(now + 0.2), now + if question { 0.6 } else { 0.1 }, None);
        // Nas escolhas o foco começa na lista; no resto, no botão do passo.
        self.refocus = self.step != Step::Choose;
        self.lively = now + if self.working() { WORKING } else { LIVELY };
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    /// Uma leitura nova. `true`: não há mais o que decidir, e a tela fecha.
    pub(super) fn hear(&mut self, servers: &[ServerEntry], reads: &Reads, differences: &[Difference], tiles: Vec<Tile>, cx: &mut Context<Self>) -> bool {
        self.hear_at(servers, reads, differences, tiles, self.now(), cx)
    }

    fn hear_at(&mut self, servers: &[ServerEntry], reads: &Reads, differences: &[Difference], tiles: Vec<Tile>, now: Duration, cx: &mut Context<Self>) -> bool {
        let main = rules::main_name(servers, reads);
        // Só conta quem está nos cartões: outra que nunca compara os prenderia na tela.
        let blind = rules::comparing(servers, reads).iter()
            .any(|server| self.cards.iter().flat_map(|card| &card.items).any(|item| item.changed_by(TaskPath::Ignore).contains(server)));
        let mut cards = rules::decision_cards(differences, &main);
        if blind && cards.is_empty() { cards = self.cards.to_vec(); }
        let cannot_undo = rules::cannot_undo(servers, reads);
        let mut changed = *self.cards != cards || self.tiles != tiles || self.main != main || self.cannot_undo != cannot_undo;
        if *self.cards != cards { self.cards = Rc::new(cards); }
        (self.tiles, self.main, self.cannot_undo) = (tiles, main, cannot_undo);
        let id = self.undo.as_ref().map(|undo| undo.batch.clone()).or_else(|| Some(self.ended.as_ref()?.id.clone())).or_else(|| self.run.as_ref()?.batch.clone());
        let batch = id.and_then(|id| rules::batch(servers, reads, Some(&id)))
            .map(|batch| match &mut self.undo { Some(undo) => undo.awaited(batch, now), None => batch });
        changed |= self.batch != batch;
        self.batch = batch;
        // Quem desfez depois de "Desfeito" aparecer muda o que a tela diz.
        if self.step == Step::Undone && let Some(batch) = self.batch.as_ref().filter(|batch| matches!(batch.state, BatchState::Undone | BatchState::Partial)) {
            self.ended = Some(batch.clone());
        }
        // Desfeito, o que volta a ser diferente não é falha do que tinha sido feito.
        let kept = self.batch.as_ref().is_none_or(|batch| batch.state == BatchState::Applied);
        if let Some(run) = &mut self.run && (self.step == Step::Doing || (self.step == Step::Done && kept)) { changed |= run.follow(servers, reads, differences, now); }
        let clock = self.clock(cx);
        changed |= self.advance(clock, now);
        // Durante a execução cada leitura redesenha: sem movimento, é ela que faz a tela andar.
        if changed || self.working() { self.touched(clock.now, cx); }
        self.dialog.is_some() && matches!(self.step, Step::Choose | Step::Summary) && self.cards.is_empty() && !blind
    }

    pub(super) fn translate(&mut self, translated: &HashMap<String, String>, cx: &mut Context<Self>) {
        self.translated.clone_from(translated);
        cx.notify();
    }

    /// O fim do que está andando, quando todas terminaram ou o prazo passou.
    fn advance(&mut self, clock: Clock, now: Duration) -> bool {
        match self.step {
            Step::Doing if self.run.as_ref().is_some_and(Run::over) => {
                if self.dialog.is_some() && !clock.still && clock.now < self.step_at + HELD { return false; }
                self.go_to(Step::Done, clock.now);
                true
            }
            // Outra máquina ainda aplica: "Pronto" chegou cedo.
            Step::Done if self.run.as_ref().is_some_and(|run| !run.over()) => {
                self.go_to(Step::Doing, clock.now);
                true
            }
            Step::Undoing => {
                let Some((busy, at)) = self.undo.as_ref().map(|undo| (undo.busy, undo.at)) else { return false };
                let late = now.saturating_sub(at) >= APPLY_FOR;
                if busy { return false; }
                match self.batch.clone() {
                    Some(batch) if matches!(batch.state, BatchState::Undone | BatchState::Partial) => self.ended = Some(batch),
                    // Quem não respondeu à principal volta quando alcançá-la.
                    Some(mut batch) if late && batch.state == BatchState::Undoing => { batch.later.append(&mut batch.waiting); self.ended = Some(batch); }
                    _ if late => { self.undo_refused(tr_shared("main_machine_decide_undo_failed", &[("main", self.main.as_str())]), clock.now); return true; }
                    _ => return false,
                }
                self.undo = None;
                self.go_to(Step::Undone, clock.now);
                true
            }
            _ => false,
        }
    }

    /// Os cartões e as escolhas que valem: no resumo, os que a pessoa leu.
    fn basis(&self) -> (&Rc<Vec<DecisionCard>>, &Choices) {
        self.frozen.as_ref().map_or((&self.cards, &self.choices), |(cards, choices)| (cards, choices))
    }

    /// O que a pessoa decidiu, para mandar.
    fn decided(&self) -> (Vec<EffectLine>, Vec<DecisionTask>) {
        let (cards, choices) = self.basis();
        (rules::decision_summary(cards, choices), rules::decision_tasks(cards, choices))
    }

    fn begin(&mut self, run: Run, cx: &mut Context<Self>) {
        let now = self.clock(cx).now;
        self.ends = vec![Turn::default(); run.lines.len()];
        self.fills = vec![Fill { from: 0., to: 0., at: LONG_AGO }; run.lines.len()];
        (self.run, self.batch, self.ended, self.undo_error) = (Some(run), None, None, None);
        self.go_to(Step::Doing, now);
        cx.notify();
    }

    /// `seen`: o lote na última leitura. A tela fechada não o guarda, e a falha de antes não pode encerrar o pedido novo.
    fn begin_undo(&mut self, batch: String, seen: Option<Batch>, cx: &mut Context<Self>) {
        let now = self.clock(cx).now;
        let at = self.now();
        let mut undo = Undo { batch, busy: true, at, stale: seen.as_ref().map(|seen| seen.again.clone()).unwrap_or_default() };
        self.batch = seen.map(|seen| undo.awaited(seen, at));
        (self.undo, self.undo_error) = (Some(undo), None);
        self.go_to(Step::Undoing, now);
        cx.notify();
    }

    fn undo_refused(&mut self, error: String, now: f32) {
        (self.undo, self.undo_error) = (None, Some(error));
        self.go_to(if self.ended.is_some() { Step::Undone } else if self.run.is_some() { Step::Done } else { Step::Choose }, now);
    }

    /// Terminou sem nada que a pessoa precise ver linha por linha: com o que decidir, a próxima abertura começa nos cartões.
    fn settled(&self) -> bool {
        match self.step {
            Step::Done => !self.run.as_ref().is_some_and(Run::failed),
            Step::Undone => true,
            Step::Choose | Step::Summary | Step::Doing | Step::Undoing => false,
        }
    }

    /// O lote que ainda dá para desfazer daqui.
    pub(super) fn offer(&self) -> Option<&str> {
        self.batch.as_ref().filter(|batch| matches!(self.step, Step::Done | Step::Undone) && batch.undoable).map(|batch| batch.id.as_str())
    }

    /// Terminou de vez: a próxima abertura começa do zero.
    fn reset(&mut self) {
        (self.run, self.undo, self.batch, self.ended, self.undo_error) = (None, None, None, None, None);
        (self.step, self.before, self.choices, self.frozen) = (Step::Choose, None, Choices::default(), None);
        self.opened.clear();
        self.item_open.clear();
        self.slides.clear();
        self.swaps.clear();
    }

    /// O que vem do `Hangar` só depois deste evento: ele responde mexendo nesta mesma tela.
    fn hand(&self, window: &mut Window, cx: &mut Context<Self>, act: impl FnOnce(&mut Hangar, &mut Window, &mut Context<Hangar>) + 'static) {
        let hangar = self.hangar.clone();
        window.defer(cx, move |window, cx| { let _ = hangar.update(cx, |hangar, cx| act(hangar, window, cx)); });
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(dialog) = self.dialog { window.close_dialog_by_id(dialog, cx); }
        self.closed(window, cx);
    }

    /// Fechada: o que foi marcado fica, o que está andando segue, e o que terminou sai.
    fn closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.take().is_none() { return; }
        match self.step {
            Step::Choose => self.undo_error = None,
            Step::Doing | Step::Undoing => {}
            Step::Summary => (self.step, self.before, self.frozen) = (Step::Choose, None, None),
            Step::Done | Step::Undone => self.reset(),
        }
        self.hand(window, cx, Hangar::decider_closed);
        cx.notify();
    }

    fn press_primary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.clock(cx).now;
        self.pressed_at = now;
        match self.step {
            Step::Choose if self.cards.is_empty() => {}
            // Nada além de deixar: não há o que resumir.
            Step::Choose if self.decided().0.iter().all(|line| line.effect == Effect::Stay) => self.hand(window, cx, Hangar::leave_everything),
            Step::Choose => self.go_to(Step::Summary, now),
            Step::Summary => self.hand(window, cx, Hangar::start_decision),
            Step::Done | Step::Undone => self.close(window, cx),
            Step::Doing | Step::Undoing => {}
        }
        cx.notify();
    }

    fn press_secondary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.step {
            Step::Choose => self.close(window, cx),
            Step::Summary => { let now = self.clock(cx).now; self.go_to(Step::Choose, now); }
            Step::Done | Step::Undone => if let Some(batch) = self.offer().map(str::to_owned) { self.hand(window, cx, move |hangar, _, cx| hangar.undo_decision(batch, cx)); },
            Step::Doing | Step::Undoing => {}
        }
        cx.notify();
    }

    fn handle(&mut self, key: String, cx: &mut Context<Self>) -> FocusHandle { self.focus.entry(key).or_insert_with(|| cx.focus_handle()).clone() }

    /// `settle`: escolhido com clique ou Enter; a escolha do item recolhe, e o foco volta à etiqueta dele. Com as setas ela fica aberta.
    fn pick(&mut self, control: &Control, decision: Decision, settle: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.step != Step::Choose { return; }
        let now = self.clock(cx).now;
        match control {
            Control::Card(kind) => { self.choices.cards.insert(*kind, decision); }
            Control::Item(entry) => {
                self.choices.items.insert(entry.clone(), decision);
                if settle {
                    self.item_open.entry(entry.clone()).or_default().set(false, now + 0.45);
                    let chip = self.handle(format!("chip-{entry}"), cx);
                    window.focus(&chip, cx);
                }
            }
        }
        self.touched(now, cx);
    }

    pub(super) fn step(&self) -> Step { self.step }

    /// O título e a frase embaixo dele.
    pub(super) fn texts(&self, step: Step) -> (String, String) {
        let text = |key: &str| tr_shared(key, &[]);
        let pair = |title: &str, body: &str| (text(title), text(body));
        let returns = |later: &[String]| tr_shared("main_machine_decide_undone_later", &[("machines", and_list(later).as_str())]);
        match step {
            Step::Choose => {
                let missing = self.cards.iter().any(|card| matches!(card.kind, CardKind::Missing(_)));
                let title = if missing { tr_shared("main_machine_decide_title", &[("main", self.main.as_str())]) } else { text("main_machine_decide_title_other") };
                (title, text("main_machine_decide_body"))
            }
            Step::Summary => pair("main_machine_decide_summary_title", "main_machine_decide_summary_body"),
            Step::Doing => pair("main_machine_decide_doing", "main_machine_copying_body"),
            Step::Undoing => pair("main_machine_decide_undoing", "main_machine_copying_body"),
            Step::Done if self.run.as_ref().is_some_and(Run::failed) => pair("main_machine_decide_partial", "main_machine_decide_partial_body"),
            Step::Done => {
                let off: Vec<&str> = self.tiles.iter().filter(|tile| tile.off).map(|tile| tile.name.as_str()).collect();
                let key = if off.len() == 1 { "main_machine_decide_done_later_one" } else { "main_machine_decide_done_later_many" };
                let later = (!off.is_empty()).then(|| tr_shared(key, &[("machines", and_list(&off).as_str())]));
                let undo = self.offer().map(|_| text("main_machine_decide_done_body"));
                let body: Vec<String> = later.into_iter().chain(undo).collect();
                (text("main_machine_decide_done"), if body.is_empty() { text("main_machine_decide_done_body_final") } else { body.join(" ") })
            }
            Step::Undone => match &self.ended {
                Some(batch) if batch.state == BatchState::Partial || !batch.failures.is_empty() => {
                    let (title, body) = pair("main_machine_decide_undo_partial", "main_machine_decide_partial_body");
                    (title, if batch.later.is_empty() { body } else { format!("{body} {}", returns(&batch.later)) })
                }
                Some(batch) if !batch.later.is_empty() => (text("main_machine_decide_undone"), returns(&batch.later)),
                _ => pair("main_machine_decide_undone", "main_machine_decide_undone_body"),
            },
        }
    }

    // ---- As máquinas em cima ----

    /// De 0 (o palco da pergunta) a 1 (a faixa de cima).
    fn shrunk(&self, clock: Clock) -> f32 { self.shrink_at.map_or(1., |at| clock.run(at, GLIDE.lasting(700))) }

    fn machines(&self, clock: Clock, width: f32) -> Div {
        let small = self.shrunk(clock);
        let main = self.tiles.iter().position(|tile| tile.main);
        let others: Vec<usize> = (0..self.tiles.len()).filter(|index| Some(*index) != main).collect();
        let slots = slots(self.tiles.len());
        // A principal fica no meio, com as outras dos dois lados.
        let middle = main.map(|_| (self.tiles.len() - 1) / 2);
        let below = stage::spread(others.len());
        let spots: Vec<Spot> = (0..self.tiles.len()).map(|index| {
            let order = others.iter().position(|other| *other == index);
            let (from, slot) = match order {
                Some(order) => ((below[order] * width, stage::OTHERS_Y), if middle.is_some_and(|middle| order >= middle) { order + 1 } else { order }),
                None => ((width / 2., stage::MAIN_Y), middle.unwrap_or_default()),
            };
            (mix(from.0, slots[slot] * width, small), mix(from.1, ROW_Y, small))
        }).collect();
        let room = if slots.len() > 1 { (slots[1] - slots[0]) * width } else { width * 0.6 };
        let side = (stage::TILE * mix(1., 0.86, small)).min((room - 14.).max(22.));
        let edge = side / 2.;
        let paths: Vec<Option<Curve>> = (0..self.tiles.len()).map(|index| {
            let from = spots[main.filter(|main| *main != index)?];
            let to = spots[index];
            let (hung, arched) = (stage::hang((from.0, from.1 + edge + 1.), (to.0, to.1 - edge - 1.)), arch(from, to, edge, room));
            Some(std::array::from_fn(|point| (mix(hung[point].0, arched[point].0, small), mix(hung[point].1, arched[point].1, small))))
        }).collect();
        let strokes = paths.iter().zip(&self.tiles).filter_map(|(path, tile)| Some((path.as_ref()?, tile))).map(|(path, tile)| {
            if tile.off { Stroke { parts: stage::dotted(path, 0.), width: 1.8, color: theme::accent_text().opacity(0.5) } }
                else { Stroke { parts: stage::solid(path, 1.), width: 2.4, color: theme::accent() } }
        }).collect();

        let (mut arrived, mut dips, mut parcels) = (vec![0.; self.tiles.len()], vec![0.; self.tiles.len()], Vec::new());
        if let Some(run) = self.run.as_ref().filter(|_| self.step == Step::Doing && !clock.still) {
            let since = (clock.now - self.step_at - 0.1).max(0.);
            let (lap, trips) = ((since / LAP).floor(), run.trips());
            let now = Clock { now: since - lap * LAP, still: false };
            let trip = (!trips.is_empty()).then(|| trips[lap as usize % trips.len()]);
            if let Some((from, icon)) = trip {
                let source = from.and_then(|server| self.tiles.iter().position(|tile| tile.server == server)).filter(|index| Some(*index) != main);
                let start = if source.is_some() { HOP + 0.05 } else { 0. };
                if let Some(path) = source.and_then(|index| paths[index].as_ref()) && let Some((spot, shown)) = hop(now.now / HOP, path, true) {
                    parcels.push(stage::parcel(spot, 1., shown, icon));
                }
                if source.is_some() && let Some(main) = main { arrived[main] = now.bump(HOP - 0.05, 0.35); }
                for (index, path) in paths.iter().enumerate().filter(|(index, _)| Some(*index) != source && !self.tiles[*index].off) {
                    let Some(path) = path else { continue };
                    arrived[index] = now.bump(start + HOP - 0.05, 0.35);
                    if let Some((spot, shown)) = hop((now.now - start) / HOP, path, false) { parcels.push(stage::parcel(spot, 1., shown, icon)); }
                }
            }
            let leaving = run.lines.iter().filter(|line| line.effect == Effect::Remove).flat_map(|line| &line.machines);
            for name in leaving {
                if let Some(index) = self.tiles.iter().position(|tile| tile.name == *name) { dips[index] = now.bump(0.1, 0.9); }
            }
        }
        let ended = matches!(self.step, Step::Done | Step::Undone);
        let troubled: BTreeSet<&str> = match self.step {
            Step::Undone => self.ended.iter().flat_map(|batch| &batch.failures).map(|failure| failure.machine.server.as_str()).collect(),
            _ => self.run.as_ref().map(Run::troubled).unwrap_or_default(),
        };
        let nodes: Vec<Div> = self.tiles.iter().enumerate().map(|(index, tile)| {
            let badge = if troubled.contains(tile.server.as_str()) { Badge::Trouble } else if tile.off { Badge::Later } else { Badge::Done };
            stage::node(Node {
                at: spots[index], size: side * (1. + 0.07 * arrived[index] - 0.08 * dips[index]), icon: tile.icon, opacity: if tile.off { 0.62 } else { 1. },
                lit: if tile.main { 1. } else { 0. }, ring: 0., label: Some((tile.name.clone(), room - 6., if tile.main { small } else { 1. })),
                side: tile.main.then(|| (tile.name.clone(), width / 2. - 58., 1. - small)),
                badge: ended.then(|| (badge, clock.spring(self.step_at + 0.05, 0.45))),
            })
        }).collect();
        div().relative().flex_shrink_0().w(px(width)).h(px(mix(stage::HEIGHT, STAGE, small))).child(stage::drawing(Vec::new(), strokes)).children(nodes).children(parcels)
    }

    fn title(&self, clock: Clock) -> Stateful<Div> {
        let block = |step: Step| {
            let (title, body) = self.texts(step);
            div().w_full().px(px(22.)).flex().flex_col().items_center().text_center()
                .child(div().w_full().text_size(px(25.)).line_height(px(30.)).font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(title))
                .child(div().mt(px(5.)).w_full().max_w(px(500.)).text_size(px(14.5)).line_height(px(20.)).text_color(theme::muted()).whitespace_normal().child(body))
        };
        let (leaving, coming) = self.crossing(clock);
        let (title, body) = self.texts(self.step);
        // O passo é anunciado a cada troca.
        div().id("main-machine-decide-step").role(Role::Status).aria_label(format!("{title}. {body}")).relative().min_h(px(TITLE)).pb(px(12.)).flex_shrink_0()
            .children(self.before.filter(|_| leaving > 0.01).map(|before| block(before).absolute().left_0().top_0().opacity(leaving)))
            .child(block(self.step).opacity(coming))
    }

    /// Quanto do passo anterior ainda se vê, e quanto do novo já entrou.
    fn crossing(&self, clock: Clock) -> (f32, f32) {
        if self.before.is_none() { return (0., 1.); }
        (1. - clock.run(self.step_at, SHOW.lasting(180)), clock.run(self.step_at, SHOW.lasting(220).after(160)))
    }

    // ---- As escolhas ----

    /// O texto de `key`: o que sai com a opacidade dele, o novo e quanto já entrou.
    fn swapped(&mut self, key: String, text: String, clock: Clock) -> (Option<(String, f32)>, String, f32) {
        let swap = self.swaps.entry(key).or_insert_with(|| Swap { old: String::new(), text: text.clone(), at: LONG_AGO });
        if swap.text != text { *swap = Swap { old: std::mem::replace(&mut swap.text, String::new()), text, at: clock.now }; }
        let leaving = 1. - clock.run(swap.at, SHOW.lasting(140));
        ((leaving > 0.01).then(|| (swap.old.clone(), leaving)), swap.text.clone(), clock.run(swap.at, SHOW.lasting(180).after(140)))
    }

    /// As escolhas lado a lado, com o destaque deslizando; mais de três ficam uma por linha. Setas trocam, Tab passa ao próximo grupo.
    fn segments(&mut self, control: Control, name: String, options: Vec<(Decision, String)>, on: usize, width: f32, clock: Clock, cx: &mut Context<Self>) -> AnyElement {
        let (key, count) = (control.key(), options.len());
        let slide = self.slides.entry(key.clone()).or_insert(Slide { from: on, to: on, at: LONG_AGO });
        if slide.to != on { *slide = Slide { from: slide.to, to: on, at: clock.now }; }
        let slide = *slide;
        let (from, moved) = (slide.from.min(count - 1), clock.run(slide.at, GLIDE.lasting(260).after(20)));
        let stacked = count > 3;
        // A do meio leva o texto mais longo.
        let share = |index: usize| if count == 3 && index == 1 { 1.22 } else { 1. };
        let unit = (width - 6.) / (0..count).map(share).sum::<f32>();
        let left = |index: usize| 3. + unit * (0..index).map(share).sum::<f32>();
        let fill = |decision: &Decision| match decision { Decision::Leave => theme::text().opacity(0.14), Decision::Delete => theme::warning().opacity(0.42), _ => theme::accent() };
        let ink = |decision: &Decision| if matches!(decision, Decision::Leave | Decision::Delete) { theme::text() } else { theme::on_accent() };
        let bright = if moved > 0.5 { on } else { from };
        let decisions: Vec<Decision> = options.iter().map(|(decision, _)| decision.clone()).collect();
        let mark = div().absolute().top(px(3.)).bottom(px(3.)).left(px(mix(left(from), left(on), moved))).w(px(unit * mix(share(from), share(on), moved))).rounded(px(8.))
            .bg(fill(&decisions[bright]));
        let handles: Vec<FocusHandle> = (0..count).map(|index| self.handle(format!("{key}-{index}"), cx).tab_stop(index == on)).collect();
        let buttons: Vec<Stateful<Div>> = options.into_iter().zip(handles).enumerate().map(|(index, ((decision, label), handle))| {
            let (control, id) = (control.clone(), format!("main-machine-choice-{key}-{index}"));
            div().id(SharedString::from(id.clone())).debug_selector(move || id).role(Role::RadioButton).aria_toggled(if index == on { Toggled::True } else { Toggled::False })
                .aria_label(label.clone()).track_focus(&handle).relative().min_h(px(30.)).px(px(6.)).py(px(3.)).rounded(px(8.)).flex().items_center().justify_center().text_center()
                .text_size(px(13.5)).line_height(px(17.)).font_weight(FontWeight::MEDIUM).text_color(if index == bright { ink(&decision) } else { theme::muted() }).cursor_pointer()
                .focus_visible(|el| el.shadow(vec![stage::halo(theme::accent_focus(), 0., 2., 0.)]))
                .map(|el| if stacked { el.w_full().when(index == on, |el| el.bg(fill(&decision))) } else { el.w(px(unit * share(index))) })
                .child(div().min_w_0().whitespace_normal().child(label))
                .on_click(cx.listener(move |this, _, window, cx| this.pick(&control, decision.clone(), true, window, cx)))
        }).collect();
        div().id(SharedString::from(format!("main-machine-choices-{key}"))).role(Role::RadioGroup).aria_label(name).relative().w(px(width)).min_h(px(36.)).p(px(3.)).rounded(px(10.))
            .bg(theme::inset()).flex().when(stacked, |el| el.flex_col())
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let by = match event.keystroke.key.as_str() { "left" | "up" => count - 1, "right" | "down" => 1, _ => return };
                let next = (on + by) % count;
                this.pick(&control, decisions[next].clone(), false, window, cx);
                let focus = this.handle(format!("{key}-{next}"), cx);
                window.focus(&focus, cx);
                cx.stop_propagation();
            }))
            .when(!stacked, |el| el.child(mark))
            .children(buttons)
            .into_any_element()
    }

    fn toggle_card(&mut self, kind: CardKind, cx: &mut Context<Self>) {
        let now = self.clock(cx).now;
        let turn = self.opened.entry(kind).or_default();
        turn.set(!turn.on, now);
        self.touched(now, cx);
    }

    fn toggle_item(&mut self, entry: &str, cx: &mut Context<Self>) {
        let now = self.clock(cx).now;
        let turn = self.item_open.entry(entry.to_owned()).or_default();
        turn.set(!turn.on, now);
        self.touched(now, cx);
    }

    fn card_view(&mut self, card: &DecisionCard, order: usize, width: f32, clock: Clock, cx: &mut Context<Self>) -> Stateful<Div> {
        let kind = card.kind;
        let shown = clock.run(self.cards_at + order as f32 * 0.08, RISE.lasting(420));
        let title = rules::card_title(card, &self.main);
        let place = rules::card_where(card);
        let inner = width - 26.;
        let picked = card.chosen(&self.choices);
        let on = card.options.iter().position(|option| option == picked).unwrap_or_default();
        let options = card.options.iter().map(|option| (option.clone(), rules::decision_text(kind, option, &self.main, None))).collect();
        let choices = self.segments(Control::Card(kind), title.clone(), options, on, inner, clock, cx);
        let hint = rules::card_hint(card, &self.choices, &self.main);
        let (old, hint, entered) = self.swapped(format!("hint-{kind:?}"), hint, clock);
        let turn = self.opened.get(&kind).copied().unwrap_or_default();
        let open = turn.value(clock, 20, GLIDE.lasting(420));
        let items: Vec<Div> = if open > 0.01 { card.items.iter().map(|item| self.item_view(card, item, inner, clock, cx)).collect() } else { Vec::new() };
        let icon = match kind { CardKind::Missing(group) => group_icon(group), CardKind::FromMain => IconName::Laptop, CardKind::Different => IconName::GitCompare };
        let see = tr_shared("main_machine_decide_see", &[]);
        let id = format!("main-machine-see-{kind:?}");
        div().id(SharedString::from(format!("main-machine-card-{kind:?}"))).role(Role::Group).aria_label(if place.is_empty() { title.clone() } else { format!("{title}. {place}") })
            .relative().top(px((1. - shown) * 14.)).opacity(shown).flex_shrink_0().mb(px(10.)).px(px(12.)).pt(px(11.)).pb(px(9.)).rounded(px(14.))
            .border_1().border_color(theme::border()).bg(theme::text().opacity(0.035))
            .child(div().min_h(px(36.)).flex().items_center().gap(px(11.))
                .child(div().size(px(34.)).flex_shrink_0().rounded(px(10.)).bg(theme::accent().opacity(0.17)).flex().items_center().justify_center()
                    .child(chrome::small_icon(icon, 19., theme::accent_text())))
                .child(div().flex_1().min_w_0().flex().flex_col()
                    .child(div().text_size(px(15.5)).line_height(px(19.)).font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(title.clone()))
                    .when(!place.is_empty(), |el| el.child(div().text_size(px(13.)).line_height(px(17.)).text_color(theme::muted()).whitespace_normal().child(place))))
                .child(div().id(SharedString::from(id.clone())).debug_selector(move || id).role(Role::Button).aria_label(format!("{see}: {title}")).aria_expanded(turn.on)
                    .focusable().tab_stop(true).flex_shrink_0().min_h(px(30.)).px(px(6.)).rounded(px(8.)).flex().items_center().gap(px(4.)).cursor_pointer()
                    .text_size(px(13.5)).text_color(theme::body_text()).hover(|el| el.bg(theme::hover())).focus_visible(|el| el.bg(theme::hover()))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_card(kind, cx)))
                    .child(see)
                    .child(chrome::small_icon(IconName::ChevronRight, 16., theme::muted()).transform(Transformation::rotate(percentage(0.25 * open))))))
            .child(div().mt(px(9.)).child(choices))
            .child(div().relative().mt(px(5.)).min_h(px(24.)).px(px(3.)).py(px(3.)).text_size(px(13.)).line_height(px(18.)).text_color(theme::muted())
                .children(old.map(|(old, leaving)| div().absolute().left(px(3.)).right(px(3.)).top(px(3.)).opacity(leaving).truncate().child(old)))
                .child(div().id(SharedString::from(format!("main-machine-hint-{kind:?}"))).role(Role::Status).opacity(entered).whitespace_normal().child(hint)))
            .when(open > 0.01, |el| el.child(div().mt(px(6. * open)).opacity(open).when(open < 0.99, |el| el.overflow_hidden().max_h(px(open * card.items.len() as f32 * 58.)))
                .children(items)))
    }

    fn item_view(&mut self, card: &DecisionCard, item: &DecisionItem, width: f32, clock: Clock, cx: &mut Context<Self>) -> Div {
        let decided = card.decided(item, &self.choices);
        let own = self.choices.items.contains_key(&item.entry);
        let turn = self.item_open.get(&item.entry).copied().unwrap_or_default();
        let grown = turn.value(clock, 20, GLIDE.lasting(320));
        let holders = item.holders();
        let about = match &item.about {
            Some(about) => self.translated.get(about).unwrap_or(about).clone(),
            None if holders.is_empty() => String::new(),
            None => tr_shared("main_machine_decide_where", &[("machines", and_list(&holders).as_str())]),
        };
        let label = rules::decision_text(card.kind, &decided, &self.main, Some(item));
        let name = tr_shared("main_machine_decide_item_choice", &[("name", item.name.as_str())]);
        let chip = self.handle(format!("chip-{}", item.entry), cx).tab_stop(true);
        let choices = (grown > 0.01).then(|| {
            let options: Vec<(Decision, String)> = item.options.iter().map(|option| (option.clone(), rules::decision_text(card.kind, option, &self.main, Some(item)))).collect();
            let on = item.options.iter().position(|option| *option == decided).unwrap_or_default();
            self.segments(Control::Item(item.entry.clone()), name.clone(), options, on, width, clock, cx)
        });
        let (entry, id) = (item.entry.clone(), format!("main-machine-item-{}", item.entry));
        let (fill, ink) = if own { (theme::accent().opacity(0.24), theme::accent_text()) } else { (theme::text().opacity(0.08), theme::body_text()) };
        let failures = item.failed.iter().map(|failure| div().pb(px(6.)).text_size(px(12.5)).text_color(theme::danger_text()).whitespace_normal().child(not_received(failure)));
        div().border_t_1().border_color(theme::border()).bg(theme::accent().opacity(0.07 * grown))
            .child(div().min_h(px(52.)).py(px(7.)).flex().items_center().gap(px(10.))
                .child(div().flex_1().min_w_0().flex().flex_col()
                    .child(div().truncate().text_size(px(14.5)).line_height(px(18.)).font_weight(FontWeight::MEDIUM).child(item.name.clone()))
                    .when(!about.is_empty(), |el| el.child(div().text_size(px(13.)).line_height(px(17.)).text_color(theme::muted()).whitespace_normal().line_clamp(2).text_ellipsis().child(about))))
                .child(div().id(SharedString::from(id.clone())).debug_selector(move || id).role(Role::Button).aria_label(format!("{name}: {label}")).aria_expanded(turn.on)
                    .track_focus(&chip).flex_shrink_0().min_w(px(132.)).max_w(px(190.)).min_h(px(28.)).px(px(8.)).py(px(4.)).rounded(px(8.)).bg(fill).text_color(ink)
                    .flex().items_center().justify_center().gap(px(3.)).text_size(px(12.5)).line_height(px(16.)).font_weight(FontWeight::MEDIUM).cursor_pointer()
                    .focus_visible(|el| el.shadow(vec![stage::halo(theme::accent_focus(), 0., 2., 0.)]))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_item(&entry, cx)))
                    .child(div().min_w_0().text_center().whitespace_normal().child(label))
                    .child(chrome::small_icon(IconName::ChevronRight, 13., ink).flex_shrink_0().transform(Transformation::rotate(percentage(0.25 * grown))))))
            .children(failures)
            .children(choices.map(|choices| div().opacity(grown).pb(px(10. * grown)).when(grown < 0.99, |el| el.overflow_hidden().max_h(px(46. * grown * if item.options.len() > 3 { item.options.len() as f32 } else { 1. })))
                .child(choices)))
    }

    fn cards_view(&mut self, width: f32, shown: f32, shift: f32, clock: Clock, cx: &mut Context<Self>) -> Div {
        let cards = self.cards.clone();
        let list: Vec<Stateful<Div>> = cards.iter().enumerate().map(|(order, card)| self.card_view(card, order, width - 48., clock, cx)).collect();
        // Mais embaixo: o fim da lista esmaece.
        let more = f32::from(self.scroll.max_offset().y) + f32::from(self.scroll.offset().y) > 1.;
        div().absolute().top_0().bottom_0().left(px(shift)).w(px(width)).opacity(shown)
            .child(div().id("main-machine-decide-cards").size_full().px(px(24.)).overflow_y_scroll().track_scroll(&self.scroll).flex().flex_col().children(list))
            .when(more, |el| el.child(div().absolute().left_0().right_0().bottom_0().h(px(34.))
                .bg(linear_gradient(180., linear_color_stop(theme::raised().opacity(0.), 0.), linear_color_stop(theme::raised(), 1.)))))
    }

    // ---- O resumo e o andamento ----

    fn lines(&self) -> Vec<EffectLine> {
        match &self.run {
            Some(run) => run.lines.clone(),
            None if matches!(self.step, Step::Choose | Step::Summary) => self.decided().0,
            None => Vec::new(),
        }
    }

    fn line_view(&mut self, line: &EffectLine, order: usize, clock: Clock) -> Stateful<Div> {
        let shown = clock.run(self.summary_at + 0.2 + order as f32 * 0.09, RISE.lasting(420));
        let total = line.items.len();
        let stays = line.effect == Effect::Stay;
        let (done, trouble) = self.run.as_ref().map_or((0, Vec::new()), |run| (run.done(line), run.trouble(line)));
        let ended = matches!(self.step, Step::Done | Step::Undoing);
        let complete = self.run.is_some() && trouble.is_empty() && if stays { ended } else { done == total };
        if let Some(turn) = self.ends.get_mut(order) { turn.set(complete, clock.now); }
        let finished = self.ends.get(order).map_or(0., |turn| turn.value(clock, 0, SHOW.lasting(220)));
        let part = done as f32 / total.max(1) as f32;
        if let Some(fill) = self.fills.get_mut(order) && fill.to != part {
            let now = mix(fill.from, fill.to, clock.run(fill.at, SHOW.lasting(300)));
            *fill = Fill { from: now, to: part, at: clock.now };
        }
        let filled = self.fills.get(order).map_or(0., |fill| mix(fill.from, fill.to, clock.run(fill.at, SHOW.lasting(300))));
        let working = self.run.is_some() && !stays;
        let (icon, ink, fill, bar) = match line.effect {
            Effect::Enter => (IconName::Download, theme::accent_text(), theme::accent().opacity(0.2), theme::accent()),
            Effect::Remove => (IconName::Trash, theme::warning_text(), theme::warning().opacity(0.16), theme::warning()),
            Effect::Change => (IconName::GitCompare, theme::accent_text(), theme::accent().opacity(0.2), theme::accent()),
            Effect::Stay => (IconName::MapPin, theme::body_text(), theme::text().opacity(0.08), theme::accent()),
        };
        let title = rules::line_title(line, finished > 0.5);
        let count = (working && total > 1 && finished < 0.5 && matches!(self.step, Step::Doing | Step::Done))
            .then(|| tr_shared("main_machine_group_progress", &[("done", done.to_string().as_str()), ("total", total.to_string().as_str())]));
        let id = format!("main-machine-line-{:?}", line.effect);
        div().id(SharedString::from(id.clone())).debug_selector(move || id).role(Role::ListItem).aria_label([Some(title.clone()), count.clone()].into_iter().flatten().collect::<Vec<_>>().join(". "))
            .relative().top(px((1. - shown) * 12.)).opacity(shown).flex_shrink_0().mb(px(12.)).min_h(px(96.)).px(px(16.)).py(px(14.)).rounded(px(14.)).overflow_hidden()
            .border_1().border_color(theme::border()).bg(theme::text().opacity(0.035)).flex().flex_col().justify_center()
            .child(div().flex().items_center().gap(px(15.))
                .child(div().size(px(46.)).flex_shrink_0().rounded(px(13.)).bg(fill).flex().items_center().justify_center().child(chrome::small_icon(icon, 23., ink)))
                .child(div().flex_1().min_w_0().flex().flex_col().opacity((1. - 2. * finished).abs())
                    .child(div().text_size(px(18.)).line_height(px(23.)).font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(title))
                    .child(div().text_size(px(14.)).line_height(px(19.)).text_color(theme::muted()).whitespace_normal().child(rules::line_detail(line))))
                .children(count.map(|count| div().flex_shrink_0().text_size(px(14.)).font_features(chrome::tabular()).text_color(theme::muted()).child(count)))
                .when(finished > 0.01 && !stays, |el| el.child(div().flex_shrink_0().opacity(finished).child(chrome::small_icon(IconName::Check, 22., theme::success()))))
                .when(!trouble.is_empty(), |el| el.child(div().flex_shrink_0().child(chrome::small_icon(IconName::TriangleAlert, 20., theme::warning_text())))))
            .when(!trouble.is_empty(), |el| el.child(div().id(("main-machine-line-trouble", order)).role(Role::Alert).mt(px(10.)).flex().flex_col().gap(px(4.)).text_size(px(12.5)).line_height(px(17.))
                .children(trouble.into_iter().map(|(text, detail)| div().flex().flex_col().child(div().text_color(theme::danger_text()).whitespace_normal().child(text))
                    .when(!detail.is_empty(), |el| el.child(div().text_color(theme::muted()).whitespace_normal().child(detail)))))))
            .when(working && filled > 0. && finished < 0.99, |el| el.child(div().absolute().left_0().bottom_0().h(px(3.)).w(relative(filled)).bg(bar).opacity(1. - finished)))
    }

    fn summary_view(&mut self, width: f32, shown: f32, shift: f32, clock: Clock) -> Div {
        let note = |id: &'static str, text: String, ink: Hsla| div().id(id).flex_shrink_0().mb(px(12.)).px(px(14.)).py(px(10.)).rounded(px(12.)).bg(theme::warning().opacity(0.12))
            .text_size(px(13.)).line_height(px(18.)).text_color(ink).whitespace_normal().child(text);
        // Desfeito, as linhas do que tinha sido feito não valem mais: fica só o que não voltou.
        let lines = if self.step == Step::Undone { Vec::new() } else { self.lines() };
        let rows: Vec<Stateful<Div>> = lines.iter().enumerate().map(|(order, line)| self.line_view(line, order, clock)).collect();
        let old = (self.run.is_none() && self.step == Step::Summary && !self.cannot_undo.is_empty())
            .then(|| tr_shared("main_machine_decide_summary_no_undo", &[("machines", and_list(&self.cannot_undo).as_str())]));
        let missed: Vec<Div> = self.ended.iter().filter(|_| self.step == Step::Undone).flat_map(|batch| &batch.failures).map(|failure| {
            div().flex_shrink_0().mb(px(8.)).px(px(14.)).py(px(10.)).rounded(px(12.)).border_1().border_color(theme::border()).bg(theme::text().opacity(0.035)).flex().flex_col().gap(px(2.))
                .child(div().text_size(px(14.5)).font_weight(FontWeight::MEDIUM).whitespace_normal().child(format!("{} · {}", failure.label, failure.machine.name)))
                .child(div().text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(failure.machine.reason.clone()))
                .when(!failure.machine.detail.is_empty(), |el| el.child(div().text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(failure.machine.detail.clone())))
        }).collect();
        div().absolute().top_0().bottom_0().left(px(shift)).w(px(width)).opacity(shown)
            .child(div().id("main-machine-decide-lines").role(Role::List).size_full().px(px(24.)).overflow_y_scroll().track_scroll(&self.summary_scroll).flex().flex_col()
                .children(old.map(|text| note("main-machine-decide-no-undo", text, theme::warning_text()).debug_selector(|| "main-machine-decide-no-undo".into()).role(Role::Status)))
                .children(rows)
                .children(missed))
    }

    // ---- O rodapé ----

    fn labels(&self, step: Step) -> (String, Option<String>) {
        let (first, second) = match step {
            Step::Choose => ("main_machine_continue", Some("main_machine_decide_later")),
            Step::Summary => ("main_machine_decide_confirm", Some("main_machine_decide_back")),
            Step::Doing => ("main_machine_decide_doing", None),
            Step::Done => ("main_machine_decide_finish", self.offer().map(|_| "main_machine_decide_undo")),
            Step::Undoing => ("main_machine_decide_undoing", None),
            Step::Undone => ("main_machine_decide_finish", self.offer().map(|_| "main_machine_decide_undo")),
        };
        (tr_shared(first, &[]), second.map(|key| tr_shared(key, &[])))
    }

    fn footer(&self, clock: Clock, cx: &mut Context<Self>) -> Div {
        let (leaving, coming) = self.crossing(clock);
        let face = |step: Step, shown: f32| {
            let face = div().absolute().inset_0().rounded(px(14.)).opacity(shown).flex().items_center().justify_center().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(self.labels(step).0);
            match step {
                Step::Choose | Step::Summary => face.bg(stage::accent_fill()).text_color(theme::on_accent()),
                Step::Doing | Step::Undoing => face.bg(theme::accent_dim()).text_color(theme::accent_text()),
                Step::Done | Step::Undone => face.bg(theme::text()).text_color(theme::raised()),
            }
        };
        let press = clock.bump(self.pressed_at - 0.06, 0.24);
        let (first, second) = self.labels(self.step);
        let ring = || vec![stage::halo(theme::accent_focus(), 0., 2., 0.)];
        let undo = matches!(self.step, Step::Done | Step::Undone);
        div().flex_shrink_0().px(px(24.)).pt(px(14.)).pb(px(20.)).opacity(clock.run(self.cards_at + 0.15, RISE.lasting(400)))
            .children(self.undo_error.clone().map(|error| div().id("main-machine-decide-undo-error").role(Role::Alert).mb(px(10.)).text_center().text_size(px(13.))
                .text_color(theme::danger_text()).whitespace_normal().child(error)))
            .child(div().id("main-machine-decide-go").debug_selector(|| "main-machine-decide-go".into()).role(Role::Button).aria_label(first).track_focus(&self.primary)
                .relative().h(px(50. - 2. * press)).mx(px(8. * press)).my(px(press)).rounded(px(14.)).focus_visible(|el| el.shadow(ring()))
                .children(self.before.filter(|_| leaving > 0.01).map(|before| face(before, leaving)))
                .child(face(self.step, coming))
                .when(!self.working(), |el| el.cursor_pointer().on_click(cx.listener(|this, _, window, cx| this.press_primary(window, cx)))))
            // O lugar fica: sem ele o botão de cima desceria a cada passo.
            .child(div().mt(px(8.)).h(px(44.)).children(second.map(|label| div().id("main-machine-decide-second").debug_selector(|| "main-machine-decide-second".into())
                .role(Role::Button).aria_label(label.clone()).track_focus(&self.secondary).size_full().rounded(px(12.)).opacity(coming).flex().items_center().justify_center()
                .text_size(px(15.)).font_weight(if undo { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM }).text_color(if undo { theme::text() } else { theme::body_text() })
                .when(undo, |el| el.border_1().border_color(theme::border_strong())).cursor_pointer().hover(|el| el.bg(theme::hover())).focus_visible(|el| el.shadow(ring()))
                .child(label).on_click(cx.listener(|this, _, window, cx| this.press_secondary(window, cx))))))
    }
}

/// A principal e as que recebem dela, na ordem da lista.
fn tiles(progress: &Progress, icon: impl Fn(&str) -> IconName) -> Vec<Tile> {
    progress.machines.iter().filter(|machine| machine.role != MachineRole::Apart).map(|machine| Tile {
        server: machine.server.clone(), name: machine.name.clone(), icon: icon(&machine.server), main: machine.role == MachineRole::Main, off: machine.state == MachineState::Later,
    }).collect()
}

/// Onde as máquinas ficam na faixa de cima, de 0 a 1.
pub(in crate::app) fn slots(count: usize) -> Vec<f32> {
    match count {
        0 => Vec::new(),
        1 => vec![0.5],
        2 => vec![0.3, 0.7],
        3 => vec![0.2, 0.5, 0.8],
        many => (0..many).map(|index| 0.1 + 0.8 * index as f32 / (many - 1) as f32).collect(),
    }
}

/// Um arco por cima, do lado de uma máquina ao da outra; o que passa por cima de outra máquina sobe mais.
pub(in crate::app) fn arch(from: Spot, to: Spot, edge: f32, room: f32) -> Curve {
    let way = if to.0 >= from.0 { 1. } else { -1. };
    let lift = if (to.0 - from.0).abs() > room * 1.5 { 50. } else { 20. };
    let (start, end) = ((from.0 + (edge + 8.) * way, from.1 - 4.), (to.0 - (edge + 8.) * way, to.1 - 4.));
    [start, (start.0 + 16. * way, start.1 - lift), (end.0 - 16. * way, end.1 - lift), end]
}

/// Onde o ícone está na passagem `part` (de 0 a 1), e quanto dele se vê. `back`: da máquina para a principal.
fn hop(part: f32, path: &Curve, back: bool) -> Option<(Spot, f32)> {
    if !(0. ..1.).contains(&part) { return None; }
    let far = GLIDE.ease(part);
    Some((stage::on_curve(path, if back { 1. - far } else { far }), (part * 5.).min((1. - part) * 5.).min(1.)))
}

pub(super) fn group_icon(group: Group) -> IconName {
    match group {
        Group::Skills => IconName::Blocks,
        Group::Plugins => IconName::Puzzle,
        Group::Agents => IconName::Bot,
        Group::Keys => IconName::Key,
        Group::Other => IconName::SlidersHorizontal,
    }
}

impl Render for Decider {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let clock = self.clock(cx);
        self.advance(clock, self.now());
        if !clock.still && clock.now < self.lively { window.request_animation_frame(); }
        if std::mem::take(&mut self.refocus) {
            // No resumo o foco começa no Voltar: um Enter a mais não confirma sem ler.
            let target = match self.step {
                Step::Summary => &self.secondary,
                Step::Doing | Step::Undoing => &self.leave,
                Step::Choose | Step::Done | Step::Undone => &self.primary,
            }.clone();
            window.defer(cx, move |window, cx| window.focus(&target, cx));
        }
        let viewport = window.viewport_size();
        let width = (WIDTH - 2.).min(f32::from(viewport.width) - 50.);
        let height = HEIGHT.min(f32::from(viewport.height) - 64.);
        // Em janela baixa quem sai é a faixa das máquinas: os botões estão sempre à vista.
        let roomy = height - TITLE - FOOT - STAGE >= 150.;
        // Só entre as escolhas e o resumo a lista desliza; o resto troca no lugar.
        let (gone, slid) = (1. - clock.run(self.step_at, SHOW.lasting(200)), clock.run(self.step_at, GLIDE.lasting(420)));
        let (came, landed) = (clock.run(self.step_at, SHOW.lasting(260).after(180)), clock.run(self.step_at, SHOW.lasting(450).after(120)));
        let (choosing, was_choosing) = (self.step == Step::Choose, self.before.map(|before| before == Step::Choose));
        let cards = match (choosing, was_choosing) {
            (true, None | Some(true)) => Some((1., 0.)),
            (true, Some(false)) => Some((came, -26. * (1. - landed))),
            (false, Some(true)) if gone > 0.01 => Some((gone, -26. * slid)),
            (false, _) => None,
        };
        let summary = match (choosing, was_choosing) {
            (false, Some(true)) => Some((came, 26. * (1. - landed))),
            (false, _) => Some((1., 0.)),
            (true, Some(false)) if gone > 0.01 => Some((gone, 26. * slid)),
            (true, _) => None,
        };
        let cards = cards.map(|(shown, shift)| self.cards_view(width, shown, shift, clock, cx));
        let summary = summary.map(|(shown, shift)| self.summary_view(width, shown, shift, clock));
        let accent = theme::accent();
        div().id("main-machine-decide").debug_selector(|| "main-machine-decide".into()).relative().w_full().h(px(height)).flex().flex_col().text_color(theme::text())
            .child(div().absolute().left_0().right_0().top_0().h(px(270.)).rounded_t(px(RADIUS - 1.))
                .bg(linear_gradient(180., linear_color_stop(accent.opacity(0.22), 0.), linear_color_stop(accent.opacity(0.), 1.))))
            .map(|el| if roomy { el.child(self.machines(clock, width)) } else { el.child(div().flex_shrink_0().h(px(22.))) })
            .child(self.title(clock))
            .child(div().relative().flex_1().min_h_0().overflow_hidden().children(cards).children(summary))
            .child(self.footer(clock, cx))
            .when(self.working(), |el| el.child(div().id("main-machine-decide-leave").debug_selector(|| "main-machine-decide-leave".into()).role(Role::Button).aria_label(tr("close"))
                .track_focus(&self.leave).absolute().top(px(12.)).right(px(12.)).size(px(30.)).rounded(px(9.)).flex().items_center().justify_center().cursor_pointer()
                .hover(|el| el.bg(theme::hover())).focus_visible(|el| el.bg(theme::hover())).child(chrome::small_icon(IconName::Close, 16., theme::muted()))
                .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)))))
    }
}

// ---- Prévias e testes ----

#[cfg(any(test, debug_assertions))]
impl Decider {
    /// Uma leitura das máquinas de amostra.
    fn tell(&mut self, reads: &Reads, now: Duration, cx: &mut Context<Self>) -> bool {
        let servers = preview::servers();
        let tiles = tiles(&rules::progress(&servers, reads, None, &[]), |server| match server { "vps" => IconName::Server, "notebook" => IconName::Laptop, _ => IconName::Monitor });
        self.hear_at(&servers, reads, &rules::differences(&servers, reads), tiles, now, cx)
    }

    /// Traz a skill `falar` e apaga os plugins, como no mock.
    fn choose_sample(&mut self) {
        self.choices.items.insert(preview::FALAR.to_owned(), Decision::Bring);
        self.choices.cards.insert(CardKind::Missing(Group::Plugins), Decision::Delete);
    }

    /// Confirma o que está marcado, com os pedidos aceitos na hora.
    fn confirm_sample(&mut self, cx: &mut Context<Self>) {
        let (lines, tasks) = self.decided();
        let mut run = Run::new(Some(preview::BATCH.to_owned()), lines, self.basis().0, &tasks, &Reads::new(), Duration::ZERO);
        run.answered(&tasks, Vec::new());
        self.begin(run, cx);
    }

    /// A tela no ponto que `state` pede, montada pelos mesmos passos da de verdade.
    pub(super) fn pose(&mut self, state: &str, cx: &mut Context<Self>) {
        let now = Duration::ZERO;
        self.tell(&preview::pending(state != "old"), now, cx);
        if matches!(state, "" | "live") { return; }
        if state != "old" { self.toggle_card(CardKind::Missing(Group::Skills), cx); }
        if state == "open" { return; }
        self.choose_sample();
        if state == "item" { self.toggle_item(preview::FALAR, cx); return; }
        let at = self.clock(cx).now;
        self.go_to(Step::Summary, at);
        if matches!(state, "summary" | "old") { return; }
        self.confirm_sample(cx);
        match state {
            "doing" => { self.tell(&preview::decided(9, 0, Some("applied")), now, cx); return; }
            "partial" => { self.tell(&preview::decided(20, 3, Some("applied")), now, cx); return; }
            _ => { self.tell(&preview::decided(23, 0, Some("applied")), now, cx); }
        }
        if state == "finished" { return; }
        let seen = self.batch.clone();
        self.begin_undo(preview::BATCH.to_owned(), seen, cx);
        if let Some(undo) = &mut self.undo { undo.busy = false; }
        let batch = match state { "undone" => "undone", "unreturned" => "partial", _ => "undoing" };
        self.tell(&preview::decided(23, 0, Some(batch)), now, cx);
    }
}

/// A tela andando sozinha nos tempos do vídeo do mock.
#[cfg(debug_assertions)]
pub(super) fn live(view: &Entity<Decider>, cx: &mut App) {
    type Move = fn(&mut Decider, &mut Context<Decider>);
    fn go(decider: &mut Decider, step: Step, cx: &mut Context<Decider>) {
        let now = decider.clock(cx).now;
        decider.pressed_at = now;
        decider.go_to(step, now);
        cx.notify();
    }
    fn arrive(decider: &mut Decider, done: usize, cx: &mut Context<Decider>) {
        let now = decider.now();
        decider.tell(&preview::decided(done, 0, Some("applied")), now, cx);
    }
    let moves: [(f32, Move); 11] = [
        (3.5, |decider, cx| { decider.choices.cards.insert(CardKind::Missing(Group::Plugins), Decision::Delete); cx.notify(); }),
        (5.4, |decider, cx| decider.toggle_card(CardKind::Missing(Group::Skills), cx)),
        (7.2, |decider, cx| decider.toggle_item(preview::FALAR, cx)),
        (8.4, |decider, cx| { decider.choices.items.insert(preview::FALAR.to_owned(), Decision::Bring); cx.notify(); }),
        (9., |decider, cx| decider.toggle_item(preview::FALAR, cx)),
        (9.6, |decider, cx| decider.toggle_card(CardKind::Missing(Group::Skills), cx)),
        (10.9, |decider, cx| go(decider, Step::Summary, cx)),
        (13.8, |decider, cx| { decider.pressed_at = decider.clock(cx).now; decider.confirm_sample(cx); }),
        (14.6, |decider, cx| arrive(decider, 1, cx)),
        (15.4, |decider, cx| arrive(decider, 12, cx)),
        (17.1, |decider, cx| arrive(decider, 23, cx)),
    ];
    view.update(cx, |decider, cx| {
        decider.enter(true, cx);
        cx.spawn(async move |this, cx| {
            let mut before = 0.;
            for (at, act) in moves {
                cx.background_executor().timer(Duration::from_secs_f32(at - before)).await;
                before = at;
                if this.update(cx, act).is_err() { return; }
            }
        }).detach();
    });
}

/// O Esc é o "Decidir depois", menos com algo andando; o clique fora não fecha, para não perder a conta do que se lia.
pub(super) fn show(view: Entity<Decider>, window: &mut Window, cx: &mut App) {
    let shown = view.clone();
    let dialog = window.open_dialog(cx, move |dialog, _, _| {
        let (busy, closed) = (shown.clone(), shown.clone());
        popup::dialog_rounded(dialog, RADIUS).w(px(WIDTH)).p_0().centered().overlay_closable(false).close_button(false).on_ok(enter_to_focused)
            .on_cancel(move |_, _, cx| !busy.read(cx).working())
            .on_close(move |_, window, cx| closed.update(cx, |decider, cx| decider.closed(window, cx)))
            .child(shown.clone())
    });
    view.update(cx, |decider, _| decider.dialog = Some(dialog));
    cx.set_global(OpenQuestion(window.window_handle(), dialog));
}

// ---- No Hangar ----

impl Hangar {
    fn decider_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<Decider> {
        if let Some(view) = &self.main_machine.decider { return view.clone(); }
        let hangar = cx.entity().downgrade();
        let view = cx.new(|cx| Decider::new(hangar, window, cx));
        self.main_machine.decider = Some(view.clone());
        self.inform_decider(cx);
        view
    }

    /// Leva a última leitura à tela, aberta ou não.
    pub(super) fn inform_decider(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.main_machine.decider.clone() else { return };
        let m = &self.main_machine;
        let tiles = m.progress.as_ref().map(|progress| tiles(progress, |server| self.main_machine_icon(server))).unwrap_or_default();
        let empty = view.update(cx, |decider, cx| decider.hear(&self.servers, &m.reads, &m.differences, tiles, cx));
        let Some((handle, dialog)) = m.window.zip(view.read(cx).dialog).filter(|_| empty) else { return };
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                window.close_dialog_by_id(dialog, cx);
                view.update(cx, |decider, cx| decider.closed(window, cx));
            });
        });
    }

    /// `question`: logo depois da escolha da principal.
    pub(super) fn open_decider(&mut self, question: bool, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.decider_view(window, cx);
        if view.read(cx).dialog.is_some() { return; }
        view.update(cx, |decider, cx| decider.enter(question, cx));
        show(view, window, cx);
        self.translate_abouts(cx);
        self.read_main_machine(Duration::from_secs(1), cx);
    }

    pub(super) fn deciding(&self, cx: &App) -> bool { self.main_machine.decider.as_ref().is_some_and(|view| view.read(cx).dialog.is_some()) }

    /// As perguntas e as novidades que esperavam entram agora.
    fn decider_closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.question_closed(cx);
        self.show_main_machine(window, cx);
        self.read_main_machine(Duration::from_secs(1), cx);
        cx.notify();
    }

    /// Descrições no idioma da tela, pela principal ou por outra que responda. Até chegarem, vale a original.
    pub(super) fn translate_abouts(&mut self, cx: &mut Context<Self>) {
        let m = &mut self.main_machine;
        if m.decider.is_none() && m.shown.is_none() { return; }
        let english = crate::i18n::english();
        m.abouts.speak(english);
        self.abouts_translated(cx);
        let m = &mut self.main_machine;
        if m.sample { return; }
        let texts: BTreeSet<String> = m.differences.iter().filter_map(|difference| difference.about.clone()).filter(|about| !m.abouts.known.contains_key(about)).collect();
        let on = |server: &str| matches!(m.reads.get(server), Some(rules::Read::Ok(_)));
        let main = m.progress.iter().flat_map(|progress| &progress.machines).find(|machine| machine.role == MachineRole::Main && on(&machine.server)).map(|machine| machine.server.clone());
        let Some(entry) = self.servers.iter().find(|entry| Some(&entry.id) == main.as_ref()).or_else(|| self.servers.iter().find(|entry| on(&entry.id))).cloned() else { return };
        if texts.is_empty() || m.abouts.asking { return; }
        m.abouts.asking = true;
        let job = self.runtime.spawn(async move { rules::translate(&entry, texts.into_iter().collect(), english).await });
        cx.spawn(async move |this, cx| {
            let translated = job.await.ok().flatten();
            let _ = this.update(cx, |this, cx| {
                let m = &mut this.main_machine;
                m.abouts.speak(crate::i18n::english());
                if m.abouts.arrived(english, translated) { this.abouts_translated(cx); } else { this.retranslate_abouts(cx); }
            });
        }).detach();
    }

    /// Leva as descrições às telas que as mostram.
    fn abouts_translated(&mut self, cx: &mut Context<Self>) {
        let m = &self.main_machine;
        if let Some(view) = &m.decider { view.update(cx, |decider, cx| decider.translate(&m.abouts.known, cx)); }
        self.inform_send(cx);
    }

    /// O idioma mudou: com a tela aberta, as descrições mudam junto; fechada, na próxima abertura.
    pub(in crate::app) fn retranslate_abouts(&mut self, cx: &mut Context<Self>) { if self.deciding(cx) || self.main_machine.shown.is_some() { self.translate_abouts(cx); } }

    /// Só "deixar": sem resumo e sem lote, e a tela fecha.
    fn leave_everything(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.main_machine.decider.clone().filter(|_| !self.main_machine.panel.busy() && !self.main_machine.sample) else { return };
        let (cards, tasks) = { let decider = view.read(cx); (decider.basis().0.clone(), decider.decided().1) };
        self.send_tasks(&cards, tasks, None, cx);
        view.update(cx, |decider, cx| { decider.choices = Choices::default(); decider.close(window, cx); });
    }

    fn start_decision(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let m = &self.main_machine;
        let Some(view) = m.decider.clone().filter(|_| !m.panel.busy() && !m.sample) else { return };
        if view.read(cx).step != Step::Summary { return; }
        let cards = view.read(cx).basis().0.clone();
        let (lines, tasks) = view.read(cx).decided();
        let batch = rules::cannot_undo(&self.servers, &m.reads).is_empty().then(rules::new_batch).flatten();
        let run = Run::new(batch.clone(), lines, &cards, &tasks, &m.reads, view.read(cx).now());
        view.update(cx, |decider, cx| decider.begin(run, cx));
        self.send_tasks(&cards, tasks, batch, cx);
    }

    /// Os pedidos seguem mesmo com a tela fechada. `cards`: os que a pessoa viu, de onde sai a versão de cada máquina.
    fn send_tasks(&mut self, cards: &[DecisionCard], tasks: Vec<DecisionTask>, batch: Option<String>, cx: &mut Context<Self>) {
        self.main_machine.wait_for_reply();
        let (servers, requests) = (self.servers.clone(), rules::decision_requests(cards, &tasks, batch.is_some()));
        let job = self.runtime.spawn(async move { rules::send_decisions(&servers, &requests, batch.as_deref()).await });
        cx.spawn(async move |this, cx| {
            let reply = job.await.ok();
            let _ = this.update(cx, |this, cx| {
                let m = &mut this.main_machine;
                m.panel.answered();
                let failed = match reply {
                    Some(reply) => { m.reads.extend(reply.reads); reply.failed }
                    None => tasks.iter().enumerate().map(|(index, task)| (index, MachineFailure { server: task.server.clone(), detail: String::new(),
                        name: this.servers.iter().find(|entry| entry.id == task.server).map(|entry| entry.label.clone()).unwrap_or_default(),
                        reason: tr_shared("main_machine_tap_failed", &[]) })).collect(),
                };
                let view = this.main_machine.decider.clone().filter(|view| view.read(cx).run.as_ref().is_some_and(|run| run.busy));
                match view {
                    Some(view) => view.update(cx, |decider, _| if let Some(run) = &mut decider.run { run.answered(&tasks, failed); }),
                    None if !failed.is_empty() => this.main_machine.panel.failed(failed.iter().map(|(_, failure)| not_received(failure)).collect::<Vec<_>>().join("\n")),
                    None => {}
                }
                this.refresh_main_machine(cx);
                this.read_main_machine(Duration::from_secs(1), cx);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn undo_decision(&mut self, batch: String, cx: &mut Context<Self>) {
        let m = &mut self.main_machine;
        let Some(view) = m.decider.clone().filter(|view| !m.panel.busy() && !m.sample && !view.read(cx).working()) else { return };
        m.wait_for_reply();
        let (servers, reads) = (self.servers.clone(), self.main_machine.reads.clone());
        let seen = rules::batch(&servers, &reads, Some(&batch));
        view.update(cx, |decider, cx| decider.begin_undo(batch.clone(), seen, cx));
        let job = self.runtime.spawn(async move { rules::undo_batch(&servers, &reads, &batch).await });
        cx.spawn(async move |this, cx| {
            let reply = job.await.unwrap_or_else(|_| Err(tr_shared("main_machine_tap_failed", &[])));
            let _ = this.update(cx, |this, cx| {
                let m = &mut this.main_machine;
                m.panel.answered();
                let error = match reply { Ok(reads) => { m.reads.extend(reads); None } Err(error) => Some(error) };
                view.update(cx, |decider, cx| {
                    let now = decider.clock(cx).now;
                    match error {
                        Some(error) => decider.undo_refused(error, now),
                        None => if let Some(undo) = &mut decider.undo { undo.busy = false; },
                    }
                    cx.notify();
                });
                this.refresh_main_machine(cx);
                this.read_main_machine(Duration::from_secs(1), cx);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// Em Configurações › Máquinas: o que falta decidir, o que está andando e a última mudança. `sending`: o envio está no alto do
    /// painel, com a linha dele para o que falta decidir.
    pub(super) fn decision_panel(&self, sending: bool, cx: &Context<Self>) -> Vec<AnyElement> {
        let m = &self.main_machine;
        let text = |key: &str| tr_shared(key, &[]);
        let look = m.decider.as_ref().map(|view| view.read(cx));
        let busy = m.panel.busy();
        let running = look.filter(|decider| !matches!(decider.step(), Step::Choose | Step::Summary));
        let row = |id: &'static str, icon: AnyElement, title: String, body: Vec<String>, buttons: Vec<AnyElement>| card().id(id).role(Role::Status).flex_wrap().p(px(18.)).gap(px(16.))
            .child(icon)
            .child(div().flex_1().min_w(px(200.)).flex().flex_col().gap(px(2.))
                .child(div().text_size(px(17.)).line_height(px(22.)).font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(title))
                .children(body.into_iter().filter(|line| !line.is_empty()).map(|line| div().text_size(px(14.)).line_height(px(19.)).text_color(theme::muted()).whitespace_normal().child(line))))
            .children(buttons)
            .into_any_element();
        let open = |label: String, strong: bool| press("main-machine-decide-open", &label, true)
            .map(|el| if strong { el.bg(stage::accent_fill()).text_color(theme::on_accent()) } else { el.border_1().border_color(theme::border_strong()) })
            .on_click(cx.listener(|this, _, window, cx| this.open_decider(false, window, cx))).into_any_element();
        let undo = |batch: String| press("main-machine-undo", &tr_shared("main_machine_decide_undo", &[]), !busy).border_1().border_color(theme::border_strong())
            .when(!busy, |el| el.on_click(cx.listener(move |this, _, window, cx| { let _ = this.decider_view(window, cx); this.undo_decision(batch.clone(), cx); }))).into_any_element();
        let mut rows = Vec::new();
        if let Some(decider) = running {
            let step = decider.step();
            let (title, body) = decider.texts(step);
            let (icon, ink, fill) = match step {
                Step::Doing | Step::Undoing => (IconName::RefreshCw, theme::accent_text(), theme::accent().opacity(0.17)),
                _ if title == text("main_machine_decide_partial") || title == text("main_machine_decide_undo_partial") => (IconName::TriangleAlert, theme::warning_text(), theme::warning().opacity(0.14)),
                _ => (IconName::Check, theme::success_text(), theme::success().opacity(0.15)),
            };
            // Com o que decidir, abrir leva aos cartões: o que não voltou é dito aqui.
            let settled = decider.settled() && !m.differences.is_empty();
            let missed = decider.ended.iter().filter(|_| settled).flat_map(|batch| &batch.failures).map(|failure| format!("{} · {}: {}", failure.label, failure.machine.name, failure.machine.reason));
            rows.push(row("main-machine-running", icon_box(icon, ink, fill).into_any_element(), title, std::iter::once(body).chain(missed).collect(),
                if settled { decider.offer().map(|batch| undo(batch.to_owned())).into_iter().collect() } else { vec![open(text("main_machine_decide_see"), false)] }));
            if !settled { return rows; }
        }
        let refused = look.and_then(|decider| decider.undo_error.clone());
        if let Some(error) = refused {
            rows.push(settings_alert_banner(theme::Alert::Danger, error).id("main-machine-undo-error").role(Role::Alert).into_any_element());
        }
        // O que a principal só tem a mandar se envia no painel de cada máquina.
        if !sending && !m.differences.is_empty() && m.reads.keys().any(|server| machine_decides(&m.reads, server)) {
            let main = rules::main_name(&self.servers, &m.reads);
            let kinds: Vec<String> = rules::decision_cards(&m.differences, &main).iter().map(|card| rules::card_title(card, &main)).collect();
            rows.push(row("main-machine-pending", icon_box(IconName::CircleQuestionMark, theme::warning_text(), theme::warning().opacity(0.14)).into_any_element(), text("main_machine_decide_pending"),
                vec![text("main_machine_decide_panel_body"), kinds.join(" · ")], vec![open(text("main_machine_decide_open"), true)]));
        }
        // A que acabou de terminar já está na linha de cima.
        if let Some(batch) = rules::batch(&self.servers, &m.reads, None).filter(|batch| running.is_none() && batch.state != BatchState::Undone) {
            let when = stamp(Some(batch.at as f64 / 1000.)).unwrap_or_default();
            let body = match batch.state {
                BatchState::Undoing => text("main_machine_decide_undoing"),
                BatchState::Partial => text("main_machine_decide_undo_partial"),
                BatchState::Applied | BatchState::Undone => String::new(),
            };
            rows.push(row("main-machine-last", icon_box(IconName::Undo2, theme::muted(), theme::text().opacity(0.08)).into_any_element(), tr_shared("main_machine_decide_last", &[("when", when.as_str())]), vec![body],
                if batch.undoable { vec![undo(batch.id)] } else { Vec::new() }));
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;
    use super::super::tests::{click, draw, shown, window};
    use ::gpui::{KeyUpEvent, Keystroke, TestAppContext, VisualTestContext, size};
    use super::super::preview::{BATCH, FALAR};

    const START: Duration = Duration::ZERO;

    fn heard(run: &mut Run, reads: &Reads, now: Duration) { let servers = preview::servers(); run.follow(&servers, reads, &rules::differences(&servers, reads), now); }

    /// A confirmação do mock: trazer uma skill, apagar 22 plugins e deixar o resto. `reads`: o que se sabia ao confirmar.
    fn confirmed(reads: &Reads) -> (Run, Vec<DecisionTask>) {
        let servers = preview::servers();
        let cards = rules::decision_cards(&rules::differences(&servers, &preview::pending(true)), "Notebook");
        let choices = Choices { cards: HashMap::from([(CardKind::Missing(Group::Plugins), Decision::Delete)]), items: HashMap::from([(FALAR.to_owned(), Decision::Bring)]) };
        let tasks = rules::decision_tasks(&cards, &choices);
        (Run::new(Some(BATCH.into()), rules::decision_summary(&cards, &choices), &cards, &tasks, reads, START), tasks)
    }

    fn accepted(reads: &Reads) -> Run {
        let (mut run, tasks) = confirmed(reads);
        run.answered(&tasks, Vec::new());
        run
    }

    fn line(run: &Run, effect: Effect) -> EffectLine { run.lines.iter().find(|line| line.effect == effect).unwrap().clone() }

    fn pc_off() -> Reads {
        let mut reads = preview::decided(9, 0, None);
        reads.insert("pc".into(), rules::Read::Offline);
        reads
    }

    #[test]
    fn a_change_is_done_only_when_the_machine_confirms_it() {
        let mut run = accepted(&preview::pending(true));
        let (enter, remove) = (line(&run, Effect::Enter), line(&run, Effect::Remove));
        heard(&mut run, &preview::decided(9, 0, None), START);
        assert_eq!((run.done(&enter), run.done(&remove), run.over()), (1, 8, false));
        heard(&mut run, &pc_off(), Duration::from_secs(1));
        assert!(!run.over() && run.done(&remove) == 8, "a máquina que caiu não terminou");
        heard(&mut run, &preview::decided(23, 0, None), Duration::from_secs(2));
        assert!(run.over() && !run.failed() && run.done(&remove) == 22);
    }

    #[test]
    fn done_goes_back_while_another_machine_still_applies_it() {
        let mut run = accepted(&preview::pending(true));
        let remove = line(&run, Effect::Remove);
        let mut hear = |reads: &Reads, secs: u64| { heard(&mut run, reads, Duration::from_secs(secs)); (run.over(), run.failed(), run.done(&remove)) };
        assert_eq!(hear(&preview::decided(23, 0, None), 1), (true, false, 22));
        assert_eq!(hear(&preview::decided(9, 0, None), 2), (false, false, 8), "ainda falta aplicar");
        assert_eq!(hear(&preview::decided(23, 0, None), 3), (true, false, 22));
        assert_eq!(hear(&preview::decided(20, 3, None), 4), (true, true, 19), "a que terminava falhou");
        assert_eq!(hear(&preview::decided(23, 0, None), 5), (true, false, 22));
        assert_eq!(hear(&preview::pending(true), 6), (false, false, 0), "a diferença reapareceu");
    }

    const SKILL: &str = "claude_skills/skills/a";

    fn can_undo() -> Value { json!({"can_undo": true}) }

    /// Uma máquina que só vê diferente a `SKILL`.
    fn row(kind: &str, version: Option<&str>) -> Value { json!({"can_undo": true, "differences": [{"entry": SKILL, "kind": kind, "version": version}]}) }

    fn finished() -> Value { json!({"can_undo": true, "syncs": [{"id": "1", "entry": SKILL, "state": "done"}]}) }

    /// A escolha de uma skill só, com o pedido já aceito.
    fn one_choice(pc: Value, vps: Value, decision: Decision) -> Run {
        let (servers, before) = (preview::servers(), preview::fleet(true, can_undo(), pc, vps));
        let cards = rules::decision_cards(&rules::differences(&servers, &before), "Notebook");
        let choices = Choices { items: HashMap::from([(SKILL.to_owned(), decision)]), ..Default::default() };
        let tasks = rules::decision_tasks(&cards, &choices);
        let mut run = Run::new(Some(BATCH.into()), rules::decision_summary(&cards, &choices), &cards, &tasks, &before, START);
        run.answered(&tasks, Vec::new());
        run
    }

    /// A versão do PC vale também para o VPS, que tinha outra.
    fn replaced_on_both() -> Run { one_choice(row("changed", Some("aaaaaaaaaaaa")), row("changed", Some("bbbbbbbbbbbb")), Decision::There(Some("pc".into()))) }

    #[test]
    fn a_forgotten_send_waits_for_every_machine_it_changes() {
        let mut run = replaced_on_both();
        // O PC reiniciou e não vê mais a diferença; o VPS caiu antes de aplicar.
        let mut reads = preview::fleet(true, can_undo(), can_undo(), can_undo());
        reads.insert("vps".into(), rules::Read::Offline);
        for now in [START, LOST_AFTER, LOST_AFTER * 2] { heard(&mut run, &reads, now); }
        assert!(!run.over(), "o VPS não confirmou");
        heard(&mut run, &reads, APPLY_FOR);
        assert!(run.over() && run.failed());
        assert_eq!(run.troubled(), BTreeSet::from(["vps"]));

        let (mut run, back) = (replaced_on_both(), preview::fleet(true, can_undo(), can_undo(), can_undo()));
        for now in [START, LOST_AFTER] { heard(&mut run, &back, now); }
        assert!(run.over() && !run.failed(), "as duas respondem sem a diferença");
    }

    #[test]
    fn only_a_machine_the_choice_changes_is_waited_for_while_it_compares() {
        let comparing = || preview::fleet(true, can_undo(), finished(), json!({"can_undo": true, "compared": false}));
        let mut run = one_choice(row("only_here", Some("aaaaaaaaaaaa")), can_undo(), Decision::Bring);
        heard(&mut run, &comparing(), START);
        assert!(run.over() && !run.failed(), "o VPS não entra nesta escolha");
        let mut run = replaced_on_both();
        heard(&mut run, &comparing(), START);
        assert!(!run.over(), "o VPS ainda não disse se aplicou");
    }

    #[test]
    fn descriptions_belong_to_the_language_they_were_asked_in() {
        let (mut abouts, texts) = (Abouts::default(), |text: &str| Some(HashMap::from([("original".to_owned(), text.to_owned())])));
        abouts.speak(false);
        assert!(abouts.arrived(false, texts("em português")));
        abouts.speak(true);
        assert!(abouts.known.is_empty(), "a tela mudou para o inglês");
        assert!(!abouts.arrived(false, texts("em português")) && abouts.known.is_empty(), "a resposta atrasada não volta ao português");
        assert!(abouts.arrived(true, texts("in English")));
        assert_eq!(abouts.known["original"], "in English");
    }

    #[test]
    fn a_machine_the_choice_does_not_change_does_not_hold_the_end() {
        // O PC recebe o pedido e termina; o VPS fica como `after`.
        let end = |pc: Value, vps: Value, decision: Decision, after: Value| {
            let mut run = one_choice(pc, vps, decision);
            heard(&mut run, &preview::fleet(true, can_undo(), finished(), after), START);
            (run.over(), run.failed())
        };
        let own = || row("changed", Some("bbbbbbbbbbbb"));
        assert_eq!(end(row("gone_here", None), own(), Decision::Send, own()), (true, false), "o PC apagou, e o VPS tem a versão dele");
        let from_pc = Decision::There(Some("pc".into()));
        assert_eq!(end(row("changed", Some("aaaaaaaaaaaa")), can_undo(), from_pc, own()), (true, false), "o VPS tinha deixado como está");
        let lacks = || row("only_main", None);
        assert_eq!(end(lacks(), lacks(), Decision::Send, lacks()), (false, false), "o VPS também recebe, e ainda falta");
    }

    #[test]
    fn a_machine_that_just_started_neither_ends_nor_loses_the_run() {
        let mut run = accepted(&preview::pending(true));
        let restarted = preview::pc_restarted(preview::decided(9, 0, None));
        heard(&mut run, &restarted, START);
        heard(&mut run, &restarted, LOST_AFTER * 2);
        assert!(!run.over() && !run.failed() && run.done(&line(&run, Effect::Remove)) == 0);
        heard(&mut run, &preview::decided(23, 0, None), LOST_AFTER * 3);
        assert!(run.over() && !run.failed());
    }

    #[test]
    fn a_machine_that_never_comes_back_ends_the_wait_and_can_still_finish_later() {
        let mut run = accepted(&preview::pending(true));
        heard(&mut run, &pc_off(), APPLY_FOR - Duration::from_secs(1));
        assert!(!run.over());
        heard(&mut run, &pc_off(), APPLY_FOR);
        assert!(run.over() && run.failed());
        assert_eq!(run.troubled(), BTreeSet::from(["pc"]));
        assert_eq!(run.trouble(&line(&run, Effect::Remove)).len(), 1, "o mesmo motivo sai uma vez só");
        heard(&mut run, &preview::decided(23, 0, None), APPLY_FOR * 2);
        assert!(!run.failed(), "o fim que chegou depois vale");
    }

    #[test]
    fn a_send_the_server_forgot_is_done_only_when_the_difference_is_gone() {
        let end = |reads: &Reads| {
            let mut run = accepted(&preview::pending(true));
            heard(&mut run, reads, START);
            assert!(!run.over(), "o fim pode chegar antes de a diferença sair da lista");
            heard(&mut run, reads, LOST_AFTER);
            (run.over(), run.failed())
        };
        assert_eq!(end(&preview::sent(["done"; 3])), (true, false));
        assert_eq!(end(&preview::pending(true)), (true, true));
    }

    #[test]
    fn each_failure_says_what_and_where_and_an_older_one_is_not_this_one() {
        let failing = preview::decided(20, 3, None);
        let mut run = accepted(&preview::pending(true));
        heard(&mut run, &failing, START);
        let trouble = run.trouble(&line(&run, Effect::Remove));
        assert!(run.over() && run.trouble(&line(&run, Effect::Enter)).is_empty());
        assert_eq!(trouble.len(), 1);
        for name in ["plugin-20", "plugin-21", "plugin-22", "PC de casa"] { assert!(trouble[0].0.contains(name), "{name}: {}", trouble[0].0); }

        let mut again = accepted(&failing);
        heard(&mut again, &failing, START);
        assert!(!again.failed(), "a falha de antes de confirmar não é desta vez");
    }

    #[test]
    fn a_request_the_machine_refused_fails_only_what_was_in_it() {
        let (mut run, tasks) = confirmed(&preview::pending(true));
        let refusal = |server: &str| MachineFailure { server: server.into(), name: server.into(), reason: "motivo".into(), detail: String::new() };
        let failed = tasks.iter().enumerate().filter(|(_, task)| task.path == TaskPath::Copy || (task.path == TaskPath::Ignore && task.server == "vps"))
            .map(|(index, task)| (index, refusal(&task.server))).collect();
        run.answered(&tasks, failed);
        assert!(matches!(run.fate(FALAR), Some(Fate::Failed(_))) && !run.over());
        heard(&mut run, &preview::decided(23, 0, None), START);
        assert_eq!(run.fate("claude_plugins/plugin:plugin-01"), Some(&Fate::Done));
        assert_eq!(run.trouble(&line(&run, Effect::Stay)), [(not_received(&refusal("vps")), String::new())]);
    }

    // ---- A tela ----

    /// A tela no ponto pedido, com o movimento reduzido.
    fn open(state: &'static str, cx: &mut VisualTestContext) -> Entity<Decider> {
        let view = cx.update(|window, cx| { let view = preview::decider(state, window, cx); show(view.clone(), window, cx); view });
        draw(cx);
        draw(cx);
        view
    }

    fn step(view: &Entity<Decider>, cx: &mut VisualTestContext) -> Step { view.read_with(cx, |decider, _| decider.step) }

    fn title(view: &Entity<Decider>, cx: &mut VisualTestContext) -> String { view.read_with(cx, |decider, _| decider.texts(decider.step).0) }

    fn effects(view: &Entity<Decider>, cx: &mut VisualTestContext) -> Vec<(Effect, usize)> {
        view.read_with(cx, |decider, _| decider.decided().0.iter().map(|line| (line.effect, line.items.len())).collect())
    }

    /// Uma leitura chegando; `true`: não sobrou o que decidir.
    fn told(view: &Entity<Decider>, reads: &Reads, now: Duration, cx: &mut VisualTestContext) -> bool {
        let empty = view.update(cx, |decider, cx| decider.tell(reads, now, cx));
        draw(cx);
        empty
    }

    fn enter(cx: &mut VisualTestContext) {
        cx.simulate_keystrokes("enter");
        // O clique de teclado sai ao soltar a tecla.
        cx.simulate_event(KeyUpEvent { keystroke: Keystroke::parse("enter").unwrap() });
        draw(cx);
        draw(cx);
    }

    fn text(key: &str) -> String { tr_shared(key, &[]) }

    #[::gpui::test]
    fn nothing_changes_until_the_person_picks_something(cx: &mut TestAppContext) {
        let cx = window(cx);
        let view = open("", cx);
        assert_eq!(effects(&view, cx), [(Effect::Stay, 90)]);
        click("main-machine-decide-go", cx);
        assert_eq!(step(&view, cx), Step::Choose, "só deixar não passa pelo resumo");
        click("main-machine-choice-Missing(Skills)-1", cx);
        assert_eq!(effects(&view, cx), [(Effect::Enter, 37), (Effect::Stay, 53)]);
    }

    #[::gpui::test]
    fn one_item_can_go_a_different_way_from_its_card(cx: &mut TestAppContext) {
        let cx = window(cx);
        let view = open("", cx);
        click("main-machine-see-Missing(Skills)", cx);
        click("main-machine-item-claude_skills/skills/brand", cx);
        click("main-machine-choice-claude_skills/skills/brand-1", cx);
        assert_eq!(effects(&view, cx), [(Effect::Enter, 1), (Effect::Stay, 89)]);
        assert!(!shown("main-machine-choice-claude_skills/skills/brand-1", cx), "escolhido, o seletor recolhe");
        click("main-machine-item-claude_skills/skills/brand", cx);
        cx.simulate_keystrokes("tab right");
        draw(cx);
        assert_eq!(effects(&view, cx), [(Effect::Remove, 1), (Effect::Stay, 89)], "as setas trocam a escolha");
        assert!(shown("main-machine-choice-claude_skills/skills/brand-1", cx), "com as setas ele fica aberto");
    }

    #[::gpui::test]
    fn the_summary_comes_first_and_a_second_enter_does_not_confirm(cx: &mut TestAppContext) {
        let cx = window(cx);
        let view = open("", cx);
        view.update(cx, |decider, _| decider.choose_sample());
        click("main-machine-decide-go", cx);
        draw(cx);
        assert_eq!(step(&view, cx), Step::Summary);
        for line in ["main-machine-line-Enter", "main-machine-line-Remove", "main-machine-line-Stay"] { assert!(shown(line, cx), "{line}"); }
        assert!(!shown("main-machine-decide-no-undo", cx));
        enter(cx);
        assert_eq!(step(&view, cx), Step::Choose, "o foco começa no Voltar");
        assert_eq!(effects(&view, cx), [(Effect::Enter, 1), (Effect::Remove, 22), (Effect::Stay, 67)], "voltar não perde as escolhas");
    }

    #[::gpui::test]
    fn what_shows_up_after_the_summary_is_not_confirmed_and_stays_as_a_question(cx: &mut TestAppContext) {
        let cx = window(cx);
        let view = open("summary", cx);
        let read = [(Effect::Enter, 1), (Effect::Remove, 22), (Effect::Stay, 67)];
        told(&view, &preview::office_on(preview::pending(true)), START, cx);
        assert_eq!(effects(&view, cx), read);
        click("main-machine-decide-second", cx);
        assert_eq!(effects(&view, cx), [(Effect::Enter, 1), (Effect::Remove, 22), (Effect::Stay, 68)], "de volta às escolhas, ela aparece");
    }

    #[::gpui::test]
    fn after_a_clean_end_the_next_opening_starts_at_what_is_left(cx: &mut TestAppContext) {
        let cx = window(cx);
        let view = open("doing", cx);
        click("main-machine-decide-leave", cx);
        let reopened = |reads: &Reads, cx: &mut VisualTestContext| {
            told(&view, reads, START, cx);
            view.update(cx, |decider, cx| { decider.enter(false, cx); decider.step })
        };
        assert_eq!(reopened(&preview::decided(20, 3, Some("applied")), cx), Step::Done, "o que falhou é visto antes");
        assert_eq!(reopened(&preview::decided(23, 0, Some("applied")), cx), Step::Done, "sem nada a decidir, mostra o fim");
        assert_eq!(reopened(&preview::office_on(preview::decided(23, 0, Some("applied"))), cx), Step::Choose);
        assert!(view.read_with(cx, |decider, _| decider.run.is_none() && decider.cards.len() == 1));
    }

    #[::gpui::test]
    fn done_says_who_is_off_and_goes_back_when_a_machine_is_still_applying(cx: &mut TestAppContext) {
        let cx = window(cx);
        let view = open("finished", cx);
        let body = |cx: &mut VisualTestContext| view.read_with(cx, |decider, _| decider.texts(Step::Done).1);
        assert!(body(cx).contains("Escritório") && body(cx).ends_with(&text("main_machine_decide_done_body")));
        told(&view, &preview::decided(9, 0, Some("applied")), START, cx);
        assert_eq!(step(&view, cx), Step::Doing);
    }

    #[::gpui::test]
    fn an_older_machine_is_named_before_confirming(cx: &mut TestAppContext) {
        let cx = window(cx);
        let view = open("old", cx);
        assert!(shown("main-machine-decide-no-undo", cx));
        assert_eq!(view.read_with(cx, |decider, _| decider.cannot_undo.clone()), ["VPS"]);
    }

    #[::gpui::test]
    fn escape_decides_later_and_keeps_what_was_marked(cx: &mut TestAppContext) {
        let cx = window(cx);
        let view = open("item", cx);
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(!shown("main-machine-decide", cx) && view.read_with(cx, |decider, _| decider.dialog.is_none()));
        assert_eq!(effects(&view, cx), [(Effect::Enter, 1), (Effect::Remove, 22), (Effect::Stay, 67)]);
    }

    #[::gpui::test]
    fn closing_in_the_middle_does_not_lose_the_run(cx: &mut TestAppContext) {
        let cx = window(cx);
        let view = open("doing", cx);
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(shown("main-machine-decide", cx), "andando, o Esc não fecha");
        click("main-machine-decide-leave", cx);
        assert!(!shown("main-machine-decide", cx));
        assert_eq!(step(&view, cx), Step::Doing);
        assert!(view.read_with(cx, |decider, _| decider.pace()).is_some(), "fechada, as leituras continuam");
        told(&view, &preview::decided(23, 0, Some("applied")), START, cx);
        assert_eq!((step(&view, cx), title(&view, cx)), (Step::Done, text("main_machine_decide_done")));
    }

    #[::gpui::test]
    fn undo_is_offered_only_while_the_main_machine_keeps_the_batch(cx: &mut TestAppContext) {
        let cx = window(cx);
        let view = open("finished", cx);
        assert!(shown("main-machine-decide-second", cx));
        told(&view, &preview::decided(23, 0, Some("partial")), START, cx);
        assert!(!shown("main-machine-decide-second", cx), "o que sobrou não volta nem pedindo de novo");
        told(&view, &preview::decided(23, 0, None), START, cx);
        assert!(!shown("main-machine-decide-second", cx));
        click("main-machine-decide-go", cx);
        assert!(!shown("main-machine-decide", cx));
        assert_eq!(view.read_with(cx, |decider, _| (decider.step, decider.run.is_none(), decider.choices.clone())), (Step::Choose, true, Choices::default()), "a próxima começa do zero");
    }

    #[::gpui::test]
    fn what_did_not_go_is_said_and_the_rest_can_be_undone(cx: &mut TestAppContext) {
        let cx = window(cx);
        let view = open("partial", cx);
        assert_eq!((step(&view, cx), title(&view, cx)), (Step::Done, text("main_machine_decide_partial")));
        assert!(shown("main-machine-decide-second", cx));
    }

    #[::gpui::test]
    fn the_undo_ends_with_who_still_has_to_come_back(cx: &mut TestAppContext) {
        let cx = window(cx);
        let view = open("undone", cx);
        assert_eq!((step(&view, cx), title(&view, cx)), (Step::Undone, text("main_machine_decide_undone")));
        assert!(view.read_with(cx, |decider, _| decider.texts(Step::Undone).1).contains("Escritório"), "a desligada desfaz depois");
        click("main-machine-decide-go", cx);

        let view = open("unreturned", cx);
        assert_eq!((step(&view, cx), title(&view, cx)), (Step::Undone, text("main_machine_decide_undo_partial")));
        let body = view.read_with(cx, |decider, _| decider.texts(Step::Undone).1);
        assert!(body.starts_with(&text("main_machine_decide_partial_body")) && body.contains("Escritório"), "a desligada também é dita: {body}");
        assert!(!shown("main-machine-decide-second", cx));
        told(&view, &preview::decided(23, 0, Some("unfinished")), START, cx);
        assert!(shown("main-machine-decide-second", cx), "ainda dá para pedir de novo");
        told(&view, &preview::decided(23, 0, Some("undone")), START, cx);
        assert_eq!(title(&view, cx), text("main_machine_decide_undone"), "a última máquina desfez depois");
    }

    #[::gpui::test]
    fn an_undo_that_a_machine_does_not_answer_stops_waiting(cx: &mut TestAppContext) {
        let cx = window(cx);
        let view = open("undoing", cx);
        let reads = preview::decided(23, 0, Some("undoing"));
        let start = view.read_with(cx, |decider, _| decider.undo.as_ref().unwrap().at);
        told(&view, &reads, start, cx);
        assert_eq!(step(&view, cx), Step::Undoing);
        told(&view, &reads, start + APPLY_FOR, cx);
        assert_eq!(step(&view, cx), Step::Undone);
        assert!(view.read_with(cx, |decider, _| decider.texts(Step::Undone).1).contains("PC de casa"));
    }

    #[::gpui::test]
    fn asking_to_undo_again_does_not_end_on_the_failure_of_before(cx: &mut TestAppContext) {
        let cx = window(cx);
        let view = open("unreturned", cx);
        let unfinished = preview::decided(23, 0, Some("unfinished"));
        told(&view, &unfinished, START, cx);
        let again = |cx: &mut VisualTestContext| view.update(cx, |decider, cx| {
            let seen = decider.batch.clone();
            decider.begin_undo(BATCH.to_owned(), seen, cx);
            let undo = decider.undo.as_mut().unwrap();
            undo.busy = false;
            undo.at
        });
        let at = again(cx);
        told(&view, &unfinished, at, cx);
        assert_eq!(step(&view, cx), Step::Undoing, "o PC ainda não soube do pedido");
        told(&view, &preview::decided(23, 0, Some("undoing")), at, cx);
        assert_eq!(step(&view, cx), Step::Undoing);
        told(&view, &unfinished, at, cx);
        assert_eq!((step(&view, cx), title(&view, cx)), (Step::Undone, text("main_machine_decide_undo_partial")), "tentou e falhou de novo");

        let at = again(cx);
        told(&view, &unfinished, at + APPLY_FOR, cx);
        assert_eq!((step(&view, cx), title(&view, cx)), (Step::Undone, text("main_machine_decide_undo_partial")), "o prazo passou");
    }

    #[::gpui::test]
    fn undoing_again_from_the_machines_page_waits_too(cx: &mut TestAppContext) {
        let cx = window(cx);
        let view = open("", cx);
        let unfinished = preview::decided(23, 0, Some("unfinished"));
        assert_eq!((step(&view, cx), view.read_with(cx, |decider, _| decider.batch.clone())), (Step::Choose, None));
        let at = view.update(cx, |decider, cx| {
            decider.begin_undo(BATCH.to_owned(), rules::batch(&preview::servers(), &unfinished, Some(BATCH)), cx);
            let undo = decider.undo.as_mut().unwrap();
            undo.busy = false;
            undo.at
        });
        told(&view, &unfinished, at, cx);
        assert_eq!(step(&view, cx), Step::Undoing, "a falha de antes não encerra o pedido novo");
        told(&view, &preview::decided(23, 0, Some("undone")), at, cx);
        assert_eq!((step(&view, cx), title(&view, cx)), (Step::Undone, text("main_machine_decide_undone")));
    }

    #[::gpui::test]
    fn a_refused_undo_comes_back_with_the_reason(cx: &mut TestAppContext) {
        let cx = window(cx);
        let view = open("undoing", cx);
        view.update(cx, |decider, cx| { decider.undo_refused("motivo".into(), 0.); cx.notify(); });
        draw(cx);
        assert_eq!(view.read_with(cx, |decider, _| (decider.step, decider.undo_error.clone())), (Step::Done, Some("motivo".into())));
    }

    #[::gpui::test]
    fn with_nothing_left_to_decide_the_screen_asks_to_close(cx: &mut TestAppContext) {
        let cx = window(cx);
        let view = open("", cx);
        assert!(!told(&view, &preview::pending(true), START, cx));
        assert!(!told(&view, &preview::pc_restarted(preview::sent(["done"; 3])), START, cx), "quem acabou de subir ainda não comparou");
        assert_eq!(effects(&view, cx), [(Effect::Stay, 90)]);
        assert!(told(&view, &preview::sent(["done"; 3]), START, cx));
        assert!(!told(&view, &preview::fleet(true, can_undo(), row("only_here", Some("aaaaaaaaaaaa")), can_undo()), START, cx));
        let other = preview::fleet(true, can_undo(), can_undo(), json!({"can_undo": true, "compared": false}));
        assert!(told(&view, &other, START, cx), "a que ainda compara não estava nos cartões");
    }

    #[::gpui::test]
    fn a_low_window_keeps_the_buttons_and_the_list(cx: &mut TestAppContext) {
        let cx = window(cx);
        cx.simulate_resize(size(px(700.), px(480.)));
        open("open", cx);
        let bounds = |id: &'static str, cx: &mut VisualTestContext| cx.debug_bounds(id).unwrap();
        let (first, go, later) = (bounds("main-machine-choice-Missing(Skills)-0", cx), bounds("main-machine-decide-go", cx), bounds("main-machine-decide-second", cx));
        assert!(first.bottom() <= go.top() && later.bottom() <= px(480.), "{first:?} {go:?} {later:?}");
    }

    #[test]
    fn machines_stay_inside_and_the_long_arch_passes_above() {
        for count in 1..12 { assert!(slots(count).len() == count && slots(count).iter().all(|at| (0.0999..=0.9001).contains(at))); }
        let top = |to: f32| arch((100., 58.), (to, 58.), 23., 150.)[1].1;
        assert!(top(400.) < top(250.));
        assert!(hop(-0.1, &arch((0., 0.), (100., 0.), 10., 100.), false).is_none());
    }
}
