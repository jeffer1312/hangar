//! Túnel do Connect e Caddy como filho do servidor: sobem na ordem certa, voltam depois de cair e morrem com ele.
//!
//! No Mac nada mata o filho junto com o pai: o Caddy que sobrou é encerrado por `kill_leftover` na volta do Hangar.
use std::ffi::{OsStr, OsString};
use std::io;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use serde::Serialize;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use tokio::process::{Child, Command};
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;

use super::account_devices;
use super::binaries::Package;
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Status {
    /// Túnel logado e Caddy de pé, sem endereço recusado pelo serviço.
    pub enabled: bool,
    /// A supervisão ligada, mesmo com o túnel entrando ou o Caddy esperando para voltar.
    pub running: bool,
    pub host: Option<String>,
    pub error: Option<String>,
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
    /// O serviço aceitou o login e recusou um endereço.
    proxy_error: Option<ConnectError>,
    /// `connect.json` existe e não se leu; sai na próxima leitura que der certo.
    state_error: Option<String>,
    preview_port_error: Option<String>,
    hook_port_error: Option<String>,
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
    /// A ligação que o Caddy serve: mudou, ele volta com os sites novos.
    linked: watch::Sender<Linked>,
}

impl Run {
    /// Site novo entra na sessão viva do túnel, sem login novo; o Caddy volta para ler o site.
    fn publish(&self, linked: &Linked) -> Result<(), ConnectError> {
        self.tunnel.set_sites(config::tunnel_sites(linked)?);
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
    live: Shared,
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
    linking: tokio::sync::Mutex<()>,
    peer_links: Links,
    /// O site da prévia já respondeu de fora: antes disso, publicado não quer dizer alcançável.
    preview_reached: AtomicBool,
    /// O site de webhooks (`--hook`) já respondeu de fora.
    hook_reached: AtomicBool,
    account_sync: AccountSync,
}

/// Leitura dos aparelhos da conta que aplica a revogação aqui.
#[derive(Clone)]
struct AccountSync {
    devices: Arc<Store>,
    /// A falha já foi registrada: serviço fora por horas daria uma linha por minuto.
    failing: Arc<AtomicBool>,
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

    /// `suspended_before`: a suspensão de antes da subida, que já a ligou; o aviso no log sai quando ela começa.
    async fn pass_since(&self, linked: &Linked, suspended_before: Option<bool>) -> Pass {
        let failure = match account_devices::apply_revocations(linked, &self.devices).await {
            Ok(()) => {
                self.devices.suspend_account_devices(false);
                self.failing.store(false, Ordering::Relaxed);
                self.read.send_if_modified(|good| !std::mem::replace(good, true));
                return Pass::Read;
            }
            Err(failure) => failure,
        };
        // Sem avisar: só a volta a `true` interessa a quem escuta.
        self.read.send_if_modified(|good| { *good = false; false });
        let refused = failure.machine_refused();
        let error = ConnectError::from(failure);
        let newly_suspended = refused && {
            let was = self.devices.suspend_account_devices(true);
            !suspended_before.unwrap_or(was)
        };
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
    async fn first_pass(&self, linked: &Linked, suspended_before: bool) {
        if self.pass_since(linked, Some(suspended_before)).await == Pass::Failed {
            self.devices.suspend_account_devices(suspended_before);
        }
    }
}

fn main_port_message() -> String {
    format!("CP_PORT={CONNECT_PORT} é a porta do Connect")
}

fn start_failed(cause: String) -> ConnectError {
    ConnectError::new(StatusCode::INTERNAL_SERVER_ERROR, "connect_start_failed", format!("o Connect não subiu: {cause}"))
}

pub(super) async fn off_thread<T: Send + 'static>(op: impl FnOnce() -> Result<T, ConnectError> + Send + 'static) -> Result<T, ConnectError> {
    tokio::task::spawn_blocking(op).await.unwrap_or_else(|cause| Err(start_failed(cause.to_string())))
}

impl Supervisor {
    pub fn new(dir: PathBuf, log_dir: PathBuf, devices: Arc<Store>, main_port: u16) -> Self {
        let live = Live { port_error: (main_port == CONNECT_PORT).then(main_port_message), ..Live::default() };
        let account_sync = AccountSync { devices: devices.clone(), failing: Arc::default(), read: watch::channel(false).0 };
        Self { dir, log_dir, main_port, devices, account_sync, programs: None, live: Arc::new(Mutex::new(live)), bound: watch::channel(false).0,
            guest_port: watch::channel(false).0, preview_port: watch::channel(false).0, hook_port: watch::channel(false).0,
            run: tokio::sync::Mutex::new(None), linking: tokio::sync::Mutex::new(()), peer_links: Links::default(),
            preview_reached: AtomicBool::new(false), hook_reached: AtomicBool::new(false) }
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

    pub async fn linked(&self) -> Option<Linked> {
        self.read_linked().await.ok().flatten()
    }

    pub fn status(&self) -> Status {
        let live = lock(&self.live);
        let caddy = &live.caddy;
        let falling = (caddy.restarts >= 3).then(|| {
            let exit = caddy.last_exit.map_or_else(|| "desconhecida".to_owned(), |code| code.to_string());
            format!("caddy caiu {} vezes (saída {exit}); veja connect-caddy.log na pasta de logs do Hangar", caddy.restarts)
        });
        let coded = |error: &Option<ConnectError>| error.as_ref().map(|error| error.msg.clone());
        let error = live.port_error.clone().or_else(|| live.state_error.clone()).or_else(|| self.devices.fault().map(str::to_owned))
            .or_else(|| live.start_error.clone()).or_else(|| coded(&live.program_error)).or_else(|| coded(&live.proxy_error))
            .or_else(|| coded(&live.login_error)).or(falling);
        Status { enabled: live.tunnel && live.caddy.running && live.proxy_error.is_none(), running: live.active, host: live.host.clone(), error }
    }

    /// A máquina está ligada ao Connect ou deveria estar: supervisão de pé, subida já tentada nesta vida (o `host` sai
    /// só no `forget`) ou `connect.json` ilegível. Sem disco: quem pergunta a cada poucos segundos não relê o arquivo.
    pub fn linked_hint(&self) -> bool {
        let live = lock(&self.live);
        live.active || live.host.is_some() || live.state_error.is_some()
    }

    async fn halt(&self, run: &mut Option<Run>) {
        if let Some(Run { stop, done, tunnel, watcher, .. }) = run.take() {
            let _ = stop.send(true);
            tunnel.stop().await;
            // Depois do túnel parado o vigia não escreve mais: o último estado dele não volta ao `Live`.
            let _ = watcher.await;
            let _ = done.await;
        }
        let mut live = lock(&self.live);
        live.active = false;
        live.tunnel = false;
        live.login_error = None;
        live.proxy_error = None;
        live.program_error = None;
        live.caddy = ChildState::default();
    }

    /// O Caddy e o pacote dele, para baixar de novo se o programa sumir.
    async fn caddy(&self) -> Result<(PathBuf, Option<Package>), ConnectError> {
        if let Some((caddy, _)) = &self.programs {
            return Ok((caddy.clone(), None));
        }
        let package = binaries::local()?;
        Ok((binaries::fetch(&package, &self.dir).await?, Some(package)))
    }

    fn tunnel_config(&self, linked: &Linked) -> Result<TunnelConfig, ConnectError> {
        let (sites, token, key) = (config::tunnel_sites(linked)?, linked.frps_token.clone(), linked.machine_key.clone());
        Ok(match &self.programs {
            Some((_, frps)) => TunnelConfig { dialer: frps.clone(), token, machine_key: key, hostname: "teste".to_owned(), sites },
            None => TunnelConfig::new(config::frps(linked)?, token, key, sites),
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
        let tunnel_config = self.tunnel_config(linked)?;
        // O `frpc` de antes seguraria os mesmos nomes no `frps`, e o túnel novo teria os proxies recusados.
        retire_frpc(&self.dir).await?;
        let (caddy, package) = self.caddy().await?;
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
        let run = Run { stop, done, tunnel, watcher, linked: linked_tx };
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
        // Suspensos antes do túnel e até a primeira leitura, que corre junto com a subida: aparelho revogado na conta
        // com a máquina desligada não entra nem por um minuto, e a subida não espera o serviço responder.
        let suspended_before = self.devices.suspend_account_devices(true);
        let ((), launched) = tokio::join!(self.account_sync.first_pass(linked, suspended_before), self.launch(linked));
        match launched {
            Ok(started) => {
                *run = Some(started);
                Ok(())
            }
            Err(error) => {
                tracing::warn!(code = error.code, "o Connect não subiu: {}", error.msg);
                let mut live = lock(&self.live);
                live.active = false;
                live.start_error = Some(error.msg.clone());
                Err(error)
            }
        }
    }

    pub async fn stop(&self) {
        let mut run = self.run.lock().await;
        self.halt(&mut run).await;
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

    /// Falha ao subir o túnel e o Caddy devolve o erro, mas a ligação fica gravada: o serviço já trocou a chave.
    /// Quem pede de novo a mesma ligação com a supervisão parada só tenta subir outra vez.
    pub async fn link(&self, request: LinkRequest) -> Result<(), ConnectError> {
        let _linking = self.linking.lock().await;
        if let Some(refusal) = self.port_refusal() {
            return Err(refusal);
        }
        let read = self.read_linked().await;
        if let Ok(Some(saved)) = &read {
            let same = saved.account == request.account && saved.machine_id == request.machine_name;
            if !same || lock(&self.live).active {
                return Err(ConnectError::new(StatusCode::CONFLICT, "connect_already_linked", "esta máquina já está ligada ao Connect"));
            }
            self.devices.set_identity(Some(saved.identity()?));
            return self.start(saved).await;
        }
        let linked = state::register(&request).await?;
        let (dir, saved, unreadable) = (self.dir.clone(), linked.clone(), read.is_err());
        off_thread(move || {
            // Só depois do registro: senha errada não tira do lugar um arquivo bom que falhou por um instante.
            if unreadable {
                state::set_aside(&dir)?;
            }
            state::write(&dir, &saved)
        }).await?;
        lock(&self.live).state_error = None;
        self.devices.set_identity(Some(linked.identity()?));
        self.start(&linked).await
    }

    /// Primeiro uso de um site: o proxy entra na sessão viva do túnel e o Caddy, que só lê a configuração ao subir,
    /// volta uma vez. Gravado antes da troca, nada repete isso. Cancelada no meio deixaria o Connect parado: quem chama
    /// usa tarefa própria. Devolve a ligação e se esta foi a primeira publicação do site.
    async fn publish(&self, port: &watch::Sender<bool>, closed: ConnectError, published: fn(&mut Linked) -> &mut bool) -> Result<(Linked, bool), ConnectError> {
        let _linking = self.linking.lock().await;
        if !*port.borrow() {
            return Err(closed);
        }
        let Some(mut linked) = self.read_linked().await? else {
            return Err(ConnectError::new(StatusCode::CONFLICT, "connect_not_linked", "esta máquina não está ligada ao Connect"));
        };
        if *published(&mut linked) {
            // Troca anterior que falhou com o Connect parado: o pedido do dono é o que religa.
            if !lock(&self.live).active {
                self.start(&linked).await?;
            }
            return Ok((linked, false));
        }
        *published(&mut linked) = true;
        let (dir, saved) = (self.dir.clone(), linked.clone());
        off_thread(move || state::write(&dir, &saved)).await?;
        {
            let run = self.run.lock().await;
            let active = lock(&self.live).active;
            if let Some(run) = run.as_ref().filter(|_| active) {
                run.publish(&linked)?;
                return Ok((linked, true));
            }
        }
        self.start(&linked).await?;
        Ok((linked, true))
    }

    pub async fn publish_guest(&self) -> Result<Linked, ConnectError> {
        let closed = ConnectError::new(StatusCode::CONFLICT, "connect_guest_port_closed", format!("a porta do convite ({GUEST_PORT}) não abriu neste servidor"));
        self.publish(&self.guest_port, closed, |linked| &mut linked.guest_published).await.map(|(linked, _)| linked)
    }

    /// Devolve o host da prévia e se quem chama ainda precisa esperar o site abrir de fora. Vale até a primeira
    /// resposta (`preview_answered`), não só na publicação: o segundo pedido não solta link de site que nunca abriu.
    pub async fn publish_preview(&self) -> Result<(String, bool), ConnectError> {
        let cause = lock(&self.live).preview_port_error.clone().map(|error| format!(": {error}")).unwrap_or_default();
        let closed = ConnectError::new(StatusCode::CONFLICT, "connect_preview_port_closed", format!("a porta da prévia ({PREVIEW_PORT}) não abriu neste servidor{cause}"));
        let (linked, first) = self.publish(&self.preview_port, closed, |linked| &mut linked.preview_published).await?;
        // Sem o túnel e o Caddy de pé o link sairia sem abrir para ninguém. Na primeira publicação quem espera é a conferência de fora.
        if !first && !self.until_enabled().await {
            let cause = self.status().error.map(|error| format!(": {error}")).unwrap_or_default();
            return Err(ConnectError::new(StatusCode::CONFLICT, "connect_not_running", format!("o Connect não está de pé nesta máquina{cause}")));
        }
        Ok((linked.preview_host, !self.preview_reached.load(Ordering::Relaxed)))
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

    /// Muda para `true` quando a conta passa a ser lida: Connect ligado depois da subida ou PC liberado na conta.
    pub fn account_read(&self) -> watch::Receiver<bool> {
        self.account_sync.read.subscribe()
    }

    pub fn preview_answered(&self) {
        self.preview_reached.store(true, Ordering::Relaxed);
    }

    /// Devolve o host `--hook` e se quem chama ainda precisa esperar o site abrir de fora.
    pub async fn publish_hook(&self) -> Result<(String, bool), ConnectError> {
        let cause = lock(&self.live).hook_port_error.clone().map(|error| format!(": {error}")).unwrap_or_default();
        let closed = ConnectError::new(StatusCode::CONFLICT, "connect_hook_port_closed", format!("a porta de webhooks ({WEBHOOK_PORT}) não abriu neste servidor{cause}"));
        let (linked, first) = self.publish(&self.hook_port, closed, |linked| &mut linked.hook_published).await?;
        let host = linked.resolved_hook_host().ok_or_else(Linked::invalid)?;
        if !first && !self.until_enabled().await {
            let cause = self.status().error.map(|error| format!(": {error}")).unwrap_or_default();
            return Err(ConnectError::new(StatusCode::CONFLICT, "connect_not_running", format!("o Connect não está de pé nesta máquina{cause}")));
        }
        Ok((host, !self.hook_reached.load(Ordering::Relaxed)))
    }

    pub fn hook_answered(&self) {
        self.hook_reached.store(true, Ordering::Relaxed);
    }

    /// Credencial de aparelho fica: ela vale também no Tailscale.
    pub async fn forget(&self) -> Result<(), ConnectError> {
        let _linking = self.linking.lock().await;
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
        frpc.and(caddy).and(removed)
    }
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

/// Devolve se a sessão está logada. Endereço recusado também é sessão logada: o Caddy pode subir.
fn apply_tunnel(live: &mut Live, state: TunnelState) -> bool {
    let failed = |code, msg: String| Some(ConnectError::new(StatusCode::BAD_GATEWAY, code, msg));
    let (logged, login_error, proxy_error) = match state {
        TunnelState::Connecting => (false, None, None),
        TunnelState::LoggedIn => (true, None, None),
        TunnelState::ProxyRefused { host, reason } => (true, None,
            failed("connect_tunnel_proxy_refused", format!("o serviço do Connect recusou o endereço {host}: {reason}"))),
        TunnelState::LoginRefused { reason } => (false,
            failed("connect_tunnel_login_refused", format!("o serviço do Connect recusou a entrada desta máquina: {reason}")), None),
        TunnelState::Down { cause } => (false, failed("connect_tunnel_down", format!("o túnel do Connect está fora: {cause}")), None),
    };
    live.tunnel = logged;
    live.login_error = login_error;
    live.proxy_error = proxy_error;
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
                Ended::Failed
            }
        };
        let (wait, exit) = {
            let mut live = lock(&live);
            let child = &mut live.caddy;
            child.running = false;
            let exit = match ended {
                Ended::Stopped => return,
                Ended::PortLost | Ended::SiteChanged => continue,
                Ended::Exited(code) => code,
                Ended::Failed => None,
            };
            let wait = spec.waits[child.restarts.min(spec.waits.len() - 1)];
            child.restarts += 1;
            child.last_exit = exit;
            (wait, exit)
        };
        tracing::warn!(code = "connect_child_down", child = spec.name, ?exit, wait, "filho do Connect caiu; volta depois da espera");
        tokio::select! {
            () = tokio::time::sleep(Duration::from_secs(wait)) => {}
            _ = stop.changed() => return,
        }
    }
}

async fn run_once(spec: &Spec, live: &Shared, bound: &mut watch::Receiver<bool>, sites: &mut Sites, stop: &mut watch::Receiver<bool>) -> Ended {
    // O antivírus pode apagar o programa entre uma subida e outra.
    if let Some(package) = &spec.package && !spec.program.exists() {
        tracing::warn!(code = "connect_program_missing", child = spec.name, "programa do Connect sumiu; baixando de novo");
        if let Err(error) = binaries::fetch(package, &spec.cwd).await {
            tracing::warn!(code = error.code, child = spec.name, "programa do Connect não voltou: {}", error.msg);
            lock(live).program_error = Some(error);
            return Ended::Failed;
        }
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
    for version in std::fs::read_dir(dir.join("bin")).into_iter().flatten().flatten() {
        let programs = std::fs::read_dir(version.path()).into_iter().flatten().flatten().map(|entry| entry.path());
        doomed.extend(programs.filter(|path| path.file_name().and_then(OsStr::to_str).is_some_and(|name| name.starts_with("frpc"))));
        versions.push(version.path());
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
    use tokio::sync::mpsc;
    use tokio::time::Instant;

    #[test]
    fn a_refused_address_keeps_the_session_logged_and_says_why() {
        let mut live = Live::default();
        let state = TunnelState::ProxyRefused { host: "pc1.acme.hangar.dev.br".into(), reason: "dominio recusado".into() };
        assert!(apply_tunnel(&mut live, state), "o Caddy sobe com a sessão logada");
        assert_eq!(live.proxy_error.as_ref().map(|error| error.code), Some("connect_tunnel_proxy_refused"));

        assert!(!apply_tunnel(&mut live, TunnelState::LoginRefused { reason: "conta vencida".into() }));
        assert_eq!(live.login_error.as_ref().map(|error| (error.code, error.msg.ends_with("conta vencida"))), Some(("connect_tunnel_login_refused", true)));
        assert!(live.proxy_error.is_none(), "sem sessão não há endereço recusado");

        assert!(!apply_tunnel(&mut live, TunnelState::Down { cause: "rede".into() }));
        assert_eq!(live.login_error.as_ref().map(|error| error.code), Some("connect_tunnel_down"));
        assert!(apply_tunnel(&mut live, TunnelState::LoggedIn));
        assert!(live.tunnel && live.login_error.is_none() && live.proxy_error.is_none());
    }

    #[test]
    fn old_frpc_files_leave_and_the_caddy_stays() {
        let dir = &std::env::temp_dir().join(format!("hangar-connect-old-frpc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(dir);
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn antivirus_refusal_is_a_blocked_program() {
        for code in [5, 225, 226] {
            assert!(program_blocked(&io::Error::from_raw_os_error(code)), "{code}");
        }
        assert!(!program_blocked(&io::Error::from_raw_os_error(2)));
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
}
