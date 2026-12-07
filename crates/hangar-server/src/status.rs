//! Tela Status: `GET /api/status` (retrato) e `GET /api/status/events` (evento `status`), só do dono.
//! As leituras e a lista de atenção são do crate `hangar-status`; aqui ficam as rotas, o hub e a coleta
//! das fontes que só o servidor tem (lista, registro, peers, presença, atualização).
//!
//! O hub segue o `ListHub`: um produtor por servidor, ligado enquanto há assinante (a tela ou o ícone de saúde) e por
//! `STOP_GRACE` depois do último, para quem volta logo manter as séries. Com `?light=1`
//! (quem não mostra a tela) o retrato sai sem as séries longas das faixas e das partes. Servidor e
//! máquina a cada 5 s, processos e sessões a cada 15 s, peers e atualização a cada 30 s; diário e
//! pastas pelos caches do crate. O amostrador do processo roda sempre (`spawn_sampler`). Bloco que
//! falha sai ausente e vai ao diário uma vez por episódio (`rust.status_bloco_falhou`), nunca à tela.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::convert::Infallible;
use std::future::Future;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use bytes::Bytes;
use chrono::{DateTime, SecondsFormat, Utc};
use futures_util::future::BoxFuture;
use hangar_api::session::SessionRow;
use hangar_api::status::{
    BandPoint, ConnectState, ExitsBlock, HostBlock, LeftoversBlock, Machine, MachineState, NamedUse, OutsideBlock, Part, PcBlock,
    ServerBlock, SessionsBlock, SlowBlock, StatusSnapshot, UpdateBlock, UpdateResult,
};
use hangar_status::history::{BAND_POINTS, Ring, SESSION_POINTS, Series};
use hangar_status::leftovers::MuxSession;
use hangar_status::process::ProcessSampler;
use hangar_status::sessions::{Children, ProcessGroup, QueueWait, Root};
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc, watch};

use crate::routes::{AppState, cors};
use crate::tail::{comment_frame, ping_frame, sse_frame};

/// Servidor e máquina; a base das outras cadências.
const FAST: Duration = Duration::from_secs(5);
/// Rodadas de `FAST` entre duas leituras de processos e sessões (15 s) e de peers e atualização (30 s).
const MEDIUM_EVERY: u64 = 3;
const SLOW_EVERY: u64 = 6;
const PING_EVERY: Duration = Duration::from_secs(10);
const COMMENT_EVERY: Duration = Duration::from_secs(15);
/// Envio preso por 30 s fecha a conexão, como na lista.
const SEND_TIMEOUT: Duration = Duration::from_secs(30);
/// Sem assinante, o produtor espera isto antes de parar: a troca leve↔completo e o `GET` seguido do SSE soltam
/// e reassinam em seguida, e parar ali zeraria as séries.
const STOP_GRACE: Duration = Duration::from_secs(30);
/// Quanto o `GET` espera o primeiro retrato quando o produtor estava parado (peers levam até 3 s).
const FIRST_WAIT: Duration = Duration::from_secs(20);
const PEER_TIMEOUT: Duration = Duration::from_secs(3);
/// Diário e discos: um ponto de montagem de rede travado prende o `statvfs` e a leitura da pasta.
const DIARY_TIMEOUT: Duration = Duration::from_secs(10);
/// Teto do corpo da saúde de um peer.
const PEER_HEALTH_MAX: usize = 64 * 1024;
/// O Funnel espera o mesmo que um peer; vencido, o campo fica ausente.
const FUNNEL_TIMEOUT: Duration = Duration::from_secs(3);
/// Panes que a descoberta da lista acabou de ler servem; mais velhos, lê de novo.
const PANES_MAX_AGE: Duration = Duration::from_secs(5);
const OWNER_ONLY: (&str, &str) = ("status_owner_only", "só o dono vê o status do servidor");

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(std::sync::PoisonError::into_inner) }

fn stamp(ts: DateTime<Utc>) -> String { ts.to_rfc3339_opts(SecondsFormat::Secs, true) }

/// Leitura de um bloco: `Ok(None)` = sem fonte (bloco ausente, sem aviso); `Err` = a leitura falhou.
pub(crate) type Block<T> = Result<Option<T>, &'static str>;

/// Quais cadências vencem nesta rodada; servidor e máquina entram em todas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Due { pub medium: bool, pub slow: bool }

/// Uma rodada de coleta. Bloco `None` não foi lido agora: fica o último valor.
#[derive(Default)]
pub(crate) struct Reading {
    /// A `package_version` deste servidor, para a lista de atenção.
    pub package_version: Option<String>,
    pub server: Option<Block<ServerBlock>>,
    pub exits: Option<Block<ExitsBlock>>,
    pub update: Option<Block<UpdateBlock>>,
    pub machines: Option<Block<Vec<Machine>>>,
    pub sessions: Option<Block<SessionsBlock>>,
    pub slow: Option<Block<SlowBlock>>,
    pub host: Option<Block<HostBlock>>,
    pub outside: Option<Block<OutsideBlock>>,
    pub leftovers: Option<Block<LeftoversBlock>>,
    /// Programas de fora do Hangar que mais gastam, da mesma leitura de processos das sessões.
    pub rest_top: Vec<NamedUse>,
    /// O que o Hangar abriu fora das sessões, da mesma leitura.
    pub helpers: Option<Part>,
    /// CPU da máquina na mesma janela da leitura de processos: as faixas somam sobre ela, não sobre a do `host`.
    pub machine_cpu: Option<f64>,
}

/// Quem lê as fontes; o teste troca por um roteiro.
pub(crate) trait Collect: Send + Sync + 'static {
    fn collect(&self, due: Due) -> BoxFuture<'_, Reading>;
}

/// Aviso de bloco que entrou em falha: (bloco, código).
pub(crate) type Report = Arc<dyn Fn(&'static str, &'static str) + Send + Sync>;

#[derive(Default)]
struct Refs { subscribers: u32, running: bool }

/// O retrato publicado, em JSON pronto: inteiro e leve (sem `pc.cpu_history` nem a série de cada parte).
#[derive(Clone)]
pub(crate) struct Frames { full: Arc<str>, light: Arc<str> }

impl Frames {
    /// `full` é o `snapshot` já serializado.
    fn of(full: String, snapshot: &StatusSnapshot) -> serde_json::Result<Self> {
        let Some(pc) = &snapshot.pc else { let full: Arc<str> = full.into(); return Ok(Self { light: full.clone(), full }) };
        let mut light = snapshot.clone();
        light.pc = Some(PcBlock { cpu_history: Vec::new(),
            hangar_parts: pc.hangar_parts.iter().map(|part| Part { cpu_series: Vec::new(), ..part.clone() }).collect(), ..pc.clone() });
        Ok(Self { full: full.into(), light: serde_json::to_string(&light)?.into() })
    }

    fn pick(&self, light: bool) -> Arc<str> { if light { self.light.clone() } else { self.full.clone() } }
}

/// O produtor único e o último retrato publicado.
pub(crate) struct Hub {
    tx: watch::Sender<Option<Frames>>,
    refs: Mutex<Refs>,
    /// Acorda o produtor quando a última tela fecha, sem esperar a cadência.
    idle: Notify,
    /// Acorda o produtor parado no prazo de graça quando alguém volta a assinar.
    back: Notify,
    /// Blocos em falha agora: um aviso por episódio, não por rodada.
    failing: Mutex<HashSet<&'static str>>,
    reported: AtomicU64,
}

impl Default for Hub {
    fn default() -> Self {
        Self { tx: watch::channel(None).0, refs: Mutex::default(), idle: Notify::new(), back: Notify::new(), failing: Mutex::default(), reported: AtomicU64::new(0) }
    }
}

/// Uma tela aberta (ou um `GET` esperando o retrato); solta a contagem ao cair. `light`: recebe a versão leve.
pub(crate) struct Subscription { hub: Arc<Hub>, rx: watch::Receiver<Option<Frames>>, light: bool }

impl Drop for Subscription {
    fn drop(&mut self) {
        let mut refs = lock(&self.hub.refs);
        refs.subscribers = refs.subscribers.saturating_sub(1);
        if refs.subscribers == 0 { self.hub.idle.notify_one(); }
    }
}

impl Subscription {
    /// O retrato atual, ou o primeiro que o produtor publicar.
    async fn first(&mut self) -> Option<Arc<str>> {
        let light = self.light;
        self.rx.wait_for(Option::is_some).await.ok().and_then(|current| current.as_ref().map(|frames| frames.pick(light)))
    }

    fn current(&mut self) -> Option<Arc<str>> { self.rx.borrow_and_update().as_ref().map(|frames| frames.pick(self.light)) }
}

impl Hub {
    pub(crate) fn subscribe(self: &Arc<Self>, make: impl FnOnce() -> Arc<dyn Collect>, report: Report, light: bool) -> Subscription {
        let start = {
            let mut refs = lock(&self.refs);
            refs.subscribers += 1;
            !std::mem::replace(&mut refs.running, true)
        };
        if start { tokio::spawn(supervise(self.clone(), make(), report)); } else { self.back.notify_one(); }
        Subscription { hub: self.clone(), rx: self.tx.subscribe(), light }
    }

    #[cfg(test)]
    fn running(&self) -> bool { lock(&self.refs).running }

    /// Leitura que veio troca o bloco; falha o tira e abre um episódio, que fecha na próxima boa.
    fn settle<T>(&self, slot: &mut Option<T>, read: Option<Block<T>>, block: &'static str, report: &Report) {
        match read {
            None => {}
            Some(Ok(value)) => {
                *slot = value;
                lock(&self.failing).remove(block);
            }
            Some(Err(code)) => {
                *slot = None;
                if lock(&self.failing).insert(block) {
                    self.reported.fetch_add(1, Ordering::Relaxed);
                    tracing::warn!(block, code, "tela Status: bloco sem leitura");
                    report(block, code);
                }
            }
        }
    }
}

/// Os blocos da última leitura de cada um, guardados no próprio retrato: publicar não copia nada. As
/// séries vivem e morrem com o produtor (só memória, sem amostrador sempre ligado).
struct Parts {
    package_version: Option<String>,
    snapshot: StatusSnapshot,
    rest_top: Vec<NamedUse>,
    helpers: Option<Part>,
    machine_cpu: Option<f64>,
    /// Rodadas publicadas, a rodada da última leitura de processos e a rodada em que a memória passou do aviso.
    rounds: u64,
    processes_round: u64,
    memory_high_since: Option<u64>,
    /// A rodada leu sessões: as séries ganham um ponto no próximo retrato.
    sessions_fresh: bool,
    session_series: Series,
    part_series: Series,
    bands: Ring<BandPoint>,
}

impl Default for Parts {
    fn default() -> Self {
        Self { package_version: None, snapshot: StatusSnapshot::default(), rest_top: Vec::new(), helpers: None, machine_cpu: None,
            rounds: 0, processes_round: 0, memory_high_since: None, sessions_fresh: false,
            session_series: Series::new(SESSION_POINTS), part_series: Series::new(BAND_POINTS), bands: Ring::new(BAND_POINTS) }
    }
}

impl Parts {
    fn absorb(&mut self, hub: &Hub, reading: Reading, report: &Report) {
        self.package_version = reading.package_version;
        let sessions_read = matches!(reading.sessions, Some(Ok(Some(_))));
        if reading.sessions.is_some() { self.sessions_fresh = sessions_read; }
        // Vêm da mesma leitura de processos: leitura que falhou não apaga os da última boa.
        if sessions_read {
            self.rest_top = reading.rest_top;
            self.helpers = reading.helpers;
            self.processes_round = self.rounds;
        }
        // A CPU da máquina vem mesmo com a lista fora; rodada sem ela não apaga a última.
        if reading.machine_cpu.is_some() { self.machine_cpu = reading.machine_cpu; }
        let s = &mut self.snapshot;
        hub.settle(&mut s.server, reading.server, "server", report);
        hub.settle(&mut s.exits, reading.exits, "exits", report);
        hub.settle(&mut s.update, reading.update, "update", report);
        hub.settle(&mut s.machines, reading.machines, "machines", report);
        hub.settle(&mut s.sessions, reading.sessions, "sessions", report);
        hub.settle(&mut s.slow, reading.slow, "slow", report);
        hub.settle(&mut s.host, reading.host, "host", report);
        hub.settle(&mut s.outside, reading.outside, "outside", report);
        hub.settle(&mut s.leftovers, reading.leftovers, "leftovers", report);
        if let Some(host) = &mut s.host { host.cpu_pct = host.cpu_pct.map(round1); }
        for item in s.sessions.iter_mut().flat_map(|s| s.items.iter_mut().flatten()) { item.cpu_pct = item.cpu_pct.map(round1); }
    }

    /// O retrato com a hora e os pontos de atenção desta rodada.
    fn snapshot(&mut self, now: DateTime<Utc>) -> &StatusSnapshot {
        self.snapshot.generated_at = stamp(now);
        self.snapshot.pc = self.pc(now);
        // O maior programa só entra no aviso de memória lido com ela já alta: lido antes, pode ser um que já fechou.
        let high = self.snapshot.host.as_ref().is_some_and(|host| hangar_status::attention::memory_pct(host) >= hangar_status::attention::MEM_WARN_PCT);
        self.memory_high_since = high.then(|| self.memory_high_since.unwrap_or(self.rounds));
        let before = self.memory_high_since.is_some_and(|since| self.processes_round < since);
        let held = if before { self.snapshot.pc.as_mut().map(|pc| std::mem::take(&mut pc.rest_top)) } else { None };
        self.snapshot.attention = Vec::new();
        self.snapshot.attention = hangar_status::attention::attention(&self.snapshot, self.package_version.as_deref());
        if let (Some(top), Some(pc)) = (held, self.snapshot.pc.as_mut()) { pc.rest_top = top; }
        self.rounds += 1;
        &self.snapshot
    }
}

impl Parts {
    /// As faixas do retrato atual, com as séries; ausente sem máquina ou sem sessões. As séries das
    /// sessões andam mesmo sem a máquina.
    fn pc(&mut self, now: DateTime<Utc>) -> Option<PcBlock> {
        let fresh = std::mem::take(&mut self.sessions_fresh);
        let s = &mut self.snapshot;
        let sessions = s.sessions.as_mut()?;
        if fresh && let Some(items) = &sessions.items {
            self.session_series.round(items.iter().map(|i| (i.name.as_str(), i.cpu_pct)));
        }
        for item in sessions.items.iter_mut().flatten() { item.cpu_series = self.session_series.get(&item.name); }
        // O `host` é lido a cada 5 s; os processos, a cada 15 s: o resto desconta sobre a CPU da mesma janela deles.
        // Antes da primeira leitura de processos, a do `host`.
        let host = s.host.clone()?;
        let host = HostBlock { cpu_pct: self.machine_cpu.or(host.cpu_pct), ..host };
        let app = s.machines.iter().flatten().find(|m| m.this_machine).and_then(|m| m.app.as_ref());
        let mut pc = hangar_status::pc::bands(&host, s.server.as_ref(), app, self.helpers.as_ref(), &sessions.by_provider, &sessions.by_process);
        for share in [&mut pc.hangar, &mut pc.agents, &mut pc.rest] { share.cpu_pct = share.cpu_pct.map(round1); }
        for part in &mut pc.hangar_parts { part.cpu_pct = part.cpu_pct.map(round1); }
        if fresh {
            if let (Some(hangar), Some(agents), Some(rest)) = (pc.hangar.cpu_pct, pc.agents.cpu_pct, pc.rest.cpu_pct) {
                self.bands.push(BandPoint { ts: stamp(now), hangar, agents, rest });
            }
            self.part_series.round(pc.hangar_parts.iter().map(|p| (p.key.as_str(), p.cpu_pct)));
        }
        for part in &mut pc.hangar_parts { part.cpu_series = self.part_series.get(&part.key); }
        pc.rest_top = self.rest_top.clone();
        pc.cpu_history = self.bands.to_vec();
        Some(pc)
    }
}

/// Uma casa decimal: o retrato vai a cada 5 s para cada tela, e a segunda casa não se vê.
fn round1(value: f64) -> f64 { (value * 10.0).round() / 10.0 }

/// Pânico na coleta não deixa a tela aberta sem retrato: o produtor recomeça.
async fn supervise(hub: Arc<Hub>, collect: Arc<dyn Collect>, report: Report) {
    loop {
        match tokio::spawn(produce(hub.clone(), collect.clone(), report.clone())).await {
            Err(error) if error.is_panic() => {
                report("hub", "status_producer_panic");
                tokio::time::sleep(FAST).await;
            }
            _ => return,
        }
    }
}

/// Sem assinante, espera `STOP_GRACE` por um que volte, sem coletar; `false` = parou. Decidir parar e marcar
/// `running` sob a mesma trava: quem assina nesse instante religa outro produtor ou acorda este. As partes ficam,
/// mas o retrato publicado sai: quem assina na graça espera a coleta nova, não recebe o de quando a tela fechou.
async fn keep_running(hub: &Hub) -> bool {
    let deadline = tokio::time::Instant::now() + STOP_GRACE;
    loop {
        {
            let mut refs = lock(&hub.refs);
            if refs.subscribers > 0 { return true; }
            hub.tx.send_replace(None);
            if tokio::time::Instant::now() >= deadline {
                refs.running = false;
                return false;
            }
        }
        tokio::select! {
            () = hub.back.notified() => {}
            () = tokio::time::sleep_until(deadline) => {}
        }
    }
}

/// O laço único. Para `STOP_GRACE` depois da última tela fechar; quem abrir depois religa.
async fn produce(hub: Arc<Hub>, collect: Arc<dyn Collect>, report: Report) {
    let mut parts = Parts::default();
    let mut round: u64 = 0;
    loop {
        if !keep_running(&hub).await { return; }
        let due = Due { medium: round % MEDIUM_EVERY == 0, slow: round % SLOW_EVERY == 0 };
        let reading = collect.collect(due).await;
        parts.absorb(&hub, reading, &report);
        match serde_json::to_string(parts.snapshot(Utc::now())) {
            Ok(json) => match Frames::of(json, &parts.snapshot) {
                Ok(frames) => { hub.tx.send_replace(Some(frames)); }
                Err(_) => report("snapshot", "status_unserializable"),
            },
            Err(_) => report("snapshot", "status_unserializable"),
        }
        round = round.wrapping_add(1);
        tokio::select! {
            () = tokio::time::sleep(FAST) => {}
            () = hub.idle.notified() => {}
        }
    }
}

pub(crate) type Maker = Arc<dyn Fn(Arc<AppState>) -> Arc<dyn Collect> + Send + Sync>;

/// O que a tela Status guarda no servidor: o hub, o amostrador sempre ligado e os caches das leituras.
pub struct Status {
    hub: Arc<Hub>,
    sampler: Arc<Mutex<ProcessSampler>>,
    dirs: hangar_status::dirs::DirSizes,
    diary: hangar_status::diary::DiaryReader,
    /// Desde quando cada peer não responde; sai quando ele volta.
    down_since: Mutex<HashMap<String, DateTime<Utc>>>,
    /// O que o diário deixou de fora na última conta, para avisar só quando muda.
    diary_skipped: Mutex<hangar_status::diary::Skipped>,
    /// Leitura do diário e da máquina ainda no pool bloqueante. Mora aqui, não no produtor: reabrir a tela cria
    /// outro produtor, e a tarefa presa da abertura anterior não pode ganhar uma irmã.
    diary_busy: Arc<AtomicBool>,
    make: Maker,
}

impl Default for Status {
    fn default() -> Self { Self::with_collector(Arc::new(|st| Arc::new(Live::new(st)) as Arc<dyn Collect>)) }
}

impl Status {
    pub(crate) fn with_collector(make: Maker) -> Self {
        Self {
            hub: Arc::default(), sampler: Arc::new(Mutex::new(ProcessSampler::new())),
            dirs: hangar_status::dirs::DirSizes::new(), diary: hangar_status::diary::DiaryReader::machine(),
            down_since: Mutex::default(), diary_skipped: Mutex::default(), diary_busy: Arc::default(), make,
        }
    }

    fn subscribe(&self, st: &Arc<AppState>, light: bool) -> Subscription {
        let diag = st.diag.clone();
        let report: Report = Arc::new(move |block, code| {
            diag.report_episode("rust.status_bloco_falhou", block, code, "bloco da tela Status sem leitura", json!({}), true);
        });
        let (make, st) = (self.make.clone(), st.clone());
        self.hub.subscribe(move || make(st), report, light)
    }
}

/// `?light=1`: o cliente não está com a tela de Status aberta.
fn wants_light(req: &Request) -> bool {
    req.uri().query().is_some_and(|query| query.split('&').any(|pair| matches!(pair, "light=1" | "light=true")))
}

/// O amostrador do processo, ligado desde a subida: uma leitura agora e uma por minuto.
pub fn spawn_sampler(st: &AppState) -> tokio::task::JoinHandle<()> {
    let sampler = st.status.sampler.clone();
    tokio::spawn(async move {
        let mut every = tokio::time::interval(hangar_status::process::TICK);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            every.tick().await;
            let sampler = sampler.clone();
            if tokio::task::spawn_blocking(move || lock(&sampler).tick()).await.ok() != Some(true) {
                tracing::debug!(code = "status_sample_missed", "leitura do processo do servidor não veio");
            }
        }
    })
}

// ---------------------------------------------------------------------------------------------
// Rotas

fn refused() -> Response { crate::session_write::detail(StatusCode::FORBIDDEN, OWNER_ONLY.0, OWNER_ONLY.1, json!({})) }

/// Só o dono. Convidado (convite, par ou login) leva 403 sem contar falha de senha; token errado, a
/// recusa contada. O pedido é lido antes da espera: `&Request` atravessando um `await` tira o `Send`.
fn admit(st: &AppState, peer: SocketAddr, req: &Request) -> impl Future<Output = Result<(), Response>> + Send + use<> {
    let guest = req.extensions().get::<crate::login_guests::gate::Login>().is_some()
        || matches!(crate::share::caller::caller(req), Some(crate::share::caller::Caller::Guest(_)));
    let owner = st.edge().owner_only(peer, req, OWNER_ONLY);
    async move {
        if guest { return Err(refused()); }
        owner.await
    }
}

/// `GET /api/status`: o retrato atual; com a tela fechada, liga o produtor até o primeiro.
pub async fn snapshot(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    let light = wants_light(&req);
    let mut response = match admit(&st, peer, &req).await {
        Err(response) => response,
        Ok(()) => {
            let mut subscription = st.status.subscribe(&st, light);
            match tokio::time::timeout(FIRST_WAIT, subscription.first()).await {
                Ok(Some(json)) => {
                    let mut response = Response::new(Body::from(json.to_string()));
                    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
                    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                    response
                }
                _ => crate::session_write::detail(StatusCode::SERVICE_UNAVAILABLE, "status_unavailable",
                    "o retrato do status não ficou pronto", json!({})),
            }
        }
    };
    cors(&headers, response.headers_mut());
    response
}

/// `GET /api/status/events`: `status` a cada retrato novo, `ping` a cada 10 s.
pub async fn events(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    let light = wants_light(&req);
    if let Err(mut response) = admit(&st, peer, &req).await {
        cors(&headers, response.headers_mut());
        return response;
    }
    let (tx, rx) = mpsc::channel::<Bytes>(16);
    tokio::spawn(client_loop(st.status.subscribe(&st, light), tx));
    let stream = futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|b| (Ok::<Bytes, Infallible>(b), rx)) });
    let mut response = Response::new(Body::from_stream(stream));
    let h = response.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/event-stream; charset=utf-8"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(header::CONNECTION, HeaderValue::from_static("keep-alive"));
    h.insert("x-accel-buffering", HeaderValue::from_static("no"));
    cors(&headers, h);
    response
}

async fn push(out: &mpsc::Sender<Bytes>, frame: Bytes) -> bool {
    matches!(tokio::time::timeout(SEND_TIMEOUT, out.send(frame)).await, Ok(Ok(())))
}

async fn client_loop(mut subscription: Subscription, out: mpsc::Sender<Bytes>) {
    // O ping sai antes do retrato: a primeira rodada pode esperar os peers.
    if !push(&out, ping_frame()).await { return; }
    let start = tokio::time::Instant::now();
    let mut ping = tokio::time::interval_at(start + PING_EVERY, PING_EVERY);
    let mut comment = tokio::time::interval_at(start + COMMENT_EVERY, COMMENT_EVERY);
    // O retrato só sai ao assinar e a cada mudança: o ping volta ao topo do laço e não reenvia o mesmo.
    let mut fresh = true;
    loop {
        if std::mem::take(&mut fresh) {
            let current = subscription.current();
            if let Some(json) = current && !push(&out, sse_frame("status", &json, None)).await { return; }
        }
        tokio::select! {
            () = out.closed() => return,
            _ = ping.tick() => if !push(&out, ping_frame()).await { return },
            _ = comment.tick() => if !push(&out, comment_frame()).await { return },
            changed = subscription.rx.changed() => { if changed.is_err() { return } fresh = true; }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Coleta do servidor de verdade

/// As fontes do servidor, por vida do produtor: a assinatura interna da lista e o `System` dos
/// processos ficam enquanto a tela está aberta.
struct Live {
    st: Arc<AppState>,
    /// Mantém a lista do dono produzindo; as linhas saem dela sem recalcular.
    list: crate::list::hub::InternalSubscription,
    /// O mesmo `System` entre rodadas: a CPU de cada processo é a diferença desde a anterior.
    procs: Arc<Mutex<Option<sysinfo::System>>>,
    /// O Funnel só é relido na cadência lenta (é um processo do `tailscale`).
    funnel: Mutex<Option<bool>>,
    /// Restos do multiplexador vistos na rodada anterior, por nome e hora de criação; `None` antes da
    /// primeira ou com ele fora.
    tmux_seen: Mutex<Option<HashSet<(String, String)>>>,
    /// Sessões do multiplexador já confirmadas do Hangar, por nome e hora de criação: o
    /// `CP_PROVIDER` delas não muda, e reler custa um processo por sessão a cada rodada.
    tmux_hangar: Mutex<HashSet<(String, String)>>,
    /// Memória e discos relidos no mesmo leitor a cada rodada.
    host: Arc<Mutex<hangar_status::host::HostReader>>,
    /// Últimos peers lidos: sem a configuração eles ficam no bloco como desconhecidos, nunca como "sem peers".
    peers_seen: Mutex<Option<Vec<PeerEntry>>>,
    /// Configuração dos peers sem leitura agora: um aviso ao diário por episódio.
    peers_failing: AtomicBool,
    /// Algum spec de sessão ilegível na última rodada: um aviso ao diário por episódio.
    specs_failing: AtomicBool,
}

impl Live {
    fn new(st: Arc<AppState>) -> Self {
        let list = st.hub.subscribe_internal(&st.list, &st.devices, &st.diag);
        Self { st, list, procs: Arc::default(), funnel: Mutex::new(None), tmux_seen: Mutex::new(None), tmux_hangar: Mutex::default(),
            host: Arc::default(), peers_seen: Mutex::default(), peers_failing: AtomicBool::new(false),
            specs_failing: AtomicBool::new(false) }
    }

    fn server(&self) -> Block<ServerBlock> {
        let (version, commit) = match crate::update::running_package() {
            Some(package) => (package.version.clone(), Some(package.commit.clone()).filter(|c| !c.is_empty())),
            None => (env!("CARGO_PKG_VERSION").to_owned(), None),
        };
        Ok(lock(&self.st.status.sampler).block(version, commit))
    }

    /// Diário (saídas e lentidão) e máquina, numa ida só ao pool bloqueante. `None`: a leitura de uma
    /// rodada anterior ainda está presa, e os três blocos ficam como estavam.
    async fn diary_and_host(&self, now: DateTime<Utc>) -> Option<(Block<ExitsBlock>, Block<SlowBlock>, Block<HostBlock>)> {
        let (st, host_reader) = (self.st.clone(), self.host.clone());
        let read = bounded_blocking(&self.st.status.diary_busy, DIARY_TIMEOUT, move || {
            let status = &st.status;
            let diary = diary_readable(hangar_core::diag::diary_dir().as_deref(), hangar_core::paths::log_base().as_deref());
            let (exits, slow) = match diary {
                Err(code) => (Err(code), Err(code)),
                Ok(()) => {
                    let (exits, slow) = status.diary.blocks(now).unzip();
                    (Ok(exits), Ok(slow))
                }
            };
            let skipped = status.diary.skipped();
            let sizes = status.dirs.current();
            // Sem casa ou sem disco que a contenha a máquina não foi lida: é falha, não "sem fonte".
            let host = lock(&host_reader).read(sizes.hangar, sizes.build_cache).map(Some).ok_or("status_host_unread");
            (exits, slow, skipped, host)
        }).await?;
        let (exits, slow, skipped, host) = match read {
            Ok(read) => read,
            Err(code) => return Some((Err(code), Err(code), Err(code))),
        };
        let changed = {
            let mut last = lock(&self.st.status.diary_skipped);
            std::mem::replace(&mut *last, skipped) != skipped
        };
        if changed && (skipped.lines > 0 || skipped.files > 0) {
            self.st.diag.report_with("rust.status_diario_ignorado", "", "status_diary_skipped",
                "linhas ou arquivos do diário fora das contas da tela Status", json!({"lines": skipped.lines, "files": skipped.files}));
        }
        Some((exits, slow, host))
    }

    async fn outside(&self, slow: bool) -> OutsideBlock {
        if slow {
            let funnel = match &self.st.share {
                // Sem convites não há Funnel do Hangar nesta máquina.
                None => None,
                // Prazo próprio: o `tailscale` travado segura o retrato inteiro, que espera este `join!`.
                Some(_) => match tokio::time::timeout(FUNNEL_TIMEOUT, crate::share::tunnel::funnel_on(&crate::share::tunnel::Real)).await
                    .unwrap_or_else(|_| Err("status_funnel_timeout".to_owned())) {
                    Ok(on) => Some(on),
                    Err(fix) => {
                        if !crate::share::tunnel::confirmed_absent(&fix) {
                            tracing::debug!(code = "status_funnel_unread", "tela Status: Funnel sem resposta do tailscale");
                        }
                        None
                    }
                },
            };
            *lock(&self.funnel) = funnel;
        }
        // `running` do supervisor é a supervisão ligada pela pessoa; `enabled`, os dois filhos de pé. Erro com a
        // supervisão parada só conta com a máquina ligada ao Connect (a porta 8768 ocupada sem ligação não atrapalha
        // ninguém); `connect.json` ilegível conta como ligado, e a leitura renova o erro dele.
        let supervisor = &self.st.connect_supervisor;
        let mut connect = supervisor.status();
        if connect.error.is_some() && !connect.running {
            let linked = !matches!(supervisor.read_linked().await, Ok(None));
            connect = supervisor.status();
            if !linked { connect.error = None; }
        }
        let keyring_locked = match self.st.list.keyring.current() {
            crate::keyring::KeyringState::Locked => Some(true),
            crate::keyring::KeyringState::Unlocked => Some(false),
            crate::keyring::KeyringState::Absent => None,
        };
        OutsideBlock { connect: Some(ConnectState { enabled: connect.running, running: connect.enabled, error: connect.error }),
            funnel: *lock(&self.funnel), keyring_locked }
    }

    async fn update(&self) -> Block<UpdateBlock> {
        let Some(body) = crate::update::http::status_body(&self.st, false).await else { return Ok(None) };
        // Sem saber a versão nova (índice fora, checkout ilegível, corpo incompleto) o bloco sai: um aviso
        // ao diário por episódio, não um por rodada.
        update_block(&body, crate::update::periodic::last_check()).map(Some).ok_or("status_update_unknown")
    }

    /// Linhas do dono: as da assinatura interna; antes da primeira produção dela, o retrato da lista.
    async fn rows(&self) -> Option<Arc<Vec<SessionRow>>> {
        if let Some(rows) = self.list.rows() { return Some(rows); }
        self.st.list.snapshot().await.ok().filter(|produced| !produced.facts.unknown).map(|produced| produced.rows)
    }

    /// Sessões, restos e, da mesma leitura de processos, os programas de fora, os auxiliares e a CPU da máquina.
    async fn sessions_and_leftovers(&self, now: DateTime<Utc>) -> (Block<SessionsBlock>, Block<LeftoversBlock>, Vec<NamedUse>, Option<Part>, Option<f64>) {
        const NO_LIST: &str = "status_list_unavailable";
        let Some(rows) = self.rows().await else { return (Err(NO_LIST), Err(NO_LIST), Vec::new(), None, None) };
        let env = self.st.list.env().clone();
        let panes = match env.mux.shared(PANES_MAX_AGE) {
            Some(panes) => Some(panes),
            None => match env.mux.list_panes().await {
                Ok(panes) => Some(Arc::new(panes)),
                Err(error) => {
                    tracing::warn!(code = error.code, "tela Status: panes do multiplexador sem leitura");
                    None
                }
            },
        };
        let terminal: Vec<&SessionRow> = rows.iter().filter(|row| !row.headless).collect();
        let pids = if terminal.is_empty() { Ok(HashMap::new()) } else {
            self.st.list.discovered_agent_pids().await.map_err(|error| {
                tracing::warn!(code = error.code, "tela Status: agentes das sessões sem leitura");
            })
        };
        let agents: Vec<_> = terminal.into_iter().map(|row| (row.name.clone(), row.provider.clone(),
            pids.as_ref().map(|pids| pids.get(&row.name).copied()).map_err(|_| ()))).collect();
        let roots = terminal_roots(panes.as_deref().map(Vec::as_slice), &agents);
        let queue_files = match self.st.state.runtime.get() {
            Some(registry) => registry.queue_files().await,
            None => BTreeMap::new(),
        };
        let working: HashSet<String> = rows.iter().filter(|row| row.state == "working").map(|row| row.name.clone()).collect();
        let hangar = env.dirs.as_ref().map_or_else(|| self.st.hangar_dir.clone(), |dirs| dirs.home.join(".hangar"));
        let home = env.dirs.as_ref().map(|dirs| dirs.home.clone());
        let (procs, rows_owned) = (self.procs.clone(), rows.clone());
        let pane_pids: Vec<u32> = panes.iter().flat_map(|panes| panes.iter()).filter_map(|pane| pane.pid).collect();
        let server_pid = lock(&self.st.status.sampler).pid();
        let counted = tokio::task::spawn_blocking(move || {
            let (created, specs_unreadable) = created_by_name(&hangar.join("session-specs"));
            let mut all: Vec<SessionRow> = rows_owned.iter().cloned().collect();
            if let Some(home) = &home {
                let live: Vec<&SessionRow> = rows_owned.iter().collect();
                all.extend(crate::session_open::fallen::rows(home, &live));
            }
            let (mut bound, mut headless) = (HashSet::new(), HashMap::new());
            sidecar_roots(&hangar, &mut headless, &mut bound);
            prewarm_canos(&hangar.join("prewarm"), &mut bound);
            let waits = queue_files.into_values().filter_map(|(name, path, created)| Some((name, queue_wait(&path, created)?))).collect();
            let queues = without_working_age(waits, &working);
            let mut guard = lock(&procs);
            let system = guard.get_or_insert_with(|| {
                // A CPU de um processo só vale na segunda leitura.
                let mut system = sysinfo::System::new();
                refresh(&mut system);
                std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
                system
            });
            refresh(system);
            let machine_cpu = (!system.cpus().is_empty()).then(|| f64::from(system.global_cpu_usage()));
            let children = children_of(system);
            let counted = roots.map(|mut roots| {
                // Depois dos panes: as raízes das sessões sem terminal e o app-server do Codex com terminal.
                for (name, list) in headless { roots.entry(name).or_default().extend(list); }
                let facts = hangar_status::sessions::Facts { rows: &all, created: &created, pids: &roots,
                    tmux_server: tmux_server(system, &pane_pids), children: &children, queues: &queues,
                    now: now.timestamp_millis() as f64 / 1000.0 };
                hangar_status::sessions::sessions_block(&facts, &*system)
            });
            // Sem as sessões contadas, tudo delas pareceria programa de fora.
            let (rest_top, helpers) = counted.as_ref().map(|(_, seen)| {
                let procs: Vec<_> = system.processes().iter().filter(|(_, p)| p.thread_kind().is_none()).collect();
                // Só os do nosso usuário: o Hangar de outro usuário da máquina não é deste servidor.
                let own_user = system.process(sysinfo::Pid::from_u32(server_pid)).and_then(|p| p.user_id().cloned());
                let ours: Vec<(u32, String)> = procs.iter().filter(|(_, p)| own_user.is_some() && p.user_id() == own_user.as_ref())
                    .map(|(pid, p)| (pid.as_u32(), p.name().to_string_lossy().into_owned())).collect();
                let parent = |pid: u32| system.process(sysinfo::Pid::from_u32(pid)).and_then(sysinfo::Process::parent).map(sysinfo::Pid::as_u32);
                let roots = hangar_status::pc::helper_roots(server_pid, parent, ours.iter().map(|(pid, name)| (*pid, name.as_str())), &bound);
                let mut taken = seen.clone();
                let helpers = hangar_status::pc::helpers(&roots, &children, &mut taken, &*system);
                let named: Vec<(u32, String, u64)> = procs.iter().map(|(pid, p)| (pid.as_u32(), p.name().to_string_lossy().into_owned(), p.memory())).collect();
                (hangar_status::pc::rest_top(named.iter().map(|(pid, name, rss)| (*pid, name.as_str(), *rss)), &taken, server_pid), helpers)
            }).unwrap_or_default();
            let block = counted.map(|(block, _)| block);
            let canos = hangar_status::leftovers::canos_in(system, u64::try_from(now.timestamp()).unwrap_or(0));
            let listed: HashSet<String> = all.iter().map(|row| row.name.clone()).collect();
            (block, canos, bound, listed, rest_top, helpers, specs_unreadable, machine_cpu)
        }).await;
        let Ok((block, canos, bound, listed, rest_top, helpers, specs_unreadable, machine_cpu)) = counted else {
            return (Err("status_task_failed"), Err("status_task_failed"), Vec::new(), None, None);
        };
        // Spec ilegível só deixa a sessão sem "aberta há": um aviso ao diário por episódio.
        if !specs_unreadable {
            self.specs_failing.store(false, Ordering::Relaxed);
        } else if !self.specs_failing.swap(true, Ordering::Relaxed) {
            tracing::warn!(code = "status_spec_unreadable", "tela Status: spec de sessão ilegível");
            self.st.diag.report_episode("rust.status_spec_unreadable", "sessions", "status_spec_unreadable",
                "spec de sessão ilegível na tela Status", json!({}), true);
        }
        let tmux = self.tmux_orphans(&listed).await;
        let tmux = {
            let mut seen = lock(&self.tmux_seen);
            let confirmed = tmux.as_deref().and_then(|now| confirmed_orphans(seen.as_ref(), now));
            *seen = tmux.map(|now| now.into_iter().collect());
            confirmed
        };
        if canos.is_none() { tracing::warn!(code = "status_own_user_unread", "tela Status: canos sem o usuário deste processo"); }
        // Na subida, cano de sessão que ainda vai ser religada não é resto.
        let canos = canos.filter(|_| self.st.startup.is_ready()).map(|canos| hangar_status::leftovers::cano_orphans(&canos, &bound));
        (block.map(Some), Ok(hangar_status::leftovers::block(tmux, canos)), rest_top, helpers, machine_cpu)
    }

    /// Sessões do multiplexador abertas pelo Hangar sem linha na lista, com a hora em que nasceram.
    /// `CP_PROVIDER` só vale confirmado na própria sessão (o formato cai no ambiente global);
    /// multiplexador fora: `None`.
    async fn tmux_orphans(&self, listed: &HashSet<String>) -> Option<Vec<(String, String)>> {
        let env = self.st.list.env();
        let mut command = crate::terminal_input::child_command(&env.capture_program);
        command.args(["list-sessions", "-F", "#{session_name}\t#{@cp_hidden}\t#{@cp_shortcut_key}\t#{session_created}"])
            .stdin(std::process::Stdio::null()).kill_on_drop(true);
        let out = tokio::time::timeout(Duration::from_secs(5), command.output()).await.ok()?.ok()?;
        if !out.status.success() {
            return crate::list::mux::is_absence(&String::from_utf8_lossy(&out.stderr)).then(Vec::new);
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        let parsed: Vec<(&str, bool, bool, &str)> = stdout.lines().filter_map(|line| {
            let mut fields = line.split('\t');
            let name = fields.next().filter(|name| !name.is_empty())?;
            let hidden = fields.next().is_some_and(|v| !v.is_empty() && v != "0");
            let shortcut = fields.next().is_some_and(|v| !v.is_empty());
            // Hora de criação que não é número não identifica a sessão: fica vazia e nada é lembrado.
            let created = fields.next().filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit())).unwrap_or_default();
            Some((name, hidden, shortcut, created))
        }).collect();
        let memo = lock(&self.tmux_hangar).clone();
        // Só o "é do Hangar" fica na memória, pela sessão e a hora em que ela nasceu: `None` também
        // é falha de leitura, e sem a hora outra sessão com o mesmo nome herdaria a resposta.
        let known = |name: &str, created: &str| !created.is_empty() && memo.contains(&(name.to_owned(), created.to_owned()));
        let hangar = futures_util::future::join_all(parsed.iter().map(|&(name, hidden, shortcut, created)| async move {
            let candidate = !hidden && !shortcut && !listed.contains(name);
            candidate && (known(name, created) || env.mux.session_env(name, "CP_PROVIDER").await.is_some())
        })).await;
        *lock(&self.tmux_hangar) = parsed.iter().zip(&hangar).filter(|(session, hangar)| **hangar && !session.3.is_empty())
            .map(|(session, _)| (session.0.to_owned(), session.3.to_owned())).collect();
        let sessions: Vec<MuxSession> = parsed.iter().zip(hangar).map(|(&(name, hidden, shortcut, _), hangar)|
            MuxSession { name: name.to_owned(), hangar, hidden, shortcut }).collect();
        let orphans = hangar_status::leftovers::tmux_orphans(&sessions, listed);
        Some(orphans.into_iter().map(|name| {
            let created = parsed.iter().find(|session| session.0 == name).map_or("", |session| session.3).to_owned();
            (name, created)
        }).collect())
    }

    /// Esta máquina, os peers do `peers.json` e os apps nativos que reportam aqui.
    async fn machines(&self, ours: Option<&str>, now: DateTime<Utc>) -> Block<Vec<Machine>> {
        // Sem a configuração dos peers (ou com o `peers.json` ilegível, que se edita à mão), esta máquina e os apps que
        // reportam aqui continuam no bloco, e os peers da última leitura ficam como desconhecidos, sem sonda. Arquivo
        // ausente é lista vazia, não falha.
        let read = crate::machine_peers::Service::from_state(&self.st).map_err(|_| "status_peers_unavailable")
            .and_then(|service| service.store.read().map(|book| (service, book)).map_err(|_| "status_peers_unreadable"));
        let (service, peers) = match read {
            Ok((service, book)) => {
                let peers = peer_entries(&book);
                *lock(&self.peers_seen) = Some(peers.clone());
                self.peers_failing.store(false, Ordering::Relaxed);
                (Some(service), peers)
            }
            Err(code) => {
                if !self.peers_failing.swap(true, Ordering::Relaxed) {
                    tracing::warn!(code, "tela Status: configuração dos peers sem leitura");
                    self.st.diag.report_episode("rust.status_bloco_falhou", "machines", code, "bloco da tela Status sem leitura", json!({}), true);
                }
                // Sem nenhuma leitura boa ainda, "nenhum peer" seria mentira: o bloco sai ausente.
                let Some(seen) = lock(&self.peers_seen).clone() else { return Err(code) };
                (None, seen)
            }
        };
        let probes = futures_util::future::join_all(peers.iter().map(|peer| {
            let service = service.as_ref();
            async move { match service { Some(service) if peer.enabled => Some(probe(service, peer).await), _ => None } }
        })).await;
        let mut apps = crate::presence::apps(std::time::Instant::now());
        let mut take_app = |id: &str| apps.iter().position(|app| app.machine_id.as_deref() == Some(id)).map(|i| apps.remove(i).report);
        let this_id = Some(self.st.current_server_id()).filter(|id| !id.is_empty())
            .or_else(sysinfo::System::host_name).unwrap_or_default();
        let mut machines = vec![Machine { id: this_id.clone(), label: this_id.clone(), this_machine: true, state: MachineState::Ok,
            down_since: None, latency_ms: None, server_version: ours.map(str::to_owned), outdated: false, lan: false,
            app: take_app(this_id.as_str()) }];
        let mut down = lock(&self.st.status.down_since);
        for (peer, probe) in peers.iter().zip(probes) {
            let state = match &probe {
                None => MachineState::Unknown,
                Some(probe) if probe.up => MachineState::Ok,
                Some(_) => MachineState::Down,
            };
            let down_since = match state {
                MachineState::Down => Some(stamp(*down.entry(peer.id.clone()).or_insert(now))),
                MachineState::Ok => { down.remove(&peer.id); None }
                MachineState::Unknown => None,
            };
            let server_version = probe.as_ref().and_then(|probe| probe.version.clone());
            let outdated = server_version.as_deref().zip(ours).is_some_and(|(theirs, ours)| hangar_status::attention::older(theirs, ours));
            machines.push(Machine { id: peer.id.clone(), label: peer.label.clone(), this_machine: false, state, down_since,
                latency_ms: probe.as_ref().filter(|probe| probe.up).and_then(|probe| probe.ms), server_version, outdated,
                lan: probe.as_ref().is_some_and(|probe| probe.up && lan_address(&peer.base_url)),
                app: take_app(peer.id.as_str()) });
        }
        // Máquina que saiu do `peers.json` não guarda hora de queda.
        down.retain(|id, _| peers.iter().any(|peer| peer.id == *id));
        drop(down);
        // App sem servidor conhecido aqui vira cartão só de app.
        machines.extend(apps.into_iter().map(|app| Machine { id: format!("app:{}", app.device), label: app.report.host.clone(),
            this_machine: false, state: MachineState::Unknown, down_since: None, latency_ms: None, server_version: None,
            outdated: false, lan: false, app: Some(app.report) }));
        Ok(Some(machines))
    }
}

impl Collect for Live {
    fn collect(&self, due: Due) -> BoxFuture<'_, Reading> {
        Box::pin(async move {
            let now = Utc::now();
            let package_version = crate::update::running_package().map(|package| package.version.clone());
            let medium = async { if due.medium { Some(self.sessions_and_leftovers(now).await) } else { None } };
            let slow = async {
                if due.slow { Some(tokio::join!(self.machines(package_version.as_deref(), now), self.update())) } else { None }
            };
            let ((diary, outside), medium, slow) =
                tokio::join!(async { tokio::join!(self.diary_and_host(now), self.outside(due.slow)) }, medium, slow);
            let (exits, slow_requests, host) = diary.map_or((None, None, None), |(e, s, h)| (Some(e), Some(s), Some(h)));
            let (sessions, leftovers, rest_top, helpers, machine_cpu) =
                medium.map_or((None, None, Vec::new(), None, None), |(s, l, r, h, c)| (Some(s), Some(l), r, h, c));
            let (machines, update) = slow.map_or((None, None), |(m, u)| (Some(m), Some(u)));
            Reading {
                package_version: package_version.clone(), server: Some(self.server()), exits, update, machines, sessions,
                slow: slow_requests, host, outside: Some(Ok(Some(outside))), leftovers, rest_top, helpers, machine_cpu,
            }
        })
    }
}

/// O bloco Atualização a partir do corpo do `GET /api/atualizacao`. Sem canal ou sem saber se há
/// versão nova, o bloco falta: `available` ausente diria "nada novo". Índice que não respondeu ou
/// checkout ilegível também é "não se sabe", e a versão nova sem número idem.
fn update_block(body: &Value, last_check: Option<DateTime<Utc>>) -> Option<UpdateBlock> {
    if matches!(body["pre_voo"]["erro"].as_str(), Some("indice_indisponivel" | "nao_e_repo")) { return None; }
    let installed = body["versao_legivel"]["repo"].as_str().or_else(|| body["versoes"]["repo"].as_str())
        .filter(|v| !v.is_empty())?.to_owned();
    let channel = body["canal"].as_str()?.to_owned();
    let available = match body["atualizacao_disponivel"].as_bool()? {
        true => Some(body["versao_legivel"]["remoto"].as_str().filter(|v| !v.is_empty())?.to_owned()),
        false => None,
    };
    let estado = &body["estado"];
    let last_result = (estado["fase"] == "pronto").then(|| {
        let ok = estado["ok"].as_bool()?;
        let ts = DateTime::parse_from_rfc3339(estado["ts"].as_str()?).ok()?.with_timezone(&Utc);
        Some(UpdateResult { ts: stamp(ts), ok, step: (!ok).then(|| estado["etapa"].as_str().map(str::to_owned)).flatten() })
    }).flatten();
    Some(UpdateBlock { channel, installed, available,
        last_check: last_check.map(stamp), last_result })
}

#[derive(Clone)]
struct PeerEntry { id: String, label: String, base_url: String, token: String, enabled: bool }

/// Máquinas do `peers.json` com endereço; `enabled: false` fica sem sonda (estado desconhecido).
fn peer_entries(book: &serde_json::Map<String, Value>) -> Vec<PeerEntry> {
    let mut peers: Vec<PeerEntry> = book.iter().filter_map(|(id, cfg)| {
        let base_url = cfg.get("base_url")?.as_str().filter(|url| !url.is_empty())?.trim_end_matches('/').to_owned();
        let text = |key: &str| cfg.get(key).and_then(Value::as_str).filter(|v| !v.is_empty()).map(str::to_owned);
        Some(PeerEntry { id: id.clone(), label: text("label").unwrap_or_else(|| id.clone()), base_url,
            token: text("token").unwrap_or_default(), enabled: cfg.get("enabled").and_then(Value::as_bool) != Some(false) })
    }).collect();
    peers.sort_by(|a, b| a.id.cmp(&b.id));
    peers
}

struct Probe { up: bool, ms: Option<u32>, version: Option<String> }

/// O endereço que o `check` sondou é da rede local: IP privado ou de enlace, ou nome `.local`. O
/// Tailscale (100.64.0.0/10, `*.ts.net`) e o Connect não são.
fn lan_address(url: &str) -> bool {
    let Some(host) = reqwest::Url::parse(url).ok().and_then(|url| url.host_str().map(str::to_ascii_lowercase)) else { return false };
    match host.trim_start_matches('[').trim_end_matches(']').parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => ip.is_private() || ip.is_link_local(),
        Ok(std::net::IpAddr::V6(ip)) => ip.is_unique_local() || ip.is_unicast_link_local(),
        Err(_) => host.trim_end_matches('.').ends_with(".local"),
    }
}

/// O mesmo `check` de `/api/peers/check` (tempo e identidade, também pelo Connect); de pé, a versão
/// sai da saúde dele. Recusa de credencial ainda é máquina de pé.
async fn probe(service: &crate::machine_peers::Service, peer: &PeerEntry) -> Probe {
    let checked = crate::machine_peers::network::check(service, &peer.base_url, &peer.id).await;
    let estado = checked["estado"].as_str().unwrap_or_default();
    let up = matches!(estado, "ok" | "recusou");
    let ms = checked["tempo_ms"].as_u64().and_then(|ms| u32::try_from(ms).ok());
    let version = if estado == "ok" { peer_version(&peer.base_url, &peer.token).await } else { None };
    Probe { up, ms, version }
}

/// `package_version` da saúde do peer; ausente no modo desenvolvedor dele. Sem seguir redirect: o
/// token é daquela máquina.
async fn peer_version(base_url: &str, token: &str) -> Option<String> {
    static CLIENT: OnceLock<Option<reqwest::Client>> = OnceLock::new();
    let client = CLIENT.get_or_init(|| crate::http_client().timeout(PEER_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none()).build().ok()).as_ref()?;
    let mut request = client.get(format!("{base_url}/__hangar_server/health"));
    if !token.is_empty() { request = request.bearer_auth(token); }
    let missed = |why: &str| tracing::debug!(code = "status_peer_version_unread", why, base_url, "versão do peer sem leitura");
    let response = match request.send().await {
        Ok(response) => response,
        Err(e) => { missed(&format!("rede: {e}")); return None; }
    };
    if !response.status().is_success() { missed(&format!("http {}", response.status().as_u16())); return None; }
    // A saúde do Hangar tem poucos bytes; um proxy no caminho pode devolver uma página inteira.
    let mut response = response;
    let mut body = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) if body.len() + chunk.len() <= PEER_HEALTH_MAX => body.extend_from_slice(&chunk),
            Ok(Some(_)) => { missed("corpo grande demais"); return None; }
            Ok(None) => break,
            Err(e) => { missed(&format!("corpo: {e}")); return None; }
        }
    }
    let body: Value = match serde_json::from_slice(&body) {
        Ok(body) => body,
        Err(e) => { missed(&format!("corpo: {e}")); return None; }
    };
    body["package_version"].as_str().filter(|v| !v.is_empty()).map(str::to_owned)
}

/// Solta a marca de leitura pendente quando a tarefa termina, até em pânico.
struct Release(Arc<AtomicBool>);

impl Drop for Release {
    fn drop(&mut self) { self.0.store(false, Ordering::Release); }
}

/// Leitura no pool bloqueante com prazo e no máximo uma pendente: presa, a rodada sai sem ela, e as
/// seguintes não empilham outra thread enquanto a primeira não voltar. `None`: a anterior segue presa.
async fn bounded_blocking<T: Send + 'static>(busy: &Arc<AtomicBool>, limit: Duration, read: impl FnOnce() -> T + Send + 'static)
    -> Option<Result<T, &'static str>> {
    if busy.swap(true, Ordering::AcqRel) { return None; }
    let release = Release(busy.clone());
    let task = tokio::task::spawn_blocking(move || { let _release = release; read() });
    Some(match tokio::time::timeout(limit, task).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(_)) => Err("status_task_failed"),
        Err(_) => Err("status_read_timeout"),
    })
}

fn refresh(system: &mut sysinfo::System) {
    // O usuário de cada processo: sem ele, o cano de outro usuário da máquina entraria nos restos.
    let kind = sysinfo::ProcessRefreshKind::nothing().with_cpu().with_memory().with_user(sysinfo::UpdateKind::OnlyIfNotSet);
    system.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, kind);
    // Junto dos processos: a CPU da máquina na mesma janela que a deles.
    system.refresh_cpu_usage();
}

fn children_of(system: &sysinfo::System) -> Children {
    let mut children: Children = HashMap::new();
    for (pid, process) in system.processes() {
        if process.thread_kind().is_some() { continue; }
        if let Some(parent) = process.parent() {
            children.entry(i64::from(parent.as_u32())).or_default().push(i64::from(pid.as_u32()));
        }
    }
    children
}

/// O servidor do tmux é o pai dos panes; no psmux não há um processo só.
fn tmux_server(system: &sysinfo::System, pane_pids: &[u32]) -> Option<u32> {
    if cfg!(windows) { return None; }
    let parent = system.process(sysinfo::Pid::from_u32(*pane_pids.first()?))?.parent()?;
    let name = system.process(parent)?.name().to_string_lossy().into_owned();
    (ProcessGroup::from_executable(&name) == Some(ProcessGroup::Tmux)).then_some(parent.as_u32())
}

/// Os panes de cada sessão e, depois deles, o agente: a pilha da soma visita primeiro o agente, que
/// leva o grupo do provedor mesmo com o executável chamado pela versão. Sem a lista de panes ou com
/// um agente que não foi lido, os números sairiam menores que os reais: o bloco falha.
fn terminal_roots(panes: Option<&[crate::list::mux::Pane]>, agents: &[(String, String, Result<Option<u32>, ()>)])
    -> Result<HashMap<String, Vec<Root>>, &'static str> {
    // Sem sessão com terminal, nada depende dos panes: as sem terminal ainda entram pelos sidecars.
    let panes = match panes {
        Some(panes) => panes,
        None if agents.is_empty() => return Ok(HashMap::new()),
        None => return Err("status_mux_unavailable"),
    };
    let unread = agents.iter().filter(|(_, _, agent)| agent.is_err()).count();
    if unread > 0 {
        tracing::warn!(code = "status_agent_unread", unread, "tela Status: agentes sem leitura");
        return Err("status_agent_unread");
    }
    let mut roots: HashMap<String, Vec<Root>> = HashMap::new();
    for pane in panes {
        if let Some(pid) = pane.pid { roots.entry(pane.session.clone()).or_default().push(Root { pid, group: None }); }
    }
    for (name, provider, agent) in agents {
        if let Ok(Some(pid)) = agent {
            roots.entry(name.clone()).or_default().push(Root { pid: *pid, group: ProcessGroup::of_provider(provider) });
        }
    }
    Ok(roots)
}

/// A idade da fila só conta com a sessão parada: numa rodada longa a mensagem só espera a vez dela.
fn without_working_age(waits: Vec<(String, QueueWait)>, working: &HashSet<String>) -> Vec<QueueWait> {
    waits.into_iter().map(|(name, wait)| if working.contains(&name) { QueueWait { oldest_ts: None, ..wait } } else { wait }).collect()
}

/// Resto só visto em duas rodadas seguidas, a mesma sessão (nome e hora de criação): a recém-aberta
/// ainda sem linha na lista não conta, nem a que nasceu com o nome de uma que fechou. Sem hora, nada
/// se confirma. Sem rodada anterior, ainda não se sabe.
fn confirmed_orphans(previous: Option<&HashSet<(String, String)>>, now: &[(String, String)]) -> Option<Vec<String>> {
    let previous = previous?;
    Some(now.iter().filter(|session| !session.1.is_empty() && previous.contains(*session)).map(|session| session.0.clone()).collect())
}

/// O diário pode ser lido? Desligado (`diary_dir` sem pasta com a base dos logs conhecida) é `Ok`
/// e os blocos saem ausentes pelo leitor; sem base dos logs ou pasta ilegível é falha.
fn diary_readable(dir: Option<&Path>, log_base: Option<&Path>) -> Result<(), &'static str> {
    match dir {
        None if log_base.is_none() => Err("status_diary_dir_unknown"),
        None => Ok(()),
        Some(dir) => match std::fs::read_dir(dir) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err("status_diary_unreadable"),
            _ => Ok(()),
        },
    }
}

/// Raízes das sessões sem terminal e os canos ligados, pelos sidecars do Claude e do Codex.
fn sidecar_roots(hangar: &Path, roots: &mut HashMap<String, Vec<Root>>, bound: &mut HashSet<u32>) {
    let mut problems = crate::list::discover::Problems::default();
    for (dir, provider) in [("claude-headless", "claude"), ("codex-sessions", "codex"), ("antigravity-sessions", "antigravity")] {
        let found = crate::list::discover_other::sidecars(&hangar.join(dir), "sidecar lido pela tela Status", &mut problems);
        for (_, meta) in found.iter() {
            let Some(name) = meta.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()) else { continue };
            let pid = |value: Option<&Value>| value.and_then(Value::as_u64).and_then(|p| u32::try_from(p).ok()).filter(|p| *p != 0);
            let list = roots.entry(name.to_owned()).or_default();
            if let Some(cano) = pid(meta.get("cano").and_then(|cano| cano.get("pid"))) {
                bound.insert(cano);
                list.push(Root { pid: cano, group: Some(ProcessGroup::Cano) });
            }
            // Depois do cano: visitados antes dele, levam o próprio grupo.
            if let Some(agent) = pid(meta.get("agent_pid")) { list.push(Root { pid: agent, group: ProcessGroup::of_provider(provider) }); }
            if provider == "codex" && let Some(app) = pid(meta.get("app_pid")) {
                list.push(Root { pid: app, group: Some(ProcessGroup::CodexAppServer) });
            }
        }
    }
}

/// Canos das reservas pré-aquecidas: ainda sem sidecar, mas com dono.
fn prewarm_canos(dir: &Path, bound: &mut HashSet<u32>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for path in entries.flatten().map(|entry| entry.path()).filter(|path| path.extension().is_some_and(|x| x == "json")) {
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let Ok(receipt) = serde_json::from_str::<Value>(&text) else { continue };
        if let Some(pid) = receipt["cano"]["pid"].as_u64().and_then(|p| u32::try_from(p).ok()) { bound.insert(pid); }
    }
}

/// Criação de cada sessão pelo nome, em RFC 3339: o spec mais novo do nome, no critério da descoberta
/// (`runtime/other_terminal/targets.rs`). `true` quando algum spec não pôde ser lido; ele fica de fora.
fn created_by_name(dir: &Path) -> (HashMap<String, String>, bool) {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => return (HashMap::new(), error.kind() != std::io::ErrorKind::NotFound),
    };
    let mut newest: HashMap<String, f64> = HashMap::new();
    let mut unreadable = false;
    for entry in entries {
        // Entrada que não se lista é como spec ilegível: a sessão dela fica sem data.
        let Ok(entry) = entry else { unreadable = true; continue };
        let path = entry.path();
        if !path.extension().is_some_and(|x| x == "json") { continue; }
        let spec = crate::runtime::queue::read_replaced(&path).ok().and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
        let Some(spec) = spec else { unreadable = true; continue };
        let (Some(name), Some(created)) = (spec["name"].as_str(), spec["created_at"].as_f64()) else { continue };
        let slot = newest.entry(name.to_owned()).or_insert(created);
        if created > *slot { *slot = created; }
    }
    let created = newest.into_iter().filter_map(|(name, secs)| {
        let at = (secs.is_finite() && secs > 0.0).then(|| DateTime::from_timestamp_millis((secs * 1000.0) as i64)).flatten()?;
        Some((name, stamp(at)))
    }).collect();
    (created, unreadable)
}

/// Quantas esperam e desde quando, pelo estado durável da fila; ilegível fica de fora.
fn queue_wait(path: &Path, created: f64) -> Option<QueueWait> {
    let state = crate::runtime::queue::load_state(path).ok()??;
    let waiting = crate::runtime::queue::waiting_ids(&state, created).len();
    Some(QueueWait { waiting: u32::try_from(waiting).unwrap_or(u32::MAX), oldest_ts: crate::runtime::queue::oldest_waiting(&state, created) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    /// Roteiro: a rodada `n` falha o bloco Máquina quando `fails[n]`; o resto vem com um Servidor fixo.
    struct Script { rounds: AtomicUsize, fails: Vec<bool> }

    impl Script {
        fn new(fails: Vec<bool>) -> Arc<Self> { Arc::new(Self { rounds: AtomicUsize::new(0), fails }) }
        fn rounds(&self) -> usize { self.rounds.load(Ordering::SeqCst) }
    }

    fn server_block() -> ServerBlock {
        ServerBlock { version: "0.1.0.10824".into(), commit: None, pid: 7, started_at: "2026-11-17T10:00:00Z".into(), rss_bytes: 1,
            cpu_pct: None, rss_series: vec![], cpu_series: vec![], rss_avg_bytes: None, cpu_avg_pct: None }
    }

    impl Collect for Script {
        fn collect(&self, _due: Due) -> BoxFuture<'_, Reading> {
            let round = self.rounds.fetch_add(1, Ordering::SeqCst);
            let fail = self.fails.get(round).copied().unwrap_or(false);
            Box::pin(async move {
                Reading { package_version: Some("0.1.0.10824".into()), server: Some(Ok(Some(server_block()))),
                    host: Some(if fail { Err("status_test_failed") } else { Ok(None) }), ..Reading::default() }
            })
        }
    }

    fn quiet() -> Report { Arc::new(|_, _| {}) }

    async fn settle_tasks() {
        for _ in 0..20 { tokio::task::yield_now().await; }
    }

    #[tokio::test(start_paused = true)]
    async fn status_hub_runs_only_while_someone_watches() {
        let hub = Arc::new(Hub::default());
        let script = Script::new(vec![true, true, true, false, true]);
        assert!(!hub.running(), "sem tela, sem produtor");

        let make = { let script = script.clone(); move || script as Arc<dyn Collect> };
        let mut first = hub.subscribe(make, quiet(), false);
        assert!(hub.running(), "liga com o primeiro assinante");
        assert!(first.first().await.is_some());
        let second = hub.subscribe(|| unreachable!("o produtor já está ligado"), quiet(), true);

        while script.rounds() < 5 { tokio::time::sleep(Duration::from_secs(1)).await; }
        assert_eq!(hub.reported.load(Ordering::Relaxed), 2, "três rodadas em falha são um episódio; a quinta abre outro");

        drop(first);
        settle_tasks().await;
        assert!(hub.running(), "ainda há uma tela aberta");
        drop(second);
        settle_tasks().await;
        assert!(hub.running(), "sem assinante, espera o prazo de graça");
        let idle_at = script.rounds();
        tokio::time::sleep(STOP_GRACE + Duration::from_secs(1)).await;
        settle_tasks().await;
        assert!(!hub.running(), "passado o prazo, para");
        assert_eq!(script.rounds(), idle_at, "no prazo de graça não coleta");
        let stopped_at = script.rounds();
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert_eq!(script.rounds(), stopped_at, "parado não coleta");
        assert!(hub.tx.borrow().is_none(), "quem abrir depois não recebe o retrato antigo");

        let again = Script::new(vec![]);
        let mut back = hub.subscribe({ let again = again.clone(); move || again as Arc<dyn Collect> }, quiet(), false);
        assert!(back.first().await.is_some());
        assert!(hub.running() && again.rounds() >= 1, "quem abre depois religa");
    }

    /// Cada rodada lê a sessão "a" com a CPU igual ao número da rodada.
    struct Counting(AtomicUsize);

    impl Collect for Counting {
        fn collect(&self, _due: Due) -> BoxFuture<'_, Reading> {
            let round = self.0.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move { Reading { sessions: Some(Ok(Some(sessions_with(&[("a", round as f64)])))), ..Reading::default() } })
        }
    }

    /// A série da sessão "a" no último retrato publicado.
    fn series_of(subscription: &mut Subscription) -> Vec<f64> {
        let snapshot: StatusSnapshot = subscription.current().and_then(|json| serde_json::from_str(&json).ok()).unwrap_or_default();
        snapshot.sessions.and_then(|s| s.items).and_then(|items| items.into_iter().next()).map(|a| a.cpu_series).unwrap_or_default()
    }

    #[tokio::test(start_paused = true)]
    async fn status_hub_keeps_the_series_when_someone_comes_back_within_the_grace() {
        let hub = Arc::new(Hub::default());
        let script = Arc::new(Counting(AtomicUsize::new(0)));
        let mut first = hub.subscribe({ let script = script.clone(); move || script as Arc<dyn Collect> }, quiet(), true);
        while series_of(&mut first).len() < 2 { tokio::time::sleep(Duration::from_secs(1)).await; }
        drop(first);
        settle_tasks().await;
        assert!(hub.tx.borrow().is_none(), "no prazo de graça o retrato publicado não vale como atual");

        // A troca leve↔completo: solta e reassina antes do prazo.
        tokio::time::sleep(STOP_GRACE - Duration::from_secs(1)).await;
        assert!(hub.running(), "ainda no prazo de graça");
        let collected = script.0.load(Ordering::SeqCst);
        let mut back = hub.subscribe(|| unreachable!("o mesmo produtor continua"), quiet(), false);
        assert!(back.current().is_none(), "quem assina na graça não recebe o retrato antigo");
        let started = tokio::time::Instant::now();
        assert!(back.first().await.is_some());
        assert_eq!(started.elapsed(), Duration::ZERO, "quem assina acorda o produtor, que coleta na hora");
        assert_eq!(script.0.load(Ordering::SeqCst), collected + 1, "o primeiro retrato é de coleta nova");
        assert_eq!(series_of(&mut back), [0.0, 1.0, 2.0], "a série segue de onde estava");

        drop(back);
        settle_tasks().await;
        tokio::time::sleep(STOP_GRACE + Duration::from_secs(1)).await;
        settle_tasks().await;
        assert!(!hub.running() && hub.tx.borrow().is_none(), "sem ninguém depois do prazo, para");
    }

    #[tokio::test]
    async fn status_snapshot_keeps_the_last_reading_and_drops_a_failing_block() {
        let hub = Hub::default();
        let mut parts = Parts::default();
        let host = Some(Ok(Some(hangar_api::status::HostBlock {
            mem_total: 1, mem_available: 1, swap_total: 0, swap_used: 0, load: None, cpus: 1,
            disk_home: hangar_api::status::DiskUse { used: 95, total: 100 }, disk_tmp: None,
            dir_hangar: hangar_api::status::DirSize { bytes: None, computing: true },
            dir_build_cache: hangar_api::status::DirSize { bytes: None, computing: true }, cpu_pct: None,
        })));
        parts.absorb(&hub, Reading { host, server: Some(Ok(Some(server_block()))), ..Reading::default() }, &quiet());
        let snapshot = parts.snapshot(Utc::now());
        assert!(snapshot.host.is_some() && snapshot.server.is_some());
        assert_eq!(snapshot.attention.iter().map(|a| a.code.as_str()).collect::<Vec<_>>(), vec!["disk_full"]);

        parts.absorb(&hub, Reading::default(), &quiet());
        assert!(parts.snapshot(Utc::now()).host.is_some(), "bloco não lido na rodada fica como estava");
        parts.absorb(&hub, Reading { host: Some(Err("status_test_failed")), ..Reading::default() }, &quiet());
        let snapshot = parts.snapshot(Utc::now());
        assert!(snapshot.host.is_none() && snapshot.attention.is_empty(), "bloco que falha sai ausente, sem ponto inventado");
        assert!(snapshot.server.is_some());
    }

    fn sessions_with(items: &[(&str, f64)]) -> SessionsBlock {
        SessionsBlock { open: u32::try_from(items.len()).unwrap(), by_provider: vec![], by_process: vec![], dead: vec![], asleep: 0,
            queued: 0, oldest_queued_secs: None, items: Some(items.iter().map(|(name, cpu)| hangar_api::status::SessionUse {
                name: (*name).into(), provider: "claude".into(), headless: false, asleep: false, state: "idle".into(),
                rss_bytes: Some(1), cpu_pct: Some(*cpu), created_at: None, cpu_series: vec![] }).collect()) }
    }

    #[test]
    fn status_series_take_one_point_per_session_round_and_a_closed_session_starts_over() {
        let hub = Hub::default();
        let mut parts = Parts::default();
        let host = || Some(Ok(Some(HostBlock { mem_total: 100, mem_available: 50, swap_total: 0, swap_used: 0, load: None, cpus: 1,
            disk_home: hangar_api::status::DiskUse { used: 1, total: 100 }, disk_tmp: None,
            dir_hangar: hangar_api::status::DirSize { bytes: None, computing: false },
            dir_build_cache: hangar_api::status::DirSize { bytes: None, computing: false }, cpu_pct: Some(10.0) })));
        let mut server = server_block();
        server.cpu_pct = Some(1.0);
        let base = DateTime::parse_from_rfc3339("2026-12-04T12:00:00Z").unwrap().with_timezone(&Utc);
        let round = |parts: &mut Parts, sessions: Option<&[(&str, f64)]>, secs: i64| {
            let reading = Reading { host: host(), server: Some(Ok(Some(server.clone()))), machine_cpu: Some(10.0),
                sessions: sessions.map(|list| Ok(Some(sessions_with(list)))), ..Reading::default() };
            parts.absorb(&hub, reading, &quiet());
            parts.snapshot(base + chrono::Duration::seconds(secs)).clone()
        };
        for (i, v) in [1.0, 2.0, 3.0, 4.0].into_iter().enumerate() { round(&mut parts, Some(&[("a", v)]), i as i64 * 15); }
        let snap = round(&mut parts, None, 65);
        let items = snap.sessions.as_ref().and_then(|s| s.items.as_deref()).unwrap();
        assert_eq!(items[0].cpu_series, [1.0, 2.0, 3.0, 4.0], "a rodada sem sessões não acrescenta ponto");
        let pc = snap.pc.expect("faixas com máquina e sessões");
        assert_eq!(pc.cpu_history.iter().map(|p| p.ts.as_str()).collect::<Vec<_>>(),
            ["2026-12-04T12:00:00Z", "2026-12-04T12:00:15Z", "2026-12-04T12:00:30Z", "2026-12-04T12:00:45Z"]);
        assert_eq!((pc.cpu_history[0].hangar, pc.cpu_history[0].agents, pc.cpu_history[0].rest), (1.0, 0.0, 9.0));
        assert_eq!(pc.hangar_parts[0].cpu_series, [1.0; 4]);

        round(&mut parts, Some(&[("b", 9.0)]), 75);
        let snap = round(&mut parts, Some(&[("a", 5.0), ("b", 8.0)]), 90);
        let series: Vec<(&str, &[f64])> = snap.sessions.as_ref().and_then(|s| s.items.as_deref()).unwrap().iter()
            .map(|i| (i.name.as_str(), i.cpu_series.as_slice())).collect();
        assert_eq!(series, [("a", &[5.0][..]), ("b", &[9.0, 8.0][..])], "a sessão que sumiu volta sem a série velha");
    }

    fn host_with(cpu_pct: Option<f64>) -> HostBlock {
        HostBlock { mem_total: 100, mem_available: 50, swap_total: 0, swap_used: 0, load: None, cpus: 1,
            disk_home: hangar_api::status::DiskUse { used: 1, total: 100 }, disk_tmp: None,
            dir_hangar: hangar_api::status::DirSize { bytes: None, computing: false },
            dir_build_cache: hangar_api::status::DirSize { bytes: None, computing: false }, cpu_pct }
    }

    #[test]
    fn status_session_series_do_not_need_the_host_and_a_band_point_needs_the_three_cpus() {
        let hub = Hub::default();
        let mut parts = Parts::default();
        let base = DateTime::parse_from_rfc3339("2026-12-04T12:00:00Z").unwrap().with_timezone(&Utc);
        // Sem máquina: sem faixas, mas a série da sessão anda.
        for (i, v) in [1.0, 2.0].into_iter().enumerate() {
            parts.absorb(&hub, Reading { sessions: Some(Ok(Some(sessions_with(&[("a", v)])))), ..Reading::default() }, &quiet());
            let snap = parts.snapshot(base + chrono::Duration::seconds(i as i64 * 15)).clone();
            assert!(snap.pc.is_none(), "sem máquina, sem faixas");
            assert_eq!(snap.sessions.unwrap().items.unwrap()[0].cpu_series, (1..=i + 1).map(|n| n as f64).collect::<Vec<_>>());
        }
        // Máquina sem CPU lida: o resto fica sem CPU e o ponto das faixas não entra.
        let mut server = server_block();
        server.cpu_pct = Some(1.0);
        parts.absorb(&hub, Reading { host: Some(Ok(Some(host_with(None)))), server: Some(Ok(Some(server))),
            sessions: Some(Ok(Some(sessions_with(&[("a", 3.0)])))), ..Reading::default() }, &quiet());
        let snap = parts.snapshot(base + chrono::Duration::seconds(30)).clone();
        let pc = snap.pc.expect("faixas com máquina e sessões");
        assert_eq!(pc.rest.cpu_pct, None);
        assert!(pc.cpu_history.is_empty(), "ponto de faixas só com as três CPUs");
        assert_eq!(pc.hangar_parts[0].cpu_series, [1.0], "a série da parte não depende das faixas");
        assert_eq!(snap.sessions.unwrap().items.unwrap()[0].cpu_series, [1.0, 2.0, 3.0]);
    }

    #[test]
    fn status_machine_cpu_survives_a_round_without_it_and_falls_back_to_the_host() {
        let hub = Hub::default();
        let mut parts = Parts::default();
        let mut server = server_block();
        server.cpu_pct = Some(1.0);
        let at = DateTime::parse_from_rfc3339("2026-12-04T12:00:00Z").unwrap().with_timezone(&Utc);
        let mut rest = |sessions: Block<SessionsBlock>, machine_cpu: Option<f64>| {
            parts.absorb(&hub, Reading { host: Some(Ok(Some(host_with(Some(10.0))))), server: Some(Ok(Some(server.clone()))),
                sessions: Some(sessions), machine_cpu, ..Reading::default() }, &quiet());
            parts.snapshot(at).pc.as_ref().and_then(|pc| pc.rest.cpu_pct)
        };
        let ok = || Ok(Some(sessions_with(&[("a", 0.0)])));
        assert_eq!(rest(ok(), None), Some(9.0), "sem leitura de processos, a CPU do host");
        assert_eq!(rest(Err("status_test_failed"), Some(30.0)), None, "lista fora: sem faixas, mas a CPU da máquina fica");
        assert_eq!(rest(ok(), None), Some(29.0), "rodada sem a CPU da máquina não apaga a última");
        assert_eq!(rest(ok(), Some(20.0)), Some(19.0));
    }

    #[test]
    fn status_failed_sessions_reading_keeps_rest_top_and_helpers() {
        let hub = Hub::default();
        let mut parts = Parts::default();
        let helpers = || Some(Part { key: "helpers".into(), count: 2, rss_bytes: Some(5), cpu_pct: None, cpu_series: vec![] });
        parts.absorb(&hub, Reading { sessions: Some(Ok(Some(sessions_with(&[("a", 1.0)])))),
            rest_top: vec![NamedUse { name: "chrome".into(), rss_bytes: 9 }], helpers: helpers(), ..Reading::default() }, &quiet());
        parts.absorb(&hub, Reading { sessions: Some(Err("status_test_failed")), ..Reading::default() }, &quiet());
        assert_eq!(parts.rest_top.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["chrome"], "falha não apaga os programas de fora");
        assert_eq!(parts.helpers.as_ref().map(|p| p.key.as_str()), Some("helpers"), "falha não apaga os auxiliares");
        assert!(!parts.sessions_fresh, "falha não dá ponto às séries");
        parts.absorb(&hub, Reading { sessions: Some(Ok(Some(sessions_with(&[("a", 1.0)])))), ..Reading::default() }, &quiet());
        assert!(parts.rest_top.is_empty() && parts.helpers.is_none(), "leitura boa seguinte manda");
    }

    #[test]
    fn status_new_cpu_values_keep_one_decimal() {
        let hub = Hub::default();
        let mut parts = Parts::default();
        let mut server = server_block();
        server.cpu_pct = Some(1.04);
        parts.absorb(&hub, Reading { host: Some(Ok(Some(host_with(Some(10.06))))), server: Some(Ok(Some(server))), machine_cpu: Some(10.06),
            sessions: Some(Ok(Some(sessions_with(&[("a", 2.349)])))), ..Reading::default() }, &quiet());
        let snap = parts.snapshot(DateTime::parse_from_rfc3339("2026-12-04T12:00:00Z").unwrap().with_timezone(&Utc)).clone();
        assert_eq!(snap.host.unwrap().cpu_pct, Some(10.1));
        let item = &snap.sessions.unwrap().items.unwrap()[0];
        assert_eq!((item.cpu_pct, item.cpu_series.as_slice()), (Some(2.3), &[2.3][..]));
        let pc = snap.pc.unwrap();
        assert_eq!((pc.hangar.cpu_pct, pc.rest.cpu_pct, pc.hangar_parts[0].cpu_pct), (Some(1.0), Some(9.0), Some(1.0)), "10,06 - 1,04");
        assert_eq!((pc.cpu_history[0].hangar, pc.cpu_history[0].rest), (1.0, 9.0));
    }

    #[test]
    fn status_bands_take_the_machine_cpu_from_the_process_reading() {
        let hub = Hub::default();
        let mut parts = Parts::default();
        let mut server = server_block();
        server.cpu_pct = Some(1.0);
        let base = DateTime::parse_from_rfc3339("2026-12-04T12:00:00Z").unwrap().with_timezone(&Utc);
        parts.absorb(&hub, Reading { host: Some(Ok(Some(host_with(Some(80.0))))), server: Some(Ok(Some(server.clone()))), machine_cpu: Some(10.0),
            sessions: Some(Ok(Some(sessions_with(&[("a", 2.0)])))), ..Reading::default() }, &quiet());
        let snap = parts.snapshot(base).clone();
        assert_eq!(snap.host.as_ref().and_then(|h| h.cpu_pct), Some(80.0), "o total da máquina mostrado segue a leitura rápida");
        assert_eq!(snap.pc.as_ref().and_then(|pc| pc.rest.cpu_pct), Some(9.0), "o resto desconta sobre a CPU da janela dos processos");
        // Rodada sem processos: a CPU da máquina dos processos fica, e nenhum ponto novo entra.
        parts.absorb(&hub, Reading { host: Some(Ok(Some(host_with(Some(0.0))))), server: Some(Ok(Some(server))), ..Reading::default() }, &quiet());
        let pc = parts.snapshot(base + chrono::Duration::seconds(5)).pc.clone().expect("faixas");
        assert_eq!((pc.rest.cpu_pct, pc.cpu_history.len()), (Some(9.0), 1));
    }

    #[test]
    fn status_memory_alert_names_only_a_program_read_while_memory_was_high() {
        let hub = Hub::default();
        let mut parts = Parts::default();
        let base = DateTime::parse_from_rfc3339("2026-12-04T12:00:00Z").unwrap().with_timezone(&Utc);
        let host = |available: u64| HostBlock { mem_available: available, ..host_with(Some(10.0)) };
        let top = |name: &str| vec![NamedUse { name: name.into(), rss_bytes: 7 }];
        let mut round = |n: i64, available: u64, programs: Option<Vec<NamedUse>>| {
            let processes = programs.is_some();
            parts.absorb(&hub, Reading { host: Some(Ok(Some(host(available)))), machine_cpu: Some(10.0), rest_top: programs.unwrap_or_default(),
                sessions: processes.then(|| Ok(Some(sessions_with(&[("a", 1.0)])))), ..Reading::default() }, &quiet());
            let snap = parts.snapshot(base + chrono::Duration::seconds(n * 5)).clone();
            let alert = snap.attention.iter().find(|a| a.code == "host_memory_full").map(|a| a.args.clone());
            (alert, snap.pc.map(|pc| pc.rest_top))
        };
        assert_eq!(round(0, 50, Some(top("chrome"))).0, None, "memória em 50 %: sem aviso");
        let (alert, shown) = round(1, 5, None);
        assert_eq!(alert, Some(vec!["95".to_owned(), String::new(), String::new()]), "o chrome foi lido antes da memória subir: sem nome");
        assert_eq!(shown, Some(top("chrome")), "o bloco continua mostrando a última leitura");
        assert_eq!(round(2, 5, Some(top("firefox"))).0, Some(vec!["95".to_owned(), "firefox".to_owned(), "7".to_owned()]));
        assert_eq!(round(3, 5, None).0.map(|args| args[1].clone()), Some("firefox".to_owned()), "lido com a memória alta, o nome fica");
    }

    #[test]
    fn status_light_snapshot_leaves_out_the_long_series_and_keeps_the_sessions() {
        let mut snapshot: StatusSnapshot = serde_json::from_str(&std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../hangar-api/tests/fixtures/status.json")).unwrap()).unwrap();
        let frames = Frames::of(serde_json::to_string(&snapshot).unwrap(), &snapshot).unwrap();
        let full: StatusSnapshot = serde_json::from_str(&frames.pick(false)).unwrap();
        assert_eq!(full, snapshot, "o inteiro é o retrato como está");
        let light: StatusSnapshot = serde_json::from_str(&frames.pick(true)).unwrap();
        let pc = light.pc.as_ref().unwrap();
        assert!(pc.cpu_history.is_empty() && pc.hangar_parts.iter().all(|p| p.cpu_series.is_empty()));
        assert_eq!(pc.hangar_parts.len(), snapshot.pc.as_ref().unwrap().hangar_parts.len(), "as partes ficam, sem a série");
        assert_eq!(light.sessions, snapshot.sessions, "a série de 5 min das sessões fica: o popover usa");
        snapshot.pc = None;
        let frames = Frames::of(serde_json::to_string(&snapshot).unwrap(), &snapshot).unwrap();
        assert_eq!(frames.pick(true), frames.pick(false), "sem faixas, as duas versões são a mesma");

        let ask = |uri: &str| wants_light(&Request::builder().uri(uri).body(Body::empty()).unwrap());
        assert!(ask("/api/status?light=1") && ask("/api/status/events?token=x&light=1") && ask("/api/status?light=true"));
        assert!(!ask("/api/status") && !ask("/api/status?light=0") && !ask("/api/status?nolight=1"));
    }

    #[test]
    fn status_created_at_is_the_newest_spec_of_the_name_and_an_unreadable_spec_is_flagged() {
        let dir = tempfile::tempdir().unwrap();
        let write = |file: &str, body: &str| std::fs::write(dir.path().join(file), body).unwrap();
        write("a1.json", r#"{"name": "a", "created_at": 1796385600.0}"#);
        write("a2.json", r#"{"name": "a", "created_at": 1796389200.5}"#);
        write("b.json", r#"{"name": "b"}"#);
        write("c.json.tmp", "{");
        assert_eq!(created_by_name(dir.path()), (HashMap::from([("a".to_owned(), "2026-12-04T13:00:00Z".to_owned())]), false));
        write("ruim.json", "{");
        assert!(created_by_name(dir.path()).1, "ilegível avisa e não derruba os outros");
        assert_eq!(created_by_name(&dir.path().join("nao-existe")), (HashMap::new(), false), "sem pasta, sem specs");
        assert_eq!(created_by_name(&dir.path().join("a1.json")), (HashMap::new(), true), "caminho que não abre como pasta é ilegível");
    }

    #[test]
    fn lan_comes_from_the_probed_address() {
        for url in ["http://192.168.1.20:8765", "http://10.0.0.5:8765", "http://172.20.1.1", "http://169.254.3.4:8765",
            "http://[fd12::1]:8765", "http://notebook.local:8765"] {
            assert!(lan_address(url), "{url}");
        }
        for url in ["http://100.64.0.2:8765", "https://maquina.exemplo.ts.net", "https://casa.exemplo.hangar.dev.br",
            "http://127.0.0.1:8765", "http://8.8.8.8", "não é url"] {
            assert!(!lan_address(url), "{url}");
        }
    }

    #[test]
    fn status_update_block_comes_from_the_update_screen_body() {
        let body = json!({"modo": "pacote", "canal": "latest", "versoes": {"repo": "0.1.0.10824", "backend": "0.1.0.10824"},
            "versao_legivel": {"repo": "0.1.0.10824", "backend": "0.1.0.10824", "remoto": "0.1.0.10833"},
            "atualizacao_disponivel": true,
            "estado": {"fase": "pronto", "ok": false, "etapa": "baixar", "ts": "2026-11-17T09:40:00-03:00"}});
        let checked = DateTime::parse_from_rfc3339("2026-11-17T14:11:05Z").unwrap().with_timezone(&Utc);
        assert_eq!(update_block(&body, Some(checked)), Some(UpdateBlock { channel: "latest".into(), installed: "0.1.0.10824".into(),
            available: Some("0.1.0.10833".into()), last_check: Some("2026-11-17T14:11:05Z".into()),
            last_result: Some(UpdateResult { ts: "2026-11-17T12:40:00Z".into(), ok: false, step: Some("baixar".into()) }) }));

        let running = json!({"canal": "latest", "versao_legivel": {"repo": "0.1.0.10824", "remoto": "0.1.0.10824"},
            "atualizacao_disponivel": false, "estado": {"fase": "rodando", "ok": null}});
        let block = update_block(&running, None).unwrap();
        assert_eq!((block.available, block.last_check, block.last_result), (None, None, None));

        // Sem saber se há versão nova, ou sem canal, o bloco falta em vez de dizer "nada novo" ou canal vazio.
        let mut unknown = running.clone();
        unknown.as_object_mut().unwrap().remove("atualizacao_disponivel");
        assert_eq!(update_block(&unknown, None), None);
        let mut no_channel = running.clone();
        no_channel.as_object_mut().unwrap().remove("canal");
        assert_eq!(update_block(&no_channel, None), None);
        // Índice fora do ar (pacote) ou checkout ilegível (desenvolvedor): nunca "versão mais recente".
        let mut index_down = running.clone();
        index_down["pre_voo"] = json!({"erro": "indice_indisponivel"});
        index_down["atualizacao_disponivel"] = true.into();
        index_down["versao_legivel"]["remoto"] = Value::Null;
        assert_eq!(update_block(&index_down, None), None);
        let mut not_repo = running.clone();
        not_repo["pre_voo"] = json!({"erro": "nao_e_repo"});
        assert_eq!(update_block(&not_repo, None), None);
        let mut no_number = running;
        no_number["atualizacao_disponivel"] = true.into();
        no_number["versao_legivel"]["remoto"] = Value::Null;
        assert_eq!(update_block(&no_number, None), None, "versão nova sem número");
    }

    #[test]
    fn status_peers_without_an_address_are_left_out_and_disabled_ones_are_not_probed() {
        let book = json!({
            "vps": {"base_url": "https://vps.example/", "token": "t", "enabled": false},
            "casa": {"base_url": "http://100.64.0.2:8765", "token": "t", "label": "Casa"},
            "app-only": {"app": {}},
        });
        let peers = peer_entries(book.as_object().unwrap());
        let seen: Vec<(&str, &str, &str, bool)> = peers.iter().map(|p| (p.id.as_str(), p.label.as_str(), p.base_url.as_str(), p.enabled)).collect();
        assert_eq!(seen, vec![("casa", "Casa", "http://100.64.0.2:8765", true), ("vps", "vps", "https://vps.example", false)]);
    }

    fn pane(session: &str, pid: u32) -> crate::list::mux::Pane {
        crate::list::mux::Pane { session: session.into(), pid: Some(pid), ..Default::default() }
    }

    #[test]
    fn status_sessions_fail_instead_of_undercounting() {
        let agent = |name: &str, read: Result<Option<u32>, ()>| (name.to_owned(), "claude".to_owned(), read);
        assert_eq!(terminal_roots(None, &[agent("a", Ok(Some(11)))]), Err("status_mux_unavailable"),
            "sem panes, nenhuma sessão com terminal entra");
        assert_eq!(terminal_roots(None, &[]), Ok(HashMap::new()), "só sessões sem terminal: os sidecars bastam");
        assert_eq!(terminal_roots(Some(&[pane("a", 10)]), &[agent("a", Ok(Some(11))), agent("b", Err(()))]),
            Err("status_agent_unread"), "um agente sem leitura derruba o bloco");

        let roots = terminal_roots(Some(&[pane("a", 10)]), &[agent("a", Ok(Some(11))), agent("b", Ok(None))]).unwrap();
        assert_eq!(roots["a"], vec![Root { pid: 10, group: None }, Root { pid: 11, group: Some(ProcessGroup::Claude) }],
            "o agente vem depois do pane");
        assert!(!roots.contains_key("b"), "sessão sem agente achado não inventa raiz");
    }

    #[test]
    fn status_queue_age_only_counts_for_a_stopped_session() {
        let wait = QueueWait { waiting: 1, oldest_ts: Some(1_000.0) };
        let working = HashSet::from(["ocupada".to_owned()]);
        let queues = without_working_age(vec![("ocupada".into(), wait), ("parada".into(), wait)], &working);
        assert_eq!(queues, vec![QueueWait { waiting: 1, oldest_ts: None }, wait], "a mensagem conta, a idade não");

        let rows: Vec<SessionRow> = ["ocupada", "parada"].iter().map(|name| serde_json::from_value(json!({
            "name": name, "provider": "claude", "state": if *name == "ocupada" { "working" } else { "idle" }})).unwrap()).collect();
        struct Nothing;
        impl hangar_status::sessions::ProcessReading for Nothing {
            fn read(&self, _pid: u32) -> Option<hangar_status::sessions::ProcStat> { None }
        }
        let facts = hangar_status::sessions::Facts { rows: &rows, created: &HashMap::new(), pids: &HashMap::new(), tmux_server: None,
            children: &HashMap::new(), queues: &queues[..1], now: 1_000.0 + 3_600.0 };
        let (block, _) = hangar_status::sessions::sessions_block(&facts, &Nothing);
        assert_eq!((block.queued, block.oldest_queued_secs), (1, None), "rodada longa não acende fila parada");
    }

    #[tokio::test(start_paused = true)]
    async fn status_events_send_the_snapshot_only_when_it_changes() {
        let hub = Arc::new(Hub::default());
        let frames = |json: &str| Some(Frames { full: Arc::from(json), light: Arc::from(json) });
        hub.tx.send_replace(frames("{\"a\":1}"));
        let subscription = Subscription { hub: hub.clone(), rx: hub.tx.subscribe(), light: false };
        let (tx, mut rx) = mpsc::channel::<Bytes>(64);
        let task = tokio::spawn(client_loop(subscription, tx));
        let statuses = |rx: &mut mpsc::Receiver<Bytes>| {
            let mut n = 0;
            while let Ok(frame) = rx.try_recv() { n += usize::from(String::from_utf8_lossy(&frame).contains("event: status")); }
            n
        };
        // Três pings e dois comentários depois, o mesmo retrato saiu uma vez só.
        tokio::time::sleep(Duration::from_secs(35)).await;
        assert_eq!(statuses(&mut rx), 1);
        hub.tx.send_replace(frames("{\"a\":2}"));
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(statuses(&mut rx), 1, "a mudança sai");
        task.abort();
    }

    #[tokio::test]
    async fn status_stuck_blocking_read_times_out_and_does_not_pile_up() {
        let busy = Arc::new(AtomicBool::new(false));
        let (unblock, wait) = std::sync::mpsc::channel::<()>();
        let stuck = bounded_blocking(&busy, Duration::from_millis(50), move || wait.recv().is_ok()).await;
        assert_eq!(stuck, Some(Err("status_read_timeout")), "presa, a rodada sai sem ela");
        assert_eq!(bounded_blocking(&busy, Duration::from_secs(5), || true).await, None, "não empilha outra");
        unblock.send(()).unwrap();
        while busy.load(Ordering::Acquire) { tokio::time::sleep(Duration::from_millis(5)).await; }
        assert_eq!(bounded_blocking(&busy, Duration::from_secs(5), || 7).await, Some(Ok(7)), "solta, volta a ler");
    }

    #[tokio::test]
    async fn status_peer_version_ignores_an_oversized_health_body() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let big = format!("{{\"package_version\":\"0.1.0.1\",\"pad\":\"{}\"}}", "x".repeat(PEER_HEALTH_MAX));
        tokio::spawn(async move {
            for body in [big, "{\"package_version\":\"0.1.0.2\"}".to_owned()] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = [0u8; 4096];
                let _ = socket.read(&mut request).await;
                let head = format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
                let _ = socket.write_all(head.as_bytes()).await;
                let _ = socket.write_all(body.as_bytes()).await;
            }
        });
        let base = format!("http://{address}");
        assert_eq!(peer_version(&base, "").await, None, "corpo acima do teto");
        assert_eq!(peer_version(&base, "").await.as_deref(), Some("0.1.0.2"));
    }

    #[test]
    fn status_tmux_leftover_needs_two_rounds() {
        let s = |name: &str, created: &str| (name.to_owned(), created.to_owned());
        assert_eq!(confirmed_orphans(None, &[s("x", "100")]), None, "primeira rodada ainda não sabe");
        let previous = HashSet::from([s("x", "100"), s("y", "100"), s("w", "100"), s("n", "")]);
        assert_eq!(confirmed_orphans(Some(&previous), &[s("x", "100"), s("z", "100"), s("w", "200"), s("n", "")]),
            Some(vec!["x".to_owned()]), "outra sessão com o mesmo nome, ou sem hora, não confirma");
    }

    #[test]
    fn status_diary_unreadable_is_a_failure_and_off_is_not() {
        let base = tempfile::tempdir().unwrap();
        assert_eq!(diary_readable(None, None), Err("status_diary_dir_unknown"));
        assert_eq!(diary_readable(None, Some(base.path())), Ok(()), "desligado");
        assert_eq!(diary_readable(Some(&base.path().join("ainda-nao-existe")), Some(base.path())), Ok(()));
        let file = base.path().join("arquivo");
        std::fs::write(&file, b"").unwrap();
        assert_eq!(diary_readable(Some(&file), Some(base.path())), Err("status_diary_unreadable"), "pasta que não abre");
    }

    fn route_state(script: Arc<Script>) -> Arc<AppState> {
        let mut state = AppState::new(crate::config::Config {
            listen: "127.0.0.1:0".parse().unwrap(),
            internal_secret: "fixture-internal".into(),
            auth_token: "fixture-owner".into(),
            log_path: None,
            trusted: crate::auth::TrustedHosts::parse("127.0.0.1"),
        });
        state.status = Arc::new(Status::with_collector(Arc::new(move |_: Arc<AppState>| script.clone() as Arc<dyn Collect>)));
        Arc::new(state)
    }

    fn get(path: &str, token: Option<&str>) -> Request {
        let mut builder = Request::builder().uri(path);
        if let Some(token) = token { builder = builder.header("authorization", format!("Bearer {token}")); }
        builder.body(Body::empty()).unwrap()
    }

    #[tokio::test]
    async fn status_route_owner_gets_c1_guest_is_refused_and_failure_is_reported_once() {
        let st = route_state(Script::new(vec![true, true, true]));
        let peer: SocketAddr = "127.0.0.1:0".parse().unwrap();

        let response = snapshot(State(st.clone()), ConnectInfo(peer), get("/api/status", Some("fixture-owner"))).await;
        assert_eq!(response.status(), StatusCode::OK);
        let raw = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let parsed: StatusSnapshot = serde_json::from_slice(&raw).expect("o corpo é o contrato C1");
        assert!(parsed.server.is_some(), "bloco lido sai");
        assert!(parsed.host.is_none(), "bloco que falha sai ausente");
        assert_eq!(st.status.hub.reported.load(Ordering::Relaxed), 1);

        let again = snapshot(State(st.clone()), ConnectInfo(peer), get("/api/status", Some("fixture-owner"))).await;
        assert_eq!(again.status(), StatusCode::OK);
        assert_eq!(st.status.hub.reported.load(Ordering::Relaxed), 1, "a mesma falha não vai ao diário de novo");

        let mut guest = get("/api/status", Some("guest-token"));
        guest.extensions_mut().insert(crate::share::caller::Caller::Guest(Arc::new(crate::share::caller::GuestGrant {
            token: "guest-token".into(), token_hash: String::new(), sessions: HashMap::new(), pair_roots: vec![], invite: true })));
        let refused = snapshot(State(st.clone()), ConnectInfo(peer), guest).await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        let raw = axum::body::to_bytes(refused.into_body(), usize::MAX).await.unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&raw).unwrap()["detail"]["code"], "status_owner_only");

        let mut guest_events = get("/api/status/events", Some("guest-token"));
        guest_events.extensions_mut().insert(crate::share::caller::Caller::Guest(Arc::new(crate::share::caller::GuestGrant {
            token: "guest-token".into(), token_hash: String::new(), sessions: HashMap::new(), pair_roots: vec![], invite: false })));
        assert_eq!(events(State(st.clone()), ConnectInfo(peer), guest_events).await.status(), StatusCode::FORBIDDEN);

        let anonymous = snapshot(State(st), ConnectInfo(peer), get("/api/status", None)).await;
        assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
    }
}
