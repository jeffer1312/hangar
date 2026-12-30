//! Túnel do Connect e Caddy como filho do servidor: sobem na ordem certa, voltam depois de cair e morrem com ele.
//!
//! No Mac nada mata o filho junto com o pai: o Caddy que sobrou é encerrado por `kill_leftover` na volta do Hangar.
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::future::Future;
use std::io;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use hangar_api::status::{ConnectStage, ConnectStep};
use serde::Serialize;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use tokio::process::{Child, Command};
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;

use super::account_devices;
use super::binaries::Package;
use super::certificate::{self, CertificateFailure};
use super::devices::Store;
use super::tunnel::{Dialer, Tunnel, TunnelConfig, TunnelHandle, TunnelState};
use super::peers::Links;
use super::preview::PREVIEW_PORT;
use super::state::{self, LinkRequest, Linked};
use super::{CONNECT_PORT, ConnectError, GUEST_PORT, WEBHOOK_PORT, binaries, config};
use hangar_core::terminal_process::{CommandTree, OwnedTree, PRIVATE_ENV_KEYS};

/// Cada subida do Caddy sem certificado pode gastar uma validação do limite semanal, que é de todas as máquinas.
const CADDY_WAITS: [u64; 5] = [5, 30, 60, 300, 900];
const HEALTHY: Duration = Duration::from_secs(60);
const STOP_GRACE: Duration = Duration::from_secs(5);
/// Quanto quem pede um site já publicado espera o túnel e o Caddy de pé.
const LOGIN_PATIENCE: Duration = Duration::from_secs(60);
const TICK: Duration = Duration::from_millis(250);
/// Prazo para a revogação na conta chegar a esta máquina.
const ACCOUNT_SYNC_EVERY: Duration = Duration::from_secs(60);
/// Certificado e conferência de fora, juntos. Estourado, nada se pede de novo: o limite semanal é de todas as máquinas.
const READY_PATIENCE: Duration = Duration::from_secs(180);
/// Depois do prazo, o Caddy segue tentando o certificado sozinho: a conferência continua, devagar.
const LATE_CHECK_EVERY: Duration = Duration::from_secs(30);
/// Queda do túnel mais curta que isto é reconexão: fica no log do túnel, não vira aviso na tela.
const TUNNEL_DOWN_ALERT: Duration = Duration::from_secs(60);
/// Quedas seguidas do Caddy a partir das quais ele está caindo, não só voltando.
const CADDY_FALLS: usize = 3;

/// Confere de fora, até o prazo, que o host do dono responde; o erro é o detalhe da última tentativa.
/// Quem dá é o servidor; sem ela, o certificado no disco basta.
pub type ReachCheck = Arc<dyn Fn(String, Duration) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>> + Send + Sync>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Status {
    /// Proxy do dono aceito pelo `frps` na sessão de agora do túnel e Caddy de pé.
    pub enabled: bool,
    /// A supervisão ligada, mesmo com o túnel entrando ou o Caddy esperando para voltar.
    pub running: bool,
    pub host: Option<String>,
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage: Option<ConnectStage>,
}

/// O passo da ligação e o último que ela atingiu antes de falhar.
#[derive(Clone)]
struct Stages {
    now: Arc<watch::Sender<Option<ConnectStage>>>,
    /// O mesmo passo, com o que só o fim da ligação lê: num valor só, nunca metade de uma publicação.
    seen: Arc<watch::Sender<Seen>>,
    reached: Arc<Mutex<Option<ConnectStep>>>,
}

#[derive(Clone, Default, PartialEq)]
struct Seen {
    stage: Option<ConnectStage>,
    /// O `failed` de agora sai sozinho quando o túnel ou o Caddy voltam: ainda não é o fim da ligação.
    passing: bool,
    /// Muda a cada ligação ou nova tentativa: quem acompanha uma não fica com o resultado da seguinte.
    attempt: u64,
}

impl Stages {
    fn new() -> Self {
        Self { now: Arc::new(watch::channel(None).0), seen: Arc::new(watch::channel(Seen::default()).0), reached: Arc::default() }
    }

    fn reached(&self) -> MutexGuard<'_, Option<ConnectStep>> {
        self.reached.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Antes do passo novo: quem acorda com ele já vê que a tentativa mudou.
    fn next_attempt(&self) {
        let _publishing = self.reached();
        self.seen.send_modify(|seen| seen.attempt += 1);
    }

    fn set(&self, stage: ConnectStage) {
        self.publish(stage, false);
    }

    fn publish(&self, mut stage: ConnectStage, passing: bool) {
        // A trava segura a publicação inteira: duas ao mesmo tempo não deixam os dois canais com passos diferentes.
        let mut reached = self.reached();
        if stage.step == ConnectStep::Failed {
            stage.at = stage.at.or(*reached);
        } else {
            *reached = Some(stage.step);
        }
        // Quem espera o passo só acorda quando ele muda, não a cada volta do laço que o confere.
        self.seen.send_if_modified(|seen| {
            let next = Seen { stage: Some(stage.clone()), passing, attempt: seen.attempt };
            *seen != next && { *seen = next; true }
        });
        self.now.send_if_modified(|now| now.as_ref() != Some(&stage) && { *now = Some(stage); true });
    }

    fn at(&self, step: ConnectStep) {
        self.set(ConnectStage::at(step));
    }

    fn fail(&self, code: &str) {
        self.set(ConnectStage::failed(code));
    }

    fn clear(&self) {
        let _publishing = self.reached();
        self.seen.send_if_modified(|seen| { seen.passing = false; seen.stage.take().is_some() });
        self.now.send_if_modified(|now| now.take().is_some());
    }
}

#[derive(Default)]
struct ChildState {
    running: bool,
    restarts: usize,
    last_exit: Option<i32>,
}

#[derive(Default)]
struct Live {
    host: Option<String>,
    active: bool,
    /// O túnel está logado agora, com ou sem endereço recusado.
    tunnel: bool,
    caddy: ChildState,
    port_error: Option<String>,
    start_error: Option<String>,
    /// O Caddy não abriu: antivírus, permissão ou programa sumido que não voltou.
    program_error: Option<ConnectError>,
    /// Túnel fora ou login recusado pelo serviço.
    login_error: Option<ConnectError>,
    /// Desde quando o túnel está fora, entre uma tentativa e outra.
    down_since: Option<tokio::time::Instant>,
    /// O serviço aceitou o login e recusou o endereço do dono.
    proxy_error: Option<ConnectError>,
    /// O `frps` aceitou o proxy do endereço do dono na sessão de agora do túnel.
    owner_up: bool,
    /// O serviço recusou o endereço destes sites à parte (convite, prévia, webhooks): o do dono segue no ar.
    site_errors: BTreeMap<String, ConnectError>,
    /// `connect.json` existe e não se leu; sai na próxima leitura que der certo.
    state_error: Option<String>,
    preview_port_error: Option<String>,
    hook_port_error: Option<String>,
}

impl Live {
    /// Queda do túnel ainda dentro de `TUNNEL_DOWN_ALERT`: reconexão, não aviso na tela.
    fn reconnecting(&self) -> bool {
        self.down_since.is_some_and(|since| since.elapsed() < TUNNEL_DOWN_ALERT)
    }

    /// O que só vale para o túnel e o Caddy desta subida.
    fn clear_run(&mut self) {
        self.tunnel = false;
        self.login_error = None;
        self.down_since = None;
        self.proxy_error = None;
        self.owner_up = false;
        self.site_errors.clear();
        self.program_error = None;
        self.caddy = ChildState::default();
    }
}

type Shared = Arc<Mutex<Live>>;

fn lock(live: &Shared) -> MutexGuard<'_, Live> {
    live.lock().unwrap_or_else(|e| e.into_inner())
}

struct Spec {
    name: &'static str,
    program: PathBuf,
    /// O pacote do programa, baixado de novo para a pasta `cwd` quando ele some.
    package: Option<Package>,
    args: Vec<OsString>,
    cwd: PathBuf,
    log: PathBuf,
    pid_file: PathBuf,
    waits: &'static [u64],
}

struct Run {
    stop: watch::Sender<bool>,
    done: oneshot::Receiver<()>,
    tunnel: TunnelHandle,
    /// Leva o estado do túnel ao `Live` e à porta do Caddy; acaba junto com o túnel.
    watcher: JoinHandle<()>,
    /// Os passos depois do download, até o site responder de fora.
    progress: Option<JoinHandle<()>>,
    /// A ligação que o Caddy serve: mudou, ele volta com os sites novos.
    linked: watch::Sender<Linked>,
}

impl Run {
    /// Abortada no meio de uma volta, ela ainda escreveria um passo por cima do da subida seguinte.
    async fn end_progress(&mut self) {
        if let Some(progress) = self.progress.take() {
            progress.abort();
            let _ = progress.await;
        }
    }

    /// Site novo entra na sessão viva do túnel, sem login novo; o Caddy volta para ler o site. Os mesmos sites
    /// de novo não mexem em nada: o pedido seguinte ao que falhou aqui repete a troca.
    fn publish(&self, linked: &Linked) -> Result<(), ConnectError> {
        let sites = config::tunnel_sites(linked)?;
        if config::tunnel_sites(&self.linked.borrow()).is_ok_and(|served| served == sites) {
            return Ok(());
        }
        self.tunnel.set_sites(sites);
        self.linked.send_replace(linked.clone());
        Ok(())
    }
}

pub struct Supervisor {
    dir: PathBuf,
    log_dir: PathBuf,
    main_port: u16,
    devices: Arc<Store>,
    /// Teste: Caddy falso e o caminho até o `frps` falso.
    programs: Option<(PathBuf, Dialer)>,
    /// Teste: o Caddy baixado deste pacote, no lugar do oficial.
    package: Option<Package>,
    reach: Option<ReachCheck>,
    live: Shared,
    stages: Stages,
    /// A entrada do Connect aberta por este servidor.
    bound: watch::Sender<bool>,
    /// A porta do convidado aberta por este servidor.
    guest_port: watch::Sender<bool>,
    /// A porta da prévia aberta por este servidor.
    preview_port: watch::Sender<bool>,
    /// A porta dos webhooks aberta por este servidor.
    hook_port: watch::Sender<bool>,
    /// A subida do servidor e um pedido da tela podem chegar juntos: sem fila, nasceriam dois de cada.
    run: tokio::sync::Mutex<Option<Run>>,
    /// Em `Arc`: a ligação aceita pela conta segue com a trava até o fim da subida, em tarefa de quem a pediu.
    linking: Arc<tokio::sync::Mutex<()>>,
    /// Paradas esperando a trava de ligar.
    halting: watch::Sender<usize>,
    peer_links: Links,
    /// O site da prévia já respondeu de fora: antes disso, publicado não quer dizer alcançável.
    preview_reached: AtomicBool,
    /// O site de webhooks (`--hook`) já respondeu de fora.
    hook_reached: AtomicBool,
    /// Conta as subidas que uma publicação fez com o Connect parado.
    publish_starts: watch::Sender<u64>,
    account_sync: AccountSync,
}

/// Leitura dos aparelhos da conta que aplica a revogação aqui.
#[derive(Clone)]
struct AccountSync {
    devices: Arc<Store>,
    /// A falha já foi registrada: serviço fora por horas daria uma linha por minuto.
    failing: Arc<AtomicBool>,
    /// Incrementado a cada recusa da máquina; leitura iniciada antes da última recusa nunca desfaz a suspensão.
    refusal_gen: Arc<AtomicU64>,
    /// Recusa e liberação passam por aqui: sem isso, uma leitura antiga que já conferiu a geração ainda
    /// desfaria a suspensão de uma recusa que terminou entre a conferência e a liberação.
    transition: Arc<Mutex<()>>,
    /// A última leitura da conta foi boa. Vira `true` na primeira leitura boa da ligação e na que vem depois
    /// de uma falha: quem depende da conta (o diretório de convidados) publica de novo aí.
    read: watch::Sender<bool>,
}

/// Como terminou uma leitura da conta.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pass {
    Read,
    /// A conta recusou a lista a esta máquina: os aparelhos da conta ficam suspensos.
    Refused,
    /// Serviço fora ou resposta ruim: os aparelhos ficam como estavam.
    Failed,
}

impl AccountSync {
    /// Serviço fora não mexe nos aparelhos: sem ele o túnel também cai. PC pendente ou desconhecido na conta
    /// mantém o túnel de pé sem a lista, e aí os aparelhos da conta ficam suspensos até uma leitura boa.
    async fn pass(&self, linked: &Linked) -> Pass {
        self.pass_since(linked, None).await
    }

    /// Aplica uma lista já lida da conta: limpa a suspensão apenas se nenhuma recusa aconteceu desde `started_gen`.
    async fn apply_read(&self, rows: &[account_devices::AccountDevice], started_gen: u64) {
        if self.refusal_gen.load(Ordering::Acquire) != started_gen { return; }
        match account_devices::apply_revocations_from(rows, &self.devices).await {
            Ok(()) => self.lift_if_current(started_gen),
            Err(failure) => {
                let error = ConnectError::from(failure);
                tracing::warn!(code = error.code, "revogação lida da conta não aplicada nesta máquina: {}", error.msg);
            }
        }
    }

    /// Libera os aparelhos da conta se nenhuma recusa aconteceu desde `started_gen`.
    fn lift_if_current(&self, started_gen: u64) {
        let _turn = self.transition.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.refusal_gen.load(Ordering::Acquire) != started_gen { return; }
        self.devices.suspend_account_devices(false);
        self.failing.store(false, Ordering::Relaxed);
        self.read.send_if_modified(|good| !std::mem::replace(good, true));
    }

    fn record_refusal(&self, suspended_before: Option<bool>) -> bool {
        let _turn = self.transition.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        self.read.send_if_modified(|good| { *good = false; false });
        self.refusal_gen.fetch_add(1, Ordering::AcqRel);
        let was = self.devices.suspend_account_devices(true);
        !suspended_before.unwrap_or(was)
    }

    /// Leitura que falhou sem recusa: a conta deixa de contar como lida, na mesma vez das liberações.
    fn mark_unread(&self) {
        let _turn = self.transition.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        self.read.send_if_modified(|good| { *good = false; false });
    }

    /// A suspensão da subida conta como recusa para leitura iniciada antes dela: só a leitura nova libera.
    fn suspend_for_start(&self) -> (bool, u64) {
        let _turn = self.transition.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let generation = self.refusal_gen.fetch_add(1, Ordering::AcqRel) + 1;
        (self.devices.suspend_account_devices(true), generation)
    }

    /// Devolve a suspensão de antes da subida, salvo se uma recusa veio depois dela.
    fn restore_after_start(&self, suspended_before: bool, start_gen: u64) {
        let _turn = self.transition.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.refusal_gen.load(Ordering::Acquire) == start_gen {
            self.devices.suspend_account_devices(suspended_before);
        }
    }

    /// `suspended_before`: a suspensão de antes da subida, que já a ligou; o aviso no log sai quando ela começa.
    async fn pass_since(&self, linked: &Linked, suspended_before: Option<bool>) -> Pass {
        let started_gen = self.refusal_gen.load(Ordering::Acquire);
        let failure = match account_devices::apply_revocations(linked, &self.devices).await {
            Ok(()) => {
                self.lift_if_current(started_gen);
                return Pass::Read;
            }
            Err(failure) => failure,
        };
        let refused = failure.machine_refused();
        let error = ConnectError::from(failure);
        // `read` volta a `false` sem avisar (só a volta a `true` interessa a quem escuta), sob a mesma trava das liberações.
        if !refused { self.mark_unread(); }
        let newly_suspended = refused && self.record_refusal(suspended_before);
        let outcome = if refused { Pass::Refused } else { Pass::Failed };
        if self.failing.swap(true, Ordering::Relaxed) && !newly_suspended {
            return outcome;
        }
        if refused {
            tracing::warn!(code = error.code, "aparelhos da conta não lidos; os que entraram pela conta ficam suspensos nesta máquina até a próxima leitura boa: {}", error.msg);
        } else {
            tracing::warn!(code = "connect_account_devices_unreadable", cause = error.code, "aparelhos da conta não lidos; os desta máquina ficam como estão: {}", error.msg);
        }
        outcome
    }

    /// A primeira leitura de uma subida, junto com o túnel: os aparelhos da conta esperam suspensos por ela, e a
    /// falha que não é recusa da conta os devolve como estavam antes, como faria a leitura antes do túnel.
    async fn first_pass(&self, linked: &Linked, suspended_before: bool, start_gen: u64) {
        if self.pass_since(linked, Some(suspended_before)).await == Pass::Failed {
            self.restore_after_start(suspended_before, start_gen);
        }
    }
}

fn main_port_message() -> String {
    format!("CP_PORT={CONNECT_PORT} é a porta do Connect")
}

fn start_failed(cause: String) -> ConnectError {
    ConnectError::new(StatusCode::INTERNAL_SERVER_ERROR, "connect_start_failed", format!("o Connect não subiu: {cause}"))
}

const CANCELLED: &str = "connect_start_cancelled";

fn cancelled() -> ConnectError {
    ConnectError::new(StatusCode::CONFLICT, CANCELLED, "a subida do Connect foi desfeita por um pedido de parada")
}

/// Conta uma parada à espera da trava de ligar até ela pegar a trava ou desistir.
struct Halting<'a>(&'a watch::Sender<usize>);

impl Drop for Halting<'_> {
    fn drop(&mut self) {
        self.0.send_modify(|waiting| *waiting -= 1);
    }
}

pub(super) async fn off_thread<T: Send + 'static>(op: impl FnOnce() -> Result<T, ConnectError> + Send + 'static) -> Result<T, ConnectError> {
    tokio::task::spawn_blocking(op).await.unwrap_or_else(|cause| Err(start_failed(cause.to_string())))
}

impl Supervisor {
    pub fn new(dir: PathBuf, log_dir: PathBuf, devices: Arc<Store>, main_port: u16) -> Self {
        let live = Live { port_error: (main_port == CONNECT_PORT).then(main_port_message), ..Live::default() };
        let account_sync = AccountSync { devices: devices.clone(), failing: Arc::default(), refusal_gen: Arc::default(), transition: Arc::default(), read: watch::channel(false).0 };
        Self { dir, log_dir, main_port, devices, account_sync, programs: None, package: None, reach: None, live: Arc::new(Mutex::new(live)),
            stages: Stages::new(), bound: watch::channel(false).0,
            guest_port: watch::channel(false).0, preview_port: watch::channel(false).0, hook_port: watch::channel(false).0,
            run: tokio::sync::Mutex::new(None), linking: Arc::default(), halting: watch::channel(0).0, peer_links: Links::default(),
            preview_reached: AtomicBool::new(false), hook_reached: AtomicBool::new(false), publish_starts: watch::channel(0).0 }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn peer_links(&self) -> &Links {
        &self.peer_links
    }

    /// Teste: Caddy falso no lugar do baixado e o túnel até o `frps` falso.
    #[doc(hidden)]
    pub fn with_programs(mut self, caddy: PathBuf, frps: Dialer) -> Self {
        self.programs = Some((caddy, frps));
        self
    }

    /// Teste: o Caddy vem deste pacote, baixado como o oficial.
    #[doc(hidden)]
    pub fn with_caddy_package(mut self, package: Package) -> Self {
        self.package = Some(package);
        self
    }

    pub fn with_reach(mut self, reach: ReachCheck) -> Self {
        self.reach = Some(reach);
        self
    }

    /// O passo da ligação; muda a cada passo e volta a `None` quando a supervisão para.
    pub fn stages(&self) -> watch::Receiver<Option<ConnectStage>> {
        self.stages.now.subscribe()
    }

    /// Muda a cada subida que uma publicação (convite, prévia, webhooks) faz com o Connect parado: ela chega ao `ready`
    /// como uma ligação, e as máquinas precisam do mesmo aviso. Publicar com a supervisão de pé não muda.
    pub fn publish_starts(&self) -> watch::Receiver<u64> {
        self.publish_starts.subscribe()
    }

    /// O último passo atingido: com `failed`, é onde a ligação parou.
    pub fn reached(&self) -> Option<ConnectStep> {
        *self.stages.reached()
    }

    fn port_refusal(&self) -> Option<ConnectError> {
        (self.main_port == CONNECT_PORT).then(|| ConnectError::new(StatusCode::CONFLICT, "connect_port_is_main", main_port_message()))
    }

    pub fn port_opened(&self) {
        lock(&self.live).port_error = None;
        self.bound.send_replace(true);
    }

    /// Com a porta na mão de outro processo, o Caddy entregaria a internet a ele.
    pub fn port_failed(&self, error: String) {
        lock(&self.live).port_error = Some(error);
        self.bound.send_replace(false);
    }

    pub fn guest_port_opened(&self) {
        self.guest_port.send_replace(true);
    }

    pub fn preview_port_opened(&self) {
        lock(&self.live).preview_port_error = None;
        self.preview_port.send_replace(true);
    }

    /// A causa vai junto da recusa ao abrir a prévia.
    pub fn preview_port_failed(&self, error: String) {
        lock(&self.live).preview_port_error = Some(error);
        self.preview_port.send_replace(false);
    }

    pub fn hook_port_opened(&self) {
        lock(&self.live).hook_port_error = None;
        self.hook_port.send_replace(true);
    }

    /// A causa vai junto da recusa ao publicar webhooks.
    pub fn hook_port_failed(&self, error: String) {
        lock(&self.live).hook_port_error = Some(error);
        self.hook_port.send_replace(false);
    }

    pub fn hook_port_open(&self) -> bool {
        *self.hook_port.borrow()
    }

    pub fn hook_port_error(&self) -> Option<String> {
        lock(&self.live).hook_port_error.clone()
    }

    pub fn hook_reached(&self) -> bool {
        self.hook_reached.load(Ordering::Relaxed)
    }

    /// Ilegível é erro, nunca "não ligado": a causa também fica em `status().error`.
    pub async fn read_linked(&self) -> Result<Option<Linked>, ConnectError> {
        let dir = self.dir.clone();
        let read = off_thread(move || state::read(&dir)).await;
        lock(&self.live).state_error = read.as_ref().err().map(|error| error.msg.clone());
        read
    }

    /// Para o app religar esta máquina com o nome que ela tinha.
    pub async fn previous_name(&self) -> Option<state::PreviousName> {
        let dir = self.dir.clone();
        off_thread(move || Ok(state::previous_name(&dir))).await.ok().flatten()
    }

    pub async fn linked(&self) -> Option<Linked> {
        self.read_linked().await.ok().flatten()
    }

    pub fn status(&self) -> Status {
        let live = lock(&self.live);
        let caddy = &live.caddy;
        let falling = (caddy.restarts >= CADDY_FALLS).then(|| {
            let exit = caddy.last_exit.map_or_else(|| "desconhecida".to_owned(), |code| code.to_string());
            format!("caddy caiu {} vezes (saída {exit}); veja connect-caddy.log na pasta de logs do Hangar", caddy.restarts)
        });
        let coded = |error: &Option<ConnectError>| error.as_ref().map(|error| error.msg.clone());
        let login_error = live.login_error.as_ref().filter(|_| !live.reconnecting()).map(|error| error.msg.clone());
        let error = live.port_error.clone().or_else(|| live.state_error.clone()).or_else(|| self.devices.fault().map(str::to_owned))
            .or_else(|| live.start_error.clone()).or_else(|| coded(&live.program_error)).or_else(|| coded(&live.proxy_error))
            .or(login_error).or(falling)
            .or_else(|| live.site_errors.values().next().map(|error| error.msg.clone()));
        // Logado não basta: depois de uma reconexão, o `frps` ainda pode recusar o endereço do dono.
        Status { enabled: live.owner_up && live.caddy.running, running: live.active, host: live.host.clone(), error,
            stage: self.stages.now.borrow().clone() }
    }

    /// A máquina está ligada ao Connect ou deveria estar: supervisão de pé, subida já tentada nesta vida (o `host` sai
    /// só no `forget`) ou `connect.json` ilegível. Sem disco: quem pergunta a cada poucos segundos não relê o arquivo.
    pub fn linked_hint(&self) -> bool {
        let live = lock(&self.live);
        live.active || live.host.is_some() || live.state_error.is_some()
    }

    async fn halt(&self, run: &mut Option<Run>) {
        if let Some(mut run) = run.take() {
            run.end_progress().await;
            let Run { stop, done, tunnel, watcher, .. } = run;
            let _ = stop.send(true);
            tunnel.stop().await;
            // Depois do túnel parado o vigia não escreve mais: o último estado dele não volta ao `Live`.
            let _ = watcher.await;
            let _ = done.await;
        }
        let mut live = lock(&self.live);
        live.active = false;
        live.clear_run();
    }

    /// O Caddy e o pacote dele, para baixar de novo se o programa sumir.
    async fn caddy(&self) -> Result<(PathBuf, Option<Package>), ConnectError> {
        let package = match (&self.package, &self.programs) {
            (Some(package), _) => package.clone(),
            (None, Some((caddy, _))) => return Ok((caddy.clone(), None)),
            (None, None) => binaries::local()?,
        };
        let stages = &self.stages;
        let program = binaries::fetch_with(&package, &self.dir, |done, total| stages.set(ConnectStage::downloading(done, total))).await?;
        Ok((program, Some(package)))
    }

    /// Devolve também se o túnel sobe pelo proxy do ambiente.
    fn tunnel_config(&self, linked: &Linked) -> Result<(TunnelConfig, bool), ConnectError> {
        let (sites, token, key) = (config::tunnel_sites(linked)?, linked.frps_token.clone(), linked.machine_key.clone());
        Ok(match &self.programs {
            Some((_, frps)) => (TunnelConfig { dialer: frps.clone(), token, machine_key: key, hostname: "teste".to_owned(), sites }, false),
            None => {
                let endpoint = config::frps(linked)?;
                let through_proxy = endpoint.proxy.is_some();
                (TunnelConfig::new(endpoint, token, key, sites), through_proxy)
            }
        })
    }

    fn spec(&self, name: &'static str, program: PathBuf, package: Option<Package>, args: Vec<OsString>, waits: &'static [u64]) -> Spec {
        Spec { name, program, package, args, waits, cwd: self.dir.clone(), log: self.log_dir.join(format!("connect-{name}.log")),
            pid_file: pid_file(&self.dir, name) }
    }

    async fn launch(&self, linked: &Linked) -> Result<Run, ConnectError> {
        if let Some(refusal) = self.port_refusal() {
            return Err(refusal);
        }
        let dir = self.dir.clone();
        off_thread(move || state::protect(&dir)).await?;
        let (tunnel_config, through_proxy) = self.tunnel_config(linked)?;
        // O `frpc` de antes seguraria os mesmos nomes no `frps`, e o túnel novo teria os proxies recusados.
        retire_frpc(&self.dir).await?;
        // Quem para espera esta subida com a trava de ligar: o pedido de parada não espera o download, que vai a 2 min.
        let mut halting = self.halting.subscribe();
        let (caddy, package) = tokio::select! {
            fetched = self.caddy() => fetched?,
            _ = halting.wait_for(|waiting| *waiting > 0) => return Err(cancelled()),
        };
        self.stages.at(ConnectStep::TunnelLogin);
        kill_leftover(&self.dir, "caddy").await?;
        let caddyfile = self.dir.join("Caddyfile");
        let caddy_text = config::render_caddyfile(linked, &self.dir)?;
        let caddy_path = caddyfile.clone();
        off_thread(move || state::write_private(&caddy_path, caddy_text.as_bytes())).await?;
        let (linked_tx, linked_rx) = watch::channel(linked.clone());
        let sites = Sites { file: caddyfile.clone(), dir: self.dir.clone(), linked: linked_rx, guest: Port::new(self.guest_port.subscribe()),
            preview: Port::new(self.preview_port.subscribe()), hook: Port::new(self.hook_port.subscribe()) };
        let caddy = self.spec("caddy", caddy, package, vec!["run".into(), "--config".into(), caddyfile.into_os_string(),
            "--adapter".into(), "caddyfile".into()], &CADDY_WAITS);
        let (stop, stop_rx) = watch::channel(false);
        let (sync, synced) = (self.account_sync.clone(), linked.clone());
        tokio::spawn(every(ACCOUNT_SYNC_EVERY, stop_rx.clone(), move || {
            let (sync, linked) = (sync.clone(), synced.clone());
            async move { sync.pass(&linked).await; }
        }));
        let tunnel = Tunnel::start(tunnel_config);
        let (logged, logged_rx) = watch::channel(false);
        let watcher = tokio::spawn(watch_tunnel(tunnel.events(), self.live.clone(), logged));
        let gate = Gate { logged: logged_rx, bound: self.bound.subscribe(), sites };
        let (done_tx, done) = oneshot::channel();
        let live = self.live.clone();
        lock(&self.live).active = true;
        // O sinal de morte do Linux segue a thread que criou o filho, e um worker do tokio pode sair antes
        // (`block_in_place`): esta thread vive tanto quanto o Caddy.
        let spawned = std::thread::Builder::new().name("connect-supervisor".to_owned()).spawn(move || {
            supervise_on_thread(caddy, gate, live, stop_rx);
            let _ = done_tx.send(());
        });
        let progress = tokio::spawn(progress(self.live.clone(), self.stages.clone(), linked.host.clone(),
            self.dir.join("caddy").join("certificates"), self.reach.clone(), through_proxy));
        let run = Run { stop, done, tunnel, watcher, progress: Some(progress), linked: linked_tx };
        match spawned {
            Ok(_) => Ok(run),
            Err(cause) => {
                self.halt(&mut Some(run)).await;
                Err(start_failed(cause.to_string()))
            }
        }
    }

    /// Falha fica também em `status().error`: a subida do servidor não tem quem leia o retorno.
    pub async fn start(&self, linked: &Linked) -> Result<(), ConnectError> {
        let mut run = self.run.lock().await;
        self.halt(&mut run).await;
        {
            let mut live = lock(&self.live);
            live.host = Some(linked.host.clone());
            live.start_error = None;
            // A subida pode baixar o Caddy por minutos: nesse tempo a tela não pode mostrar "parado".
            live.active = true;
        }
        self.stages.at(ConnectStep::DownloadingCaddy);
        // Suspensos antes do túnel e até a primeira leitura, que corre junto com a subida: aparelho revogado na conta
        // com a máquina desligada não entra nem por um minuto, e a subida não espera o serviço responder.
        let (suspended_before, start_gen) = self.account_sync.suspend_for_start();
        // A falha aparece na hora, sem esperar a leitura da conta que corre junto.
        let launch = async {
            let launched = self.launch(linked).await;
            if let Err(error) = &launched {
                self.launch_failed(error);
            }
            launched
        };
        let ((), launched) = tokio::join!(self.account_sync.first_pass(linked, suspended_before, start_gen), launch);
        *run = Some(launched?);
        Ok(())
    }

    /// A tarefa da subida acabou sem resposta (pânico): sem isto, `running` e o passo ficariam presos.
    pub fn start_interrupted(&self, cause: &str) {
        self.launch_failed(&start_failed(cause.to_owned()));
    }

    fn launch_failed(&self, error: &ConnectError) {
        let mut live = lock(&self.live);
        live.active = false;
        // Parada pedida não é falha: quem parou limpa o passo.
        if error.code == CANCELLED {
            return;
        }
        tracing::warn!(code = error.code, "o Connect não subiu: {}", error.msg);
        live.start_error = Some(error.msg.clone());
        self.stages.fail(error.code);
    }

    /// A trava de ligar para parar: a subida que a segura desiste do download do Caddy em vez de terminá-lo.
    async fn lock_to_halt(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.halting.send_modify(|waiting| *waiting += 1);
        let _waiting = Halting(&self.halting);
        self.linking.lock().await
    }

    pub async fn stop(&self) {
        // Depois da subida da ligação em curso: parada antes dela seria desfeita quando ela terminasse.
        let _linking = self.lock_to_halt().await;
        let mut run = self.run.lock().await;
        self.halt(&mut run).await;
        self.stages.clear();
    }

    /// Volta da ligação gravada, na subida do servidor.
    pub async fn resume(&self) {
        // Desligar entre a leitura e a subida religaria o que acabou de ser apagado.
        let _linking = self.linking.lock().await;
        let read = self.read_linked().await;
        let Ok(Some(linked)) = read else {
            // Desligada também guarda o `frpc` de versões antigas, e o antivírus segue avisando dele.
            if matches!(read, Ok(None)) && let Err(error) = retire_frpc(&self.dir).await {
                tracing::warn!(code = error.code, "frpc antigo não parou: {}", error.msg);
            }
            return;
        };
        match linked.identity() {
            Ok(identity) => self.devices.set_identity(Some(identity)),
            Err(error) => tracing::warn!(code = error.code, "identidade do Connect ilegível"),
        }
        // A causa fica em `status().error`.
        let _ = self.start(&linked).await;
    }

    /// A conta e o registro, com os erros de sempre. Na volta já valem `host`, `running` e o passo do download;
    /// a subida segue por `finish_link`, que quem chama pode deixar em tarefa. Quem pede de novo a mesma ligação
    /// com a supervisão parada só tenta subir outra vez.
    pub async fn begin_link(&self, request: LinkRequest) -> Result<Linking, ConnectError> {
        let held = self.linking.clone().lock_owned().await;
        // O passo atingido fica como está até a conta: a recusa abaixo não pode apagar o da ligação em curso.
        if let Some(refusal) = self.port_refusal() {
            return Err(refusal);
        }
        let read = self.read_linked().await;
        if let Ok(Some(saved)) = read.as_ref() {
            let same = saved.account == request.account && saved.machine_id == request.machine_name;
            if !same || lock(&self.live).active {
                return Err(ConnectError::new(StatusCode::CONFLICT, "connect_already_linked", "esta máquina já está ligada ao Connect"));
            }
            self.devices.set_identity(Some(saved.identity()?));
            return Ok(self.linking(saved.clone(), held).await);
        }
        self.stages.at(ConnectStep::SigningIn);
        let registered = self.register(&request, read.is_err()).await;
        let linked = registered.inspect_err(|_| self.stages.clear())?;
        Ok(self.linking(linked, held).await)
    }

    async fn register(&self, request: &LinkRequest, unreadable: bool) -> Result<Linked, ConnectError> {
        let previous = state::previous_key(&self.dir, request);
        let linked = state::register(request, previous.as_deref(), || self.stages.at(ConnectStep::Registering)).await?;
        let (dir, saved) = (self.dir.clone(), linked.clone());
        off_thread(move || {
            // Só depois do registro: senha errada não tira do lugar um arquivo bom que falhou por um instante.
            if unreadable {
                state::set_aside(&dir)?;
            }
            state::write(&dir, &saved)
        }).await?;
        lock(&self.live).state_error = None;
        self.devices.set_identity(Some(linked.identity()?));
        Ok(linked)
    }

    /// "Tentar de novo": a ligação gravada sobe outra vez sem passar pela conta; chave e certificado ficam.
    pub async fn begin_retry(&self) -> Result<Linking, ConnectError> {
        let held = self.linking.clone().lock_owned().await;
        if let Some(refusal) = self.port_refusal() {
            return Err(refusal);
        }
        let Some(linked) = self.read_linked().await? else {
            return Err(ConnectError::new(StatusCode::CONFLICT, "connect_not_linked", "esta máquina não está ligada ao Connect"));
        };
        self.devices.set_identity(Some(linked.identity()?));
        Ok(self.linking(linked, held).await)
    }

    async fn linking(&self, linked: Linked, held: tokio::sync::OwnedMutexGuard<()>) -> Linking {
        // Os passos da subida anterior regravariam o passo dela (`failed` ou o túnel entrando) por cima deste.
        if let Some(run) = self.run.lock().await.as_mut() {
            run.end_progress().await;
        }
        {
            let mut live = lock(&self.live);
            live.host = Some(linked.host.clone());
            // `start` só limparia a tentativa anterior depois da resposta, que sairia com o erro dela.
            live.start_error = None;
            live.clear_run();
            live.active = true;
        }
        self.stages.next_attempt();
        self.stages.at(ConnectStep::DownloadingCaddy);
        Linking { linked, _held: held }
    }

    /// A subida da ligação aceita; desligar espera por ela, como esperava pela ligação inteira. Falha ao subir o túnel
    /// e o Caddy devolve o erro, mas a ligação fica gravada: o serviço já trocou a chave.
    pub async fn finish_link(&self, linking: Linking) -> Result<(), ConnectError> {
        self.start(&linking.linked).await
    }

    /// Primeiro uso de um site: o proxy entra na sessão viva do túnel e o Caddy, que só lê a configuração ao subir,
    /// volta uma vez. Gravado antes da troca, nada repete isso. Cancelada no meio deixaria o Connect parado: quem chama
    /// usa tarefa própria. Devolve a ligação e se esta foi a primeira publicação do site.
    async fn publish(&self, port: &watch::Sender<bool>, closed: ConnectError, published: fn(&mut Linked) -> &mut bool,
                     limit: Option<(tokio::time::Instant, &str)>) -> Result<(Linked, bool), ConnectError> {
        let expired = || ConnectError::new(StatusCode::GATEWAY_TIMEOUT, "connect_guest_timeout", "o prazo para iniciar a publicação do convite venceu");
        let _linking = match limit {
            Some((deadline, _)) => tokio::time::timeout_at(deadline, self.linking.lock()).await.map_err(|_| expired())?,
            None => self.linking.lock().await,
        };
        if !*port.borrow() {
            return Err(closed);
        }
        let Some(mut linked) = self.read_linked().await? else {
            return Err(ConnectError::new(StatusCode::CONFLICT, "connect_not_linked", "esta máquina não está ligada ao Connect"));
        };
        if let Some((deadline, expected)) = limit {
            if tokio::time::Instant::now() >= deadline { return Err(expired()); }
            if linked.guest_host != expected {
                return Err(ConnectError::new(StatusCode::CONFLICT, "connect_guest_changed", "o endereço do convite mudou"));
            }
        }
        if *published(&mut linked) {
            // Troca anterior que falhou depois de gravar: parado, o pedido do dono religa; de pé, repete a troca.
            self.serve_published(&linked).await?;
            return Ok((linked, false));
        }
        *published(&mut linked) = true;
        let (dir, saved) = (self.dir.clone(), linked.clone());
        let deadline = limit.map(|(deadline, _)| deadline);
        off_thread(move || {
            // A fila de escrita também pode consumir o prazo. Após gravar, a troca precisa terminar.
            if deadline.is_some_and(|end| tokio::time::Instant::now() >= end) { return Err(expired()); }
            state::write(&dir, &saved)
        }).await?;
        self.serve_published(&linked).await?;
        Ok((linked, true))
    }

    /// De pé, o site entra na supervisão viva; parado, a subida o leva.
    async fn serve_published(&self, linked: &Linked) -> Result<(), ConnectError> {
        let run = self.run.lock().await;
        let active = lock(&self.live).active;
        match run.as_ref().filter(|_| active) {
            Some(run) => run.publish(linked),
            None => {
                drop(run);
                self.start(linked).await?;
                self.publish_starts.send_modify(|starts| *starts += 1);
                Ok(())
            }
        }
    }

    pub async fn publish_guest(&self) -> Result<Linked, ConnectError> {
        self.publish_guest_with(None).await
    }

    /// A solicitação vale apenas para o host conferido antes de entrar na fila.
    ///
    /// # Errors
    /// Recusa uma solicitação vencida, uma troca de host ou uma falha de publicação.
    pub async fn publish_guest_until(&self, deadline: tokio::time::Instant, expected: &str) -> Result<Linked, ConnectError> {
        self.publish_guest_with(Some((deadline, expected))).await
    }

    async fn publish_guest_with(&self, limit: Option<(tokio::time::Instant, &str)>) -> Result<Linked, ConnectError> {
        let closed = ConnectError::new(StatusCode::CONFLICT, "connect_guest_port_closed", format!("a porta do convite ({GUEST_PORT}) não abriu neste servidor"));
        let (linked, _) = self.publish(&self.guest_port, closed, |linked| &mut linked.guest_published, limit).await?;
        if let Some(refused) = self.site_refused(&linked.guest_host) {
            return Err(refused);
        }
        Ok(linked)
    }

    /// Devolve o host da prévia e se quem chama ainda precisa esperar o site abrir de fora. Vale até a primeira
    /// resposta (`preview_answered`), não só na publicação: o segundo pedido não solta link de site que nunca abriu.
    pub async fn publish_preview(&self) -> Result<(String, bool), ConnectError> {
        let cause = lock(&self.live).preview_port_error.clone().map(|error| format!(": {error}")).unwrap_or_default();
        let closed = ConnectError::new(StatusCode::CONFLICT, "connect_preview_port_closed", format!("a porta da prévia ({PREVIEW_PORT}) não abriu neste servidor{cause}"));
        let (linked, first) = self.publish(&self.preview_port, closed, |linked| &mut linked.preview_published, None).await?;
        // Sem o túnel e o Caddy de pé o link sairia sem abrir para ninguém. Na primeira publicação quem espera é a conferência de fora.
        if !first && !self.until_enabled().await {
            let cause = self.status().error.map(|error| format!(": {error}")).unwrap_or_default();
            return Err(ConnectError::new(StatusCode::CONFLICT, "connect_not_running", format!("o Connect não está de pé nesta máquina{cause}")));
        }
        if let Some(refused) = self.site_refused(&linked.preview_host) {
            return Err(refused);
        }
        Ok((linked.preview_host, !self.preview_reached.load(Ordering::Relaxed)))
    }

    /// Por que o site `host` está sem certificado; `None` com ele no disco ou sem recusa registrada.
    pub async fn certificate_failure(&self, host: &str) -> Option<CertificateFailure> {
        let (certs, log, host) = (self.dir.join("caddy").join("certificates"), self.log_dir.join("connect-caddy.log"), host.to_owned());
        tokio::task::spawn_blocking(move || if has_certificate(&certs, &host) { None } else { certificate::last_failure(&log, &host) })
            .await.ok().flatten()
    }

    /// O serviço recusou o endereço deste site: o link não abriria para ninguém.
    fn site_refused(&self, host: &str) -> Option<ConnectError> {
        lock(&self.live).site_errors.get(host).cloned()
    }

    /// Desiste antes do prazo quando a subida falhou: esperar não a muda.
    async fn until_enabled(&self) -> bool {
        let deadline = Instant::now() + LOGIN_PATIENCE;
        loop {
            let status = self.status();
            if status.enabled { return true; }
            if !status.running || Instant::now() >= deadline { return false; }
            tokio::time::sleep(TICK).await;
        }
    }

    /// Uma leitura dos aparelhos da conta, a mesma que o laço faz a cada `ACCOUNT_SYNC_EVERY`.
    pub async fn sync_account_devices(&self, linked: &Linked) {
        let _ = self.account_sync.pass(linked).await;
    }

    /// Geração atual de recusas da conta: capturada antes de `account_devices::list` para não aplicar resposta antiga.
    pub fn account_refusal_gen(&self) -> u64 {
        self.account_sync.refusal_gen.load(Ordering::Acquire)
    }

    /// Aproveita uma leitura boa feita pela rota da tela para liberar os aparelhos da conta na hora, desde que
    /// iniciada após a última recusa (`started_gen`).
    pub async fn note_account_devices(&self, rows: &[account_devices::AccountDevice], started_gen: u64) {
        self.account_sync.apply_read(rows, started_gen).await;
    }

    /// Muda para `true` quando a conta passa a ser lida: Connect ligado depois da subida ou PC liberado na conta.
    pub fn account_read(&self) -> watch::Receiver<bool> {
        self.account_sync.read.subscribe()
    }

    /// Onde a ligação terminou: `ready` ou o passo em que falhou; parada ou desligada no meio devolve `None`. Queda
    /// do túnel ou do Caddy, que se desfaz sozinha, só conta se durar `READY_PATIENCE`. Vale para a tentativa de
    /// agora: outra que começa depois encerra a espera com `None`.
    pub fn link_end(&self) -> impl Future<Output = Option<ConnectStep>> + '_ {
        let mut seen = self.stages.seen.subscribe();
        let attempt = seen.borrow_and_update().attempt;
        // Passo, indicador e tentativa saem do mesmo valor: a falha final é o `at` dele, não uma leitura à parte.
        let current = move |seen: &Seen| seen.stage.clone().filter(|_| seen.attempt == attempt);
        async move {
            loop {
                let ended = seen.wait_for(|seen| current(seen).is_none_or(|stage| matches!(stage.step, ConnectStep::Ready | ConnectStep::Failed)))
                    .await.ok()?.clone();
                let stage = current(&ended)?;
                if stage.step == ConnectStep::Ready {
                    return Some(stage.step);
                }
                if !ended.passing {
                    return stage.at;
                }
                let back = seen.wait_for(|seen| current(seen).is_none_or(|stage| stage.step != ConnectStep::Failed) || !seen.passing);
                let waited = tokio::time::timeout(READY_PATIENCE, back).await.map(|back| back.is_ok());
                match waited {
                    Err(_) => {
                        let now = seen.borrow_and_update().clone();
                        match current(&now) {
                            None => return None,
                            Some(stage) if stage.step == ConnectStep::Failed => return stage.at,
                            Some(_) => {}
                        }
                    }
                    Ok(false) => return None,
                    Ok(true) => {}
                }
            }
        }
    }

    pub fn preview_answered(&self) {
        self.preview_reached.store(true, Ordering::Relaxed);
    }

    /// Devolve o host `--hook` e se quem chama ainda precisa esperar o site abrir de fora.
    pub async fn publish_hook(&self) -> Result<(String, bool), ConnectError> {
        let cause = lock(&self.live).hook_port_error.clone().map(|error| format!(": {error}")).unwrap_or_default();
        let closed = ConnectError::new(StatusCode::CONFLICT, "connect_hook_port_closed", format!("a porta de webhooks ({WEBHOOK_PORT}) não abriu neste servidor{cause}"));
        let (linked, first) = self.publish(&self.hook_port, closed, |linked| &mut linked.hook_published, None).await?;
        let host = linked.resolved_hook_host().ok_or_else(Linked::invalid)?;
        if !first && !self.until_enabled().await {
            let cause = self.status().error.map(|error| format!(": {error}")).unwrap_or_default();
            return Err(ConnectError::new(StatusCode::CONFLICT, "connect_not_running", format!("o Connect não está de pé nesta máquina{cause}")));
        }
        if let Some(refused) = self.site_refused(&host) {
            return Err(refused);
        }
        Ok((host, !self.hook_reached.load(Ordering::Relaxed)))
    }

    pub fn hook_answered(&self) {
        self.hook_reached.store(true, Ordering::Relaxed);
    }

    /// Credencial de aparelho fica: ela vale também no Tailscale.
    pub async fn forget(&self) -> Result<(), ConnectError> {
        let _linking = self.lock_to_halt().await;
        let mut run = self.run.lock().await;
        // Desligado primeiro no disco: se parar o Caddy falhar, a próxima subida não religa.
        let dir = self.dir.clone();
        off_thread(move || state::remove(&dir)).await?;
        self.preview_reached.store(false, Ordering::Relaxed);
        self.hook_reached.store(false, Ordering::Relaxed);
        // A próxima ligação avisa de novo na primeira leitura boa.
        self.account_sync.read.send_replace(false);
        self.devices.set_identity(None);
        self.halt(&mut run).await;
        // Subida que falhou antes da supervisão deixa de pé o filho de uma vida anterior.
        let frpc = retire_frpc(&self.dir).await;
        let caddy = kill_leftover(&self.dir, "caddy").await;
        let dir = self.dir.clone();
        let removed = off_thread(move || state::remove_files(&dir)).await;
        {
            let mut live = lock(&self.live);
            let port_error = live.port_error.take();
            *live = Live { port_error, ..Live::default() };
        }
        self.stages.clear();
        *self.stages.reached() = None;
        frpc.and(caddy).and(removed)
    }
}

/// A ligação aceita pela conta e gravada, com a trava de ligar: desligar no meio da subida espera por ela.
pub struct Linking {
    linked: Linked,
    _held: tokio::sync::OwnedMutexGuard<()>,
}

/// Do túnel ao site conferido de fora. Falha do túnel ou do Caddy antes do site de pé aparece como `failed` e sai
/// quando eles voltam; o prazo do certificado e da conferência encerra em `failed` com o túnel e o Caddy de pé.
/// `through_proxy`: o túnel sobe pelo proxy do ambiente.
async fn progress(live: Shared, stages: Stages, host: String, certs: PathBuf, reach: Option<ReachCheck>, through_proxy: bool) {
    loop {
        let (stage, passing) = {
            let live = lock(&live);
            // Queda curta segue como túnel entrando: o `failed` apareceria na tela durante a reconexão.
            let login_error = live.login_error.as_ref().filter(|_| !live.reconnecting());
            let failure = login_error.or(live.proxy_error.as_ref()).or(live.program_error.as_ref()).map(|error| error.code);
            // Porta na mão de outro processo segura o Caddy; as quedas seguidas dele seguem tentando. As duas podem sair sozinhas.
            let blocked = live.port_error.as_ref().map(|_| "connect_port_busy");
            let falling = (!live.caddy.running && live.caddy.restarts >= CADDY_FALLS).then_some("connect_child_down");
            match failure.or(blocked).or(falling) {
                // A recusa do login pelo serviço não passa sozinha como uma queda da rede.
                Some(code) => (ConnectStage::failed(code), code != "connect_tunnel_login_refused"),
                None if !live.tunnel => (ConnectStage::at(ConnectStep::TunnelLogin), false),
                None if !live.caddy.running => (ConnectStage::at(ConnectStep::StartingSite), false),
                None => break,
            }
        };
        stages.publish(stage, passing);
        tokio::time::sleep(TICK).await;
    }
    stages.at(ConnectStep::Certificate);
    // A conferência de fora sai sem proxy e não chegaria onde só o túnel chega por ele: aí valem o certificado no disco,
    // o proxy do dono aceito pelo `frps` e o Caddy de pé.
    let reach = reach.filter(|_| !through_proxy);
    let deadline = tokio::time::Instant::now() + READY_PATIENCE;
    loop {
        let certified = has_certificate(&certs, &host);
        if certified && (reach.is_some() || serving(&live)) {
            break;
        }
        if tokio::time::Instant::now() >= deadline {
            let code = if certified { not_serving(&live) } else { "connect_certificate_timeout" };
            tracing::warn!(code, "o site do Connect não ficou pronto no prazo; segue tentando");
            stages.fail(code);
            return late_checks(&live, &stages, &host, &certs, reach.as_ref()).await;
        }
        tokio::time::sleep(TICK).await;
    }
    let Some(reach) = reach else {
        stages.at(ConnectStep::Ready);
        return;
    };
    stages.at(ConnectStep::CheckingOutside);
    if let Err(detail) = reach(host.clone(), deadline.saturating_duration_since(tokio::time::Instant::now())).await {
        tracing::warn!(code = "connect_outside_unreachable", "o site do Connect não respondeu de fora no prazo: {detail}");
        stages.fail("connect_outside_unreachable");
        return late_checks(&live, &stages, &host, &certs, Some(&reach)).await;
    }
    stages.at(ConnectStep::Ready);
}

/// Depois do prazo, sem pedir nada de novo: o site que abre tarde ainda chega a `ready`, e com ele o aviso às máquinas.
/// Vive na tarefa de passos, que a parada, o desligar e a nova subida abortam.
async fn late_checks(live: &Shared, stages: &Stages, host: &str, certs: &Path, reach: Option<&ReachCheck>) {
    loop {
        tokio::time::sleep(LATE_CHECK_EVERY).await;
        if !has_certificate(certs, host) {
            continue;
        }
        let open = match reach {
            Some(reach) => reach(host.to_owned(), LATE_CHECK_EVERY).await.is_ok(),
            None => serving(live),
        };
        if !open {
            continue;
        }
        tracing::info!(code = "connect_ready_late", "o site do Connect abriu de fora depois do prazo");
        stages.at(ConnectStep::Ready);
        return;
    }
}

/// Sem a conferência de fora, o site do dono só está no ar com o proxy dele aceito na sessão de agora e o Caddy de pé.
fn serving(live: &Shared) -> bool {
    let live = lock(live);
    live.owner_up && live.caddy.running
}

/// Por que o site do dono não ficou no ar com o certificado pronto: a falha que o túnel ou o Caddy já disseram, senão
/// o proxy dele sem aceite do `frps`.
fn not_serving(live: &Shared) -> &'static str {
    let live = lock(live);
    live.login_error.as_ref().or(live.proxy_error.as_ref()).or(live.program_error.as_ref())
        .map_or("connect_outside_unreachable", |error| error.code)
}

/// O Caddy grava em `certificates/<emissor>/<host>/<host>.crt`. Poucas entradas locais: lidas sem thread à parte.
fn has_certificate(certs: &Path, host: &str) -> bool {
    std::fs::read_dir(certs).into_iter().flatten().flatten()
        .any(|issuer| issuer.path().join(host).join(format!("{host}.crt")).is_file())
}

/// Relê a conta de tempos em tempos até a parada da supervisão.
/// Sem a parada (supervisão que não subiu), o canal fechado também encerra.
async fn every<F: std::future::Future<Output = ()>>(period: Duration, mut stop: watch::Receiver<bool>, mut pass: impl FnMut() -> F) {
    let mut ticks = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = ticks.tick() => pass().await,
            changed = stop.changed() => if changed.is_err() || *stop.borrow() { return },
        }
    }
}

fn pid_file(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.pid"))
}

fn supervise_on_thread(caddy: Spec, gate: Gate, live: Shared, stop: watch::Receiver<bool>) {
    let panicked = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => std::panic::catch_unwind(AssertUnwindSafe(|| runtime.block_on(keep(caddy, live.clone(), gate, stop)))).is_err(),
        Err(_) => true,
    };
    let mut live = lock(&live);
    live.active = false;
    live.caddy.running = false;
    if panicked {
        live.start_error = Some("o supervisor do Connect parou".to_owned());
    }
}

/// Leva o estado do túnel ao `Live` e à porta do Caddy até o túnel acabar.
async fn watch_tunnel(mut states: watch::Receiver<TunnelState>, live: Shared, logged: watch::Sender<bool>) {
    loop {
        let state = states.borrow_and_update().clone();
        let on = apply_tunnel(&mut lock(&live), state);
        logged.send_if_modified(|was| std::mem::replace(was, on) != on);
        if states.changed().await.is_err() {
            return;
        }
    }
}

/// Devolve se a sessão está logada. Endereço recusado também é sessão logada: o Caddy pode subir. Só a recusa do
/// endereço do dono tira o Connect do ar; a de um site à parte fica como erro dele.
fn apply_tunnel(live: &mut Live, state: TunnelState) -> bool {
    let failed = |code, msg: String| Some(ConnectError::new(StatusCode::BAD_GATEWAY, code, msg));
    let (logged, login_error, refused, up) = match state {
        TunnelState::Connecting => (false, None, BTreeMap::new(), BTreeSet::new()),
        TunnelState::LoggedIn { up } => (true, None, BTreeMap::new(), up),
        TunnelState::ProxyRefused { refused, up } => (true, None, refused, up),
        TunnelState::LoginRefused { reason } => (false,
            failed("connect_tunnel_login_refused", format!("o serviço do Connect recusou a entrada desta máquina: {reason}")), BTreeMap::new(), BTreeSet::new()),
        TunnelState::Down { cause } => (false, failed("connect_tunnel_down", format!("o túnel do Connect está fora: {cause}")), BTreeMap::new(), BTreeSet::new()),
    };
    let down = login_error.as_ref().is_some_and(|error| error.code == "connect_tunnel_down");
    live.down_since = if down { live.down_since.or_else(|| Some(tokio::time::Instant::now())) } else { None };
    live.tunnel = logged;
    live.login_error = login_error;
    let mut errors: BTreeMap<String, ConnectError> = refused.into_iter().map(|(host, reason)| {
        let error = ConnectError::new(StatusCode::BAD_GATEWAY, "connect_tunnel_proxy_refused",
            format!("o serviço do Connect recusou o endereço {host}: {reason}"));
        (host, error)
    }).collect();
    live.proxy_error = live.host.as_ref().and_then(|owner| errors.remove(owner));
    live.owner_up = live.host.as_ref().is_some_and(|owner| up.contains(owner));
    live.site_errors = errors;
    logged
}

/// O que o Caddy espera antes de nascer: pedido sem túnel é validação perdida, e sem a 8768 aberta
/// por este servidor ele entregaria a internet a quem a segura.
struct Gate {
    /// A sessão do túnel logada agora; o Caddy que já está de pé fica quando ela cai.
    logged: watch::Receiver<bool>,
    bound: watch::Receiver<bool>,
    sites: Sites,
}

/// Porta de um site: o site publicado só entra no Caddyfile com ela aberta por este servidor. Com ela na
/// mão de outro processo, o Caddy entregaria a internet a ele.
struct Port {
    open: watch::Receiver<bool>,
    published: bool,
    served: bool,
}

impl Port {
    fn new(open: watch::Receiver<bool>) -> Self {
        Self { open, published: false, served: false }
    }

    /// Guarda o que vale para esta escrita do Caddyfile e devolve se o site entra.
    fn take(&mut self, published: bool) -> bool {
        self.published = published;
        self.served = published && *self.open.borrow();
        self.served
    }

    /// A porta de um site publicado abriu ou caiu desde a escrita: o Caddy seguinte sobe com ou sem o site.
    /// Caída, o site sai, senão outro processo que pegasse a porta receberia a internet.
    async fn until_changed(&mut self) {
        let served = self.served;
        if !self.published || self.open.wait_for(|on| *on != served).await.is_err() {
            std::future::pending().await
        }
    }
}

/// O Caddyfile sai a cada subida com o site do dono e os publicados de porta aberta.
/// O Caddy não espera por elas: a entrada do dono não fica presa a uma porta que outro processo segura.
struct Sites {
    file: PathBuf,
    dir: PathBuf,
    /// Muda quando um site é publicado: o Caddy volta para ler o site novo.
    linked: watch::Receiver<Linked>,
    guest: Port,
    preview: Port,
    hook: Port,
}

impl Sites {
    fn write(&mut self) -> Result<(), ConnectError> {
        let linked = self.linked.borrow_and_update().clone();
        let mut text = config::render_caddyfile(&linked, &self.dir)?;
        let hook = config::render_hook_site(&linked);
        let sites = [
            (&mut self.guest, linked.guest_published.then(|| config::render_guest_site(&linked))),
            (&mut self.preview, linked.preview_published.then(|| config::render_preview_site(&linked))),
            (&mut self.hook, hook.filter(|_| linked.hook_published)),
        ];
        for (port, site) in sites {
            if port.take(site.is_some()) && let Some(site) = site {
                text.push('\n');
                text.push_str(&site);
            }
        }
        state::write_private(&self.file, text.as_bytes())
    }

    async fn until_changed(&mut self) {
        tokio::select! {
            () = self.guest.until_changed() => {}
            () = self.preview.until_changed() => {}
            () = self.hook.until_changed() => {}
            changed = self.linked.changed() => if changed.is_err() { std::future::pending::<()>().await },
        }
    }
}

impl Gate {
    /// `false` é pedido de parada.
    async fn opened(&mut self, stop: &mut watch::Receiver<bool>) -> bool {
        let ready = async {
            loop {
                self.bound.wait_for(|on| *on).await?;
                self.logged.wait_for(|on| *on).await?;
                if *self.bound.borrow() {
                    return Ok::<(), watch::error::RecvError>(());
                }
            }
        };
        tokio::select! {
            ready = ready => ready.is_ok(),
            _ = stop.changed() => false,
        }
    }
}

async fn until_port_lost(bound: &mut watch::Receiver<bool>) {
    let _ = bound.wait_for(|on| !*on).await;
}

enum Ended {
    Stopped,
    PortLost,
    SiteChanged,
    /// O programa voltou ao disco: túnel, porta e sites são conferidos de novo antes de abrir.
    Fetched,
    Exited(Option<i32>),
    Failed,
}

async fn keep(spec: Spec, live: Shared, mut gate: Gate, mut stop: watch::Receiver<bool>) {
    loop {
        if !gate.opened(&mut stop).await {
            return;
        }
        let ended = match gate.sites.write() {
            Ok(()) => run_once(&spec, &live, &mut gate.bound, &mut gate.sites, &mut stop).await,
            Err(error) => {
                tracing::warn!(code = error.code, child = spec.name, "filho do Connect sem configuração: {}", error.msg);
                lock(&live).program_error = Some(error);
                Ended::Failed
            }
        };
        let (wait, exit) = {
            let mut live = lock(&live);
            let child = &mut live.caddy;
            child.running = false;
            let exit = match ended {
                Ended::Stopped => return,
                Ended::PortLost | Ended::SiteChanged | Ended::Fetched => continue,
                Ended::Exited(code) => code,
                Ended::Failed => None,
            };
            let wait = spec.waits[child.restarts.min(spec.waits.len() - 1)];
            child.restarts += 1;
            child.last_exit = exit;
            (wait, exit)
        };
        tracing::warn!(code = "connect_child_down", child = spec.name, ?exit, wait, "filho do Connect caiu; volta depois da espera");
        // Site publicado não espera a queda: quem publicou confere de fora logo em seguida.
        tokio::select! {
            () = tokio::time::sleep(Duration::from_secs(wait)) => {}
            () = gate.sites.until_changed() => {}
            _ = stop.changed() => return,
        }
    }
}

async fn run_once(spec: &Spec, live: &Shared, bound: &mut watch::Receiver<bool>, sites: &mut Sites, stop: &mut watch::Receiver<bool>) -> Ended {
    // O antivírus pode apagar o programa entre uma subida e outra.
    if let Some(package) = &spec.package && !spec.program.exists() {
        tracing::warn!(code = "connect_program_missing", child = spec.name, "programa do Connect sumiu; baixando de novo");
        // Download lento não segura a parada: quem para espera esta volta com a trava da supervisão na mão.
        let fetched = tokio::select! {
            fetched = binaries::fetch(package, &spec.cwd) => fetched,
            _ = stop.changed() => return Ended::Stopped,
        };
        if let Err(error) = fetched {
            tracing::warn!(code = error.code, child = spec.name, "programa do Connect não voltou: {}", error.msg);
            lock(live).program_error = Some(error);
            return Ended::Failed;
        }
        // Sumiu de novo logo depois do download: conta como queda, com espera, em vez de baixar outra vez na hora.
        if !spec.program.exists() {
            let error = ConnectError::new(StatusCode::INTERNAL_SERVER_ERROR, "connect_program_missing", "o programa do Connect sumiu de novo depois do download");
            tracing::warn!(code = error.code, child = spec.name, "{}", error.msg);
            lock(live).program_error = Some(error);
            return Ended::Failed;
        }
        tracing::info!(code = "connect_program_restored", child = spec.name, "programa do Connect baixado de novo");
        // O download vai a minutos: o túnel pode ter caído e a porta ou um site mudado nesse tempo.
        return Ended::Fetched;
    }
    let (mut child, mut tree) = match spawn_child(spec) {
        Ok(started) => started,
        Err(error) => {
            tracing::warn!(code = error.code, child = spec.name, "filho do Connect não subiu: {}", error.msg);
            lock(live).program_error = Some(error);
            return Ended::Failed;
        }
    };
    {
        let mut live = lock(live);
        live.caddy.running = true;
        live.program_error = None;
    }
    let healthy = tokio::time::sleep(HEALTHY);
    tokio::pin!(healthy);
    let mut counted = false;
    let lost = until_port_lost(bound);
    tokio::pin!(lost);
    let changed = sites.until_changed();
    tokio::pin!(changed);
    loop {
        tokio::select! {
            status = child.wait() => return match status {
                Ok(status) => Ended::Exited(status.code()),
                Err(cause) => {
                    tracing::warn!(code = "connect_child_failed", child = spec.name, "filho do Connect sem estado: {cause}");
                    lock(live).program_error = Some(ConnectError::new(StatusCode::INTERNAL_SERVER_ERROR, "connect_child_failed",
                        format!("o {} do Connect parou sem dizer como: {cause}", spec.name)));
                    Ended::Failed
                }
            },
            _ = stop.changed() => {
                stop_child(spec.name, &mut child, &mut tree).await;
                return Ended::Stopped;
            }
            () = &mut lost => {
                tracing::warn!(code = "connect_port_lost", child = spec.name, "a entrada do Connect saiu deste servidor; filho parado");
                stop_child(spec.name, &mut child, &mut tree).await;
                return Ended::PortLost;
            }
            () = &mut changed => {
                tracing::info!(code = "connect_site_changed", child = spec.name, "um site entrou ou a porta dele abriu ou caiu; filho volta com o site entrando ou saindo");
                stop_child(spec.name, &mut child, &mut tree).await;
                return Ended::SiteChanged;
            }
            () = &mut healthy, if !counted => {
                counted = true;
                lock(live).caddy.restarts = 0;
            }
        }
    }
}

fn open_log(path: &Path) -> io::Result<std::fs::File> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // shortcut: gira só na subida do filho; quem fica meses de pé passa do teto até a próxima.
    hangar_core::log_rotate::rotate_log(path, hangar_core::log_rotate::LOG_MAX_BYTES);
    // Acréscimo: num laço de quedas, a causa da anterior continua no arquivo.
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(path)?;
    // O modo só vale ao criar: log de antes segue aberto para os outros usuários da máquina.
    #[cfg(unix)]
    file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    Ok(file)
}

fn spawn_child(spec: &Spec) -> Result<(Child, CommandTree), ConnectError> {
    let failed = |cause: io::Error| ConnectError::new(StatusCode::INTERNAL_SERVER_ERROR, "connect_child_failed",
        format!("o {} do Connect não abriu: {cause}", spec.name));
    let log = open_log(&spec.log).map_err(failed)?;
    let mut command = Command::new(&spec.program);
    // Pasta própria: no Windows, processo vivo com a pasta da versão como `cwd` impede a poda dela.
    command.args(&spec.args).current_dir(&spec.cwd).stdin(Stdio::null()).stdout(log.try_clone().map_err(failed)?).stderr(log).kill_on_drop(true);
    for key in PRIVATE_ENV_KEYS {
        command.env_remove(key);
    }
    let mut tree = CommandTree::configure(&mut command).map_err(failed)?;
    hangar_core::terminal_process::die_with_parent(&mut command);
    let mut child = command.spawn().map_err(|cause| if program_blocked(&cause) {
        ConnectError::new(StatusCode::INTERNAL_SERVER_ERROR, "connect_program_blocked",
            format!("o Windows bloqueou o {} do Connect (antivírus ou permissão): {cause}", spec.name))
    } else {
        failed(cause)
    })?;
    if let Err(error) = tree.attach(&child) {
        let _ = child.start_kill();
        return Err(failed(error));
    }
    if let Some(pid) = child.id() && let Err(error) = std::fs::write(&spec.pid_file, pid.to_string()) {
        tracing::warn!(code = "connect_pid_not_written", child = spec.name, "pid do filho não gravado: {error}");
    }
    Ok((child, tree))
}

/// O antivírus do Windows recusa abrir o programa que marcou (`ERROR_VIRUS_INFECTED`, `ERROR_VIRUS_DELETED`), e
/// a permissão negada ao executar costuma ser ele também.
fn program_blocked(cause: &io::Error) -> bool {
    #[cfg(windows)]
    const BLOCKED: [i32; 3] = [5, 225, 226];
    #[cfg(not(windows))]
    const BLOCKED: [i32; 0] = [];
    cause.raw_os_error().is_some_and(|code| BLOCKED.contains(&code))
}

async fn stop_child(name: &'static str, child: &mut Child, tree: &mut CommandTree) {
    // Falha ao matar não para a supervisão: o outro filho ficaria sem dono.
    if let Err(error) = ask_to_leave(child, tree) {
        tracing::warn!(code = "connect_stop_failed", child = name, "filho do Connect não recebeu o aviso de saída: {error}");
    }
    if tokio::time::timeout(STOP_GRACE, child.wait()).await.is_ok() {
        return;
    }
    tracing::warn!(code = "connect_stop_forced", child = name, "filho do Connect não saiu no prazo; forçando");
    if let Err(error) = tree.terminate() {
        tracing::warn!(code = "connect_stop_failed", child = name, "filho do Connect não foi forçado: {error}");
    }
    if let Err(error) = child.kill().await {
        tracing::warn!(code = "connect_stop_failed", child = name, "filho do Connect não foi forçado: {error}");
    }
}

#[cfg(unix)]
fn signal_group(pid: u32, signal: i32) -> io::Result<()> {
    // SAFETY: só manda sinal; o filho nasce como líder do próprio grupo.
    if unsafe { libc::kill(-(pid as i32), signal) } == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ESRCH) { Ok(()) } else { Err(error) }
}

#[cfg(unix)]
fn ask_to_leave(child: &Child, _tree: &mut CommandTree) -> io::Result<()> {
    child.id().map_or(Ok(()), |pid| signal_group(pid, libc::SIGTERM))
}

#[cfg(windows)]
fn ask_to_leave(_child: &Child, tree: &mut CommandTree) -> io::Result<()> {
    tree.terminate()
}

fn executable(pid: u32) -> Option<PathBuf> {
    let mut system = System::new();
    let target = Pid::from_u32(pid);
    system.refresh_processes_specifics(ProcessesToUpdate::Some(&[target]), true,
        ProcessRefreshKind::nothing().with_exe(UpdateKind::Always));
    system.process(target)?.exe().map(Path::to_path_buf)
}

/// Pid reaproveitado pode ser qualquer coisa: só é nosso o que roda de `bin/<versão>/<nome>`.
fn ours(dir: &Path, name: &str, pid: u32) -> bool {
    let Some(exe) = executable(pid) else { return false };
    let (Ok(exe), Ok(bin)) = (exe.canonicalize(), dir.join("bin").canonicalize()) else { return false };
    exe.file_stem() == Some(OsStr::new(name)) && exe.parent().and_then(Path::parent) == Some(bin.as_path())
}

fn leftover_failed(name: &str, cause: impl std::fmt::Display) -> ConnectError {
    ConnectError::new(StatusCode::INTERNAL_SERVER_ERROR, "connect_leftover_alive", format!("o {name} de antes não saiu: {cause}"))
}

#[cfg(unix)]
async fn end_leftover(name: &str, pid: u32, force: bool) -> Result<(), ConnectError> {
    signal_group(pid, if force { libc::SIGKILL } else { libc::SIGTERM }).map_err(|cause| leftover_failed(name, cause))
}

/// O código de retorno do `taskkill` não decide (128 = já morreu): quem decide é a conferência depois.
#[cfg(windows)]
async fn end_leftover(name: &str, pid: u32, _force: bool) -> Result<(), ConnectError> {
    let system = std::env::var_os("SystemRoot").map(|root| PathBuf::from(root).join("System32").join("taskkill.exe"))
        .filter(|path| path.is_file());
    let mut command = Command::new(system.unwrap_or_else(|| PathBuf::from("taskkill")));
    command.args(["/T", "/F", "/PID", &pid.to_string()]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .creation_flags(0x08000000);
    match command.status().await {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Err(ConnectError::new(StatusCode::INTERNAL_SERVER_ERROR,
            "connect_taskkill_missing", format!("taskkill não encontrado: o {name} de antes segue de pé"))),
        Err(error) => Err(leftover_failed(name, error)),
    }
}

/// O `frpc` das versões que ainda o usavam: para pelo pid salvo e sai do disco, senão o antivírus segue avisando dele.
async fn retire_frpc(dir: &Path) -> Result<(), ConnectError> {
    kill_leftover(dir, "frpc").await?;
    let dir = dir.to_path_buf();
    off_thread(move || {
        remove_frpc_files(&dir);
        Ok(())
    }).await
}

/// Travado ou recusado fica para a próxima subida, sem erro na tela: o túnel novo não depende dele.
fn remove_frpc_files(dir: &Path) {
    let mut doomed = vec![dir.join("frpc.toml"), pid_file(dir, "frpc")];
    let mut versions = Vec::new();
    for version in listed(&dir.join("bin")).into_iter().filter(|path| path.is_dir()) {
        let programs = listed(&version).into_iter().filter(|path| path.file_name().and_then(OsStr::to_str).is_some_and(|name| name.starts_with("frpc")));
        doomed.extend(programs);
        versions.push(version);
    }
    for path in doomed {
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => tracing::warn!(code = "connect_frpc_not_removed", path = %path.display(), "frpc antigo não saiu do disco: {error}"),
        }
    }
    // Só sai a pasta que ficou vazia: a do Caddy segue.
    for version in versions {
        let _ = std::fs::remove_dir(version);
    }
}

/// As entradas de uma pasta de `bin/`; a que não se lê fica no log e não para a limpeza das outras.
fn listed(folder: &Path) -> Vec<PathBuf> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => {
            tracing::warn!(code = "connect_frpc_not_removed", path = %folder.display(), "pasta do frpc antigo não lida: {error}");
            return Vec::new();
        }
    };
    entries.filter_map(|entry| entry.inspect_err(|error| {
        tracing::warn!(code = "connect_frpc_not_removed", path = %folder.display(), "entrada do frpc antigo não lida: {error}");
    }).ok()).map(|entry| entry.path()).collect()
}

/// Filho de uma vida anterior seguraria a porta local e o nome no `frps`.
pub async fn kill_leftover(dir: &Path, name: &str) -> Result<(), ConnectError> {
    let Ok(text) = std::fs::read_to_string(pid_file(dir, name)) else { return Ok(()) };
    let Ok(pid) = text.trim().parse::<u32>() else { return Ok(()) };
    if !ours(dir, name, pid) {
        return Ok(());
    }
    end_leftover(name, pid, false).await?;
    let mut deadline = Instant::now() + STOP_GRACE;
    let mut forced = false;
    while ours(dir, name, pid) {
        if Instant::now() >= deadline {
            if forced {
                return Err(leftover_failed(name, "continua de pé"));
            }
            end_leftover(name, pid, true).await?;
            forced = true;
            deadline = Instant::now() + STOP_GRACE;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_step_says_where_the_link_stopped() {
        let stages = Stages::new();
        stages.at(ConnectStep::DownloadingCaddy);
        stages.fail("connect_download_failed");
        let stage = stages.now.borrow().clone().unwrap();
        assert_eq!((stage.step, stage.at), (ConnectStep::Failed, Some(ConnectStep::DownloadingCaddy)));
        assert_eq!(serde_json::to_value(&stage).unwrap()["at"], "downloading_caddy");
    }
    use tokio::sync::mpsc;
    use tokio::time::Instant;

    fn refused_state(host: &str, reason: &str) -> TunnelState {
        TunnelState::ProxyRefused { refused: BTreeMap::from([(host.to_owned(), reason.to_owned())]), up: BTreeSet::new() }
    }

    #[test]
    fn a_refused_address_keeps_the_session_logged_and_says_why() {
        let mut live = Live { host: Some(HOST.into()), ..Live::default() };
        let state = refused_state(HOST, "dominio recusado");
        assert!(apply_tunnel(&mut live, state), "o Caddy sobe com a sessão logada");
        assert_eq!(live.proxy_error.as_ref().map(|error| error.code), Some("connect_tunnel_proxy_refused"));

        assert!(!apply_tunnel(&mut live, TunnelState::LoginRefused { reason: "conta vencida".into() }));
        assert_eq!(live.login_error.as_ref().map(|error| (error.code, error.msg.ends_with("conta vencida"))), Some(("connect_tunnel_login_refused", true)));
        assert!(live.proxy_error.is_none(), "sem sessão não há endereço recusado");

        assert!(!apply_tunnel(&mut live, TunnelState::Down { cause: "rede".into() }));
        assert_eq!(live.login_error.as_ref().map(|error| error.code), Some("connect_tunnel_down"));
        assert!(apply_tunnel(&mut live, logged_in(&[])));
        assert!(live.tunnel && live.login_error.is_none() && live.proxy_error.is_none());
    }

    #[test]
    fn a_refused_optional_site_keeps_the_owner_connect_up_and_shows_why() {
        let tmp = tempfile_dir("site-recusado");
        let dir = tmp.path().to_path_buf();
        let supervisor = Supervisor::new(dir.clone(), dir.join("logs"), Arc::new(Store::new(dir.clone(), None)), 8765);
        let guest = "pc1--guest.acme.hangar.dev.br";
        {
            let mut live = lock(&supervisor.live);
            live.host = Some(HOST.into());
            live.caddy.running = true;
            let state = TunnelState::ProxyRefused { refused: BTreeMap::from([(guest.to_owned(), "convite recusado".to_owned())]), up: BTreeSet::from([HOST.to_owned()]) };
            assert!(apply_tunnel(&mut live, state));
        }
        let status = supervisor.status();
        assert!(status.enabled, "a recusa do convite derrubou o Connect do dono: {status:?}");
        assert!(status.error.as_deref().is_some_and(|error| error.contains(guest)), "a recusa do convite sumiu: {status:?}");
        assert_eq!(supervisor.site_refused(guest).map(|error| error.code), Some("connect_tunnel_proxy_refused"), "o link do convite sairia sem abrir");
        assert!(supervisor.site_refused("pc1--preview.acme.hangar.dev.br").is_none(), "a recusa do convite não vale para a prévia");
        apply_tunnel(&mut lock(&supervisor.live), refused_state(HOST, "dono recusado"));
        assert!(!supervisor.status().enabled, "a recusa do endereço do dono derruba o Connect");    }

    #[tokio::test(start_paused = true)]
    async fn a_refused_optional_site_does_not_stop_the_steps() {
        let tmp = tempfile_dir("site-recusado-passos");
        let dir = tmp.path().to_path_buf();
        let live = Shared::default();
        {
            let mut live = lock(&live);
            live.host = Some(HOST.into());
            live.caddy.running = true;
            apply_tunnel(&mut live, refused_state("pc1--guest.acme.hangar.dev.br", "convite recusado"));
        }
        let stages = Stages::new();
        let mut seen = stages.now.subscribe();
        let task = start_progress(&live, &stages, &dir, None);
        until_step(&mut seen, ConnectStep::Certificate).await;
        task.abort();    }

    #[test]
    fn old_frpc_files_leave_and_the_caddy_stays() {
        let tmp = tempfile_dir("old-frpc");
        let dir = tmp.path();
        let (frpc, caddy) = (dir.join("bin/0.71.0/frpc.exe"), dir.join("bin/2.11.6/caddy"));
        for file in [&frpc, &caddy] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "programa").unwrap();
        }
        std::fs::write(dir.join("frpc.toml"), "antigo").unwrap();
        remove_frpc_files(dir);
        assert!(!frpc.exists() && !dir.join("bin/0.71.0").exists() && !dir.join("frpc.toml").exists());
        assert!(caddy.exists());
        remove_frpc_files(dir);
    }

    #[cfg(windows)]
    #[test]
    fn antivirus_refusal_is_a_blocked_program() {
        for code in [5, 225, 226] {
            assert!(program_blocked(&io::Error::from_raw_os_error(code)), "{code}");
        }
        assert!(!program_blocked(&io::Error::from_raw_os_error(2)));
    }

    const HOST: &str = "pc1.acme.hangar.dev.br";

    fn certificate(certs: &Path) {
        let dir = certs.join("acme-v02.api.letsencrypt.org-directory").join(HOST);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{HOST}.crt")), "certificado").unwrap();
    }

    /// A conferência de fora que responde `answer` e conta as chamadas com o prazo que recebeu.
    fn reach(answer: Result<(), String>) -> (ReachCheck, mpsc::UnboundedReceiver<(String, Duration)>) {
        let (called, calls) = mpsc::unbounded_channel();
        let check: ReachCheck = Arc::new(move |host, deadline| {
            let _ = called.send((host, deadline));
            let answer = answer.clone();
            Box::pin(async move { answer })
        });
        (check, calls)
    }

    async fn until_step(stages: &mut watch::Receiver<Option<ConnectStage>>, step: ConnectStep) -> ConnectStage {
        let seen = tokio::time::timeout(Duration::from_secs(600), stages.wait_for(|stage| stage.as_ref().is_some_and(|s| s.step == step))).await;
        seen.expect("o passo não chegou").expect("o passo parou de mudar").clone().unwrap()
    }

    fn start_progress(live: &Shared, stages: &Stages, certs: &Path, check: Option<ReachCheck>) -> JoinHandle<()> {
        tokio::spawn(progress(live.clone(), stages.clone(), HOST.to_owned(), certs.to_path_buf(), check, false))
    }

    #[tokio::test(start_paused = true)]
    async fn the_steps_follow_the_tunnel_and_the_caddy_until_the_site_answers_from_outside() {
        let tmp = tempfile_dir("passos");
        let dir = tmp.path().to_path_buf();
        let (live, stages) = (Shared::default(), Stages::new());
        let mut seen = stages.now.subscribe();
        let (check, mut calls) = reach(Ok(()));
        let task = start_progress(&live, &stages, &dir, Some(check));
        until_step(&mut seen, ConnectStep::TunnelLogin).await;
        lock(&live).tunnel = true;
        until_step(&mut seen, ConnectStep::StartingSite).await;
        lock(&live).caddy.running = true;
        until_step(&mut seen, ConnectStep::Certificate).await;
        let started = tokio::time::Instant::now();
        tokio::time::sleep(Duration::from_secs(60)).await;
        certificate(&dir);
        until_step(&mut seen, ConnectStep::Ready).await;
        task.await.unwrap();
        let (host, deadline) = calls.try_recv().expect("a conferência de fora não rodou");
        assert_eq!(host, HOST);
        // O certificado chegou 60 s depois do começo do prazo: a conferência fica com o resto dos 180 s.
        assert!(tokio::time::Instant::now() - started >= Duration::from_secs(60));
        assert!((Duration::from_secs(100)..=Duration::from_secs(120)).contains(&deadline), "o prazo é dos dois passos juntos: {deadline:?}");
        assert_eq!(stages.now.borrow().clone(), Some(ConnectStage::at(ConnectStep::Ready)));    }

    #[tokio::test(start_paused = true)]
    async fn no_certificate_in_three_minutes_fails_without_asking_from_outside() {
        let tmp = tempfile_dir("sem-certificado");
        let dir = tmp.path().to_path_buf();
        let live = Shared::default();
        { let mut live = lock(&live); live.tunnel = true; live.caddy.running = true; }
        let stages = Stages::new();
        let mut seen = stages.now.subscribe();
        let (check, mut calls) = reach(Ok(()));
        let started = tokio::time::Instant::now();
        let task = start_progress(&live, &stages, &dir, Some(check));
        let failed = until_step(&mut seen, ConnectStep::Failed).await;
        assert_eq!(failed.code.as_deref(), Some("connect_certificate_timeout"));
        assert!(tokio::time::Instant::now() - started >= READY_PATIENCE);
        assert_eq!(*stages.reached(), Some(ConnectStep::Certificate));
        assert!(calls.try_recv().is_err(), "sem certificado não há o que conferir de fora");
        task.abort();    }

    #[tokio::test(start_paused = true)]
    async fn a_certificate_that_never_answers_from_outside_fails_as_unreachable() {
        let tmp = tempfile_dir("sem-resposta");
        let dir = tmp.path().to_path_buf();
        certificate(&dir);
        let live = Shared::default();
        { let mut live = lock(&live); live.tunnel = true; live.caddy.running = true; }
        let stages = Stages::new();
        let mut seen = stages.now.subscribe();
        let (check, _calls) = reach(Err("HTTP 502".to_owned()));
        let task = start_progress(&live, &stages, &dir, Some(check));
        let failed = until_step(&mut seen, ConnectStep::Failed).await;
        assert_eq!(failed.code.as_deref(), Some("connect_outside_unreachable"));
        assert_eq!(*stages.reached(), Some(ConnectStep::CheckingOutside));
        task.abort();    }

    #[tokio::test(start_paused = true)]
    async fn a_refused_tunnel_shows_as_failed_and_the_steps_go_on_when_it_logs_in() {
        let tmp = tempfile_dir("tunel-recusado");
        let dir = tmp.path().to_path_buf();
        let live = Shared::default();
        apply_tunnel(&mut lock(&live), TunnelState::LoginRefused { reason: "conta vencida".into() });
        let stages = Stages::new();
        let mut seen = stages.now.subscribe();
        let task = start_progress(&live, &stages, &dir, None);
        let failed = until_step(&mut seen, ConnectStep::Failed).await;
        assert_eq!(failed.code.as_deref(), Some("connect_tunnel_login_refused"));
        assert_eq!(*stages.reached(), None, "a falha não conta como passo atingido");

        apply_tunnel(&mut lock(&live), logged_in(&[]));
        until_step(&mut seen, ConnectStep::StartingSite).await;
        task.abort();    }

    #[test]
    fn the_stage_carries_bytes_only_while_downloading_and_the_code_only_when_failed() {
        let wire = |stage: ConnectStage| serde_json::to_value(stage).unwrap();
        assert_eq!(wire(ConnectStage::downloading(10, Some(40))),
            serde_json::json!({"step": "downloading_caddy", "done_bytes": 10, "total_bytes": 40}));
        assert_eq!(wire(ConnectStage::at(ConnectStep::TunnelLogin)), serde_json::json!({"step": "tunnel_login"}));
        assert_eq!(wire(ConnectStage::failed("connect_download_failed")),
            serde_json::json!({"step": "failed", "code": "connect_download_failed"}));
    }

    fn test_linked() -> Linked {
        Linked {
            service_url: "http://127.0.0.1:9".into(), machine_id: "pc1".into(), host: HOST.into(),
            guest_host: "pc1--guest.acme.hangar.dev.br".into(), preview_host: "pc1--preview.acme.hangar.dev.br".into(),
            ..Linked::sample()
        }
    }

    #[cfg(unix)]
    const PROGRAM: &str = "caddy";
    #[cfg(windows)]
    const PROGRAM: &str = "caddy.cmd";

    #[cfg(unix)]
    fn script_text(body: &str) -> String { format!("#!/bin/sh\n{body}\n") }
    #[cfg(windows)]
    fn script_text(body: &str) -> String { format!("@echo off\r\n{body}\r\n") }

    /// O Caddy da supervisão em `dir`, com a porta e o túnel liberados; `waits` entre as quedas.
    struct Harness {
        _tmp: tempfile::TempDir,
        dir: PathBuf,
        spec: Spec,
        live: Shared,
        gate: Gate,
        stop: watch::Sender<bool>,
        stop_rx: watch::Receiver<bool>,
        linked: watch::Sender<Linked>,
        _open: [watch::Sender<bool>; 5],
    }

    fn harness(name: &str, program: PathBuf, package: Option<Package>, waits: &'static [u64]) -> Harness {
        let tmp = tempfile_dir(name);
        let dir = tmp.path().to_path_buf();
        let open = || watch::channel(true);
        let ((logged, logged_rx), (bound, bound_rx), (guest, guest_rx), (preview, preview_rx), (hook, hook_rx)) = (open(), open(), open(), open(), open());
        let (linked, linked_rx) = watch::channel(test_linked());
        let sites = Sites { file: dir.join("Caddyfile"), dir: dir.clone(), linked: linked_rx, guest: Port::new(guest_rx),
            preview: Port::new(preview_rx), hook: Port::new(hook_rx) };
        let spec = Spec { name: "caddy", program, package, args: Vec::new(), cwd: dir.clone(), log: dir.join("logs/connect-caddy.log"),
            pid_file: pid_file(&dir, "caddy"), waits };
        let (stop, stop_rx) = watch::channel(false);
        Harness { _tmp: tmp, dir, spec, live: Shared::default(), gate: Gate { logged: logged_rx, bound: bound_rx, sites }, stop, stop_rx, linked,
            _open: [logged, bound, guest, preview, hook] }
    }

    fn tar_gz(member: &str, content: &[u8]) -> Vec<u8> {
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default()));
        let mut entry = tar::Header::new_gnu();
        entry.set_size(content.len() as u64);
        entry.set_mode(0o755);
        builder.append_data(&mut entry, member, content).unwrap();
        builder.into_inner().unwrap().finish().unwrap()
    }

    fn package_at(url: String, data: &[u8]) -> Package {
        let digest = binaries::Digest::Sha256(hangar_core::ids::sha256_hex(data));
        Package { version: "teste", url, member: PROGRAM.to_owned(), file: PROGRAM.to_owned(), digest }
    }

    /// Serve `body` a cada pedido e conta os pedidos; `None` aceita e nunca responde.
    async fn serve(body: Option<Vec<u8>>) -> (String, watch::Receiver<usize>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/pacote", listener.local_addr().unwrap());
        let (counted, hits) = watch::channel(0);
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else { return };
                counted.send_modify(|hits| *hits += 1);
                let body = body.clone();
                tokio::spawn(async move {
                    let mut request = [0u8; 4096];
                    let _ = socket.read(&mut request).await;
                    let Some(body) = body else { return std::future::pending().await };
                    let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                    let _ = socket.write_all(head.as_bytes()).await;
                    let _ = socket.write_all(&body).await;
                });
            }
        });
        (url, hits)
    }

    /// O primeiro pedido ao servidor do pacote: o download começou.
    async fn until_requested(hits: &mut watch::Receiver<usize>) {
        let requested = tokio::time::timeout(Duration::from_secs(20), hits.wait_for(|hits| *hits > 0)).await;
        drop(requested.expect("o download não começou").expect("o servidor do pacote parou"));
    }

    thread_local! {
        static LISTENER: std::cell::RefCell<Option<(&'static [&'static str], mpsc::UnboundedSender<&'static str>)>> =
            const { std::cell::RefCell::new(None) };
    }

    /// Os avisos com esses códigos, emitidos nesta thread, vão ao canal enquanto a guarda viver. O assinante é um
    /// só e global: com um `set_default` por teste em paralelo, o cache de interesse do `tracing` pode desligar o
    /// ponto de log e o aviso esperado nunca chega.
    fn listen(codes: &'static [&'static str], tx: mpsc::UnboundedSender<&'static str>) -> Listening {
        static GLOBAL: std::sync::Once = std::sync::Once::new();
        GLOBAL.call_once(|| { let _ = tracing::subscriber::set_global_default(Logged); });
        LISTENER.with(|listener| *listener.borrow_mut() = Some((codes, tx)));
        Listening
    }

    struct Listening;

    impl Drop for Listening {
        fn drop(&mut self) {
            LISTENER.with(|listener| *listener.borrow_mut() = None);
        }
    }

    struct Logged;

    impl tracing::Subscriber for Logged {
        fn enabled(&self, _: &tracing::Metadata<'_>) -> bool { true }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id { tracing::span::Id::from_u64(1) }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            struct Coded(&'static [&'static str], Option<&'static str>);
            impl tracing::field::Visit for Coded {
                fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                    if field.name() == "code" && let Some(code) = self.0.iter().find(|code| **code == value) {
                        self.1 = Some(code);
                    }
                }
                fn record_debug(&mut self, _: &tracing::field::Field, _: &dyn std::fmt::Debug) {}
            }
            LISTENER.with(|listener| {
                let Some((codes, tx)) = &*listener.borrow() else { return };
                let mut coded = Coded(codes, None);
                event.record(&mut coded);
                if let Some(code) = coded.1 {
                    let _ = tx.send(code);
                }
            });
        }
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }

    #[tokio::test]
    async fn a_caddy_gone_from_disk_is_downloaded_again_before_it_opens() {
        // O programa baixado sai com 7: a saída prova que foi ele que abriu.
        let data = tar_gz(PROGRAM, script_text("exit 7").as_bytes());
        let (url, hits) = serve(Some(data.clone())).await;
        let mut h = harness("caddy-sumiu", PathBuf::new(), Some(package_at(url, &data)), &[300]);
        let dir = h.dir.clone();
        h.spec.program = dir.join("bin/teste").join(PROGRAM);
        let run = run_once(&h.spec, &h.live, &mut h.gate.bound, &mut h.gate.sites, &mut h.stop_rx);
        let ended = tokio::time::timeout(Duration::from_secs(20), run).await.expect("o Caddy que sumiu não voltou");
        assert!(matches!(ended, Ended::Fetched), "o Caddy baixado não voltou: {:?}", lock(&h.live).program_error);
        let run = run_once(&h.spec, &h.live, &mut h.gate.bound, &mut h.gate.sites, &mut h.stop_rx);
        let ended = tokio::time::timeout(Duration::from_secs(20), run).await.expect("o Caddy baixado não abriu");
        assert!(matches!(ended, Ended::Exited(Some(7))), "o Caddy baixado não abriu: {:?}", lock(&h.live).program_error);
        assert_eq!(*hits.borrow(), 1, "baixado uma vez");
        assert!(dir.join("bin/teste").join(PROGRAM).is_file());    }

    #[tokio::test]
    async fn a_caddy_still_missing_after_the_download_fails_instead_of_downloading_again() {
        let data = tar_gz(PROGRAM, script_text("exit 7").as_bytes());
        let (url, hits) = serve(Some(data.clone())).await;
        let mut h = harness("caddy-sumiu-de-novo", PathBuf::new(), Some(package_at(url, &data)), &[300]);
        // O download grava em `bin/teste`; o programa esperado em outro lugar continua faltando, como se o antivírus o tirasse.
        h.spec.program = h.dir.join("bin/outro").join(PROGRAM);
        let run = run_once(&h.spec, &h.live, &mut h.gate.bound, &mut h.gate.sites, &mut h.stop_rx);
        let ended = tokio::time::timeout(Duration::from_secs(20), run).await.expect("o download não terminou");
        assert!(matches!(ended, Ended::Failed), "voltou ao laço de download sem espera");
        assert_eq!(lock(&h.live).program_error.as_ref().map(|e| e.code), Some("connect_program_missing"), "a tela diria corrompido em vez de apontar o antivírus");
        assert_eq!(*hits.borrow(), 1);
    }

    #[tokio::test]
    async fn stopping_while_the_missing_caddy_downloads_does_not_wait_for_the_download() {
        let (url, mut hits) = serve(None).await;
        let package = package_at(url, b"nunca chega");
        let mut h = harness("parada-no-download", PathBuf::new(), Some(package), &[300]);
        let (dir, stop) = (h.dir.clone(), h.stop.clone());
        h.spec.program = dir.join("bin/teste").join(PROGRAM);
        let run = tokio::spawn(async move { run_once(&h.spec, &h.live, &mut h.gate.bound, &mut h.gate.sites, &mut h.stop_rx).await });
        until_requested(&mut hits).await;
        stop.send_replace(true);
        let ended = tokio::time::timeout(Duration::from_secs(10), run).await.expect("a parada esperou o download").unwrap();
        assert!(matches!(ended, Ended::Stopped));    }

    #[tokio::test]
    async fn a_new_site_wakes_the_caddy_waiting_after_a_fall() {
        let mut h = harness("caddy-cai", PathBuf::new(), None, &[300]);
        let program = h.dir.join(PROGRAM);
        #[cfg(windows)]
        std::fs::write(&program, script_text("exit 1")).unwrap();
        #[cfg(unix)]
        hangar_core::terminal_process::write_test_executable(&program, script_text("exit 1"));
        h.spec.program = program;
        let (live, linked, stop) = (h.live.clone(), h.linked, h.stop);
        let (spec, gate, stop_rx) = (h.spec, h.gate, h.stop_rx);
        // A supervisão roda nesta thread (runtime de uma thread só): os avisos dela chegam aqui.
        let (fell, mut falls) = mpsc::unbounded_channel();
        let _falls = listen(&["connect_child_down"], fell);
        let task = tokio::spawn(keep(spec, live.clone(), gate, stop_rx));
        tokio::time::timeout(Duration::from_secs(20), falls.recv()).await.expect("o Caddy não caiu").unwrap();
        let mut published = test_linked();
        published.preview_published = true;
        linked.send_replace(published);
        tokio::time::timeout(Duration::from_secs(20), falls.recv()).await.expect("o site novo esperou o fim da espera de 300 s").unwrap();
        assert_eq!(lock(&live).caddy.restarts, 2);
        stop.send_replace(true);
        tokio::time::timeout(Duration::from_secs(10), task).await.expect("a supervisão não parou").unwrap();    }

    #[tokio::test(start_paused = true)]
    async fn through_a_proxy_the_certificate_on_disk_is_enough() {
        let tmp = tempfile_dir("pelo-proxy");
        let dir = tmp.path().to_path_buf();
        certificate(&dir);
        let live = Shared::default();
        { let mut live = lock(&live); live.host = Some(HOST.into()); apply_tunnel(&mut live, logged_in(&[HOST])); live.caddy.running = true; }
        let stages = Stages::new();
        let mut seen = stages.now.subscribe();
        let (check, mut calls) = reach(Err("HTTP 502".to_owned()));
        tokio::spawn(progress(live, stages.clone(), HOST.to_owned(), dir.clone(), Some(check), true)).await.unwrap();
        assert_eq!(until_step(&mut seen, ConnectStep::Ready).await, ConnectStage::at(ConnectStep::Ready));
        assert!(calls.try_recv().is_err(), "a conferência de fora sai sem o proxy e nunca chegaria");    }

    /// Logado, com o proxy destes hosts aceito pelo `frps` na sessão de agora.
    fn logged_in(up: &[&str]) -> TunnelState {
        TunnelState::LoggedIn { up: up.iter().map(|host| (*host).to_owned()).collect() }
    }

    fn step_now(stages: &Stages) -> Option<ConnectStep> {
        stages.now.borrow().as_ref().map(|stage| stage.step)
    }

    /// Pelo proxy, sem a conferência de fora: o túnel logado com o proxy do dono ainda sem resposta não leva ao `ready`.
    fn proxied_owner_waiting() -> Shared {
        let live = Shared::default();
        {
            let mut live = lock(&live);
            live.host = Some(HOST.into());
            apply_tunnel(&mut live, logged_in(&[]));
            live.caddy.running = true;
        }
        live
    }

    #[tokio::test(start_paused = true)]
    async fn through_a_proxy_ready_waits_for_the_owner_proxy_and_the_caddy() {
        let tmp = tempfile_dir("pelo-proxy-espera-dono");
        let dir = tmp.path().to_path_buf();
        certificate(&dir);
        let live = proxied_owner_waiting();
        let stages = Stages::new();
        let mut seen = stages.now.subscribe();
        let task = tokio::spawn(progress(live.clone(), stages.clone(), HOST.to_owned(), dir.clone(), None, true));
        tokio::time::sleep(Duration::from_secs(30)).await;
        assert_eq!(step_now(&stages), Some(ConnectStep::Certificate), "pronto com o proxy do dono ainda sem resposta do frps");
        { let mut live = lock(&live); apply_tunnel(&mut live, logged_in(&[HOST])); live.caddy.running = false; }
        tokio::time::sleep(Duration::from_secs(30)).await;
        assert_eq!(step_now(&stages), Some(ConnectStep::Certificate), "pronto com o Caddy fora");
        lock(&live).caddy.running = true;
        until_step(&mut seen, ConnectStep::Ready).await;
        task.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn through_a_proxy_an_owner_proxy_never_accepted_fails_at_the_deadline() {
        let tmp = tempfile_dir("pelo-proxy-dono-sem-aceite");
        let dir = tmp.path().to_path_buf();
        certificate(&dir);
        let live = proxied_owner_waiting();
        let stages = Stages::new();
        let mut seen = stages.now.subscribe();
        let started = Instant::now();
        let task = tokio::spawn(progress(live.clone(), stages.clone(), HOST.to_owned(), dir.clone(), None, true));
        let failed = until_step(&mut seen, ConnectStep::Failed).await;
        assert_eq!(failed.code.as_deref(), Some("connect_outside_unreachable"));
        assert!(Instant::now() - started >= READY_PATIENCE, "desistiu antes do prazo");
        assert_eq!(*stages.reached(), Some(ConnectStep::Certificate));
        task.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn through_a_proxy_a_late_certificate_still_waits_for_the_owner_proxy() {
        let tmp = tempfile_dir("pelo-proxy-tarde");
        let dir = tmp.path().to_path_buf();
        let live = proxied_owner_waiting();
        let stages = Stages::new();
        let mut seen = stages.now.subscribe();
        let task = tokio::spawn(progress(live.clone(), stages.clone(), HOST.to_owned(), dir.clone(), None, true));
        let failed = until_step(&mut seen, ConnectStep::Failed).await;
        assert_eq!(failed.code.as_deref(), Some("connect_certificate_timeout"));
        certificate(&dir);
        tokio::time::sleep(LATE_CHECK_EVERY * 3).await;
        assert_eq!(step_now(&stages), Some(ConnectStep::Failed), "pronto tarde com o proxy do dono ainda sem resposta do frps");
        apply_tunnel(&mut lock(&live), logged_in(&[HOST]));
        until_step(&mut seen, ConnectStep::Ready).await;
        task.await.unwrap();
    }

    /// Supervisor com a ligação gravada, o Caddy de `package` (ou o local, que não existe) e o túnel que nunca chega ao `frps`.
    fn linked_supervisor(name: &str, package: Option<Package>, service_url: &str) -> (Arc<Supervisor>, Linked, tempfile::TempDir) {
        let tmp = tempfile_dir(name);
        let dir = tmp.path().to_path_buf();
        let mut supervisor = Supervisor::new(dir.clone(), dir.join("logs"), Arc::new(Store::new(dir.clone(), None)), 8765)
            .with_programs(dir.join("sem-caddy"), Dialer::custom(std::future::pending));
        if let Some(package) = package {
            supervisor = supervisor.with_caddy_package(package);
        }
        let linked = Linked { service_url: service_url.to_owned(), ..test_linked() };
        state::write(&dir, &linked).unwrap();
        (Arc::new(supervisor), linked, tmp)
    }

    /// A ligação segura a trava de ligar, como na rota, com o download do Caddy que nunca termina.
    async fn linking_while_the_download_hangs(name: &str) -> (Arc<Supervisor>, JoinHandle<Result<(), ConnectError>>, tempfile::TempDir) {
        let (url, mut hits) = serve(None).await;
        let (supervisor, _, dir) = linked_supervisor(name, Some(package_at(url, b"nunca chega")), "http://127.0.0.1:9");
        let linking = supervisor.begin_retry().await.unwrap();
        let finishing = tokio::spawn({
            let supervisor = supervisor.clone();
            async move { supervisor.finish_link(linking).await }
        });
        until_requested(&mut hits).await;
        assert!(!finishing.is_finished(), "a subida terminou antes do download");
        (supervisor, finishing, dir)
    }

    #[tokio::test]
    async fn stop_during_the_first_caddy_download_does_not_wait_for_it() {
        let (supervisor, finishing, _dir) = linking_while_the_download_hangs("parar-no-download").await;
        tokio::time::timeout(Duration::from_secs(10), supervisor.stop()).await.expect("a parada esperou o download");
        let ended = finishing.await.unwrap().expect_err("a subida parada não sobe");
        assert_eq!(ended.code, "connect_start_cancelled");
        let status = supervisor.status();
        assert!(!status.running && status.stage.is_none() && status.error.is_none(), "parada pedida não é falha: {status:?}");    }

    #[tokio::test]
    async fn forget_during_the_first_caddy_download_does_not_wait_for_it() {
        let (supervisor, finishing, dir) = linking_while_the_download_hangs("desligar-no-download").await;
        tokio::time::timeout(Duration::from_secs(10), supervisor.forget()).await.expect("o desligar esperou o download").unwrap();
        assert_eq!(finishing.await.unwrap().expect_err("a subida desfeita não sobe").code, "connect_start_cancelled");
        assert!(!dir.path().join("connect.json").exists() && !supervisor.status().running);    }

    #[tokio::test(start_paused = true)]
    async fn retry_keeps_its_step_while_the_old_steps_task_would_still_tick() {
        let (supervisor, linked, _dir) = linked_supervisor("passos-velhos", None, "http://127.0.0.1:9");
        supervisor.start(&linked).await.unwrap();
        let linking = supervisor.begin_retry().await.unwrap();
        tokio::time::sleep(TICK * 4).await;
        assert_eq!(supervisor.status().stage, Some(ConnectStage::at(ConnectStep::DownloadingCaddy)),
            "a tarefa de passos da subida anterior regravou o passo dela");
        drop(linking);
        supervisor.stop().await;    }

    #[tokio::test]
    async fn a_new_attempt_does_not_show_the_errors_of_the_run_it_replaces() {
        let (supervisor, _, _dir) = linked_supervisor("erro-anterior", None, "http://127.0.0.1:9");
        lock(&supervisor.live).login_error = Some(ConnectError::new(StatusCode::BAD_GATEWAY, "connect_tunnel_login_refused", "recusada"));
        assert!(supervisor.status().error.is_some());
        let linking = supervisor.begin_retry().await.unwrap();
        assert_eq!(supervisor.status().error, None);
        drop(linking);
    }

    #[tokio::test]
    async fn a_failed_download_shows_failed_without_waiting_for_the_account_read() {
        let (package_url, _) = serve(Some(tar_gz(PROGRAM, b"programa"))).await;
        // A conta aceita e nunca responde: a primeira leitura fica presa até o prazo dela.
        let (account_url, _) = serve(None).await;
        let service = account_url.trim_end_matches("/pacote").to_owned();
        let (supervisor, linked, _dir) = linked_supervisor("download-falha-cedo", Some(package_at(package_url, b"outro conteudo")), &service);
        let mut stages = supervisor.stages();
        let starting = tokio::spawn({
            let (supervisor, linked) = (supervisor.clone(), linked.clone());
            async move { supervisor.start(&linked).await }
        });
        let failed = tokio::time::timeout(Duration::from_secs(20), stages.wait_for(|stage| stage.as_ref().is_some_and(|s| s.step == ConnectStep::Failed)))
            .await.expect("o download que falhou não virou falha").unwrap().clone().unwrap();
        assert_eq!(failed.code.as_deref(), Some("connect_binary_hash"));
        assert!(!starting.is_finished(), "a falha esperou a leitura da conta");
        starting.abort();    }

    #[test]
    fn a_caddy_that_keeps_falling_says_so_in_the_status() {
        let tmp = tempfile_dir("caiu-tres");
        let dir = tmp.path().to_path_buf();
        let supervisor = Supervisor::new(dir.clone(), dir.join("logs"), Arc::new(Store::new(dir.clone(), None)), 8765);
        {
            let mut live = lock(&supervisor.live);
            live.caddy.restarts = 3;
            live.caddy.last_exit = Some(1);
        }
        let error = supervisor.status().error.unwrap_or_default();
        assert!(error.starts_with("caddy caiu 3 vezes (saída 1)"), "{error}");    }

    #[tokio::test(start_paused = true)]
    async fn a_caddyfile_that_cannot_be_written_shows_as_failed_instead_of_starting_the_site() {
        let mut h = harness("caddyfile-falha", PathBuf::new(), None, &[300]);
        std::fs::write(h.dir.join("arquivo"), "não é pasta").unwrap();
        h.gate.sites.file = h.dir.join("arquivo").join("Caddyfile");
        lock(&h.live).tunnel = true;
        let stages = Stages::new();
        let mut seen = stages.now.subscribe();
        let (live, stop, dir) = (h.live.clone(), h.stop.clone(), h.dir.clone());
        let task = tokio::spawn(keep(h.spec, live.clone(), h.gate, h.stop_rx));
        let steps = start_progress(&live, &stages, &dir, None);
        let failed = until_step(&mut seen, ConnectStep::Failed).await;
        assert_eq!(failed.code.as_deref(), Some("connect_private_failed"));
        steps.abort();
        stop.send_replace(true);
        task.await.unwrap();    }

    #[tokio::test(start_paused = true)]
    async fn a_site_already_saved_as_published_reaches_the_running_caddy() {
        let (supervisor, linked, dir) = linked_supervisor("publicado-sem-aplicar", None, "http://127.0.0.1:9");
        supervisor.start(&linked).await.unwrap();
        // A gravação passou e a troca na supervisão de pé falhou: o disco já diz publicado.
        state::write(dir.path(), &Linked { preview_published: true, ..linked.clone() }).unwrap();
        supervisor.preview_port_opened();
        let closed = ConnectError::new(StatusCode::CONFLICT, "connect_preview_port_closed", "porta fechada");
        let (_, first) = supervisor.publish(&supervisor.preview_port, closed, |linked| &mut linked.preview_published, None).await.unwrap();
        assert!(!first, "já estava gravado como publicado");
        let served = supervisor.run.lock().await.as_ref().expect("a supervisão parou").linked.borrow().preview_published;
        assert!(served, "o site gravado não chegou à supervisão de pé");
        supervisor.stop().await;    }

    #[tokio::test(start_paused = true)]
    async fn team_guest_publication_never_starts_after_expiry_or_a_change_of_host() {
        let (supervisor, linked, dir) = linked_supervisor("publicar-prazo", None, "http://127.0.0.1:9");
        supervisor.guest_port_opened();
        let starts = supervisor.publish_starts();
        let held = supervisor.linking.lock().await;
        let deadline = Instant::now() + Duration::from_secs(30);
        let error = supervisor.publish_guest_until(deadline, &linked.guest_host).await.err().expect("prazo vencido na fila");
        assert_eq!(error.status, StatusCode::GATEWAY_TIMEOUT);
        drop(held);
        let error = supervisor.publish_guest_until(deadline, &linked.guest_host).await.err().expect("prazo vencido com a trava livre");
        assert_eq!(error.status, StatusCode::GATEWAY_TIMEOUT);
        let error = supervisor.publish_guest_until(Instant::now() + Duration::from_secs(30), "outro--guest.acme.hangar.dev.br")
            .await.err().expect("o host mudou");
        assert_eq!(error.status, StatusCode::CONFLICT);
        assert!(!state::read(dir.path()).unwrap().unwrap().guest_published);
        assert!(!starts.has_changed().unwrap());
        let result = supervisor.publish_guest_until(Instant::now() + Duration::from_secs(30), &linked.guest_host).await.unwrap();
        assert!(result.guest_published);
        assert!(starts.has_changed().unwrap());
        supervisor.stop().await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_publish_that_starts_the_stopped_connect_is_announced_and_one_on_the_running_connect_is_not() {
        let (supervisor, _linked, _dir) = linked_supervisor("publicar-religa", None, "http://127.0.0.1:9");
        supervisor.guest_port_opened();
        let mut starts = supervisor.publish_starts();
        supervisor.publish_guest().await.unwrap();
        assert!(starts.has_changed().unwrap(), "a publicação religou o Connect parado sem avisar");
        starts.borrow_and_update();
        supervisor.publish_guest().await.unwrap();
        assert!(!starts.has_changed().unwrap(), "a publicação na supervisão de pé contou como subida nova");
        supervisor.stop().await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_guest_site_the_service_refused_is_not_handed_out() {
        let (supervisor, linked, _dir) = linked_supervisor("convite-recusado", None, "http://127.0.0.1:9");
        supervisor.guest_port_opened();
        supervisor.publish_guest().await.unwrap();
        // Relógio parado: deixa o estado inicial do túnel assentar antes da recusa, que ele zeraria.
        tokio::time::sleep(Duration::from_secs(1)).await;
        let refused = ConnectError::new(StatusCode::BAD_GATEWAY, "connect_tunnel_proxy_refused", "o serviço recusou o convite");
        lock(&supervisor.live).site_errors.insert(linked.guest_host.clone(), refused);
        let error = supervisor.publish_guest().await.err().expect("o link do convite saiu com o endereço recusado");
        assert_eq!(error.code, "connect_tunnel_proxy_refused");
        supervisor.stop().await;
    }

    #[tokio::test]
    async fn an_interrupted_start_stops_showing_running_and_says_it_failed() {
        let (supervisor, _, _dir) = linked_supervisor("subida-interrompida", None, "http://127.0.0.1:9");
        // A tarefa da subida que entrou em pânico solta a trava ao desenrolar.
        drop(supervisor.begin_retry().await.unwrap());
        assert!(supervisor.status().running);
        supervisor.start_interrupted("a tarefa entrou em pânico");
        let status = supervisor.status();
        assert!(!status.running, "{status:?}");
        assert_eq!(status.stage.as_ref().and_then(|stage| stage.code.as_deref()), Some("connect_start_failed"));
        assert!(status.error.as_deref().is_some_and(|error| error.contains("pânico")), "{status:?}");    }

    /// A conferência de fora que responde o que estiver em `answer` na hora da chamada.
    fn switchable_reach(first: Result<(), String>) -> (ReachCheck, Arc<Mutex<Result<(), String>>>) {
        let answer = Arc::new(Mutex::new(first));
        let shared = answer.clone();
        let check: ReachCheck = Arc::new(move |_, _| {
            let answer = shared.lock().unwrap().clone();
            Box::pin(async move { answer })
        });
        (check, answer)
    }

    #[tokio::test(start_paused = true)]
    async fn a_certificate_that_arrives_after_the_deadline_still_reaches_ready() {
        let tmp = tempfile_dir("certificado-tarde");
        let dir = tmp.path().to_path_buf();
        let live = Shared::default();
        { let mut live = lock(&live); live.tunnel = true; live.caddy.running = true; }
        let stages = Stages::new();
        let mut seen = stages.now.subscribe();
        let (check, mut calls) = reach(Ok(()));
        let task = start_progress(&live, &stages, &dir, Some(check));
        let failed = until_step(&mut seen, ConnectStep::Failed).await;
        assert_eq!(failed.code.as_deref(), Some("connect_certificate_timeout"));
        certificate(&dir);
        until_step(&mut seen, ConnectStep::Ready).await;
        assert!(calls.try_recv().is_ok(), "pronto só depois da conferência de fora");
        task.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn a_site_that_answers_from_outside_after_the_deadline_still_reaches_ready() {
        let tmp = tempfile_dir("fora-tarde");
        let dir = tmp.path().to_path_buf();
        certificate(&dir);
        let live = Shared::default();
        { let mut live = lock(&live); live.tunnel = true; live.caddy.running = true; }
        let stages = Stages::new();
        let mut seen = stages.now.subscribe();
        let (check, answer) = switchable_reach(Err("HTTP 502".to_owned()));
        let task = start_progress(&live, &stages, &dir, Some(check));
        let failed = until_step(&mut seen, ConnectStep::Failed).await;
        assert_eq!(failed.code.as_deref(), Some("connect_outside_unreachable"));
        *answer.lock().unwrap() = Ok(());
        until_step(&mut seen, ConnectStep::Ready).await;
        task.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn a_refused_second_link_keeps_the_step_of_the_link_in_progress() {
        let (supervisor, linked, _dir) = linked_supervisor("segunda-ligacao", None, "http://127.0.0.1:9");
        supervisor.start(&linked).await.unwrap();
        // Sem a tarefa de passos, que regravaria o passo a cada volta e esconderia a recusa que o apagou.
        supervisor.run.lock().await.as_mut().expect("a supervisão subiu").end_progress().await;
        let before = supervisor.reached();
        assert!(before.is_some(), "a ligação em curso já passou de um passo");
        let request = LinkRequest { service_url: linked.service_url.clone(), account: linked.account.clone(), password: "senha-de-teste".into(),
            session_token: None, only_new: false, machine_name: linked.machine_id.clone(), create_account: false, email: None };
        let refused = supervisor.begin_link(request).await.err().expect("a máquina de pé recusa outra ligação");
        assert_eq!(refused.code, "connect_already_linked");
        assert_eq!(supervisor.reached(), before, "a recusa apagou o passo da ligação em curso");
        supervisor.stop().await;
    }

    #[tokio::test(start_paused = true)]
    async fn every_refused_site_reaches_whoever_published_it() {
        let tmp = tempfile_dir("dois-recusados");
        let dir = tmp.path().to_path_buf();
        let supervisor = Supervisor::new(dir.clone(), dir.join("logs"), Arc::new(Store::new(dir.clone(), None)), 8765);
        lock(&supervisor.live).host = Some(HOST.into());
        let linked = test_linked();
        let (guest, preview) = (linked.guest_host.clone(), linked.preview_host.clone());
        let mut fake = crate::tunnel::fake_frps::FakeFrps::new(&linked.frps_token);
        fake.refuse_proxy(&guest, Some("convite recusado"));
        fake.refuse_proxy(&preview, Some("prévia recusada"));
        let sites = [HOST, &guest, &preview].map(|host| crate::tunnel::Site { host: host.to_owned() }).to_vec();
        let tunnel = Tunnel::start(TunnelConfig { dialer: fake.dialer(), token: linked.frps_token.clone(), machine_key: linked.machine_key.clone(),
            hostname: "teste".to_owned(), sites });
        let watcher = tokio::spawn(watch_tunnel(tunnel.events(), supervisor.live.clone(), watch::channel(false).0));
        // Os três pedidos chegam ao frps falso; o relógio parado só anda com as respostas já tratadas.
        let mut asked = 0;
        while asked < 3 {
            if let crate::tunnel::fake_frps::Seen::Msg(crate::tunnel::codec::Msg::NewProxy(_)) = tokio::time::timeout(Duration::from_secs(300), fake.next()).await.unwrap() {
                asked += 1;
            }
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
        let reason = |host: &str| supervisor.site_refused(host).map(|error| error.msg);
        assert!(reason(&guest).is_some_and(|msg| msg.contains("convite recusado")), "{:?}", reason(&guest));
        assert!(reason(&preview).is_some_and(|msg| msg.contains("prévia recusada")), "a recusa da prévia não chegou a quem a publicou: {:?}", reason(&preview));
        assert!(supervisor.status().error.as_deref().is_some_and(|error| error.contains(&guest)), "o erro da tela segue o primeiro site recusado");
        tunnel.stop().await;
        watcher.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_passing_tunnel_drop_does_not_end_the_link() {
        let tmp = tempfile_dir("queda-passageira");
        let dir = tmp.path().to_path_buf();
        certificate(&dir);
        let supervisor = Arc::new(Supervisor::new(dir.clone(), dir.join("logs"), Arc::new(Store::new(dir.clone(), None)), 8765));
        supervisor.stages.at(ConnectStep::TunnelLogin);
        let mut seen = supervisor.stages();
        let end = tokio::spawn({ let supervisor = supervisor.clone(); async move { supervisor.link_end().await } });
        let steps = tokio::spawn(progress(supervisor.live.clone(), supervisor.stages.clone(), HOST.to_owned(), dir.clone(), None, false));
        apply_tunnel(&mut lock(&supervisor.live), TunnelState::Down { cause: "rede".into() });
        until_step(&mut seen, ConnectStep::Failed).await;
        { let mut live = lock(&supervisor.live); live.host = Some(HOST.into()); apply_tunnel(&mut live, logged_in(&[HOST])); live.caddy.running = true; }
        until_step(&mut seen, ConnectStep::Ready).await;
        assert_eq!(end.await.unwrap(), Some(ConnectStep::Ready), "a queda passageira do túnel contou como fim da ligação");
        steps.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_tunnel_that_stays_down_ends_the_link_where_it_stopped_after_the_patience() {
        let tmp = tempfile_dir("queda-longa");
        let dir = tmp.path().to_path_buf();
        let supervisor = Arc::new(Supervisor::new(dir.clone(), dir.join("logs"), Arc::new(Store::new(dir.clone(), None)), 8765));
        supervisor.stages.at(ConnectStep::TunnelLogin);
        let mut seen = supervisor.stages();
        let end = tokio::spawn({ let supervisor = supervisor.clone(); async move { supervisor.link_end().await } });
        let steps = tokio::spawn(progress(supervisor.live.clone(), supervisor.stages.clone(), HOST.to_owned(), dir.clone(), None, false));
        apply_tunnel(&mut lock(&supervisor.live), TunnelState::Down { cause: "rede".into() });
        until_step(&mut seen, ConnectStep::Failed).await;
        let failed_at = Instant::now();
        let ended = tokio::time::timeout(Duration::from_secs(600), end).await.expect("o fim da ligação não chegou").unwrap();
        assert_eq!(ended, Some(ConnectStep::TunnelLogin));
        assert!(Instant::now() - failed_at >= READY_PATIENCE, "contou antes de dar tempo ao túnel voltar");
        steps.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn a_login_refused_by_the_service_ends_the_link_at_once() {
        let tmp = tempfile_dir("login-recusado-fim");
        let dir = tmp.path().to_path_buf();
        let supervisor = Arc::new(Supervisor::new(dir.clone(), dir.join("logs"), Arc::new(Store::new(dir.clone(), None)), 8765));
        supervisor.stages.at(ConnectStep::TunnelLogin);
        let end = tokio::spawn({ let supervisor = supervisor.clone(); async move { supervisor.link_end().await } });
        let steps = tokio::spawn(progress(supervisor.live.clone(), supervisor.stages.clone(), HOST.to_owned(), dir.clone(), None, false));
        apply_tunnel(&mut lock(&supervisor.live), TunnelState::LoginRefused { reason: "conta vencida".into() });
        let started = Instant::now();
        let ended = tokio::time::timeout(Duration::from_secs(600), end).await.expect("o fim da ligação não chegou").unwrap();
        assert_eq!(ended, Some(ConnectStep::TunnelLogin));
        assert!(Instant::now() - started < Duration::from_secs(5), "a recusa do serviço esperou como queda passageira");
        steps.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn a_short_tunnel_drop_stays_out_of_the_status_error_and_a_long_one_shows() {
        let tmp = tempfile_dir("queda-curta-sem-aviso");
        let dir = tmp.path().to_path_buf();
        let supervisor = Supervisor::new(dir.clone(), dir.join("logs"), Arc::new(Store::new(dir.clone(), None)), 8765);
        apply_tunnel(&mut lock(&supervisor.live), TunnelState::Down { cause: "rede".into() });
        let status = supervisor.status();
        assert!(!status.enabled, "fora do ar para quem escolhe a rota");
        assert_eq!(status.error, None, "reconexão em curso virou aviso na tela");
        tokio::time::advance(Duration::from_secs(30)).await;
        // A nova tentativa que cai de novo não recomeça a conta.
        apply_tunnel(&mut lock(&supervisor.live), TunnelState::Down { cause: "rede de novo".into() });
        tokio::time::advance(Duration::from_secs(30)).await;
        assert!(supervisor.status().error.is_some_and(|error| error.contains("rede de novo")), "a queda que dura não apareceu");
        apply_tunnel(&mut lock(&supervisor.live), logged_in(&[]));
        assert_eq!(supervisor.status().error, None);
        apply_tunnel(&mut lock(&supervisor.live), TunnelState::LoginRefused { reason: "conta vencida".into() });
        assert!(supervisor.status().error.is_some_and(|error| error.contains("conta vencida")), "a recusa do serviço é bloqueio: aparece na hora");
    }

    #[tokio::test(start_paused = true)]
    async fn a_busy_connect_port_ends_the_link_instead_of_waiting_forever() {
        let tmp = tempfile_dir("porta-ocupada-fim");
        let dir = tmp.path().to_path_buf();
        let supervisor = Arc::new(Supervisor::new(dir.clone(), dir.join("logs"), Arc::new(Store::new(dir.clone(), None)), 8765));
        supervisor.stages.at(ConnectStep::TunnelLogin);
        let mut seen = supervisor.stages();
        let end = tokio::spawn({ let supervisor = supervisor.clone(); async move { supervisor.link_end().await } });
        let steps = tokio::spawn(progress(supervisor.live.clone(), supervisor.stages.clone(), HOST.to_owned(), dir.clone(), None, false));
        apply_tunnel(&mut lock(&supervisor.live), logged_in(&[]));
        supervisor.port_failed("porta do Connect 8768 indisponível (em uso)".into());
        let failed = until_step(&mut seen, ConnectStep::Failed).await;
        assert_eq!(failed.code.as_deref(), Some("connect_port_busy"));
        let ended = tokio::time::timeout(Duration::from_secs(600), end).await.expect("a porta ocupada deixou a ligação pendente").unwrap();
        assert!(ended.is_some_and(|step| step != ConnectStep::Ready), "{ended:?}");
        // A porta liberada deixa a ligação seguir.
        supervisor.port_opened();
        lock(&supervisor.live).caddy.running = true;
        until_step(&mut seen, ConnectStep::Certificate).await;
        steps.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn a_caddy_that_keeps_falling_fails_the_step_and_a_healthy_start_clears_it() {
        let tmp = tempfile_dir("caddy-caindo-passo");
        let dir = tmp.path().to_path_buf();
        let live = Shared::default();
        { let mut live = lock(&live); live.tunnel = true; live.caddy.restarts = 3; live.caddy.last_exit = Some(1); }
        let stages = Stages::new();
        let mut seen = stages.now.subscribe();
        let task = start_progress(&live, &stages, &dir, None);
        let failed = until_step(&mut seen, ConnectStep::Failed).await;
        assert_eq!(failed.code.as_deref(), Some("connect_child_down"));
        assert!(stages.seen.borrow().passing, "o Caddy segue tentando: a falha ainda pode sair sozinha");
        { let mut live = lock(&live); live.caddy.running = true; live.caddy.restarts = 0; }
        until_step(&mut seen, ConnectStep::Certificate).await;
        task.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_attempt_ends_the_watch_of_the_old_one_without_its_result() {
        let (supervisor, _linked, _dir) = linked_supervisor("tentativa-nova", None, "http://127.0.0.1:9");
        supervisor.stages.at(ConnectStep::TunnelLogin);
        let end = tokio::spawn({ let supervisor = supervisor.clone(); async move { supervisor.link_end().await } });
        tokio::task::yield_now().await;
        supervisor.stages.publish(ConnectStage::failed("connect_tunnel_down"), true);
        drop(supervisor.begin_retry().await.unwrap());
        supervisor.stages.at(ConnectStep::Ready);
        let ended = tokio::time::timeout(Duration::from_secs(600), end).await.expect("o fim da ligação não chegou").unwrap();
        assert_eq!(ended, None, "a tentativa nova foi contada como fim da antiga");
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_version_folder_is_logged_and_the_others_are_still_cleaned() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile_dir("frpc-ilegivel");
        let dir = tmp.path();
        let (locked, frpc) = (dir.join("bin/0.70.0"), dir.join("bin/0.71.0/frpc"));
        std::fs::create_dir_all(&locked).unwrap();
        std::fs::create_dir_all(frpc.parent().unwrap()).unwrap();
        std::fs::write(&frpc, "programa").unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        // Root lê qualquer pasta: aqui não há o que provar.
        if std::fs::read_dir(&locked).is_ok() {
            return;
        }
        let (seen, mut logged) = mpsc::unbounded_channel();
        {
            let _log = listen(&["connect_frpc_not_removed"], seen);
            remove_frpc_files(dir);
        }
        let _ = std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755));
        assert!(logged.try_recv().is_ok(), "a pasta que não se leu saiu calada");
        assert!(!frpc.exists(), "a pasta ilegível parou a limpeza das outras");
    }

    #[test]
    fn the_owner_host_is_up_only_after_the_frps_accepts_its_proxy_in_this_session() {
        let tmp = tempfile_dir("dono-sem-aceite");
        let dir = tmp.path().to_path_buf();
        let supervisor = Supervisor::new(dir.clone(), dir.join("logs"), Arc::new(Store::new(dir.clone(), None)), 8765);
        {
            let mut live = lock(&supervisor.live);
            live.host = Some(HOST.into());
            live.caddy.running = true;
            // Sessão nova do túnel: logada, com o proxy do dono ainda sem resposta do `frps`.
            assert!(apply_tunnel(&mut live, logged_in(&[])), "o Caddy sobe com a sessão logada");
        }
        assert!(!supervisor.status().enabled, "o host do dono foi dado por no ar antes do aceite do proxy dele");
        apply_tunnel(&mut lock(&supervisor.live), logged_in(&[HOST]));
        assert!(supervisor.status().enabled);
    }

    #[tokio::test(start_paused = true)]
    async fn a_short_tunnel_drop_while_linking_keeps_the_login_step_and_a_long_one_fails() {
        let tmp = tempfile_dir("queda-curta-passo");
        let dir = tmp.path().to_path_buf();
        let (live, stages) = (Shared::default(), Stages::new());
        let mut seen = stages.now.subscribe();
        let task = start_progress(&live, &stages, &dir, None);
        let started = Instant::now();
        apply_tunnel(&mut lock(&live), TunnelState::Down { cause: "rede".into() });
        tokio::time::sleep(TUNNEL_DOWN_ALERT / 2).await;
        assert_eq!(step_now(&stages), Some(ConnectStep::TunnelLogin), "a reconexão curta apareceu como falha na tela");
        let failed = until_step(&mut seen, ConnectStep::Failed).await;
        assert_eq!(failed.code.as_deref(), Some("connect_tunnel_down"));
        assert!(Instant::now() - started >= TUNNEL_DOWN_ALERT, "a queda virou falha antes do prazo do aviso");
        task.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn the_end_of_a_link_reads_the_step_and_whether_it_passes_from_the_same_value() {
        let tmp = tempfile_dir("fim-um-valor");
        let dir = tmp.path().to_path_buf();
        let supervisor = Arc::new(Supervisor::new(dir.clone(), dir.join("logs"), Arc::new(Store::new(dir.clone(), None)), 8765));
        supervisor.stages.at(ConnectStep::TunnelLogin);
        supervisor.stages.publish(ConnectStage::failed("connect_tunnel_down"), false);
        // O passo seguinte está no meio da publicação: o passo atingido já mudou, o valor publicado ainda é a falha.
        *supervisor.stages.reached() = Some(ConnectStep::Certificate);
        let ended = tokio::time::timeout(Duration::from_secs(600), supervisor.link_end()).await.expect("o fim da ligação não chegou");
        assert_eq!(ended, Some(ConnectStep::TunnelLogin), "o fim juntou a falha de uma publicação com o passo de outra");

        // O observador já leu a falha passageira e espera: o passo seguinte, que não passa, não é o fim.
        supervisor.stages.at(ConnectStep::TunnelLogin);
        supervisor.stages.publish(ConnectStage::failed("connect_tunnel_down"), true);
        let end = tokio::spawn({ let supervisor = supervisor.clone(); async move { supervisor.link_end().await } });
        tokio::task::yield_now().await;
        supervisor.stages.publish(ConnectStage::at(ConnectStep::Certificate), false);
        tokio::task::yield_now().await;
        assert!(!end.is_finished(), "o passo depois da falha passageira foi tomado como o fim");
        supervisor.stages.at(ConnectStep::Ready);
        let ended = tokio::time::timeout(Duration::from_secs(600), end).await.expect("o fim da ligação não chegou").unwrap();
        assert_eq!(ended, Some(ConnectStep::Ready));
    }

    /// Serve `body` uma vez: avisa por `requested` quando o pedido chega e só responde depois de `release`.
    async fn serve_on_release(body: Vec<u8>) -> (String, oneshot::Receiver<()>, oneshot::Sender<()>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/pacote", listener.local_addr().unwrap());
        let ((requested, requested_rx), (release, release_rx)) = (oneshot::channel(), oneshot::channel::<()>());
        tokio::spawn(async move {
            let Ok((mut socket, _)) = listener.accept().await else { return };
            let mut request = [0u8; 4096];
            let _ = socket.read(&mut request).await;
            let _ = requested.send(());
            if release_rx.await.is_err() { return; }
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = socket.write_all(head.as_bytes()).await;
            let _ = socket.write_all(&body).await;
        });
        (url, requested_rx, release)
    }

    #[tokio::test]
    async fn a_tunnel_that_drops_while_the_missing_caddy_downloads_holds_the_caddy_until_it_logs_in_again() {
        let data = tar_gz(PROGRAM, script_text("exit 7").as_bytes());
        let (url, requested, release) = serve_on_release(data.clone()).await;
        let mut h = harness("caddy-sumiu-sem-tunel", PathBuf::new(), Some(package_at(url, &data)), &[300]);
        h.spec.program = h.dir.join("bin/teste").join(PROGRAM);
        let live = h.live.clone();
        // A supervisão roda nesta thread (runtime de uma thread só): os avisos dela chegam aqui.
        let (logged, mut codes) = mpsc::unbounded_channel();
        let _log = listen(&["connect_program_restored", "connect_child_down"], logged);
        let task = tokio::spawn(keep(h.spec, live.clone(), h.gate, h.stop_rx));
        tokio::time::timeout(Duration::from_secs(20), requested).await.expect("o download não começou").unwrap();
        h._open[0].send_replace(false);
        release.send(()).unwrap();
        let code = tokio::time::timeout(Duration::from_secs(20), codes.recv()).await.expect("o Caddy não voltou ao disco").unwrap();
        assert_eq!(code, "connect_program_restored");
        {
            // Parado sem queda contada: o Caddy baixado não chegou a abrir com o túnel fora.
            let caddy = &lock(&live).caddy;
            assert!(!caddy.running && caddy.restarts == 0 && caddy.last_exit.is_none(), "o Caddy baixado abriu com o túnel fora");
        }
        h._open[0].send_replace(true);
        let code = tokio::time::timeout(Duration::from_secs(20), codes.recv()).await.expect("o Caddy não abriu com o túnel de volta").unwrap();
        assert_eq!(code, "connect_child_down");
        assert_eq!(lock(&live).caddy.last_exit, Some(7), "a queda não foi a saída do Caddy: ele não chegou a abrir");
        h.stop.send_replace(true);
        tokio::time::timeout(Duration::from_secs(10), task).await.expect("a supervisão não parou").unwrap();
    }

    /// Apagada quando sai de escopo, também no teste que falha.
    fn tempfile_dir(name: &str) -> tempfile::TempDir {
        tempfile::Builder::new().prefix(&format!("hangar-connect-{name}-")).tempdir().unwrap()
    }

    #[tokio::test(start_paused = true)]
    async fn the_account_is_read_again_every_minute_until_the_stop() {
        let (stop, stop_rx) = watch::channel(false);
        let (passed, mut passes) = mpsc::unbounded_channel();
        let start = Instant::now();
        let task = tokio::spawn(every(ACCOUNT_SYNC_EVERY, stop_rx, move || {
            let passed = passed.clone();
            async move { let _ = passed.send(Instant::now()); }
        }));
        for minute in 1..=3 {
            let at = passes.recv().await.expect("o laço parou antes da parada");
            assert_eq!(at - start, Duration::from_secs(60 * minute));
        }
        stop.send_replace(true);
        task.await.unwrap();
        assert!(passes.try_recv().is_err(), "nada depois da parada");
    }

    #[tokio::test]
    async fn note_account_devices_lifts_suspension_immediately() {
        let dir = tempfile_dir("note-account-devices");
        let devices = Arc::new(Store::new(dir.path().to_path_buf(), None));
        let supervisor = Supervisor::new(dir.path().to_path_buf(), dir.path().to_path_buf(), devices.clone(), 8765);
        // Máquina recém-ligada numa conta existente nasce suspensa até a primeira leitura boa.
        assert!(!devices.suspend_account_devices(true));
        let mut read = supervisor.account_read();
        assert!(!*read.borrow_and_update());
        let rows: Vec<account_devices::AccountDevice> = serde_json::from_value(serde_json::json!([
            {"device_id": "phone-1", "name": "iPhone", "status": "approved", "created_at": 1.0}
        ])).expect("aparelho da conta");
        let started_gen = supervisor.account_refusal_gen();
        supervisor.note_account_devices(&rows, started_gen).await;
        // Suspensão levantada na hora e sinal de conta lida publicado, sem esperar o laço de 60 s.
        assert!(!devices.suspend_account_devices(false), "a suspensão já devia estar desligada");
        assert!(*read.borrow_and_update());
    }

    #[tokio::test]
    async fn stale_account_devices_read_does_not_lift_newer_refusal() {
        let dir = tempfile_dir("stale-account-devices");
        let devices = Arc::new(Store::new(dir.path().to_path_buf(), None));
        let supervisor = Arc::new(Supervisor::new(dir.path().to_path_buf(), dir.path().to_path_buf(), devices.clone(), 8765));
        let rows: Vec<account_devices::AccountDevice> = serde_json::from_value(serde_json::json!([
            {"device_id": "phone-1", "name": "iPhone", "status": "approved", "created_at": 1.0}
        ])).expect("aparelho da conta");
        let (release_tx, release_rx) = oneshot::channel::<()>();

        // 1. Consulta iniciada antes da recusa captura a geração antiga e fica retida em outra tarefa.
        let started_gen = supervisor.account_refusal_gen();
        let sup_bg = Arc::clone(&supervisor);
        let rows_bg = rows.clone();
        let delayed = tokio::spawn(async move {
            let _ = release_rx.await;
            sup_bg.note_account_devices(&rows_bg, started_gen).await;
        });

        // 2. Recusa da máquina chega enquanto a leitura antiga ainda está em voo.
        assert!(supervisor.account_sync.record_refusal(None));
        supervisor.account_sync.read.send_if_modified(|good| { *good = false; false });

        // 3. Resposta antiga é liberada: não pode desfazer a suspensão nem publicar `read = true`.
        let _ = release_tx.send(());
        delayed.await.unwrap();
        assert!(devices.suspend_account_devices(true), "a suspensão criada pela recusa mais recente devia continuar ativa");
        assert!(!*supervisor.account_read().borrow());

        // 4. Só uma leitura iniciada depois da recusa levanta a suspensão.
        let fresh_gen = supervisor.account_refusal_gen();
        supervisor.note_account_devices(&rows, fresh_gen).await;
        assert!(!devices.suspend_account_devices(false), "leitura posterior à recusa levanta a suspensão");
    }
}
