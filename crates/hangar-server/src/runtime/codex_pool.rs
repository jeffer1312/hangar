//! Pool compartilhado de `codex app-server --stdio` por conta Codex: multiplexa várias sessões
//! sem terminal sobre um único processo (`hangar-cano`), evitando o arranque frio e o handshake
//! `initialize` repetidos da segunda sessão em diante.
use super::cano::{CanoConnection, IoEvent, IoTasks, UI_CAPACITY, WireFrame};
use super::cano_reconnect::{Attempt, CanoLife, cano_life};
use super::codex_launch::Launch;
use super::process::{self, Cano, LaunchSpec, Liveness};
use super::protocol::{CanoBinding, CanoSnapshot, RuntimeError, WriteOutcome};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{Mutex as AsyncMutex, Notify, mpsc, oneshot, watch};
use tokio::time::Instant;

/// Prazo ocioso padrão após o último desligamento antes de encerrar o `hangar-cano` compartilhado.
pub const DEFAULT_IDLE_TTL: Duration = Duration::from_secs(60);

/// Campo gravado em `sidecar["cano"]` indicando que o cano pertence a um pool compartilhado.
pub const SHARED_POOL_FIELD: &str = "shared_pool";

/// Capacidade do canal de eventos por sessão anexada ao multiplexador.
const SESSION_EVENT_CAPACITY: usize = 256;

/// Tempo limite de entrega de um evento não descartável para uma sessão lenta, para que um ator
/// travado nunca congele as demais sessões do mesmo servidor compartilhado.
const RELIABLE_SEND_TIMEOUT: Duration = Duration::from_secs(5);

/// Desliga o pool compartilhado quando `HANGAR_CODEX_SHARED_POOL` é explicitamente falso.
pub fn enabled() -> bool {
    match std::env::var("HANGAR_CODEX_SHARED_POOL") {
        Ok(raw) => !matches!(raw.trim().to_ascii_lowercase().as_str(), "0" | "false" | "no" | "off"),
        Err(_) => true,
    }
}

/// Chave do pool gravada no `cano` do sidecar, se esta sessão usa um processo compartilhado.
pub fn shared_pool_key(cano: &Value) -> Option<&str> {
    cano.get(SHARED_POOL_FIELD).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// Verdadeiro quando o `cano` do sidecar pertence ao pool compartilhado e não pode ser morto por
/// uma única sessão.
pub fn is_shared_cano(cano: &Value) -> bool {
    shared_pool_key(cano).is_some()
}

/// Chave usada para provar identidade (`process::liveness`): a do pool se compartilhado, senão a da sessão.
pub fn cano_liveness_key<'a>(cano: &'a Value, session_key: &'a str) -> &'a str {
    shared_pool_key(cano).unwrap_or(session_key)
}

/// Coleta a thread principal e os subagentes persistidos no `metadata`/vista da sessão Codex.
pub fn known_threads_from_meta(meta: &Value) -> HashSet<String> {
    let mut threads = HashSet::new();
    if let Some(tid) = meta.get("thread_id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        threads.insert(tid.to_owned());
    }
    if let Some(saved) = meta.get("subagents_saved").and_then(Value::as_object) {
        for id in saved.keys().filter(|s| !s.is_empty()) {
            threads.insert(id.clone());
        }
    }
    threads
}

/// Pasta onde os registros persistidos de pools ativos sobrevivem a reinícios do `hangar-server`.
pub fn pools_dir(codex_dir: &Path) -> PathBuf {
    codex_dir.join("pools")
}

/// Caminho do registro de um pool específico (`<codex_dir>/pools/pool-<hex16>.json`).
pub fn record_path(codex_dir: &Path, cano_key: &str) -> PathBuf {
    pools_dir(codex_dir).join(format!("{cano_key}.json"))
}

/// Impressão determinística do ambiente da conta (inclui auth e Jev) para isolar sessões incompatíveis.
pub fn env_fingerprint(env: &BTreeMap<String, String>) -> String {
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    for (k, v) in env {
        if k == "HANGAR_CANO_KEY" {
            continue;
        }
        ctx.update(&(k.len() as u64).to_le_bytes());
        ctx.update(k.as_bytes());
        ctx.update(&(v.len() as u64).to_le_bytes());
        ctx.update(v.as_bytes());
    }
    hex_encode(ctx.finish().as_ref())
}

fn hex_encode(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Chave de agrupamento de um servidor `codex app-server` compartilhado.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PoolKey {
    pub account_home: PathBuf,
    pub codex_bin: PathBuf,
    pub extra_args: Vec<String>,
    pub env_fingerprint: String,
}

impl PoolKey {
    /// Identificador determinístico seguro para arquivo e `HANGAR_CANO_KEY` (`pool-<hex16>`).
    pub fn cano_key(&self) -> String {
        let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
        let push = |ctx: &mut ring::digest::Context, s: &str| {
            ctx.update(&(s.len() as u64).to_le_bytes());
            ctx.update(s.as_bytes());
        };
        push(&mut ctx, &self.account_home.to_string_lossy());
        push(&mut ctx, &self.codex_bin.to_string_lossy());
        ctx.update(&(self.extra_args.len() as u64).to_le_bytes());
        for arg in &self.extra_args {
            push(&mut ctx, arg);
        }
        push(&mut ctx, &self.env_fingerprint);
        let digest = ctx.finish();
        format!("pool-{}", hex_encode(&digest.as_ref()[..8]))
    }
}

/// Registro persistido em `<codex_dir>/pools/pool-<hex16>.json` para adoção após reinício do servidor.
#[derive(Clone, Serialize, Deserialize)]
pub struct PoolRecord {
    pub pool_key: String,
    pub key: PoolKey,
    pub cano: Cano,
}

fn save_record(codex_dir: &Path, record: &PoolRecord) -> Result<(), RuntimeError> {
    let dir = pools_dir(codex_dir);
    std::fs::create_dir_all(&dir)
        .map_err(|e| RuntimeError::new("codex_pool_io", &format!("pasta de pools inacessível: {:?}", e.kind())))?;
    let bytes = serde_json::to_vec(record)
        .map_err(|_| RuntimeError::new("codex_pool_json", "registro do pool não serializou"))?;
    super::queue::atomic_write(&record_path(codex_dir, &record.pool_key), &bytes)
        .map_err(|e| RuntimeError::new("codex_pool_io", &format!("registro do pool não gravado: {:?}", e.kind())))
}

fn load_record(codex_dir: &Path, cano_key: &str) -> Option<PoolRecord> {
    let raw = super::queue::read_replaced(&record_path(codex_dir, cano_key)).ok()?;
    serde_json::from_slice(&raw).ok()
}

fn remove_record(codex_dir: &Path, cano_key: &str) {
    let path = record_path(codex_dir, cano_key);
    if let Err(e) = std::fs::remove_file(&path) && e.kind() != std::io::ErrorKind::NotFound {
        tracing::warn!(pool_key = %cano_key, kind = ?e.kind(), "registro do pool não removido");
    }
}

/// PIDs dos canos registrados em `<codex_dir>/pools/pool-*.json` (protege pools aquecidos no Status).
pub fn pool_record_pids(codex_dir: &Path) -> Vec<u32> {
    let Ok(entries) = std::fs::read_dir(pools_dir(codex_dir)) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .filter_map(|path| super::queue::read_replaced(&path).ok())
        .filter_map(|raw| serde_json::from_slice::<PoolRecord>(&raw).ok())
        .filter_map(|rec| (rec.cano.pid != 0).then_some(rec.cano.pid))
        .collect()
}

/// Remove registros em `<codex_dir>/pools/pool-*.json` cuja chave não está em `live`.
pub fn prune_orphaned_records(codex_dir: &Path, live: &HashSet<String>) {
    let Ok(entries) = std::fs::read_dir(pools_dir(codex_dir)) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let keep = super::queue::read_replaced(&path)
            .ok()
            .and_then(|raw| serde_json::from_slice::<PoolRecord>(&raw).ok())
            .is_some_and(|rec| live.contains(&rec.pool_key));
        if !keep && let Err(e) = std::fs::remove_file(&path) && e.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!(path = %path.display(), kind = ?e.kind(), "registro órfão do pool não removido");
        }
    }
}

/// Fronteira de processo/transporte do pool, injetável em testes sem o binário real.
pub trait PoolBackend: Send + Sync {
    fn spawn<'a>(&'a self, spec: &'a LaunchSpec) -> BoxFuture<'a, Result<Cano, RuntimeError>>;
    fn connect<'a>(&'a self, binding: &'a CanoBinding) -> BoxFuture<'a, Result<CanoConnection, RuntimeError>>;
    fn liveness(&self, pid: u32, key: &str) -> Liveness;
    fn kill<'a>(&'a self, cano: &'a Cano, key: &'a str, dir: &'a Path) -> BoxFuture<'a, Result<(), RuntimeError>>;
}

/// Implementação real que fala com `process::spawn`/`kill` e `cano::connect`.
pub struct RealPoolBackend;

impl PoolBackend for RealPoolBackend {
    fn spawn<'a>(&'a self, spec: &'a LaunchSpec) -> BoxFuture<'a, Result<Cano, RuntimeError>> {
        Box::pin(async move {
            process::spawn(spec).await.map_err(|error| {
                let detail = match &error {
                    process::ProcessError::Spawn(detail) => detail.as_str(),
                    _ => "o processo compartilhado do Codex não subiu",
                };
                RuntimeError::new(error.code(), detail)
            })
        })
    }

    fn connect<'a>(&'a self, binding: &'a CanoBinding) -> BoxFuture<'a, Result<CanoConnection, RuntimeError>> {
        Box::pin(super::cano::connect(binding))
    }

    fn liveness(&self, pid: u32, key: &str) -> Liveness {
        process::liveness(pid, key)
    }

    fn kill<'a>(&'a self, cano: &'a Cano, key: &'a str, dir: &'a Path) -> BoxFuture<'a, Result<(), RuntimeError>> {
        Box::pin(async move {
            process::kill(cano, key, dir)
                .await
                .map_err(|e| RuntimeError::new(e.code(), "o processo compartilhado do Codex não encerrou"))
        })
    }
}

/// Filtra `pendentes` e `inflight["codex"]` do snapshot do cano compartilhado para uma sessão.
pub fn filter_snapshot(snapshot: &CanoSnapshot, owned_threads: &HashSet<String>) -> CanoSnapshot {
    let mut filtered = snapshot.clone();
    if owned_threads.is_empty() {
        filtered.pendentes.clear();
        filtered.inflight = json!({});
        return filtered;
    }
    filtered.pendentes.retain(|raw| {
        let Ok(value) = serde_json::from_str::<Value>(raw) else {
            return false;
        };
        let params = &value["params"];
        if let Some(tid) = params["threadId"].as_str() && owned_threads.contains(tid) {
            return true;
        }
        if let Some(tid) = params["thread"]["id"].as_str() && owned_threads.contains(tid) {
            return true;
        }
        if let Some(parent) = params["thread"]["parentThreadId"].as_str() && owned_threads.contains(parent) {
            return true;
        }
        false
    });
    if let Some(codex) = snapshot.inflight.get("codex").and_then(Value::as_object) {
        let kept: serde_json::Map<String, Value> = codex
            .iter()
            .filter(|(tid, _)| owned_threads.contains(*tid))
            .map(|(tid, val)| (tid.clone(), val.clone()))
            .collect();
        filtered.inflight = if kept.is_empty() { json!({}) } else { json!({"codex": kept}) };
    } else {
        filtered.inflight = json!({});
    }
    filtered
}

/// Resultado de `CodexSharedPool::acquire`.
pub struct AcquireOutcome {
    pub connection: PooledCodexConnection,
    pub cano: Cano,
    /// Verdadeiro quando a thread desta sessão ainda não estava carregada neste processo.
    pub fresh_thread: bool,
}

/// Conexão virtual de uma sessão Codex ao multiplexador do pool compartilhado.
pub struct PooledCodexConnection {
    snapshot: CanoSnapshot,
    session_id: u64,
    cmd_tx: mpsc::Sender<MuxCmd>,
    events_rx: Option<mpsc::Receiver<IoEvent>>,
    detached: bool,
}

impl PooledCodexConnection {
    pub fn snapshot(&self) -> &CanoSnapshot {
        &self.snapshot
    }

    /// Conecta esta sessão virtual ao mesmo contrato `IoTasks` esperado pelo `RuntimeActor`.
    pub fn start(mut self, _generation: u64, capacity: usize) -> IoTasks {
        self.detached = true;
        let session_id = self.session_id;
        let cmd_tx = self.cmd_tx.clone();
        let events = self.events_rx.take().expect("PooledCodexConnection::start só é chamado uma vez");
        let (writer, mut commands) = mpsc::channel::<WireFrame>(capacity.max(1));
        let (ui_writer, mut ui_commands) = mpsc::channel::<WireFrame>(UI_CAPACITY);
        let (stop, stop_rx) = watch::channel(false);
        let preserve = Arc::new(AtomicBool::new(false));
        let writer_preserve = preserve.clone();

        let reader_stop = stop_rx.clone();
        let reader_task = tokio::spawn(async move {
            let mut stop = reader_stop;
            let _ = stop.changed().await;
        });

        let writer_task = tokio::spawn(async move {
            let mut stop = stop_rx;
            let mut guard = DetachOnDrop {
                session_id,
                cmd_tx: cmd_tx.clone(),
                preserve: writer_preserve.clone(),
                armed: true,
            };
            loop {
                // A conversa sai sempre antes de pedidos efêmeros da UI, como em `cano.rs`.
                let frame = tokio::select! {
                    biased;
                    _ = stop.changed() => break,
                    Some(frame) = commands.recv() => frame,
                    Some(frame) = ui_commands.recv() => frame,
                    else => break,
                };
                if cmd_tx.send(MuxCmd::Write { session_id, frame }).await.is_err() {
                    break;
                }
            }
            guard.armed = false;
            let unsubscribe = !writer_preserve.load(Ordering::Acquire);
            let (done_tx, done_rx) = oneshot::channel();
            if cmd_tx.send(MuxCmd::Detach { session_id, unsubscribe, done: Some(done_tx) }).await.is_ok() {
                let _ = tokio::time::timeout(Duration::from_secs(5), done_rx).await;
            }
        });

        IoTasks {
            writer,
            ui_writer,
            events,
            stop,
            preserve_threads: Some(preserve),
            reader_task,
            writer_task,
        }
    }
}

impl Drop for PooledCodexConnection {
    fn drop(&mut self) {
        if self.detached {
            return;
        }
        self.detached = true;
        // Conexão solta antes de `.start()` (ex.: falha ao gravar sidecar) libera a lease sem descarregar thread.
        send_detach_fallback(&self.cmd_tx, self.session_id, false);
    }
}

struct DetachOnDrop {
    session_id: u64,
    cmd_tx: mpsc::Sender<MuxCmd>,
    preserve: Arc<AtomicBool>,
    armed: bool,
}

impl Drop for DetachOnDrop {
    fn drop(&mut self) {
        if self.armed {
            let unsubscribe = !self.preserve.load(Ordering::Acquire);
            send_detach_fallback(&self.cmd_tx, self.session_id, unsubscribe);
        }
    }
}

fn send_detach_fallback(cmd_tx: &mpsc::Sender<MuxCmd>, session_id: u64, unsubscribe: bool) {
    match cmd_tx.try_send(MuxCmd::Detach { session_id, unsubscribe, done: None }) {
        Ok(()) => {}
        Err(mpsc::error::TrySendError::Full(cmd)) => {
            let tx = cmd_tx.clone();
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    let _ = tx.send(cmd).await;
                });
            }
        }
        Err(mpsc::error::TrySendError::Closed(_)) => {}
    }
}

enum MuxCmd {
    Attach {
        known_threads: HashSet<String>,
        adopt_snapshot: bool,
        reply: oneshot::Sender<AttachReply>,
    },
    Write {
        session_id: u64,
        frame: WireFrame,
    },
    Detach {
        session_id: u64,
        unsubscribe: bool,
        done: Option<oneshot::Sender<()>>,
    },
    UnsubscribeThreads {
        threads: Vec<String>,
        done: oneshot::Sender<()>,
    },
    DrainNow {
        done: oneshot::Sender<()>,
    },
}

struct AttachReply {
    session_id: u64,
    snapshot: CanoSnapshot,
    events_rx: mpsc::Receiver<IoEvent>,
    was_unsubscribed: bool,
}

struct PoolSlot {
    slot_id: u64,
    cano: Cano,
    cano_key: String,
    adopted_from_disk: bool,
    leases: Arc<AtomicUsize>,
    dead: Arc<AtomicBool>,
    cmd_tx: mpsc::Sender<MuxCmd>,
}

struct PoolInner {
    slots: StdMutex<HashMap<PoolKey, Arc<PoolSlot>>>,
    opening: StdMutex<HashMap<PoolKey, Arc<AsyncMutex<()>>>>,
    idle_ttl: Duration,
    backend: Arc<dyn PoolBackend>,
    next_slot_id: AtomicU64,
    slot_exited: Arc<Notify>,
}

impl PoolInner {
    fn opening_lock(&self, key: &PoolKey) -> Arc<AsyncMutex<()>> {
        let mut map = self.opening.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() > 32 {
            map.retain(|_, lock| Arc::strong_count(lock) > 1);
        }
        map.entry(key.clone()).or_insert_with(|| Arc::new(AsyncMutex::new(()))).clone()
    }
}

/// Gerenciador de pools compartilhados `codex app-server` mantido no `RuntimeRegistry`.
pub struct CodexSharedPool {
    inner: Arc<PoolInner>,
}

impl Default for CodexSharedPool {
    fn default() -> Self {
        Self::new()
    }
}

impl CodexSharedPool {
    pub fn new() -> Self {
        Self::with_backend(DEFAULT_IDLE_TTL, Arc::new(RealPoolBackend))
    }

    pub fn with_backend(idle_ttl: Duration, backend: Arc<dyn PoolBackend>) -> Self {
        Self {
            inner: Arc::new(PoolInner {
                slots: StdMutex::new(HashMap::new()),
                opening: StdMutex::new(HashMap::new()),
                idle_ttl,
                backend,
                next_slot_id: AtomicU64::new(1),
                slot_exited: Arc::new(Notify::new()),
            }),
        }
    }

    fn opening_lock(&self, key: &PoolKey) -> Arc<AsyncMutex<()>> {
        self.inner.opening_lock(key)
    }

    /// Solicita `thread/unsubscribe` para descarregar threads específicas antes de um recarregamento,
    /// sem derrubar o processo compartilhado das outras sessões.
    pub async fn unsubscribe_threads(&self, key: &PoolKey, threads: &HashSet<String>) {
        let list: Vec<String> = threads.iter().filter(|t| !t.is_empty()).cloned().collect();
        if list.is_empty() {
            return;
        }
        let Some(slot) = self.live_slot(key) else {
            return;
        };
        let (done_tx, done_rx) = oneshot::channel();
        if slot.cmd_tx.send(MuxCmd::UnsubscribeThreads { threads: list, done: done_tx }).await.is_ok() {
            let _ = tokio::time::timeout(Duration::from_secs(3), done_rx).await;
        }
    }

    /// Adquire uma conexão virtual para a sessão: reutiliza slot vivo, adota processo sobrevivente
    /// gravado em `<codex_dir>/pools/pool-*.json`, ou sobe um único processo novo sob single-flight.
    pub async fn acquire(
        &self,
        key: PoolKey,
        launch: Launch,
        sidecar_dir: &Path,
        known_threads: &HashSet<String>,
        recorded_pid: Option<u32>,
        recorded_pool: Option<&str>,
    ) -> Result<AcquireOutcome, RuntimeError> {
        let lock = self.opening_lock(&key);
        let _guard = lock.lock().await;
        let cano_key = key.cano_key();

        if let Some(slot) = self.live_slot(&key) {
            let same_surviving = slot.adopted_from_disk
                && recorded_pool == Some(cano_key.as_str())
                && recorded_pid == Some(slot.cano.pid);
            if let Some((conn, was_unsubscribed)) = Self::attach_to_slot(&slot, known_threads, same_surviving).await {
                return Ok(AcquireOutcome {
                    connection: conn,
                    cano: slot.cano.clone(),
                    fresh_thread: !same_surviving || was_unsubscribed,
                });
            }
        }

        // Tenta adotar cano compartilhado sobrevivente de antes do reinício do servidor.
        if let Some(record) = self.adoptable_record(sidecar_dir, &cano_key, &key).await {
            let binding = CanoBinding {
                pid: record.cano.pid,
                escuta: record.cano.escuta.clone(),
                token: record.cano.token.clone(),
                versao: record.cano.versao,
            };
            match self.inner.backend.connect(&binding).await {
                Ok(conn) if conn.snapshot.saiu.is_none() => {
                    let slot = self.install_slot(key.clone(), record.cano.clone(), conn, sidecar_dir.to_owned(), true);
                    let same_surviving = recorded_pool == Some(cano_key.as_str()) && recorded_pid == Some(record.cano.pid);
                    if let Some((virtual_conn, was_unsubscribed)) = Self::attach_to_slot(&slot, known_threads, same_surviving).await {
                        return Ok(AcquireOutcome {
                            connection: virtual_conn,
                            cano: record.cano,
                            fresh_thread: !same_surviving || was_unsubscribed,
                        });
                    }
                }
                Ok(_) => {
                    let _ = self.inner.backend.kill(&record.cano, &cano_key, sidecar_dir).await;
                    let dir = sidecar_dir.to_owned();
                    let k = cano_key.clone();
                    let _ = tokio::task::spawn_blocking(move || remove_record(&dir, &k)).await;
                }
                Err(err) => {
                    tracing::info!(pool_key = %cano_key, code = %err.code, "pool compartilhado sobrevivente não atendeu; subindo novo");
                    let _ = self.inner.backend.kill(&record.cano, &cano_key, sidecar_dir).await;
                    let dir = sidecar_dir.to_owned();
                    let k = cano_key.clone();
                    let _ = tokio::task::spawn_blocking(move || remove_record(&dir, &k)).await;
                }
            }
        }

        // Sobe um novo processo compartilhado (cwd = CODEX_HOME).
        let account_home = key.account_home.clone();
        tokio::task::spawn_blocking(move || std::fs::create_dir_all(&account_home))
            .await
            .map_err(|_| RuntimeError::new("codex_pool_io", "falha ao preparar pasta da conta Codex"))?
            .map_err(|e| RuntimeError::new("codex_pool_io", &format!("pasta da conta Codex inacessível: {:?}", e.kind())))?;

        let spec = LaunchSpec {
            provider: process::Provider::Codex,
            key: cano_key.clone(),
            cwd: key.account_home.clone(),
            program: launch.program,
            env: launch.env.into_iter().collect(),
            sidecar_dir: sidecar_dir.to_owned(),
        };
        let mut cano = self.inner.backend.spawn(&spec).await?;
        cano.extra.insert(SHARED_POOL_FIELD.into(), json!(cano_key));
        let binding = CanoBinding {
            pid: cano.pid,
            escuta: cano.escuta.clone(),
            token: cano.token.clone(),
            versao: cano.versao,
        };
        let connection = match self.inner.backend.connect(&binding).await {
            Ok(conn) if conn.snapshot.saiu.is_none() => conn,
            Ok(_) => {
                let _ = self.inner.backend.kill(&cano, &cano_key, sidecar_dir).await;
                return Err(RuntimeError::new("cano_exited", "o processo compartilhado do Codex encerrou ao iniciar"));
            }
            Err(err) => {
                let _ = self.inner.backend.kill(&cano, &cano_key, sidecar_dir).await;
                return Err(err);
            }
        };
        let record = PoolRecord { pool_key: cano_key.clone(), key: key.clone(), cano: cano.clone() };
        let dir_owned = sidecar_dir.to_owned();
        if let Err(err) = tokio::task::spawn_blocking(move || save_record(&dir_owned, &record))
            .await
            .map_err(|_| RuntimeError::new("codex_pool_io", "falha ao gravar registro do pool"))?
        {
            let _ = self.inner.backend.kill(&cano, &cano_key, sidecar_dir).await;
            return Err(err);
        }

        let slot = self.install_slot(key, cano.clone(), connection, sidecar_dir.to_owned(), false);
        let (virtual_conn, _) = Self::attach_to_slot(&slot, known_threads, false)
            .await
            .ok_or_else(|| RuntimeError::new("codex_pool_closed", "multiplexador do pool encerrou ao anexar"))?;
        Ok(AcquireOutcome { connection: virtual_conn, cano, fresh_thread: true })
    }

    /// Coalesce a reconexão ao mesmo `hangar-cano` compartilhado após queda de socket (`cano_lost`).
    pub async fn reconnect_slot(
        &self,
        key: PoolKey,
        binding: CanoBinding,
        birth: Option<f64>,
        sidecar_dir: PathBuf,
        known_threads: HashSet<String>,
    ) -> Attempt {
        if binding.token.is_empty() || binding.escuta.is_empty() || binding.pid == 0 {
            return Attempt::Stopped(RuntimeError::new(
                "cano_binding_missing",
                "o vínculo do cano compartilhado desta vida não existe",
            ));
        }
        let cano_key = key.cano_key();
        let pid = binding.pid;
        let check_key = cano_key.clone();
        match tokio::task::spawn_blocking(move || cano_life(pid, &check_key, birth)).await {
            Err(_) | Ok(CanoLife::Unreadable) => {
                return Attempt::Retry(RuntimeError::new("cano_probe", "a leitura do processo do cano falhou"));
            }
            Ok(CanoLife::Gone) => {
                return Attempt::Gone(RuntimeError::new("cano_gone", "o cano compartilhado não está mais vivo"));
            }
            Ok(CanoLife::Unproven) => {
                return Attempt::Stopped(RuntimeError::new(
                    "lifecycle_process_birth_missing",
                    "o nascimento do cano compartilhado não é conhecido",
                ));
            }
            Ok(CanoLife::Same) => {}
        }

        let lock = self.opening_lock(&key);
        let _guard = lock.lock().await;

        if let Some(slot) = self.live_slot(&key) && slot.cano.pid == binding.pid {
            if let Some((conn, _)) = Self::attach_to_slot(&slot, &known_threads, true).await {
                return Attempt::Connected(super::actor::RuntimeConnection::PooledCodex(conn));
            }
        }

        let connection = match self.inner.backend.connect(&binding).await {
            Ok(conn) if conn.snapshot.saiu.is_none() => conn,
            Ok(_) => return Attempt::Gone(RuntimeError::new("cano_gone", "o cano compartilhado já encerrou")),
            Err(err) => return Attempt::Retry(err),
        };
        let loaded = {
            let dir = sidecar_dir.clone();
            let ck = cano_key.clone();
            tokio::task::spawn_blocking(move || load_record(&dir, &ck)).await.ok().flatten()
        };
        let cano = loaded.map(|r| r.cano).unwrap_or_else(|| {
            let mut extra = serde_json::Map::new();
            extra.insert(SHARED_POOL_FIELD.into(), json!(cano_key));
            if let Some(b) = birth {
                extra.insert("process_birth".into(), json!(b));
            }
            Cano { pid: binding.pid, escuta: binding.escuta.clone(), token: binding.token.clone(), ts: 0.0, versao: binding.versao, extra }
        });
        let slot = self.install_slot(key, cano, connection, sidecar_dir, true);
        match Self::attach_to_slot(&slot, &known_threads, true).await {
            Some((conn, _)) => Attempt::Connected(super::actor::RuntimeConnection::PooledCodex(conn)),
            None => Attempt::Retry(RuntimeError::new("codex_pool_closed", "multiplexador encerrou ao reconectar")),
        }
    }

    /// Encerra imediatamente slots aquecidos sem sessões ativas (0 leases) de uma conta sendo removida ou deslogada.
    pub async fn drain_account(&self, account_home: &Path, codex_dir: Option<&Path>) {
        let all_slots: Vec<(PoolKey, Arc<PoolSlot>)> = {
            let slots = self.inner.slots.lock().unwrap_or_else(|e| e.into_inner());
            slots.iter().map(|(k, s)| (k.clone(), s.clone())).collect()
        };
        let home_owned = account_home.to_owned();
        let (target, candidates) = tokio::task::spawn_blocking(move || {
            let target = crate::accounts::catalog::resolved(&home_owned);
            let matched: Vec<(PoolKey, Arc<PoolSlot>)> = all_slots
                .into_iter()
                .filter(|(k, _)| crate::accounts::catalog::resolved(&k.account_home) == target)
                .collect();
            (target, matched)
        })
        .await
        .unwrap_or_else(|_| (account_home.to_owned(), Vec::new()));
        let mut active_keys = HashSet::new();
        for (key, slot) in candidates {
            let lock = self.opening_lock(&key);
            let _guard = lock.lock().await;
            if slot.leases.load(Ordering::Acquire) > 0 {
                active_keys.insert(slot.cano_key.clone());
                continue;
            }
            {
                let mut slots = self.inner.slots.lock().unwrap_or_else(|e| e.into_inner());
                if slots.get(&key).is_some_and(|cur| cur.slot_id == slot.slot_id) {
                    slots.remove(&key);
                }
            }
            slot.dead.store(true, Ordering::Release);
            let (done_tx, done_rx) = oneshot::channel();
            if slot.cmd_tx.send(MuxCmd::DrainNow { done: done_tx }).await.is_ok() {
                let _ = tokio::time::timeout(Duration::from_secs(10), done_rx).await;
            } else if let Some(dir) = codex_dir {
                let _ = self.inner.backend.kill(&slot.cano, &slot.cano_key, dir).await;
                let dir_owned = dir.to_owned();
                let ck = slot.cano_key.clone();
                let _ = tokio::task::spawn_blocking(move || remove_record(&dir_owned, &ck)).await;
            }
        }
        // Limpa também registros em disco não adotados da conta (ex.: logo após reinício do servidor).
        if let Some(dir) = codex_dir {
            let pools = pools_dir(dir);
            let target_dir = target.clone();
            let records: Vec<PoolRecord> = tokio::task::spawn_blocking(move || {
                let Ok(entries) = std::fs::read_dir(&pools) else {
                    return Vec::new();
                };
                entries
                    .flatten()
                    .filter(|e| e.path().extension().is_some_and(|ext| ext == "json"))
                    .filter_map(|e| std::fs::read(e.path()).ok())
                    .filter_map(|raw| serde_json::from_slice::<PoolRecord>(&raw).ok())
                    .filter(|rec| crate::accounts::catalog::resolved(&rec.key.account_home) == target_dir)
                    .collect()
            })
            .await
            .unwrap_or_default();
            for record in records {
                if active_keys.contains(&record.pool_key) {
                    continue;
                }
                let lock = self.opening_lock(&record.key);
                let _guard = lock.lock().await;
                if self.live_slot(&record.key).is_some_and(|s| s.leases.load(Ordering::Acquire) > 0) {
                    continue;
                }
                let _ = self.inner.backend.kill(&record.cano, &record.pool_key, dir).await;
                let dir_owned = dir.to_owned();
                let pk = record.pool_key.clone();
                let _ = tokio::task::spawn_blocking(move || remove_record(&dir_owned, &pk)).await;
            }
        }
    }

    fn live_slot(&self, key: &PoolKey) -> Option<Arc<PoolSlot>> {
        let slots = self.inner.slots.lock().unwrap_or_else(|e| e.into_inner());
        slots.get(key).filter(|s| !s.dead.load(Ordering::Acquire)).cloned()
    }

    async fn adoptable_record(&self, codex_dir: &Path, cano_key: &str, expected: &PoolKey) -> Option<PoolRecord> {
        let dir = codex_dir.to_owned();
        let ck = cano_key.to_owned();
        let expected_key = expected.clone();
        let backend = self.inner.backend.clone();
        tokio::task::spawn_blocking(move || {
            let record = load_record(&dir, &ck)?;
            if record.pool_key != ck || record.key != expected_key {
                return None;
            }
            if backend.liveness(record.cano.pid, &ck) == Liveness::Ours {
                Some(record)
            } else {
                remove_record(&dir, &ck);
                None
            }
        })
        .await
        .ok()
        .flatten()
    }

    fn install_slot(
        &self,
        key: PoolKey,
        cano: Cano,
        connection: CanoConnection,
        sidecar_dir: PathBuf,
        adopted_from_disk: bool,
    ) -> Arc<PoolSlot> {
        let slot_id = self.inner.next_slot_id.fetch_add(1, Ordering::Relaxed);
        let cano_key = key.cano_key();
        let leases = Arc::new(AtomicUsize::new(0));
        let dead = Arc::new(AtomicBool::new(false));
        let (cmd_tx, cmd_rx) = mpsc::channel::<MuxCmd>(256);

        let slot = Arc::new(PoolSlot {
            slot_id,
            cano: cano.clone(),
            cano_key: cano_key.clone(),
            adopted_from_disk,
            leases: leases.clone(),
            dead: dead.clone(),
            cmd_tx,
        });
        {
            let mut slots = self.inner.slots.lock().unwrap_or_else(|e| e.into_inner());
            slots.insert(key.clone(), slot.clone());
        }

        let weak_pool = Arc::downgrade(&self.inner);
        let idle_ttl = self.inner.idle_ttl;
        let backend = self.inner.backend.clone();
        let slot_exited = self.inner.slot_exited.clone();
        tokio::spawn(run_mux(MuxContext {
            pool: weak_pool,
            key,
            slot_id,
            cano,
            cano_key,
            sidecar_dir,
            connection,
            cmd_rx,
            leases,
            dead,
            idle_ttl,
            backend,
            slot_exited,
        }));
        slot
    }

    async fn attach_to_slot(
        slot: &PoolSlot,
        known_threads: &HashSet<String>,
        adopt_snapshot: bool,
    ) -> Option<(PooledCodexConnection, bool)> {
        if slot.dead.load(Ordering::Acquire) {
            return None;
        }
        let (reply_tx, reply_rx) = oneshot::channel();
        slot.cmd_tx
            .send(MuxCmd::Attach {
                known_threads: known_threads.clone(),
                adopt_snapshot,
                reply: reply_tx,
            })
            .await
            .ok()?;
        let attached = reply_rx.await.ok()?;
        Some((
            PooledCodexConnection {
                snapshot: attached.snapshot,
                session_id: attached.session_id,
                cmd_tx: slot.cmd_tx.clone(),
                events_rx: Some(attached.events_rx),
                detached: false,
            },
            attached.was_unsubscribed,
        ))
    }
}

struct MuxContext {
    pool: Weak<PoolInner>,
    key: PoolKey,
    slot_id: u64,
    cano: Cano,
    cano_key: String,
    sidecar_dir: PathBuf,
    connection: CanoConnection,
    cmd_rx: mpsc::Receiver<MuxCmd>,
    leases: Arc<AtomicUsize>,
    dead: Arc<AtomicBool>,
    idle_ttl: Duration,
    backend: Arc<dyn PoolBackend>,
    slot_exited: Arc<Notify>,
}

struct SessionSlot {
    events_tx: mpsc::Sender<IoEvent>,
    root_thread: Option<String>,
    owned_threads: HashSet<String>,
}

struct PendingRpc {
    session_id: u64,
    orig_id: Value,
    method: String,
}

enum InitState {
    NotStarted,
    InFlight {
        mux_rpc_id: String,
        mux_op_id: String,
        waiters: Vec<(u64, Value)>,
    },
    Done(Value),
}

fn is_droppable_delta(method: &str) -> bool {
    matches!(
        method,
        "item/agentMessage/delta"
            | "item/reasoning/summaryTextDelta"
            | "item/reasoning/textDelta"
            | "item/commandExecution/outputDelta"
    )
}

fn req_id_key(id: &Value) -> String {
    match id {
        Value::String(s) => format!("s:{s}"),
        Value::Number(n) => format!("n:{n}"),
        other => other.to_string(),
    }
}

fn extract_thread_id<'a>(method: &str, params: &'a Value) -> Option<&'a str> {
    if let Some(tid) = params.get("threadId").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        return Some(tid);
    }
    if method == "thread/started" {
        if let Some(tid) = params.pointer("/thread/id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            return Some(tid);
        }
        if let Some(parent) = params.pointer("/thread/parentThreadId").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            return Some(parent);
        }
    }
    None
}

fn register_thread(
    thread_owners: &mut HashMap<String, u64>,
    sessions: &mut HashMap<u64, SessionSlot>,
    thread_id: &str,
    session_id: u64,
) {
    if thread_id.is_empty() {
        return;
    }
    if let Some(session) = sessions.get_mut(&session_id) {
        session.owned_threads.insert(thread_id.to_owned());
        thread_owners.insert(thread_id.to_owned(), session_id);
    }
}

fn register_collab_children(
    item: &Value,
    fallback_thread: Option<&str>,
    thread_owners: &mut HashMap<String, u64>,
    sessions: &mut HashMap<u64, SessionSlot>,
) {
    let kind = item.get("type").and_then(Value::as_str).unwrap_or("");
    if kind == "collabAgentToolCall" {
        let sender = item
            .get("senderThreadId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or(fallback_thread);
        let Some(owner) = sender.and_then(|t| thread_owners.get(t).copied()) else {
            return;
        };
        if let Some(receivers) = item.get("receiverThreadIds").and_then(Value::as_array) {
            for id in receivers.iter().filter_map(Value::as_str) {
                register_thread(thread_owners, sessions, id, owner);
            }
        }
        if let Some(states) = item.get("agentsStates").and_then(Value::as_object) {
            for id in states.keys() {
                register_thread(thread_owners, sessions, id, owner);
            }
        }
    } else if kind == "subAgentActivity"
        && let Some(owner) = fallback_thread.and_then(|t| thread_owners.get(t).copied())
        && let Some(child) = item.get("agentThreadId").and_then(Value::as_str)
    {
        register_thread(thread_owners, sessions, child, owner);
    }
}

fn scan_turns_for_subagents(
    turns: &[Value],
    root_thread: &str,
    thread_owners: &mut HashMap<String, u64>,
    sessions: &mut HashMap<u64, SessionSlot>,
) {
    for turn in turns {
        if let Some(items) = turn.get("items").and_then(Value::as_array) {
            for item in items {
                register_collab_children(item, Some(root_thread), thread_owners, sessions);
            }
        }
    }
}

async fn send_reliable(tx: &mpsc::Sender<IoEvent>, event: IoEvent, session_id: u64) {
    match tx.try_send(event) {
        Ok(()) => {}
        Err(mpsc::error::TrySendError::Full(event)) => {
            if tokio::time::timeout(RELIABLE_SEND_TIMEOUT, tx.send(event)).await.is_err() {
                tracing::warn!(session_id, "codex_pool: sessão lenta excedeu prazo de entrega de evento");
            }
        }
        Err(mpsc::error::TrySendError::Closed(_)) => {}
    }
}

async fn send_internal_frame(io: &IoTasks, seq: &mut u64, prefix: &str, frame: Value) -> bool {
    *seq += 1;
    let wf = WireFrame {
        operation_id: format!("{prefix}:{seq}"),
        frame,
        ephemeral: false,
        until: None,
        guard: None,
    };
    match io.writer.try_send(wf) {
        Ok(()) => true,
        Err(mpsc::error::TrySendError::Full(wf)) => {
            if tokio::time::timeout(RELIABLE_SEND_TIMEOUT, io.writer.send(wf)).await.is_ok_and(|r| r.is_ok()) {
                true
            } else {
                tracing::warn!(prefix, "codex_pool: quadro interno excedeu prazo de escrita no cano");
                false
            }
        }
        Err(mpsc::error::TrySendError::Closed(_)) => false,
    }
}

fn remove_slot_if_current(pool: &Weak<PoolInner>, key: &PoolKey, slot_id: u64, dead: &AtomicBool) -> bool {
    dead.store(true, Ordering::Release);
    let Some(pool) = pool.upgrade() else {
        return true;
    };
    let mut slots = pool.slots.lock().unwrap_or_else(|e| e.into_inner());
    if slots.get(key).is_some_and(|cur| cur.slot_id == slot_id) {
        slots.remove(key);
        true
    } else {
        false
    }
}

async fn run_mux(ctx: MuxContext) {
    let MuxContext {
        pool,
        key,
        slot_id,
        cano,
        cano_key,
        sidecar_dir,
        connection,
        mut cmd_rx,
        leases,
        dead,
        idle_ttl,
        backend,
        slot_exited,
    } = ctx;

    let base_snapshot = connection.snapshot.clone();
    let mut cano_io = connection.start(1, 256);

    let mut next_session_id: u64 = 1;
    let mut seq: u64 = 0;
    let mut sessions: HashMap<u64, SessionSlot> = HashMap::new();
    let mut thread_owners: HashMap<String, u64> = HashMap::new();
    let mut unsubscribed_threads: HashSet<String> = HashSet::new();
    let mut pending_rpcs: HashMap<String, PendingRpc> = HashMap::new();
    let mut pending_ops: HashMap<String, (u64, String)> = HashMap::new();
    let mut pending_unsub_waiters: Vec<(HashSet<String>, oneshot::Sender<()>)> = Vec::new();
    let mut server_req_owners: HashMap<String, u64> = HashMap::new();
    let mut init_state = InitState::NotStarted;
    let mut idle_deadline: Option<Instant> = None;
    let mut idle_expiry_guard: Option<tokio::sync::OwnedMutexGuard<()>> = None;
    let mut kill_on_exit = false;
    let mut remove_record_on_exit = false;
    let mut drain_ack: Option<oneshot::Sender<()>> = None;

    loop {
        let sleep_fut = async {
            match idle_deadline {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending::<()>().await,
            }
        };

        tokio::select! {
            biased;
            cmd = cmd_rx.recv() => {
                let Some(cmd) = cmd else { break };
                match cmd {
                    MuxCmd::Attach { known_threads, adopt_snapshot, reply } => {
                        if dead.load(Ordering::Acquire) {
                            continue;
                        }
                        idle_deadline = None;
                        let session_id = next_session_id;
                        next_session_id += 1;
                        let (events_tx, events_rx) = mpsc::channel(SESSION_EVENT_CAPACITY);
                        let was_unsubscribed = known_threads.iter().any(|tid| unsubscribed_threads.contains(tid));
                        let mut slot = SessionSlot {
                            events_tx,
                            root_thread: None,
                            owned_threads: HashSet::new(),
                        };
                        for tid in &known_threads {
                            if !tid.is_empty() {
                                unsubscribed_threads.remove(tid);
                                slot.owned_threads.insert(tid.clone());
                                thread_owners.insert(tid.clone(), session_id);
                            }
                        }
                        sessions.insert(session_id, slot);
                        leases.store(sessions.len(), Ordering::Release);
                        let snapshot = if adopt_snapshot && !was_unsubscribed {
                            filter_snapshot(&base_snapshot, &known_threads)
                        } else {
                            filter_snapshot(&base_snapshot, &HashSet::new())
                        };
                        for raw in &snapshot.pendentes {
                            if let Ok(value) = serde_json::from_str::<Value>(raw)
                                && let Some(id) = value.get("id").filter(|v| !v.is_null())
                            {
                                server_req_owners.insert(req_id_key(id), session_id);
                            }
                        }
                        if reply.send(AttachReply { session_id, snapshot, events_rx, was_unsubscribed }).is_err() {
                            if let Some(removed) = sessions.remove(&session_id) {
                                for tid in removed.owned_threads {
                                    if thread_owners.get(&tid) == Some(&session_id) {
                                        thread_owners.remove(&tid);
                                    }
                                }
                                server_req_owners.retain(|_, sid| *sid != session_id);
                                leases.store(sessions.len(), Ordering::Release);
                                if sessions.is_empty() {
                                    idle_deadline = Some(Instant::now() + idle_ttl);
                                }
                            }
                        }
                    }
                    MuxCmd::Write { session_id, mut frame } => {
                        let Some(session_tx) = sessions.get(&session_id).map(|s| s.events_tx.clone()) else {
                            continue;
                        };
                        let orig_op_id = frame.operation_id.clone();
                        let method = frame.frame.get("method").and_then(Value::as_str).map(str::to_owned);
                        let has_id = frame.frame.get("id").is_some_and(|v| !v.is_null());

                        match (method.as_deref(), has_id) {
                            (Some("initialize"), true) => {
                                let orig_id = frame.frame["id"].clone();
                                match &mut init_state {
                                    InitState::Done(cached) => {
                                        let cached = cached.clone();
                                        send_reliable(&session_tx, IoEvent::WriteAck { operation_id: orig_op_id, outcome: WriteOutcome::Written }, session_id).await;
                                        send_reliable(&session_tx, IoEvent::Line(json!({"id": orig_id, "result": cached})), session_id).await;
                                    }
                                    InitState::InFlight { waiters, .. } => {
                                        waiters.push((session_id, orig_id));
                                        send_reliable(&session_tx, IoEvent::WriteAck { operation_id: orig_op_id, outcome: WriteOutcome::Written }, session_id).await;
                                    }
                                    InitState::NotStarted => {
                                        seq += 1;
                                        let mux_rpc_id = format!("mux:init:{seq}");
                                        let mux_op_id = format!("muxop:{session_id}:{seq}");
                                        frame.frame["id"] = Value::String(mux_rpc_id.clone());
                                        frame.operation_id = mux_op_id.clone();
                                        pending_ops.insert(mux_op_id.clone(), (session_id, orig_op_id.clone()));
                                        init_state = InitState::InFlight {
                                            mux_rpc_id,
                                            mux_op_id: mux_op_id.clone(),
                                            waiters: vec![(session_id, orig_id)],
                                        };
                                        if cano_io.writer.send(frame).await.is_err() {
                                            pending_ops.remove(&mux_op_id);
                                            init_state = InitState::NotStarted;
                                            send_reliable(&session_tx, IoEvent::WriteAck { operation_id: orig_op_id, outcome: WriteOutcome::NotWritten }, session_id).await;
                                        }
                                    }
                                }
                            }
                            (Some("initialized"), false) => {
                                send_reliable(&session_tx, IoEvent::WriteAck { operation_id: orig_op_id, outcome: WriteOutcome::Written }, session_id).await;
                            }
                            (Some(method_name), true) => {
                                let orig_id = frame.frame["id"].clone();
                                if let Some(tid) = frame.frame.pointer("/params/threadId").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                                    unsubscribed_threads.remove(tid);
                                    register_thread(&mut thread_owners, &mut sessions, tid, session_id);
                                    if matches!(method_name, "thread/resume")
                                        && let Some(slot) = sessions.get_mut(&session_id)
                                    {
                                        slot.root_thread = Some(tid.to_owned());
                                    }
                                }
                                seq += 1;
                                let mux_rpc_id = format!("mux:{session_id}:{seq}");
                                let mux_op_id = format!("muxop:{session_id}:{seq}");
                                let ephemeral = frame.ephemeral;
                                pending_rpcs.insert(mux_rpc_id.clone(), PendingRpc {
                                    session_id,
                                    orig_id,
                                    method: method_name.to_owned(),
                                });
                                frame.frame["id"] = Value::String(mux_rpc_id.clone());
                                frame.operation_id = mux_op_id.clone();
                                if ephemeral {
                                    // `cano.rs` não emite WriteAck para quadros efêmeros da UI: envia direto em `ui_writer` sem reter `pending_ops`.
                                    if cano_io.ui_writer.try_send(frame).is_err() {
                                        pending_rpcs.remove(&mux_rpc_id);
                                    }
                                } else {
                                    pending_ops.insert(mux_op_id.clone(), (session_id, orig_op_id.clone()));
                                    if cano_io.writer.send(frame).await.is_err() {
                                        pending_rpcs.remove(&mux_rpc_id);
                                        pending_ops.remove(&mux_op_id);
                                        send_reliable(&session_tx, IoEvent::WriteAck { operation_id: orig_op_id, outcome: WriteOutcome::NotWritten }, session_id).await;
                                    }
                                }
                            }
                            (Some(_notification), false) => {
                                seq += 1;
                                let mux_op_id = format!("muxop:{session_id}:{seq}");
                                let ephemeral = frame.ephemeral;
                                frame.operation_id = mux_op_id.clone();
                                if ephemeral {
                                    let _ = cano_io.ui_writer.try_send(frame);
                                } else {
                                    pending_ops.insert(mux_op_id.clone(), (session_id, orig_op_id.clone()));
                                    if cano_io.writer.send(frame).await.is_err() {
                                        pending_ops.remove(&mux_op_id);
                                        send_reliable(&session_tx, IoEvent::WriteAck { operation_id: orig_op_id, outcome: WriteOutcome::NotWritten }, session_id).await;
                                    }
                                }
                            }
                            (None, true) => {
                                // Resposta do cliente para um pedido do servidor: preserva o `id` original do servidor.
                                if let Some(id) = frame.frame.get("id") {
                                    server_req_owners.remove(&req_id_key(id));
                                }
                                seq += 1;
                                let mux_op_id = format!("muxop:{session_id}:{seq}");
                                pending_ops.insert(mux_op_id.clone(), (session_id, orig_op_id.clone()));
                                frame.operation_id = mux_op_id.clone();
                                if cano_io.writer.send(frame).await.is_err() {
                                    pending_ops.remove(&mux_op_id);
                                    send_reliable(&session_tx, IoEvent::WriteAck { operation_id: orig_op_id, outcome: WriteOutcome::NotWritten }, session_id).await;
                                }
                            }
                            (None, false) => {
                                send_reliable(&session_tx, IoEvent::WriteAck { operation_id: orig_op_id, outcome: WriteOutcome::NotWritten }, session_id).await;
                            }
                        }
                    }
                    MuxCmd::Detach { session_id, unsubscribe, done } => {
                        if let Some(removed) = sessions.remove(&session_id) {
                            let mut unsub_threads: Vec<String> = Vec::new();
                            if let Some(root) = removed.root_thread.as_ref()
                                && thread_owners.get(root) == Some(&session_id)
                            {
                                unsub_threads.push(root.clone());
                            }
                            for tid in &removed.owned_threads {
                                if thread_owners.get(tid) == Some(&session_id) {
                                    thread_owners.remove(tid);
                                    if !unsub_threads.contains(tid) {
                                        unsub_threads.push(tid.clone());
                                    }
                                }
                            }
                            if unsubscribe {
                                for tid in unsub_threads {
                                    unsubscribed_threads.insert(tid.clone());
                                    seq += 1;
                                    let unsub_id = format!("mux:unsub:{seq}");
                                    let frame = json!({
                                        "jsonrpc": "2.0",
                                        "id": unsub_id,
                                        "method": "thread/unsubscribe",
                                        "params": { "threadId": tid }
                                    });
                                    let _ = send_internal_frame(&cano_io, &mut seq, "muxunsub", frame).await;
                                }
                            }
                            pending_rpcs.retain(|_, rpc| rpc.session_id != session_id);
                            pending_ops.retain(|_, (sid, _)| *sid != session_id);
                            server_req_owners.retain(|_, sid| *sid != session_id);
                            if let InitState::InFlight { waiters, .. } = &mut init_state {
                                waiters.retain(|(sid, _)| *sid != session_id);
                            }
                            leases.store(sessions.len(), Ordering::Release);
                            if sessions.is_empty() {
                                idle_deadline = Some(Instant::now() + idle_ttl);
                            }
                        }
                        if let Some(done) = done {
                            let _ = done.send(());
                        }
                    }
                    MuxCmd::UnsubscribeThreads { threads, done } => {
                        let mut waiting_ids = HashSet::new();
                        for tid in threads {
                            unsubscribed_threads.insert(tid.clone());
                            seq += 1;
                            let id = format!("mux:unsub:{seq}");
                            let frame = json!({
                                "jsonrpc": "2.0",
                                "id": id.clone(),
                                "method": "thread/unsubscribe",
                                "params": { "threadId": tid }
                            });
                            if send_internal_frame(&cano_io, &mut seq, "muxunsub", frame).await {
                                waiting_ids.insert(id);
                            }
                        }
                        if waiting_ids.is_empty() {
                            let _ = done.send(());
                        } else {
                            pending_unsub_waiters.push((waiting_ids, done));
                        }
                    }
                    MuxCmd::DrainNow { done } => {
                        dead.store(true, Ordering::Release);
                        kill_on_exit = true;
                        remove_record_on_exit = true;
                        drain_ack = Some(done);
                        break;
                    }
                }
            }
            event = cano_io.events.recv() => {
                match event {
                    Some(IoEvent::WriteAck { operation_id, outcome }) => {
                        let failed_init = matches!(
                            &init_state,
                            InitState::InFlight { mux_op_id, .. } if mux_op_id == &operation_id
                        ) && outcome != WriteOutcome::Written;
                        if let Some((sid, orig_op_id)) = pending_ops.remove(&operation_id)
                            && let Some(tx) = sessions.get(&sid).map(|s| s.events_tx.clone())
                        {
                            send_reliable(&tx, IoEvent::WriteAck { operation_id: orig_op_id, outcome }, sid).await;
                        }
                        if failed_init
                            && let InitState::InFlight { waiters, .. } = std::mem::replace(&mut init_state, InitState::NotStarted)
                        {
                            for (sid, orig_id) in waiters {
                                if let Some(tx) = sessions.get(&sid).map(|s| s.events_tx.clone()) {
                                    send_reliable(&tx, IoEvent::Line(json!({"id": orig_id, "error": {"code": -32000, "message": "initialize não escrito"}})), sid).await;
                                }
                            }
                        }
                    }
                    Some(IoEvent::WriteGuardAck { operation_id, outcome, error }) => {
                        if let Some((sid, orig_op_id)) = pending_ops.remove(&operation_id)
                            && let Some(tx) = sessions.get(&sid).map(|s| s.events_tx.clone())
                        {
                            send_reliable(&tx, IoEvent::WriteGuardAck { operation_id: orig_op_id, outcome, error }, sid).await;
                        }
                    }
                    Some(IoEvent::Stderr(text)) => {
                        for slot in sessions.values() {
                            let _ = slot.events_tx.try_send(IoEvent::Stderr(text.clone()));
                        }
                    }
                    Some(IoEvent::End { code }) => {
                        remove_slot_if_current(&pool, &key, slot_id, &dead);
                        if code.is_some() {
                            remove_record_on_exit = true;
                        }
                        for (sid, slot) in sessions.drain() {
                            send_reliable(&slot.events_tx, IoEvent::End { code }, sid).await;
                        }
                        leases.store(0, Ordering::Release);
                        break;
                    }
                    None => {
                        // Queda de socket sem `cano_saiu`: remove slot em memória mas preserva o
                        // registro em disco para `reconnect_slot` religar ao mesmo cano.
                        remove_slot_if_current(&pool, &key, slot_id, &dead);
                        sessions.clear();
                        leases.store(0, Ordering::Release);
                        break;
                    }
                    Some(IoEvent::Line(mut line)) => {
                        let has_method = line.get("method").and_then(Value::as_str).is_some();
                        let has_id = line.get("id").is_some_and(|v| !v.is_null());

                        if !has_method && has_id {
                            // Resposta a pedido RPC do cliente.
                            let id_str = line["id"].as_str().map(str::to_owned);
                            if let Some(id_str) = id_str {
                                if matches!(&init_state, InitState::InFlight { mux_rpc_id, .. } if mux_rpc_id == &id_str) {
                                    let InitState::InFlight { waiters, .. } = std::mem::replace(&mut init_state, InitState::NotStarted) else {
                                        unreachable!()
                                    };
                                    let already = line.get("error").and_then(|e| e.get("message")).and_then(Value::as_str)
                                        .is_some_and(|m| m.to_ascii_lowercase().contains("already initialized"));
                                    if line.get("error").is_none_or(Value::is_null) || already {
                                        let cached = if already {
                                            json!({"userAgent": ""})
                                        } else {
                                            line.get("result").cloned().unwrap_or_else(|| json!({}))
                                        };
                                        if !already {
                                            let _ = send_internal_frame(
                                                &cano_io,
                                                &mut seq,
                                                "muxinit",
                                                json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}),
                                            ).await;
                                        }
                                        init_state = InitState::Done(cached.clone());
                                        for (sid, orig_id) in waiters {
                                            if let Some(tx) = sessions.get(&sid).map(|s| s.events_tx.clone()) {
                                                send_reliable(&tx, IoEvent::Line(json!({"id": orig_id, "result": cached.clone()})), sid).await;
                                            }
                                        }
                                    } else {
                                        let err = line["error"].clone();
                                        for (sid, orig_id) in waiters {
                                            if let Some(tx) = sessions.get(&sid).map(|s| s.events_tx.clone()) {
                                                send_reliable(&tx, IoEvent::Line(json!({"id": orig_id, "error": err.clone()})), sid).await;
                                            }
                                        }
                                    }
                                    continue;
                                }
                                if id_str.starts_with("mux:unsub:") {
                                    let mut idx = 0;
                                    while idx < pending_unsub_waiters.len() {
                                        pending_unsub_waiters[idx].0.remove(&id_str);
                                        if pending_unsub_waiters[idx].0.is_empty() {
                                            let (_, done) = pending_unsub_waiters.swap_remove(idx);
                                            let _ = done.send(());
                                        } else {
                                            idx += 1;
                                        }
                                    }
                                    continue;
                                }
                                if let Some(rpc) = pending_rpcs.remove(&id_str) {
                                    if line.get("error").is_none_or(Value::is_null)
                                        && matches!(rpc.method.as_str(), "thread/start" | "thread/resume")
                                        && let Some(tid) = line.pointer("/result/thread/id").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned)
                                    {
                                        unsubscribed_threads.remove(&tid);
                                        if rpc.method == "thread/start" {
                                            // `/clear` inicia uma conversa nova: descarrega todas as threads anteriores da sessão.
                                            let stale: Vec<String> = sessions
                                                .get(&rpc.session_id)
                                                .map(|s| {
                                                    s.owned_threads
                                                        .iter()
                                                        .filter(|prev| prev.as_str() != tid && thread_owners.get(*prev) == Some(&rpc.session_id))
                                                        .cloned()
                                                        .collect()
                                                })
                                                .unwrap_or_default();
                                            for prev in stale {
                                                thread_owners.remove(&prev);
                                                if let Some(slot) = sessions.get_mut(&rpc.session_id) {
                                                    slot.owned_threads.remove(&prev);
                                                }
                                                unsubscribed_threads.insert(prev.clone());
                                                seq += 1;
                                                let unsub_id = format!("mux:unsub:{seq}");
                                                let _ = send_internal_frame(
                                                    &cano_io,
                                                    &mut seq,
                                                    "muxunsub",
                                                    json!({
                                                        "jsonrpc": "2.0",
                                                        "id": unsub_id,
                                                        "method": "thread/unsubscribe",
                                                        "params": { "threadId": prev }
                                                    }),
                                                ).await;
                                            }
                                        }
                                        register_thread(&mut thread_owners, &mut sessions, &tid, rpc.session_id);
                                        if let Some(slot) = sessions.get_mut(&rpc.session_id) {
                                            slot.root_thread = Some(tid.clone());
                                        }
                                        if let Some(turns) = line.pointer("/result/thread/turns").and_then(Value::as_array) {
                                            scan_turns_for_subagents(turns, &tid, &mut thread_owners, &mut sessions);
                                        }
                                        if let Some(turns) = line.pointer("/result/initialTurnsPage/data").and_then(Value::as_array) {
                                            scan_turns_for_subagents(turns, &tid, &mut thread_owners, &mut sessions);
                                        }
                                    }
                                    line["id"] = rpc.orig_id;
                                    if let Some(tx) = sessions.get(&rpc.session_id).map(|s| s.events_tx.clone()) {
                                        send_reliable(&tx, IoEvent::Line(line), rpc.session_id).await;
                                    }
                                }
                            }
                        } else if has_method && has_id {
                            // Pedido iniciado pelo servidor (`app-server` -> cliente).
                            let method = line["method"].as_str().unwrap_or("").to_owned();
                            let req_id = line["id"].clone();
                            if method == "currentTime/read" {
                                let epoch = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
                                let _ = send_internal_frame(
                                    &cano_io,
                                    &mut seq,
                                    "muxtime",
                                    json!({"jsonrpc": "2.0", "id": req_id, "result": {"currentTimeAt": epoch}}),
                                ).await;
                                continue;
                            }
                            let tid = extract_thread_id(&method, &line["params"]).map(str::to_owned);
                            let owner = tid.as_deref().and_then(|t| thread_owners.get(t).copied());
                            if let Some(sid) = owner && let Some(tx) = sessions.get(&sid).map(|s| s.events_tx.clone()) {
                                server_req_owners.insert(req_id_key(&req_id), sid);
                                send_reliable(&tx, IoEvent::Line(line), sid).await;
                            } else {
                                // Thread desconhecida/desconectada: recusa imediatamente para não travar o servidor compartilhado.
                                let _ = send_internal_frame(
                                    &cano_io,
                                    &mut seq,
                                    "muxerr",
                                    json!({
                                        "jsonrpc": "2.0",
                                        "id": req_id,
                                        "error": {
                                            "code": -32601,
                                            "message": format!("thread desconhecida para {method}")
                                        }
                                    }),
                                ).await;
                            }
                        } else if has_method {
                            // Notificação do servidor.
                            let method = line["method"].as_str().unwrap_or("").to_owned();
                            let params = &line["params"];
                            // Rastreia descendência de subagentes antes de rotear.
                            if method == "thread/started" {
                                if let (Some(child), Some(parent)) = (
                                    params.pointer("/thread/id").and_then(Value::as_str).filter(|s| !s.is_empty()),
                                    params.pointer("/thread/parentThreadId").and_then(Value::as_str).filter(|s| !s.is_empty()),
                                ) && let Some(&owner) = thread_owners.get(parent)
                                {
                                    register_thread(&mut thread_owners, &mut sessions, child, owner);
                                }
                            } else if matches!(method.as_str(), "item/started" | "item/completed")
                                && let Some(item) = params.get("item")
                            {
                                let tid = params.get("threadId").and_then(Value::as_str);
                                register_collab_children(item, tid, &mut thread_owners, &mut sessions);
                            }

                            let tid = extract_thread_id(&method, params).map(str::to_owned);
                            let mut target_sid = tid.as_deref().and_then(|t| thread_owners.get(t).copied());
                            if method == "serverRequest/resolved"
                                && let Some(req_id) = params.get("requestId")
                            {
                                let from_req = server_req_owners.remove(&req_id_key(req_id));
                                if target_sid.is_none() {
                                    target_sid = from_req;
                                }
                            }
                            if let Some(sid) = target_sid {
                                if let Some(tx) = sessions.get(&sid).map(|s| s.events_tx.clone()) {
                                    if is_droppable_delta(&method) {
                                        let _ = tx.try_send(IoEvent::Line(line));
                                    } else {
                                        send_reliable(&tx, IoEvent::Line(line), sid).await;
                                    }
                                }
                            } else if tid.is_none() {
                                // Notificações globais da conta (`account/rateLimits/updated`, `account/updated`, avisos).
                                for slot in sessions.values() {
                                    let _ = slot.events_tx.try_send(IoEvent::Line(line.clone()));
                                }
                            }
                        }
                    }
                }
            }
            _ = sleep_fut => {
                // Serializa a limpeza ociosa com `acquire`/`reconnect`/`drain`: se alguém está abrindo esta
                // chave agora, adia a expiração em vez de matar um processo que pode ser adotado no mesmo instante.
                if let Some(pool_arc) = pool.upgrade() {
                    let opening = pool_arc.opening_lock(&key);
                    let Ok(open_guard) = opening.try_lock_owned() else {
                        idle_deadline = Some(Instant::now() + Duration::from_millis(50));
                        continue;
                    };
                    let mut slots = pool_arc.slots.lock().unwrap_or_else(|e| e.into_inner());
                    if !sessions.is_empty() || leases.load(Ordering::Acquire) > 0 {
                        idle_deadline = None;
                        continue;
                    }
                    if slots.get(&key).is_some_and(|cur| cur.slot_id == slot_id) {
                        slots.remove(&key);
                    }
                    dead.store(true, Ordering::Release);
                    drop(slots);
                    idle_expiry_guard = Some(open_guard);
                } else {
                    dead.store(true, Ordering::Release);
                }
                kill_on_exit = true;
                remove_record_on_exit = true;
                break;
            }
        }
    }

    dead.store(true, Ordering::Release);
    cano_io.stop().await;
    if kill_on_exit {
        if let Err(err) = backend.kill(&cano, &cano_key, &sidecar_dir).await {
            tracing::warn!(pool_key = %cano_key, code = %err.code, "cano compartilhado do Codex não encerrou na limpeza do pool");
        }
    }
    if remove_record_on_exit {
        let dir = sidecar_dir.clone();
        let ck = cano_key.clone();
        let _ = tokio::task::spawn_blocking(move || remove_record(&dir, &ck)).await;
    }
    drop(idle_expiry_guard);
    slot_exited.notify_waiters();
    if let Some(ack) = drain_ack {
        let _ = ack.send(());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    struct MockBackend {
        spawns: Arc<AtomicUsize>,
        kills: Arc<AtomicUsize>,
        connects: Arc<AtomicUsize>,
        alive_pids: Arc<StdMutex<HashSet<(u32, String)>>>,
        next_pid: Arc<AtomicU64>,
        snapshot_template: Arc<StdMutex<CanoSnapshot>>,
        connected_tx: mpsc::UnboundedSender<(u32, tokio::io::DuplexStream)>,
    }

    fn empty_snapshot(pid: u32) -> CanoSnapshot {
        CanoSnapshot {
            kind: "cano_snapshot".into(),
            versao: 2,
            pid,
            init: None,
            aberto: true,
            pendentes: vec![],
            ultimo_result: None,
            rate_limit: None,
            stderr_tail: vec![],
            saiu: None,
            inflight: json!({}),
        }
    }

    impl MockBackend {
        fn new() -> (Arc<Self>, mpsc::UnboundedReceiver<(u32, tokio::io::DuplexStream)>) {
            let (connected_tx, connected_rx) = mpsc::unbounded_channel();
            let backend = Arc::new(Self {
                spawns: Arc::new(AtomicUsize::new(0)),
                kills: Arc::new(AtomicUsize::new(0)),
                connects: Arc::new(AtomicUsize::new(0)),
                alive_pids: Arc::new(StdMutex::new(HashSet::new())),
                next_pid: Arc::new(AtomicU64::new(1000)),
                snapshot_template: Arc::new(StdMutex::new(empty_snapshot(1000))),
                connected_tx,
            });
            (backend, connected_rx)
        }
    }

    impl PoolBackend for MockBackend {
        fn spawn<'a>(&'a self, spec: &'a LaunchSpec) -> BoxFuture<'a, Result<Cano, RuntimeError>> {
            let key = spec.key.clone();
            Box::pin(async move {
                self.spawns.fetch_add(1, Ordering::SeqCst);
                let pid = self.next_pid.fetch_add(1, Ordering::SeqCst) as u32;
                self.alive_pids.lock().unwrap().insert((pid, key));
                Ok(Cano {
                    pid,
                    escuta: format!("mock:{pid}"),
                    token: "tok".into(),
                    ts: 1.0,
                    versao: 2,
                    extra: Default::default(),
                })
            })
        }

        fn connect<'a>(&'a self, binding: &'a CanoBinding) -> BoxFuture<'a, Result<CanoConnection, RuntimeError>> {
            let pid = binding.pid;
            Box::pin(async move {
                self.connects.fetch_add(1, Ordering::SeqCst);
                let mut snapshot = self.snapshot_template.lock().unwrap().clone();
                snapshot.pid = pid;
                let (client_side, server_side) = tokio::io::duplex(64 * 1024);
                let _ = self.connected_tx.send((pid, server_side));
                Ok(CanoConnection::from_stream(snapshot, client_side))
            })
        }

        fn liveness(&self, pid: u32, key: &str) -> Liveness {
            if self.alive_pids.lock().unwrap().contains(&(pid, key.to_owned())) {
                Liveness::Ours
            } else {
                Liveness::Dead
            }
        }

        fn kill<'a>(&'a self, cano: &'a Cano, key: &'a str, _dir: &'a Path) -> BoxFuture<'a, Result<(), RuntimeError>> {
            let pid = cano.pid;
            let key = key.to_owned();
            Box::pin(async move {
                self.kills.fetch_add(1, Ordering::SeqCst);
                self.alive_pids.lock().unwrap().remove(&(pid, key));
                Ok(())
            })
        }
    }

    fn test_key(home: &Path) -> PoolKey {
        PoolKey {
            account_home: home.to_owned(),
            codex_bin: PathBuf::from("/usr/bin/codex"),
            extra_args: vec![],
            env_fingerprint: "fp-a".into(),
        }
    }

    fn test_launch() -> Launch {
        Launch { program: vec!["codex".into(), "app-server".into(), "--stdio".into()], env: BTreeMap::new() }
    }

    async fn read_cano_input(reader: &mut BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>) -> Option<(String, Value)> {
        let mut line = String::new();
        let n = tokio::time::timeout(Duration::from_secs(5), reader.read_line(&mut line)).await.ok()?.ok()?;
        if n == 0 {
            return None;
        }
        let env: Value = serde_json::from_str(&line).ok()?;
        let op = env["operation_id"].as_str()?.to_owned();
        let frame: Value = serde_json::from_str(env["frame"].as_str()?).ok()?;
        Some((op, frame))
    }

    async fn write_cano_ack(writer: &mut tokio::io::WriteHalf<tokio::io::DuplexStream>, op: &str) {
        let line = json!({"type": "cano_input_ack", "operation_id": op, "outcome": "written"}).to_string() + "\n";
        writer.write_all(line.as_bytes()).await.unwrap();
    }

    async fn write_cano_output(writer: &mut tokio::io::WriteHalf<tokio::io::DuplexStream>, frame: Value) {
        let line = json!({"type": "cano_output", "frame": frame.to_string()}).to_string() + "\n";
        writer.write_all(line.as_bytes()).await.unwrap();
    }

    async fn write_cano_exit(writer: &mut tokio::io::WriteHalf<tokio::io::DuplexStream>, rc: i64) {
        let line = json!({"type": "cano_saiu", "rc": rc}).to_string() + "\n";
        writer.write_all(line.as_bytes()).await.unwrap();
    }

    async fn next_line(events: &mut mpsc::Receiver<IoEvent>) -> Value {
        loop {
            match tokio::time::timeout(Duration::from_secs(5), events.recv()).await.unwrap().unwrap() {
                IoEvent::Line(v) => return v,
                IoEvent::WriteAck { .. } => continue,
                other => panic!("esperava IoEvent::Line, veio {:?}", std::mem::discriminant(&other)),
            }
        }
    }

    #[tokio::test]
    async fn two_sessions_share_one_process_and_single_initialize() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let (backend, mut connected_rx) = MockBackend::new();
        let pool = CodexSharedPool::with_backend(Duration::from_secs(60), backend.clone());

        let init_count = Arc::new(AtomicUsize::new(0));
        let initialized_count = Arc::new(AtomicUsize::new(0));
        let ic = init_count.clone();
        let idc = initialized_count.clone();
        let server_task = tokio::spawn(async move {
            let (_pid, stream) = connected_rx.recv().await.unwrap();
            let (r, mut w) = tokio::io::split(stream);
            let mut reader = BufReader::new(r);
            let mut next_tid = 1;
            while let Some((op, frame)) = read_cano_input(&mut reader).await {
                write_cano_ack(&mut w, &op).await;
                match frame["method"].as_str() {
                    Some("initialize") => {
                        ic.fetch_add(1, Ordering::SeqCst);
                        write_cano_output(&mut w, json!({"id": frame["id"], "result": {"userAgent": "codex/test"}})).await;
                    }
                    Some("initialized") => {
                        idc.fetch_add(1, Ordering::SeqCst);
                    }
                    Some("thread/start") => {
                        let tid = format!("thr-{next_tid}");
                        next_tid += 1;
                        write_cano_output(&mut w, json!({"id": frame["id"], "result": {"thread": {"id": tid}}})).await;
                    }
                    _ => {}
                }
            }
        });

        let a = pool.acquire(test_key(&home), test_launch(), &sidecars, &HashSet::new(), None, None).await.unwrap();
        let b = pool.acquire(test_key(&home), test_launch(), &sidecars, &HashSet::new(), None, None).await.unwrap();
        assert_eq!(backend.spawns.load(Ordering::SeqCst), 1, "duas sessões compartilham 1 processo");
        assert_eq!(a.cano.pid, b.cano.pid);
        assert!(a.fresh_thread && b.fresh_thread);

        let mut io_a = a.connection.start(1, 32);
        let mut io_b = b.connection.start(1, 32);

        io_a.writer.send(WireFrame {
            operation_id: "op-a-init".into(),
            frame: json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
            ephemeral: false, until: None, guard: None,
        }).await.unwrap();
        let resp_a = next_line(&mut io_a.events).await;
        assert_eq!(resp_a["id"], 1);
        assert_eq!(resp_a["result"]["userAgent"], "codex/test");

        io_a.writer.send(WireFrame {
            operation_id: "op-a-inited".into(),
            frame: json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}),
            ephemeral: false, until: None, guard: None,
        }).await.unwrap();

        // Segunda sessão envia initialize: recebe o resultado em cache sem ir ao servidor.
        io_b.writer.send(WireFrame {
            operation_id: "op-b-init".into(),
            frame: json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
            ephemeral: false, until: None, guard: None,
        }).await.unwrap();
        let resp_b = next_line(&mut io_b.events).await;
        assert_eq!(resp_b["id"], 1);
        assert_eq!(resp_b["result"]["userAgent"], "codex/test");

        io_b.writer.send(WireFrame {
            operation_id: "op-b-inited".into(),
            frame: json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}),
            ephemeral: false, until: None, guard: None,
        }).await.unwrap();

        // Ambas abrem threads independentes com o mesmo `id: 2` do cliente.
        io_a.writer.send(WireFrame {
            operation_id: "op-a-start".into(),
            frame: json!({"jsonrpc": "2.0", "id": 2, "method": "thread/start", "params": {"cwd": "/a"}}),
            ephemeral: false, until: None, guard: None,
        }).await.unwrap();
        io_b.writer.send(WireFrame {
            operation_id: "op-b-start".into(),
            frame: json!({"jsonrpc": "2.0", "id": 2, "method": "thread/start", "params": {"cwd": "/b"}}),
            ephemeral: false, until: None, guard: None,
        }).await.unwrap();
        let start_a = next_line(&mut io_a.events).await;
        let start_b = next_line(&mut io_b.events).await;
        assert_eq!(start_a["id"], 2);
        assert_eq!(start_b["id"], 2);
        assert_ne!(start_a["result"]["thread"]["id"], start_b["result"]["thread"]["id"]);
        assert_eq!(init_count.load(Ordering::SeqCst), 1, "apenas 1 initialize real enviado");
        assert_eq!(initialized_count.load(Ordering::SeqCst), 1, "apenas 1 initialized real enviado");

        io_a.stop().await;
        io_b.stop().await;
        server_task.abort();
    }

    #[tokio::test]
    async fn subagent_notifications_and_approvals_route_to_parent_session() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let (backend, mut connected_rx) = MockBackend::new();
        let pool = CodexSharedPool::with_backend(Duration::from_secs(60), backend.clone());

        let (reply_seen_tx, reply_seen_rx) = oneshot::channel();
        let (unknown_err_tx, unknown_err_rx) = oneshot::channel();
        let (time_reply_tx, time_reply_rx) = oneshot::channel();

        let server_task = tokio::spawn(async move {
            let (_pid, stream) = connected_rx.recv().await.unwrap();
            let (r, mut w) = tokio::io::split(stream);
            let mut reader = BufReader::new(r);
            let mut reply_tx = Some(reply_seen_tx);
            let mut unknown_tx = Some(unknown_err_tx);
            let mut time_tx = Some(time_reply_tx);
            let mut started = 0;

            while let Some((op, frame)) = read_cano_input(&mut reader).await {
                write_cano_ack(&mut w, &op).await;
                if frame.get("method").is_none() && frame.get("id").is_some() {
                    if frame["id"] == 77 {
                        if let Some(tx) = reply_tx.take() { let _ = tx.send(frame); }
                    } else if frame["id"] == 88 {
                        if let Some(tx) = unknown_tx.take() { let _ = tx.send(frame); }
                    } else if frame["id"] == 99 {
                        if let Some(tx) = time_tx.take() { let _ = tx.send(frame); }
                    }
                    continue;
                }
                match frame["method"].as_str() {
                    Some("initialize") => {
                        write_cano_output(&mut w, json!({"id": frame["id"], "result": {"userAgent": "codex/test"}})).await;
                    }
                    Some("thread/start") => {
                        started += 1;
                        let tid = if started == 1 { "thr-parent" } else { "thr-other" };
                        write_cano_output(&mut w, json!({"id": frame["id"], "result": {"thread": {"id": tid}}})).await;
                        if started == 2 {
                            write_cano_output(&mut w, json!({
                                "method": "thread/started",
                                "params": {"thread": {"id": "thr-child-1", "parentThreadId": "thr-parent"}}
                            })).await;
                            write_cano_output(&mut w, json!({
                                "method": "item/completed",
                                "params": {
                                    "threadId": "thr-parent",
                                    "turnId": "turn-1",
                                    "item": {
                                        "type": "collabAgentToolCall",
                                        "id": "call-1",
                                        "senderThreadId": "thr-parent",
                                        "receiverThreadIds": ["thr-child-2"]
                                    }
                                }
                            })).await;
                            write_cano_output(&mut w, json!({
                                "id": 77,
                                "method": "item/commandExecution/requestApproval",
                                "params": {"threadId": "thr-child-2", "command": "ls"}
                            })).await;
                            write_cano_output(&mut w, json!({
                                "id": 88,
                                "method": "item/commandExecution/requestApproval",
                                "params": {"threadId": "thr-ghost", "command": "rm"}
                            })).await;
                            write_cano_output(&mut w, json!({
                                "id": 99,
                                "method": "currentTime/read",
                                "params": {"threadId": "thr-parent"}
                            })).await;
                            write_cano_output(&mut w, json!({
                                "method": "account/rateLimits/updated",
                                "params": {"rateLimits": {"limitId": "codex"}}
                            })).await;
                        }
                    }
                    _ => {}
                }
            }
        });

        let a = pool.acquire(test_key(&home), test_launch(), &sidecars, &HashSet::new(), None, None).await.unwrap();
        let b = pool.acquire(test_key(&home), test_launch(), &sidecars, &HashSet::new(), None, None).await.unwrap();
        let mut io_a = a.connection.start(1, 32);
        let mut io_b = b.connection.start(1, 32);

        for (io, tag) in [(&mut io_a, "a"), (&mut io_b, "b")] {
            io.writer.send(WireFrame {
                operation_id: format!("{tag}-init"),
                frame: json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
                ephemeral: false, until: None, guard: None,
            }).await.unwrap();
            let _ = next_line(&mut io.events).await;
            io.writer.send(WireFrame {
                operation_id: format!("{tag}-start"),
                frame: json!({"jsonrpc": "2.0", "id": 2, "method": "thread/start", "params": {}}),
                ephemeral: false, until: None, guard: None,
            }).await.unwrap();
            let _ = next_line(&mut io.events).await;
        }

        let mut got_child_started = false;
        let mut got_approval = false;
        let mut got_rate_a = false;
        for _ in 0..4 {
            let line = next_line(&mut io_a.events).await;
            match line["method"].as_str() {
                Some("thread/started") if line["params"]["thread"]["id"] == "thr-child-1" => got_child_started = true,
                Some("item/commandExecution/requestApproval") if line["id"] == 77 => {
                    got_approval = true;
                    io_a.writer.send(WireFrame {
                        operation_id: "a-approve".into(),
                        frame: json!({"jsonrpc": "2.0", "id": 77, "result": {"decision": "accept"}}),
                        ephemeral: false, until: None, guard: None,
                    }).await.unwrap();
                }
                Some("account/rateLimits/updated") => got_rate_a = true,
                _ => {}
            }
        }
        assert!(got_child_started && got_approval && got_rate_a);

        let line_b = next_line(&mut io_b.events).await;
        assert_eq!(line_b["method"], "account/rateLimits/updated");

        let reply_seen = tokio::time::timeout(Duration::from_secs(5), reply_seen_rx).await.unwrap().unwrap();
        assert_eq!(reply_seen["id"], 77, "ID do pedido do servidor preservado na resposta");
        assert_eq!(reply_seen["result"]["decision"], "accept");

        let unknown_err = tokio::time::timeout(Duration::from_secs(5), unknown_err_rx).await.unwrap().unwrap();
        assert_eq!(unknown_err["error"]["code"], -32601);

        let time_reply = tokio::time::timeout(Duration::from_secs(5), time_reply_rx).await.unwrap().unwrap();
        assert!(time_reply["result"]["currentTimeAt"].as_i64().unwrap_or(0) > 0);

        io_a.stop().await;
        io_b.stop().await;
        server_task.abort();
    }

    #[tokio::test]
    async fn detach_sends_thread_unsubscribe_and_idle_ttl_reaps_after_zero_leases() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let (backend, mut connected_rx) = MockBackend::new();
        let pool = CodexSharedPool::with_backend(Duration::from_millis(80), backend.clone());

        let (unsub_tx, unsub_rx) = oneshot::channel();
        let server_task = tokio::spawn(async move {
            let (_pid, stream) = connected_rx.recv().await.unwrap();
            let (r, mut w) = tokio::io::split(stream);
            let mut reader = BufReader::new(r);
            let mut unsub_tx = Some(unsub_tx);
            while let Some((op, frame)) = read_cano_input(&mut reader).await {
                write_cano_ack(&mut w, &op).await;
                match frame["method"].as_str() {
                    Some("initialize") => {
                        write_cano_output(&mut w, json!({"id": frame["id"], "result": {"userAgent": "codex/test"}})).await;
                    }
                    Some("thread/start") => {
                        write_cano_output(&mut w, json!({"id": frame["id"], "result": {"thread": {"id": "thr-1"}}})).await;
                    }
                    Some("thread/unsubscribe") => {
                        if let Some(tx) = unsub_tx.take() {
                            let _ = tx.send(frame["params"]["threadId"].as_str().unwrap_or("").to_owned());
                        }
                        write_cano_output(&mut w, json!({"id": frame["id"], "result": {"status": "unsubscribed"}})).await;
                    }
                    _ => {}
                }
            }
        });

        let key = test_key(&home);
        let rec_path = record_path(&sidecars, &key.cano_key());
        let a = pool.acquire(key.clone(), test_launch(), &sidecars, &HashSet::new(), None, None).await.unwrap();
        assert!(rec_path.exists(), "registro do pool gravado no disco");
        let mut io_a = a.connection.start(1, 32);

        io_a.writer.send(WireFrame {
            operation_id: "init".into(),
            frame: json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
            ephemeral: false, until: None, guard: None,
        }).await.unwrap();
        let _ = next_line(&mut io_a.events).await;
        io_a.writer.send(WireFrame {
            operation_id: "start".into(),
            frame: json!({"jsonrpc": "2.0", "id": 2, "method": "thread/start", "params": {}}),
            ephemeral: false, until: None, guard: None,
        }).await.unwrap();
        let _ = next_line(&mut io_a.events).await;

        let exited = pool.inner.slot_exited.notified();
        io_a.stop().await;
        let unsub_tid = tokio::time::timeout(Duration::from_secs(5), unsub_rx).await.unwrap().unwrap();
        assert_eq!(unsub_tid, "thr-1");

        // Aguarda sinal de término do multiplexador após expirar o idle TTL.
        tokio::time::timeout(Duration::from_secs(5), exited).await.unwrap();
        assert_eq!(backend.kills.load(Ordering::SeqCst), 1, "idle TTL encerrou o cano compartilhado");
        assert!(!rec_path.exists(), "registro do pool removido após expiração ociosa");
        server_task.abort();
    }

    #[tokio::test]
    async fn shared_cano_crash_broadcasts_end_and_coalesces_respawn() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let (backend, mut connected_rx) = MockBackend::new();
        let pool = Arc::new(CodexSharedPool::with_backend(Duration::from_secs(60), backend.clone()));
        let key = test_key(&home);

        let a = pool.acquire(key.clone(), test_launch(), &sidecars, &HashSet::new(), None, None).await.unwrap();
        let b = pool.acquire(key.clone(), test_launch(), &sidecars, &HashSet::new(), None, None).await.unwrap();
        let mut io_a = a.connection.start(1, 32);
        let mut io_b = b.connection.start(1, 32);
        let (first_pid, stream) = connected_rx.recv().await.unwrap();
        let (_r, mut w) = tokio::io::split(stream);

        write_cano_exit(&mut w, 137).await;

        let end_a = tokio::time::timeout(Duration::from_secs(5), io_a.events.recv()).await.unwrap().unwrap();
        let end_b = tokio::time::timeout(Duration::from_secs(5), io_b.events.recv()).await.unwrap().unwrap();
        assert!(matches!(end_a, IoEvent::End { code: Some(137) }));
        assert!(matches!(end_b, IoEvent::End { code: Some(137) }));
        io_a.stop().await;
        io_b.stop().await;

        let (p1, p2) = (pool.clone(), pool.clone());
        let (k1, k2) = (key.clone(), key.clone());
        let (s1, s2) = (sidecars.clone(), sidecars.clone());
        let empty = HashSet::new();
        let (r1, r2) = tokio::join!(
            p1.acquire(k1, test_launch(), &s1, &empty, None, None),
            p2.acquire(k2, test_launch(), &s2, &empty, None, None),
        );
        let (r1, r2) = (r1.unwrap(), r2.unwrap());
        assert_eq!(backend.spawns.load(Ordering::SeqCst), 2, "1 inicial + 1 compartilhado após queda");
        assert_eq!(r1.cano.pid, r2.cano.pid);
        assert_ne!(r1.cano.pid, first_pid);
        r1.connection.start(1, 32).stop().await;
        r2.connection.start(1, 32).stop().await;
    }

    #[tokio::test]
    async fn pool_survives_server_restart_and_filters_snapshot_per_thread() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let (backend, mut connected_rx) = MockBackend::new();
        let key = test_key(&home);
        let cano_key = key.cano_key();

        let surviving_pid = 4242u32;
        backend.alive_pids.lock().unwrap().insert((surviving_pid, cano_key.clone()));
        let mut cano = Cano {
            pid: surviving_pid,
            escuta: format!("mock:{surviving_pid}"),
            token: "tok".into(),
            ts: 1.0,
            versao: 2,
            extra: Default::default(),
        };
        cano.extra.insert(SHARED_POOL_FIELD.into(), json!(cano_key));
        save_record(&sidecars, &PoolRecord { pool_key: cano_key.clone(), key: key.clone(), cano }).unwrap();

        *backend.snapshot_template.lock().unwrap() = CanoSnapshot {
            kind: "cano_snapshot".into(),
            versao: 2,
            pid: surviving_pid,
            init: None,
            aberto: true,
            pendentes: vec![
                json!({"id": 10, "method": "item/commandExecution/requestApproval", "params": {"threadId": "thr-a", "command": "ls"}}).to_string(),
                json!({"id": 11, "method": "item/commandExecution/requestApproval", "params": {"threadId": "thr-b", "command": "pwd"}}).to_string(),
                json!({"id": 12, "method": "item/commandExecution/requestApproval", "params": {"threadId": "thr-a-sub", "command": "cat"}}).to_string(),
            ],
            ultimo_result: None,
            rate_limit: None,
            stderr_tail: vec![],
            saiu: None,
            inflight: json!({
                "codex": {
                    "thr-a": {"turnId": "t-a", "text": "parcial-a"},
                    "thr-b": {"turnId": "t-b", "text": "parcial-b"}
                }
            }),
        };

        let pool = CodexSharedPool::with_backend(Duration::from_secs(60), backend.clone());
        let threads_a: HashSet<String> = ["thr-a".into(), "thr-a-sub".into()].into_iter().collect();
        let threads_b: HashSet<String> = ["thr-b".into()].into_iter().collect();

        let res_a = pool
            .acquire(key.clone(), test_launch(), &sidecars, &threads_a, Some(surviving_pid), Some(&cano_key))
            .await
            .unwrap();
        let res_b = pool
            .acquire(key.clone(), test_launch(), &sidecars, &threads_b, Some(surviving_pid), Some(&cano_key))
            .await
            .unwrap();

        assert_eq!(backend.spawns.load(Ordering::SeqCst), 0, "adotou o cano sobrevivente sem novo spawn");
        assert_eq!(backend.connects.load(Ordering::SeqCst), 1, "apenas 1 conexão ao cano compartilhado");
        assert!(!res_a.fresh_thread && !res_b.fresh_thread, "sessões sobreviventes preservam thread carregada");

        assert_eq!(res_a.connection.snapshot().pendentes.len(), 2);
        assert!(res_a.connection.snapshot().pendentes.iter().all(|p| !p.contains("thr-b")));
        assert_eq!(res_a.connection.snapshot().inflight["codex"]["thr-a"]["text"], "parcial-a");
        assert!(res_a.connection.snapshot().inflight["codex"]["thr-b"].is_null());

        assert_eq!(res_b.connection.snapshot().pendentes.len(), 1);
        assert!(res_b.connection.snapshot().pendentes[0].contains("thr-b"));
        assert_eq!(res_b.connection.snapshot().inflight["codex"]["thr-b"]["text"], "parcial-b");
        assert!(res_b.connection.snapshot().inflight["codex"]["thr-a"].is_null());

        let _conn = connected_rx.recv().await.unwrap();
        res_a.connection.start(1, 32).stop().await;
        res_b.connection.start(1, 32).stop().await;
    }

    #[tokio::test]
    async fn drain_account_reaps_zero_lease_slots_immediately() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let (backend, mut connected_rx) = MockBackend::new();
        let pool = CodexSharedPool::with_backend(Duration::from_secs(600), backend.clone());
        let key = test_key(&home);

        let a = pool.acquire(key.clone(), test_launch(), &sidecars, &HashSet::new(), None, None).await.unwrap();
        let _stream = connected_rx.recv().await.unwrap();
        a.connection.start(1, 32).stop().await;
        assert_eq!(backend.kills.load(Ordering::SeqCst), 0, "ainda dentro do idle TTL de 600s");

        pool.drain_account(&home, Some(&sidecars)).await;
        assert_eq!(backend.kills.load(Ordering::SeqCst), 1, "drain_account encerrou o slot ocioso na hora");
        assert!(!record_path(&sidecars, &key.cano_key()).exists());
    }

    #[tokio::test]
    async fn ephemeral_ui_requests_route_through_ui_writer_and_reply_to_caller() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let (backend, mut connected_rx) = MockBackend::new();
        let pool = CodexSharedPool::with_backend(Duration::from_secs(60), backend.clone());

        let server_task = tokio::spawn(async move {
            let (_pid, stream) = connected_rx.recv().await.unwrap();
            let (r, mut w) = tokio::io::split(stream);
            let mut reader = BufReader::new(r);
            while let Some((_op, frame)) = read_cano_input(&mut reader).await {
                if frame["method"].as_str() == Some("model/list") {
                    write_cano_output(&mut w, json!({"id": frame["id"], "result": {"data": [{"model": "gpt-5"}]}})).await;
                }
            }
        });

        let a = pool.acquire(test_key(&home), test_launch(), &sidecars, &HashSet::new(), None, None).await.unwrap();
        let mut io_a = a.connection.start(1, 32);
        io_a.ui_writer.send(WireFrame {
            operation_id: "ui-models".into(),
            frame: json!({"jsonrpc": "2.0", "id": 42, "method": "model/list", "params": {}}),
            ephemeral: true, until: None, guard: None,
        }).await.unwrap();
        let resp = next_line(&mut io_a.events).await;
        assert_eq!(resp["id"], 42);
        assert_eq!(resp["result"]["data"][0]["model"], "gpt-5");
        io_a.stop().await;
        server_task.abort();
    }

    #[tokio::test]
    async fn clear_thread_start_unsubscribes_previous_root_and_subagents() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let (backend, mut connected_rx) = MockBackend::new();
        let pool = CodexSharedPool::with_backend(Duration::from_secs(60), backend.clone());

        let (unsubs_tx, mut unsubs_rx) = mpsc::unbounded_channel();
        let server_task = tokio::spawn(async move {
            let (_pid, stream) = connected_rx.recv().await.unwrap();
            let (r, mut w) = tokio::io::split(stream);
            let mut reader = BufReader::new(r);
            let mut count = 0;
            while let Some((op, frame)) = read_cano_input(&mut reader).await {
                write_cano_ack(&mut w, &op).await;
                match frame["method"].as_str() {
                    Some("initialize") => {
                        write_cano_output(&mut w, json!({"id": frame["id"], "result": {"userAgent": "codex/test"}})).await;
                    }
                    Some("thread/start") => {
                        count += 1;
                        let tid = format!("thr-{count}");
                        write_cano_output(&mut w, json!({"id": frame["id"], "result": {"thread": {"id": tid}}})).await;
                        if count == 1 {
                            write_cano_output(&mut w, json!({
                                "method": "thread/started",
                                "params": {"thread": {"id": "thr-1-sub", "parentThreadId": "thr-1"}}
                            })).await;
                        }
                    }
                    Some("thread/unsubscribe") => {
                        let _ = unsubs_tx.send(frame["params"]["threadId"].as_str().unwrap_or("").to_owned());
                        write_cano_output(&mut w, json!({"id": frame["id"], "result": {"status": "unsubscribed"}})).await;
                    }
                    _ => {}
                }
            }
        });

        let a = pool.acquire(test_key(&home), test_launch(), &sidecars, &HashSet::new(), None, None).await.unwrap();
        let mut io_a = a.connection.start(1, 32);
        io_a.writer.send(WireFrame {
            operation_id: "init".into(),
            frame: json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
            ephemeral: false, until: None, guard: None,
        }).await.unwrap();
        let _ = next_line(&mut io_a.events).await;
        io_a.writer.send(WireFrame {
            operation_id: "s1".into(),
            frame: json!({"jsonrpc": "2.0", "id": 2, "method": "thread/start", "params": {}}),
            ephemeral: false, until: None, guard: None,
        }).await.unwrap();
        let _ = next_line(&mut io_a.events).await;
        let sub = next_line(&mut io_a.events).await;
        assert_eq!(sub["params"]["thread"]["id"], "thr-1-sub");

        // Novo `thread/start` (`/clear`) descarrega tanto a raiz anterior quanto o subagente dela.
        io_a.writer.send(WireFrame {
            operation_id: "s2".into(),
            frame: json!({"jsonrpc": "2.0", "id": 3, "method": "thread/start", "params": {}}),
            ephemeral: false, until: None, guard: None,
        }).await.unwrap();
        let started2 = next_line(&mut io_a.events).await;
        assert_eq!(started2["result"]["thread"]["id"], "thr-2");

        let mut unsubbed = HashSet::new();
        for _ in 0..2 {
            unsubbed.insert(tokio::time::timeout(Duration::from_secs(5), unsubs_rx.recv()).await.unwrap().unwrap());
        }
        assert_eq!(unsubbed, HashSet::from(["thr-1".into(), "thr-1-sub".into()]));
        io_a.stop().await;
        server_task.abort();
    }

    #[tokio::test]
    async fn adopted_slot_marks_fresh_thread_after_session_detaches() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let (backend, mut connected_rx) = MockBackend::new();
        let key = test_key(&home);
        let cano_key = key.cano_key();

        let surviving_pid = 5151u32;
        backend.alive_pids.lock().unwrap().insert((surviving_pid, cano_key.clone()));
        let mut cano = Cano {
            pid: surviving_pid,
            escuta: format!("mock:{surviving_pid}"),
            token: "tok".into(),
            ts: 1.0,
            versao: 2,
            extra: Default::default(),
        };
        cano.extra.insert(SHARED_POOL_FIELD.into(), json!(cano_key));
        save_record(&sidecars, &PoolRecord { pool_key: cano_key.clone(), key: key.clone(), cano }).unwrap();

        let pool = CodexSharedPool::with_backend(Duration::from_secs(60), backend.clone());
        let threads_a: HashSet<String> = ["thr-a".into()].into_iter().collect();
        let first = pool
            .acquire(key.clone(), test_launch(), &sidecars, &threads_a, Some(surviving_pid), Some(&cano_key))
            .await
            .unwrap();
        assert!(!first.fresh_thread, "primeira adoção reaproveita thread viva");
        let _stream = connected_rx.recv().await.unwrap();
        first.connection.start(1, 32).stop().await;

        let second = pool
            .acquire(key.clone(), test_launch(), &sidecars, &threads_a, Some(surviving_pid), Some(&cano_key))
            .await
            .unwrap();
        assert!(second.fresh_thread, "após detach + unsubscribe, reanexar pede thread/resume fresco");
        second.connection.start(1, 32).stop().await;
    }

    #[test]
    fn pool_record_pids_and_prune_orphaned_records_protect_live_pools() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let key_live = test_key(&tmp.path().join(".codex-a"));
        let key_dead = test_key(&tmp.path().join(".codex-b"));
        let make_cano = |pid: u32, ck: &str| {
            let mut extra = serde_json::Map::new();
            extra.insert(SHARED_POOL_FIELD.into(), json!(ck));
            Cano { pid, escuta: format!("mock:{pid}"), token: "t".into(), ts: 1.0, versao: 2, extra }
        };
        save_record(&sidecars, &PoolRecord { pool_key: key_live.cano_key(), key: key_live.clone(), cano: make_cano(101, &key_live.cano_key()) }).unwrap();
        save_record(&sidecars, &PoolRecord { pool_key: key_dead.cano_key(), key: key_dead.clone(), cano: make_cano(202, &key_dead.cano_key()) }).unwrap();

        let mut pids = pool_record_pids(&sidecars);
        pids.sort();
        assert_eq!(pids, vec![101, 202]);

        let live = HashSet::from([key_live.cano_key()]);
        prune_orphaned_records(&sidecars, &live);
        assert_eq!(pool_record_pids(&sidecars), vec![101]);
        assert!(record_path(&sidecars, &key_live.cano_key()).exists());
        assert!(!record_path(&sidecars, &key_dead.cano_key()).exists());
    }

    #[tokio::test]
    async fn stop_preserving_threads_detaches_without_unsubscribing() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let (backend, mut connected_rx) = MockBackend::new();
        let pool = CodexSharedPool::with_backend(Duration::from_secs(60), backend.clone());

        let unsub_count = Arc::new(AtomicUsize::new(0));
        let uc = unsub_count.clone();
        let server_task = tokio::spawn(async move {
            let (_pid, stream) = connected_rx.recv().await.unwrap();
            let (r, mut w) = tokio::io::split(stream);
            let mut reader = BufReader::new(r);
            while let Some((op, frame)) = read_cano_input(&mut reader).await {
                write_cano_ack(&mut w, &op).await;
                match frame["method"].as_str() {
                    Some("initialize") => {
                        write_cano_output(&mut w, json!({"id": frame["id"], "result": {"userAgent": "codex/test"}})).await;
                    }
                    Some("thread/start") => {
                        write_cano_output(&mut w, json!({"id": frame["id"], "result": {"thread": {"id": "thr-keep"}}})).await;
                    }
                    Some("thread/unsubscribe") => {
                        uc.fetch_add(1, Ordering::SeqCst);
                        write_cano_output(&mut w, json!({"id": frame["id"], "result": {"status": "unsubscribed"}})).await;
                    }
                    _ => {}
                }
            }
        });

        let a = pool.acquire(test_key(&home), test_launch(), &sidecars, &HashSet::new(), None, None).await.unwrap();
        let mut io_a = a.connection.start(1, 32);
        io_a.writer.send(WireFrame {
            operation_id: "init".into(),
            frame: json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
            ephemeral: false, until: None, guard: None,
        }).await.unwrap();
        let _ = next_line(&mut io_a.events).await;
        io_a.writer.send(WireFrame {
            operation_id: "start".into(),
            frame: json!({"jsonrpc": "2.0", "id": 2, "method": "thread/start", "params": {}}),
            ephemeral: false, until: None, guard: None,
        }).await.unwrap();
        let _ = next_line(&mut io_a.events).await;

        io_a.stop_preserving_threads().await;
        // Outra requisição de ping confirma que nenhuma `thread/unsubscribe` ficou na fila antes dela.
        let b = pool.acquire(test_key(&home), test_launch(), &sidecars, &HashSet::new(), None, None).await.unwrap();
        let mut io_b = b.connection.start(1, 32);
        io_b.writer.send(WireFrame {
            operation_id: "start-b".into(),
            frame: json!({"jsonrpc": "2.0", "id": 1, "method": "thread/start", "params": {}}),
            ephemeral: false, until: None, guard: None,
        }).await.unwrap();
        let _ = next_line(&mut io_b.events).await;
        assert_eq!(unsub_count.load(Ordering::SeqCst), 0, "stop_preserving_threads não deve descarregar threads");
        io_b.stop_preserving_threads().await;
        server_task.abort();
    }

    #[tokio::test]
    async fn immediate_exit_on_spawn_cleans_up_without_installing_dead_slot() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let (backend, _connected_rx) = MockBackend::new();
        backend.snapshot_template.lock().unwrap().saiu = Some(1);
        let pool = CodexSharedPool::with_backend(Duration::from_secs(60), backend.clone());
        let key = test_key(&home);

        let err = pool
            .acquire(key.clone(), test_launch(), &sidecars, &HashSet::new(), None, None)
            .await
            .err()
            .expect("cano já saído no snapshot deve falhar");
        assert_eq!(err.code, "cano_exited");
        assert_eq!(backend.kills.load(Ordering::SeqCst), 1);
        assert!(!record_path(&sidecars, &key.cano_key()).exists());
        assert!(pool.live_slot(&key).is_none());
    }

    #[tokio::test]
    async fn drain_account_preserves_slots_with_active_leases() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let (backend, mut connected_rx) = MockBackend::new();
        let pool = CodexSharedPool::with_backend(Duration::from_secs(600), backend.clone());
        let key = test_key(&home);

        let active = pool.acquire(key.clone(), test_launch(), &sidecars, &HashSet::new(), None, None).await.unwrap();
        let _stream = connected_rx.recv().await.unwrap();
        let io = active.connection.start(1, 32);

        pool.drain_account(&home, Some(&sidecars)).await;
        assert_eq!(backend.kills.load(Ordering::SeqCst), 0, "slot com sessão ativa não é encerrado");
        assert!(record_path(&sidecars, &key.cano_key()).exists());

        io.stop().await;
        pool.drain_account(&home, Some(&sidecars)).await;
        assert_eq!(backend.kills.load(Ordering::SeqCst), 1, "após encerrar a sessão, drain_account limpa o slot");
        assert!(!record_path(&sidecars, &key.cano_key()).exists());
    }

    #[tokio::test]
    async fn unsubscribe_threads_waits_for_server_ack_on_reload() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let (backend, mut connected_rx) = MockBackend::new();
        let pool = CodexSharedPool::with_backend(Duration::from_secs(60), backend.clone());
        let key = test_key(&home);

        let seen = Arc::new(StdMutex::new(Vec::<String>::new()));
        let seen_server = seen.clone();
        let server_task = tokio::spawn(async move {
            let (_pid, stream) = connected_rx.recv().await.unwrap();
            let (r, mut w) = tokio::io::split(stream);
            let mut reader = BufReader::new(r);
            while let Some((op, frame)) = read_cano_input(&mut reader).await {
                write_cano_ack(&mut w, &op).await;
                if frame["method"].as_str() == Some("thread/unsubscribe") {
                    if let Some(tid) = frame["params"]["threadId"].as_str() {
                        seen_server.lock().unwrap().push(tid.to_owned());
                    }
                    write_cano_output(&mut w, json!({"id": frame["id"], "result": {"status": "unsubscribed"}})).await;
                }
            }
        });

        let a = pool.acquire(key.clone(), test_launch(), &sidecars, &HashSet::new(), None, None).await.unwrap();
        let io_a = a.connection.start(1, 32);
        let targets = HashSet::from(["thr-reload".to_owned()]);
        pool.unsubscribe_threads(&key, &targets).await;
        assert_eq!(*seen.lock().unwrap(), vec!["thr-reload".to_owned()]);
        io_a.stop_preserving_threads().await;
        server_task.abort();
    }
}
