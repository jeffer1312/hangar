//! A entidade do assistente: escolhas, conferência prévia, as duas execuções do script, a senha de administrador e a conexão
//! no fim. Ocupa a janela inteira enquanto existe; o render mora em `screens.rs`.
use super::*;
use super::askpass::{self, Vault};
use super::agent::{self, Agent};
use super::codes::{self, Fix};
use super::failure::{AgentPhase, Failure, FailureAction, Outbox};
use super::repo;
use super::report::{self, Outcome, Payload};
use super::flow::{self, PasswordMode, PasswordProblem, PhoneOutcome, Primary, Question, Runs, Screen, StepOutcome, View};
use super::folders_step::Folders;
use super::local::{self, LocalInstall};
use super::marks::{End, ItemRow, Progress};
use super::phone::{self, Qr};
use super::precheck::{self, Check, CheckRow};
use super::run::{self, Access, Kind, Options, RunRecord, SetupState};
use super::system;
use super::tail::Tail;
use crate::single_instance::AskpassRequest;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

const POLL_EVERY: Duration = Duration::from_millis(400);
/// Voltas sem saída nova antes de perguntar se o processo ainda vive (~5 s).
const QUIET_CHECKS: u32 = 12;
/// Sem linha nova por este tempo (`##HANGAR-VIVO##` conta), a tela mostra "demorando" com Esperar mais e Parar.
pub(super) const STALL_AFTER: Duration = Duration::from_secs(180);

fn stalled(last_news: SystemTime, now: SystemTime) -> bool { now.duration_since(last_news).is_ok_and(|quiet| quiet >= STALL_AFTER) }

/// O que "Pular por agora" tira da execução parada: só o que o script sabe pular.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Skip { Outside, Agent(&'static str) }

/// A Tailscale vira o Connect; um agente sai da lista, desde que fique outro (o script exige um).
fn skip_for(item: &str, access: Access, agents: &[&'static str]) -> Option<Skip> {
    if item.starts_with("tailscale") && access == Access::Tailscale { return Some(Skip::Outside); }
    agents.iter().copied().find(|a| *a == item).filter(|_| agents.len() > 1).map(Skip::Agent)
}

/// O que o "Parar" faz depois que o script sai.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AfterStop {
    /// O painel de falha com Tentar de novo. `stalled`: parou porque nada andava, e o relatório sai como o de qualquer falha.
    Fail { stalled: bool },
    /// "Pular por agora": roda de novo com as escolhas já trocadas.
    Rerun,
    /// "Parar e recomeçar" da retomada: volta à tela 1 com as escolhas livres.
    Restart,
}

/// No celular pela conta, a volta de 1 s procura o pedido de acesso a cada tantas voltas.
const REQUESTS_EVERY: u32 = 3;

/// O Connect pela conta nas etapas Acesso de fora e Celular: o que o servidor desta máquina respondeu e o que está em voo.
#[derive(Default)]
pub(super) struct AccountLink {
    /// O `GET /api/connect`; `None` até a primeira leitura.
    pub(super) status: Option<Result<connect::Shown, String>>,
    reading: bool,
    /// Numera leituras e envios: a leitura que saiu antes da resposta de um envio não a desfaz.
    seq: u64,
    pub(super) saving: bool,
    pub(super) error: Option<String>,
    /// O servidor entra na conta pela sessão do app: a tela pede só o e-mail ou o Google.
    pub(super) link_session: bool,
    /// "Entrar com senha": o formulário no lugar da entrada pelo e-mail.
    pub(super) password: bool,
    /// "Já tenho conta"; o padrão é criar.
    pub(super) login: bool,
    pub(super) form: Option<connect::LinkForm>,
    pub(super) email_step: Option<connect::EmailStep>,
    /// Criar conta em voo: conta, e-mail e senha, que a etapa do código leva para o Reenviar.
    signup: Option<(String, String, String)>,
    /// "Fazer depois": vira a pendência `connect` de "Tudo pronto".
    pub(super) deferred: bool,
    /// Os pedidos de acesso da conta, lidos na etapa do celular.
    pub(super) requests: Option<Result<Vec<connect::Device>, String>>,
    /// Esta máquina acabou de entrar numa conta existente e espera liberação noutro aparelho.
    pub(super) machine_pending: bool,
    requests_loading: bool,
    /// Numera as leituras de pedidos: a que saiu antes do Liberar não desfaz a de depois.
    requests_seq: u64,
    /// Os aparelhos locais desta máquina (`GET /api/connect/devices`): pedidos locais e celulares já conectados aqui.
    pub(super) local_devices: Option<Result<Vec<connect::LocalDevice>, String>>,
    local_loading: bool,
    local_seq: u64,
    /// O pedido com Liberar ou "Não sou eu" em voo, e (pedido, frase) da última resposta que falhou.
    pub(super) answering: Option<String>,
    pub(super) device_error: Option<(String, String)>,
    /// "Mostrar código" do celular no mesmo Wi-Fi.
    pub(super) qr_open: bool,
    polling: bool,
    ticks: u32,
    /// O assistente está escondido: nada de voltas nem leituras até reabrir.
    paused: bool,
    /// O servidor desta instalação, montado da senha do `.env` uma vez por execução; sai quando ele recusa a senha.
    api: Option<Api>,
}

impl AccountLink {
    pub(super) fn ready(&self) -> bool { matches!(self.status, Some(Ok(connect::Shown::Ready))) }

    /// A entrada pelo Google ou pelo e-mail no lugar do formulário de conta e senha.
    pub(super) fn offers_sign_in(&self) -> bool { self.link_session && !self.password }

    fn next_seq(&mut self) -> u64 { self.seq += 1; self.seq }

    /// Ligado ou ligando: o erro do envio que estourou o prazo já não vale e sai da tela.
    fn status_read(&mut self, status: Result<connect::Shown, String>) {
        if matches!(status, Ok(connect::Shown::Ready | connect::Shown::Starting | connect::Shown::Steps { .. })) { self.error = None; }
        self.status = Some(status);
    }

    fn begin_requests(&mut self) -> u64 {
        self.requests_loading = true;
        self.requests_seq += 1;
        self.requests_seq
    }

    /// Só a leitura mais nova vale; a resposta de uma anterior chega e é descartada.
    fn requests_read(&mut self, seq: u64, machine_pending: bool, requests: Result<Vec<connect::Device>, String>) {
        if seq != self.requests_seq { return; }
        (self.requests_loading, self.machine_pending, self.requests) = (false, machine_pending, Some(requests));
    }

    fn begin_local_devices(&mut self) -> u64 {
        self.local_loading = true;
        self.local_seq += 1;
        self.local_seq
    }

    fn invalidate_local_devices(&mut self) {
        self.local_loading = false;
        self.local_seq = self.local_seq.wrapping_add(1);
    }

    fn local_devices_read(&mut self, seq: u64, devices: Result<Vec<connect::LocalDevice>, String>) {
        if seq != self.local_seq { return; }
        (self.local_loading, self.local_devices) = (false, Some(devices));
    }

    /// Recusou a senha guardada (o `.env` trocou): a próxima chamada lê o `.env` e monta o servidor de novo.
    fn forget_refused<T>(&mut self, result: &Result<T, crate::api::Failure>) {
        if matches!(result, Err(failure) if failure.status == Some(401)) { self.api = None; }
    }
}

/// Reaberto com a instalação no `state.json`: acompanhar calado, perguntar, ou dar como interrompida.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ResumePlan { Follow, Ask, Gone }

/// `now`: a identidade lida agora do pid gravado. Só a prova de que o processo acabou (sumiu, ou o número é de outro)
/// dá a instalação como interrompida; leitura que falhou ainda pergunta. Sem hora de início gravada o pid nunca é adotado.
fn resume_plan(started: &str, ended: bool, now: &run::Identity) -> ResumePlan {
    if ended { ResumePlan::Follow } else if run::is_gone(started, now) { ResumePlan::Gone } else { ResumePlan::Ask }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum AppCopy { Done, Skipped, Failed(String) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AfterPassword { InstallGit, RefreshPackages }

/// `Quiet` leva o pid, a hora de início e se o app o lançou nesta abertura: o processo só vale se for o mesmo que o app
/// iniciou.
enum Watch { Grew, Quiet(u32, String, bool), Stop }

pub(crate) struct SetupWizard {
    pub(super) hangar: WeakEntity<Hangar>,
    runtime: tokio::runtime::Handle,
    /// Lido ao abrir: depois de uma troca o Linux responde "<caminho> (deleted)" (`update.rs`).
    exe: Option<PathBuf>,
    mode: local::Mode,
    /// No pacote, `~/.hangar`: é a pasta que os textos com `{pasta}` mostram.
    pub(super) dest: PathBuf,
    located: bool,
    pub(super) agents: Vec<&'static str>,
    agents_touched: bool,
    pub(super) installed: Vec<&'static str>,
    pub(super) access: Access,
    pub(super) password_mode: PasswordMode,
    pub(super) password: Entity<InputState>,
    pub(super) confirm: Entity<InputState>,
    /// `None` enquanto confere.
    pub(super) precheck: Option<Vec<CheckRow>>,
    pkg: Option<&'static str>,
    pub(super) started: bool,
    /// O que o app faz antes das marcas chegarem (instalar o git, baixar o bootstrap).
    pub(super) preparing: Option<String>,
    git_ready: bool,
    bootstrap: Option<PathBuf>,
    /// A senha do celular desta execução, só em memória.
    token: Option<String>,
    pub(super) runs: Runs,
    check_tail: Option<Tail>,
    install_tail: Option<Tail>,
    records: (Option<RunRecord>, Option<RunRecord>),
    polling: bool,
    pub(super) finished: bool,
    pub(super) failure: Option<Failure>,
    /// O relatório da falha na tela, já limpo; `None` enquanto monta.
    pub(super) report: Option<String>,
    /// A falha de que o relatório fala enquanto ele ainda não foi entregue ao envio; `None` depois (a caixa trava).
    pub(super) report_about: Option<Failure>,
    /// Um relatório que fica pronto depois de outra falha não substitui o da tela.
    report_gen: u64,
    pub(super) send: bool,
    /// Os relatórios entregues e o estado de cada envio, mostrados em qualquer etapa.
    pub(super) outbox: Outbox,
    /// Entregues antes de ficarem prontos: (geração, resultado, agente); saem quando a montagem termina.
    send_requested: Vec<(u64, Outcome, Option<Agent>)>,
    /// "Atualizar e tentar de novo" rodando: o painel ignora os outros botões.
    pub(super) refreshing: bool,
    /// Instalados e logados, detectados a cada falha.
    pub(super) agents_ready: Vec<Agent>,
    pub(super) agent: Option<AgentRun>,
    /// Numera as execuções do agente: o teto de 20 min de uma nunca pára outra.
    agent_runs: u64,
    /// O relatório como estava quando o agente foi chamado; o final é ele mais a seção do conserto.
    report_base: Option<String>,
    /// Os segredos lidos antes de o cofre esquecer (senha de administrador, código do askpass, senha do celular): o
    /// relatório do conserto é montado depois do `forget` e tem de limpá-los também.
    report_secrets: Vec<String>,
    /// O envio do relatório que leva a correção (reconferência falhou com mudança na pasta), pelo id da fila.
    pub(super) fix_sent: Option<u64>,
    /// O que a abertura desfez de um conserto que o app interrompeu ao cair; fica na tela até a pessoa fechar.
    pub(super) recovered: Option<Recovery>,
    /// A recuperação ainda roda: um agente novo agora gravaria a anotação que ela apaga no fim.
    recovering: bool,
    /// "Consertar agora" da roda do mouse confirmado: a próxima instalação leva `-ConsertarRoda`.
    fix_mouse_wheel: bool,
    vault: Vault,
    waiting: Vec<AskpassRequest>,
    prompt: Option<Entity<PasswordPrompt>>,
    after_password: Option<AfterPassword>,
    opened_link: Option<String>,
    pub(super) app_copy: Option<AppCopy>,
    /// Endereço conectado no fim, ou o motivo de não ter conectado.
    pub(super) connection: Option<Result<String, String>>,
    /// Acabou escondido com o app ligado a outro servidor: a conexão local espera o "Abrir Hangar".
    connect_later: bool,
    /// Reaberto com o FIM já no arquivo: o fim aconteceu com o app fechado.
    resumed_ended: bool,
    pub(super) viewing: Screen,
    pub(super) details_open: bool,
    /// "Ver o que é enviado" do relatório da falha.
    pub(super) report_open: bool,
    /// O vídeo que o carrossel da instalação mostra e desde quando: a troca sozinha espera o escolhido à mão.
    pub(super) slide: usize,
    slide_at: Duration,
    /// A volta que troca o carrossel sozinho está de pé (`want_slides`).
    sliding: bool,
    /// O anel da instalação andando até a porcentagem nova.
    pub(super) ring: super::screens::Tween,
    /// Quando a festa do "Tudo pronto" começou: toca uma vez só.
    pub(super) celebration: super::screens::Celebration,
    /// Quando a instalação começou (ou, ao reabrir, quando o arquivo dela foi criado): a conta do tempo que falta.
    pub(super) install_since: Option<SystemTime>,
    pub(super) link: AccountLink,
    pub(super) phone: Option<PhoneOutcome>,
    account: Option<StepOutcome>,
    /// Uma conta já entrou: relido a cada quadro (`sync_account`).
    pub(super) account_ready: bool,
    pub(super) folders: Option<StepOutcome>,
    pub(super) folder: Folders,
    pub(super) qr: Qr,
    /// Conta as execuções: a resposta de um pedido feito antes do `clear_run` (QR, pastas) não entra na tela.
    pub(super) run_gen: u64,
    /// A conta Tailscale já respondeu `Running` ao `tailscale status`.
    pub(super) tailscale_running: bool,
    tailscale_checking: bool,
    ticks: u32,
    /// Hora da última linha nova (ou do "Esperar mais"); no reabrir, a da última escrita no arquivo.
    last_news: Option<SystemTime>,
    /// "Demorando" na tela; muda no `tick`, que é quem vê o tempo passar.
    pub(super) stall_shown: bool,
    /// Parando pelo botão: o que fazer quando o script sair.
    pub(super) stopping: Option<AfterStop>,
    /// Pid do filho elevado do Windows que sobreviveu ao "Parar": "Tentar de novo" espera ele sair.
    pub(super) elevated: Option<u32>,
    /// "Parar e recomeçar" que esbarrou no elevado vivo: ao encerrá-lo, recomeça em vez de oferecer "Tentar de novo".
    restart_after_elevated: bool,
    elevated_busy: bool,
    /// Reaberto com o script ainda rodando: a tela oferece acompanhar ou parar e recomeçar.
    pub(super) resume_choice: bool,
    /// A execução foi lançada nesta abertura: sem hora de início ainda, o pid é o que o app abriu e a identidade se lê agora.
    launched_here: bool,
    /// Uma volta do acompanhamento por vez: a que sobrou de uma execução parada morre no próximo `tick`.
    poll_gen: u64,
    /// "Já fiz" do aviso do HTTPS com o script ainda esperando a Tailscale.
    pub(super) https_ack: bool,
    pub(super) focus: FocusHandle,
    /// Para fechar a janela de senha de fora de um update com a janela emprestada (`fail`/`finish`).
    window: AnyWindowHandle,
    _subscriptions: Vec<Subscription>,
}

impl Drop for SetupWizard {
    fn drop(&mut self) {
        crate::single_instance::serve_askpass(None);
        for request in self.waiting.drain(..) { let _ = request.reply.send(None); }
        // Fechou sem passar pelo `close` (janela fechada): pára o agente e desfaz a pasta.
        self.abandon_agent();
    }
}

/// Uma execução do "Pedir ajuda": o que ele fez, em que pé está e a anotação da pasta até ser desfeita.
pub(crate) struct AgentRun {
    pub(super) agent: Agent,
    pub(super) phase: AgentPhase,
    pub(super) transcript: agent::Transcript,
    number: u64,
    pid: Option<u32>,
    /// Instante de início do processo: sem ele o agente nunca é parado (o pid pode já ser de outro).
    started: String,
    snapshot: Option<repo::Snapshot>,
    pub(super) restored: Option<repo::Restored>,
    pub(super) timed_out: bool,
    /// "Parar" sem identidade do processo: ele segue rodando, e a tela diz isso.
    pub(super) not_stopped: bool,
    /// O app de fato sinalizou o agente (Parar ou o teto): a saída com erro que vem depois não é falha dele. Marcada
    /// pela tarefa da parada antes do sinal, não no clique: o agente que já tinha saído sozinho com erro não é
    /// absolvido por um Parar que não o alcançou.
    stopped: Arc<AtomicBool>,
    /// Desfazendo: a resposta da tarefa que desfaz, para quem fechar no meio mandar o relatório com o diff.
    restore_done: Option<tokio::sync::oneshot::Receiver<repo::Restored>>,
}

impl AgentRun {
    fn new(agent: Agent, number: u64) -> Self {
        Self { agent, phase: AgentPhase::Starting, transcript: agent::Transcript::default(), number, pid: None, started: String::new(),
            snapshot: None, restored: None, timed_out: false, not_stopped: false, stopped: Arc::default(), restore_done: None }
    }

    /// Subindo, trabalhando ou desfazendo: a pasta é dele, nada mais roda nela.
    pub(super) fn busy(&self) -> bool { matches!(self.phase, AgentPhase::Starting | AgentPhase::Running | AgentPhase::Restoring) }
}

/// O agente que subiu, com a anotação da pasta já gravada com pid e identidade.
struct Started { snapshot: repo::Snapshot, pid: u32, started: String, output: async_channel::Receiver<agent::Output> }

/// Monta a chamada, anota a pasta, grava a anotação e só então solta o agente; sem anotação ele não roda. Roda fora da
/// thread da janela: o PATH refeito chama o PowerShell/npm e o snapshot chama o git.
fn start_agent(agent: Agent, report: &str, dest: &Path, options: &Options, state_dir: &Path, english: bool) -> Result<Started, String> {
    let path = system::refreshed_path();
    let program = agent::program(agent, &path).ok_or_else(|| tr("setup_agent_missing"))?;
    let work = state_dir.join("agent");
    let home = std::env::home_dir().unwrap_or_else(|| dest.to_owned());
    let recheck = agent::recheck_command(dest, options, local::read_install(dest).token.is_some(), cfg!(windows));
    let launch = agent::Launch { program, args: agent::args(agent, &home, dest, &work), work,
        env: agent::agent_env(std::env::vars(), &path), prompt: agent::prompt(report, dest, &recheck, english) };
    let mut snapshot = repo::snapshot(dest)?;
    repo::save_at(state_dir, &snapshot).map_err(|e| e.to_string())?;
    let (pid, output) = match agent::spawn(launch) {
        Ok((owner, output)) => (owner.pid(), output),
        Err(why) => { repo::clear_at(state_dir); return Err(why); }
    };
    // Gone = já saiu (o `Exit` chega pela saída); Unknown depois das tentativas fica sem identidade e nunca é parado.
    let started = (0..20).find_map(|_| match run::read_identity(pid) {
        run::Identity::Known(id) => Some(id),
        run::Identity::Gone => Some(String::new()),
        run::Identity::Unknown => { std::thread::sleep(Duration::from_millis(100)); None }
    }).unwrap_or_else(|| { crate::log_line(&format!("assistente: agente {pid} sem identidade; não poderá ser parado")); String::new() });
    (snapshot.agent_pid, snapshot.agent_started) = (Some(pid), started.clone());
    // Com pid e identidade gravados, a próxima abertura pára um agente que sobrou de um app que caiu.
    if let Err(e) = repo::save_at(state_dir, &snapshot) { crate::log_line(&format!("assistente: anotação sem pid: {e}")); }
    Ok(Started { snapshot, pid, started, output })
}

/// Uma restauração por vez no processo: fechar no meio do conserto e reabrir logo depois rodaria duas na mesma pasta.
static RESTORING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Desfaz e só então esquece a anotação: se o app cair no meio, a próxima abertura desfaz. A segunda que chegar espera a
/// primeira e, com a pasta já devolvida, não acha nada para desfazer. `keep`: o agente pode seguir vivo e gravando, e a
/// anotação fica para a próxima abertura parar e desfazer de novo.
fn finish_restore(snapshot: repo::Snapshot, keep: bool) -> repo::Restored {
    let _one = RESTORING.lock().unwrap_or_else(|e| e.into_inner());
    let restored = repo::restore(&snapshot);
    if restored.errors.is_empty() && !keep && let Some(dir) = run::state_dir() { repo::clear_at(&dir); }
    if !restored.errors.is_empty() { crate::log_line(&format!("assistente: pasta não voltou ao original: {:?}", restored.errors)); }
    restored
}

/// Como o agente saiu da espera.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Left {
    /// O número sumiu: o grupo dele ainda é dele.
    Exited,
    /// O número já é de outro processo: o grupo com esse número também pode ser de outro.
    Replaced,
    /// Ainda vive no prazo.
    Alive,
}

/// Espera o processo sumir (ou o pid passar a ser de outro).
fn wait_gone(pid: u32, started: &str, limit: Duration) -> Left {
    let deadline = Instant::now() + limit;
    loop {
        match run::read_identity(pid) {
            run::Identity::Gone => return Left::Exited,
            run::Identity::Known(id) if id != started => return Left::Replaced,
            _ => {}
        }
        if Instant::now() >= deadline { return Left::Alive; }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// O que fazer com o pid anotado do agente, decidido ANTES de qualquer sinal.
#[derive(Debug, PartialEq, Eq)]
enum StopPlan {
    /// A identidade lida agora é a anotada: o processo é o agente, e o grupo dele também.
    Signal,
    /// O pid sumiu ou já é de outro processo (um app que caiu horas antes, um shell do tmux): nenhum sinal, a ele nem ao grupo.
    Gone,
    /// Sem identidade anotada ou leitura falhou (K2): nenhum sinal; quem chama avisa que não pôde parar.
    Unverified,
}

fn stop_plan(recorded: &str, now: &run::Identity) -> StopPlan {
    match now {
        _ if recorded.is_empty() => StopPlan::Unverified,
        run::Identity::Known(id) if id == recorded => StopPlan::Signal,
        run::Identity::Known(_) | run::Identity::Gone => StopPlan::Gone,
        run::Identity::Unknown => StopPlan::Unverified,
    }
}

/// Pára o agente e espera ele sair — uma última escrita depois de desfazer passaria —; ainda vivo em 10 s, mata sem
/// escolha. Só sinaliza com a identidade conferida agora; `false` = não deu para conferir ou ele sobreviveu à força (quem
/// chama avisa e desfaz mesmo assim). Bloqueia: só fora da janela.
pub(crate) fn stop_agent_process(pid: u32, started: &str) -> bool { stop_process(pid, started, None, "agente") }

/// O "Parar" do script de instalação: a mesma parada conferida do agente, com o grupo (Linux) ou a árvore (Windows).
fn stop_script(pid: u32, started: &str) -> bool { stop_process(pid, started, None, "script") }

fn stop_process(pid: u32, started: &str, signalled: Option<&AtomicBool>, what: &str) -> bool {
    match stop_plan(started, &run::read_identity(pid)) {
        StopPlan::Gone => {
            crate::log_line(&format!("assistente: {what} {pid} já não existe ou o número é de outro processo; nenhum sinal enviado"));
            return true;
        }
        StopPlan::Unverified => {
            crate::log_line(&format!("assistente: {what} {pid} sem identidade conferida; não foi parado"));
            return false;
        }
        StopPlan::Signal => {}
    }
    if let Some(signalled) = signalled { signalled.store(true, Ordering::SeqCst); }
    run::stop(pid, started);
    let left = match wait_gone(pid, started, Duration::from_secs(10)) {
        Left::Alive => { run::kill(pid, started); wait_gone(pid, started, Duration::from_secs(3)) }
        left => left,
    };
    match left {
        Left::Alive => { crate::log_line(&format!("assistente: {what} {pid} não saiu nem morto")); sweep_group(pid); false }
        Left::Exited => { sweep_group(pid); true }
        // Número reaproveitado: um grupo com ele já não é o do agente (o do agente sumiu antes de o número voltar).
        Left::Replaced => true,
    }
}

/// O líder conferido saiu, mas um comando dele pode seguir no grupo e escrever na pasta depois de desfeita. Enquanto o
/// grupo tem membros, o número dele não volta a ser usado: ainda é o grupo do agente. Só para líder conferido.
pub(crate) fn sweep_group(pid: u32) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while run::group_alive(pid) && Instant::now() < deadline {
        run::kill_group(pid);
        std::thread::sleep(Duration::from_millis(100));
    }
    if run::group_alive(pid) { crate::log_line(&format!("assistente: grupo {pid} ainda vivo")); }
}

/// Pára (se ainda roda) e desfaz. O `bool` diz que o agente não pôde ser parado: a pasta é desfeita mesmo assim, e a
/// anotação fica para a próxima abertura parar e desfazer de novo.
fn stop_and_restore(pid: Option<u32>, started: &str, snapshot: Option<repo::Snapshot>) -> (Option<repo::Restored>, bool) {
    let not_stopped = pid.is_some_and(|pid| !stop_agent_process(pid, started));
    (snapshot.map(|snapshot| finish_restore(snapshot, not_stopped)), not_stopped)
}

/// O agente subiu mas ninguém o acompanha mais (assistente fechado enquanto subia). Sem tela que mostre a falha da
/// parada, ela fica no log.
fn abandon_started(started: Started) {
    let Started { snapshot, pid, started, output } = started;
    drop(output);
    let (_, not_stopped) = stop_and_restore(Some(pid), &started, Some(snapshot));
    if not_stopped { crate::log_line(&format!("assistente: setup_agent_abandoned_not_stopped: agente {pid} sobreviveu à parada")); }
}

/// O que a abertura fez com um conserto interrompido; mostrado até a pessoa fechar o aviso.
pub(crate) struct Recovery {
    pub(super) restored: repo::Restored,
    /// O agente que sobrou não pôde ser parado (sem identidade).
    pub(super) not_stopped: bool,
    /// Aberto sozinho com a pasta já seguindo em frente (ou anotação de mais de um dia): nada foi desfeito.
    pub(super) skipped: bool,
    /// Aberto pelo menu com a pasta já seguindo em frente: nada foi desfeito, e estes são os arquivos que "Desfazer mesmo
    /// assim" voltaria (a anotação fica até a pessoa escolher); `Err` = a lista não pôde ser lida.
    pub(super) offer: Option<Result<Vec<String>, String>>,
}

/// Quem pediu a recuperação de um conserto interrompido.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Recover {
    /// O app abriu sozinho ao iniciar: pasta adiante ou anotação velha não se desfaz, arquiva.
    Launch,
    /// Aberto pelo menu: pasta adiante não se desfaz sozinha, oferece o botão.
    Menu,
    /// "Desfazer mesmo assim": desfaz o que houver.
    Anyway,
}

/// Arquiva a anotação e registra: o assistente deixa de abrir sozinho por causa dela.
fn archive_annotation(dir: &Path, why: &str) {
    match repo::archive_at(dir) {
        Some(to) => crate::log_line(&format!("assistente: anotação do conserto arquivada ({why}): {}", to.display())),
        None => crate::log_line(&format!("assistente: anotação do conserto não arquivada ({why})")),
    }
}

/// O app caiu com o agente rodando: pára quem sobrou e devolve a pasta pela anotação. Aberto sozinho na abertura do app,
/// não desfaz uma pasta que já seguiu em frente nem uma anotação velha: arquiva e avisa. Pelo menu, pasta adiante também
/// não se desfaz sozinha (voltaria uma atualização): avisa com a lista e espera "Desfazer mesmo assim". A segunda
/// restauração que falha também arquiva, para o assistente não abrir a cada início sem saída.
fn recover_agent_edits(mode: Recover) -> Option<Recovery> {
    let dir = run::state_dir()?;
    let snapshot = repo::load_at(&dir)?;
    let (pid, started) = (snapshot.agent_pid, snapshot.agent_started.clone());
    if mode == Recover::Launch && (repo::stale(&snapshot) || repo::moved_on(&snapshot)) {
        let not_stopped = pid.is_some_and(|pid| !stop_agent_process(pid, &started));
        archive_annotation(&dir, "a pasta mudou depois do agente ou a anotação é velha");
        return Some(Recovery { restored: repo::Restored::default(), not_stopped, skipped: true, offer: None });
    }
    if mode == Recover::Menu && repo::moved_on(&snapshot) {
        let not_stopped = pid.is_some_and(|pid| !stop_agent_process(pid, &started));
        return Some(Recovery { restored: repo::Restored::default(), not_stopped, skipped: true, offer: Some(repo::pending_changes(&snapshot)) });
    }
    let mut kept = snapshot.clone();
    let (restored, not_stopped) = stop_and_restore(pid, &started, Some(snapshot));
    let restored = restored?;
    if !restored.errors.is_empty() {
        kept.recover_failures += 1;
        if kept.recover_failures >= 2 { archive_annotation(&dir, "segunda restauração com erro"); }
        else if let Err(e) = repo::save_at(&dir, &kept) { crate::log_line(&format!("assistente: anotação sem contagem: {e}")); }
    }
    Some(Recovery { restored, not_stopped, skipped: false, offer: None })
}

/// A seção do conserto no relatório: comandos, explicação, o diff do que foi desfeito e as notas.
fn agent_section(run: &AgentRun, restored: &repo::Restored, recheck: report::Recheck) -> report::AgentSection {
    let name = run.agent.name();
    let mut notes = report::restore_notes(restored.head_moved.as_ref(), &restored.errors, run.timed_out);
    // Quem lê o relatório precisa saber que o agente pode ter gravado na pasta depois de desfeita.
    if run.not_stopped { notes.push(tr("setup_agent_not_stopped")); }
    report::AgentSection { agent: name.to_owned(), commands: run.transcript.commands.clone(),
        explanation: run.transcript.explanation.clone().unwrap_or_else(|| tr("setup_agent_no_explanation").replace("{agente}", name)),
        diff: restored.diff.clone(), notes, recheck }
}

/// O assistente rodando suspende a procura e a troca do app (`update.rs`).
fn suspend_updates(on: bool, cx: &mut App) {
    if let Some(updater) = cx.try_global::<crate::update::Handle>().map(|handle| handle.0.clone()) {
        updater.update(cx, |updater, cx| updater.set_suspended(on, cx));
    }
}

impl SetupWizard {
    /// `at_launch`: o app abriu sozinho ao iniciar (a recuperação de um conserto interrompido fica mais cautelosa).
    /// `name`: o nome que o Hangar daqui já tem.
    pub(super) fn new(hangar: WeakEntity<Hangar>, runtime: tokio::runtime::Handle, origin: Origin, at_launch: bool, name: Option<String>,
        window: &mut Window, cx: &mut Context<Self>) -> Self {
        let password = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(tr("setup_password_field")));
        let confirm = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(tr("setup_password_confirm")));
        let subscriptions = vec![cx.subscribe(&password, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&confirm, |_, _, _: &InputEvent, cx| cx.notify())];
        // Pedidos de senha do `--askpass` chegam pela instância única; cada um entra por um update novo.
        let (askpass_tx, askpass_rx) = async_channel::unbounded::<AskpassRequest>();
        crate::single_instance::serve_askpass(Some(askpass_tx));
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(request) = askpass_rx.recv().await {
                if this.update_in(cx, |w, window, cx| w.on_askpass(request, window, cx)).is_err() { break; }
            }
        }).detach();
        let (mode, dest) = local::fresh_here();
        let machine = connect::machine_label(&name.or_else(super::super::invite::computer_name).unwrap_or_default());
        let link = AccountLink { form: Some(connect::LinkForm::new(machine, Self::submit_link, window, cx)), ..AccountLink::default() };
        let mut wizard = Self {
            hangar, runtime, exe: std::env::current_exe().ok(), mode, dest, located: false,
            agents: vec!["claude"], agents_touched: false, installed: Vec::new(), access: Access::default(), password_mode: PasswordMode::Generate,
            password, confirm, precheck: None, pkg: None, started: false, preparing: None,
            git_ready: false, bootstrap: None, token: None, runs: Runs::default(), check_tail: None, install_tail: None, records: (None, None),
            polling: false, finished: false, failure: None,
            report: None, report_about: None, report_gen: 0, send: true, outbox: Outbox::default(), send_requested: Vec::new(), refreshing: false,
            agents_ready: Vec::new(), agent: None, agent_runs: 0, report_base: None, report_secrets: Vec::new(), fix_sent: None, recovered: None,
            recovering: true,
            fix_mouse_wheel: false, vault: Vault::default(), waiting: Vec::new(), prompt: None, after_password: None,
            opened_link: None, app_copy: None, connection: None, connect_later: false, resumed_ended: false, viewing: Screen::Choices(Question::Agents), details_open: false, report_open: false, slide: 0,
            slide_at: super::screens::clock(), sliding: false, ring: super::screens::Tween::default(), celebration: super::screens::Celebration::default(),
            install_since: None, link, phone: None, account: None, account_ready: false, folders: None, folder: Folders::default(),
            qr: Qr::Idle, run_gen: 0, tailscale_running: false, tailscale_checking: false, ticks: 0,
            last_news: None, stall_shown: false, stopping: None, elevated: None, restart_after_elevated: false, elevated_busy: false, resume_choice: false,
            launched_here: false, poll_gen: 0, https_ack: false,
            focus: cx.focus_handle(), window: window.window_handle(), _subscriptions: subscriptions,
        };
        wizard.recover(if at_launch { Recover::Launch } else { Recover::Menu }, cx);
        match origin {
            Origin::Entry(install) => { wizard.apply_install(install); wizard.located = true; }
            Origin::Menu => {}
            Origin::Resume(state) => wizard.resume(state, window, cx),
        }
        let demo_fixture = {
            #[cfg(debug_assertions)]
            {
                let mode = std::env::var("HANGAR_SETUP_DEMO").unwrap_or_default();
                !mode.is_empty() && mode != "1" && !mode.starts_with("start")
            }
            #[cfg(not(debug_assertions))]
            { false }
        };
        if !wizard.started && !demo_fixture { wizard.recheck(window, cx); }
        #[cfg(debug_assertions)]
        wizard.apply_demo_screen(window, cx);
        wizard.focus.focus(window, cx);
        wizard
    }

    /// O app caiu no meio de um conserto: pára o agente que sobrou e devolve a pasta, fora da thread da janela, e avisa.
    fn recover(&mut self, mode: Recover, cx: &mut Context<Self>) {
        self.recovering = true;
        let recovery = cx.background_executor().spawn(async move { recover_agent_edits(mode) });
        cx.spawn(async move |this, cx| {
            let recovered = recovery.await;
            let _ = this.update(cx, |w, cx| {
                w.recovering = false;
                w.recovered = recovered.filter(|r| r.skipped || r.not_stopped || !r.restored.changed.is_empty()
                    || !r.restored.errors.is_empty() || r.restored.head_moved.is_some());
                cx.notify();
            });
        }).detach();
    }

    /// "Desfazer mesmo assim" do aviso de pasta adiante. Com um agente novo chamado, a anotação já é a dele: não mexe.
    pub(super) fn undo_anyway(&mut self, cx: &mut Context<Self>) {
        if self.agent.is_some() || self.recovering || !self.recovered.as_ref().is_some_and(|r| r.offer.is_some()) { return; }
        self.recovered = None;
        self.recover(Recover::Anyway, cx);
        cx.notify();
    }

    /// A pasta achada decide onde roda e se a senha do celular já existe ("senha atual mantida").
    fn apply_install(&mut self, install: Option<LocalInstall>) {
        (self.mode, self.dest) = install.as_ref().map(|i| (i.mode, i.dir.clone())).unwrap_or_else(local::fresh_here);
        // A procura roda com a tela aberta: a senha que a pessoa já começou a escolher só cede à que está instalada.
        if install.as_ref().is_some_and(|i| i.token.is_some()) { self.password_mode = PasswordMode::Keep; }
    }

    /// Reabrir no meio: as escolhas vêm do `state.json`, o andamento do arquivo de cada execução, lido do começo.
    fn resume(&mut self, state: SetupState, window: &mut Window, cx: &mut Context<Self>) {
        self.agents = state.options.agents.iter().filter_map(|a| system::AGENTS.iter().find(|(id, _)| id == a).map(|(id, _)| *id)).collect();
        self.agents_touched = true;
        self.access = state.options.access;
        // Só a conferência começou: a senha do celular escolhida morava na memória e o `--check` não a grava. Para a conferência
        // e volta à tela 1 sem começar, para a pessoa escolher a senha de novo.
        let Some(install) = state.install else {
            // Sem hora de início guardada o pid pode já ser de outro processo: não mata.
            if let Some(record) = state.check.filter(|r| !r.started.is_empty()) {
                cx.background_executor().spawn(async move { run::stop(record.pid, &record.started) }).detach();
            }
            run::clear_state();
            // Nada foi instalado, e a pasta guardada pode já não ser a instalação: o `recheck` procura de novo.
            return;
        };
        (self.mode, self.dest) = (state.mode, state.dest);
        self.located = true;
        let (install_pid, install_started) = (install.pid, install.started.clone());
        // O passo 0 já gravou a senha do celular: nunca uma senha nova no meio.
        self.password_mode = PasswordMode::Keep;
        (self.started, self.git_ready, self.precheck) = (true, true, Some(Vec::new()));
        self.vault = Vault::new(state.askpass_code);
        if let Some(record) = state.check {
            self.check_tail = Some(Tail::new(record.log.clone()));
            self.runs.check = Some(Progress::default());
            self.records.0 = Some(record);
        }
        self.install_tail = Some(Tail::new(install.log.clone()));
        self.runs.install = Some(Progress::default());
        self.records.1 = Some(install);
        self.bootstrap = run::state_dir().map(|dir| dir.join(run::bootstrap_name(cfg!(windows)))).filter(|p| p.is_file());
        self.read_tails(false);
        self.resumed_ended = self.runs.end().is_some();
        // O "demorando" conta da última escrita no arquivo, não da hora em que o app reabriu.
        let logs = [self.records.0.as_ref(), self.records.1.as_ref()].into_iter().flatten()
            .filter_map(|r| std::fs::metadata(&r.log).and_then(|m| m.modified()).ok()).max();
        self.last_news = Some(logs.unwrap_or_else(SystemTime::now));
        // O tempo que falta conta do começo de verdade: a criação do primeiro arquivo da execução.
        self.install_since = [self.records.0.as_ref(), self.records.1.as_ref()].into_iter().flatten()
            .filter_map(|r| std::fs::metadata(&r.log).and_then(|m| m.created()).ok()).min();
        self.go(self.frontier_now(), cx);
        suspend_updates(true, cx);
        self.start_poll(window, cx);
        // Com o FIM no arquivo, ou sem hora de início gravada, a identidade de agora não muda a decisão.
        if self.resumed_ended || install_started.is_empty() {
            return self.apply_resume(resume_plan(&install_started, self.resumed_ended, &run::Identity::Unknown), cx);
        }
        // No Windows a leitura abre um PowerShell: fora da janela, e a pergunta só aparece para o mesmo processo vivo.
        let task = cx.background_executor().spawn(async move { run::read_identity(install_pid) });
        cx.spawn(async move |this, cx| {
            let now = task.await;
            let _ = this.update(cx, |w, cx| {
                // "Parar", uma falha ou outra execução chegaram antes: a resposta já não é desta.
                let same = w.records.1.as_ref().is_some_and(|r| r.pid == install_pid && r.started == install_started);
                if !same || !w.is_running() || w.stopping.is_some() { return; }
                let plan = resume_plan(&install_started, w.runs.end().is_some(), &now);
                w.apply_resume(plan, cx);
            });
        }).detach();
    }

    fn apply_resume(&mut self, plan: ResumePlan, cx: &mut Context<Self>) {
        match plan {
            ResumePlan::Follow => {}
            ResumePlan::Ask => self.resume_choice = true,
            ResumePlan::Gone => {
                self.read_tails(true);
                self.resumed_ended = self.runs.end().is_some();
                if !self.resumed_ended {
                    let screen = self.frontier_now();
                    self.go(screen, cx);
                    self.fail(Failure::app(None, tr("setup_failure_interrupted"), screen), cx);
                }
            }
        }
        cx.notify();
    }

    pub(super) fn view(&self) -> View<'_> {
        View { started: self.started, precheck_blocked: self.precheck.as_deref().is_some_and(precheck::blocked), access: self.access,
            agents: &self.agents, runs: &self.runs, failed_at: self.failure.as_ref().map(|f| f.screen), connect_ready: self.link.ready(),
            connect_deferred: self.link.deferred, phone: self.phone, account: self.account, account_ready: self.account_ready,
            folders: self.folders, folders_ready: self.folder.ready() }
    }

    fn frontier_now(&self) -> Screen { flow::frontier(flow::steps(self.access), &self.view()) }

    pub(super) fn password_problem(&self, cx: &App) -> Option<PasswordProblem> {
        flow::phone_password(&self.password_mode, &self.password.read(cx).value(), &self.confirm.read(cx).value()).err()
    }

    pub(super) fn can_start(&self, cx: &App) -> bool {
        !self.agents.is_empty() && self.password_problem(cx).is_none() && self.precheck.as_deref().is_some_and(|rows| !precheck::blocked(rows))
    }

    /// Começou e ainda não acabou nem falhou: fechar a janela não pode soltar o canal da senha nem religar a atualização.
    pub(super) fn is_running(&self) -> bool { self.started && !self.finished && self.failure.is_none() }

    fn options(&self) -> Options {
        Options { agents: self.agents.iter().map(|a| a.to_string()).collect(), access: self.access, fix_mouse_wheel: self.fix_mouse_wheel }
    }

    pub(super) fn recheck(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.precheck = None;
        let (locate, mode, dest) = (!self.located, self.mode, self.dest.clone());
        let (done, result) = tokio::sync::oneshot::channel();
        self.runtime.spawn(async move {
            let install = if locate { tokio::task::spawn_blocking(local::find_install).await.ok().flatten() } else { None };
            // Achado nada, `prechecked` volta ao destino de máquina nova, que é o que já está em `mode`/`dest`.
            let (mode, dest) = install.as_ref().map(|i| (i.mode, i.dir.clone())).unwrap_or((mode, dest));
            let facts = precheck::gather(dest, mode == local::Mode::Package).await;
            let installed = tokio::task::spawn_blocking(|| system::installed_agents(&system::refreshed_path())).await.unwrap_or_default();
            let _ = done.send((locate.then_some(install), facts, installed));
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok((install, facts, installed)) = result.await else { return };
            let _ = this.update_in(cx, |w, window, cx| w.prechecked(install, facts, installed, window, cx));
        }).detach();
        cx.notify();
    }

    fn prechecked(&mut self, install: Option<Option<LocalInstall>>, facts: precheck::Facts, installed: Vec<&'static str>,
        window: &mut Window, cx: &mut Context<Self>) {
        if let Some(install) = install { self.apply_install(install); self.located = true; }
        self.pkg = facts.pkg;
        self.precheck = Some(precheck::rows(&facts));
        self.installed = installed;
        if !self.agents_touched { self.agents = flow::default_agents(&self.installed); }
        // Só para provar telas sem mouse: `HANGAR_SETUP_DEMO=start` (só Wi-Fi) ou `start-fora` (com a Tailscale).
        let demo = std::env::var("HANGAR_SETUP_DEMO").unwrap_or_default();
        if demo.starts_with("start") && !self.started {
            self.access = if demo == "start-fora" { Access::Tailscale } else { Access::Home };
            if self.can_start(cx) { self.start(window, cx); }
        }
        cx.notify();
    }

    /// As escolhas ficam livres antes de começar e depois de uma falha ou de parar (`choices_editable`).
    pub(super) fn toggle_agent(&mut self, id: &'static str, cx: &mut Context<Self>) {
        if !self.choices_editable() { return; }
        self.agents = flow::toggle_agent(&self.agents, id);
        self.agents_touched = true;
        cx.notify();
    }

    pub(super) fn set_access(&mut self, access: Access, cx: &mut Context<Self>) {
        if self.choices_editable() { self.switch_access(access); cx.notify(); }
    }

    /// A etapa de acesso de fora some da lateral no Wi-Fi de casa: a falha e a tela que estavam nela vão para onde se vê.
    fn switch_access(&mut self, access: Access) {
        self.access = access;
        let list = flow::screens(access);
        if let Some(failure) = self.failure.as_mut().filter(|f| !list.contains(&f.screen)) { failure.screen = Screen::Choices(Question::Summary); }
        if !list.contains(&self.viewing) { self.viewing = self.frontier_now(); }
    }

    pub(super) fn set_password_mode(&mut self, mode: PasswordMode, cx: &mut Context<Self>) {
        if !self.started && self.password_mode != PasswordMode::Keep { self.password_mode = mode; cx.notify(); }
    }

    pub(super) fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.started || !self.can_start(cx) { return; }
        let before = self.frontier_now();
        self.token = flow::phone_password(&self.password_mode, &self.password.read(cx).value(), &self.confirm.read(cx).value()).ok().flatten();
        self.started = true;
        self.install_since = Some(SystemTime::now());
        self.vault = Vault::new(askpass::new_code());
        suspend_updates(true, cx);
        self.continue_start(window, cx);
        self.follow(before, cx);
    }

    /// Cada pedaço antes do script termina chamando de novo: git → bootstrap → conferência.
    fn continue_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.failure.is_some() { return; }
        if !self.git_ready && self.precheck.as_deref().is_some_and(precheck::needs_git) {
            if !cfg!(windows) && self.vault.password().is_none() {
                self.after_password = Some(AfterPassword::InstallGit);
                return self.open_password_prompt(tr("setup_sudo_reason").replace("{motivo}", &tr("setup_sudo_reason_git")), window, cx);
            }
            return self.install_git(window, cx);
        }
        if self.bootstrap.is_none() { return self.download(window, cx); }
        self.launch(Kind::Check, window, cx);
    }

    fn install_git(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preparing = Some(tr("setup_git_installing"));
        let (pkg, password) = (self.pkg, self.vault.password().map(str::to_owned));
        let (done, result) = tokio::sync::oneshot::channel();
        self.runtime.spawn_blocking(move || { let _ = done.send(precheck::install_git(pkg, password.as_deref())); });
        cx.spawn_in(window, async move |this, cx| {
            let outcome = result.await.unwrap_or_else(|_| Err(String::new()));
            let _ = this.update_in(cx, |w, window, cx| match outcome {
                Ok(()) => {
                    w.git_ready = true;
                    w.preparing = None;
                    if let Some(row) = w.precheck.iter_mut().flatten().find(|r| r.check == Check::Git) { row.ok = true; }
                    w.continue_start(window, cx);
                }
                Err(why) => w.fail(Failure::app(None, format!("{}\n{why}", tr("setup_git_failed")), Screen::Install), cx),
            });
        }).detach();
        cx.notify();
    }

    fn download(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preparing = Some(tr("setup_prepare_downloading"));
        let dir = run::state_dir();
        let (done, result) = tokio::sync::oneshot::channel();
        self.runtime.spawn(async move {
            let fetched = match dir { Some(dir) => run::fetch_bootstrap(&dir, cfg!(windows)).await, None => Err("APPDATA/XDG_CONFIG_HOME".into()) };
            let _ = done.send(fetched);
        });
        cx.spawn_in(window, async move |this, cx| {
            let fetched = result.await.unwrap_or_else(|_| Err(String::new()));
            let _ = this.update_in(cx, |w, window, cx| match fetched {
                Ok(path) => { w.bootstrap = Some(path); w.continue_start(window, cx); }
                Err(why) => w.fail(Failure::app(None, tr("setup_failure_download").replace("{erro}", &why), Screen::Install), cx),
            });
        }).detach();
        cx.notify();
    }

    /// Linux: o atalho do askpass ao lado do `state.json`, e o código desta instalação no ambiente.
    fn askpass_env(&self) -> Option<(PathBuf, String)> {
        if cfg!(windows) { return None; }
        let wrapper = askpass::write_wrapper(&run::state_dir()?, self.exe.as_ref()?).ok()?;
        Some((wrapper, self.vault.code().to_owned()))
    }

    fn launch(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bootstrap) = self.bootstrap.clone() else { return };
        let log = run::log_path(kind);
        let launch = run::Launch { kind, bootstrap, mode: self.mode, dest: self.dest.clone(), options: self.options(), log: log.clone(), token: self.token.clone(),
            askpass: self.askpass_env() };
        match run::spawn(&launch) {
            Ok(pid) => {
                // A hora de início chega do fundo (`learn_identity`): no Windows ela abre um PowerShell.
                let record = RunRecord { kind, log: log.clone(), pid, started: String::new() };
                match kind {
                    Kind::Check => { self.runs.check = Some(Progress::default()); self.check_tail = Some(Tail::new(log)); self.records.0 = Some(record); }
                    Kind::Install => { self.runs.install = Some(Progress::default()); self.install_tail = Some(Tail::new(log)); self.records.1 = Some(record); }
                }
                self.preparing = None;
                (self.launched_here, self.last_news, self.stall_shown) = (true, Some(SystemTime::now()), false);
                // A roda do mouse é consertada uma vez: a próxima tentativa não fecha as sessões de novo sem perguntar.
                if kind == Kind::Install { self.fix_mouse_wheel = false; }
                self.save_state();
                self.learn_identity(pid, cx);
                if !self.polling { self.start_poll(window, cx); }
            }
            Err(why) => self.fail(Failure::app(None, tr("setup_failure_start").replace("{erro}", &why), Screen::Install), cx),
        }
        cx.notify();
    }

    fn save_state(&self) {
        let state = SetupState { mode: self.mode, dest: self.dest.clone(), options: self.options(), askpass_code: self.vault.code().to_owned(),
            check: self.records.0.clone(), install: self.records.1.clone() };
        if let Err(error) = run::save_state(&state) { crate::log_line(&format!("assistente: state.json não gravado: {error}")); }
    }

    /// Lê a hora de início do processo fora da thread da janela e a grava no registro e no `state.json`.
    fn learn_identity(&self, pid: u32, cx: &mut Context<Self>) {
        let task = cx.background_executor().spawn(async move { run::read_identity(pid) });
        cx.spawn(async move |this, cx| {
            // Gone/Unknown ficam para a verificação da cadência Quiet, que tenta de novo.
            if let run::Identity::Known(id) = task.await { let _ = this.update(cx, |w, _| w.set_started(pid, id)); }
        }).detach();
    }

    fn set_started(&mut self, pid: u32, started: String) {
        for record in [self.records.0.as_mut(), self.records.1.as_mut()].into_iter().flatten() {
            if record.pid == pid { record.started = started.clone(); }
        }
        self.save_state();
    }

    /// Pid e hora de início da execução que anda: a instalação, quando já começou.
    pub(super) fn active_run(&self) -> Option<(u32, String)> {
        self.records.1.as_ref().or(self.records.0.as_ref()).map(|r| (r.pid, r.started.clone()))
    }

    /// ponytail: lê na thread da janela, até 1 MiB por volta (`tail::READ_CAP`). Mover para o executor de fundo se pesar.
    /// `last`: o processo morreu, então o pedaço sem `\n` no fim do arquivo também é uma linha (um FIM sem quebra).
    fn read_tails(&mut self, last: bool) -> bool {
        let mut grew = false;
        for (tail, progress) in [(&mut self.check_tail, &mut self.runs.check), (&mut self.install_tail, &mut self.runs.install)] {
            let (Some(tail), Some(progress)) = (tail.as_mut(), progress.as_mut()) else { continue };
            // Arquivo ainda não criado: tenta na próxima volta.
            if let Ok(lines) = if last { tail.read_final() } else { tail.read_new() } {
                grew |= !lines.is_empty();
                for line in &lines { progress.feed(line); }
            }
        }
        grew
    }

    fn start_poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.polling = true;
        self.poll_gen += 1;
        let generation = self.poll_gen;
        cx.spawn_in(window, async move |this, cx| {
            let mut quiet = 0u32;
            loop {
                cx.background_executor().timer(POLL_EVERY).await;
                let Ok(watch) = this.update_in(cx, |w, window, cx| w.tick(generation, window, cx)) else { return };
                match watch {
                    Watch::Stop => return,
                    Watch::Grew => quiet = 0,
                    Watch::Quiet(pid, started, ours) => {
                        quiet += 1;
                        if quiet % QUIET_CHECKS != 0 { continue; }
                        // A identidade lê o /proc (Linux) ou abre o PowerShell (Windows): fora da thread da janela.
                        // Só a prova é morte (`run::gone`): leitura que falhou mantém o script vivo, e o "demorando" dá a saída.
                        // Sem hora de início guardada, só o lançado nesta abertura a aprende: `Known` a guarda, `Gone` é o fim.
                        let (alive, learned) = cx.background_executor().spawn(async move {
                            if !started.is_empty() { return (!run::gone(pid, &started), None); }
                            if !ours { return (false, None); }
                            match run::read_identity(pid) {
                                run::Identity::Known(id) => (true, Some(id)),
                                run::Identity::Gone => (false, None),
                                run::Identity::Unknown => (true, None),
                            }
                        }).await;
                        if let Some(id) = learned && this.update(cx, |w, _| w.set_started(pid, id)).is_err() { return; }
                        if !alive && this.update(cx, |w, cx| w.process_gone(generation, cx)).is_err() { return; }
                    }
                }
            }
        }).detach();
    }

    fn tick(&mut self, generation: u64, window: &mut Window, cx: &mut Context<Self>) -> Watch {
        if !self.polling || generation != self.poll_gen { return Watch::Stop; }
        let before = self.frontier_now();
        let grew = self.read_tails(false);
        if grew { self.last_news = Some(SystemTime::now()); }
        if self.runs.latest().is_some_and(Progress::mismatch) {
            if let Some((pid, started)) = self.active_run() {
                // Sem identidade guardada não há o que conferir: nenhum sinal, o script termina sozinho.
                if started.is_empty() {
                    crate::log_line(&format!("assistente: versão diferente; script {pid} sem identidade guardada, nenhum sinal enviado"));
                } else {
                    // `stop` confere a identidade e, no Windows, roda o `taskkill`: fora da thread da janela.
                    cx.background_executor().spawn(async move { run::stop(pid, &started); }).detach();
                }
            }
            self.fail(Failure::app(Some("versao-diferente"), tr("setup_failure_protocol"), before), cx);
            return Watch::Stop;
        }
        self.open_new_link(cx);
        self.ticks = self.ticks.wrapping_add(1);
        if self.ticks % 8 == 0 { self.watch_tailscale(cx); }
        if self.runs.install.is_none() {
            match self.runs.check.as_ref().and_then(|p| p.end) {
                Some(End::Ok | End::Pending) => {
                    self.settle_mode();
                    self.launch(Kind::Install, window, cx);
                    self.follow(before, cx);
                    return Watch::Grew;
                }
                Some(End::Failed) => {
                    if let Some(failure) = self.runs.check.as_ref().map(|p| Failure::from_progress(p, Screen::Install)) { self.fail(failure, cx); }
                    return Watch::Stop;
                }
                None => {}
            }
        } else if self.runs.end().is_some() {
            self.finish(window, cx);
            self.follow(before, cx);
            return Watch::Stop;
        }
        self.follow(before, cx);
        let stall = self.stall_now();
        if stall != self.stall_shown { self.stall_shown = stall; cx.notify(); }
        if grew { cx.notify(); return Watch::Grew; }
        let ours = self.launched_here;
        self.active_run().map_or(Watch::Stop, |(pid, started)| Watch::Quiet(pid, started, ours))
    }

    /// Nada novo há `STALL_AFTER` com o script de pé; a janela de senha aberta é a pessoa, não o script, que está demorando.
    fn stall_now(&self) -> bool {
        self.is_running() && self.stopping.is_none() && self.prompt.is_none() && self.waiting.is_empty() && self.active_run().is_some()
            && self.last_news.is_some_and(|last| stalled(last, SystemTime::now()))
    }

    /// O item que está andando na execução de agora: o que o "demorando" nomeia.
    pub(super) fn stalled_item(&self) -> Option<&ItemRow> { self.runs.latest().and_then(Progress::doing_item) }

    pub(super) fn skip_offer(&self) -> Option<Skip> { skip_for(&self.stalled_item()?.id, self.access, &self.agents) }

    pub(super) fn wait_more(&mut self, cx: &mut Context<Self>) {
        (self.last_news, self.stall_shown) = (Some(SystemTime::now()), false);
        cx.notify();
    }

    /// "Pular por agora": troca a escolha que o item parado representa, pára o script e roda de novo sem ela.
    pub(super) fn skip_stalled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(skip) = self.skip_offer() else { return };
        match skip {
            Skip::Outside => self.switch_access(Access::Connect),
            Skip::Agent(id) => { self.agents.retain(|a| *a != id); self.agents_touched = true; }
        }
        self.stop_run(AfterStop::Rerun, window, cx);
    }

    /// "Parar": a árvore inteira do script sai (no Linux o grupo do `setsid`; no Windows o `taskkill /T`), fora da janela, e
    /// só então vem `after`. O filho elevado do Windows não morre com a árvore: sobrando, "Tentar de novo" espera por ele.
    pub(super) fn stop_run(&mut self, after: AfterStop, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_running() || self.stopping.is_some() { return; }
        let Some((pid, started)) = self.active_run() else { return };
        let ours = self.launched_here;
        (self.stopping, self.polling, self.resume_choice, self.stall_shown) = (Some(after), false, false, false);
        // O script morre sem a senha que pediu.
        for request in self.waiting.drain(..) { let _ = request.reply.send(None); }
        self.close_prompt(cx);
        let task = cx.background_executor().spawn(async move {
            // Lançado agora e ainda sem hora de início lida: o pid é o que o app acabou de abrir.
            let started = if started.is_empty() && ours { run::identity(pid).unwrap_or_default() } else { started };
            let stopped = stop_script(pid, &started);
            // Sem o arquivo do elevado não há o que conferir: no Windows a conferência abriria um PowerShell à toa. Conferência
            // sem resposta não prova que ele saiu: fica a trava com o número do arquivo, e o "Encerrar" confere de novo.
            (stopped, run::elevated_pid_file().exists().then(|| run::elevated_alive(&started).unwrap_or_else(|_| run::elevated_recorded())).flatten())
        });
        cx.spawn_in(window, async move |this, cx| {
            let (stopped, elevated) = task.await;
            let _ = this.update_in(cx, |w, window, cx| w.stopped_run(stopped, elevated, window, cx));
        }).detach();
        cx.notify();
    }

    fn stopped_run(&mut self, stopped: bool, elevated: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(after) = self.stopping.take() else { return };
        // O que o script escreveu até sair entra em "Ver detalhes" e no relatório.
        self.read_tails(true);
        let screen = self.frontier_now();
        if let Some(pid) = elevated {
            (self.elevated, self.restart_after_elevated) = (Some(pid), matches!(after, AfterStop::Restart));
            self.fail(Failure::app(Some("parado"), tr("setup_stop_elevated_alive"), screen), cx);
            if let Some(failure) = self.failure.as_mut() { failure.fixes = vec![Fix::StopElevated]; }
            return;
        }
        match after {
            // Sem a identidade conferida nada foi sinalizado: se ele segue vivo, a trava do instalador avisa na próxima tentativa.
            _ if !stopped => self.fail(Failure::app(Some("parado"), tr("setup_stop_not_confirmed"), screen), cx),
            AfterStop::Rerun => self.rerun(window, cx),
            AfterStop::Restart => self.restart_fresh(window, cx),
            AfterStop::Fail { stalled } => {
                self.fail(Failure::app(Some("parado"), tr("setup_code_parado"), screen), cx);
                // Parar algo que andava é escolha da pessoa, não defeito: o relatório só sai se ela marcar.
                if !stalled { self.send = false; }
            }
        }
    }

    /// "Encerrar com permissão de administrador": um UAC, e o painel volta a oferecer "Tentar de novo" quando ele saiu.
    fn stop_elevated(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pid) = self.elevated else { return };
        if std::mem::replace(&mut self.elevated_busy, true) { return; }
        let since = self.active_run().map(|(_, started)| started).unwrap_or_default();
        let task = cx.background_executor().spawn(async move {
            // Confere antes do UAC: saiu sozinho, libera sem pedir nada; o arquivo já aponta outro pid, este não é mais o nosso.
            // Sem resposta da conferência, o UAC segue: o elevado confere o processo como administrador antes de encerrar.
            if let Ok(now) = run::elevated_alive(&since) && now != Some(pid) { return (now, false); }
            let stopped = run::stop_elevated(pid);
            if let Err(why) = &stopped { crate::log_line(&format!("assistente: elevado {pid} não encerrado: {why}")); }
            // A resposta do elevado (saiu ou foi encerrado) prova o fim mesmo com a conferência daqui sem resposta.
            (run::elevated_alive(&since).unwrap_or(if stopped.is_ok() { None } else { Some(pid) }), true)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (still, asked) = task.await;
            let _ = this.update_in(cx, |w, window, cx| {
                (w.elevated_busy, w.elevated) = (false, still);
                if still.is_none() && std::mem::take(&mut w.restart_after_elevated) { return w.restart_fresh(window, cx); }
                let can_drop_agent = w.agents.iter().any(|a| *a != "claude");
                if let Some(failure) = w.failure.as_mut().filter(|f| f.code.as_deref() == Some("parado")) {
                    if still.is_some() { failure.text = tr(if asked { "setup_stop_elevated_failed" } else { "setup_stop_elevated_alive" }); }
                    else { (failure.text, failure.fixes) = (tr("setup_code_parado"), codes::buttons(Some("parado"), can_drop_agent)); }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// O que uma execução deixou e a próxima não herda (`rerun` e `restart_fresh`). A tela do celular volta a pedir: o código
    /// antigo pode ser de outro acesso; o servidor do Connect também é lido de novo.
    fn clear_run(&mut self) {
        (self.failure, self.finished, self.runs) = (None, false, Runs::default());
        (self.check_tail, self.install_tail, self.records) = (None, None, (None, None));
        (self.app_copy, self.connection, self.opened_link, self.connect_later, self.resumed_ended) = (None, None, None, false, false);
        (self.qr, self.tailscale_running, self.phone, self.https_ack, self.report_open) = (Qr::Idle, false, None, false, false);
        self.run_gen += 1;
        (self.link.deferred, self.link.qr_open, self.link.api) = (false, false, None);
        // Repetir a instalação não refaz as etapas que a pessoa já fechou; só a lista de pastas é relida do servidor.
        self.folder = Folders::default();
        self.link.invalidate_local_devices();
        (self.link.machine_pending, self.link.requests, self.link.local_devices) = (false, None, None);
        self.restart_after_elevated = false;
    }

    /// "Parar e recomeçar" depois de parar: nada do que rodou fica, e a tela 1 volta com as escolhas livres.
    fn restart_fresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        run::clear_state();
        self.clear_run();
        (self.account, self.folders) = (None, None);
        (self.started, self.polling, self.resume_choice, self.launched_here, self.bootstrap) = (false, false, false, false, None);
        (self.last_news, self.stall_shown, self.install_since) = (None, false, None);
        (self.token, self.vault, self.git_ready) = (None, Vault::default(), false);
        self.password_mode = if local::read_install(&self.dest).token.is_some() { PasswordMode::Keep } else { PasswordMode::Generate };
        suspend_updates(false, cx);
        self.go(Screen::Choices(Question::Summary), cx);
        self.recheck(window, cx);
    }

    /// `##HANGAR-LINK## tailscale-login`: abre o navegador uma vez por link novo. Com o dublê não abre sozinho (o link é de
    /// mentira); o botão "Entrar na Tailscale" continua abrindo.
    fn open_new_link(&mut self, cx: &mut Context<Self>) {
        let Some(url) = self.runs.latest().and_then(|p| p.link("tailscale-login")).map(str::to_owned) else { return };
        if self.opened_link.as_deref() == Some(url.as_str()) { return; }
        if run::test_bootstrap().is_none() { cx.open_url(&url); }
        self.opened_link = Some(url);
    }

    /// O processo sumiu: lê o que sobrou; sem `##HANGAR-FIM##`, a instalação foi interrompida.
    fn process_gone(&mut self, generation: u64, cx: &mut Context<Self>) {
        // A resposta pode chegar depois de um "Parar" e de outra execução: só vale para a volta que a pediu.
        if !self.polling || generation != self.poll_gen || self.read_tails(false) { return; }
        self.read_tails(true);
        let ended = self.runs.latest().is_none_or(|p| p.end.is_some());
        if !ended { let screen = self.frontier_now(); self.fail(Failure::app(None, tr("setup_failure_interrupted"), screen), cx); }
    }

    /// O que o script deixou instalado vale para o doctor, a conexão e a retomada (`local::settle`).
    fn settle_mode(&mut self) {
        // Antes de qualquer execução o script não instalou nada, e gravar o `state.json` faria o app retomar ao abrir.
        if self.mode != local::Mode::Package || self.records == (None, None) { return; }
        let now = local::settle((self.mode, self.dest.clone()), local::installed_now());
        if now != (self.mode, self.dest.clone()) { (self.mode, self.dest) = now; self.save_state(); }
    }

    pub(super) fn fail(&mut self, mut failure: Failure, cx: &mut Context<Self>) {
        // Antes do relatório: o doctor e o `.env` são os do que ficou instalado.
        self.settle_mode();
        // O relatório da falha anterior que ainda não saiu entra na fila agora: a nova nunca o apaga.
        self.send_before_leaving(cx);
        // Antes do `forget`: a senha de administrador e o código do askpass também são procurados e trocados no relatório.
        let secrets = self.secret_values();
        failure.fixes = codes::buttons(failure.code.as_deref(), self.agents.iter().any(|a| *a != "claude"));
        self.viewing = failure.screen;
        self.failure = Some(failure.clone());
        (self.polling, self.preparing, self.refreshing) = (false, None, false);
        self.vault.forget();
        self.after_password = None;
        for request in self.waiting.drain(..) { let _ = request.reply.send(None); }
        self.close_prompt(cx);
        suspend_updates(false, cx);
        // A reconferência depois do agente falhou: o relatório é o de antes mais o conserto, e sai agora.
        if self.agent.as_ref().is_some_and(|run| run.phase == AgentPhase::Rechecking) {
            let detail = format!("{} {}", failure.code.as_deref().unwrap_or("-"), failure.text);
            self.report_secrets.extend(secrets);
            self.finish_agent(report::Recheck::Failed(detail), cx);
        } else {
            (self.agent, self.fix_sent, self.report_base) = (None, None, None);
            // Guardados para o relatório do conserto, se a pessoa chamar o agente: o cofre já esqueceu.
            self.report_secrets = secrets.clone();
            self.start_report(failure, secrets, cx);
            self.detect_agents(cx);
        }
        cx.notify();
    }

    /// Senha do celular escolhida, a senha de administrador ainda na memória e o código do askpass; o `CP_AUTH_TOKEN` do
    /// `.env` é lido junto com o doctor, fora da thread da janela.
    fn secret_values(&self) -> Vec<String> {
        let mut values: Vec<String> = self.token.iter().cloned().collect();
        values.extend(self.vault.password().map(str::to_owned));
        values.push(self.vault.code().to_owned());
        values
    }

    fn start_report(&mut self, failure: Failure, mut secrets: Vec<String>, cx: &mut Context<Self>) {
        self.report_gen += 1;
        let generation = self.report_gen;
        (self.report, self.send, self.report_open) = (None, true, false);
        self.report_about = Some(failure.clone());
        let logs: Vec<(String, PathBuf)> = [("check", self.records.0.as_ref()), ("install", self.records.1.as_ref())].into_iter()
            .filter_map(|(run, record)| record.map(|r| (run.to_owned(), r.log.clone()))).collect();
        let (mode, dest) = (self.mode, self.dest.clone());
        let about = failure.clone();
        // O doctor leva segundos: fora da thread da janela.
        let task = cx.background_executor().spawn(async move {
            secrets.extend(local::read_install(&dest).token);
            let secrets = report::Secrets::here(secrets);
            let facts = report::Facts { step: failure.screen, code: failure.code.clone(), text: failure.text.clone(),
                system: report::system_line(), app: report::app_line(), doctor: report::doctor(mode, &dest),
                logs: logs.into_iter().map(|(run, path)| (run, report::read_log(&path))).collect() };
            report::compose(&facts, &secrets)
        });
        cx.spawn(async move |this, cx| {
            let text = task.await;
            let _ = this.update(cx, |w, cx| w.report_ready(generation, about, text, cx));
        }).detach();
    }

    /// Entregas feitas enquanto montava saem agora, mesmo que outra falha já esteja na tela.
    fn report_ready(&mut self, generation: u64, about: Failure, text: String, cx: &mut Context<Self>) {
        let (now, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.send_requested).into_iter().partition(|(g, ..)| *g == generation);
        self.send_requested = later;
        for (_, outcome, agent) in now {
            self.dispatch(report::payload(about.screen, about.code.clone(), outcome, agent.map(Agent::id), text.clone()), cx);
        }
        if self.report_gen == generation { self.report = Some(text); }
        self.try_demo_agent(cx);
        cx.notify();
    }

    /// Entrega o relatório da falha na tela ao envio, uma vez, se a caixa está marcada; ainda montando, sai quando ficar
    /// pronto. Depois a caixa trava: a pessoa já saiu do painel. Devolve o id na fila quando saiu agora.
    fn send_report(&mut self, outcome: Outcome, agent: Option<Agent>, cx: &mut Context<Self>) -> Option<u64> {
        let about = self.report_about.take()?;
        let mut sent = None;
        if self.send {
            match self.report.clone() {
                Some(text) => sent = Some(self.dispatch(report::payload(about.screen, about.code.clone(), outcome, agent.map(Agent::id), text), cx)),
                None => self.send_requested.push((self.report_gen, outcome, agent)),
            }
        }
        cx.notify();
        sent
    }

    fn dispatch(&mut self, payload: Payload, cx: &mut Context<Self>) -> u64 {
        let (id, payload) = self.outbox.push(payload);
        self.send_now(id, payload, cx);
        id
    }

    fn send_now(&mut self, id: u64, payload: Payload, cx: &mut Context<Self>) {
        let (done, result) = tokio::sync::oneshot::channel();
        self.runtime.spawn(async move { let _ = done.send(report::send(payload).await); });
        cx.spawn(async move |this, cx| {
            let outcome = result.await.unwrap_or_else(|_| Err(String::new()));
            let ok = outcome.is_ok();
            let auto_clear = this.update(cx, |w, cx| {
                w.outbox.finish(id, outcome);
                // Erro já resolvido ou já fora da tela de instalação: o "Erro enviado" não fica grudado nas telas seguintes.
                if ok && w.failure.is_none() && (w.finished || w.viewing != Screen::Install) {
                    w.outbox.clear_sent();
                    cx.notify();
                    return false;
                }
                cx.notify();
                ok && w.failure.is_none()
            }).unwrap_or(false);
            if auto_clear {
                cx.background_executor().timer(Duration::from_secs(4)).await;
                let _ = this.update(cx, |w, cx| {
                    if w.failure.is_none() { w.outbox.dismiss(id); cx.notify(); }
                });
            }
        }).detach();
        cx.notify();
    }

    /// "Sem agente, sai na hora": na primeira ação da pessoa depois da falha (tentar de novo, um botão da frase, fechar).
    fn send_before_leaving(&mut self, cx: &mut Context<Self>) {
        // Com o agente chamado, o relatório sai depois dele, levando o que ele fez.
        if self.agent.is_some() { return; }
        self.send_report(Outcome::Aberto, None, cx);
    }

    /// Fecha a janela de senha sem acionar o `on_close` (que cancelaria); adiado porque a janela pode estar emprestada.
    fn close_prompt(&mut self, cx: &mut Context<Self>) {
        if self.prompt.take().is_none() { return; }
        let window = self.window;
        cx.defer(move |cx| { let _ = window.update(cx, |_, window, cx| window.close_dialog(cx)); });
    }

    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.polling = false;
        self.settle_mode();
        // A reconferência do agente acabou: o relatório dele limpa também a senha desta execução, lida antes do `forget`.
        if self.agent.as_ref().is_some_and(|run| run.phase == AgentPhase::Rechecking) { self.report_secrets.extend(self.secret_values()); }
        self.vault.forget();
        for request in self.waiting.drain(..) { let _ = request.reply.send(None); }
        self.close_prompt(cx);
        suspend_updates(false, cx);
        if self.runs.end() == Some(End::Failed) {
            let screen = self.frontier_now();
            if let Some(failure) = self.runs.install.as_ref().map(|p| Failure::from_progress(p, screen)) { self.fail(failure, cx); }
            return;
        }
        if self.agent.as_ref().is_some_and(|run| run.phase == AgentPhase::Rechecking) { self.finish_agent(report::Recheck::Passed, cx); }
        // Instalação concluída: relatório já enviado de erro antigo não fica grudado nas próximas etapas.
        self.outbox.clear_sent();
        // Reaberto com o fim já lido: não copia nem conecta duas vezes nesta abertura.
        if self.finished { return; }
        self.finished = true;
        self.copy_app(cx);
        self.connect_local(window, cx);
        cx.notify();
    }

    pub(super) fn copy_app(&mut self, cx: &mut Context<Self>) {
        if run::test_bootstrap().is_some() { self.app_copy = Some(AppCopy::Skipped); return; }
        let Some(exe) = self.exe.clone() else { self.app_copy = Some(AppCopy::Failed("current_exe".into())); return };
        self.app_copy = None;
        let task = cx.background_executor().spawn(async move { super::app_copy::install_self(&exe) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |w, cx| {
                w.app_copy = Some(match result { Ok(_) => AppCopy::Done, Err(why) => AppCopy::Failed(why) });
                cx.notify();
            });
        }).detach();
    }

    fn connect_local(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let install = local::read_install(&self.dest);
        let Some(token) = install.token.clone() else { self.connection = Some(Err(self.connection_missing())); return };
        let address = local::address(install.port);
        // Escondido com o app já ligado a um servidor: não troca de servidor calado; conecta no "Abrir Hangar".
        let me = cx.entity_id();
        let hidden_while_connected = self.hangar.read_with(cx, |hangar, _| hangar.api.is_some()
            && hangar.setup_hidden.as_ref().is_some_and(|hidden| hidden.entity_id() == me)).unwrap_or(false);
        // Reaberto depois do fim com uma conexão salva: também não troca calado.
        let resumed_over_saved = self.resumed_ended && super::super::load_connection().is_some();
        if hidden_while_connected || resumed_over_saved { self.connect_later = true; return; }
        self.connection = Some(Ok(address.clone()));
        let _ = self.hangar.update(cx, |hangar, cx| hangar.setup_connect(address, token, window, cx));
    }

    /// "Conectar a este computador" na etapa da conta: a pessoa escolheu trocar o servidor do app.
    pub(super) fn connect_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.connect_later, self.resumed_ended) = (false, false);
        self.connect_local(window, cx);
        self.want_account(cx);
        cx.notify();
    }

    /// O elevado do Windows segue vivo depois do "Parar": um script novo bateria na trava que ele segura.
    pub(super) fn retry_blocked(&self) -> bool { self.elevated.is_some() || self.stopping.is_some() }

    /// O que o `retry` confere antes de rodar o script de novo.
    fn can_retry(&self) -> bool {
        // Pendência não para o script: rodar de novo antes do FIM seria um segundo instalador na mesma pasta.
        // Agente trabalhando: a pasta é dele até ser desfeita (a reconferência entra pelo `Rechecking`, que não é ocupado).
        !(self.is_running() || self.refreshing || self.retry_blocked() || self.agents.is_empty()
            || self.agent.as_ref().is_some_and(AgentRun::busy))
    }

    pub(super) fn retry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_retry() { self.rerun(window, cx); }
    }

    /// As escolhas só mudam quando nada rodou ainda ou depois de uma falha (ou de parar): depois do fim elas não voltam ao script.
    pub(super) fn choices_editable(&self) -> bool { !self.started || self.failure.is_some() }

    /// Roda o script de novo com as escolhas de agora; `retry` confere antes se pode, e o "Pular" chega aqui já parado.
    fn rerun(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Sem agente a caminho da reconferência, a senha de administrador guardada para o relatório dele sai da memória.
        if self.agent.is_none() { self.report_secrets.clear(); }
        // Sair da falha por qualquer botão de tentar de novo entrega o relatório dela e limpa envios antigos já concluídos.
        self.send_before_leaving(cx);
        self.outbox.clear_sent();
        let before = self.frontier_now();
        self.clear_run();
        (self.started, self.install_since) = (true, Some(SystemTime::now()));
        // A senha escolhida continua em `token`; sem ela, o instalador mantém a do `.env` ou gera uma.
        // A senha pedida pelo botão da frase (pacotes) vale para o script que roda agora: não pergunta de novo.
        let kept = self.vault.password().map(str::to_owned);
        self.vault = Vault::new(askpass::new_code());
        if let Some(password) = kept { self.vault.remember(password); }
        suspend_updates(true, cx);
        self.continue_start(window, cx);
        self.follow(before, cx);
    }

    pub(super) fn failure_action(&mut self, action: FailureAction, window: &mut Window, cx: &mut Context<Self>) {
        let busy = self.agent.as_ref().is_some_and(AgentRun::busy);
        match action {
            FailureAction::ToggleDetails => { self.details_open = !self.details_open; cx.notify(); }
            FailureAction::ToggleReport => { self.report_open = !self.report_open; cx.notify(); }
            // Agente trabalhando: nada sobe na pasta que ele edita, e o relatório espera ele terminar.
            FailureAction::Fix(_) | FailureAction::AskAgent(_) | FailureAction::ToggleSend if busy => {}
            FailureAction::ToggleSend => if self.report_about.is_some() { self.send = !self.send; cx.notify(); },
            FailureAction::SendAgain(id) => if let Some(payload) = self.outbox.again(id) { self.send_now(id, payload, cx); },
            FailureAction::Dismiss(id) => { self.outbox.dismiss(id); cx.notify(); }
            // A lista de pacotes ainda atualiza: rodar o script agora bateria na trava do apt.
            FailureAction::Fix(_) | FailureAction::AskAgent(_) if self.refreshing => {}
            FailureAction::Fix(fix) => self.apply_fix(fix, window, cx),
            FailureAction::AskAgent(agent) => self.ask_agent(agent, cx),
            FailureAction::StopAgent => self.stop_agent(None, cx),
        }
    }

    fn detect_agents(&mut self, cx: &mut Context<Self>) {
        self.agents_ready.clear();
        let (clone, dest) = (self.mode == local::Mode::Git, self.dest.clone());
        // Sem a pasta ser a raiz do próprio repositório não há como anotar e desfazer (antes do clone, ou dentro de outro
        // repositório como dotfiles em `~`): o botão nem aparece. No pacote, nunca: não há o que desfazer pelo git.
        let task = cx.background_executor().spawn(async move {
            if clone && repo::own_repo(&dest) { agent::available(&system::refreshed_path()) } else { Vec::new() }
        });
        cx.spawn(async move |this, cx| {
            let found = task.await;
            let _ = this.update(cx, |w, cx| if w.failure.is_some() && w.agent.is_none() {
                w.agents_ready = found;
                w.try_demo_agent(cx);
                cx.notify();
            });
        }).detach();
    }

    /// Só para provar telas sem mouse: `HANGAR_SETUP_DEMO_AGENT=1` pede ajuda ao primeiro agente assim que puder.
    fn try_demo_agent(&mut self, cx: &mut Context<Self>) {
        if std::env::var_os("HANGAR_SETUP_DEMO_AGENT").is_none() || self.agent.is_some() || self.report.is_none() { return; }
        if let Some(first) = self.agents_ready.first().copied() { self.details_open = true; self.ask_agent(first, cx); }
    }

    /// "Fechar" do aviso da recuperação: com algo que não voltou (ou a pessoa não quis desfazer), a anotação é arquivada —
    /// senão o assistente abriria a cada início sem saída. Com um agente novo já chamado, a anotação é a dele: fica.
    pub(super) fn dismiss_recovered(&mut self, cx: &mut Context<Self>) {
        let why = self.recovered.take().and_then(|r| if r.offer.is_some() { Some("aviso fechado sem desfazer a pasta adiante") }
            else if !r.restored.errors.is_empty() { Some("aviso fechado com a pasta sem voltar toda") } else { None });
        if let Some(why) = why && self.agent.is_none() && let Some(dir) = run::state_dir() {
            // Até arquivar, `ask_agent` recusa: senão a anotação nova dele seria a arquivada.
            self.recovering = true;
            let task = cx.background_executor().spawn(async move { archive_annotation(&dir, why) });
            cx.spawn(async move |this, cx| {
                task.await;
                let _ = this.update(cx, |w, cx| { w.recovering = false; cx.notify(); });
            }).detach();
        }
        cx.notify();
    }

    pub(super) fn ask_agent(&mut self, agent: Agent, cx: &mut Context<Self>) {
        // Um agente por falha; nunca durante a recuperação de um conserto interrompido (ela apaga a anotação no fim), nem com o
        // elevado do Windows vivo: a reconferência dele bateria na trava que o elevado segura.
        if self.agent.is_some() || self.refreshing || self.recovering || self.failure.is_none() || self.elevated.is_some() {
            // Só o nome da fase: a de falha leva o texto livre do agente, que não vai ao diário.
            let phase = self.agent.as_ref().map(|run| match &run.phase {
                AgentPhase::Failed(_) => "Failed".to_owned(),
                other => format!("{other:?}"),
            });
            crate::log_line(&format!("setup: pedido de ajuda recusado (agente={phase:?} atualizando={} recuperando={} falha={} elevado={})",
                self.refreshing, self.recovering, self.failure.is_some(), self.elevated.is_some()));
            return;
        }
        let (Some(report), Some(state_dir)) = (self.report.clone(), run::state_dir()) else {
            crate::log_line(&format!("setup: pedido de ajuda recusado (relatório pronto={} pasta de estado={})",
                self.report.is_some(), run::state_dir().is_some()));
            return;
        };
        // O relatório desta falha já saiu por um botão da frase: o do conserto sai de novo, com o que o agente fez.
        if self.report_about.is_none() { self.report_about = self.failure.clone(); }
        self.agent_runs += 1;
        self.report_base = Some(report.clone());
        self.agent = Some(AgentRun::new(agent, self.agent_runs));
        suspend_updates(true, cx);
        let (dest, options, english, window) = (self.dest.clone(), self.options(), crate::i18n::english(), self.window);
        let (done, result) = tokio::sync::oneshot::channel();
        self.runtime.spawn_blocking(move || { let _ = done.send(start_agent(agent, &report, &dest, &options, &state_dir, english)); });
        cx.spawn(async move |this, cx| {
            let mut started = Some(result.await.unwrap_or_else(|_| Err(tr("setup_agent_crashed"))));
            let output = match this.update(cx, |w, cx| started.take().and_then(|s| w.agent_started(s, cx))) {
                Ok(Some(output)) => output,
                Ok(None) => return,
                Err(_) => {
                    // O assistente sumiu enquanto ele subia: ninguém mais o acompanha.
                    if let Some(Ok(s)) = started { cx.background_executor().spawn(async move { abandon_started(s) }).detach(); }
                    return;
                }
            };
            while let Ok(item) = output.recv().await {
                let exited = matches!(item, agent::Output::Exit(_));
                if this.update(cx, |w, cx| w.agent_output(item, cx)).is_err() { return; }
                if exited { break; }
            }
            let Ok(Some((snapshot, keep, done))) = this.update(cx, |w, cx| w.take_snapshot(cx)) else { return };
            // O grupo dele já saiu com ele (`agent::spawn`): nenhum filho escreve na pasta depois de desfeita.
            let restored = cx.background_executor().spawn(async move { finish_restore(snapshot, keep) }).await;
            // Fechado enquanto desfazia: quem fechou espera esta resposta para mandar o relatório com o diff.
            let _ = done.send(restored.clone());
            let _ = window.update(cx, |_, window, cx| this.update(cx, |w, cx| w.recheck_after_agent(restored, window, cx)));
        }).detach();
        cx.notify();
    }

    fn agent_started(&mut self, started: Result<Started, String>, cx: &mut Context<Self>) -> Option<async_channel::Receiver<agent::Output>> {
        match started {
            Ok(s) => {
                let Some(run) = self.agent.as_mut().filter(|run| run.phase == AgentPhase::Starting) else {
                    cx.background_executor().spawn(async move { abandon_started(s) }).detach();
                    return None;
                };
                let Started { snapshot, pid, started, output } = s;
                (run.snapshot, run.pid, run.started, run.phase) = (Some(snapshot), Some(pid), started, AgentPhase::Running);
                let number = run.number;
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(agent::MAX_RUN).await;
                    let _ = this.update(cx, |w, cx| w.stop_agent(Some(number), cx));
                }).detach();
                cx.notify();
                Some(output)
            }
            Err(why) => {
                let run = self.agent.as_mut()?;
                run.phase = AgentPhase::Failed(why.clone());
                suspend_updates(false, cx);
                self.finish_agent(report::Recheck::NotRun(why), cx);
                None
            }
        }
    }

    fn agent_output(&mut self, item: agent::Output, cx: &mut Context<Self>) {
        let Some(run) = self.agent.as_mut() else { return };
        match item {
            agent::Output::Line(line) => { let agent = run.agent; run.transcript.feed(agent, &line); }
            // Quem nasceu do agente ainda vive: a pasta é desfeita, mas a anotação fica para a próxima abertura
            // desfazer de novo, e o relatório diz que ele não parou.
            agent::Output::Held => { run.not_stopped = true; }
            agent::Output::Exit(ended) => {
                run.transcript.exited(&ended, run.stopped.load(Ordering::SeqCst));
                run.pid = None;
                run.phase = AgentPhase::Restoring;
            }
        }
        cx.notify();
    }

    /// `None` quando o `close` já levou a execução. O canal leva o resultado a quem fechar no meio.
    /// O `bool` é o `keep` da restauração: a parada que falhou deixa a anotação, como no fechar.
    fn take_snapshot(&mut self, cx: &mut Context<Self>) -> Option<(repo::Snapshot, bool, tokio::sync::oneshot::Sender<repo::Restored>)> {
        let run = self.agent.as_mut()?;
        run.phase = AgentPhase::Restoring;
        cx.notify();
        let snapshot = run.snapshot.take()?;
        let (done, wait) = tokio::sync::oneshot::channel();
        run.restore_done = Some(wait);
        Some((snapshot, run.not_stopped, done))
    }

    /// Reconfere rodando o script inteiro, como o "Tentar de novo": passou vai a "Tudo pronto", falhou volta ao painel.
    /// Sem como rodar agora (o elevado do Windows segura a trava, nenhum agente escolhido), o conserto fecha como não
    /// reconferido: esperar uma reconferência que nunca começa deixaria o painel preso.
    fn recheck_after_agent(&mut self, restored: repo::Restored, window: &mut Window, cx: &mut Context<Self>) {
        let Some(run) = self.agent.as_mut() else { return };
        (run.restored, run.phase) = (Some(restored), AgentPhase::Rechecking);
        if !self.can_retry() { return self.finish_agent(report::Recheck::NotRun(tr("setup_agent_not_rechecked")), cx); }
        self.rerun(window, cx);
    }

    /// "Parar" (`timer: None`) ou o teto de 20 min da execução `timer`; o `taskkill` do Windows roda fora da janela.
    pub(super) fn stop_agent(&mut self, timer: Option<u64>, cx: &mut Context<Self>) {
        let Some(run) = self.agent.as_mut() else { return };
        if run.phase != AgentPhase::Running || timer.is_some_and(|n| n != run.number) { return; }
        let Some(pid) = run.pid else { return };
        run.timed_out = timer.is_some();
        // Sem identidade (K2) nunca se mata por pid nu: ele segue rodando e a tela diz isso.
        if run.started.is_empty() {
            run.not_stopped = true;
            crate::log_line(&format!("assistente: agente {pid} sem identidade gravada; não foi parado"));
            return cx.notify();
        }
        let (started, number, signalled) = (run.started.clone(), run.number, run.stopped.clone());
        // Marca `signalled` logo antes do primeiro sinal.
        let stop = cx.background_executor().spawn(async move { stop_process(pid, &started, Some(&signalled), "agente") });
        // Sobreviveu: a tela diz que não parou, e a saída com erro dele volta a contar como falha. Só vale para esta
        // execução ainda rodando: depois do `Exit` (ou em outra execução) a resposta não muda nada.
        cx.spawn(async move |this, cx| {
            if stop.await { return; }
            let _ = this.update(cx, |w, cx| {
                if let Some(run) = w.agent.as_mut().filter(|run| run.number == number && run.phase == AgentPhase::Running) {
                    run.stopped.store(false, Ordering::SeqCst);
                    run.not_stopped = true;
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// Fecha o conserto: o relatório final é o de antes mais a seção do agente, e sai "consertado ali" ou "aberto". O
    /// `.env` (senha do servidor) é lido fora da thread da janela; o envio sai quando o texto fica pronto.
    fn finish_agent(&mut self, recheck: report::Recheck, cx: &mut Context<Self>) {
        let mut secrets = std::mem::take(&mut self.report_secrets);
        secrets.extend(self.secret_values());
        let Some(run) = self.agent.as_mut() else { return };
        // Agente que terminou com erro (limite de turnos, API) não consertou, diga a explicação o que disser.
        let fixed = recheck == report::Recheck::Passed && !run.transcript.failed;
        if !matches!(run.phase, AgentPhase::Failed(_)) { run.phase = AgentPhase::Done { fixed }; }
        let restored = run.restored.clone().unwrap_or_default();
        let section = agent_section(run, &restored, recheck);
        let (agent, changed) = (run.agent, !restored.diff.is_empty());
        let (base, dest) = (self.report_base.take(), self.dest.clone());
        let task = cx.background_executor().spawn(async move {
            secrets.extend(local::read_install(&dest).token);
            base.map(|base| report::with_agent(&base, &section, &report::Secrets::here(secrets)))
        });
        let outcome = if fixed { Outcome::Consertado } else { Outcome::Aberto };
        // Se o assistente fechar antes do texto ficar pronto, o envio sai daqui mesmo, com a escolha da caixa de agora.
        let (fallback, runtime) = (self.report_about.clone().filter(|_| self.send), self.runtime.clone());
        cx.spawn(async move |this, cx| {
            let text = task.await;
            let delivered = this.update(cx, |w, cx| {
                if let Some(text) = text.clone() { w.report = Some(text); }
                let sent = w.send_report(outcome, Some(agent), cx);
                w.fix_sent = sent.filter(|_| !fixed && changed);
                cx.notify();
            }).is_ok();
            if delivered { return; }
            let Some(about) = fallback else { return };
            let Some(text) = text else {
                crate::log_line("assistente: relatório do conserto não enviado (assistente fechado antes de montar)");
                return;
            };
            let payload = report::payload(about.screen, about.code, outcome, Some(agent.id()), text);
            runtime.spawn(async move {
                let result = report::send(payload).await;
                crate::log_line(&format!("assistente: relatório do conserto enviado ao fechar: {}", result.err().unwrap_or_else(|| "ok".into())));
            });
        }).detach();
        cx.notify();
    }

    /// Fechar no meio do conserto (pelo `close` ou pela janela): pára o agente, desfaz a pasta e manda o relatório com o
    /// que houve. Tudo no runtime: a entidade some logo depois, e a janela não espera o `taskkill` nem o git.
    fn abandon_agent(&mut self) {
        let Some(mut run) = self.agent.take_if(|run| run.busy()) else { return };
        let mut secrets = std::mem::take(&mut self.report_secrets);
        secrets.extend(self.secret_values());
        let (base, dest) = (self.report_base.take(), self.dest.clone());
        let about = self.report_about.take().filter(|_| self.send);
        let restoring = run.restore_done.take();
        self.runtime.spawn(async move {
            // Desfazendo: espera a tarefa que desfaz (ela segue sem a entidade), e o diff dela vai no relatório.
            let restoring = match restoring { Some(wait) => Some(wait.await.unwrap_or_default()), None => None };
            let payload = tokio::task::spawn_blocking(move || {
                let restored = match restoring {
                    Some(restored) => restored,
                    None => {
                        let started = run.started.clone();
                        run.not_stopped |= run.pid.is_some_and(|pid| !stop_agent_process(pid, &started));
                        let keep = run.not_stopped;
                        run.snapshot.take().map(|snapshot| finish_restore(snapshot, keep)).unwrap_or_default()
                    }
                };
                let (base, about) = (base?, about?);
                secrets.extend(local::read_install(&dest).token);
                let section = agent_section(&run, &restored, report::Recheck::NotRun(tr("setup_agent_closed")));
                let text = report::with_agent(&base, &section, &report::Secrets::here(secrets));
                Some(report::payload(about.screen, about.code, Outcome::Aberto, Some(run.agent.id()), text))
            }).await.ok().flatten();
            if let Some(payload) = payload {
                let result = report::send(payload).await;
                crate::log_line(&format!("assistente: relatório do conserto interrompido: {}", result.err().unwrap_or_else(|| "ok".into())));
            }
        });
    }

    fn apply_fix(&mut self, fix: Fix, window: &mut Window, cx: &mut Context<Self>) {
        // A roda do mouse só conta como ação depois de confirmada.
        if !fix.shows_help() && fix != Fix::FixMouseWheel { self.send_before_leaving(cx); }
        match fix {
            Fix::Retry | Fix::Recheck | Fix::AskAgain => self.retry(window, cx),
            Fix::HowToAllow | Fix::HowToStart => {
                let dest = self.dest.display().to_string();
                if let Some(failure) = self.failure.as_mut() {
                    failure.help = if failure.help.is_some() { None }
                        else { failure.code.as_deref().and_then(codes::help).map(|help| help.replace("{pasta}", &dest)) };
                }
                cx.notify();
            }
            Fix::OpenStore => cx.open_url(codes::STORE_URL),
            // O link que a Tailscale imprimiu liga o HTTPS da máquina direto; sem ele, a página de DNS da conta.
            Fix::OpenTailscaleSettings => {
                let url = self.runs.latest().and_then(|p| p.link("tailscale-https")).unwrap_or(super::screens::TAILSCALE_DNS).to_owned();
                cx.open_url(&url);
            }
            // A troca só vale com a nova execução: recusada, o acesso escolhido continua o mesmo.
            Fix::UseConnect | Fix::SkipOutside => if self.can_retry() {
                if let Some(access) = fix.access() { self.switch_access(access); }
                self.rerun(window, cx);
            },
            Fix::StopElevated => self.stop_elevated(window, cx),
            Fix::OpenDeveloperSettings => cx.open_url(codes::DEVELOPER_SETTINGS_URL),
            Fix::TailscaleLogin => {
                let url = self.runs.latest().and_then(|p| p.link("tailscale-login")).unwrap_or(codes::TAILSCALE_LOGIN_URL).to_owned();
                cx.open_url(&url);
            }
            Fix::UpdateApp => cx.open_url(if crate::i18n::english() { codes::DOWNLOAD_URL_EN } else { codes::DOWNLOAD_URL }),
            // Só aparece com outro agente escolhido (`codes::buttons`): segue sem o Claude Code, que é o que o script cobra.
            Fix::InstallLater => if self.can_retry() && self.agents.iter().any(|a| *a != "claude") {
                self.agents.retain(|a| *a != "claude");
                self.agents_touched = true;
                self.rerun(window, cx);
            },
            Fix::RefreshPackages => {
                self.after_password = Some(AfterPassword::RefreshPackages);
                let reason = tr("setup_sudo_reason").replace("{motivo}", &tr("setup_sudo_reason_packages"));
                self.open_password_prompt(reason, window, cx);
            }
            // Reiniciar o psmux fecha as sessões abertas: só com o sim da pessoa.
            Fix::FixMouseWheel => {
                let this = cx.entity().downgrade();
                chrome::confirm_alert(window, cx, tr("setup_fix_mouse_wheel"), tr("setup_fix_mouse_wheel_confirm"), tr("setup_continue"),
                    ButtonVariant::Danger, move |window, cx| {
                        let _ = this.update(cx, |w, cx| {
                            if !w.can_retry() { return; }
                            w.fix_mouse_wheel = true;
                            w.rerun(window, cx);
                        });
                        true
                    });
            }
            // O Connect liga pela página dele: o assistente sai da frente com o app já ligado a este computador.
            Fix::OpenConnect => {
                self.open_hangar(window, cx);
                let _ = self.hangar.update(cx, |hangar, cx| hangar.open_settings(super::super::settings::Page::Connect, window, cx));
            }
        }
    }

    fn refresh_packages(&mut self, password: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.refreshing { return; }
        self.refreshing = true;
        cx.notify();
        let (done, result) = tokio::sync::oneshot::channel();
        self.runtime.spawn_blocking(move || { let _ = done.send(precheck::refresh_package_list(&password)); });
        cx.spawn_in(window, async move |this, cx| {
            let outcome = result.await.unwrap_or_else(|_| Err(String::new()));
            let _ = this.update_in(cx, |w, window, cx| {
                if !std::mem::take(&mut w.refreshing) { return; }
                // A pessoa já tentou de novo enquanto a lista atualizava: não derruba a execução nova.
                let Some(screen) = w.failure.as_ref().map(|f| f.screen) else { return };
                match outcome {
                    Ok(()) => w.retry(window, cx),
                    Err(why) => w.fail(Failure::app(Some("pacotes-desatualizados"), format!("{}\n{why}", tr("setup_packages_failed")), screen), cx),
                }
            });
        }).detach();
    }

    fn follow(&mut self, before: Screen, cx: &mut Context<Self>) {
        let next = flow::follow(self.viewing, before, self.frontier_now());
        if next != self.viewing { self.go(next, cx); } else { self.want_screen(false, cx); }
    }

    pub(super) fn go(&mut self, screen: Screen, cx: &mut Context<Self>) {
        self.viewing = screen;
        if self.failure.is_none() && screen != Screen::Install { self.outbox.clear_sent(); }
        self.want_screen(true, cx);
        cx.notify();
    }

    /// O que a tela à vista precisa ler, só depois do fim da instalação (o backend está de pé). `entering`: ela acabou de abrir.
    fn want_screen(&mut self, entering: bool, cx: &mut Context<Self>) {
        self.want_qr(cx);
        self.want_connect(entering, cx);
        self.want_slides(cx);
        self.want_account(cx);
        self.want_folders(cx);
    }

    /// Só pede o código quando ele ainda não foi pedido: Failed e NoAddress esperam o botão da tela. Com o Connect, só
    /// depois de saber que ele não ligou: ligado, o QR é a opção do mesmo Wi-Fi e sai pelo "Mostrar código".
    fn want_qr(&mut self, cx: &mut Context<Self>) {
        let by_account = self.access == Access::Connect && (self.link.status.is_none() || phone::by_account(self.access, self.link.ready()));
        if self.viewing == Screen::Phone && matches!(self.qr, Qr::Idle) && !by_account
            && flow::status(Screen::Phone, &self.view()) != flow::Status::Pending { self.load_qr(cx); }
    }

    /// O servidor desta instalação, pela senha do `.env`, lido só na primeira chamada; sem ela, a frase de onde ela deveria estar.
    pub(super) fn local_api(&mut self) -> Result<Api, String> {
        if let Some(api) = &self.link.api { return Ok(api.clone()); }
        let install = local::read_install(&self.dest);
        let api = install.token.as_ref().and_then(|token| crate::api::Api::new(&local::address(install.port), token).ok())
            .ok_or_else(|| self.connection_missing())?;
        self.link.api = Some(api.clone());
        Ok(api)
    }

    /// O endereço dele, depois da primeira leitura.
    pub(super) fn local_server(&self) -> Option<String> { self.link.api.as_ref().map(|api| servers::norm(&api.identity())) }

    /// A senha do servidor faltando no `.env`: a frase diz onde ela deveria estar.
    fn connection_missing(&self) -> String {
        // Sem conferir o lugar do `.env`, o motivo dessa falha entra no lugar do caminho.
        let env = local::env_file(std::env::home_dir().as_deref(), &self.dest).map_or_else(|e| e, |env| env.display().to_string());
        tr("setup_connection_missing").replace("{path}", &env)
    }

    pub(super) fn load_qr(&mut self, cx: &mut Context<Self>) {
        if matches!(self.qr, Qr::Loading | Qr::Shown { .. }) { return; }
        let access = self.access;
        let api = match self.local_api() {
            Ok(api) => api,
            Err(why) => { self.qr = Qr::Failed(why); return cx.notify(); }
        };
        self.qr = Qr::Loading;
        let generation = self.run_gen;
        let (done, result) = tokio::sync::oneshot::channel();
        self.runtime.spawn(async move { let _ = done.send(phone::load(api, access).await); });
        cx.spawn(async move |this, cx| {
            let loaded = result.await.unwrap_or_else(|_| Err(tr("connection_failed")));
            let _ = this.update(cx, |w, cx| {
                // Outra execução já limpou o QR (e pode ter pedido o dela): esta resposta é velha.
                if w.run_gen != generation { return; }
                // O acesso mudou durante o pedido: o código é do outro; a tela volta a pedir o certo.
                if w.access != access { w.qr = Qr::Idle; w.want_qr(cx); return cx.notify(); }
                w.qr = match loaded {
                    Ok(phone::Offer { pairing: Some(pairing), connect }) => Qr::Shown { url: pairing.url, tailscale: pairing.tailscale,
                        image: Arc::new(Image::from_bytes(ImageFormat::Svg, pairing.svg)), connect },
                    Ok(phone::Offer { pairing: None, connect }) => Qr::NoAddress { connect },
                    Err(why) => Qr::Failed(why),
                };
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// Roda no tokio do app (o `reqwest` precisa dele) e entrega a resposta de volta na janela.
    pub(super) fn on_runtime<R: Send + 'static>(&self, task: impl Future<Output = R> + Send + 'static, cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, R, &mut Context<Self>) + 'static) {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.runtime.spawn(async move { let _ = tx.send(task.await); });
        cx.spawn(async move |this, cx| {
            let Ok(result) = rx.await else { return };
            let _ = this.update(cx, |w, cx| done(w, result, cx));
        }).detach();
    }

    /// `on_runtime` para a resposta que precisa da janela (campos novos, o código que se apaga).
    fn on_runtime_in<R: Send + 'static>(&self, task: impl Future<Output = R> + Send + 'static, window: &mut Window, cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, R, &mut Window, &mut Context<Self>) + 'static) {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.runtime.spawn(async move { let _ = tx.send(task.await); });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(result) = rx.await else { return };
            let _ = this.update_in(cx, |w, window, cx| done(w, result, window, cx));
        }).detach();
    }

    /// As etapas do Connect pela conta, à vista, com o servidor desta máquina já de pé para responder.
    fn on_account_screen(&self) -> bool {
        !self.link.paused && self.access == Access::Connect && matches!(self.viewing, Screen::Outside | Screen::Phone) && flow::backend_up(&self.runs)
    }

    pub(super) fn connect_view(&self) -> flow::ConnectView {
        flow::connect_view(flow::backend_up(&self.runs), self.link.status.as_ref(), self.link.saving)
    }

    /// Escondido com o script rodando, o Connect para de reler; ao voltar, relê como quem acabou de abrir a etapa.
    pub(super) fn set_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        self.link.paused = hidden;
        if !hidden { self.want_connect(true, cx); self.want_slides(cx); }
    }

    /// `entering`: a pessoa acabou de abrir a etapa, e o estado é lido de novo (também depois de reabrir o app). Fora isso só
    /// garante a volta de 1 s.
    fn want_connect(&mut self, entering: bool, cx: &mut Context<Self>) {
        if !self.on_account_screen() { return; }
        if (entering || self.link.status.is_none()) && !self.link.reading { self.read_connect(cx); }
        if entering && self.viewing == Screen::Phone && self.link.ready() && !self.link.requests_loading { self.read_requests(cx); }
        if self.link.polling { return; }
        self.link.polling = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(connect::POLL_EVERY).await;
            if !this.update(cx, |w, cx| w.connect_tick(cx)).unwrap_or(false) { break; }
        }).detach();
    }

    /// Uma volta: ligando, relê o estado a cada segundo; no celular pela conta, procura pedidos da conta e locais.
    fn connect_tick(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.on_account_screen() { self.link.polling = false; return false; }
        self.link.ticks = self.link.ticks.wrapping_add(1);
        let linking = self.link.saving || matches!(self.connect_view(), flow::ConnectView::Linking(_));
        if self.viewing == Screen::Outside && linking && !self.link.reading { self.read_connect(cx); }
        if self.viewing == Screen::Phone {
            if !self.link.ready() && !self.link.reading && self.link.ticks % REQUESTS_EVERY == 0 { self.read_connect(cx); }
            if self.link.ready() && self.link.ticks % REQUESTS_EVERY == 0 && !self.link.requests_loading { self.read_requests(cx); }
        }
        true
    }

    pub(super) fn read_connect(&mut self, cx: &mut Context<Self>) {
        let api = match self.local_api() {
            Ok(api) => api,
            Err(why) => { self.link.status = Some(Err(why)); return cx.notify(); }
        };
        self.link.reading = true;
        let seq = self.link.next_seq();
        self.on_runtime(async move { connect::read_status(&api).await }, cx, move |w, result, cx| {
            w.link.reading = false;
            w.link.forget_refused(&result);
            if seq != w.link.seq { return; }
            let status = result.map_err(|error| connect::failure_text(&error)).and_then(connect::parse_status);
            if let Ok(status) = &status { w.link.link_session = status.link_session; }
            w.link.status_read(status.map(|status| connect::shown(&status)));
            // Sem o Connect ligado o celular volta ao QR, que esperava esta resposta.
            w.want_qr(cx);
            cx.notify();
        });
    }

    pub(super) fn read_requests(&mut self, cx: &mut Context<Self>) {
        let api = match self.local_api() {
            Ok(api) => api,
            Err(why) => {
                let seq = self.link.begin_requests();
                self.link.requests_read(seq, false, Err(why));
                return cx.notify();
            }
        };
        let seq = self.link.begin_requests();
        let api_account = api.clone();
        self.on_runtime(async move { connect::read_account_devices(&api_account).await }, cx, move |w, result, cx| {
            w.link.forget_refused(&result);
            let machine_pending = matches!(&result, Err(error) if error.code.as_deref() == Some("connect_account_machine_pending"));
            w.link.requests_read(seq, machine_pending, result.map_err(|error| connect::failure_text(&error)).and_then(connect::parse_devices));
            cx.notify();
        });
        if !self.link.local_loading {
            let local_seq = self.link.begin_local_devices();
            self.on_runtime(async move { connect::read_local_devices(&api).await }, cx, move |w, result, cx| {
                w.link.forget_refused(&result);
                w.link.local_devices_read(local_seq, result.map_err(|error| connect::failure_text(&error)).and_then(connect::parse_all_local_devices));
                cx.notify();
            });
        }
    }

    /// Liberar vale para todas as máquinas da conta: a mesma confirmação da página do Connect.
    pub(super) fn confirm_release(&mut self, device: String, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        chrome::confirm_alert(window, cx, crate::i18n::tr_shared("connect_account_device_release_title", &[("name", &name)]),
            crate::i18n::tr_shared("connect_account_device_release_body", &[]), crate::i18n::tr_shared("connect_account_device_release", &[]),
            ButtonVariant::Primary, move |_, cx| {
                let _ = this.update(cx, |w, cx| w.answer_request(device.clone(), true, cx));
                true
            });
    }

    /// Liberar um pedido local (só deste computador): mesma confirmação da página do Connect.
    pub(super) fn confirm_local_release(&mut self, device: String, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        let machine = super::super::invite::computer_name().unwrap_or_else(|| tr("connect_this_machine"));
        chrome::confirm_alert(window, cx, tr("connect_local_approve_title").replace("{name}", &name),
            tr("connect_local_approve_body").replace("{machine}", &machine), crate::i18n::tr_shared("connect_device_approve", &[]),
            ButtonVariant::Primary, move |_, cx| {
                let _ = this.update(cx, |w, cx| w.answer_local_request(device.clone(), true, cx));
                true
            });
    }

    /// Liberar ou "Não sou eu" no pedido local desta máquina (`POST /api/connect/devices/{id}/approve` ou `DELETE`).
    pub(super) fn answer_local_request(&mut self, device: String, approve: bool, cx: &mut Context<Self>) {
        if self.link.answering.is_some() { return; }
        let api = match self.local_api() {
            Ok(api) => api,
            Err(why) => { self.link.device_error = Some((device, why)); return cx.notify(); }
        };
        (self.link.answering, self.link.device_error) = (Some(device.clone()), None);
        self.on_runtime(async move { connect::answer_local_device_api(&api, &device, approve).await }, cx, |w, result, cx| {
            w.link.forget_refused(&result);
            let device = w.link.answering.take().unwrap_or_default();
            w.link.device_error = result.err().map(|error| (device, connect::failure_text(&error)));
            // Invalida qualquer GET local em voo antes de pedir o estado atualizado pós-mutação.
            w.link.invalidate_local_devices();
            w.read_requests(cx);
            cx.notify();
        });
        cx.notify();
    }

    /// Liberar ou "Não sou eu" no pedido do celular: a mesma chamada da página do Connect.
    pub(super) fn answer_request(&mut self, device: String, release: bool, cx: &mut Context<Self>) {
        if self.link.answering.is_some() { return; }
        let api = match self.local_api() {
            Ok(api) => api,
            Err(why) => { self.link.device_error = Some((device, why)); return cx.notify(); }
        };
        (self.link.answering, self.link.device_error) = (Some(device.clone()), None);
        self.on_runtime(async move { connect::answer_account_device(&api, &device, release).await }, cx, |w, result, cx| {
            w.link.forget_refused(&result);
            let device = w.link.answering.take().unwrap_or_default();
            w.link.device_error = result.err().map(|error| (device, connect::failure_text(&error)));
            w.read_requests(cx);
            cx.notify();
        });
        cx.notify();
    }

    /// Criar conta pede o e-mail; a ligação gravada que parou volta sempre pelo "entrar".
    pub(super) fn creating_account(&self) -> bool {
        !self.link.login && !matches!(self.connect_view(), flow::ConnectView::Form { relink: true })
    }

    pub(super) fn set_login(&mut self, login: bool, cx: &mut Context<Self>) {
        if !self.link.saving { (self.link.login, self.link.error) = (login, None); cx.notify(); }
    }

    /// Só com o servidor de pé: o `POST /api/connect/link` vai ao mesmo servidor do QR, com o corpo e o prazo da página.
    pub(super) fn submit_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.link.saving || !flow::backend_up(&self.runs) { return; }
        let create = self.creating_account();
        // O servidor antes do formulário: faltando o `.env`, a senha digitada fica no campo em vez de se perder.
        let api = match self.local_api() {
            Ok(api) => api,
            Err(why) => { self.link.error = Some(why); return cx.notify(); }
        };
        let Some(form) = &self.link.form else { return };
        let request = match form.take_request(create, window, cx) {
            Ok(request) => request,
            Err(error) => { self.link.error = Some(error); return cx.notify(); }
        };
        (self.link.saving, self.link.error) = (true, None);
        self.link.signup = request.signup();
        let creating = self.link.signup.is_some();
        self.link.next_seq();
        self.on_runtime_in(request.send(api), window, cx, move |w, result, window, cx| w.linked(result, creating, window, cx));
        self.want_connect(false, cx);
        cx.notify();
    }

    /// O e-mail foi provado na entrada: o servidor a ligar, com as etapas já na tela. A resposta volta por `linked`.
    pub(in crate::app) fn link_started(&mut self, cx: &mut Context<Self>) -> Option<Api> {
        if self.link.saving { return None; }
        cx.notify();
        let api = match self.local_api() {
            Ok(api) => api,
            Err(why) => { self.link.error = Some(why); return None; }
        };
        (self.link.saving, self.link.error) = (true, None);
        self.link.next_seq();
        self.want_connect(false, cx);
        Some(api)
    }

    /// O formulário de conta e senha no lugar da entrada; `error` diz por que ele abriu.
    pub(in crate::app) fn link_by_password(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        (self.link.password, self.link.login, self.link.error) = (true, true, error);
        cx.notify();
    }

    pub(super) fn leave_password(&mut self, cx: &mut Context<Self>) {
        (self.link.password, self.link.error) = (false, None);
        cx.notify();
    }

    /// "Tentar de novo" da ligação que parou, sem pedir a senha (a ligação está gravada).
    pub(super) fn retry_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.link.saving { return; }
        let api = match self.local_api() {
            Ok(api) => api,
            Err(why) => { self.link.error = Some(why); return cx.notify(); }
        };
        (self.link.saving, self.link.error) = (true, None);
        self.link.next_seq();
        self.on_runtime_in(async move { connect::retry_link(&api).await }, window, cx, |w, result, window, cx| w.linked(result, false, window, cx));
        cx.notify();
    }

    pub(in crate::app) fn linked(&mut self, result: Result<Value, crate::api::Failure>, creating: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.link.forget_refused(&result);
        self.link.saving = false;
        self.link.next_seq();
        let reply = connect::link_reply(result, creating);
        if let Some((account, email, password)) = self.link.signup.take().filter(|_| reply.created) {
            self.link.email_step = Some(connect::EmailStep::new(account, Some((email, password)), Self::email_enter, window, cx));
        }
        if reply.to_login { self.link.login = true; }
        match reply.status {
            Ok(status) => self.link.status = Some(Ok(connect::shown(&status))),
            // O envio pode ter estourado o prazo com o servidor já ligado: relê em vez de supor.
            Err(error) => { self.link.error = Some(error); self.read_connect(cx); }
        }
        cx.notify();
    }

    fn email_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.link.email_step.as_ref().map(connect::EmailStep::waits_code) {
            Some(false) => self.email_send(window, cx),
            Some(true) => self.email_confirm(cx),
            None => {}
        }
    }

    pub(super) fn email_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(step) = &mut self.link.email_step else { return };
        let Some((account, email, password)) = step.begin_send(window, cx) else { return cx.notify() };
        self.on_runtime_in(connect::send_email_code(account, email, password), window, cx, |w, result, window, cx| {
            if let Some(step) = &mut w.link.email_step { step.sent_reply(result, false, window, cx); }
            cx.notify();
        });
        cx.notify();
    }

    pub(super) fn email_confirm(&mut self, cx: &mut Context<Self>) {
        let Some(step) = &mut self.link.email_step else { return };
        let Some((account, code)) = step.begin_confirm(cx) else { return };
        self.on_runtime(connect::confirm_email_code(account, code), cx, |w, result, cx| {
            match result {
                Ok(()) => w.link.email_step = None,
                Err(error) => if let Some(step) = &mut w.link.email_step { step.refused(error); },
            }
            cx.notify();
        });
        cx.notify();
    }

    pub(super) fn close_email(&mut self, cx: &mut Context<Self>) { self.link.email_step = None; cx.notify(); }

    /// "Fazer depois": o Hangar já funciona em casa, e o Connect fica lembrado em "Tudo pronto" (pendência `connect`).
    pub(super) fn defer_connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.link.deferred = true;
        let _ = self.hangar.update(cx, |hangar, cx| hangar.sign_in_leave(super::super::sign_in::LinkPlace::Setup, window, cx));
        let next = flow::next(flow::screens(self.access), Screen::Outside);
        self.go(next, cx);
    }

    /// "Mostrar código" do celular no mesmo Wi-Fi.
    pub(super) fn toggle_phone_qr(&mut self, cx: &mut Context<Self>) {
        self.link.qr_open = !self.link.qr_open;
        if self.link.qr_open { self.load_qr(cx); }
        cx.notify();
    }

    /// Com o link de login na tela, confere a conta pelo `tailscale status`; o teto de 5 min é o do script.
    fn watch_tailscale(&mut self, cx: &mut Context<Self>) {
        if self.tailscale_running || self.tailscale_checking { return; }
        let waiting_login = self.runs.latest().and_then(|p| p.link("tailscale-login")).is_some()
            && self.runs.step(super::marks::Step::Tailscale) == Some(super::marks::State::Doing);
        if !waiting_login { return; }
        self.tailscale_checking = true;
        let task = cx.background_executor().spawn(async move { phone::tailscale_status() });
        cx.spawn(async move |this, cx| {
            let running = task.await;
            let _ = this.update(cx, |w, cx| {
                w.tailscale_checking = false;
                if running && !w.tailscale_running { w.tailscale_running = true; cx.notify(); }
            });
        }).detach();
    }

    pub(super) fn back(&mut self, cx: &mut Context<Self>) {
        let previous = flow::prev(flow::screens(self.access), self.viewing);
        self.go(previous, cx);
    }

    /// A etapa escolhida na lateral: "Suas escolhas" abre no resumo depois de começar, e na primeira pergunta antes.
    pub(super) fn go_step(&mut self, step: Screen, cx: &mut Context<Self>) {
        let screen = match step {
            Screen::Choices(_) if matches!(self.viewing, Screen::Choices(_)) => self.viewing,
            Screen::Choices(_) if self.started => Screen::Choices(Question::Summary),
            Screen::Choices(_) => Screen::Choices(Question::Agents),
            other => other,
        };
        self.go(screen, cx);
    }

    /// As bolinhas do carrossel da instalação.
    pub(super) fn set_slide(&mut self, slide: usize, cx: &mut Context<Self>) { (self.slide, self.slide_at) = (slide, super::screens::clock()); cx.notify(); }

    /// O carrossel só troca sozinho com a instalação à vista: fora dela, ou com o assistente escondido, a volta para, como a
    /// do Connect.
    fn slides_wanted(&self) -> bool { self.viewing == Screen::Install && !self.link.paused }

    fn want_slides(&mut self, cx: &mut Context<Self>) {
        if self.sliding || !self.slides_wanted() { return; }
        self.sliding = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(super::screens::SLIDE_EVERY).await;
            if !this.update(cx, |w, cx| w.auto_slide(cx)).unwrap_or(false) { break; }
        }).detach();
    }

    /// Uma volta do carrossel; `false` encerra a volta.
    fn auto_slide(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.slides_wanted() { self.sliding = false; return false; }
        let now = super::screens::clock();
        // Uma troca a cada 4,4 s é leve demais para parar em GPU por software (WARP/VM).
        let showing = self.failure.is_none() && !cx.reduce_motion() && chrome::window_active();
        if !showing || !super::screens::slide_due(self.slide_at, now) { return true; }
        (self.slide, self.slide_at) = ((self.slide + 1) % 3, now);
        cx.notify();
        true
    }

    /// "Ver a animação de novo" na tela "Tudo pronto" (mock `.replay`).
    pub(super) fn replay_celebration(&mut self, cx: &mut Context<Self>) {
        self.celebration.replay(super::screens::clock());
        cx.notify();
    }

    pub(super) fn press_primary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let list = flow::screens(self.access);
        // Depois de uma falha ou de parar, o resumo roda de novo com as escolhas novas.
        match flow::primary(self.viewing, self.started && self.failure.is_none()) {
            Primary::Start if self.failure.is_some() => self.retry(window, cx),
            Primary::Start => self.start(window, cx),
            // Segue sozinha depois de gravar.
            Primary::Continue if self.viewing == Screen::Folders => self.save_folders(cx),
            Primary::Continue => {
                if self.viewing == Screen::Account { self.close_account(StepOutcome::Done, cx); }
                // Depois de começar, as perguntas só mostram as escolhas: Continuar volta ao andamento.
                let target = match self.viewing {
                    Screen::Choices(_) if self.started && self.failure.is_none() => self.frontier_now(),
                    _ => flow::next(list, self.viewing),
                };
                self.go(target, cx);
            }
            Primary::PhoneConnected => self.finish_phone(PhoneOutcome::Connected, cx),
            Primary::OpenHangar => self.open_hangar(window, cx),
        }
    }

    /// "Já fiz" do aviso do HTTPS: depois do fim confere rodando de novo; antes, o script ainda espera a Tailscale e segue
    /// sozinho quando ela aceitar.
    pub(super) fn https_done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.runs.end().is_some() { self.send_before_leaving(cx); self.retry(window, cx); } else { self.https_ack = true; cx.notify(); }
    }

    fn close_account(&mut self, outcome: StepOutcome, cx: &mut Context<Self>) {
        self.account = Some(outcome);
        let _ = self.hangar.update(cx, |hangar, cx| hangar.first_login_leave(cx));
    }

    /// "Fazer depois" em Sua conta e Suas pastas.
    pub(super) fn skip_step(&mut self, cx: &mut Context<Self>) {
        match self.viewing {
            Screen::Account => self.close_account(StepOutcome::Skipped, cx),
            Screen::Folders => self.folders = Some(StepOutcome::Skipped),
            _ => return,
        }
        self.go(flow::next(flow::screens(self.access), self.viewing), cx);
    }

    pub(super) fn finish_phone(&mut self, outcome: PhoneOutcome, cx: &mut Context<Self>) {
        self.phone = Some(outcome);
        self.go(Screen::Done, cx);
    }

    fn open_hangar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        run::clear_state();
        if std::mem::take(&mut self.connect_later) { self.connect_local(window, cx); }
        let _ = self.hangar.update(cx, |hangar, cx| hangar.close_setup(window, cx));
    }

    /// Com o script rodando a entidade só sai da tela (o canal da senha e a atualização suspensa continuam); sem nada
    /// rodando, larga tudo.
    pub(super) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Fechar no meio do conserto: pára o agente, desfaz a pasta e manda o relatório com o que houve.
        self.abandon_agent();
        self.send_before_leaving(cx);
        if self.is_running() {
            let _ = self.hangar.update(cx, |hangar, cx| hangar.hide_setup(window, cx));
            return;
        }
        // Sem nada rodando o fim (ou a falha) já foi visto: o `state.json` não pode reabrir o assistente a cada início.
        run::clear_state();
        // O que falhou ao enviar tenta uma última vez; a janela some, então o resultado vai só para o diário.
        for payload in self.outbox.failed() {
            self.runtime.spawn(async move {
                let result = report::send(payload).await;
                crate::log_line(&format!("assistente: relatório reenviado ao fechar: {}", result.err().unwrap_or_else(|| "ok".into())));
            });
        }
        suspend_updates(false, cx);
        let _ = self.hangar.update(cx, |hangar, cx| hangar.close_setup(window, cx));
    }

    fn on_askpass(&mut self, request: AskpassRequest, window: &mut Window, cx: &mut Context<Self>) {
        // `--retry`: o `sudo -S` do script recusou a senha guardada; ela sai da memória e a janela volta com o aviso.
        let retry = request.retry && self.vault.answer(&request.code) != askpass::Answer::Refuse;
        if retry { self.vault.reject(); }
        match self.vault.answer(&request.code) {
            askpass::Answer::Refuse => { let _ = request.reply.send(None); }
            askpass::Answer::Known(password) => { let _ = request.reply.send(Some(password)); }
            askpass::Answer::Ask => {
                // O motivo vem do script (`app_sudo`); sem ele, o item em andamento.
                let what = Some(request.prompt.trim().to_owned()).filter(|t| !t.is_empty())
                    .or_else(|| self.runs.latest().and_then(Progress::doing_item).map(|i| i.text.clone()).filter(|t| !t.is_empty()))
                    .unwrap_or_else(|| tr("setup_sudo_reason_generic"));
                self.waiting.push(request);
                self.open_password_prompt(tr("setup_sudo_reason").replace("{motivo}", &what), window, cx);
                if retry {
                    if let Some(prompt) = self.prompt.clone() {
                        prompt.update(cx, |p, cx| { p.error = Some(tr("setup_sudo_wrong")); cx.notify(); });
                    }
                }
            }
        }
    }

    fn open_password_prompt(&mut self, reason: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.prompt.is_some() { return; }
        let input = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(tr("setup_sudo_field")));
        let wizard = cx.entity().downgrade();
        let prompt = cx.new(|_| PasswordPrompt { wizard: wizard.clone(), input: input.clone(), reason, error: None, checking: false });
        self.prompt = Some(prompt.clone());
        let (on_ok, on_close) = (wizard.clone(), wizard);
        window.open_dialog(cx, move |dialog, _, cx| {
            let checking = prompt.read(cx).checking;
            let (on_ok, on_close) = (on_ok.clone(), on_close.clone());
            popup::dialog(dialog).w(px(440.)).title(tr("setup_sudo_title")).child(prompt.clone())
                .keyboard(!checking).overlay_closable(false).close_button(!checking)
                // Enter confere a senha; o diálogo só fecha quando o sudo aceitar.
                .on_ok(move |_, window, cx| { let _ = on_ok.update(cx, |w, cx| w.submit_password(window, cx)); false })
                .on_close(move |_, window, cx| {
                    let _ = on_close.update(cx, |w, cx| if w.prompt.is_some() { w.cancel_password(window, cx) });
                })
        });
        input.update(cx, |input, cx| input.focus(window, cx));
    }

    fn submit_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = self.prompt.clone() else { return };
        let (input, checking) = { let p = prompt.read(cx); (p.input.clone(), p.checking) };
        let password = input.read(cx).value().to_string();
        if password.is_empty() || checking { return; }
        prompt.update(cx, |p, cx| { (p.checking, p.error) = (true, None); cx.notify(); });
        let (done, result) = tokio::sync::oneshot::channel();
        self.runtime.spawn_blocking(move || {
            let accepted = askpass::sudo_accepts(&password, &system::refreshed_path());
            let _ = done.send((accepted, password));
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok((accepted, password)) = result.await else { return };
            let _ = this.update_in(cx, |w, window, cx| w.password_checked(accepted, password, window, cx));
        }).detach();
    }

    fn password_checked(&mut self, accepted: Result<askpass::SudoCheck, String>, password: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = self.prompt.clone() else { return };
        match accepted {
            Ok(askpass::SudoCheck::Denied(why)) => {
                // O pedido do script recebe a senha mesmo assim: o sudo dele recusa e o script dá `sem-sudo` com a causa.
                for request in self.waiting.drain(..) { let _ = request.reply.send(Some(password.clone())); }
                self.prompt = None;
                window.defer(cx, |window, cx| window.close_dialog(cx));
                if self.after_password.take().is_some() {
                    let screen = self.failure.as_ref().map_or(Screen::Install, |f| f.screen);
                    self.fail(Failure::app(Some("sem-sudo"), format!("{}\n{why}", tr("setup_code_sem_sudo")), screen), cx);
                }
                cx.notify();
            }
            Ok(askpass::SudoCheck::Accepted) => {
                let for_git = self.after_password == Some(AfterPassword::InstallGit);
                // A senha da lista de pacotes fica para o script que o `retry` roda logo depois.
                let for_packages = self.after_password == Some(AfterPassword::RefreshPackages);
                // O pedido do script espera 600 s: com o prazo vencido o canal já fechou, e a senha não entra no cofre.
                let delivered = std::mem::take(&mut self.waiting).into_iter()
                    .fold(false, |any, request| request.reply.send(Some(password.clone())).is_ok() || any);
                self.prompt = None;
                // Adiado: fechar agora chamaria o `on_close` dentro deste update do assistente.
                window.defer(cx, |window, cx| window.close_dialog(cx));
                if delivered || for_git || for_packages { self.vault.remember(password.clone()); }
                match self.after_password.take() {
                    Some(AfterPassword::InstallGit) => self.continue_start(window, cx),
                    Some(AfterPassword::RefreshPackages) => self.refresh_packages(password, window, cx),
                    None => {}
                }
                cx.notify();
            }
            Ok(askpass::SudoCheck::Wrong) => prompt.update(cx, |p, cx| { (p.checking, p.error) = (false, Some(tr("setup_sudo_wrong"))); cx.notify(); }),
            Err(why) => prompt.update(cx, |p, cx| { (p.checking, p.error) = (false, Some(why)); cx.notify(); }),
        }
    }

    fn cancel_password(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.prompt = None;
        for request in self.waiting.drain(..) { let _ = request.reply.send(None); }
        if self.after_password.take() == Some(AfterPassword::InstallGit) {
            self.fail(Failure::app(Some("senha-cancelada"), tr("setup_sudo_cancelled"), Screen::Install), cx);
        }
        cx.notify();
    }

    /// Só para provar telas contra o mock (`HANGAR_SETUP_DEMO=<tela>`): preenche o estado da tela pedida sem rodar script.
    #[cfg(debug_assertions)]
    fn apply_demo_screen(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let mode = std::env::var("HANGAR_SETUP_DEMO").unwrap_or_default();
        if mode.is_empty() || mode == "1" || mode.starts_with("start") { return; }
        let feed = |lines: &[&str]| { let mut p = Progress::default(); for l in lines { p.feed(l); } p };
        self.agents = vec!["claude", "codex"];
        self.installed = vec!["claude", "codex", "omp", "antigravity"];
        self.agents_touched = true;
        self.precheck = Some(Vec::new());
        if mode.starts_with("phone") || mode.starts_with("done") { (self.account, self.folders) = (Some(StepOutcome::Done), Some(StepOutcome::Done)); }
        match mode.as_str() {
            "q1" => { self.viewing = Screen::Choices(Question::Agents); }
            "q2" => { self.access = Access::Connect; self.viewing = Screen::Choices(Question::Access); }
            "q3" => { self.access = Access::Connect; self.viewing = Screen::Choices(Question::Summary); }
            "install" | "slow" => {
                self.started = true;
                self.access = Access::Connect;
                self.install_since = Some(SystemTime::now() - Duration::from_secs(120));
                self.runs.install = Some(feed(&[
                    "##HANGAR-PASSO## preparar fazendo", "##HANGAR-ITEM## git ok git", "##HANGAR-PASSO## preparar ok",
                    "##HANGAR-PASSO## instalar fazendo", "##HANGAR-ITEM## backend ok servidor",
                    "##HANGAR-ITEM## claude ok Claude Code", "##HANGAR-ITEM## codex fazendo Codex",
                    "##HANGAR-PASSO## instalar ok",
                ]));
                if mode == "slow" { self.stall_shown = true; }
                self.viewing = Screen::Install;
                self.want_slides(cx);
            }
            "error" | "ja-instalado" => {
                self.started = true;
                self.access = Access::Connect;
                let (code, text) = if mode == "ja-instalado" {
                    ("ja-instalado", "já existe o serviço do Hangar (C:\\Users\\demo\\AppData\\Local\\hangar\\hangar-backend.vbs); confira a instalação que ele sobe antes de instalar outra")
                } else {
                    ("agente-nao-instalou", "Não deu pra baixar o Codex. Confira se o computador está conectado e tente de novo.")
                };
                let mut f = Failure::app(Some(code), text.into(), Screen::Install);
                f.fixes = codes::buttons(Some(code), true);
                self.failure = Some(f);
                self.report = Some("relatório de demonstração".into());
                self.agents_ready = vec![Agent::Claude];
                self.viewing = Screen::Install;
            }
            "connect" | "connect-linking" | "connect-ready" => {
                self.started = true;
                self.finished = true;
                self.access = Access::Connect;
                self.runs.install = Some(feed(&["##HANGAR-PASSO## preparar ok", "##HANGAR-PASSO## instalar ok", "##HANGAR-PASSO## final ok", "##HANGAR-FIM## ok"]));
                self.link.status = Some(Ok(match mode.as_str() {
                    "connect-linking" => connect::Shown::Steps { at: 3, download: None },
                    "connect-ready" => connect::Shown::Ready,
                    _ => connect::Shown::Unlinked,
                }));
                self.link.link_session = true;
                self.viewing = Screen::Outside;
            }
            "tailscale" => {
                self.started = true;
                self.access = Access::Tailscale;
                self.runs.install = Some(feed(&[
                    "##HANGAR-PASSO## preparar ok", "##HANGAR-PASSO## instalar ok",
                    "##HANGAR-PASSO## tailscale fazendo",
                    "##HANGAR-ITEM## tailscale ok Tailscale instalada",
                    "##HANGAR-ITEM## tailscale-conta ok Conta conectada",
                    "##HANGAR-ITEM## tailscale-https fazendo HTTPS",
                    "##HANGAR-LINK## tailscale-https https://login.tailscale.com/f/serve?node=nDemo123",
                    "##HANGAR-PENDENCIA## tailscale-https HTTPS desligado",
                    "##HANGAR-PASSO## tailscale pendente",
                    "##HANGAR-PASSO## final ok", "##HANGAR-FIM## pendente",
                ]));
                self.viewing = Screen::Outside;
            }
            "phone" | "phone-pending" => {
                self.started = true;
                self.finished = true;
                self.access = Access::Connect;
                self.runs.install = Some(feed(&["##HANGAR-PASSO## preparar ok", "##HANGAR-PASSO## instalar ok", "##HANGAR-PASSO## final ok", "##HANGAR-FIM## ok"]));
                self.link.status = Some(Ok(connect::Shown::Ready));
                if mode == "phone-pending" {
                    self.link.machine_pending = true;
                    self.link.requests = Some(Err(tr("setup_phone_machine_pending_body")));
                } else {
                    let now = super::super::side::now_seconds();
                    self.link.requests = Some(Ok(vec![connect::Device::demo_pending("dev-1", "iPhone", "K7P-4MX", now - 20.)]));
                }
                self.viewing = Screen::Phone;
            }
            "done" | "done-pending" => {
                self.started = true;
                self.finished = true;
                self.access = Access::Connect;
                self.link.status = Some(Ok(connect::Shown::Ready));
                self.app_copy = Some(AppCopy::Done);
                self.phone = Some(PhoneOutcome::Connected);
                self.runs.install = Some(feed(if mode == "done-pending" {
                    &["##HANGAR-PASSO## preparar ok", "##HANGAR-PASSO## instalar ok", "##HANGAR-PENDENCIA## agente-nao-instalou o Kimi Code não instalou", "##HANGAR-PASSO## final ok", "##HANGAR-FIM## pendente"]
                } else {
                    &["##HANGAR-PASSO## preparar ok", "##HANGAR-PASSO## instalar ok", "##HANGAR-PASSO## final ok", "##HANGAR-FIM## ok"]
                }));
                self.viewing = Screen::Done;
            }
            _ => {}
        }
    }
}

/// O corpo da janela de senha: o motivo, o campo e os dois botões.
pub(crate) struct PasswordPrompt {
    wizard: WeakEntity<SetupWizard>,
    input: Entity<InputState>,
    reason: String,
    error: Option<String>,
    checking: bool,
}

impl Render for PasswordPrompt {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let submit = self.wizard.clone();
        div().flex().flex_col().gap_3()
            .child(div().text_sm().whitespace_normal().child(self.reason.clone()))
            .child(Input::new(&self.input).aria_label(tr("setup_sudo_field")))
            .child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(tr("setup_sudo_kept")))
            .when(self.checking, |el| el.child(div().id("setup-sudo-checking").role(Role::Status).text_sm().text_color(theme::muted())
                .child(tr("setup_sudo_checking"))))
            .when_some(self.error.clone(), |el, error| el.child(div().id("setup-sudo-error").role(Role::Alert).text_sm()
                .text_color(theme::danger()).child(error)))
            .child(div().flex().justify_end().gap_2()
                .child(Button::new("setup-sudo-cancel").label(tr("setup_sudo_cancel")).disabled(self.checking)
                    .on_click(|_, window, cx| window.close_dialog(cx)))
                .child(Button::new("setup-sudo-ok").primary().label(tr("setup_sudo_ok")).disabled(self.checking)
                    .on_click(move |_, window, cx| { let _ = submit.update(cx, |w, cx| w.submit_password(window, cx)); })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob da gpui_kit (via `use super::*`) traz um `test` que colide com o atributo padrão.
    use core::prelude::v1::test;

    #[test]
    fn only_the_recorded_identity_is_ever_signalled() {
        let known = |id: &str| run::Identity::Known(id.to_owned());
        assert_eq!(stop_plan("100", &known("100")), StopPlan::Signal);
        // O pid virou outro processo (um shell do tmux depois de o app cair): nenhum sinal, nem ao grupo.
        assert_eq!(stop_plan("100", &known("200")), StopPlan::Gone);
        assert_eq!(stop_plan("100", &run::Identity::Gone), StopPlan::Gone);
        assert_eq!(stop_plan("100", &run::Identity::Unknown), StopPlan::Unverified);
        assert_eq!(stop_plan("", &known("")), StopPlan::Unverified);
        assert_eq!(stop_plan("", &known("100")), StopPlan::Unverified);
    }

    #[test]
    fn quiet_for_three_minutes_is_slow() {
        let last = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        assert!(!stalled(last, last + STALL_AFTER - Duration::from_secs(1)));
        assert!(stalled(last, last + STALL_AFTER));
        assert!(stalled(last, last + STALL_AFTER * 10));
        // Relógio que voltou (hora do sistema trocada) não vira "demorando".
        assert!(!stalled(last, last - Duration::from_secs(600)));
    }

    #[test]
    fn skip_only_what_the_script_can_go_without() {
        let two = ["claude", "codex"];
        assert_eq!(skip_for("tailscale-https", Access::Tailscale, &two), Some(Skip::Outside));
        assert_eq!(skip_for("tailscale-conta", Access::Tailscale, &two), Some(Skip::Outside));
        assert_eq!(skip_for("tailscale-https", Access::Connect, &two), None);
        assert_eq!(skip_for("codex", Access::Home, &two), Some(Skip::Agent("codex")));
        // O único agente não sai: o script exige um.
        assert_eq!(skip_for("claude", Access::Home, &["claude"]), None);
        // Item sem opção no script: só Esperar mais e Parar.
        assert_eq!(skip_for("servidor", Access::Tailscale, &two), None);
        assert_eq!(skip_for("kimi", Access::Home, &two), None);
    }

    #[test]
    fn resume_asks_only_with_a_live_identity() {
        let known = |id: &str| run::Identity::Known(id.to_owned());
        let started = "133456789012345678";
        assert_eq!(resume_plan(started, false, &known(started)), ResumePlan::Ask);
        // A leitura falhou (PowerShell lento): ainda pergunta, nunca dá como morta sem prova.
        assert_eq!(resume_plan(started, false, &run::Identity::Unknown), ResumePlan::Ask);
        // O processo sumiu, ou o número já é de outro: interrompida, sem "ainda está rodando".
        assert_eq!(resume_plan(started, false, &run::Identity::Gone), ResumePlan::Gone);
        assert_eq!(resume_plan(started, false, &known("100")), ResumePlan::Gone);
        // Sem hora de início gravada o pid pode ser de outro: interrompida, nunca adotada.
        assert_eq!(resume_plan("", false, &known("100")), ResumePlan::Gone);
        assert_eq!(resume_plan("", false, &run::Identity::Unknown), ResumePlan::Gone);
        // O FIM já está no arquivo: só mostra o fim.
        assert_eq!(resume_plan("", true, &run::Identity::Unknown), ResumePlan::Follow);
        assert_eq!(resume_plan("100", true, &run::Identity::Gone), ResumePlan::Follow);
    }

    #[test]
    fn a_requests_reading_from_before_the_answer_never_undoes_the_newer_one() {
        // A velha chega depois da nova: descartada.
        let mut link = AccountLink::default();
        let (before, after) = (link.begin_requests(), link.begin_requests());
        link.requests_read(after, false, Ok(Vec::new()));
        link.requests_read(before, true, Err("velha".to_owned()));
        assert!(matches!(&link.requests, Some(Ok(list)) if list.is_empty()));
        assert!(!link.machine_pending);
        assert!(!link.requests_loading);
        // A velha chega antes: descartada, e a nova segue esperada.
        let mut link = AccountLink::default();
        let (before, after) = (link.begin_requests(), link.begin_requests());
        link.requests_read(before, true, Err("velha".to_owned()));
        assert!(link.requests.is_none() && link.requests_loading && !link.machine_pending);
        link.requests_read(after, false, Ok(Vec::new()));
        assert!(!link.requests_loading && link.requests.is_some());
    }

    #[test]
    fn linked_or_linking_clears_the_send_error_and_the_rest_keeps_it() {
        for shown in [connect::Shown::Ready, connect::Shown::Starting, connect::Shown::Steps { at: 0, download: None }] {
            let mut link = AccountLink { error: Some("prazo".to_owned()), ..AccountLink::default() };
            link.status_read(Ok(shown));
            assert_eq!(link.error, None);
        }
        for read in [Ok(connect::Shown::Unlinked), Ok(connect::Shown::Stopped), Err("caiu".to_owned())] {
            let mut link = AccountLink { error: Some("senha errada".to_owned()), ..AccountLink::default() };
            link.status_read(read);
            assert_eq!(link.error.as_deref(), Some("senha errada"));
            assert!(link.status.is_some());
        }
    }

    #[test]
    fn the_email_sign_in_needs_a_server_that_takes_the_session() {
        assert!(!AccountLink::default().offers_sign_in(), "servidor antigo, ou ainda não lido: só o formulário de senha");
        assert!(AccountLink { link_session: true, ..AccountLink::default() }.offers_sign_in());
        assert!(!AccountLink { link_session: true, password: true, ..AccountLink::default() }.offers_sign_in(), "\"Entrar com senha\"");
    }
}
