//! Tela Status: `GET /api/status` (retrato) e `GET /api/status/events` (evento `status`), só do dono.
//! As leituras e a lista de atenção são do crate `hangar-status`; aqui ficam as rotas, o hub e a coleta
//! das fontes que só o servidor tem (lista, registro, peers, presença, atualização).
//!
//! O hub segue o `ListHub`: um produtor por servidor, ligado enquanto há assinante (a tela ou o ícone de saúde) e por
//! `STOP_GRACE` depois do último, para quem volta logo manter as séries. Com `?light=1`
//! (quem não mostra a tela) o retrato sai sem as séries longas das faixas e das partes; com `icon=1` junto (o ícone
//! fechado do celular), só com o que o ícone lê. Servidor e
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
use axum::extract::{ConnectInfo, Path as UrlPath, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use bytes::Bytes;
use chrono::{DateTime, SecondsFormat, Utc};
use futures_util::future::BoxFuture;
use hangar_api::session::SessionRow;
use hangar_api::status::{
    BandPoint, ConnectState, ExitsBlock, HostBlock, LeftoversBlock, Machine, MachineState, NamedUse, OutsideBlock, Part, PcBlock,
    ServerBlock, SessionsBlock, Severity, SlowBlock, StatusSnapshot, UpdateBlock, UpdateResult,
};
use hangar_status::history::{BAND_POINTS, Ring, SESSION_POINTS, Series};
use hangar_status::leftovers::MuxSession;
use hangar_status::process::ProcessSampler;
use hangar_status::sessions::{Children, ProcessGroup, QueueWait, Root, SharedPool};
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
/// Sem novidade para o ícone, o retrato dele sai neste passo: metade do prazo em que o cliente o dá por vencido.
const ICON_EVERY: Duration = Duration::from_secs(15);
/// Quanto a borda de um anel anda para não esperar o passo, em meios pontos (5 pontos).
const RING_JUMP: f64 = 10.0;
/// Envio preso por 30 s fecha a conexão, como na lista.
const SEND_TIMEOUT: Duration = Duration::from_secs(30);
/// Sem assinante, o produtor espera isto antes de parar: a troca leve↔completo e o `GET` seguido do SSE soltam
/// e reassinam em seguida, e parar ali zeraria as séries.
const STOP_GRACE: Duration = Duration::from_secs(30);
/// Quanto o `GET` espera o primeiro retrato quando o produtor estava parado (peers levam até 3 s).
const FIRST_WAIT: Duration = Duration::from_secs(20);
const PEER_TIMEOUT: Duration = Duration::from_secs(3);
/// O repasse do retrato de outra máquina: o primeiro retrato dela (FIRST_WAIT) e a rede.
const PEER_WAIT: Duration = Duration::from_secs(25);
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

/// Quanto do retrato o cliente pede: a tela, quem não a mostra e o ícone fechado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Level { Full, Light, Icon }

/// O retrato publicado, em JSON pronto: inteiro, leve (sem `pc.cpu_history` nem a série de cada parte) e do ícone.
#[derive(Clone)]
pub(crate) struct Frames { full: Arc<str>, light: Arc<str>, icon: Arc<str>, shown: Arc<IconShown> }

/// O que se vê no ícone fechado, sem a hora nem os detalhes que ele não lê.
struct IconShown {
    attention: Vec<(Severity, String)>,
    machines: Option<Vec<Machine>>,
    /// Memória e CPU, nas bordas em que os anéis param.
    rings: Option<[[f64; 3]; 2]>,
    hot: bool,
}

impl IconShown {
    fn of(icon: &StatusSnapshot) -> Self {
        use hangar_status::attention::{MEM_WARN_PCT, memory_pct};
        let host = icon.host.as_ref();
        Self {
            attention: icon.attention.iter().map(|a| (a.severity, a.code.clone())).collect(),
            machines: icon.machines.clone(),
            rings: host.filter(|host| host.mem_total > 0).map(|host| {
                let total = host.mem_total as f64;
                match &icon.pc {
                    Some(pc) => {
                        let shares = [pc.hangar, pc.agents, pc.rest];
                        [ring(shares.map(|s| s.rss_bytes as f64 / total)), ring(shares.map(|s| s.cpu_pct.unwrap_or(0.0) / 100.0))]
                    }
                    None => [ring([0.0, 0.0, memory_pct(host) / 100.0]), ring([0.0, 0.0, host.cpu_pct.unwrap_or(0.0) / 100.0])],
                }
            }),
            // O brilho amarelo usa o mesmo limite para memória e CPU (`HEALTH_WARN_PCT` do core).
            hot: host.is_some_and(|host| memory_pct(host) >= MEM_WARN_PCT || host.cpu_pct.is_some_and(|cpu| cpu >= MEM_WARN_PCT)),
        }
    }

    /// O enviado ainda serve no lugar de `next`: os anéis andam a cada leitura, e só um salto deles tem pressa.
    fn holds(&self, next: &Self) -> bool {
        let still = match (&self.rings, &next.rings) {
            (Some(before), Some(now)) => before.iter().flatten().zip(now.iter().flatten()).all(|(a, b)| (a - b).abs() < RING_JUMP),
            (before, now) => before.is_none() && now.is_none(),
        };
        still && self.hot == next.hot && self.attention == next.attention && self.machines == next.machines
    }
}

/// As bordas acumuladas das três faixas em passos de 0,5 %, a mesma conta do `fitBands` do core.
fn ring(parts: [f64; 3]) -> [f64; 3] {
    let clean = parts.map(|part| if part.is_finite() { part.max(0.0) } else { 0.0 });
    let turn = clean.iter().sum::<f64>().max(1.0);
    let mut end = 0.0;
    clean.map(|part| {
        end += part / turn;
        (end * 200.0).round()
    })
}

/// Só o que o ícone fechado lê. Os aparelhos (`app:`) saem: ele não os conta entre as máquinas.
fn icon_of(snapshot: &StatusSnapshot) -> StatusSnapshot {
    StatusSnapshot {
        generated_at: snapshot.generated_at.clone(),
        machines: snapshot.machines.as_ref().map(|list| list.iter().filter(|m| !m.id.starts_with("app:"))
            .map(|m| Machine { down_since: None, latency_ms: None, server_version: None, app: None, ..m.clone() }).collect()),
        host: snapshot.host.clone(),
        pc: snapshot.pc.as_ref().map(|pc| PcBlock { hangar: pc.hangar, agents: pc.agents, rest: pc.rest,
            hangar_parts: Vec::new(), rest_top: Vec::new(), cpu_history: Vec::new() }),
        attention: snapshot.attention.clone(),
        ..StatusSnapshot::default()
    }
}

impl Frames {
    /// `full` é o `snapshot` já serializado.
    fn of(full: String, snapshot: &StatusSnapshot) -> serde_json::Result<Self> {
        let full: Arc<str> = full.into();
        let icon = icon_of(snapshot);
        let (shown, icon) = (Arc::new(IconShown::of(&icon)), serde_json::to_string(&icon)?.into());
        let Some(pc) = &snapshot.pc else { return Ok(Self { light: full.clone(), full, icon, shown }) };
        let mut light = snapshot.clone();
        light.pc = Some(PcBlock { cpu_history: Vec::new(),
            hangar_parts: pc.hangar_parts.iter().map(|part| Part { cpu_series: Vec::new(), ..part.clone() }).collect(), ..pc.clone() });
        Ok(Self { full, light: serde_json::to_string(&light)?.into(), icon, shown })
    }

    fn pick(&self, level: Level) -> Arc<str> {
        match level {
            Level::Full => self.full.clone(),
            Level::Light => self.light.clone(),
            Level::Icon => self.icon.clone(),
        }
    }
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

/// Uma tela aberta (ou um `GET` esperando o retrato); solta a contagem ao cair.
pub(crate) struct Subscription { hub: Arc<Hub>, rx: watch::Receiver<Option<Frames>>, level: Level }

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
        let level = self.level;
        self.rx.wait_for(Option::is_some).await.ok().and_then(|current| current.as_ref().map(|frames| frames.pick(level)))
    }

    fn current(&mut self) -> Option<Frames> { self.rx.borrow_and_update().clone() }
}

impl Hub {
    pub(crate) fn subscribe(self: &Arc<Self>, make: impl FnOnce() -> Arc<dyn Collect>, report: Report, level: Level) -> Subscription {
        let start = {
            let mut refs = lock(&self.refs);
            refs.subscribers += 1;
            !std::mem::replace(&mut refs.running, true)
        };
        if start { tokio::spawn(supervise(self.clone(), make(), report)); } else { self.back.notify_one(); }
        Subscription { hub: self.clone(), rx: self.tx.subscribe(), level }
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

    fn subscribe(&self, st: &Arc<AppState>, level: Level) -> Subscription {
        let diag = st.diag.clone();
        let report: Report = Arc::new(move |block, code| {
            diag.report_episode("rust.status_bloco_falhou", block, code, "bloco da tela Status sem leitura", json!({}), true);
        });
        let (make, st) = (self.make.clone(), st.clone());
        self.hub.subscribe(move || make(st), report, level)
    }
}

/// `?light=1`: o cliente não está com a tela de Status aberta; `icon=1` junto: só o ícone fechado. O cliente manda os
/// dois porque servidor antigo ignora o segundo e responde o leve.
fn wanted_level(req: &Request) -> Level {
    let asks = |on: [&str; 2]| req.uri().query().is_some_and(|query| query.split('&').any(|pair| on.contains(&pair)));
    match (asks(["light=1", "light=true"]), asks(["icon=1", "icon=true"])) {
        (false, _) => Level::Full,
        (true, false) => Level::Light,
        (true, true) => Level::Icon,
    }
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
    let level = wanted_level(&req);
    let mut response = match admit(&st, peer, &req).await {
        Err(response) => response,
        Ok(()) => {
            let mut subscription = st.status.subscribe(&st, level);
            match tokio::time::timeout(FIRST_WAIT, subscription.first()).await {
                Ok(Some(json)) => json_no_store(json.to_string()),
                _ => crate::session_write::detail(StatusCode::SERVICE_UNAVAILABLE, "status_unavailable",
                    "o retrato do status não ficou pronto", json!({})),
            }
        }
    };
    cors(&headers, response.headers_mut());
    response
}

/// `GET /api/status/peer/{id}`: o retrato de outra máquina do `peers.json`, pedido por esta (o cliente não sabe qual
/// servidor dele é cada máquina da lista). Repassa o `?light=1`; nunca a lista inteira, só a máquina pedida.
pub async fn peer(State(st): State<Arc<AppState>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, UrlPath(id): UrlPath<String>,
    req: Request) -> Response {
    let headers = req.headers().clone();
    let path = if wanted_level(&req) == Level::Full { "/api/status" } else { "/api/status?light=1" };
    let mut response = match admit(&st, addr, &req).await {
        Err(response) => response,
        // A outra máquina pode esperar até FIRST_WAIT pelo primeiro retrato: o prazo de leitura comum (8 s) cortaria antes.
        Ok(()) => match tokio::time::timeout(PEER_WAIT, st.peers.call_opening(&id, reqwest::Method::GET, path, None)).await {
            Ok(Ok(Some(body))) if answered_by(&body, &local_machine_id(&st)) => crate::session_write::detail(StatusCode::BAD_GATEWAY,
                "status_peer_identity", "quem respondeu pela máquina foi esta mesma", json!({})),
            Ok(Ok(Some(body))) => json_no_store(body.to_string()),
            Ok(Ok(None)) => peer_failed(None),
            Ok(Err(error)) => {
                if matches!(error, crate::groups::peers::PeerError::Refused { status: 401, .. }) { crate::machine_peers::connect_route::relink(&st, &id, true); }
                peer_failed(Some(&error))
            }
            Err(_) => crate::session_write::detail(StatusCode::BAD_GATEWAY, "status_peer_unreachable",
                "a máquina não mandou o status", json!({"cause": "peer_timeout"})),
        },
    };
    cors(&headers, response.headers_mut());
    response
}

/// O id desta máquina no bloco `machines`: o do servidor, ou o nome do host sem `CP_SERVER_ID`.
fn local_machine_id(st: &AppState) -> String {
    Some(st.current_server_id()).filter(|id| !id.is_empty()).or_else(sysinfo::System::host_name).unwrap_or_default()
}

/// O retrato que voltou se diz desta máquina: o `peers.json` aponta a outra para cá (loopback), e o retrato dela
/// apareceria com o nome da outra, somando os problemas daqui em dobro no ícone.
fn answered_by(body: &Value, own: &str) -> bool {
    body["machines"].as_array().into_iter().flatten()
        .any(|m| m["this_machine"].as_bool() == Some(true) && m["id"].as_str() == Some(own))
}

/// O retrato em JSON, nunca guardado em cache.
fn json_no_store(body: String) -> Response {
    let mut response = Response::new(Body::from(body));
    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// Máquina fora do `peers.json` é 404; o resto (fora do ar, recusa, versão sem a tela) é 502 com o código da falha.
fn peer_failed(error: Option<&crate::groups::peers::PeerError>) -> Response {
    use crate::groups::peers::PeerError;
    match error {
        Some(PeerError::Unknown) => crate::session_write::detail(StatusCode::NOT_FOUND, "status_peer_unknown",
            "a máquina não está no peers.json", json!({})),
        Some(PeerError::Refused { status, .. }) => crate::session_write::detail(StatusCode::BAD_GATEWAY, "status_peer_refused",
            "a máquina recusou o pedido do status", json!({"status": status})),
        other => crate::session_write::detail(StatusCode::BAD_GATEWAY, "status_peer_unreachable",
            "a máquina não mandou o status", json!({"cause": other.map_or("peer_empty", |e| e.code())})),
    }
}

/// `GET /api/status/events`: `status` a cada retrato novo (no nível do ícone, a cada `ICON_EVERY` ou na hora em
/// que `IconShown::holds` nega), `ping` a cada 10 s.
pub async fn events(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    let level = wanted_level(&req);
    if let Err(mut response) = admit(&st, peer, &req).await {
        cors(&headers, response.headers_mut());
        return response;
    }
    let (tx, rx) = mpsc::channel::<Bytes>(16);
    tokio::spawn(client_loop(st.status.subscribe(&st, level), tx));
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
    // No nível do ícone: o que ele mostra e quando saiu; e até quando o retrato sem pressa espera.
    let mut sent: Option<(Arc<IconShown>, tokio::time::Instant)> = None;
    let mut held: Option<tokio::time::Instant> = None;
    loop {
        if std::mem::take(&mut fresh) && let Some(frames) = subscription.current() {
            let now = tokio::time::Instant::now();
            held = sent.as_ref().filter(|(shown, _)| shown.holds(&frames.shown)).map(|(_, at)| *at + ICON_EVERY).filter(|until| now < *until);
            if held.is_none() {
                if subscription.level == Level::Icon { sent = Some((frames.shown.clone(), now)); }
                if !push(&out, sse_frame("status", &frames.pick(subscription.level), None)).await { return; }
            }
        }
        tokio::select! {
            () = out.closed() => return,
            _ = ping.tick() => if !push(&out, ping_frame()).await { return },
            _ = comment.tick() => if !push(&out, comment_frame()).await { return },
            () = tokio::time::sleep_until(held.unwrap_or(start)), if held.is_some() => { held = None; fresh = true; }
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
        // `running` do supervisor é a supervisão ligada pela pessoa; `enabled`, os dois filhos de pé. O erro só conta
        // com a máquina ligada ao Connect: a porta 8768 ocupada sem ligação não atrapalha ninguém.
        let supervisor = &self.st.connect_supervisor;
        let mut connect = supervisor.status();
        if !supervisor.linked_hint() { connect.error = None; }
        let keyring_locked = match self.st.hub.keyring.current() {
            crate::keyring::KeyringState::Locked => Some(true),
            crate::keyring::KeyringState::Unlocked => Some(false),
            crate::keyring::KeyringState::Absent => None,
        };
        OutsideBlock { connect: Some(ConnectState { enabled: connect.running, running: connect.enabled, error: connect.error, stage: connect.stage }),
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
            let mut pools = HashMap::new();
            sidecar_roots(&hangar, &mut headless, &mut bound, &mut pools);
            let pools: Vec<SharedPool> = pools.into_values().collect();
            prewarm_canos(&hangar.join("prewarm"), &mut bound);
            bound.extend(crate::runtime::codex_pool::pool_record_pids(&hangar.join("codex-sessions")));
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
            pool_environ(system, &children, &pools);
            let counted = roots.map(|mut roots| {
                // Depois dos panes: as raízes das sessões sem terminal e o app-server do Codex com terminal.
                for (name, list) in headless { roots.entry(name).or_default().extend(list); }
                let facts = hangar_status::sessions::Facts { rows: &all, created: &created, pids: &roots,
                    tmux_server: tmux_server(system, &pane_pids), children: &children, pools: &pools, queues: &queues,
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
        let this_id = local_machine_id(&self.st);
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
    // Sem as threads: ninguém as usa, e o sysinfo mantinha um arquivo aberto e uma leitura por thread da máquina.
    let kind = sysinfo::ProcessRefreshKind::nothing().with_cpu().with_memory().with_user(sysinfo::UpdateKind::OnlyIfNotSet)
        .without_tasks();
    system.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, kind);
    // Junto dos processos: a CPU da máquina na mesma janela que a deles.
    system.refresh_cpu_usage();
}

/// Algumas rodadas: tempo de sobra para o `exec` de quem foi lido logo depois do `fork`.
const ENVIRON_YOUNG_SECS: u64 = 60;

/// O ambiente dos processos abaixo dos canos dos pools, no caminho que `pooled_roots` faz: é a chave nele que
/// leva cada comando à sessão dele. Nível por nível, só de quem ainda não mostrou a chave de uma sessão do pool;
/// quem a mostrou para a descida. O processo novo é relido a cada rodada (lido entre o `fork` e o `exec`, ele
/// ainda tem o ambiente do app-server); o antigo, só uma vez. Ler o de todos custaria uma leitura por processo da
/// máquina a cada rodada. No Linux a releitura também move a base da CPU
/// desses processos para logo depois da rodada, um atraso desprezível perto do intervalo entre elas.
fn pool_environ(system: &mut sysinfo::System, children: &Children, pools: &[SharedPool]) {
    use hangar_status::sessions::{ProcessReading, kids};
    let fresh = sysinfo::ProcessRefreshKind::nothing().with_environ(sysinfo::UpdateKind::Always);
    let once = sysinfo::ProcessRefreshKind::nothing().with_environ(sysinfo::UpdateKind::OnlyIfNotSet);
    let canos = pools.iter().filter(|pool| system.process(sysinfo::Pid::from_u32(pool.cano))
        .is_some_and(|process| hangar_status::leftovers::is_cano(&process.name().to_string_lossy())));
    let canos: Vec<&SharedPool> = canos.collect();
    for pool in canos {
        let owned = |system: &sysinfo::System, pid: u32| system.session_key(pid).is_some_and(|key| pool.sessions.contains_key(&key));
        let mut visited = HashSet::new();
        let mut level: Vec<u32> = kids(children, pool.cano).collect();
        while !level.is_empty() {
            level.retain(|pid| visited.insert(*pid) && !owned(system, *pid));
            let (young, old): (Vec<sysinfo::Pid>, Vec<sysinfo::Pid>) = level.iter().copied().map(sysinfo::Pid::from_u32)
                .partition(|pid| system.process(*pid).is_some_and(|process| process.run_time() < ENVIRON_YOUNG_SECS));
            system.refresh_processes_specifics(sysinfo::ProcessesToUpdate::Some(&young), false, fresh);
            system.refresh_processes_specifics(sysinfo::ProcessesToUpdate::Some(&old), false, once);
            level = level.into_iter().filter(|pid| !owned(system, *pid)).flat_map(|pid| kids(children, pid)).collect();
        }
    }
}

fn children_of(system: &sysinfo::System) -> Children {
    crate::list::procs::children_map(system.processes().iter().filter(|(_, process)| process.thread_kind().is_none())
        .map(|(pid, process)| (i64::from(pid.as_u32()), process.parent().map_or(0, |parent| i64::from(parent.as_u32())), process.start_time()))
        .collect())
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

/// Raízes das sessões sem terminal e os canos ligados, pelos sidecars do Claude e do Codex. O cano de um pool
/// compartilhado não é raiz de sessão nenhuma: vai a `pools`, com a chave de cada sessão dele.
fn sidecar_roots(hangar: &Path, roots: &mut HashMap<String, Vec<Root>>, bound: &mut HashSet<u32>, pools: &mut HashMap<u32, SharedPool>) {
    let mut problems = crate::list::discover::Problems::default();
    for (dir, provider) in [("claude-headless", "claude"), ("codex-sessions", "codex"), ("antigravity-sessions", "antigravity"), ("opencode-sessions", "opencode")] {
        let found = crate::list::discover_other::sidecars(&hangar.join(dir), "sidecar lido pela tela Status", &mut problems);
        for (_, meta) in found.iter() {
            let Some(name) = meta.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()) else { continue };
            let pid = |value: Option<&Value>| value.and_then(Value::as_u64).and_then(|p| u32::try_from(p).ok()).filter(|p| *p != 0);
            let list = roots.entry(name.to_owned()).or_default();
            let cano_meta = meta.get("cano");
            if let Some(cano) = pid(cano_meta.and_then(|cano| cano.get("pid"))) {
                bound.insert(cano);
                if cano_meta.is_some_and(crate::runtime::codex_pool::is_shared_cano) {
                    let pool = pools.entry(cano).or_insert_with(|| SharedPool { cano, sessions: HashMap::new() });
                    if let Some(key) = meta.get("key").and_then(Value::as_str).filter(|k| !k.is_empty()) {
                        pool.sessions.insert(key.to_owned(), name.to_owned());
                    }
                } else {
                    list.push(Root { pid: cano, group: Some(ProcessGroup::Cano) });
                }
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
mod tests;
