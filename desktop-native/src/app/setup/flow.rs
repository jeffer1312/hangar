//! As escolhas da etapa 1, o estado de cada etapa da lateral (feito, fazendo, precisa de você, pendente) e as quatro fases
//! da instalação, derivados das marcas. Nada aqui toca disco nem rede.
use super::super::connect::{Shown, LINK_STEPS};
use super::marks::{End, ItemRow, Progress, State, Step};
use super::run::Access;
use hangar_api::status::ConnectStep;
use super::system::AGENTS;
use std::time::Duration;

/// As três perguntas da etapa "Suas escolhas".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Question { Agents, Access, Summary }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Screen { Choices(Question), Install, Account, Folders, Outside, Phone, Done }

impl Screen {
    /// A etapa da lateral: as três perguntas contam como uma só, representada pela primeira.
    pub(crate) fn step(self) -> Screen { match self { Screen::Choices(_) => Screen::Choices(Question::Agents), other => other } }
}

const STEPS: [Screen; 7] = [Screen::Choices(Question::Agents), Screen::Install, Screen::Account, Screen::Folders, Screen::Outside, Screen::Phone,
    Screen::Done];
const STEPS_HOME: [Screen; 6] = [Screen::Choices(Question::Agents), Screen::Install, Screen::Account, Screen::Folders, Screen::Phone, Screen::Done];
const SCREENS: [Screen; 9] = [Screen::Choices(Question::Agents), Screen::Choices(Question::Access), Screen::Choices(Question::Summary),
    Screen::Install, Screen::Account, Screen::Folders, Screen::Outside, Screen::Phone, Screen::Done];
const SCREENS_HOME: [Screen; 8] = [Screen::Choices(Question::Agents), Screen::Choices(Question::Access), Screen::Choices(Question::Summary),
    Screen::Install, Screen::Account, Screen::Folders, Screen::Phone, Screen::Done];

/// As etapas da lateral. A de acesso de fora só aparece com o Connect ou a Tailscale; só no Wi-Fi de casa ela some.
pub(crate) fn steps(access: Access) -> &'static [Screen] { if access == Access::Home { &STEPS_HOME } else { &STEPS } }

/// O caminho de Voltar e Continuar: cada pergunta é uma tela, as outras etapas são uma tela cada.
pub(crate) fn screens(access: Access) -> &'static [Screen] { if access == Access::Home { &SCREENS_HOME } else { &SCREENS } }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status { Pending, Doing, NeedsYou, Done }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PhoneOutcome { Connected, Skipped }

/// Como a pessoa saiu de "Sua conta" e de "Suas pastas".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StepOutcome { Done, Skipped }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PasswordMode { Keep, Generate, Choose }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PasswordProblem { Short, Forbidden, Mismatch }

pub(crate) const MIN_PASSWORD: usize = 8;

/// O que vai no `HANGAR_TOKEN`. `None`: com `Keep` o `.env` já tem a senha; com `Generate` o instalador gera uma de 48
/// caracteres quando a variável falta (contrato do plano 1), e o app a lê do `.env` no fim.
pub(crate) fn phone_password(mode: &PasswordMode, typed: &str, confirm: &str) -> Result<Option<String>, PasswordProblem> {
    match mode {
        PasswordMode::Keep | PasswordMode::Generate => Ok(None),
        PasswordMode::Choose if typed.chars().count() < MIN_PASSWORD => Err(PasswordProblem::Short),
        PasswordMode::Choose if forbidden(typed) => Err(PasswordProblem::Forbidden),
        PasswordMode::Choose if typed != confirm => Err(PasswordProblem::Mismatch),
        PasswordMode::Choose => Ok(Some(typed.to_owned())),
    }
}

/// Mesma regra dos scripts: ASCII imprimível, sem os caracteres que quebram o `.env`, sem espaço (o login recusa).
fn forbidden(pw: &str) -> bool {
    !pw.chars().all(|c| (' '..='~').contains(&c))
        || pw.contains(['#', '$', '\'', '"', '\\', ' '])
        || pw == "change-me"
}

/// Claude Code marcado como padrão e os já instalados marcados (spec, tela 1), na ordem do instalador.
pub(crate) fn default_agents(installed: &[&str]) -> Vec<&'static str> {
    AGENTS.iter().map(|(id, _)| *id).filter(|id| *id == "claude" || installed.contains(id)).collect()
}

pub(crate) fn toggle_agent(chosen: &[&'static str], id: &'static str) -> Vec<&'static str> {
    let on = !chosen.contains(&id);
    AGENTS.iter().map(|(a, _)| *a).filter(|a| if *a == id { on } else { chosen.contains(a) }).collect()
}

/// As fases da etapa Instalação, montadas a partir das marcas que os scripts já emitem.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase { Prepare, Hangar, Agents, Ready }

pub(crate) const PHASES: [Phase; 4] = [Phase::Prepare, Phase::Hangar, Phase::Agents, Phase::Ready];

/// Onde a linha de um item aparece: numa fase da instalação ou na etapa Acesso de fora.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place { Phase(Phase), Outside }

const PREPARE_ITEMS: [&str; 7] = ["git", "rg", "psmux", "tmux", "node", "politica-scripts", "modo-desenvolvedor"];
const HANGAR_ITEMS: [&str; 9] = ["backend", "rust", "nativo", "token", "wrappers", "servicos", "hangar-send", "rede-local", "firewall"];
const READY_ITEMS: [&str; 3] = ["backend-importa", "multiplexador", "backend-no-ar"];

/// Pelo id quando ele é conhecido (o Windows marca a Tailscale durante `instalar` e o agente durante `preparar`);
/// senão, pela etapa em que o item saiu.
pub(crate) fn place(item: &ItemRow) -> Place {
    let id = item.id.as_str();
    if id.starts_with("tailscale") { return Place::Outside; }
    if AGENTS.iter().any(|(agent, _)| *agent == id) { return Place::Phase(Phase::Agents); }
    if PREPARE_ITEMS.contains(&id) { return Place::Phase(Phase::Prepare); }
    if HANGAR_ITEMS.contains(&id) { return Place::Phase(Phase::Hangar); }
    if READY_ITEMS.contains(&id) { return Place::Phase(Phase::Ready); }
    match item.step {
        Some(Step::Tailscale) => Place::Outside,
        Some(Step::Install | Step::Phone) => Place::Phase(Phase::Hangar),
        Some(Step::Final) => Place::Phase(Phase::Ready),
        Some(Step::Prepare) | None => Place::Phase(Phase::Prepare),
    }
}

const ITEM_STEPS: [Step; 5] = [Step::Prepare, Step::Install, Step::Tailscale, Step::Phone, Step::Final];

/// As duas execuções do script: a conferência (`--check`) e a instalação.
#[derive(Default)]
pub(crate) struct Runs { pub check: Option<Progress>, pub install: Option<Progress> }

fn merge<'a>(rows: &mut Vec<ItemRow>, more: impl Iterator<Item = &'a ItemRow>) {
    for row in more {
        match rows.iter_mut().find(|r| r.id == row.id) { Some(slot) => *slot = row.clone(), None => rows.push(row.clone()) }
    }
}

impl Runs {
    pub(crate) fn step(&self, step: Step) -> Option<State> { self.install.as_ref().and_then(|p| p.step(step)) }

    /// A lista da conferência, atualizada pela instalação pelo mesmo id; o que só a instalação tem entra no fim.
    pub(crate) fn items(&self, step: Step) -> Vec<ItemRow> {
        let mut rows: Vec<ItemRow> = self.check.as_ref().map(|p| p.items(step).cloned().collect()).unwrap_or_default();
        merge(&mut rows, self.install.iter().flat_map(|p| p.items(step)));
        rows
    }

    /// Os itens de todas as etapas, juntados pelo id do mesmo jeito.
    pub(crate) fn all_items(&self) -> Vec<ItemRow> {
        let mut rows = Vec::new();
        for run in [&self.check, &self.install].into_iter().flatten() { merge(&mut rows, ITEM_STEPS.iter().flat_map(|s| run.items(*s))); }
        rows
    }

    pub(crate) fn placed(&self, place: Place) -> Vec<ItemRow> { self.all_items().into_iter().filter(|i| self::place(i) == place).collect() }

    pub(crate) fn end(&self) -> Option<End> { self.install.as_ref()?.end }

    /// A execução que importa agora: a instalação, quando já começou.
    pub(crate) fn latest(&self) -> Option<&Progress> { self.install.as_ref().or(self.check.as_ref()) }
}

pub(crate) struct View<'a> {
    pub started: bool,
    pub precheck_blocked: bool,
    pub access: Access,
    /// Os agentes escolhidos, na ordem do instalador: os cartões da fase dos assistentes.
    pub agents: &'a [&'static str],
    pub runs: &'a Runs,
    /// A tela onde a falha mostrada aconteceu.
    pub failed_at: Option<Screen>,
    /// O `GET /api/connect` desta máquina respondeu ligado.
    pub connect_ready: bool,
    /// "Fazer depois" na etapa do Connect.
    pub connect_deferred: bool,
    pub phone: Option<PhoneOutcome>,
    pub account: Option<StepOutcome>,
    /// Uma das contas já entrou, ou nenhum assistente escolhido entra pelo Hangar.
    pub account_ready: bool,
    pub folders: Option<StepOutcome>,
    /// Há ao menos uma pasta marcada, e nenhuma gravação em voo.
    pub folders_ready: bool,
}

fn from_state(state: Option<State>) -> Status {
    match state {
        None | Some(State::Queued) => Status::Pending,
        Some(State::Doing) => Status::Doing,
        Some(State::Ok) => Status::Done,
        Some(State::Pending | State::Failed) => Status::NeedsYou,
    }
}

fn finished(v: &View) -> bool { matches!(v.runs.end(), Some(End::Ok | End::Pending)) }

/// O Connect ficou para depois e não ligou: a pendência `connect` de "Tudo pronto".
pub(crate) fn connect_pending(v: &View) -> bool { v.access == Access::Connect && v.connect_deferred && !v.connect_ready }

/// "Sua conta" e "Suas pastas": só a pessoa fecha o passo, e o que ficou para depois segue marcado até resolver.
fn closed_by_person(outcome: Option<StepOutcome>, ready: bool, v: &View) -> Status {
    match outcome {
        Some(StepOutcome::Done) => Status::Done,
        Some(StepOutcome::Skipped) if ready => Status::Done,
        Some(StepOutcome::Skipped) => Status::NeedsYou,
        None if finished(v) => Status::Doing,
        None => Status::Pending,
    }
}

pub(crate) fn status(screen: Screen, v: &View) -> Status {
    let screen = screen.step();
    if v.failed_at.map(Screen::step) == Some(screen) { return Status::NeedsYou; }
    match screen {
        Screen::Choices(_) if v.started => Status::Done,
        Screen::Choices(_) if v.precheck_blocked => Status::NeedsYou,
        Screen::Choices(_) => Status::Doing,
        // O 7/7 é a última fase: a etapa só fecha com o fim do script; pendência fica para "Tudo pronto".
        Screen::Install if !v.started => Status::Pending,
        Screen::Install if v.runs.end() == Some(End::Failed) || PHASES.iter().any(|p| phase_failed(*p, v)) => Status::NeedsYou,
        Screen::Install if finished(v) => Status::Done,
        Screen::Install => Status::Doing,
        Screen::Account => closed_by_person(v.account, v.account_ready, v),
        Screen::Folders => closed_by_person(v.folders, false, v),
        Screen::Outside => match v.access {
            Access::Tailscale => from_state(v.runs.step(Step::Tailscale)),
            _ if v.connect_ready => Status::Done,
            _ if v.connect_deferred => Status::NeedsYou,
            _ if finished(v) => Status::Doing,
            _ => Status::Pending,
        },
        // O backend não registra a entrada do celular (spec, tela 5): só a pessoa fecha este passo.
        Screen::Phone => match (v.phone, v.runs.end()) {
            (Some(PhoneOutcome::Skipped), _) => Status::NeedsYou,
            (Some(_), _) => Status::Done,
            (None, Some(End::Ok | End::Pending)) => Status::Doing,
            _ => Status::Pending,
        },
        Screen::Done => match (v.runs.end(), v.phone) {
            (Some(End::Ok), Some(_)) if !connect_pending(v) => Status::Done,
            (Some(End::Ok | End::Pending), Some(_)) => Status::NeedsYou,
            _ => Status::Pending,
        },
    }
}

fn phase_failed(phase: Phase, v: &View) -> bool {
    match phase {
        Phase::Prepare => v.runs.step(Step::Prepare) == Some(State::Failed),
        Phase::Hangar => [Step::Install, Step::Phone].iter().any(|s| v.runs.step(*s) == Some(State::Failed)),
        Phase::Agents => false,
        Phase::Ready => v.runs.step(Step::Final) == Some(State::Failed),
    }
}

/// Os cartões da fase dos assistentes, na ordem do instalador: os escolhidos e os que o script marcou por conta própria,
/// cada um com o estado do item dele (sem item, na fila).
pub(crate) fn agent_states(v: &View) -> Vec<(&'static str, State)> {
    let marked = v.runs.placed(Place::Phase(Phase::Agents));
    AGENTS.iter().filter_map(|&(id, _)| {
        let item = marked.iter().find(|i| i.id == id);
        (v.agents.contains(&id) || item.is_some()).then(|| (id, item.map_or(State::Queued, |i| i.state)))
    }).collect()
}

pub(crate) fn phase_status(phase: Phase, v: &View) -> Status {
    if !v.started { return Status::Pending; }
    match phase {
        // Antes das marcas da instalação o app instala o git, baixa o script e roda a conferência: é esta fase.
        Phase::Prepare => match v.runs.step(Step::Prepare) { None => Status::Doing, state => from_state(state) },
        Phase::Hangar => match (from_state(v.runs.step(Step::Install)), from_state(v.runs.step(Step::Phone))) {
            (Status::Done, Status::NeedsYou) | (Status::NeedsYou, _) => Status::NeedsYou,
            (Status::Done, _) => Status::Done,
            (Status::Doing, _) | (_, Status::Doing) => Status::Doing,
            _ => Status::Pending,
        },
        Phase::Agents => {
            let states: Vec<State> = agent_states(v).into_iter().map(|(_, state)| state).collect();
            if states.iter().any(|s| matches!(s, State::Pending | State::Failed)) { Status::NeedsYou }
            else if states.iter().all(|s| *s == State::Ok) || v.runs.step(Step::Final).is_some() || v.runs.end().is_some() { Status::Done }
            else if states.contains(&State::Doing) || phase_status(Phase::Hangar, v) == Status::Done { Status::Doing }
            else { Status::Pending }
        }
        Phase::Ready => from_state(v.runs.step(Step::Final)),
    }
}

/// A fase andou até o fim, com ou sem pendência.
fn phase_over(phase: Phase, v: &View) -> bool { matches!(phase_status(phase, v), Status::Done | Status::NeedsYou) }

/// A porcentagem do anel: em cada fase, itens que terminaram sobre os itens dela (a conta de antes); cada fase vale um
/// quarto, para o anel não voltar quando uma fase nova traz itens.
pub(crate) fn install_percent(v: &View) -> u32 {
    let share = |phase: Phase| -> f32 {
        if phase_over(phase, v) { return 1.; }
        let states: Vec<State> = match phase {
            Phase::Agents => agent_states(v).into_iter().map(|(_, state)| state).collect(),
            _ => v.runs.placed(Place::Phase(phase)).iter().map(|i| i.state).collect(),
        };
        let over = states.iter().filter(|s| !matches!(s, State::Queued | State::Doing)).count();
        if states.is_empty() { 0. } else { over as f32 / states.len() as f32 }
    };
    (PHASES.iter().map(|p| share(*p)).sum::<f32>() * 100. / PHASES.len() as f32).round() as u32
}

pub(crate) fn phases_over(v: &View) -> usize { PHASES.iter().filter(|p| phase_over(**p, v)).count() }

/// O tempo que falta pela média das fases já terminadas; sem nenhuma terminada ainda não há média.
pub(crate) fn remaining(elapsed: Duration, over: usize, total: usize) -> Option<Duration> {
    if over == 0 || over >= total { return None; }
    Some(elapsed / over as u32 * (total - over) as u32)
}

/// Conta e pastas deixadas para depois não seguram as etapas seguintes.
fn left_for_later(screen: Screen, v: &View) -> bool {
    match screen {
        Screen::Account => v.account == Some(StepOutcome::Skipped),
        Screen::Folders => v.folders == Some(StepOutcome::Skipped),
        _ => false,
    }
}

/// A primeira etapa ainda não feita: a que anda ou a que espera a pessoa.
pub(crate) fn frontier(list: &[Screen], v: &View) -> Screen {
    list.iter().copied().find(|s| status(*s, v) != Status::Done && !left_for_later(*s, v)).unwrap_or(Screen::Done)
}

/// A tela acompanha o andamento enquanto a pessoa olha a fronteira anterior; quem voltou para ver outra fica onde está.
pub(crate) fn follow(viewing: Screen, before: Screen, after: Screen) -> Screen {
    if viewing.step() == before.step() && before.step() != after.step() { after } else { viewing }
}

/// A posição exata; para uma pergunta numa lista só de etapas, a da etapa dela.
fn index(list: &[Screen], screen: Screen) -> usize {
    list.iter().position(|s| *s == screen).or_else(|| list.iter().position(|s| s.step() == screen.step())).unwrap_or(0)
}

/// Até a fronteira dá para ir pela lateral; depois do fim, a qualquer uma.
pub(crate) fn reachable(list: &[Screen], screen: Screen, v: &View) -> bool {
    index(list, screen) <= index(list, frontier(list, v)) || v.runs.end().is_some()
}

pub(crate) fn next(list: &[Screen], screen: Screen) -> Screen { list.get(index(list, screen) + 1).copied().unwrap_or(screen) }
pub(crate) fn prev(list: &[Screen], screen: Screen) -> Screen { list.get(index(list, screen).saturating_sub(1)).copied().unwrap_or(screen) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Primary { Start, Continue, PhoneConnected, OpenHangar }

pub(crate) fn primary(screen: Screen, started: bool) -> Primary {
    match screen {
        Screen::Choices(Question::Summary) if !started => Primary::Start,
        Screen::Phone => Primary::PhoneConnected,
        Screen::Done => Primary::OpenHangar,
        _ => Primary::Continue,
    }
}

pub(crate) fn primary_enabled(screen: Screen, v: &View, can_start: bool) -> bool {
    match screen {
        // Depois de começar, as perguntas só mostram o que foi escolhido e Continuar leva à fronteira.
        Screen::Choices(_) if v.started => true,
        Screen::Choices(Question::Agents) => !v.agents.is_empty(),
        Screen::Choices(Question::Access) => true,
        Screen::Choices(Question::Summary) => can_start,
        Screen::Install => status(screen, v) == Status::Done,
        // Quem quer seguir sem conta ou sem pasta usa "Fazer depois".
        Screen::Account => finished(v) && v.account_ready,
        Screen::Folders => finished(v) && v.folders_ready,
        // O Connect segue com Continuar só ligado; antes disso, quem quer seguir usa "Fazer depois".
        Screen::Outside => status(screen, v) == Status::Done || (finished(v) && (v.access == Access::Tailscale || v.connect_deferred)),
        Screen::Phone | Screen::Done => finished(v),
    }
}

/// O servidor desta instalação já responde: o `backend-no-ar ok` do Windows ou o fim do script (Linux). Antes disso o
/// `POST /api/connect/link` não tem quem atenda.
pub(crate) fn backend_up(runs: &Runs) -> bool {
    matches!(runs.end(), Some(End::Ok | End::Pending))
        || runs.install.as_ref().is_some_and(|p| ITEM_STEPS.iter().any(|s| p.items(*s).any(|i| i.id == "backend-no-ar" && i.state == State::Ok)))
}

/// Os sete passos da ligação em três na tela: entrar na conta, criar o endereço, testar de fora.
pub(crate) fn connect_phase(step: ConnectStep) -> usize {
    match step {
        ConnectStep::SigningIn | ConnectStep::Registering => 0,
        ConnectStep::CheckingOutside => 2,
        _ => 1,
    }
}

/// O que a etapa do Connect mostra.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ConnectView {
    /// O servidor ainda não está de pé: a entrada na conta espera.
    Waiting,
    Reading,
    ReadFailed(String),
    /// `relink`: a ligação gravada parou e volta pelo "entrar".
    Form { relink: bool },
    /// Um dos três passos da tela.
    Linking(usize),
    Failed(String),
    Ready,
}

/// Pelo `GET /api/connect`: a máquina já ligada mostra "ligado" direto; o envio em voo, antes de o servidor dizer o passo, é
/// "Entrando na conta".
pub(crate) fn connect_view(backend_up: bool, read: Option<&Result<Shown, String>>, saving: bool) -> ConnectView {
    if !backend_up { return ConnectView::Waiting; }
    let shown = match read {
        None => return ConnectView::Reading,
        Some(Err(why)) => return ConnectView::ReadFailed(why.clone()),
        Some(Ok(shown)) => shown,
    };
    match shown {
        Shown::Ready => ConnectView::Ready,
        Shown::Steps { at, .. } => ConnectView::Linking(LINK_STEPS.get(*at).map_or(0, |step| connect_phase(*step))),
        Shown::Starting => ConnectView::Linking(1),
        _ if saving => ConnectView::Linking(0),
        Shown::Failed { text, .. } => ConnectView::Failed(text.clone()),
        Shown::Unlinked => ConnectView::Form { relink: false },
        Shown::Stopped => ConnectView::Form { relink: true },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn progress(lines: &[&str]) -> Progress { let mut p = Progress::default(); for l in lines { p.feed(l); } p }

    const CLAUDE: [&str; 1] = ["claude"];

    fn view(runs: &Runs) -> View<'_> {
        View { started: true, precheck_blocked: false, access: Access::Home, agents: &CLAUDE, runs, failed_at: None, connect_ready: false,
            connect_deferred: false, phone: None, account: Some(StepOutcome::Done), account_ready: true, folders: Some(StepOutcome::Done),
            folders_ready: true }
    }

    fn installed() -> Runs {
        install(&["##HANGAR-PASSO## preparar ok", "##HANGAR-PASSO## instalar ok", "##HANGAR-PASSO## final ok", "##HANGAR-FIM## ok"])
    }

    fn install(lines: &[&str]) -> Runs { Runs { check: None, install: Some(progress(lines)) } }

    const SUMMARY: Screen = Screen::Choices(Question::Summary);

    #[test]
    fn account_and_folders_follow_the_install_and_outside_needs_connect_or_tailscale() {
        let all = vec![Screen::Choices(Question::Agents), Screen::Install, Screen::Account, Screen::Folders, Screen::Outside, Screen::Phone, Screen::Done];
        assert_eq!(steps(Access::Connect), all);
        assert_eq!(steps(Access::Tailscale), all);
        assert_eq!(steps(Access::Home), vec![Screen::Choices(Question::Agents), Screen::Install, Screen::Account, Screen::Folders, Screen::Phone,
            Screen::Done]);
        assert_eq!(screens(Access::Home), vec![Screen::Choices(Question::Agents), Screen::Choices(Question::Access), SUMMARY,
            Screen::Install, Screen::Account, Screen::Folders, Screen::Phone, Screen::Done]);
        assert_eq!(next(screens(Access::Connect), Screen::Folders), Screen::Outside);
    }

    #[test]
    fn account_step_waits_for_a_login_and_skipping_lets_the_rest_go_on() {
        let runs = install(&["##HANGAR-PASSO## preparar ok", "##HANGAR-PASSO## instalar fazendo"]);
        let new = |runs| View { account: None, account_ready: false, folders: None, folders_ready: false, ..view(runs) };
        assert_eq!(status(Screen::Account, &new(&runs)), Status::Pending);
        let runs = installed();
        let v = new(&runs);
        assert_eq!(frontier(steps(Access::Home), &v), Screen::Account);
        assert!(!primary_enabled(Screen::Account, &v, false));
        assert!(primary_enabled(Screen::Account, &View { account_ready: true, ..new(&runs) }, false));
        let skipped = View { account: Some(StepOutcome::Skipped), ..new(&runs) };
        assert_eq!(status(Screen::Account, &skipped), Status::NeedsYou);
        assert_eq!(frontier(steps(Access::Home), &skipped), Screen::Folders);
        // Entrou depois de adiar: a etapa fecha sozinha.
        assert_eq!(status(Screen::Account, &View { account_ready: true, ..skipped }), Status::Done);
    }

    #[test]
    fn folders_step_needs_a_folder_or_the_later_button() {
        let runs = installed();
        let v = View { folders: None, folders_ready: false, ..view(&runs) };
        assert_eq!(frontier(steps(Access::Home), &v), Screen::Folders);
        assert!(!primary_enabled(Screen::Folders, &v, false));
        assert!(primary_enabled(Screen::Folders, &View { folders_ready: true, ..v }, false));
        let skipped = View { folders: Some(StepOutcome::Skipped), folders_ready: false, ..view(&runs) };
        assert_eq!(status(Screen::Folders, &skipped), Status::NeedsYou);
        assert_eq!(frontier(steps(Access::Home), &skipped), Screen::Phone);
    }

    #[test]
    fn questions_walk_one_by_one_and_count_as_one_step() {
        let list = screens(Access::Connect);
        assert_eq!(next(&list, Screen::Choices(Question::Agents)), Screen::Choices(Question::Access));
        assert_eq!(next(&list, Screen::Choices(Question::Access)), SUMMARY);
        assert_eq!(next(&list, SUMMARY), Screen::Install);
        assert_eq!(prev(&list, Screen::Install), SUMMARY);
        // Na lateral a pergunta aparece na posição da etapa "Suas escolhas".
        assert_eq!(index(&steps(Access::Connect), SUMMARY), 0);
        assert_eq!(SUMMARY.step(), Screen::Choices(Question::Agents));
        assert_eq!(primary(SUMMARY, false), Primary::Start);
        assert_eq!(primary(Screen::Choices(Question::Agents), false), Primary::Continue);
        assert_eq!(primary(SUMMARY, true), Primary::Continue);
    }

    #[test]
    fn phone_password_rules() {
        assert_eq!(phone_password(&PasswordMode::Keep, "", ""), Ok(None));
        // Gerar fica com o instalador: a variável não vai, e ele grava uma de 48 caracteres.
        assert_eq!(phone_password(&PasswordMode::Generate, "", ""), Ok(None));
        assert_eq!(phone_password(&PasswordMode::Choose, "1234567", "1234567"), Err(PasswordProblem::Short));
        assert_eq!(phone_password(&PasswordMode::Choose, "12345678", "12345679"), Err(PasswordProblem::Mismatch));
        assert_eq!(phone_password(&PasswordMode::Choose, "12345678", "12345678"), Ok(Some("12345678".into())));
        assert_eq!(phone_password(&PasswordMode::Choose, "pass+word&1", "pass+word&1"), Ok(Some("pass+word&1".into())));
        // Fora do ASCII imprimível o instalador recusa; o app avisa antes.
        let forbidden = ["çãõéíóúâ", "abcd#efgh", "abcd$efgh", "abcd'efgh", "abcd\"efgh", "abcd\\efgh", " abcdefgh", "abcdefgh ", "pass word 1", "\tabcdefgh", "abcdefgh\t", "change-me"];
        for pw in forbidden {
            assert_eq!(phone_password(&PasswordMode::Choose, pw, pw), Err(PasswordProblem::Forbidden), "{pw:?}");
        }
    }

    #[test]
    fn agents_default_to_claude_plus_installed_and_keep_order() {
        assert_eq!(default_agents(&[]), vec!["claude"]);
        assert_eq!(default_agents(&["kimi", "codex"]), vec!["claude", "codex", "kimi"]);
        assert_eq!(default_agents(&["antigravity", "codex"]), vec!["claude", "codex", "antigravity"]);
        assert_eq!(toggle_agent(&["claude", "kimi"], "codex"), vec!["claude", "codex", "kimi"]);
        assert_eq!(toggle_agent(&["claude"], "claude"), Vec::<&str>::new());
    }

    #[test]
    fn choices_before_start_need_an_agent_and_a_clean_check() {
        let runs = Runs::default();
        let v = View { started: false, ..view(&runs) };
        assert_eq!(frontier(&steps(Access::Home), &v), Screen::Choices(Question::Agents));
        assert_eq!(status(Screen::Install, &v), Status::Pending);
        assert!(primary_enabled(Screen::Choices(Question::Agents), &v, false));
        assert!(!primary_enabled(SUMMARY, &v, false));
        assert!(primary_enabled(SUMMARY, &v, true));
        let none: [&str; 0] = [];
        assert!(!primary_enabled(Screen::Choices(Question::Agents), &View { agents: &none, ..v }, true));
        let blocked = View { started: false, precheck_blocked: true, ..view(&runs) };
        assert_eq!(status(SUMMARY, &blocked), Status::NeedsYou);
    }

    #[test]
    fn install_waits_for_the_end_of_the_script_not_the_check() {
        let runs = Runs { check: Some(progress(&["##HANGAR-PASSO## preparar ok", "##HANGAR-FIM## ok"])), install: None };
        assert_eq!(status(Screen::Install, &view(&runs)), Status::Doing);
        assert_eq!(phase_status(Phase::Prepare, &view(&runs)), Status::Doing);
        assert_eq!(frontier(&steps(Access::Home), &view(&runs)), Screen::Install);
        let runs = install(&["##HANGAR-PASSO## preparar ok", "##HANGAR-PASSO## instalar ok", "##HANGAR-PASSO## final fazendo"]);
        assert_eq!(status(Screen::Install, &view(&runs)), Status::Doing);
        assert_eq!(phase_status(Phase::Ready, &view(&runs)), Status::Doing);
        let runs = install(&["##HANGAR-PASSO## preparar ok", "##HANGAR-PASSO## instalar ok", "##HANGAR-PASSO## final ok", "##HANGAR-FIM## ok"]);
        assert_eq!(status(Screen::Install, &view(&runs)), Status::Done);
        assert_eq!(frontier(&steps(Access::Home), &view(&runs)), Screen::Phone);
    }

    #[test]
    fn interrupted_run_marks_the_step_as_needing_you() {
        let runs = install(&["##HANGAR-PASSO## preparar ok", "##HANGAR-PASSO## instalar fazendo"]);
        let v = View { failed_at: Some(Screen::Install), ..view(&runs) };
        assert_eq!(status(Screen::Install, &v), Status::NeedsYou);
        assert_eq!(frontier(&steps(Access::Home), &v), Screen::Install);
        // Falha mostrada numa pergunta marca a etapa inteira.
        let v = View { failed_at: Some(SUMMARY), ..view(&runs) };
        assert_eq!(status(Screen::Choices(Question::Agents), &v), Status::NeedsYou);
        let runs = install(&["##HANGAR-PASSO## preparar ok", "##HANGAR-PASSO## instalar falhou", "##HANGAR-FIM## falhou"]);
        assert_eq!(status(Screen::Install, &view(&runs)), Status::NeedsYou);
        assert_eq!(phase_status(Phase::Hangar, &view(&runs)), Status::NeedsYou);
    }

    #[test]
    fn follow_moves_only_who_watched_the_old_frontier() {
        assert_eq!(follow(SUMMARY, Screen::Choices(Question::Agents), Screen::Install), Screen::Install);
        assert_eq!(follow(Screen::Install, Screen::Install, Screen::Outside), Screen::Outside);
        assert_eq!(follow(Screen::Choices(Question::Access), Screen::Install, Screen::Outside), Screen::Choices(Question::Access));
        // Fronteira parada: quem lê outra pergunta não volta para a primeira.
        assert_eq!(follow(SUMMARY, Screen::Choices(Question::Agents), Screen::Choices(Question::Agents)), SUMMARY);
    }

    #[test]
    fn tailscale_items_go_outside_even_during_install() {
        let runs = install(&["##HANGAR-PASSO## preparar fazendo", "##HANGAR-ITEM## git ok git", "##HANGAR-ITEM## claude fazendo Claude Code",
            "##HANGAR-PASSO## instalar fazendo", "##HANGAR-ITEM## backend ok servidor", "##HANGAR-ITEM## tailscale-https fazendo HTTPS",
            "##HANGAR-ITEM## desconhecido ok algo", "##HANGAR-PASSO## celular fazendo", "##HANGAR-ITEM## firewall ok porta",
            "##HANGAR-PASSO## final fazendo", "##HANGAR-ITEM## backend-no-ar ok servidor respondendo", "##HANGAR-ITEM## outro-final ok x"]);
        let ids = |place: Place| runs.placed(place).into_iter().map(|i| i.id).collect::<Vec<_>>();
        assert_eq!(ids(Place::Phase(Phase::Prepare)), vec!["git"]);
        assert_eq!(ids(Place::Phase(Phase::Agents)), vec!["claude"]);
        // Item sem fase conhecida cai na fase da etapa dele.
        assert_eq!(ids(Place::Phase(Phase::Hangar)), vec!["backend", "desconhecido", "firewall"]);
        assert_eq!(ids(Place::Phase(Phase::Ready)), vec!["backend-no-ar", "outro-final"]);
        assert_eq!(ids(Place::Outside), vec!["tailscale-https"]);
    }

    #[test]
    fn items_merge_the_check_and_the_install_by_id() {
        let runs = Runs {
            check: Some(progress(&["##HANGAR-PASSO## preparar fazendo", "##HANGAR-ITEM## tmux ok tmux", "##HANGAR-ITEM## claude fila Claude Code"])),
            install: Some(progress(&["##HANGAR-PASSO## preparar fazendo", "##HANGAR-ITEM## claude fazendo Claude Code · baixando"])),
        };
        let items: Vec<_> = runs.items(Step::Prepare).into_iter().map(|i| (i.id, i.state)).collect();
        assert_eq!(items, vec![("tmux".to_owned(), State::Ok), ("claude".to_owned(), State::Doing)]);
        let two = ["claude", "codex"];
        assert_eq!(agent_states(&View { agents: &two, ..view(&runs) }), vec![("claude", State::Doing), ("codex", State::Queued)]);
    }

    #[test]
    fn agent_cards_and_phase_follow_the_chosen_agents() {
        let runs = install(&["##HANGAR-PASSO## preparar fazendo", "##HANGAR-ITEM## claude ok Claude Code", "##HANGAR-PASSO## preparar ok", "##HANGAR-PASSO## instalar fazendo",
            "##HANGAR-ITEM## kimi fazendo Kimi Code"]);
        let two = ["claude", "codex"];
        let v = View { agents: &two, ..view(&runs) };
        // O Kimi não foi escolhido, mas o script o marcou: entra no fim, na ordem do instalador.
        assert_eq!(agent_states(&v), vec![("claude", State::Ok), ("codex", State::Queued), ("kimi", State::Doing)]);
        assert_eq!(phase_status(Phase::Agents, &v), Status::Doing);
        let runs = install(&["##HANGAR-PASSO## preparar fazendo", "##HANGAR-ITEM## claude ok", "##HANGAR-ITEM## codex pendente Codex",
            "##HANGAR-PASSO## preparar ok"]);
        assert_eq!(phase_status(Phase::Agents, &View { agents: &two, ..view(&runs) }), Status::NeedsYou);
    }

    #[test]
    fn ring_counts_items_per_phase_and_never_goes_back() {
        let runs = Runs::default();
        assert_eq!(install_percent(&View { started: false, ..view(&runs) }), 0);
        let runs = install(&["##HANGAR-PASSO## preparar fazendo", "##HANGAR-ITEM## git ok git", "##HANGAR-ITEM## tmux fazendo tmux"]);
        // Metade da primeira fase: um oitavo.
        assert_eq!(install_percent(&view(&runs)), 13);
        let runs = install(&["##HANGAR-PASSO## preparar fazendo", "##HANGAR-ITEM## git ok", "##HANGAR-ITEM## claude ok",
            "##HANGAR-PASSO## preparar ok", "##HANGAR-PASSO## instalar fazendo", "##HANGAR-ITEM## backend fazendo servidor"]);
        // Preparar e assistentes inteiros; o Hangar acabou de trazer um item novo e o anel não volta.
        assert_eq!(install_percent(&view(&runs)), 50);
        let runs = install(&["##HANGAR-PASSO## preparar ok", "##HANGAR-PASSO## instalar ok", "##HANGAR-PASSO## final ok", "##HANGAR-FIM## ok"]);
        assert_eq!(install_percent(&view(&runs)), 100);
        assert_eq!(phases_over(&view(&runs)), 4);
    }

    #[test]
    fn time_left_is_the_average_of_the_phases_done() {
        assert_eq!(remaining(Duration::from_secs(60), 0, 4), None);
        assert_eq!(remaining(Duration::from_secs(120), 2, 4), Some(Duration::from_secs(120)));
        assert_eq!(remaining(Duration::from_secs(90), 3, 4), Some(Duration::from_secs(30)));
        assert_eq!(remaining(Duration::from_secs(90), 4, 4), None);
    }

    #[test]
    fn pending_tailscale_holds_the_frontier_but_continue_works_after_the_end() {
        let lines = ["##HANGAR-PASSO## preparar ok", "##HANGAR-PASSO## instalar ok", "##HANGAR-PASSO## tailscale pendente",
            "##HANGAR-PASSO## final ok", "##HANGAR-FIM## pendente"];
        let runs = install(&lines);
        let v = View { access: Access::Tailscale, ..view(&runs) };
        let list = steps(Access::Tailscale);
        assert_eq!(frontier(&list, &v), Screen::Outside);
        assert!(primary_enabled(Screen::Outside, &v, false));
        assert!(reachable(&list, Screen::Done, &v));
        assert_eq!(next(&screens(Access::Tailscale), Screen::Outside), Screen::Phone);
        let v = View { phone: Some(PhoneOutcome::Connected), ..v };
        assert_eq!(status(Screen::Done, &v), Status::NeedsYou);
    }

    #[test]
    fn connect_step_waits_for_the_install_and_then_for_the_link() {
        let runs = install(&["##HANGAR-PASSO## preparar ok", "##HANGAR-PASSO## instalar fazendo"]);
        let v = View { access: Access::Connect, ..view(&runs) };
        assert_eq!(status(Screen::Outside, &v), Status::Pending);
        let runs = install(&["##HANGAR-PASSO## preparar ok", "##HANGAR-PASSO## instalar ok", "##HANGAR-PASSO## final ok", "##HANGAR-FIM## ok"]);
        let v = View { access: Access::Connect, ..view(&runs) };
        assert_eq!(frontier(&steps(Access::Connect), &v), Screen::Outside);
        // Sem ligar, Continuar espera: quem quer seguir usa "Fazer depois".
        assert!(!primary_enabled(Screen::Outside, &v, false));
        let ready = View { connect_ready: true, ..v };
        assert!(primary_enabled(Screen::Outside, &ready, false));
        assert_eq!(frontier(&steps(Access::Connect), &ready), Screen::Phone);
        let later = View { connect_deferred: true, ..v };
        assert_eq!(status(Screen::Outside, &later), Status::NeedsYou);
        assert!(primary_enabled(Screen::Outside, &later, false));
    }

    #[test]
    fn connect_left_for_later_is_a_pending_item_at_the_end() {
        let runs = install(&["##HANGAR-PASSO## preparar ok", "##HANGAR-PASSO## instalar ok", "##HANGAR-PASSO## final ok", "##HANGAR-FIM## ok"]);
        let done = View { access: Access::Connect, phone: Some(PhoneOutcome::Skipped), ..view(&runs) };
        assert_eq!(status(Screen::Done, &done), Status::Done);
        let later = View { connect_deferred: true, ..done };
        assert!(connect_pending(&later));
        assert_eq!(status(Screen::Done, &later), Status::NeedsYou);
        // Ligou depois de adiar (pela página, com a tela aberta): nada fica pendente.
        assert!(!connect_pending(&View { connect_ready: true, ..later }));
        // Só o Connect vira essa pendência: a Tailscale tem as dela, do script.
        assert!(!connect_pending(&View { access: Access::Tailscale, ..later }));
    }

    #[test]
    fn connect_steps_become_three_on_screen() {
        assert_eq!(connect_phase(ConnectStep::SigningIn), 0);
        assert_eq!(connect_phase(ConnectStep::Registering), 0);
        for step in [ConnectStep::DownloadingCaddy, ConnectStep::TunnelLogin, ConnectStep::StartingSite, ConnectStep::Certificate] {
            assert_eq!(connect_phase(step), 1, "{step:?}");
        }
        assert_eq!(connect_phase(ConnectStep::CheckingOutside), 2);
        let at = |step: ConnectStep| LINK_STEPS.iter().position(|s| *s == step).expect("passo da lista");
        let linking = |step| connect_view(true, Some(&Ok(Shown::Steps { at: at(step), download: None })), false);
        assert_eq!(linking(ConnectStep::Registering), ConnectView::Linking(0));
        assert_eq!(linking(ConnectStep::Certificate), ConnectView::Linking(1));
        assert_eq!(linking(ConnectStep::CheckingOutside), ConnectView::Linking(2));
    }

    #[test]
    fn connect_screen_starts_from_what_the_server_says() {
        // Antes do servidor de pé nada é lido; depois, a leitura decide.
        assert_eq!(connect_view(false, Some(&Ok(Shown::Ready)), false), ConnectView::Waiting);
        assert_eq!(connect_view(true, None, false), ConnectView::Reading);
        // Máquina já ligada: "ligado" direto, sem formulário.
        assert_eq!(connect_view(true, Some(&Ok(Shown::Ready)), false), ConnectView::Ready);
        assert_eq!(connect_view(true, Some(&Ok(Shown::Unlinked)), false), ConnectView::Form { relink: false });
        assert_eq!(connect_view(true, Some(&Ok(Shown::Stopped)), false), ConnectView::Form { relink: true });
        assert_eq!(connect_view(true, Some(&Ok(Shown::Starting)), false), ConnectView::Linking(1));
        // Enviado e o servidor ainda sem passo: já é "Entrando na conta".
        assert_eq!(connect_view(true, Some(&Ok(Shown::Unlinked)), true), ConnectView::Linking(0));
        let failed = Shown::Failed { text: "parou".into(), at: None };
        assert_eq!(connect_view(true, Some(&Ok(failed.clone())), false), ConnectView::Failed("parou".into()));
        assert_eq!(connect_view(true, Some(&Ok(failed)), true), ConnectView::Linking(0));
        assert_eq!(connect_view(true, Some(&Err("sem rede".into())), false), ConnectView::ReadFailed("sem rede".into()));
    }

    #[test]
    fn backend_is_up_at_the_end_or_with_the_windows_mark() {
        assert!(!backend_up(&install(&["##HANGAR-PASSO## preparar ok", "##HANGAR-PASSO## final fazendo"])));
        assert!(backend_up(&install(&["##HANGAR-PASSO## final fazendo", "##HANGAR-ITEM## backend-no-ar ok servidor respondendo"])));
        assert!(!backend_up(&install(&["##HANGAR-PASSO## final fazendo", "##HANGAR-ITEM## backend-no-ar fazendo servidor"])));
        assert!(backend_up(&install(&["##HANGAR-PASSO## final ok", "##HANGAR-FIM## pendente"])));
        assert!(!backend_up(&install(&["##HANGAR-PASSO## final falhou", "##HANGAR-FIM## falhou"])));
    }

    #[test]
    fn end_moves_to_phone_and_then_done() {
        let runs = install(&["##HANGAR-PASSO## preparar ok", "##HANGAR-PASSO## instalar ok", "##HANGAR-PASSO## final ok", "##HANGAR-FIM## ok"]);
        let v = view(&runs);
        assert_eq!(frontier(&steps(Access::Home), &v), Screen::Phone);
        assert!(primary_enabled(Screen::Phone, &v, false));
        assert_eq!(primary(Screen::Phone, true), Primary::PhoneConnected);
        let v = View { phone: Some(PhoneOutcome::Skipped), ..view(&runs) };
        assert_eq!(status(Screen::Done, &v), Status::Done);
        assert!(primary_enabled(Screen::Done, &v, false));
        // Celular pulado fica marcado como pendente na barra lateral, não como feito.
        assert_eq!(status(Screen::Phone, &v), Status::NeedsYou);
        assert_eq!(status(Screen::Phone, &View { phone: Some(PhoneOutcome::Connected), ..v }), Status::Done);
    }
}
