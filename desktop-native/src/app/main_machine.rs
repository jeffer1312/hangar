//! A máquina principal: a pergunta obrigatória ao abrir o app, a leitura de todas as máquinas e o que as telas mostram dela.
//! A regra (quando perguntar, gravar, juntar as respostas) é de `api::main_machine`; aqui fica quando ler e o diálogo.
use super::*;
use super::settings::Page;
use gpui_kit::component::{WindowExt, dialog::DialogId};
use crate::{api::main_machine as rules, motion::{MAIN_MACHINE_RISE as RISE, MAIN_MACHINE_SHOW as SHOW}};
use rules::{Choice, Gate, GateMachine, MachineFailure, MachineRole, MachineState, Progress, Reads, Status};
use stage::{Clock, Flow, Machine, Scene, Turn};

mod decide;
mod differences;
pub(crate) mod news;
#[cfg(any(test, debug_assertions))]
mod preview;
mod send;
pub(in crate::app) mod stage;
pub(in crate::app) use decide::{arch, slots};
pub(in crate::app) use send::{Shown as SendShown, link_row};

/// De quanto em quanto tempo a escolha é levada às máquinas que ainda não a têm.
const SETTLE_EVERY: Duration = Duration::from_secs(300);

/// Sobrevive à troca de servidor: a escolha é de todas as máquinas, não da ativa.
#[derive(Default)]
pub(super) struct MainMachine {
    reads: Reads,
    failed: Vec<MachineFailure>,
    /// A última escolha que este app viu, também em disco: com a principal desligada, quem ainda não a recebeu não sabe dela.
    remembered: Option<Choice>,
    loaded: bool,
    /// O que as telas mostram, refeito a cada leitura. `None`: ainda não há escolha.
    progress: Option<Progress>,
    differences: Vec<rules::Difference>,
    conflicts: Vec<rules::Conflict>,
    failures: Vec<rules::EntryFailure>,
    panel: differences::Panel,
    /// A tela de decidir. Fica guardada fechada: as escolhas marcadas e o que está andando moram nela.
    decider: Option<Entity<decide::Decider>>,
    abouts: decide::Abouts,
    /// O envio para cada máquina, pelo `ServerEntry::id`: continua depois de a pessoa sair da página.
    sends: HashMap<String, send::Slot>,
    /// A máquina aberta em Servidores e o que o painel dela tem no alto.
    shown: Option<(String, SendShown)>,
    chooser: Option<WeakEntity<Chooser>>,
    /// A escolha está sendo gravada: uma leitura do meio do caminho mostraria a de antes.
    saving: bool,
    save_error: Option<SaveError>,
    /// As perguntas de relatório e telemetria esperam a principal.
    consents: bool,
    /// A pergunta ainda vem: esbarrou noutro diálogo, ou nenhuma máquina pode ser escolhida agora.
    blocked: bool,
    /// A pessoa seguiu sem gravar: a pergunta volta na próxima abertura.
    postponed: bool,
    /// As máquinas da última vez que a lista mudou.
    fleet: u64,
    settled: Option<Instant>,
    window: Option<AnyWindowHandle>,
    poll: Option<Task<()>>,
    /// Prévia com dados de amostra: nenhuma leitura de verdade entra.
    sample: bool,
}

impl MainMachine {
    /// Refaz o que as telas mostram; `true` quando algo mudou.
    fn derive(&mut self, servers: &[ServerEntry]) -> bool {
        self.remembered = rules::choice_to_remember(servers, &self.reads, self.remembered.as_ref());
        // Com uma máquina só não há quem receba: a escolha guardada continua, mas nada dela aparece.
        let several = servers.iter().filter(|entry| rules::listed(entry)).count() > 1;
        let progress = Some(rules::progress(servers, &self.reads, self.remembered.as_ref(), &self.failed)).filter(|progress| several && progress.choice.is_some());
        let (differences, conflicts, failures) = if progress.is_some() {
            (rules::differences(servers, &self.reads), rules::conflicts(servers, &self.reads), rules::failures(servers, &self.reads))
        } else { Default::default() };
        let changed = self.progress != progress || self.differences != differences || self.conflicts != conflicts || self.failures != failures;
        (self.progress, self.differences, self.conflicts, self.failures) = (progress, differences, conflicts, failures);
        changed
    }

    /// Um pedido saiu: nenhuma leitura até ele voltar, porque a começada antes não saberia dele.
    fn wait_for_reply(&mut self) {
        self.panel.asked();
        self.poll = None;
    }

    /// Entrou, saiu ou mudou de caminho alguma máquina da pessoa desde a última chamada.
    fn moved(&mut self, servers: &[ServerEntry]) -> bool {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut fleet = DefaultHasher::new();
        for entry in servers.iter().filter(|entry| rules::listed(entry)) { (&entry.id, &entry.address, &entry.token, entry.connect.is_some()).hash(&mut fleet); }
        let fleet = fleet.finish();
        std::mem::replace(&mut self.fleet, fleet) != fleet
    }

    /// O que fazer sem a pergunta na tela. `covered`: outro diálogo está aberto. As de relatório e telemetria só entram
    /// quando a da principal não vem antes delas.
    fn next(&mut self, gate: &Gate, covered: bool) -> Act {
        let asking = gate.ask && !self.postponed;
        let reading = gate.machines.iter().any(|machine| machine.status == Status::Reading);
        let open = self.progress.is_none() && !self.postponed && gate.machines.len() > 1;
        self.blocked = if asking { covered } else { open && (reading || !gate.machines.iter().any(GateMachine::choosable)) };
        if asking { return if covered { Act::Wait } else { Act::Ask }; }
        // Com todas desligadas elas não teriam quem as respondesse.
        let silent = reading || gate.machines.iter().all(|machine| machine.status == Status::Offline);
        if self.blocked && silent || !std::mem::take(&mut self.consents) { Act::Wait } else { Act::Consents }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Act { Ask, Consents, Wait }

/// O diálogo da pergunta: as novidades esperam ele fechar.
struct OpenQuestion(AnyWindowHandle, DialogId);
impl Global for OpenQuestion {}

pub(crate) fn question_open(window: &mut Window, cx: &mut App) -> bool {
    let here = window.window_handle();
    let dialog = cx.try_global::<OpenQuestion>().filter(|question| question.0 == here).map(|question| question.1);
    dialog.is_some_and(|dialog| window.is_dialog_open(dialog, cx))
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SaveError { text: String, reason: String }

/// Ao lado da lista de máquinas. Só identificadores: nenhum segredo.
fn choice_path() -> Option<PathBuf> { Some(saved_connection_path()?.with_file_name("main-machine.json")) }

fn load_choice(path: &std::path::Path) -> Option<Choice> {
    let saved = std::fs::read(path).ok()?;
    serde_json::from_slice(&saved).inspect_err(|error| crate::log_line(&format!("main_machine: escolha guardada ilegível: {error}"))).ok()
}

fn save_choice(path: &std::path::Path, choice: &Choice) -> std::io::Result<()> {
    if let Some(folder) = path.parent() { std::fs::create_dir_all(folder)?; }
    let draft = path.with_extension("tmp");
    std::fs::write(&draft, serde_json::to_vec(choice)?)?;
    std::fs::rename(draft, path)
}

impl Hangar {
    /// Ao conectar: a pergunta da principal vem antes das de relatório e telemetria.
    pub(super) fn ask_main_machine(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.main_machine.window, self.main_machine.consents) = (Some(window.window_handle()), true);
        // Antes da primeira pergunta: sem a escolha guardada ela voltaria com a principal desligada.
        if !std::mem::replace(&mut self.main_machine.loaded, true) { self.main_machine.remembered = choice_path().and_then(|path| load_choice(&path)); }
        self.main_machine_changed(cx);
    }

    /// Toda mudança na lista de máquinas passa por aqui (`start_remote_lists`).
    pub(super) fn main_machine_list_changed(&mut self, cx: &mut Context<Self>) {
        if self.main_machine.moved(&self.servers) { self.main_machine_changed(cx); }
    }

    /// Mudou a lista ou a ligação entre as máquinas: relê todas e leva a escolha a quem falta.
    pub(super) fn main_machine_changed(&mut self, cx: &mut Context<Self>) {
        self.main_machine.settled = None;
        self.read_main_machine(Duration::ZERO, cx);
    }

    fn read_main_machine(&mut self, delay: Duration, cx: &mut Context<Self>) {
        let Some(handle) = self.main_machine.window.filter(|_| !self.main_machine.sample && !self.main_machine.saving && !self.main_machine.panel.busy()) else { return };
        if self.servers.iter().filter(|entry| rules::listed(entry)).count() < 2 {
            self.main_machine.poll = None;
            self.main_machine.reads.clear();
            self.refresh_main_machine(cx);
            // Uma máquina só não tem o que escolher: a pergunta aberta sai, e as que esperavam por ela entram.
            let this = cx.entity().downgrade();
            cx.defer(move |cx| { let _ = handle.update(cx, |_, window, cx| this.update(cx, |this, cx| this.show_main_machine(window, cx))); });
            return;
        }
        // Uma de cada vez: a nova toma o lugar da que esperava.
        self.main_machine.poll = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let Ok(job) = this.update(cx, |this, _| {
                let settle = this.main_machine.settled.is_none_or(|at| at.elapsed() >= SETTLE_EVERY);
                let (servers, remembered) = (this.servers.clone(), this.main_machine.remembered.clone());
                this.runtime.spawn(async move {
                    let reads = rules::read_all(&servers).await;
                    let outcome = if settle { rules::settle(&servers, reads.clone(), remembered.as_ref()).await } else { None };
                    (reads, outcome)
                })
            }) else { return };
            let read = job.await;
            let _ = cx.update_window(handle, |_, window, cx| this.update(cx, |this, cx| match read {
                Ok((reads, outcome)) => this.receive_main_machine(reads, outcome, window, cx),
                Err(_) => this.read_main_machine(SETTLE_EVERY, cx),
            }));
        }));
    }

    fn receive_main_machine(&mut self, reads: Reads, outcome: Option<rules::Outcome>, window: &mut Window, cx: &mut Context<Self>) {
        let m = &mut self.main_machine;
        // Leitura pedida antes de gravar: a resposta da gravação é mais nova.
        if m.saving { return; }
        match outcome {
            Some(outcome) => (m.reads, m.failed, m.settled) = (outcome.reads, outcome.failed, Some(Instant::now())),
            None => m.reads = reads,
        }
        self.refresh_main_machine(cx);
        self.show_main_machine(window, cx);
        self.read_main_machine(self.main_machine_pace(cx), cx);
    }

    fn refresh_main_machine(&mut self, cx: &mut Context<Self>) {
        let before = self.main_machine.remembered.clone();
        if self.main_machine.derive(&self.servers) { cx.notify(); }
        self.inform_decider(cx);
        self.inform_send(cx);
        let Some(choice) = self.main_machine.remembered.clone().filter(|_| self.main_machine.loaded && self.main_machine.remembered != before) else { return };
        static LAST: std::sync::Mutex<u64> = std::sync::Mutex::new(0);
        let ticket = save_ticket();
        self.runtime.spawn_blocking(move || {
            let Some(path) = choice_path() else { return };
            if let Err(error) = save_in_order(&LAST, ticket, || save_choice(&path, &choice)) { crate::log_line(&format!("main_machine: escolha não guardada: {error}")); }
        });
    }

    fn open_chooser(&self) -> Option<Entity<Chooser>> { self.main_machine.chooser.as_ref().and_then(WeakEntity::upgrade) }

    fn show_main_machine(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // As outras perguntas esperam a pessoa decidir; ao fechar, ela chama de novo.
        if self.deciding(cx) { return; }
        let gate = rules::gate(&self.servers, &self.main_machine.reads, self.main_machine.remembered.as_ref());
        let icons = self.main_machine_icons(&gate.machines);
        self.main_machine.blocked = false;
        if let Some(chooser) = self.open_chooser() {
            if !follow(&chooser, &gate, icons.clone(), self.main_machine.progress.clone(), window, cx) { return; }
            self.question_closed(cx);
        }
        let covered = self.connection_dialog || window.has_active_dialog(cx);
        match self.main_machine.next(&gate, covered) {
            Act::Ask => {
                let hangar = cx.entity().downgrade();
                self.main_machine.chooser = Some(open_dialog(hangar, gate.machines, icons, window, cx).downgrade());
            }
            Act::Consents => {
                self.ask_consent(machines::Consent::AutoReport, window, cx);
                self.ask_consent(machines::Consent::Telemetry, window, cx);
            }
            Act::Wait => {}
        }
    }

    /// As novidades que chegaram durante a pergunta aparecem agora.
    fn question_closed(&mut self, cx: &mut Context<Self>) {
        self.main_machine.chooser = None;
        let Some(updater) = cx.try_global::<crate::update::Handle>().map(|handle| handle.0.clone()) else { return };
        updater.update(cx, |updater, cx| updater.show_held_news(cx));
    }

    fn main_machine_pace(&self, cx: &App) -> Duration {
        let m = &self.main_machine;
        let deciding = m.decider.as_ref().and_then(|view| view.read(cx).pace());
        if let Some(pace) = deciding.into_iter().chain(self.sending_pace()).min() { return Duration::from_secs(pace); }
        let linking = self.open_chooser().map(|chooser| matches!(chooser.read(cx).phase, Phase::Linking));
        Duration::from_secs(match linking {
            Some(true) => 1,
            Some(false) => 5,
            None if m.blocked => 5,
            None if self.settings == Some(Page::Servers) => if m.progress.as_ref().is_some_and(|progress| !progress.finished) { 2 } else { 10 },
            None => SETTLE_EVERY.as_secs(),
        })
    }

    fn main_machine_icons(&self, machines: &[GateMachine]) -> Vec<IconName> {
        machines.iter().map(|machine| self.main_machine_icon(&machine.server)).collect()
    }

    /// O ícone da etiqueta da máquina; sem etiqueta, o notebook, como no resto do app.
    fn main_machine_icon(&self, server: &str) -> IconName {
        self.servers.iter().find(|entry| entry.id == server).map_or(IconName::Laptop, |entry| self.machine_icon_at(&entry.address))
    }

    /// O mesmo ícone pelo endereço (ou pela chave dele).
    pub(in crate::app) fn machine_icon_at(&self, address: &str) -> IconName {
        self.tags.get(&servers::norm(address)).and_then(|tags| tags.machine.as_ref()).map_or(IconName::Laptop, |tag| tags::machine_icon(&tag.icon))
    }

    /// Grava a principal e as separadas em todas. O pedido segue mesmo com a tela fechada.
    fn save_main_machine(&mut self, main: String, apart: Vec<String>, cx: &mut Context<Self>) {
        let m = &mut self.main_machine;
        if m.saving || m.sample { return; }
        (m.saving, m.save_error, m.poll) = (true, None, None);
        let (servers, reads, remembered) = (self.servers.clone(), m.reads.clone(), m.remembered.clone());
        let name = servers.iter().find(|entry| entry.id == main).map(|entry| entry.label.clone()).unwrap_or_default();
        let job = self.runtime.spawn(async move { rules::choose_main(&servers, reads, remembered.as_ref(), &main, &apart).await });
        cx.spawn(async move |this, cx| {
            let outcome = job.await.ok();
            let _ = this.update(cx, |this, cx| this.main_machine_saved(outcome, name, cx));
        }).detach();
        cx.notify();
    }

    fn main_machine_saved(&mut self, outcome: Option<rules::Outcome>, name: String, cx: &mut Context<Self>) {
        self.main_machine.saving = false;
        let chooser = self.open_chooser();
        match outcome {
            Some(outcome) if outcome.choice.is_some() => {
                let m = &mut self.main_machine;
                (m.reads, m.failed, m.settled) = (outcome.reads, outcome.failed, Some(Instant::now()));
                self.refresh_main_machine(cx);
                let progress = self.main_machine.progress.clone();
                if let Some(chooser) = chooser { chooser.update(cx, |chooser, cx| { chooser.progress = progress; cx.notify(); }); }
                self.read_main_machine(Duration::from_secs(1), cx);
            }
            other => {
                let error = save_error(other.map(|outcome| outcome.failed).unwrap_or_default(), name);
                match chooser {
                    Some(chooser) => chooser.update(cx, |chooser, cx| chooser.save_failed(error, cx)),
                    None => self.main_machine.save_error = Some(error),
                }
                self.read_main_machine(Duration::from_secs(5), cx);
            }
        }
        cx.notify();
    }

    /// O diálogo terminou: vem o que decidir entre as máquinas, as perguntas que esperavam, ou a página de Máquinas na que falta
    /// ligar. Sem escolha gravada, ela fica para a próxima abertura.
    fn main_machine_answered(&mut self, open: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.main_machine.postponed = self.main_machine.progress.is_none();
        if open.is_none() && !self.main_machine.differences.is_empty() {
            // As novidades e as outras perguntas entram quando esta fechar.
            self.main_machine.chooser = None;
            self.open_decider(true, window, cx);
            return;
        }
        self.question_closed(cx);
        if let Some(server) = open {
            self.open_settings(Page::Servers, window, cx);
            self.open_saved_machine(&server, window, cx);
        }
        self.show_main_machine(window, cx);
        self.read_main_machine(Duration::from_secs(1), cx);
    }
}

/// O que não gravou, numa frase, e o motivo.
fn save_error(failed: Vec<MachineFailure>, name: String) -> SaveError {
    let names: Vec<&str> = if failed.is_empty() { vec![name.as_str()] } else { failed.iter().map(|failure| failure.name.as_str()).collect() };
    SaveError { text: tr_shared("main_machine_save_failed", &[("machines", and_list(&names).as_str())]),
        reason: failed.first().map(|failure| failure.reason.clone()).unwrap_or_default() }
}

// ---- O diálogo ----

const WIDTH: f32 = 600.;
const RADIUS: f32 = 22.;
/// As faixas do diálogo, de cima para baixo: palco (`stage::HEIGHT`), título, lista e rodapé.
const TITLE: f32 = 92.;
const ROW: f32 = 66.;
const STEPS: f32 = 226.;
const FOOT: f32 = 103.;

/// Obrigatório: sem X, sem Esc e sem fechar no clique fora. O Enter é do que está em foco.
fn open_dialog(hangar: WeakEntity<Hangar>, machines: Vec<GateMachine>, icons: Vec<IconName>, window: &mut Window, cx: &mut App) -> Entity<Chooser> {
    let view = cx.new(|cx| Chooser::new(hangar, machines, icons, window, cx));
    show_dialog(view.clone(), window, cx);
    view
}

fn show_dialog(view: Entity<Chooser>, window: &mut Window, cx: &mut App) {
    let (first, shown) = (view.read(cx).first_row(), view.clone());
    let dialog = window.open_dialog(cx, move |dialog, _, _| popup::dialog_rounded(dialog, RADIUS).w(px(WIDTH)).p_0().centered()
        .keyboard(false).overlay_closable(false).close_button(false).on_ok(enter_to_focused).child(shown.clone()));
    view.update(cx, |chooser, _| chooser.dialog = Some(dialog));
    cx.set_global(OpenQuestion(window.window_handle(), dialog));
    // O diálogo toma o foco ao abrir; a lista vem depois dele.
    if let Some(first) = first { window.defer(cx, move |window, cx| window.focus(&first, cx)); }
}

/// Leva a leitura nova à pergunta aberta e a fecha quando não há mais o que perguntar; `true`: fechou.
fn follow(chooser: &Entity<Chooser>, gate: &Gate, icons: Vec<IconName>, progress: Option<Progress>, window: &mut Window, cx: &mut App) -> bool {
    if !chooser.update(cx, |chooser, cx| chooser.receive(gate, icons, progress, cx)) { return false; }
    let dialog = chooser.read(cx).dialog;
    if let Some(dialog) = dialog { window.close_dialog_by_id(dialog, cx); }
    true
}

/// A altura do diálogo numa janela de `viewport` e quanto o palco encolhe nela. `0.`: sem lugar para duas linhas da lista, ele some.
fn bands(viewport: f32, rows: usize, error: bool) -> (f32, f32) {
    let list = (rows as f32 * ROW + 8.).max(STEPS + 8.);
    let fixed = TITLE + FOOT + if error { 20. } else { 0. };
    let height = (stage::HEIGHT + fixed + list).min(viewport - 64.).max(fixed);
    let room = height - fixed;
    let squeeze = ((room - list.min(STEPS)) / stage::HEIGHT).clamp(0.72, 1.);
    (height, if room - squeeze * stage::HEIGHT < 2. * ROW { 0. } else { squeeze })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase { Choose, Receive, Linking, Done }

/// O botão grande de cada momento.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Foot { Pick, Link(String), Syncing, Continue }

struct Chooser {
    hangar: WeakEntity<Hangar>,
    /// O deste diálogo: outro pode estar por cima na hora de fechar.
    dialog: Option<DialogId>,
    rows: Vec<GateMachine>,
    machines: Vec<Machine>,
    phase: Phase,
    /// De onde o texto está saindo, e quando a troca começou.
    before: Option<Phase>,
    phase_at: f32,
    main: Option<String>,
    picked: Turn,
    linked: Turn,
    flow: Flow,
    progress: Option<Progress>,
    /// O resultado que a nova tentativa pode trocar: se ela não gravar, ele volta.
    kept: Option<(Flow, Option<Progress>)>,
    error: Option<SaveError>,
    foot: Foot,
    foot_before: Option<Foot>,
    foot_at: f32,
    pressed_at: f32,
    opened: Instant,
    /// Hora parada, das prévias e dos testes.
    frozen: Option<f32>,
    /// O relógio do que se mexe sozinho anda só até `lively`: tela esquecida aberta não gasta quadro.
    ambient: f32,
    frame_at: f32,
    lively: f32,
    focus: HashMap<String, FocusHandle>,
    button: FocusHandle,
    scroll: ScrollHandle,
    release: Option<Task<()>>,
    _active: Subscription,
}

/// Quanto a tela ainda se mexe sozinha depois do último toque, em segundos.
const LIVELY: f32 = 20.;

impl Chooser {
    fn new(hangar: WeakEntity<Hangar>, rows: Vec<GateMachine>, icons: Vec<IconName>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut chooser = Self {
            hangar, dialog: None, rows: Vec::new(), machines: Vec::new(), phase: Phase::Choose, before: None, phase_at: 0.95, main: None,
            picked: Turn::default(), linked: Turn::default(), flow: Flow::default(), progress: None, kept: None, error: None,
            foot: Foot::Pick, foot_before: None, foot_at: 0., pressed_at: -1., opened: Instant::now(), frozen: None,
            ambient: 0., frame_at: 0., lively: LIVELY, focus: HashMap::new(), button: cx.focus_handle().tab_stop(true), scroll: ScrollHandle::new(),
            release: None,
            // Os quadros param com a janela sem foco; na volta é preciso pedir o primeiro.
            _active: cx.observe_window_activation(window, |_, _, cx| cx.notify()),
        };
        chooser.adopt(rows, icons, cx);
        chooser
    }

    fn clock(&self, cx: &App) -> Clock {
        Clock { now: self.frozen.unwrap_or_else(|| self.opened.elapsed().as_secs_f32()), still: self.frozen.is_none() && !chrome::motion_allowed(cx) }
    }

    /// A lista de agora, com o que a pessoa já desmarcou.
    fn adopt(&mut self, rows: Vec<GateMachine>, icons: Vec<IconName>, cx: &mut Context<Self>) {
        self.machines = rows.iter().zip(icons).map(|(row, icon)| Machine {
            server: row.server.clone(), name: row.name.clone(), icon, on: row.choosable(),
            apart: self.machines.iter().find(|machine| machine.server == row.server).map(|machine| machine.apart).unwrap_or_default(),
        }).collect();
        for row in &rows { self.focus.entry(row.server.clone()).or_insert_with(|| cx.focus_handle().tab_stop(true)); }
        self.rows = rows;
    }

    fn first_row(&self) -> Option<FocusHandle> {
        self.rows.iter().find(|row| row.choosable()).and_then(|row| self.focus.get(&row.server)).cloned()
    }

    /// Uma leitura nova. `true`: não há mais o que perguntar.
    fn receive(&mut self, gate: &Gate, icons: Vec<IconName>, progress: Option<Progress>, cx: &mut Context<Self>) -> bool {
        // Gravada (antes disso nenhuma leitura chega aqui) e já sem o que mostrar: a lista caiu para uma máquina.
        if self.phase == Phase::Linking && progress.is_none() { return true; }
        if matches!(self.phase, Phase::Linking | Phase::Done) {
            // Durante o envio cada leitura redesenha: sem movimento, é ela que faz a tela andar.
            if self.phase == Phase::Linking || self.progress != progress { self.progress = progress; cx.notify(); }
            if self.phase == Phase::Done && self.troubled().is_empty() { self.error = None; }
            return false;
        }
        if let Some(progress) = progress {
            // A gravação chegou e só a resposta se perdeu: segue para o andamento. Escolhida noutro aparelho, a pergunta sai.
            let ours = self.error.is_some() && progress.machines.iter().any(|machine| machine.role == MachineRole::Main && self.is_main(&machine.server));
            if ours { self.set_off(cx); self.progress = Some(progress); }
            return !ours;
        }
        if !gate.ask && !gate.machines.iter().any(|machine| machine.status == Status::Reading) { return true; }
        if self.rows == gate.machines { return false; }
        self.adopt(gate.machines.clone(), icons, cx);
        // A escolhida saiu do ar antes de gravar: volta à escolha.
        if self.phase == Phase::Receive && !self.rows.iter().any(|row| self.is_main(&row.server) && row.choosable()) {
            let now = self.clock(cx).now;
            self.picked.set(false, now);
            self.go_to(Phase::Choose, now);
        }
        cx.notify();
        false
    }

    fn is_main(&self, server: &str) -> bool { self.main.as_deref() == Some(server) }

    fn go_to(&mut self, phase: Phase, at: f32) { (self.before, self.phase, self.phase_at) = (Some(self.phase), phase, at); }

    fn touched(&mut self, now: f32, cx: &mut Context<Self>) { self.lively = now + LIVELY; cx.notify(); }

    fn click_row(&mut self, server: &str, cx: &mut Context<Self>) {
        let clock = self.clock(cx);
        let Some(index) = self.rows.iter().position(|row| row.server == server) else { return };
        match self.phase {
            Phase::Choose if self.rows[index].choosable() => {
                self.main = Some(server.to_owned());
                self.machines[index].apart = Turn::default();
                self.picked.set(true, clock.now);
                // A escolha aparece no palco antes de o texto trocar.
                self.go_to(Phase::Receive, clock.now + 0.4);
            }
            Phase::Receive if self.is_main(server) => {
                self.picked.set(false, clock.now);
                self.error = None;
                self.go_to(Phase::Choose, clock.now);
            }
            Phase::Receive if self.rows[index].separable => {
                let apart = &mut self.machines[index].apart;
                apart.set(!apart.on, clock.now);
            }
            _ => return,
        }
        self.touched(clock.now, cx);
    }

    /// Setas andam pela lista, pulando quem não pode ser escolhida.
    fn move_focus(&self, by: isize, window: &mut Window, cx: &mut App) {
        let open: Vec<&FocusHandle> = self.rows.iter().filter(|row| self.row_enabled(row)).filter_map(|row| self.focus.get(&row.server)).collect();
        if open.is_empty() { return; }
        let at = open.iter().position(|focus| focus.is_focused(window));
        let next = at.map_or(0, |at| (at as isize + by).clamp(0, open.len() as isize - 1) as usize);
        window.focus(open[next], cx);
        if let Some(index) = self.rows.iter().position(|row| self.focus.get(&row.server) == Some(open[next])) { self.scroll.scroll_to_item(index); }
    }

    fn row_enabled(&self, row: &GateMachine) -> bool {
        match self.phase {
            Phase::Choose => row.choosable(),
            Phase::Receive => self.is_main(&row.server) || row.separable,
            Phase::Linking | Phase::Done => false,
        }
    }

    fn receivers(&self) -> usize { self.machines.iter().filter(|machine| !self.is_main(&machine.server) && !machine.apart.on).count() }

    fn link(&mut self, cx: &mut Context<Self>) {
        let Some(main) = self.main.clone() else { return };
        self.kept = (self.phase == Phase::Done).then(|| (self.flow.clone(), self.progress.clone()));
        self.set_off(cx);
        let apart = self.machines.iter().filter(|machine| machine.apart.on && !self.is_main(&machine.server)).map(|machine| machine.server.clone()).collect();
        let _ = self.hangar.update(cx, |hangar, cx| hangar.save_main_machine(main, apart, cx));
    }

    /// As máquinas se juntam, e o envio começa na tela.
    fn set_off(&mut self, cx: &mut Context<Self>) {
        let now = self.clock(cx).now;
        // Na nova tentativa as máquinas já estão no lugar.
        self.flow = Flow::starting(if self.linked.on { now - 1. } else { now });
        self.linked.set(true, now);
        (self.error, self.progress, self.pressed_at) = (None, None, now);
        self.go_to(Phase::Linking, now + 0.15);
        self.lively = now + 120.;
        // Sem movimento nada redesenharia a tela na hora de liberar o "Continuar".
        self.release = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs_f32(stage::RELEASE)).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        }));
        cx.notify();
    }

    fn save_failed(&mut self, error: SaveError, cx: &mut Context<Self>) {
        let now = self.clock(cx).now;
        (self.error, self.release) = (Some(error), None);
        // Na nova tentativa a escolha já vale: volta ao resultado dela, e não à pergunta.
        if let Some((flow, progress)) = self.kept.take() {
            (self.flow, self.progress) = (flow, progress);
            self.go_to(Phase::Done, now);
        } else {
            self.linked.set(false, now);
            (self.flow, self.progress) = (Flow::default(), None);
            self.go_to(Phase::Receive, now);
        }
        self.touched(now, cx);
    }

    fn close(&mut self, open: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(dialog) = self.dialog { window.close_dialog_by_id(dialog, cx); }
        let _ = self.hangar.update(cx, |hangar, cx| hangar.main_machine_answered(open, window, cx));
    }

    /// As que terminaram sem receber, com o motivo.
    fn troubled(&self) -> Vec<&rules::MachineProgress> {
        self.progress.iter().flat_map(|progress| &progress.machines)
            .filter(|machine| machine.role == MachineRole::Receives && matches!(machine.state, MachineState::Failed | MachineState::Unlinked)).collect()
    }

    fn texts(&self, phase: Phase, clock: Clock) -> (String, String) {
        let pair = |title: &str, body: &str| (tr_shared(title, &[]), tr_shared(body, &[]));
        match phase {
            Phase::Choose => pair("main_machine_choose_title", "main_machine_choose_body"),
            Phase::Receive => pair("main_machine_receive_title", "main_machine_receive_body"),
            Phase::Linking => pair("main_machine_linking_title", if self.progress.is_some() && self.flow.late(clock) { "main_machine_slow_body" } else { "main_machine_linking_body" }),
            Phase::Done if !self.troubled().is_empty() => pair("main_machine_partial_title", "main_machine_partial_body"),
            Phase::Done => (tr_shared("main_machine_done_title", &[]), self.progress.as_ref().map(rules::done_text).unwrap_or_default()),
        }
    }

    fn title(&self, clock: Clock) -> Stateful<Div> {
        let block = |phase: Phase, shown: f32, from: f32| {
            let (title, body) = self.texts(phase, clock);
            div().absolute().left(px(24.)).right(px(24.)).top(px((1. - shown) * from)).opacity(shown).flex().flex_col().items_center().text_center()
                .child(div().text_size(px(27.)).line_height(px(31.)).font_weight(FontWeight::SEMIBOLD).child(title))
                .child(div().mt(px(8.)).max_w(px(530.)).text_size(px(15.)).line_height(px(21.)).text_color(theme::muted()).whitespace_normal().child(body))
        };
        let leaving = 1. - clock.run(self.phase_at, SHOW.lasting(200));
        let (title, body) = self.texts(self.phase, clock);
        // A etapa é anunciada a cada troca.
        div().id("main-machine-step").role(Role::Status).aria_label(format!("{title}. {body}")).relative().h(px(TITLE)).flex_shrink_0()
            .children(self.before.filter(|_| leaving > 0.01).map(|before| block(before, leaving, -8.)))
            .child(block(self.phase, clock.run(self.phase_at + 0.15, SHOW), 8.))
    }

    fn machine_row(&self, index: usize, clock: Clock, cx: &mut Context<Self>) -> AnyElement {
        let (row, machine) = (&self.rows[index], &self.machines[index]);
        let is_main = self.is_main(&row.server);
        let receiving = self.picked.value(clock, 450, SHOW.lasting(300));
        let apart = machine.apart.value(clock, 0, SHOW.lasting(200));
        let shown = clock.run(1.25 + index as f32 * 0.06, RISE);
        let enabled = self.row_enabled(row);
        let base = if row.choosable() { 1. } else { 0.5 + 0.5 * receiving };
        let marked = if is_main { self.picked.value(clock, 30, SHOW.lasting(180)) } else { 0. };
        // A segunda frase entra quando a primeira já saiu.
        let swap = if is_main { receiving } else { apart };
        let (first, second) = ((1. - 2. * swap).clamp(0., 1.), (2. * swap - 1.).clamp(0., 1.));
        let other = tr_shared(if is_main { "main_machine_change_click" } else { "main_machine_apart" }, &[]);
        let spoken = if swap > 0.5 { &other } else { &row.text };
        let (radio, check) = ((1. - 2. * receiving).clamp(0., 1.), (2. * receiving - 1.).clamp(0., 1.));
        let dot = if is_main { self.picked.value(clock, 50, SHOW.lasting(150)) } else { 0. };
        let dot_side = 21. * (0.6 + 0.4 * self.picked.spring(clock, 0.05, 0.45));
        let checked = 1. - apart;
        let slot = div().relative().size(px(22.)).flex_shrink_0()
            .when(radio > 0.01, |el| el.child(div().absolute().right_0().top_0().size(px(21.)).rounded_full().border_2().border_color(theme::faint()).opacity(radio)
                .flex().items_center().justify_center()
                .when(dot > 0.01, |el| el.child(div().absolute().left(px((17. - dot_side) / 2.)).top(px((17. - dot_side) / 2.)).size(px(dot_side)).rounded_full().bg(theme::accent()).opacity(dot)
                    .flex().items_center().justify_center().child(chrome::small_icon(IconName::Check, 13., theme::on_accent()))))))
            .when(check > 0.01 && is_main, |el| el.child(pill(tr_shared("main_machine_badge", &[]), theme::accent_text(), theme::accent().opacity(0.18))
                .absolute().right_0().top_0().opacity(check)))
            .when(check > 0.01 && !is_main, |el| el.child(div().absolute().right_0().top_0().size(px(22.)).rounded(px(7.)).border_2().border_color(theme::faint()).opacity(check)
                .when(checked > 0.01, |el| el.child(div().absolute().left(px(-2.)).top(px(-2.)).size(px(22.)).rounded(px(7.)).bg(theme::accent()).opacity(checked)
                    .flex().items_center().justify_center().child(chrome::small_icon(IconName::Check, 10. + 4. * checked, theme::on_accent()))))));
        let checking = self.phase == Phase::Receive && !is_main;
        let on = if checking { !machine.apart.on } else { is_main && self.picked.on };
        let (server, toggled) = (row.server.clone(), if on { Toggled::True } else { Toggled::False });
        div().id(SharedString::from(format!("main-machine-row-{}", row.server))).debug_selector(|| format!("main-machine-row-{}", row.server))
            .role(if checking { Role::CheckBox } else { Role::RadioButton }).aria_toggled(toggled).aria_label(format!("{}. {spoken}", row.name))
            .when_some(self.focus.get(&row.server), |el, focus| el.track_focus(focus))
            .relative().top(px((1. - shown) * 12.)).opacity(shown * base * (1. - 0.4 * apart))
            .mb(px(8.)).min_h(px(58.)).px(px(15.)).py(px(8.)).flex_shrink_0().rounded(px(14.)).border_1().border_color(theme::border()).bg(theme::text().opacity(0.035))
            .flex().items_center().gap(px(13.))
            .when(enabled, |el| el.cursor_pointer().hover(|el| el.bg(theme::hover())).on_click(cx.listener(move |this, _, _, cx| this.click_row(&server, cx))))
            .focus_visible(|el| el.border_color(theme::accent_focus()))
            .when(marked > 0.01, |el| el.child(div().absolute().left(px(-1.)).top(px(-1.)).right(px(-1.)).bottom(px(-1.)).rounded(px(14.)).opacity(marked)
                .border(px(1.5)).border_color(theme::accent()).bg(theme::accent().opacity(0.15))))
            .child(chrome::small_icon(machine.icon, 21., theme::body_text()))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().truncate().text_size(px(15.)).line_height(px(20.)).font_weight(FontWeight::SEMIBOLD).child(row.name.clone()))
                .child(div().relative().min_h(px(19.)).text_size(px(13.)).line_height(px(19.)).text_color(theme::muted())
                    .child(div().whitespace_normal().opacity(first).child(row.text.clone()))
                    .when(second > 0.01, |el| el.child(div().absolute().left_0().top_0().whitespace_nowrap().opacity(second).child(other.clone())))))
            .child(slot)
            .into_any_element()
    }

    fn machine_list(&self, clock: Clock, shown: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let choosing = self.phase == Phase::Choose;
        div().id("main-machine-list").role(if choosing { Role::RadioGroup } else { Role::Group })
            .aria_label(tr_shared(if choosing { "main_machine_choose_title" } else { "main_machine_receive_title" }, &[]))
            .absolute().inset_0().px(px(26.)).opacity(shown).overflow_y_scroll().track_scroll(&self.scroll).flex().flex_col()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let by = match event.keystroke.key.as_str() { "up" => -1, "down" => 1, _ => return };
                this.move_focus(by, window, cx);
                cx.stop_propagation();
            }))
            .children((0..self.rows.len()).map(|index| self.machine_row(index, clock, cx)).collect::<Vec<_>>())
    }

    fn step_list(&self, clock: Clock, shown: f32) -> Stateful<Div> {
        let texts = ["settings", "keys", "rules"].map(|step| (tr_shared(&format!("main_machine_step_{step}"), &[]), tr_shared(&format!("main_machine_step_{step}_hint"), &[])));
        div().id("main-machine-steps").role(Role::List).absolute().inset_0().pt(px(10.)).px(px(26.)).opacity(shown).overflow_y_scroll().flex().flex_col()
            .children(texts.into_iter().enumerate().map(|(index, (title, hint))| {
                let step = self.flow.steps[index];
                let enter = self.linked.value(clock, 400 + 70 * index as u64, RISE);
                let (now, done) = (clock.since(step.start, SHOW.lasting(200)), clock.since(step.end, SHOW.lasting(300)));
                let grown = step.end.map_or(0., |end| clock.spring(end, 0.5));
                let (icon, ink, fill, end_text) = if step.failed { (IconName::TriangleAlert, theme::warning_text(), theme::warning().opacity(0.16), "main_machine_step_failed") }
                    else { (IconName::Check, theme::success_text(), theme::success().opacity(0.16), "main_machine_sent") };
                let kind = stage::STEP_ICONS[index];
                let face = |shown: f32| div().absolute().left(px(-1.)).top(px(-1.)).size(px(44.)).rounded(px(13.)).opacity(shown).flex().items_center().justify_center();
                let line = |text: String, shown: f32, color: Hsla| div().absolute().left_0().top_0().whitespace_nowrap().opacity(shown).text_color(color).child(text);
                let said = tr_shared(if step.end.is_some() { end_text } else if step.start.is_some() { "main_machine_sending" } else { "main_machine_waiting" }, &[]);
                div().id(("main-machine-step", index)).role(Role::ListItem).aria_label(format!("{title}. {said}")).relative().top(px((1. - enter) * 14.)).opacity(enter)
                    .h(px(72.)).flex_shrink_0().pl(px(8.)).flex().gap(px(16.))
                    .child(div().relative().size(px(44.)).flex_shrink_0().rounded(px(13.)).border_1().border_color(theme::glass_border()).bg(theme::elevated())
                        .flex().items_center().justify_center().child(chrome::small_icon(kind, 20., theme::faint()))
                        .when(now * (1. - done) > 0.01, |el| el.child(face(now * (1. - done)).bg(theme::text()).shadow(vec![stage::halo(theme::text().opacity(0.08), 0., 6., 0.)])
                            .child(chrome::small_icon(kind, 20., theme::raised()))))
                        .when(done > 0.01, |el| el.child(face(done).bg(theme::elevated()))
                            .child(face(done).bg(fill).border_1().border_color(ink.opacity(0.4)).child(chrome::small_icon(icon, 21. * (0.9 + 0.1 * grown), ink)))))
                    .when(index < 2, |el| el.child(div().absolute().left(px(29.)).top(px(49.)).w(px(2.)).h(px(18.)).bg(theme::border_strong())
                        .child(div().w_full().h(px(18. * clock.since(step.end.map(|end| end + 0.05), SHOW.lasting(250)))).bg(ink))))
                    .child(div().flex_1().min_w_0().flex().flex_col()
                        .child(div().truncate().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(title))
                        .child(div().relative().h(px(20.)).text_size(px(14.))
                            .child(line(hint, 1. - now, theme::muted()))
                            .child(line(tr_shared("main_machine_sending", &[]), now * (1. - done), theme::muted()))
                            .child(line(tr_shared(end_text, &[]), done, ink))))
            }))
    }

    /// No lugar das três etapas, quem não recebeu e por quê.
    fn trouble_list(&self, shown: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        div().id("main-machine-trouble").role(Role::List).absolute().inset_0().px(px(26.)).opacity(shown).overflow_y_scroll().flex().flex_col()
            .children(self.troubled().into_iter().map(|machine| {
                let unlinked = machine.state == MachineState::Unlinked;
                let icon = self.machines.iter().find(|known| known.server == machine.server).map_or(IconName::Laptop, |known| known.icon);
                let head = if unlinked { format!("{} · {}", machine.name, tr_shared("main_machine_unlinked", &[])) } else { machine.name.clone() };
                let server = machine.server.clone();
                div().id(SharedString::from(format!("main-machine-trouble-{}", machine.server))).role(Role::ListItem).aria_label(format!("{head}. {}", machine.reason))
                    .mb(px(8.)).min_h(px(58.)).px(px(15.)).py(px(10.)).flex_shrink_0().rounded(px(14.)).border_1().border_color(theme::border()).bg(theme::text().opacity(0.035))
                    .flex().items_center().gap(px(13.))
                    .child(chrome::small_icon(icon, 21., theme::body_text()))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                        .child(div().truncate().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(head))
                        .child(div().text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(machine.reason.clone())))
                    .when(unlinked, |el| el.child(Button::new(SharedString::from(format!("main-machine-open-{server}"))).outline().small()
                        .label(tr_shared("main_machine_open_machines", &[]))
                        .on_click(cx.listener(move |this, _, window, cx| this.close(Some(server.clone()), window, cx)))))
                    .when(!unlinked, |el| el.child(chrome::small_icon(IconName::TriangleAlert, 18., theme::warning_text())))
            }).collect::<Vec<_>>())
    }

    fn current_foot(&self, clock: Clock) -> Foot {
        match self.phase {
            Phase::Choose => Foot::Pick,
            Phase::Receive if self.error.is_some() => Foot::Link(tr_shared("main_machine_retry", &[])),
            Phase::Receive => {
                let name = self.machines.iter().find(|machine| self.is_main(&machine.server)).map(|machine| machine.name.as_str()).unwrap_or_default();
                Foot::Link(rules::link_text(name, self.receivers()))
            }
            // Antes de a principal gravar, seguir fecharia a pergunta sem escolha; a gravação tem prazo e acaba em `save_failed`.
            Phase::Linking if self.progress.is_none() || !self.flow.released(clock) => Foot::Syncing,
            Phase::Linking | Phase::Done => Foot::Continue,
        }
    }

    fn press_foot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.foot {
            Foot::Link(_) => self.link(cx),
            Foot::Continue => self.close(None, window, cx),
            Foot::Pick | Foot::Syncing => {}
        }
    }

    fn footer(&self, clock: Clock, cx: &mut Context<Self>) -> Div {
        let shown = clock.run(self.foot_at, SHOW.lasting(200));
        let enabled = matches!(self.foot, Foot::Link(_) | Foot::Continue);
        let press = clock.bump(self.pressed_at - 0.06, 0.24);
        let button = div().id("main-machine-go").debug_selector(|| "main-machine-go".into()).role(Role::Button).aria_label(foot_label(&self.foot)).track_focus(&self.button)
            .relative().flex_1().h(px(50. - 2. * press)).mx(px(8. * press)).rounded(px(14.))
            .focus_visible(|el| el.shadow(vec![stage::halo(theme::accent_focus(), 0., 2., 0.)]))
            .children(self.foot_before.as_ref().filter(|_| shown < 0.99).map(foot_face))
            .child(foot_face(&self.foot).opacity(shown))
            .when(enabled, |el| el.cursor_pointer().on_click(cx.listener(|this, _, window, cx| this.press_foot(window, cx))));
        // Ao lado do principal: repetir para quem não recebeu ou, se nada gravou, seguir e responder na próxima abertura.
        let second = match self.phase {
            Phase::Done if !self.troubled().is_empty() => Some(("main-machine-retry", "main_machine_retry")),
            Phase::Receive if self.error.is_some() => Some(("main-machine-skip", "main_machine_continue")),
            _ => None,
        };
        let again = self.phase == Phase::Done;
        let note = |id: &'static str, text: String, color: Hsla| div().id(id).text_size(px(13.)).text_color(color).whitespace_normal().child(text);
        div().flex_shrink_0().px(px(26.)).pb(px(22.)).flex().flex_col().text_center().opacity(clock.run(1.5, SHOW))
            .child(div().h(px(50.)).flex().items_center().gap(px(10.))
                .when_some(second, |el, (id, text)| el.child(div().id(id).debug_selector(move || id.into()).role(Role::Button).aria_label(tr_shared(text, &[]))
                    .focusable().tab_stop(true).flex_1().h(px(50.)).rounded(px(14.)).border_1().border_color(theme::border_strong()).flex().items_center().justify_center()
                    .text_size(px(16.)).font_weight(FontWeight::MEDIUM).cursor_pointer().hover(|el| el.bg(theme::hover())).focus_visible(|el| el.border_color(theme::accent_focus()))
                    .child(tr_shared(text, &[])).on_click(cx.listener(move |this, _, window, cx| if again { this.link(cx) } else { this.close(None, window, cx) }))))
                .child(button))
            .map(|el| match &self.error {
                Some(error) => el.child(div().mt(px(12.)).flex().flex_col().gap(px(2.))
                    .child(note("main-machine-save-error", error.text.clone(), theme::danger_text()).debug_selector(|| "main-machine-save-error".into()).role(Role::Alert))
                    .when(!error.reason.is_empty(), |el| el.child(note("main-machine-save-reason", error.reason.clone(), theme::muted())))),
                None => el.child(note("main-machine-hint", tr_shared("main_machine_later_hint", &[]), theme::faint()).mt(px(12.))),
            })
    }
}

fn pill(text: String, ink: Hsla, fill: Hsla) -> Div {
    div().flex_shrink_0().px(px(9.)).py(px(2.)).rounded_full().bg(fill).text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(ink).whitespace_nowrap().child(text)
}

fn foot_label(foot: &Foot) -> String {
    match foot {
        Foot::Pick => tr_shared("main_machine_pick", &[]),
        Foot::Link(text) => text.clone(),
        Foot::Syncing => tr_shared("main_machine_syncing", &[]),
        Foot::Continue => tr_shared("main_machine_continue", &[]),
    }
}

fn foot_face(foot: &Foot) -> Div {
    let face = div().absolute().inset_0().rounded(px(14.)).flex().items_center().justify_center().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(foot_label(foot));
    match foot {
        Foot::Pick => face.bg(theme::text().opacity(0.07)).text_color(theme::faint()),
        Foot::Link(_) => face.bg(stage::accent_fill()).text_color(theme::on_accent()),
        Foot::Syncing => face.bg(theme::accent_dim()).text_color(theme::accent_text()),
        Foot::Continue => face.bg(theme::text()).text_color(theme::raised()),
    }
}

impl Render for Chooser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let clock = self.clock(cx);
        if self.phase == Phase::Linking && let Some(progress) = &self.progress {
            self.flow.feed(progress, clock);
            if let Some(end) = self.flow.end {
                self.go_to(Phase::Done, end);
                // O último selo e a marca terminam antes disso; depois a tela fica parada.
                self.lively = end + 2.5;
            }
        }
        let foot = self.current_foot(clock);
        if std::mem::discriminant(&foot) == std::mem::discriminant(&self.foot) { self.foot = foot; } else {
            self.foot_before = Some(std::mem::replace(&mut self.foot, foot));
            self.foot_at = clock.now;
        }
        if self.frozen.is_none() && !clock.still && clock.now < self.lively {
            self.ambient += (clock.now - self.frame_at).clamp(0., 0.1);
            window.request_animation_frame();
        }
        self.frame_at = clock.now;

        let viewport = window.viewport_size();
        let width = (WIDTH - 2.).min(f32::from(viewport.width) - 50.);
        // Em janela baixa quem encolhe é o palco e a lista rola; o botão está sempre à vista.
        let (height, squeeze) = bands(f32::from(viewport.height), self.rows.len(), self.error.is_some());
        let glow = clock.run(0.35, SHOW.lasting(900)) * if clock.still { 1. } else { 0.8 + 0.2 * (self.ambient * 1.7).sin() };
        let accent = theme::accent();
        let light = |top: f32, height: f32, from: f32, to: f32| div().absolute().left_0().right_0().top(px(top * squeeze)).h(px(height * squeeze)).opacity(glow)
            .bg(linear_gradient(180., linear_color_stop(accent.opacity(from), 0.), linear_color_stop(accent.opacity(to), 1.)));
        let scene = Scene { width, squeeze, clock, ambient: self.ambient, machines: &self.machines, main: self.main.as_deref(), picked: self.picked,
            linked: self.linked, flow: &self.flow, progress: self.progress.as_ref() };
        // Sem ninguém para receber não há etapas: a lista fica como a pessoa deixou.
        let steps = if self.receivers() > 0 { self.linked.value(clock, 150, SHOW.lasting(220)) } else { 0. };
        let trouble = if self.phase == Phase::Done && !self.troubled().is_empty() { clock.since(self.flow.end, SHOW) } else { 0. };
        div().id("main-machine").debug_selector(|| "main-machine".into()).relative().w_full().h(px(height)).flex().flex_col().text_color(theme::text())
            .child(light(0., 144., 0.10, 0.24).rounded_t(px(RADIUS - 1.)))
            .child(light(144., 236., 0.24, 0.))
            .map(|el| if squeeze > 0. { el.child(div().flex_shrink_0().flex().justify_center().child(stage::stage(&scene))) } else { el.child(div().flex_shrink_0().h(px(22.))) })
            .child(self.title(clock))
            .child(div().relative().flex_1().min_h_0()
                .when(steps < 0.99, |el| el.child(self.machine_list(clock, 1. - steps, cx)))
                .when(steps > 0.01 && trouble < 0.99, |el| el.child(self.step_list(clock, steps * (1. - trouble))))
                .when(trouble > 0.01, |el| el.child(self.trouble_list(trouble, cx))))
            .child(self.footer(clock, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;
    use ::gpui::{KeyUpEvent, Keystroke, Modifiers, TestAppContext, VisualTestContext, size};

    struct Host;
    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { div().size_full() }
    }

    pub(super) fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| { let _ = window.draw(cx); });
    }

    pub(super) fn window(cx: &mut TestAppContext) -> &mut VisualTestContext {
        cx.update(|cx| { gpui_kit::init(cx); cx.set_reduce_motion(true); });
        let (_, cx) = cx.add_window_view(|window, cx| { let view = cx.new(|_| Host); gpui_kit::component::Root::new(view, window, cx) });
        cx.simulate_resize(size(px(1280.), px(960.)));
        cx
    }

    /// O diálogo no estado pedido, com o movimento reduzido.
    fn open(state: &'static str, cx: &mut VisualTestContext) -> Entity<Chooser> {
        let view = cx.update(|window, cx| {
            let view = preview::posed(state, window, cx);
            view.update(cx, |chooser, _| chooser.frozen = None);
            show_dialog(view.clone(), window, cx);
            view
        });
        draw(cx);
        draw(cx);
        view
    }

    pub(super) fn click(id: &'static str, cx: &mut VisualTestContext) {
        let at = cx.debug_bounds(id).unwrap_or_else(|| panic!("{id} fora da tela")).center();
        cx.simulate_click(at, Modifiers::default());
        draw(cx);
    }

    fn foot(view: &Entity<Chooser>, cx: &mut VisualTestContext) -> Foot { view.read_with(cx, |chooser, _| chooser.foot.clone()) }

    #[::gpui::test]
    fn picking_the_main_checks_the_others_and_the_button_counts_them(cx: &mut TestAppContext) {
        let cx = window(cx);
        let view = open("choose", cx);
        assert_eq!(foot(&view, cx), Foot::Pick);
        click("main-machine-row-office", cx);
        assert_eq!(foot(&view, cx), Foot::Pick, "a desligada não pode ser a principal");
        click("main-machine-row-notebook", cx);
        assert_eq!(foot(&view, cx), Foot::Link(rules::link_text("Notebook", 3)));
        click("main-machine-row-office", cx);
        assert_eq!(foot(&view, cx), Foot::Link(rules::link_text("Notebook", 2)));
        click("main-machine-row-pc", cx);
        click("main-machine-row-vps", cx);
        assert_eq!(foot(&view, cx), Foot::Link(rules::link_text("Notebook", 0)));
        click("main-machine-row-notebook", cx);
        assert_eq!(foot(&view, cx), Foot::Pick, "tocar na principal volta à escolha");
    }

    #[::gpui::test]
    fn the_question_can_not_be_dismissed_and_the_keyboard_starts_in_the_list(cx: &mut TestAppContext) {
        let cx = window(cx);
        let view = open("choose", cx);
        cx.simulate_keystrokes("escape");
        // Abaixo da barra de título: nela o kit nunca fecha.
        cx.simulate_click(point(px(40.), px(480.)), Modifiers::default());
        draw(cx);
        assert!(cx.debug_bounds("main-machine").is_some(), "Esc e clique fora não fecham");
        cx.simulate_keystrokes("down");
        // O clique de teclado sai ao soltar a tecla.
        cx.simulate_keystrokes("enter");
        cx.simulate_event(KeyUpEvent { keystroke: Keystroke::parse("enter").unwrap() });
        draw(cx);
        assert!(cx.debug_bounds("main-machine").is_some(), "o Enter escolhe, não confirma o diálogo");
        assert_eq!(view.read_with(cx, |chooser, _| chooser.main.clone()).as_deref(), Some("pc"));
    }

    #[::gpui::test]
    fn a_choice_that_was_not_saved_comes_back_with_the_reason_and_a_retry(cx: &mut TestAppContext) {
        let cx = window(cx);
        let view = open("selected", cx);
        click("main-machine-go", cx);
        assert_eq!(view.read_with(cx, |chooser, _| chooser.phase), Phase::Linking);
        assert_eq!(foot(&view, cx), Foot::Syncing);
        view.update(cx, |chooser, cx| chooser.save_failed(save_error(Vec::new(), "Notebook".into()), cx));
        draw(cx);
        assert!(cx.debug_bounds("main-machine-save-error").is_some());
        assert_eq!(foot(&view, cx), Foot::Link(tr_shared("main_machine_retry", &[])));
        click("main-machine-go", cx);
        assert_eq!(view.read_with(cx, |chooser, _| chooser.phase), Phase::Linking, "tentar de novo grava outra vez");
    }

    fn gate(servers: &[ServerEntry], reads: &Reads) -> Gate { rules::gate(servers, reads, None) }

    /// Uma leitura chegando com o diálogo aberto; `true`: ele fechou.
    fn hear(view: &Entity<Chooser>, servers: &[ServerEntry], reads: &Reads, cx: &mut VisualTestContext) -> bool {
        let (gate, progress) = (gate(servers, reads), Some(rules::progress(servers, reads, None, &[])).filter(|progress| progress.choice.is_some()));
        let icons = vec![IconName::Laptop; gate.machines.len()];
        let closed = cx.update(|window, cx| follow(view, &gate, icons, progress, window, cx));
        draw(cx);
        closed
    }

    pub(super) fn shown(id: &'static str, cx: &mut VisualTestContext) -> bool { cx.debug_bounds(id).is_some() }

    fn phase(view: &Entity<Chooser>, cx: &mut VisualTestContext) -> Phase { view.read_with(cx, |chooser, _| chooser.phase) }

    fn refuse(view: &Entity<Chooser>, cx: &mut VisualTestContext) {
        view.update(cx, |chooser, cx| chooser.save_failed(save_error(Vec::new(), "Notebook".into()), cx));
        draw(cx);
    }

    fn all_off() -> Reads { preview::servers().into_iter().map(|entry| (entry.id, rules::Read::Offline)).collect() }

    #[::gpui::test]
    fn after_a_failed_save_the_person_can_go_on(cx: &mut TestAppContext) {
        let cx = window(cx);
        let view = open("selected", cx);
        assert!(!shown("main-machine-skip", cx), "antes de tentar, a pergunta é obrigatória");
        click("main-machine-go", cx);
        refuse(&view, cx);
        click("main-machine-skip", cx);
        assert!(!shown("main-machine", cx));
    }

    #[::gpui::test]
    fn the_question_leaves_when_nobody_can_be_chosen(cx: &mut TestAppContext) {
        let cx = window(cx);
        let servers = preview::servers();
        let view = open("selected", cx);
        assert!(!hear(&view, &servers, &preview::unchosen(), cx));
        assert!(hear(&view, &servers, &all_off(), cx) && !shown("main-machine", cx), "todas fora do ar");
        let view = open("choose", cx);
        assert!(hear(&view, &servers[..1], &preview::unchosen(), cx) && !shown("main-machine", cx), "sobrou uma máquina só");
    }

    #[::gpui::test]
    fn a_retry_that_fails_keeps_who_missed_it_on_the_screen(cx: &mut TestAppContext) {
        let cx = window(cx);
        let servers = preview::servers();
        let view = open("selected", cx);
        click("main-machine-go", cx);
        assert!(!hear(&view, &servers, &preview::troubled(), cx));
        click("main-machine-retry", cx);
        assert_eq!(phase(&view, cx), Phase::Linking);
        refuse(&view, cx);
        assert!(!hear(&view, &servers, &preview::troubled(), cx), "a leitura seguinte não fecha o resultado");
        assert_eq!((phase(&view, cx), view.read_with(cx, |chooser, _| chooser.troubled().len())), (Phase::Done, 2));
        assert!(shown("main-machine-save-error", cx) && shown("main-machine-retry", cx));
        hear(&view, &servers, &preview::sent(["done"; 3]), cx);
        assert!(!shown("main-machine-save-error", cx), "todas receberam: o erro não vale mais");
    }

    #[::gpui::test]
    fn a_save_whose_answer_was_lost_goes_on_to_the_sending(cx: &mut TestAppContext) {
        let cx = window(cx);
        let view = open("selected", cx);
        click("main-machine-go", cx);
        refuse(&view, cx);
        assert_eq!(phase(&view, cx), Phase::Receive);
        assert!(!hear(&view, &preview::servers(), &preview::sent(["done", "sending", "waiting"]), cx));
        assert_eq!(phase(&view, cx), Phase::Linking);
        assert!(!shown("main-machine-save-error", cx));
    }

    #[::gpui::test]
    fn a_slow_link_offers_to_go_on_only_after_the_choice_was_saved(cx: &mut TestAppContext) {
        let cx = window(cx);
        let servers = preview::servers();
        let view = open("selected", cx);
        click("main-machine-go", cx);
        view.update(cx, |chooser, cx| { chooser.frozen = Some(stage::RELEASE * 2.); cx.notify(); });
        draw(cx);
        let body = |cx: &mut VisualTestContext| view.read_with(cx, |chooser, cx| chooser.texts(Phase::Linking, chooser.clock(cx)).1);
        assert_eq!((foot(&view, cx), body(cx)), (Foot::Syncing, tr_shared("main_machine_linking_body", &[])));
        assert!(!hear(&view, &servers, &preview::sent(["done", "sending", "waiting"]), cx));
        assert_eq!((foot(&view, cx), body(cx)), (Foot::Continue, tr_shared("main_machine_slow_body", &[])));
        assert!(hear(&view, &servers[..1], &Reads::new(), cx), "sobrou uma máquina só: não há o que acompanhar");
    }

    #[test]
    fn one_machine_alone_shows_nothing_of_the_choice() {
        let servers = preview::servers();
        let mut state = MainMachine { reads: preview::sent(["done"; 3]), ..Default::default() };
        state.derive(&servers);
        assert!(state.progress.is_some());
        state.reads.clear();
        assert!(state.derive(&servers[..1]));
        assert!(state.progress.is_none() && state.remembered.is_some());
    }

    #[::gpui::test]
    fn a_low_window_still_shows_two_machines(cx: &mut TestAppContext) {
        let cx = window(cx);
        cx.simulate_resize(size(px(1280.), px(500.)));
        open("choose", cx);
        let (row, button) = (cx.debug_bounds("main-machine-row-pc").unwrap(), cx.debug_bounds("main-machine-go").unwrap());
        assert!(row.bottom() <= button.top(), "{row:?} {button:?}");
        assert_eq!(bands(960., 4, false).1, 1., "na janela alta o palco fica inteiro");
    }

    #[::gpui::test]
    fn the_news_wait_for_the_question(cx: &mut TestAppContext) {
        let cx = window(cx);
        let view = open("choose", cx);
        let news = |cx: &mut VisualTestContext| {
            let items = vec![serde_json::from_value(json!({"id": "a", "title": "t", "kind": "new"})).unwrap()];
            TestAppContext::update(cx, |cx| crate::update::confirm::show_news(items, cx))
        };
        assert!(!news(cx), "o modal não abre por cima da pergunta");
        assert!(hear(&view, &preview::servers(), &preview::sent(["done"; 3]), cx));
        assert!(news(cx));
    }

    #[test]
    fn the_other_questions_come_after_the_main_machine() {
        let servers = preview::servers();
        let (asking, chosen) = (gate(&servers, &preview::unchosen()), gate(&servers, &preview::sent(["done"; 3])));
        let mut state = MainMachine { consents: true, ..Default::default() };
        assert_eq!((state.next(&gate(&servers, &all_off()), false), state.blocked), (Act::Wait, true), "volta quando alguma ligar");
        assert_eq!((state.next(&asking, true), state.blocked), (Act::Wait, true), "outro diálogo aberto: tenta de novo");
        assert_eq!((state.next(&asking, false), state.blocked, state.consents), (Act::Ask, false, true));
        state.reads = preview::sent(["done"; 3]);
        state.derive(&servers);
        assert_eq!(state.next(&chosen, false), Act::Consents);
        assert_eq!(state.next(&chosen, false), Act::Wait, "uma vez só");

        let mut skipped = MainMachine { consents: true, postponed: true, ..Default::default() };
        assert_eq!((skipped.next(&asking, false), skipped.blocked), (Act::Consents, false), "quem seguiu sem gravar só é perguntado na próxima abertura");
        let mut alone = MainMachine { consents: true, ..Default::default() };
        assert_eq!(alone.next(&gate(&servers[..1], &Reads::new()), false), Act::Consents, "uma máquina só não espera a rede");
    }

    #[test]
    fn a_machine_that_comes_or_goes_is_noticed() {
        let mut servers = preview::servers();
        let second = servers.split_off(1);
        let mut state = MainMachine::default();
        assert!(state.moved(&servers) && !state.moved(&servers));
        servers.push(second[0].clone());
        assert!(state.moved(&servers), "a segunda máquina");
        servers[1].label = "Outro nome".into();
        servers.push(ServerEntry { invite: true, ..second[1].clone() });
        assert!(!state.moved(&servers), "nome e convite não mudam quem se liga");
        servers[1].disabled = true;
        assert!(state.moved(&servers));
    }

    #[::gpui::test]
    fn it_ends_only_when_the_machines_confirm_and_says_who_missed_it(cx: &mut TestAppContext) {
        let cx = window(cx);
        let view = open("selected", cx);
        click("main-machine-go", cx);
        let servers = preview::servers();
        assert!(!hear(&view, &servers, &preview::sent(["done", "sending", "waiting"]), cx));
        assert_eq!(view.read_with(cx, |chooser, _| (chooser.phase, chooser.flow.steps[1].end)), (Phase::Linking, None));
        assert!(!hear(&view, &servers, &preview::troubled(), cx));
        assert_eq!(view.read_with(cx, |chooser, _| chooser.phase), Phase::Done);
        assert_eq!(view.read_with(cx, |chooser, _| chooser.troubled().len()), 2);
        assert!(cx.debug_bounds("main-machine-retry").is_some());
        click("main-machine-go", cx);
        assert!(cx.debug_bounds("main-machine").is_none(), "Continuar fecha");
    }

    #[::gpui::test]
    fn a_choice_made_elsewhere_closes_the_question_and_not_what_is_above_it(cx: &mut TestAppContext) {
        let cx = window(cx);
        let view = open("choose", cx);
        cx.update(|window, cx| window.open_dialog(cx, |dialog, _, _| dialog.child(div().size(px(20.)).debug_selector(|| "above".into()))));
        draw(cx);
        assert!(shown("above", cx) && shown("main-machine", cx));
        assert!(hear(&view, &preview::servers(), &preview::sent(["done"; 3]), cx));
        assert!(!shown("main-machine", cx) && shown("above", cx));
    }

    #[test]
    fn the_last_choice_survives_the_restart() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("hangar/main-machine.json");
        assert_eq!(load_choice(&path), None);
        let choice = Choice { main: "casa".into(), apart: vec!["vps".into()], stamp: 11, origin: "casa".into() };
        save_choice(&path, &choice).unwrap();
        assert_eq!(load_choice(&path), Some(choice.clone()));
        std::fs::write(&path, "{").unwrap();
        assert_eq!(load_choice(&path), None, "arquivo estragado não derruba a abertura");

        // Com a principal desligada, a escolha guardada segura a pergunta.
        let servers = preview::servers();
        let mut reads = preview::unchosen();
        reads.insert("notebook".into(), rules::Read::Offline);
        let kept = Choice { main: "notebook".into(), ..choice };
        assert!(rules::gate(&servers, &reads, None).ask);
        let mut state = MainMachine { reads, remembered: Some(kept), ..Default::default() };
        state.derive(&servers);
        assert!(state.progress.is_some() && !rules::gate(&servers, &state.reads, state.remembered.as_ref()).ask);
    }
}
