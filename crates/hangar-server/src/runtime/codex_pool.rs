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

/// Prazo de graça para sessões irmãs reanexarem após queda de socket ou adoção em disco antes de
/// recusar aprovações de threads ainda não reivindicadas.
const RECONNECT_REQUEST_GRACE: Duration = Duration::from_secs(30);

/// Prazo para um `thread/unsubscribe` receber confirmação RPC do `codex app-server`.
const UNSUBSCRIBE_TIMEOUT: Duration = Duration::from_secs(5);

/// Pedido esperando sem nenhuma linha do protocolo do `codex app-server` desde que saiu, por este tempo: o
/// processo está mudo. O `turn/start` volta na hora mesmo com turno longo, e processo ocupado que ainda fala
/// não conta. Stderr não conta: o travado pode seguir repetindo log.
const UNRESPONSIVE_AFTER: Duration = Duration::from_secs(120);

/// Código de saída que as sessões recebem quando o pool encerra à força um `codex app-server` mudo.
const UNRESPONSIVE_EXIT: i64 = -9;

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

pub(super) fn load_record(codex_dir: &Path, cano_key: &str) -> Option<PoolRecord> {
    let raw = super::queue::read_replaced(&record_path(codex_dir, cano_key)).ok()?;
    serde_json::from_slice(&raw).ok()
}

fn remove_record(codex_dir: &Path, cano_key: &str) {
    let path = record_path(codex_dir, cano_key);
    if let Err(e) = std::fs::remove_file(&path) && e.kind() != std::io::ErrorKind::NotFound {
        tracing::warn!(pool_key = %cano_key, kind = ?e.kind(), "registro do pool não removido");
    }
}

/// Remove o registro em disco apenas se ele ainda pertencer ao `expected_pid`, evitando que um slot
/// antigo apague o registro gravado pelo processo substituto.
fn remove_record_if_pid(codex_dir: &Path, cano_key: &str, expected_pid: u32) {
    if load_record(codex_dir, cano_key).is_some_and(|rec| rec.cano.pid == expected_pid) {
        remove_record(codex_dir, cano_key);
    }
}

/// Algum sidecar aponta para o pool com thread fora de `mine`; arquivo que não se lê conta como sim.
fn pool_used_by_others(codex_dir: &Path, cano_key: &str, mine: &HashSet<String>) -> bool {
    let entries = match std::fs::read_dir(codex_dir) {
        Ok(entries) => entries,
        Err(e) => return e.kind() != std::io::ErrorKind::NotFound,
    };
    for entry in entries {
        let Ok(entry) = entry else { return true };
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let Some(meta) = super::queue::read_replaced(&path).ok().and_then(|raw| serde_json::from_slice::<Value>(&raw).ok()) else {
            return true;
        };
        if meta["headless"] == true
            && shared_pool_key(&meta["cano"]) == Some(cano_key)
            && known_threads_from_meta(&meta).iter().any(|tid| !mine.contains(tid))
        {
            return true;
        }
    }
    false
}

/// Coleta todas as threads persistidas em sidecars Codex que apontam para `cano_key`, para segurar
/// pedidos de aprovação enquanto os atores ainda estão reanexando após reinício do servidor.
fn sidecar_threads_for_pool(codex_dir: &Path, cano_key: &str) -> HashSet<String> {
    let mut threads = HashSet::new();
    let Ok(entries) = std::fs::read_dir(codex_dir) else {
        return threads;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let Ok(raw) = super::queue::read_replaced(&path) else {
            continue;
        };
        let Ok(meta) = serde_json::from_slice::<Value>(&raw) else {
            continue;
        };
        if meta["headless"] == true && shared_pool_key(&meta["cano"]) == Some(cano_key) {
            threads.extend(known_threads_from_meta(&meta));
        }
    }
    threads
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
    /// Encerra o processo mudo, que pode não atender o término comum.
    fn kill_unresponsive<'a>(&'a self, cano: &'a Cano, key: &'a str, dir: &'a Path) -> BoxFuture<'a, Result<(), RuntimeError>> {
        self.kill(cano, key, dir)
    }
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

    fn kill_unresponsive<'a>(&'a self, cano: &'a Cano, key: &'a str, dir: &'a Path) -> BoxFuture<'a, Result<(), RuntimeError>> {
        Box::pin(async move {
            process::kill_hard(cano, key, dir)
                .await
                .map_err(|e| RuntimeError::new(e.code(), "o processo compartilhado do Codex mudo não encerrou"))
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

/// Conexão virtual da sessão, o cano compartilhado em uso e se a thread é nova nele.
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
        let stop_outcome = Arc::new(StdMutex::new(None::<Result<(), RuntimeError>>));
        let writer_outcome = stop_outcome.clone();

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
            let result = if cmd_tx
                .send(MuxCmd::Detach { session_id, unsubscribe, done: Some(done_tx) })
                .await
                .is_ok()
            {
                match tokio::time::timeout(UNSUBSCRIBE_TIMEOUT, done_rx).await {
                    Ok(Ok(res)) => res,
                    Ok(Err(_)) if !unsubscribe => Ok(()),
                    Ok(Err(_)) => Err(RuntimeError::new(
                        "codex_pool_unsubscribe",
                        "multiplexador encerrou antes de confirmar thread/unsubscribe",
                    )),
                    Err(_) if !unsubscribe => Ok(()),
                    Err(_) => Err(RuntimeError::new(
                        "codex_pool_unsubscribe",
                        "prazo vencido aguardando confirmação de thread/unsubscribe",
                    )),
                }
            } else if unsubscribe {
                Err(RuntimeError::new(
                    "codex_pool_unsubscribe",
                    "multiplexador indisponível para confirmar thread/unsubscribe",
                ))
            } else {
                Ok(())
            };
            *writer_outcome.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
        });

        IoTasks {
            writer,
            ui_writer,
            events,
            stop,
            preserve_threads: Some(preserve),
            stop_outcome: Some(stop_outcome),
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
        done: Option<oneshot::Sender<Result<(), RuntimeError>>>,
    },
    UnsubscribeThreads {
        threads: Vec<String>,
        done: oneshot::Sender<Result<(), RuntimeError>>,
    },
    DrainNow {
        done: oneshot::Sender<()>,
    },
}

struct AttachReply {
    session_id: u64,
    snapshot: CanoSnapshot,
    events_rx: Option<mpsc::Receiver<IoEvent>>,
    was_unsubscribed: bool,
    cmd_tx: mpsc::Sender<MuxCmd>,
    armed: bool,
}

impl Drop for AttachReply {
    fn drop(&mut self) {
        if self.armed {
            self.armed = false;
            send_detach_fallback(&self.cmd_tx, self.session_id, false);
        }
    }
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
    reconnecting_threads: StdMutex<HashMap<PoolKey, HashSet<String>>>,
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
                reconnecting_threads: StdMutex::new(HashMap::new()),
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

    /// Recupera o `PoolKey` original de um slot vivo identificado por `cano_key` (`pool-<hex16>`).
    pub fn pool_key_for_cano_key(&self, cano_key: &str) -> Option<PoolKey> {
        let slots = self.inner.slots.lock().unwrap_or_else(|e| e.into_inner());
        slots
            .iter()
            .find(|(_, slot)| slot.cano_key == cano_key && !slot.dead.load(Ordering::Acquire))
            .map(|(k, _)| k.clone())
    }

    /// Solicita `thread/unsubscribe` para descarregar threads específicas antes de um recarregamento,
    /// propagando recusa RPC ou prazo vencido sem derrubar o processo compartilhado das outras sessões.
    pub async fn unsubscribe_threads(&self, key: &PoolKey, threads: &HashSet<String>) -> Result<(), RuntimeError> {
        let list: Vec<String> = threads.iter().filter(|t| !t.is_empty()).cloned().collect();
        if list.is_empty() {
            return Ok(());
        }
        let Some(slot) = self.live_slot(key) else {
            return Ok(());
        };
        let (done_tx, done_rx) = oneshot::channel();
        if slot.cmd_tx.send(MuxCmd::UnsubscribeThreads { threads: list, done: done_tx }).await.is_err() {
            return Err(RuntimeError::new(
                "codex_pool_unsubscribe",
                "multiplexador indisponível para descarregar thread",
            ));
        }
        match tokio::time::timeout(UNSUBSCRIBE_TIMEOUT, done_rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err(RuntimeError::new(
                "codex_pool_unsubscribe",
                "multiplexador encerrou antes de confirmar thread/unsubscribe",
            )),
            Err(_) => Err(RuntimeError::new(
                "codex_pool_unsubscribe",
                "prazo vencido aguardando confirmação de thread/unsubscribe",
            )),
        }
    }

    /// Anexa uma sessão a um cano compartilhado já existente (`open_managed`, sem permitir spawn),
    /// evitando abrir conexão direta no socket que derrubaria o multiplexador das demais sessões.
    pub async fn attach_existing(
        &self,
        cano_val: &Value,
        binding: &CanoBinding,
        sidecar_dir: &Path,
        known_threads: &HashSet<String>,
        fallback_key: Option<PoolKey>,
    ) -> Result<AcquireOutcome, RuntimeError> {
        let cano_key = shared_pool_key(cano_val)
            .ok_or_else(|| RuntimeError::new("codex_pool_key", "cano compartilhado sem chave de pool"))?
            .to_owned();
        let loaded = {
            let dir = sidecar_dir.to_owned();
            let ck = cano_key.clone();
            tokio::task::spawn_blocking(move || load_record(&dir, &ck)).await.ok().flatten()
        };
        let pool_key = self
            .pool_key_for_cano_key(&cano_key)
            .or_else(|| loaded.as_ref().map(|r| r.key.clone()))
            .or(fallback_key)
            .ok_or_else(|| RuntimeError::new("codex_pool_key", "identidade do pool compartilhado não localizada"))?;

        let lock = self.opening_lock(&pool_key);
        let _guard = lock.lock().await;

        if let Some(slot) = self.live_slot(&pool_key) && slot.cano.pid == binding.pid {
            if let Some((conn, was_unsubscribed)) = Self::attach_to_slot(&slot, known_threads, true).await {
                return Ok(AcquireOutcome {
                    connection: conn,
                    cano: slot.cano.clone(),
                    fresh_thread: was_unsubscribed,
                });
            }
        }

        let (pid, ck_check, backend) = (binding.pid, cano_key.clone(), self.inner.backend.clone());
        let alive = tokio::task::spawn_blocking(move || backend.liveness(pid, &ck_check) == Liveness::Ours)
            .await
            .unwrap_or(false);
        if !alive {
            return Err(RuntimeError::new("cano_gone", "o cano compartilhado não está mais vivo"));
        }
        let connection = match self.inner.backend.connect(binding).await {
            Ok(conn) if conn.snapshot.saiu.is_none() => conn,
            Ok(_) => return Err(RuntimeError::new("cano_exited", "o cano compartilhado já encerrou")),
            Err(err) => return Err(err),
        };
        let cano = loaded.map(|r| r.cano).unwrap_or_else(|| {
            let mut extra = serde_json::Map::new();
            extra.insert(SHARED_POOL_FIELD.into(), json!(cano_key));
            Cano {
                pid: binding.pid,
                escuta: binding.escuta.clone(),
                token: binding.token.clone(),
                ts: 0.0,
                versao: binding.versao,
                extra,
            }
        });
        let slot = self.install_slot(pool_key, cano.clone(), connection, sidecar_dir.to_owned(), true);
        let (virtual_conn, was_unsubscribed) = Self::attach_to_slot(&slot, known_threads, true)
            .await
            .ok_or_else(|| RuntimeError::new("codex_pool_closed", "multiplexador do pool encerrou ao anexar"))?;
        Ok(AcquireOutcome { connection: virtual_conn, cano, fresh_thread: was_unsubscribed })
    }

    /// Descarrega com confirmação as threads de uma sessão sobre um cano compartilhado sobrevivente
    /// (usado na reversão sem ator e na migração ao desligar o pool via `HANGAR_CODEX_SHARED_POOL=0`),
    /// sem encerrar o processo compartilhado das demais sessões.
    pub async fn unsubscribe_surviving_shared(
        &self,
        cano_val: &Value,
        sidecar_dir: &Path,
        known_threads: &HashSet<String>,
    ) -> Result<(), RuntimeError> {
        if known_threads.is_empty() {
            return Ok(());
        }
        let Some(cano_key) = shared_pool_key(cano_val).map(str::to_owned) else {
            return Ok(());
        };
        if let Some(pool_key) = self.pool_key_for_cano_key(&cano_key) {
            return self.unsubscribe_threads(&pool_key, known_threads).await;
        }
        let Ok(cano) = serde_json::from_value::<Cano>(cano_val.clone()) else {
            return Ok(());
        };
        if cano.pid == 0 {
            return Ok(());
        }
        let (pid, ck_check, backend) = (cano.pid, cano_key.clone(), self.inner.backend.clone());
        let alive = tokio::task::spawn_blocking(move || backend.liveness(pid, &ck_check) == Liveness::Ours)
            .await
            .unwrap_or(false);
        if !alive {
            return Ok(());
        }
        let loaded = {
            let dir = sidecar_dir.to_owned();
            let ck = cano_key.clone();
            tokio::task::spawn_blocking(move || load_record(&dir, &ck)).await.ok().flatten()
        };
        let pool_key = loaded.as_ref().map(|r| r.key.clone()).unwrap_or_else(|| PoolKey {
            account_home: sidecar_dir.to_owned(),
            codex_bin: PathBuf::from("codex"),
            extra_args: vec![],
            env_fingerprint: cano_key.clone(),
        });
        let binding = CanoBinding {
            pid: cano.pid,
            escuta: cano.escuta.clone(),
            token: cano.token.clone(),
            versao: cano.versao,
        };
        let lock = self.opening_lock(&pool_key);
        let _guard = lock.lock().await;
        if let Some(slot) = self.live_slot(&pool_key) && slot.cano.pid == cano.pid {
            drop(_guard);
            return self.unsubscribe_threads(&pool_key, known_threads).await;
        }
        let connection = match self.inner.backend.connect(&binding).await {
            Ok(conn) if conn.snapshot.saiu.is_none() => conn,
            Ok(_) => return Ok(()),
            Err(err) => return Err(err),
        };
        let _slot = self.install_slot(pool_key.clone(), cano, connection, sidecar_dir.to_owned(), true);
        drop(_guard);
        self.unsubscribe_threads(&pool_key, known_threads).await
    }

    /// Solta as threads da sessão do pool gravado no sidecar quando ele não é o da chave atual: o
    /// app-server antigo segue vivo e recusaria o `thread/resume` no novo ("already has an active writer").
    /// Devolve se o pool gravado era outro.
    pub async fn release_stale(
        &self,
        recorded_cano: &Value,
        current: &PoolKey,
        sidecar_dir: &Path,
        known_threads: &HashSet<String>,
    ) -> Result<bool, RuntimeError> {
        let Some(old) = shared_pool_key(recorded_cano).filter(|old| *old != current.cano_key()) else {
            return Ok(false);
        };
        let Err(error) = self.unsubscribe_surviving_shared(recorded_cano, sidecar_dir, known_threads).await else {
            return Ok(true);
        };
        // Sem outra sessão nele (anexada ou gravada), encerrar o app-server antigo é o que solta a thread.
        // A trava de abertura do pool antigo impede um anexo novo entre a conferência e o `kill`.
        let old_key = match self.pool_key_for_cano_key(old) {
            Some(key) => Some(key),
            None => {
                let (dir, key) = (sidecar_dir.to_owned(), old.to_owned());
                tokio::task::spawn_blocking(move || load_record(&dir, &key).map(|record| record.key)).await.ok().flatten()
            }
        };
        let Some(old_key) = old_key else { return Err(error) };
        let lock = self.opening_lock(&old_key);
        let _guard = lock.lock().await;
        let in_use = self.live_slot(&old_key).is_some_and(|slot| slot.leases.load(Ordering::Acquire) > 0);
        let (dir, key, mine) = (sidecar_dir.to_owned(), old.to_owned(), known_threads.clone());
        let others = tokio::task::spawn_blocking(move || pool_used_by_others(&dir, &key, &mine)).await.unwrap_or(true);
        if in_use || others {
            tracing::warn!(pool_key = %old, code = %error.code, in_use, others, "o pool antigo não soltou a thread e segue vivo: outra sessão pode estar nele");
            return Err(error);
        }
        let Ok(cano) = serde_json::from_value::<Cano>(recorded_cano.clone()) else { return Err(error) };
        tracing::warn!(pool_key = %old, code = %error.code, "o pool antigo não soltou a thread; encerrado");
        if let Err(kill) = self.inner.backend.kill(&cano, old, sidecar_dir).await {
            tracing::warn!(pool_key = %old, code = %kill.code, "o pool antigo não encerrou");
            return Err(error);
        }
        let (dir, key) = (sidecar_dir.to_owned(), old.to_owned());
        let _ = tokio::task::spawn_blocking(move || remove_record(&dir, &key)).await;
        Ok(true)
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
                let pid = slot.cano.pid;
                let _ = tokio::task::spawn_blocking(move || remove_record_if_pid(&dir_owned, &ck, pid)).await;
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
                let pid = record.cano.pid;
                let _ = tokio::task::spawn_blocking(move || remove_record_if_pid(&dir_owned, &pk, pid)).await;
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
        let mux_cmd_tx = slot.cmd_tx.clone();
        let mut initial_reconnecting = {
            let mut map = self.inner.reconnecting_threads.lock().unwrap_or_else(|e| e.into_inner());
            map.remove(&key).unwrap_or_default()
        };
        if adopted_from_disk {
            initial_reconnecting.extend(sidecar_threads_for_pool(&sidecar_dir, &cano_key));
        }
        tokio::spawn(run_mux(MuxContext {
            pool: weak_pool,
            key,
            slot_id,
            cano,
            cano_key,
            sidecar_dir,
            connection,
            cmd_tx: mux_cmd_tx,
            cmd_rx,
            leases,
            dead,
            idle_ttl,
            backend,
            slot_exited,
            initial_reconnecting,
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
        let mut attached = reply_rx.await.ok()?;
        attached.armed = false;
        Some((
            PooledCodexConnection {
                snapshot: attached.snapshot.clone(),
                session_id: attached.session_id,
                cmd_tx: slot.cmd_tx.clone(),
                events_rx: attached.events_rx.take(),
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
    cmd_tx: mpsc::Sender<MuxCmd>,
    cmd_rx: mpsc::Receiver<MuxCmd>,
    leases: Arc<AtomicUsize>,
    dead: Arc<AtomicBool>,
    idle_ttl: Duration,
    backend: Arc<dyn PoolBackend>,
    slot_exited: Arc<Notify>,
    initial_reconnecting: HashSet<String>,
}

enum SessionMsg {
    Reliable(IoEvent),
    Droppable(IoEvent),
}

struct SessionSlot {
    deliver_tx: mpsc::Sender<SessionMsg>,
    root_thread: Option<String>,
    owned_threads: HashSet<String>,
}

fn spawn_session_delivery(events_tx: mpsc::Sender<IoEvent>, session_id: u64) -> mpsc::Sender<SessionMsg> {
    let (deliver_tx, mut deliver_rx) = mpsc::channel::<SessionMsg>(SESSION_EVENT_CAPACITY);
    tokio::spawn(async move {
        while let Some(msg) = deliver_rx.recv().await {
            match msg {
                SessionMsg::Droppable(ev) => {
                    let _ = events_tx.try_send(ev);
                }
                SessionMsg::Reliable(ev) => match events_tx.try_send(ev) {
                    Ok(()) => {}
                    Err(mpsc::error::TrySendError::Full(ev)) => {
                        if !tokio::time::timeout(RELIABLE_SEND_TIMEOUT, events_tx.send(ev))
                            .await
                            .is_ok_and(|r| r.is_ok())
                        {
                            tracing::warn!(session_id, "codex_pool: sessão lenta desconectada para preservar o multiplexador");
                            break;
                        }
                    }
                    Err(mpsc::error::TrySendError::Closed(_)) => break,
                },
            }
        }
    });
    deliver_tx
}

struct PendingRpc {
    session_id: u64,
    orig_id: Value,
    method: String,
    requested_thread_id: Option<String>,
    expires_at: Option<Instant>,
    sent_at: Instant,
}

/// Quando o processo passa a contar como mudo: o pedido da conversa mais antigo que saiu depois da última
/// linha dele, somado ao prazo. Pedido efêmero da tela fica fora: o cano descarta o vencido sem escrever.
fn unresponsive_at(pending_rpcs: &HashMap<String, PendingRpc>, last_heard_at: Instant) -> Option<Instant> {
    pending_rpcs
        .values()
        .filter(|rpc| rpc.expires_at.is_none() && rpc.sent_at >= last_heard_at)
        .map(|rpc| rpc.sent_at + UNRESPONSIVE_AFTER)
        .min()
}

enum InitState {
    NotStarted,
    InFlight {
        mux_rpc_id: String,
        mux_op_id: String,
        waiters: Vec<(u64, Value)>,
    },
    ConfirmingInitialized {
        mux_op_id: String,
        cached: Value,
        waiters: Vec<(u64, Value)>,
    },
    Done(Value),
}

struct UnsubWaiter {
    pending_ids: HashSet<String>,
    first_error: Option<RuntimeError>,
    done: oneshot::Sender<Result<(), RuntimeError>>,
}

struct HeldReconnectRequest {
    req_id: Value,
    method: String,
    thread_id: String,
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

async fn send_internal_frame(io: &IoTasks, seq: &mut u64, prefix: &str, frame: Value) -> Option<String> {
    *seq += 1;
    let op_id = format!("{prefix}:{seq}");
    let wf = WireFrame {
        operation_id: op_id.clone(),
        frame,
        ephemeral: false,
        until: None,
        guard: None,
    };
    match io.writer.try_send(wf) {
        Ok(()) => Some(op_id),
        Err(mpsc::error::TrySendError::Full(wf)) => {
            if tokio::time::timeout(RELIABLE_SEND_TIMEOUT, io.writer.send(wf)).await.is_ok_and(|r| r.is_ok()) {
                Some(op_id)
            } else {
                tracing::warn!(prefix, "codex_pool: quadro interno excedeu prazo de escrita no cano");
                None
            }
        }
        Err(mpsc::error::TrySendError::Closed(_)) => None,
    }
}

fn current_snapshot(
    base: &CanoSnapshot,
    live_pending: &BTreeMap<String, String>,
    live_inflight: &serde_json::Map<String, Value>,
) -> CanoSnapshot {
    let mut snap = base.clone();
    snap.pendentes = live_pending.values().cloned().collect();
    snap.inflight = if live_inflight.is_empty() {
        json!({})
    } else {
        json!({"codex": live_inflight})
    };
    snap
}

#[allow(clippy::too_many_arguments)]
fn evict_slow_session(
    session_id: u64,
    sessions: &mut HashMap<u64, SessionSlot>,
    thread_owners: &mut HashMap<String, u64>,
    pending_rpcs: &mut HashMap<String, PendingRpc>,
    pending_ops: &mut HashMap<String, (u64, String, Option<String>)>,
    server_req_owners: &mut HashMap<String, u64>,
    init_state: &mut InitState,
    leases: &AtomicUsize,
    idle_deadline: &mut Option<Instant>,
    idle_ttl: Duration,
) {
    if let Some(removed) = sessions.remove(&session_id) {
        tracing::warn!(session_id, "codex_pool: desconectando sessão lenta para isolar demais sessões");
        for tid in removed.owned_threads {
            if thread_owners.get(&tid) == Some(&session_id) {
                thread_owners.remove(&tid);
            }
        }
        pending_rpcs.retain(|_, rpc| rpc.session_id != session_id);
        pending_ops.retain(|_, (sid, _, _)| *sid != session_id);
        server_req_owners.retain(|_, sid| *sid != session_id);
        match init_state {
            InitState::InFlight { waiters, .. } | InitState::ConfirmingInitialized { waiters, .. } => {
                waiters.retain(|(sid, _)| *sid != session_id);
            }
            _ => {}
        }
        leases.store(sessions.len(), Ordering::Release);
        if sessions.is_empty() {
            *idle_deadline = Some(Instant::now() + idle_ttl);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn deliver_reliable(
    session_id: u64,
    event: IoEvent,
    sessions: &mut HashMap<u64, SessionSlot>,
    thread_owners: &mut HashMap<String, u64>,
    pending_rpcs: &mut HashMap<String, PendingRpc>,
    pending_ops: &mut HashMap<String, (u64, String, Option<String>)>,
    server_req_owners: &mut HashMap<String, u64>,
    init_state: &mut InitState,
    leases: &AtomicUsize,
    idle_deadline: &mut Option<Instant>,
    idle_ttl: Duration,
) {
    let failed = match sessions.get(&session_id) {
        Some(slot) => slot.deliver_tx.try_send(SessionMsg::Reliable(event)).is_err(),
        None => false,
    };
    if failed {
        evict_slow_session(
            session_id,
            sessions,
            thread_owners,
            pending_rpcs,
            pending_ops,
            server_req_owners,
            init_state,
            leases,
            idle_deadline,
            idle_ttl,
        );
    }
}

fn finish_unsub_id(
    rpc_id: &str,
    result: Result<(), RuntimeError>,
    pending_unsub_threads: &mut HashMap<String, String>,
    unsubscribed_threads: &mut HashSet<String>,
    pending_unsub_waiters: &mut Vec<UnsubWaiter>,
) {
    let tid = pending_unsub_threads.remove(rpc_id);
    if result.is_ok() && let Some(tid) = tid {
        unsubscribed_threads.insert(tid);
    }
    let err = result.err();
    let mut idx = 0;
    while idx < pending_unsub_waiters.len() {
        if pending_unsub_waiters[idx].pending_ids.remove(rpc_id) {
            if let Some(e) = &err && pending_unsub_waiters[idx].first_error.is_none() {
                pending_unsub_waiters[idx].first_error = Some(e.clone());
            }
            if pending_unsub_waiters[idx].pending_ids.is_empty() {
                let waiter = pending_unsub_waiters.swap_remove(idx);
                let _ = waiter.done.send(match waiter.first_error {
                    Some(e) => Err(e),
                    None => Ok(()),
                });
                continue;
            }
        }
        idx += 1;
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
        cmd_tx,
        mut cmd_rx,
        leases,
        dead,
        idle_ttl,
        backend,
        slot_exited,
        initial_reconnecting,
    } = ctx;

    let base_snapshot = connection.snapshot.clone();
    let mut live_pending: BTreeMap<String, String> = BTreeMap::new();
    for raw in &base_snapshot.pendentes {
        if let Ok(value) = serde_json::from_str::<Value>(raw)
            && let Some(id) = value.get("id").filter(|v| !v.is_null())
        {
            live_pending.insert(req_id_key(id), raw.clone());
        }
    }
    let mut live_inflight: serde_json::Map<String, Value> = base_snapshot
        .inflight
        .get("codex")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    let mut cano_io = connection.start(1, 256);

    let mut next_session_id: u64 = 1;
    let mut seq: u64 = 0;
    let mut sessions: HashMap<u64, SessionSlot> = HashMap::new();
    let mut thread_owners: HashMap<String, u64> = HashMap::new();
    let mut unsubscribed_threads: HashSet<String> = HashSet::new();
    let mut pending_rpcs: HashMap<String, PendingRpc> = HashMap::new();
    let mut pending_ops: HashMap<String, (u64, String, Option<String>)> = HashMap::new();
    let mut pending_unsub_threads: HashMap<String, String> = HashMap::new();
    let mut pending_unsub_ops: HashMap<String, String> = HashMap::new();
    let mut pending_unsub_waiters: Vec<UnsubWaiter> = Vec::new();
    let mut server_req_owners: HashMap<String, u64> = HashMap::new();
    let mut reconnecting_threads: HashSet<String> = initial_reconnecting;
    let mut held_reconnect_reqs: BTreeMap<String, HeldReconnectRequest> = BTreeMap::new();
    let mut reconnect_grace_deadline: Option<Instant> =
        (!reconnecting_threads.is_empty()).then(|| Instant::now() + RECONNECT_REQUEST_GRACE);
    let mut init_state = InitState::NotStarted;
    let mut idle_deadline: Option<Instant> = None;
    let mut idle_expiry_guard: Option<tokio::sync::OwnedMutexGuard<()>> = None;
    let mut kill_on_exit = false;
    let mut remove_record_on_exit = false;
    let mut drain_ack: Option<oneshot::Sender<()>> = None;
    let mut last_heard_at = Instant::now();
    let mut unresponsive = false;
    let mut mute_retry_at: Option<Instant> = None;

    loop {
        let sleep_fut = async {
            match idle_deadline {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending::<()>().await,
            }
        };
        let grace_fut = async {
            match reconnect_grace_deadline {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending::<()>().await,
            }
        };
        let mute_fut = async {
            match unresponsive_at(&pending_rpcs, last_heard_at).map(|at| mute_retry_at.map_or(at, |retry| retry.max(at))) {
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
                        let deliver_tx = spawn_session_delivery(events_tx, session_id);
                        let was_unsubscribed = known_threads.iter().any(|tid| unsubscribed_threads.contains(tid));
                        let mut slot = SessionSlot {
                            deliver_tx,
                            root_thread: None,
                            owned_threads: HashSet::new(),
                        };
                        for tid in &known_threads {
                            if !tid.is_empty() {
                                unsubscribed_threads.remove(tid);
                                reconnecting_threads.remove(tid);
                                slot.owned_threads.insert(tid.clone());
                                thread_owners.insert(tid.clone(), session_id);
                            }
                        }
                        held_reconnect_reqs.retain(|_, req| !known_threads.contains(&req.thread_id));
                        if reconnecting_threads.is_empty() && held_reconnect_reqs.is_empty() {
                            reconnect_grace_deadline = None;
                        }
                        sessions.insert(session_id, slot);
                        leases.store(sessions.len(), Ordering::Release);
                        let live_snap = current_snapshot(&base_snapshot, &live_pending, &live_inflight);
                        let snapshot = if adopt_snapshot && !was_unsubscribed {
                            filter_snapshot(&live_snap, &known_threads)
                        } else {
                            filter_snapshot(&live_snap, &HashSet::new())
                        };
                        for raw in &snapshot.pendentes {
                            if let Ok(value) = serde_json::from_str::<Value>(raw)
                                && let Some(id) = value.get("id").filter(|v| !v.is_null())
                            {
                                server_req_owners.insert(req_id_key(id), session_id);
                            }
                        }
                        let attach_reply = AttachReply {
                            session_id,
                            snapshot,
                            events_rx: Some(events_rx),
                            was_unsubscribed,
                            cmd_tx: cmd_tx.clone(),
                            armed: true,
                        };
                        if let Err(mut rejected) = reply.send(attach_reply) {
                            rejected.armed = false;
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
                        if !sessions.contains_key(&session_id) {
                            continue;
                        }
                        let orig_op_id = frame.operation_id.clone();
                        let method = frame.frame.get("method").and_then(Value::as_str).map(str::to_owned);
                        let has_id = frame.frame.get("id").is_some_and(|v| !v.is_null());

                        match (method.as_deref(), has_id) {
                            (Some("initialize"), true) => {
                                let orig_id = frame.frame["id"].clone();
                                match &mut init_state {
                                    InitState::Done(cached) => {
                                        let cached = cached.clone();
                                        deliver_reliable(
                                            session_id,
                                            IoEvent::WriteAck { operation_id: orig_op_id, outcome: WriteOutcome::Written },
                                            &mut sessions, &mut thread_owners, &mut pending_rpcs, &mut pending_ops,
                                            &mut server_req_owners, &mut init_state, &leases, &mut idle_deadline, idle_ttl,
                                        );
                                        deliver_reliable(
                                            session_id,
                                            IoEvent::Line(json!({"id": orig_id, "result": cached})),
                                            &mut sessions, &mut thread_owners, &mut pending_rpcs, &mut pending_ops,
                                            &mut server_req_owners, &mut init_state, &leases, &mut idle_deadline, idle_ttl,
                                        );
                                    }
                                    InitState::InFlight { waiters, .. }
                                    | InitState::ConfirmingInitialized { waiters, .. } => {
                                        waiters.push((session_id, orig_id));
                                        deliver_reliable(
                                            session_id,
                                            IoEvent::WriteAck { operation_id: orig_op_id, outcome: WriteOutcome::Written },
                                            &mut sessions, &mut thread_owners, &mut pending_rpcs, &mut pending_ops,
                                            &mut server_req_owners, &mut init_state, &leases, &mut idle_deadline, idle_ttl,
                                        );
                                    }
                                    InitState::NotStarted => {
                                        seq += 1;
                                        let mux_rpc_id = format!("mux:init:{seq}");
                                        let mux_op_id = format!("muxop:{session_id}:{seq}");
                                        frame.frame["id"] = Value::String(mux_rpc_id.clone());
                                        frame.operation_id = mux_op_id.clone();
                                        pending_ops.insert(mux_op_id.clone(), (session_id, orig_op_id.clone(), None));
                                        init_state = InitState::InFlight {
                                            mux_rpc_id,
                                            mux_op_id: mux_op_id.clone(),
                                            waiters: vec![(session_id, orig_id)],
                                        };
                                        if cano_io.writer.send(frame).await.is_err() {
                                            pending_ops.remove(&mux_op_id);
                                            init_state = InitState::NotStarted;
                                            deliver_reliable(
                                                session_id,
                                                IoEvent::WriteAck { operation_id: orig_op_id, outcome: WriteOutcome::NotWritten },
                                                &mut sessions, &mut thread_owners, &mut pending_rpcs, &mut pending_ops,
                                                &mut server_req_owners, &mut init_state, &leases, &mut idle_deadline, idle_ttl,
                                            );
                                        }
                                    }
                                }
                            }
                            (Some("initialized"), false) => {
                                deliver_reliable(
                                    session_id,
                                    IoEvent::WriteAck { operation_id: orig_op_id, outcome: WriteOutcome::Written },
                                    &mut sessions, &mut thread_owners, &mut pending_rpcs, &mut pending_ops,
                                    &mut server_req_owners, &mut init_state, &leases, &mut idle_deadline, idle_ttl,
                                );
                            }
                            (Some(method_name), true) => {
                                let orig_id = frame.frame["id"].clone();
                                let requested_thread_id = frame
                                    .frame
                                    .pointer("/params/threadId")
                                    .and_then(Value::as_str)
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_owned);
                                if let Some(tid) = requested_thread_id.as_deref() {
                                    unsubscribed_threads.remove(tid);
                                    reconnecting_threads.remove(tid);
                                    register_thread(&mut thread_owners, &mut sessions, tid, session_id);
                                    if matches!(method_name, "thread/resume")
                                        && let Some(slot) = sessions.get_mut(&session_id)
                                    {
                                        slot.root_thread = Some(tid.to_owned());
                                    }
                                }
                                let now = Instant::now();
                                if frame.ephemeral || pending_rpcs.len() > 64 {
                                    pending_rpcs.retain(|_, rpc| rpc.expires_at.is_none_or(|exp| exp > now));
                                }
                                seq += 1;
                                let mux_rpc_id = format!("mux:{session_id}:{seq}");
                                let mux_op_id = format!("muxop:{session_id}:{seq}");
                                let ephemeral = frame.ephemeral;
                                let expires_at = ephemeral.then(|| {
                                    frame.until.unwrap_or(now) + Duration::from_secs(30)
                                });
                                pending_rpcs.insert(mux_rpc_id.clone(), PendingRpc {
                                    session_id,
                                    orig_id,
                                    method: method_name.to_owned(),
                                    requested_thread_id,
                                    expires_at,
                                    sent_at: now,
                                });
                                frame.frame["id"] = Value::String(mux_rpc_id.clone());
                                frame.operation_id = mux_op_id.clone();
                                if ephemeral {
                                    if cano_io.ui_writer.try_send(frame).is_err() {
                                        pending_rpcs.remove(&mux_rpc_id);
                                    }
                                } else {
                                    pending_ops.insert(mux_op_id.clone(), (session_id, orig_op_id.clone(), Some(mux_rpc_id.clone())));
                                    if cano_io.writer.send(frame).await.is_err() {
                                        pending_rpcs.remove(&mux_rpc_id);
                                        pending_ops.remove(&mux_op_id);
                                        deliver_reliable(
                                            session_id,
                                            IoEvent::WriteAck { operation_id: orig_op_id, outcome: WriteOutcome::NotWritten },
                                            &mut sessions, &mut thread_owners, &mut pending_rpcs, &mut pending_ops,
                                            &mut server_req_owners, &mut init_state, &leases, &mut idle_deadline, idle_ttl,
                                        );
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
                                    pending_ops.insert(mux_op_id.clone(), (session_id, orig_op_id.clone(), None));
                                    if cano_io.writer.send(frame).await.is_err() {
                                        pending_ops.remove(&mux_op_id);
                                        deliver_reliable(
                                            session_id,
                                            IoEvent::WriteAck { operation_id: orig_op_id, outcome: WriteOutcome::NotWritten },
                                            &mut sessions, &mut thread_owners, &mut pending_rpcs, &mut pending_ops,
                                            &mut server_req_owners, &mut init_state, &leases, &mut idle_deadline, idle_ttl,
                                        );
                                    }
                                }
                            }
                            (None, true) => {
                                // Resposta do cliente para um pedido do servidor: preserva o `id` original do servidor.
                                if let Some(id) = frame.frame.get("id") {
                                    let key_id = req_id_key(id);
                                    server_req_owners.remove(&key_id);
                                    live_pending.remove(&key_id);
                                }
                                seq += 1;
                                let mux_op_id = format!("muxop:{session_id}:{seq}");
                                pending_ops.insert(mux_op_id.clone(), (session_id, orig_op_id.clone(), None));
                                frame.operation_id = mux_op_id.clone();
                                if cano_io.writer.send(frame).await.is_err() {
                                    pending_ops.remove(&mux_op_id);
                                    deliver_reliable(
                                        session_id,
                                        IoEvent::WriteAck { operation_id: orig_op_id, outcome: WriteOutcome::NotWritten },
                                        &mut sessions, &mut thread_owners, &mut pending_rpcs, &mut pending_ops,
                                        &mut server_req_owners, &mut init_state, &leases, &mut idle_deadline, idle_ttl,
                                    );
                                }
                            }
                            (None, false) => {
                                deliver_reliable(
                                    session_id,
                                    IoEvent::WriteAck { operation_id: orig_op_id, outcome: WriteOutcome::NotWritten },
                                    &mut sessions, &mut thread_owners, &mut pending_rpcs, &mut pending_ops,
                                    &mut server_req_owners, &mut init_state, &leases, &mut idle_deadline, idle_ttl,
                                );
                            }
                        }
                    }
                    MuxCmd::Detach { session_id, unsubscribe, done } => {
                        let mut waiting_ids = HashSet::new();
                        let mut first_error = None;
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
                                    seq += 1;
                                    let unsub_id = format!("mux:unsub:{seq}");
                                    let frame = json!({
                                        "jsonrpc": "2.0",
                                        "id": unsub_id.clone(),
                                        "method": "thread/unsubscribe",
                                        "params": { "threadId": tid }
                                    });
                                    if let Some(op_id) = send_internal_frame(&cano_io, &mut seq, "muxunsub", frame).await {
                                        pending_unsub_threads.insert(unsub_id.clone(), tid);
                                        pending_unsub_ops.insert(op_id, unsub_id.clone());
                                        waiting_ids.insert(unsub_id);
                                    } else if first_error.is_none() {
                                        first_error = Some(RuntimeError::new(
                                            "codex_pool_unsubscribe",
                                            "não foi possível enviar thread/unsubscribe ao cano",
                                        ));
                                    }
                                }
                            }
                            pending_rpcs.retain(|_, rpc| rpc.session_id != session_id);
                            pending_ops.retain(|_, (sid, _, _)| *sid != session_id);
                            server_req_owners.retain(|_, sid| *sid != session_id);
                            match &mut init_state {
                                InitState::InFlight { waiters, .. }
                                | InitState::ConfirmingInitialized { waiters, .. } => {
                                    waiters.retain(|(sid, _)| *sid != session_id);
                                }
                                _ => {}
                            }
                            leases.store(sessions.len(), Ordering::Release);
                            if sessions.is_empty() {
                                idle_deadline = Some(Instant::now() + idle_ttl);
                            }
                        }
                        if let Some(done) = done {
                            if waiting_ids.is_empty() {
                                let _ = done.send(match first_error {
                                    Some(e) => Err(e),
                                    None => Ok(()),
                                });
                            } else {
                                pending_unsub_waiters.push(UnsubWaiter {
                                    pending_ids: waiting_ids,
                                    first_error,
                                    done,
                                });
                            }
                        }
                    }
                    MuxCmd::UnsubscribeThreads { threads, done } => {
                        let mut waiting_ids = HashSet::new();
                        let mut first_error = None;
                        for tid in threads {
                            seq += 1;
                            let id = format!("mux:unsub:{seq}");
                            let frame = json!({
                                "jsonrpc": "2.0",
                                "id": id.clone(),
                                "method": "thread/unsubscribe",
                                "params": { "threadId": tid }
                            });
                            if let Some(op_id) = send_internal_frame(&cano_io, &mut seq, "muxunsub", frame).await {
                                pending_unsub_threads.insert(id.clone(), tid);
                                pending_unsub_ops.insert(op_id, id.clone());
                                waiting_ids.insert(id);
                            } else if first_error.is_none() {
                                first_error = Some(RuntimeError::new(
                                    "codex_pool_unsubscribe",
                                    "não foi possível enviar thread/unsubscribe ao cano",
                                ));
                            }
                        }
                        if waiting_ids.is_empty() {
                            let _ = done.send(match first_error {
                                Some(e) => Err(e),
                                None => Ok(()),
                            });
                        } else {
                            pending_unsub_waiters.push(UnsubWaiter {
                                pending_ids: waiting_ids,
                                first_error,
                                done,
                            });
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
                        if let Some(unsub_rpc_id) = pending_unsub_ops.remove(&operation_id)
                            && outcome != WriteOutcome::Written
                        {
                            finish_unsub_id(
                                &unsub_rpc_id,
                                Err(RuntimeError::new("codex_pool_unsubscribe", "thread/unsubscribe não confirmado na escrita")),
                                &mut pending_unsub_threads,
                                &mut unsubscribed_threads,
                                &mut pending_unsub_waiters,
                            );
                            continue;
                        }
                        if matches!(&init_state, InitState::ConfirmingInitialized { mux_op_id, .. } if mux_op_id == &operation_id) {
                            let InitState::ConfirmingInitialized { cached, waiters, .. } =
                                std::mem::replace(&mut init_state, InitState::NotStarted)
                            else {
                                unreachable!()
                            };
                            match outcome {
                                WriteOutcome::Written => {
                                    init_state = InitState::Done(cached.clone());
                                    for (sid, orig_id) in waiters {
                                        deliver_reliable(
                                            sid,
                                            IoEvent::Line(json!({"id": orig_id, "result": cached.clone()})),
                                            &mut sessions, &mut thread_owners, &mut pending_rpcs, &mut pending_ops,
                                            &mut server_req_owners, &mut init_state, &leases, &mut idle_deadline, idle_ttl,
                                        );
                                    }
                                }
                                WriteOutcome::NotWritten => {
                                    for (sid, orig_id) in waiters {
                                        deliver_reliable(
                                            sid,
                                            IoEvent::Line(json!({"id": orig_id, "error": {"code": -32000, "message": "initialized não escrito"}})),
                                            &mut sessions, &mut thread_owners, &mut pending_rpcs, &mut pending_ops,
                                            &mut server_req_owners, &mut init_state, &leases, &mut idle_deadline, idle_ttl,
                                        );
                                    }
                                }
                                WriteOutcome::Unknown => {
                                    // Escrita incerta de `initialized`: fecha o transporte para recuperação sem declarar sucesso em cache.
                                    remove_slot_if_current(&pool, &key, slot_id, &dead);
                                    sessions.clear();
                                    leases.store(0, Ordering::Release);
                                    break;
                                }
                            }
                            continue;
                        }
                        let failed_init = matches!(
                            &init_state,
                            InitState::InFlight { mux_op_id, .. } if mux_op_id == &operation_id
                        ) && outcome != WriteOutcome::Written;
                        if let Some((sid, orig_op_id, rpc_id)) = pending_ops.remove(&operation_id) {
                            if outcome == WriteOutcome::NotWritten && let Some(rpc_id) = rpc_id {
                                pending_rpcs.remove(&rpc_id);
                            }
                            deliver_reliable(
                                sid,
                                IoEvent::WriteAck { operation_id: orig_op_id, outcome },
                                &mut sessions, &mut thread_owners, &mut pending_rpcs, &mut pending_ops,
                                &mut server_req_owners, &mut init_state, &leases, &mut idle_deadline, idle_ttl,
                            );
                        }
                        if failed_init
                            && let InitState::InFlight { waiters, .. } = std::mem::replace(&mut init_state, InitState::NotStarted)
                        {
                            for (sid, orig_id) in waiters {
                                deliver_reliable(
                                    sid,
                                    IoEvent::Line(json!({"id": orig_id, "error": {"code": -32000, "message": "initialize não escrito"}})),
                                    &mut sessions, &mut thread_owners, &mut pending_rpcs, &mut pending_ops,
                                    &mut server_req_owners, &mut init_state, &leases, &mut idle_deadline, idle_ttl,
                                );
                            }
                        }
                    }
                    Some(IoEvent::WriteGuardAck { operation_id, outcome, error }) => {
                        if let Some((sid, orig_op_id, rpc_id)) = pending_ops.remove(&operation_id) {
                            if outcome == WriteOutcome::NotWritten && let Some(rpc_id) = rpc_id {
                                pending_rpcs.remove(&rpc_id);
                            }
                            deliver_reliable(
                                sid,
                                IoEvent::WriteGuardAck { operation_id: orig_op_id, outcome, error },
                                &mut sessions, &mut thread_owners, &mut pending_rpcs, &mut pending_ops,
                                &mut server_req_owners, &mut init_state, &leases, &mut idle_deadline, idle_ttl,
                            );
                        }
                    }
                    Some(IoEvent::Stderr(text)) => {
                        for slot in sessions.values() {
                            let _ = slot.deliver_tx.try_send(SessionMsg::Droppable(IoEvent::Stderr(text.clone())));
                        }
                    }
                    Some(IoEvent::End { code }) => {
                        remove_slot_if_current(&pool, &key, slot_id, &dead);
                        if code.is_some() {
                            remove_record_on_exit = true;
                        }
                        // Se o processo encerrou (`code.is_some()`), todas as threads já foram descarregadas.
                        let unsub_outcome = if code.is_some() {
                            Ok(())
                        } else {
                            Err(RuntimeError::new("codex_pool_unsubscribe", "conexão encerrada antes da confirmação de thread/unsubscribe"))
                        };
                        for waiter in pending_unsub_waiters.drain(..) {
                            let _ = waiter.done.send(unsub_outcome.clone());
                        }
                        for (_, slot) in sessions.drain() {
                            let _ = slot.deliver_tx.try_send(SessionMsg::Reliable(IoEvent::End { code }));
                        }
                        leases.store(0, Ordering::Release);
                        break;
                    }
                    None => {
                        // Queda de socket sem `cano_saiu`: remove slot em memória mas preserva o
                        // registro em disco e as threads conhecidas para `reconnect_slot` religar ao mesmo cano.
                        if let Some(pool_arc) = pool.upgrade() {
                            let remembered: HashSet<String> = thread_owners
                                .keys()
                                .cloned()
                                .chain(reconnecting_threads.iter().cloned())
                                .collect();
                            if !remembered.is_empty() {
                                pool_arc
                                    .reconnecting_threads
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .entry(key.clone())
                                    .or_default()
                                    .extend(remembered);
                            }
                        }
                        for waiter in pending_unsub_waiters.drain(..) {
                            let _ = waiter.done.send(Err(RuntimeError::new(
                                "codex_pool_unsubscribe",
                                "socket perdido antes da confirmação de thread/unsubscribe",
                            )));
                        }
                        remove_slot_if_current(&pool, &key, slot_id, &dead);
                        sessions.clear();
                        leases.store(0, Ordering::Release);
                        break;
                    }
                    Some(IoEvent::Line(mut line)) => {
                        last_heard_at = Instant::now();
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
                                        if already {
                                            init_state = InitState::Done(cached.clone());
                                            for (sid, orig_id) in waiters {
                                                deliver_reliable(
                                                    sid,
                                                    IoEvent::Line(json!({"id": orig_id, "result": cached.clone()})),
                                                    &mut sessions, &mut thread_owners, &mut pending_rpcs, &mut pending_ops,
                                                    &mut server_req_owners, &mut init_state, &leases, &mut idle_deadline, idle_ttl,
                                                );
                                            }
                                        } else if let Some(init_op_id) = send_internal_frame(
                                            &cano_io,
                                            &mut seq,
                                            "muxinit",
                                            json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}),
                                        ).await {
                                            init_state = InitState::ConfirmingInitialized {
                                                mux_op_id: init_op_id,
                                                cached,
                                                waiters,
                                            };
                                        } else {
                                            // Sem conseguir enfileirar `initialized`, não declara handshake concluído.
                                            for (sid, orig_id) in waiters {
                                                deliver_reliable(
                                                    sid,
                                                    IoEvent::Line(json!({"id": orig_id, "error": {"code": -32000, "message": "initialized não escrito"}})),
                                                    &mut sessions, &mut thread_owners, &mut pending_rpcs, &mut pending_ops,
                                                    &mut server_req_owners, &mut init_state, &leases, &mut idle_deadline, idle_ttl,
                                                );
                                            }
                                        }
                                    } else {
                                        let err = line["error"].clone();
                                        for (sid, orig_id) in waiters {
                                            deliver_reliable(
                                                sid,
                                                IoEvent::Line(json!({"id": orig_id, "error": err.clone()})),
                                                &mut sessions, &mut thread_owners, &mut pending_rpcs, &mut pending_ops,
                                                &mut server_req_owners, &mut init_state, &leases, &mut idle_deadline, idle_ttl,
                                            );
                                        }
                                    }
                                    continue;
                                }
                                if id_str.starts_with("mux:unsub:") {
                                    let res = if line.get("error").is_none_or(Value::is_null) {
                                        Ok(())
                                    } else {
                                        let msg = line["error"]["message"]
                                            .as_str()
                                            .unwrap_or("Codex recusou thread/unsubscribe");
                                        Err(RuntimeError::new("codex_pool_unsubscribe", msg))
                                    };
                                    let released = res.as_ref().ok().and_then(|_| pending_unsub_threads.get(&id_str).cloned());
                                    finish_unsub_id(
                                        &id_str,
                                        res,
                                        &mut pending_unsub_threads,
                                        &mut unsubscribed_threads,
                                        &mut pending_unsub_waiters,
                                    );
                                    if let Some(tid) = released {
                                        reconnecting_threads.remove(&tid);
                                        // Slot adotado só para soltar threads nunca recebe sessão: sem prazo, o app-server ficaria vivo.
                                        if sessions.is_empty() && reconnecting_threads.is_empty() && idle_deadline.is_none() {
                                            idle_deadline = Some(Instant::now() + idle_ttl);
                                        }
                                    }
                                    continue;
                                }
                                if let Some(rpc) = pending_rpcs.remove(&id_str) {
                                    if line.get("error").is_none_or(Value::is_null)
                                        && matches!(rpc.method.as_str(), "thread/start" | "thread/resume")
                                        && let Some(result) = line.get("result").filter(|v| v.is_object())
                                        && let Ok(parsed) = serde_json::from_value::<hangar_codex::proto::ThreadResumeResponse>(result.clone())
                                        && !parsed.thread.id.is_empty()
                                        && (rpc.method != "thread/resume"
                                            || rpc.requested_thread_id.as_deref() == Some(parsed.thread.id.as_str()))
                                    {
                                        let tid = parsed.thread.id;
                                        unsubscribed_threads.remove(&tid);
                                        reconnecting_threads.remove(&tid);
                                        if rpc.method == "thread/start" {
                                            // `/clear` inicia uma conversa nova: descarrega as threads anteriores após validar a resposta.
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
                                                seq += 1;
                                                let unsub_id = format!("mux:unsub:{seq}");
                                                if let Some(op_id) = send_internal_frame(
                                                    &cano_io,
                                                    &mut seq,
                                                    "muxunsub",
                                                    json!({
                                                        "jsonrpc": "2.0",
                                                        "id": unsub_id.clone(),
                                                        "method": "thread/unsubscribe",
                                                        "params": { "threadId": prev }
                                                    }),
                                                ).await {
                                                    pending_unsub_threads.insert(unsub_id.clone(), prev);
                                                    pending_unsub_ops.insert(op_id, unsub_id);
                                                }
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
                                    deliver_reliable(
                                        rpc.session_id,
                                        IoEvent::Line(line),
                                        &mut sessions, &mut thread_owners, &mut pending_rpcs, &mut pending_ops,
                                        &mut server_req_owners, &mut init_state, &leases, &mut idle_deadline, idle_ttl,
                                    );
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
                            let key_id = req_id_key(&req_id);
                            let tid = extract_thread_id(&method, &line["params"]).map(str::to_owned);
                            let owner = tid.as_deref().and_then(|t| thread_owners.get(t).copied());
                            if let Some(sid) = owner && sessions.contains_key(&sid) {
                                live_pending.insert(key_id.clone(), line.to_string());
                                server_req_owners.insert(key_id, sid);
                                deliver_reliable(
                                    sid,
                                    IoEvent::Line(line),
                                    &mut sessions, &mut thread_owners, &mut pending_rpcs, &mut pending_ops,
                                    &mut server_req_owners, &mut init_state, &leases, &mut idle_deadline, idle_ttl,
                                );
                            } else if let Some(tid) = tid.filter(|t| reconnecting_threads.contains(t)) {
                                // Thread conhecida ainda religando após queda/reinício: segura no snapshot vivo até o `Attach`.
                                live_pending.insert(key_id.clone(), line.to_string());
                                held_reconnect_reqs.insert(key_id, HeldReconnectRequest { req_id, method, thread_id: tid });
                                if reconnect_grace_deadline.is_none() {
                                    reconnect_grace_deadline = Some(Instant::now() + RECONNECT_REQUEST_GRACE);
                                }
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
                                ) {
                                    if let Some(&owner) = thread_owners.get(parent) {
                                        register_thread(&mut thread_owners, &mut sessions, child, owner);
                                    } else if reconnecting_threads.contains(parent) {
                                        reconnecting_threads.insert(child.to_owned());
                                    }
                                }
                            } else if matches!(method.as_str(), "item/started" | "item/completed")
                                && let Some(item) = params.get("item")
                            {
                                let tid = params.get("threadId").and_then(Value::as_str);
                                register_collab_children(item, tid, &mut thread_owners, &mut sessions);
                            }

                            let tid = extract_thread_id(&method, params).map(str::to_owned);
                            // Mantém o snapshot vivo atualizado mesmo para sessões que ainda não religaram.
                            match method.as_str() {
                                "turn/started" => {
                                    if let Some(t) = tid.as_deref() {
                                        let turn_id = params.pointer("/turn/id").and_then(Value::as_str).unwrap_or("");
                                        live_inflight.insert(t.to_owned(), json!({"turnId": turn_id, "text": ""}));
                                    }
                                }
                                "item/agentMessage/delta" => {
                                    if let (Some(t), Some(delta)) = (tid.as_deref(), params.get("delta").and_then(Value::as_str)) {
                                        let entry = live_inflight
                                            .entry(t.to_owned())
                                            .or_insert_with(|| json!({"turnId": params.get("turnId").and_then(Value::as_str).unwrap_or(""), "text": ""}));
                                        if let Some(text) = entry.get("text").and_then(Value::as_str) {
                                            let mut next = text.to_owned();
                                            next.push_str(delta);
                                            entry["text"] = Value::String(next);
                                        }
                                    }
                                }
                                "turn/completed" => {
                                    if let Some(t) = tid.as_deref() {
                                        live_inflight.remove(t);
                                    }
                                }
                                _ => {}
                            }

                            let mut target_sid = tid.as_deref().and_then(|t| thread_owners.get(t).copied());
                            if method == "serverRequest/resolved"
                                && let Some(req_id) = params.get("requestId")
                            {
                                let key_id = req_id_key(req_id);
                                live_pending.remove(&key_id);
                                held_reconnect_reqs.remove(&key_id);
                                let from_req = server_req_owners.remove(&key_id);
                                if target_sid.is_none() {
                                    target_sid = from_req;
                                }
                            }
                            if let Some(sid) = target_sid {
                                if is_droppable_delta(&method) {
                                    if let Some(slot) = sessions.get(&sid) {
                                        let _ = slot.deliver_tx.try_send(SessionMsg::Droppable(IoEvent::Line(line)));
                                    }
                                } else {
                                    deliver_reliable(
                                        sid,
                                        IoEvent::Line(line),
                                        &mut sessions, &mut thread_owners, &mut pending_rpcs, &mut pending_ops,
                                        &mut server_req_owners, &mut init_state, &leases, &mut idle_deadline, idle_ttl,
                                    );
                                }
                            } else if tid.is_none() {
                                // Notificações globais da conta (`account/rateLimits/updated`, `account/updated`, avisos).
                                for slot in sessions.values() {
                                    let _ = slot.deliver_tx.try_send(SessionMsg::Droppable(IoEvent::Line(line.clone())));
                                }
                            }
                        }
                    }
                }
            }
            _ = grace_fut => {
                reconnect_grace_deadline = None;
                reconnecting_threads.clear();
                // Quem não religou na janela não segura mais o slot sem sessão.
                if sessions.is_empty() && idle_deadline.is_none() {
                    idle_deadline = Some(Instant::now() + idle_ttl);
                }
                for (key_id, held) in std::mem::take(&mut held_reconnect_reqs) {
                    live_pending.remove(&key_id);
                    let _ = send_internal_frame(
                        &cano_io,
                        &mut seq,
                        "muxerr",
                        json!({
                            "jsonrpc": "2.0",
                            "id": held.req_id,
                            "error": {
                                "code": -32601,
                                "message": format!("thread desconhecida para {}", held.method)
                            }
                        }),
                    ).await;
                }
            }
            _ = mute_fut => {
                // A trava de abertura vai do slot fora do mapa até o registro apagado: quem abre nesse meio
                // adotaria o processo que está morrendo. Ocupada por outro, tenta de novo logo.
                if let Some(pool_arc) = pool.upgrade() {
                    let Ok(open_guard) = pool_arc.opening_lock(&key).try_lock_owned() else {
                        mute_retry_at = Some(Instant::now() + Duration::from_millis(50));
                        continue;
                    };
                    idle_expiry_guard = Some(open_guard);
                }
                tracing::warn!(pool_key = %cano_key, sessions = sessions.len(), "codex app-server sem responder; encerrando para as sessões subirem outro");
                remove_slot_if_current(&pool, &key, slot_id, &dead);
                kill_on_exit = true;
                remove_record_on_exit = true;
                unresponsive = true;
                break;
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
    // Solta `cmd_rx` antes de aguardar `opening_lock` ou `cano_io.stop`, liberando qualquer
    // `Attach`/`DrainNow`/`UnsubscribeThreads` enfileirado enquanto o chamador segura a trava.
    drop(cmd_rx);
    cano_io.stop().await;
    if kill_on_exit {
        let killed = if unresponsive {
            backend.kill_unresponsive(&cano, &cano_key, &sidecar_dir).await
        } else {
            backend.kill(&cano, &cano_key, &sidecar_dir).await
        };
        if let Err(err) = killed {
            if unresponsive {
                // O registro fica: quem religar adota o mesmo processo, e o prazo tenta matá-lo de novo.
                remove_record_on_exit = false;
                tracing::error!(pool_key = %cano_key, pid = cano.pid, code = %err.code, "codex app-server mudo não morreu; o registro fica para nova tentativa");
            } else {
                tracing::warn!(pool_key = %cano_key, code = %err.code, "cano compartilhado do Codex não encerrou na limpeza do pool");
            }
        }
    }
    if remove_record_on_exit {
        // Quando `drain_ack` está presente, `drain_account` já segura `opening_lock(&key)` enquanto espera `done`.
        let _record_guard = if idle_expiry_guard.is_none()
            && drain_ack.is_none()
            && let Some(pool_arc) = pool.upgrade()
        {
            Some(pool_arc.opening_lock(&key).lock_owned().await)
        } else {
            None
        };
        let dir = sidecar_dir.clone();
        let ck = cano_key.clone();
        let expected_pid = cano.pid;
        let _ = tokio::task::spawn_blocking(move || remove_record_if_pid(&dir, &ck, expected_pid)).await;
    }
    drop(idle_expiry_guard);
    if unresponsive {
        // Só depois do kill e do registro: quem religa sobe outro em vez de adotar o mudo.
        for waiter in pending_unsub_waiters.drain(..) {
            let _ = waiter.done.send(Ok(()));
        }
        let ends = sessions.drain().map(|(session_id, slot)| async move {
            let end = SessionMsg::Reliable(IoEvent::End { code: Some(UNRESPONSIVE_EXIT) });
            if !tokio::time::timeout(RELIABLE_SEND_TIMEOUT, slot.deliver_tx.send(end)).await.is_ok_and(|sent| sent.is_ok()) {
                tracing::warn!(session_id, "codex_pool: a sessão não recebeu a saída do processo mudo; ela vê o canal fechado");
            }
        });
        futures_util::future::join_all(ends).await;
        leases.store(0, Ordering::Release);
    }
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
                    Some("thread/unsubscribe") => {
                        write_cano_output(&mut w, json!({"id": frame["id"], "result": {"status": "unsubscribed"}})).await;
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
                    Some("thread/unsubscribe") => {
                        write_cano_output(&mut w, json!({"id": frame["id"], "result": {"status": "unsubscribed"}})).await;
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
        res_a.connection.start(1, 32).stop_preserving_threads().await;
        res_b.connection.start(1, 32).stop_preserving_threads().await;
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

        let server_task = tokio::spawn(async move {
            let (_pid, stream) = connected_rx.recv().await.unwrap();
            let (r, mut w) = tokio::io::split(stream);
            let mut reader = BufReader::new(r);
            while let Some((op, frame)) = read_cano_input(&mut reader).await {
                write_cano_ack(&mut w, &op).await;
                if frame["method"].as_str() == Some("thread/unsubscribe") {
                    write_cano_output(&mut w, json!({"id": frame["id"], "result": {"status": "unsubscribed"}})).await;
                }
            }
        });

        let pool = CodexSharedPool::with_backend(Duration::from_secs(60), backend.clone());
        let threads_a: HashSet<String> = ["thr-a".into()].into_iter().collect();
        let first = pool
            .acquire(key.clone(), test_launch(), &sidecars, &threads_a, Some(surviving_pid), Some(&cano_key))
            .await
            .unwrap();
        assert!(!first.fresh_thread, "primeira adoção reaproveita thread viva");
        first.connection.start(1, 32).stop().await;

        let second = pool
            .acquire(key.clone(), test_launch(), &sidecars, &threads_a, Some(surviving_pid), Some(&cano_key))
            .await
            .unwrap();
        assert!(second.fresh_thread, "após detach + unsubscribe, reanexar pede thread/resume fresco");
        second.connection.start(1, 32).stop().await;
        server_task.abort();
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
        pool.unsubscribe_threads(&key, &targets).await.unwrap();
        assert_eq!(*seen.lock().unwrap(), vec!["thr-reload".to_owned()]);
        io_a.stop_preserving_threads().await;
        server_task.abort();
    }

    #[tokio::test]
    async fn unsubscribe_error_is_propagated_on_reload_and_stop_checked() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let (backend, mut connected_rx) = MockBackend::new();
        let pool = CodexSharedPool::with_backend(Duration::from_secs(60), backend.clone());
        let key = test_key(&home);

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
                        write_cano_output(&mut w, json!({"id": frame["id"], "result": {"thread": {"id": "thr-err"}}})).await;
                    }
                    Some("thread/unsubscribe") => {
                        write_cano_output(&mut w, json!({"id": frame["id"], "error": {"code": -32603, "message": "busy"}})).await;
                    }
                    _ => {}
                }
            }
        });

        let a = pool.acquire(key.clone(), test_launch(), &sidecars, &HashSet::new(), None, None).await.unwrap();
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

        let err = pool.unsubscribe_threads(&key, &HashSet::from(["thr-err".into()])).await.unwrap_err();
        assert_eq!(err.code, "codex_pool_unsubscribe");

        let stop_err = io_a.stop_checked().await.unwrap_err();
        assert_eq!(stop_err.code, "codex_pool_unsubscribe");
        server_task.abort();
    }

    #[tokio::test]
    async fn initialized_write_ack_required_before_caching_done() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let (backend, mut connected_rx) = MockBackend::new();
        let pool = CodexSharedPool::with_backend(Duration::from_secs(60), backend.clone());
        let key = test_key(&home);

        let (release_ack_tx, release_ack_rx) = oneshot::channel::<()>();
        let (inited_seen_tx, inited_seen_rx) = oneshot::channel::<()>();
        let server_task = tokio::spawn(async move {
            let (_pid, stream) = connected_rx.recv().await.unwrap();
            let (r, mut w) = tokio::io::split(stream);
            let mut reader = BufReader::new(r);
            let mut release_rx = Some(release_ack_rx);
            let mut seen_tx = Some(inited_seen_tx);
            while let Some((op, frame)) = read_cano_input(&mut reader).await {
                match frame["method"].as_str() {
                    Some("initialize") => {
                        write_cano_ack(&mut w, &op).await;
                        write_cano_output(&mut w, json!({"id": frame["id"], "result": {"userAgent": "codex/ack"}})).await;
                    }
                    Some("initialized") => {
                        if let Some(tx) = seen_tx.take() {
                            let _ = tx.send(());
                        }
                        if let Some(rx) = release_rx.take() {
                            let _ = rx.await;
                        }
                        write_cano_ack(&mut w, &op).await;
                    }
                    _ => {
                        write_cano_ack(&mut w, &op).await;
                    }
                }
            }
        });

        let a = pool.acquire(key.clone(), test_launch(), &sidecars, &HashSet::new(), None, None).await.unwrap();
        let b = pool.acquire(key.clone(), test_launch(), &sidecars, &HashSet::new(), None, None).await.unwrap();
        let mut io_a = a.connection.start(1, 32);
        let mut io_b = b.connection.start(1, 32);

        io_a.writer.send(WireFrame {
            operation_id: "a-init".into(),
            frame: json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
            ephemeral: false, until: None, guard: None,
        }).await.unwrap();

        tokio::time::timeout(Duration::from_secs(5), inited_seen_rx).await.unwrap().unwrap();
        // Enquanto `initialized` não recebeu WriteAck, o resultado ainda não foi liberado nem para A nem para B.
        io_b.writer.send(WireFrame {
            operation_id: "b-init".into(),
            frame: json!({"jsonrpc": "2.0", "id": 9, "method": "initialize", "params": {}}),
            ephemeral: false, until: None, guard: None,
        }).await.unwrap();

        let _ = release_ack_tx.send(());
        let resp_a = next_line(&mut io_a.events).await;
        let resp_b = next_line(&mut io_b.events).await;
        assert_eq!(resp_a["id"], 1);
        assert_eq!(resp_a["result"]["userAgent"], "codex/ack");
        assert_eq!(resp_b["id"], 9);
        assert_eq!(resp_b["result"]["userAgent"], "codex/ack");

        io_a.stop_preserving_threads().await;
        io_b.stop_preserving_threads().await;
        server_task.abort();
    }

    #[tokio::test]
    async fn live_snapshot_drops_resolved_pending_approval_before_next_attach() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let (backend, mut connected_rx) = MockBackend::new();
        let key = test_key(&home);
        let cano_key = key.cano_key();

        let surviving_pid = 6161u32;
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
            ],
            ultimo_result: None,
            rate_limit: None,
            stderr_tail: vec![],
            saiu: None,
            inflight: json!({}),
        };

        let (reply_tx, reply_rx) = oneshot::channel();
        let server_task = tokio::spawn(async move {
            let (_pid, stream) = connected_rx.recv().await.unwrap();
            let (r, mut w) = tokio::io::split(stream);
            let mut reader = BufReader::new(r);
            let mut reply_tx = Some(reply_tx);
            while let Some((op, frame)) = read_cano_input(&mut reader).await {
                write_cano_ack(&mut w, &op).await;
                if frame.get("method").is_none() && frame["id"] == 10 {
                    if let Some(tx) = reply_tx.take() {
                        let _ = tx.send(());
                    }
                }
            }
        });

        let pool = CodexSharedPool::with_backend(Duration::from_secs(60), backend.clone());
        let threads_a: HashSet<String> = ["thr-a".into()].into_iter().collect();
        let first = pool
            .acquire(key.clone(), test_launch(), &sidecars, &threads_a, Some(surviving_pid), Some(&cano_key))
            .await
            .unwrap();
        assert_eq!(first.connection.snapshot().pendentes.len(), 1);
        let io_first = first.connection.start(1, 32);
        io_first.writer.send(WireFrame {
            operation_id: "approve-10".into(),
            frame: json!({"jsonrpc": "2.0", "id": 10, "result": {"decision": "accept"}}),
            ephemeral: false, until: None, guard: None,
        }).await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), reply_rx).await.unwrap().unwrap();
        io_first.stop_preserving_threads().await;

        let second = pool
            .acquire(key.clone(), test_launch(), &sidecars, &threads_a, Some(surviving_pid), Some(&cano_key))
            .await
            .unwrap();
        assert!(second.connection.snapshot().pendentes.is_empty(), "aprovação já respondida não deve reaparecer no snapshot");
        second.connection.start(1, 32).stop_preserving_threads().await;
        server_task.abort();
    }

    #[tokio::test]
    async fn reconnecting_thread_approval_is_held_until_attach() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let (backend, mut connected_rx) = MockBackend::new();
        let key = test_key(&home);
        let cano_key = key.cano_key();

        let surviving_pid = 7171u32;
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

        // Grava sidecar no disco para que o slot adotado saiba que `thr-b` pertence a outra sessão ainda religando.
        std::fs::create_dir_all(&sidecars).unwrap();
        std::fs::write(
            sidecars.join("sess-b.json"),
            serde_json::to_vec(&json!({
                "headless": true,
                "thread_id": "thr-b",
                "cano": { "pid": surviving_pid, "shared_pool": cano_key }
            })).unwrap(),
        ).unwrap();

        let err_seen = Arc::new(AtomicUsize::new(0));
        let err_seen_s = err_seen.clone();
        let server_task = tokio::spawn(async move {
            let (_pid, stream) = connected_rx.recv().await.unwrap();
            let (r, mut w) = tokio::io::split(stream);
            let mut reader = BufReader::new(r);
            write_cano_output(&mut w, json!({
                "id": 55,
                "method": "item/commandExecution/requestApproval",
                "params": {"threadId": "thr-b", "command": "echo ok"}
            })).await;
            // Evento seguinte na thread A garante em ordem FIFO que `id: 55` já foi processado pelo mux antes de B anexar.
            write_cano_output(&mut w, json!({
                "method": "turn/started",
                "params": {"threadId": "thr-a", "turn": {"id": "turn-barrier"}}
            })).await;
            while let Some((op, frame)) = read_cano_input(&mut reader).await {
                write_cano_ack(&mut w, &op).await;
                if frame.get("error").is_some() && frame["id"] == 55 {
                    err_seen_s.fetch_add(1, Ordering::SeqCst);
                }
            }
        });

        let pool = CodexSharedPool::with_backend(Duration::from_secs(60), backend.clone());
        let threads_a: HashSet<String> = ["thr-a".into()].into_iter().collect();
        let res_a = pool
            .acquire(key.clone(), test_launch(), &sidecars, &threads_a, Some(surviving_pid), Some(&cano_key))
            .await
            .unwrap();
        let mut io_a = res_a.connection.start(1, 32);

        let barrier = next_line(&mut io_a.events).await;
        assert_eq!(barrier["method"], "turn/started");
        // Sessão B anexa depois de `id: 55` já ter sido retido em `held_reconnect_reqs` e `live_pending`.
        let threads_b: HashSet<String> = ["thr-b".into()].into_iter().collect();
        let res_b = pool
            .acquire(key.clone(), test_launch(), &sidecars, &threads_b, Some(surviving_pid), Some(&cano_key))
            .await
            .unwrap();
        let held_raw = res_b
            .connection
            .snapshot()
            .pendentes
            .iter()
            .find(|p| p.contains("\"thr-b\""))
            .expect("aprovação retida durante reconexão deve chegar no snapshot da sessão B");
        let held: Value = serde_json::from_str(held_raw).unwrap();
        assert_eq!(held["id"], 55);
        assert_eq!(held["params"]["threadId"], "thr-b");
        assert_eq!(err_seen.load(Ordering::SeqCst), 0, "não deve responder -32601 enquanto a thread ainda religa");

        let io_b = res_b.connection.start(1, 32);
        io_a.stop_preserving_threads().await;
        io_b.stop_preserving_threads().await;
        server_task.abort();
    }

    #[tokio::test]
    async fn old_slot_exit_does_not_delete_replacement_record() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let key = test_key(&home);
        let cano_key = key.cano_key();

        let make_rec = |pid: u32| {
            let mut extra = serde_json::Map::new();
            extra.insert(SHARED_POOL_FIELD.into(), json!(cano_key));
            PoolRecord {
                pool_key: cano_key.clone(),
                key: key.clone(),
                cano: Cano { pid, escuta: format!("mock:{pid}"), token: "t".into(), ts: 1.0, versao: 2, extra },
            }
        };
        save_record(&sidecars, &make_rec(200)).unwrap();
        // Remoção por um PID antigo (100) não pode apagar o registro já substituído pelo PID 200.
        remove_record_if_pid(&sidecars, &cano_key, 100);
        let kept = load_record(&sidecars, &cano_key).expect("registro substituto deve permanecer no disco");
        assert_eq!(kept.cano.pid, 200);

        remove_record_if_pid(&sidecars, &cano_key, 200);
        assert!(load_record(&sidecars, &cano_key).is_none());
    }

    #[tokio::test]
    async fn attach_existing_shares_slot_without_spawning() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let (backend, mut connected_rx) = MockBackend::new();
        let pool = CodexSharedPool::with_backend(Duration::from_secs(60), backend.clone());
        let key = test_key(&home);

        let a = pool.acquire(key.clone(), test_launch(), &sidecars, &HashSet::new(), None, None).await.unwrap();
        let _stream = connected_rx.recv().await.unwrap();
        let io_a = a.connection.start(1, 32);

        let cano_val = serde_json::to_value(&a.cano).unwrap();
        let binding = CanoBinding {
            pid: a.cano.pid,
            escuta: a.cano.escuta.clone(),
            token: a.cano.token.clone(),
            versao: a.cano.versao,
        };
        let b = pool
            .attach_existing(&cano_val, &binding, &sidecars, &HashSet::from(["thr-b".into()]), None)
            .await
            .unwrap();
        assert_eq!(backend.spawns.load(Ordering::SeqCst), 1);
        assert_eq!(backend.connects.load(Ordering::SeqCst), 1);
        assert_eq!(b.cano.pid, a.cano.pid);

        io_a.stop_preserving_threads().await;
        b.connection.start(1, 32).stop_preserving_threads().await;
    }

    #[tokio::test]
    async fn release_stale_unsubscribes_the_old_pool_and_reaps_it() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let (backend, mut connected_rx) = MockBackend::new();
        let old_key = test_key(&home);
        let old_cano_key = old_key.cano_key();
        let new_key = PoolKey { env_fingerprint: "fp-b".into(), ..old_key.clone() };

        let surviving_pid = 4343u32;
        backend.alive_pids.lock().unwrap().insert((surviving_pid, old_cano_key.clone()));
        let mut cano = Cano {
            pid: surviving_pid,
            escuta: format!("mock:{surviving_pid}"),
            token: "tok".into(),
            ts: 1.0,
            versao: 2,
            extra: Default::default(),
        };
        cano.extra.insert(SHARED_POOL_FIELD.into(), json!(old_cano_key));
        save_record(&sidecars, &PoolRecord { pool_key: old_cano_key.clone(), key: old_key.clone(), cano: cano.clone() }).unwrap();
        let recorded = serde_json::to_value(&cano).unwrap();

        let (unsub_tx, unsub_rx) = oneshot::channel();
        let server_task = tokio::spawn(async move {
            let (_pid, stream) = connected_rx.recv().await.unwrap();
            let (r, mut w) = tokio::io::split(stream);
            let mut reader = BufReader::new(r);
            let mut unsub_tx = Some(unsub_tx);
            while let Some((op, frame)) = read_cano_input(&mut reader).await {
                write_cano_ack(&mut w, &op).await;
                if frame["method"].as_str() == Some("thread/unsubscribe") {
                    if let Some(tx) = unsub_tx.take() {
                        let _ = tx.send(frame["params"]["threadId"].as_str().unwrap_or("").to_owned());
                    }
                    write_cano_output(&mut w, json!({"id": frame["id"], "result": {"status": "unsubscribed"}})).await;
                }
            }
        });

        let pool = CodexSharedPool::with_backend(Duration::from_millis(80), backend.clone());
        let threads = HashSet::from(["thr-a".to_owned()]);
        assert!(!pool.release_stale(&recorded, &old_key, &sidecars, &threads).await.unwrap());
        assert_eq!(backend.connects.load(Ordering::SeqCst), 0, "pool da mesma chave fica para a adoção");

        let exited = pool.inner.slot_exited.notified();
        assert!(pool.release_stale(&recorded, &new_key, &sidecars, &threads).await.unwrap());
        let unsub_tid = tokio::time::timeout(Duration::from_secs(5), unsub_rx).await.unwrap().unwrap();
        assert_eq!(unsub_tid, "thr-a", "a thread sai do app-server antigo antes do resume no novo");

        tokio::time::timeout(Duration::from_secs(5), exited).await.unwrap();
        assert_eq!(backend.kills.load(Ordering::SeqCst), 1, "o app-server antigo, sem sessão, expira");
        assert!(!record_path(&sidecars, &old_cano_key).exists());
        server_task.abort();
    }

    fn surviving_old_pool(backend: &MockBackend, sidecars: &Path, old_key: &PoolKey, pid: u32) -> Value {
        let cano_key = old_key.cano_key();
        backend.alive_pids.lock().unwrap().insert((pid, cano_key.clone()));
        let mut cano = Cano { pid, escuta: format!("mock:{pid}"), token: "tok".into(), ts: 1.0, versao: 2, extra: Default::default() };
        cano.extra.insert(SHARED_POOL_FIELD.into(), json!(cano_key));
        save_record(sidecars, &PoolRecord { pool_key: cano_key, key: old_key.clone(), cano: cano.clone() }).unwrap();
        serde_json::to_value(&cano).unwrap()
    }

    fn unsubscribe_server(
        mut connected_rx: mpsc::UnboundedReceiver<(u32, tokio::io::DuplexStream)>,
        refuse: bool,
    ) -> (Arc<StdMutex<Vec<String>>>, tokio::task::JoinHandle<()>) {
        let seen = Arc::new(StdMutex::new(Vec::new()));
        let seen_server = seen.clone();
        let task = tokio::spawn(async move {
            let (_pid, stream) = connected_rx.recv().await.unwrap();
            let (r, mut w) = tokio::io::split(stream);
            let mut reader = BufReader::new(r);
            // Sem o prazo do `read_cano_input`: com o relógio pausado ele venceria e fecharia o cano.
            let mut line = String::new();
            while reader.read_line(&mut line).await.is_ok_and(|n| n > 0) {
                let envelope: Value = serde_json::from_str(&std::mem::take(&mut line)).unwrap();
                let op = envelope["operation_id"].as_str().unwrap().to_owned();
                let frame: Value = serde_json::from_str(envelope["frame"].as_str().unwrap()).unwrap();
                write_cano_ack(&mut w, &op).await;
                if frame["method"].as_str() == Some("thread/unsubscribe") {
                    seen_server.lock().unwrap().push(frame["params"]["threadId"].as_str().unwrap_or("").to_owned());
                    let reply = if refuse { json!({"id": frame["id"], "error": {"message": "recusado"}}) }
                        else { json!({"id": frame["id"], "result": {"status": "unsubscribed"}}) };
                    write_cano_output(&mut w, reply).await;
                }
            }
        });
        (seen, task)
    }

    #[tokio::test(start_paused = true)]
    async fn release_stale_keeps_the_old_pool_while_another_session_still_reconnects() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let (backend, connected_rx) = MockBackend::new();
        let old_key = test_key(&home);
        let new_key = PoolKey { env_fingerprint: "fp-b".into(), ..old_key.clone() };
        let recorded = surviving_old_pool(&backend, &sidecars, &old_key, 4444);
        std::fs::write(sidecars.join("b.json"), json!({"headless": true, "key": "kb", "cano": recorded, "thread_id": "thr-b"}).to_string()).unwrap();
        let (seen, server_task) = unsubscribe_server(connected_rx, false);

        let pool = CodexSharedPool::with_backend(Duration::from_millis(80), backend.clone());
        assert!(pool.release_stale(&recorded, &new_key, &sidecars, &HashSet::from(["thr-a".to_owned()])).await.unwrap());
        // Relógio pausado: o prazo ocioso venceria aqui se o slot expirasse com a sessão B ainda por religar.
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(backend.kills.load(Ordering::SeqCst), 0, "a sessão B ainda tem a thread no pool antigo");

        let exited = pool.inner.slot_exited.notified();
        assert!(pool.release_stale(&recorded, &new_key, &sidecars, &HashSet::from(["thr-b".to_owned()])).await.unwrap());
        tokio::time::timeout(Duration::from_secs(5), exited).await.unwrap();
        assert_eq!(backend.kills.load(Ordering::SeqCst), 1, "sem thread esperando, o pool antigo expira");
        assert_eq!(*seen.lock().unwrap(), vec!["thr-a".to_owned(), "thr-b".to_owned()]);
        server_task.abort();
    }

    #[tokio::test]
    async fn release_stale_kills_an_old_pool_that_refuses_to_let_go() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let (backend, connected_rx) = MockBackend::new();
        let old_key = test_key(&home);
        let new_key = PoolKey { env_fingerprint: "fp-b".into(), ..old_key.clone() };
        let recorded = surviving_old_pool(&backend, &sidecars, &old_key, 4545);
        let (seen, server_task) = unsubscribe_server(connected_rx, true);

        let pool = CodexSharedPool::with_backend(Duration::from_secs(60), backend.clone());
        assert!(pool.release_stale(&recorded, &new_key, &sidecars, &HashSet::from(["thr-a".to_owned()])).await.unwrap(),
            "a sessão abre no pool novo");
        assert_eq!(*seen.lock().unwrap(), vec!["thr-a".to_owned()]);
        assert_eq!(backend.kills.load(Ordering::SeqCst), 1, "sem sessão deste servidor nele, o pool antigo é encerrado");
        assert!(!record_path(&sidecars, &old_key.cano_key()).exists());
        server_task.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn an_old_pool_no_session_comes_back_to_expires_after_the_reconnect_grace() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let (backend, connected_rx) = MockBackend::new();
        let old_key = test_key(&home);
        let new_key = PoolKey { env_fingerprint: "fp-b".into(), ..old_key.clone() };
        let recorded = surviving_old_pool(&backend, &sidecars, &old_key, 4646);
        std::fs::write(sidecars.join("b.json"), json!({"headless": true, "key": "kb", "cano": recorded, "thread_id": "thr-b"}).to_string()).unwrap();
        let (_seen, server_task) = unsubscribe_server(connected_rx, false);

        let pool = CodexSharedPool::with_backend(Duration::from_millis(80), backend.clone());
        let exited = pool.inner.slot_exited.notified();
        assert!(pool.release_stale(&recorded, &new_key, &sidecars, &HashSet::from(["thr-a".to_owned()])).await.unwrap());
        tokio::time::timeout(RECONNECT_REQUEST_GRACE * 4, exited).await.unwrap();
        assert_eq!(backend.kills.load(Ordering::SeqCst), 1, "a sessão B não voltou: o pool antigo não fica vivo para sempre");
        server_task.abort();
    }

    #[tokio::test]
    async fn release_stale_does_not_kill_an_old_pool_another_session_still_points_to() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let (backend, connected_rx) = MockBackend::new();
        let old_key = test_key(&home);
        let new_key = PoolKey { env_fingerprint: "fp-b".into(), ..old_key.clone() };
        let recorded = surviving_old_pool(&backend, &sidecars, &old_key, 4747);
        std::fs::write(sidecars.join("b.json"), json!({"headless": true, "key": "kb", "cano": recorded, "thread_id": "thr-b"}).to_string()).unwrap();
        let (_seen, server_task) = unsubscribe_server(connected_rx, true);

        let pool = CodexSharedPool::with_backend(Duration::from_secs(60), backend.clone());
        let error = pool.release_stale(&recorded, &new_key, &sidecars, &HashSet::from(["thr-a".to_owned()])).await.unwrap_err();
        assert_eq!(error.code, "codex_pool_unsubscribe");
        assert_eq!(backend.kills.load(Ordering::SeqCst), 0, "o turno da sessão B no pool antigo não é derrubado");
        server_task.abort();
    }

    #[tokio::test]
    async fn release_stale_does_not_kill_when_a_session_file_cannot_be_read() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let (backend, connected_rx) = MockBackend::new();
        let old_key = test_key(&home);
        let new_key = PoolKey { env_fingerprint: "fp-b".into(), ..old_key.clone() };
        let recorded = surviving_old_pool(&backend, &sidecars, &old_key, 4848);
        std::fs::write(sidecars.join("b.json"), "{ meio gravado").unwrap();
        let (_seen, server_task) = unsubscribe_server(connected_rx, true);

        let pool = CodexSharedPool::with_backend(Duration::from_secs(60), backend.clone());
        let error = pool.release_stale(&recorded, &new_key, &sidecars, &HashSet::from(["thr-a".to_owned()])).await.unwrap_err();
        assert_eq!(error.code, "codex_pool_unsubscribe");
        assert_eq!(backend.kills.load(Ordering::SeqCst), 0, "sessão que não se lê pode estar no pool antigo");
        server_task.abort();
    }

    /// Servidor falso que confirma toda escrita, responde `initialize` e só responde o que `answer` aceitar.
    /// Sem prazo de leitura: com o relógio pausado, um prazo próprio venceria antes do do pool.
    fn serve_until_silent(stream: tokio::io::DuplexStream, answer: fn(&str) -> bool) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let (r, mut w) = tokio::io::split(stream);
            let mut reader = BufReader::new(r);
            let mut line = String::new();
            while reader.read_line(&mut line).await.is_ok_and(|n| n > 0) {
                let env: Value = serde_json::from_str(&line).unwrap();
                line.clear();
                let (Some(op), Some(raw)) = (env["operation_id"].as_str(), env["frame"].as_str()) else { continue };
                write_cano_ack(&mut w, op).await;
                let frame: Value = serde_json::from_str(raw).unwrap();
                let method = frame["method"].as_str().unwrap_or("");
                if method == "initialize" || (frame.get("id").is_some() && answer(method)) {
                    write_cano_output(&mut w, json!({"id": frame["id"], "result": {"turn": {"id": "turn-1", "status": "inProgress"}}})).await;
                }
            }
        })
    }

    async fn send_rpc(io: &IoTasks, op: &str, id: u64, method: &str) {
        io.writer.send(WireFrame {
            operation_id: op.into(),
            frame: json!({"jsonrpc": "2.0", "id": id, "method": method, "params": {"threadId": "thr-1"}}),
            ephemeral: false, until: None, guard: None,
        }).await.unwrap();
    }

    /// A saída que a sessão viu num prazo bem maior que o do pool (`None`: não saiu); canal fechado conta como saída sem código.
    async fn exit_seen(events: &mut mpsc::Receiver<IoEvent>) -> Option<Option<i64>> {
        loop {
            match tokio::time::timeout(Duration::from_secs(600), events.recv()).await {
                Ok(Some(IoEvent::End { code })) => return Some(code),
                Ok(Some(_)) => continue,
                Ok(None) => return Some(None),
                Err(_) => return None,
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn mute_app_server_is_killed_and_every_session_sees_it_exit() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let (backend, mut connected_rx) = MockBackend::new();
        let pool = CodexSharedPool::with_backend(Duration::from_secs(60), backend.clone());
        let key = test_key(&home);
        let rec_path = record_path(&sidecars, &key.cano_key());

        let a = pool.acquire(key.clone(), test_launch(), &sidecars, &HashSet::new(), None, None).await.unwrap();
        let b = pool.acquire(key.clone(), test_launch(), &sidecars, &HashSet::new(), None, None).await.unwrap();
        let first_pid = a.cano.pid;
        let (_pid, stream) = connected_rx.recv().await.unwrap();
        let server = serve_until_silent(stream, |_| false);
        let mut io_a = a.connection.start(1, 32);
        let mut io_b = b.connection.start(1, 32);
        send_rpc(&io_a, "init", 1, "initialize").await;
        let _ = next_line(&mut io_a.events).await;
        // O app-server para de responder: o `turn/start` nunca volta.
        send_rpc(&io_a, "turn", 2, "turn/start").await;

        assert_eq!(exit_seen(&mut io_a.events).await, Some(Some(UNRESPONSIVE_EXIT)), "a sessão que esperava viu a saída");
        assert_eq!(exit_seen(&mut io_b.events).await, Some(Some(UNRESPONSIVE_EXIT)), "a outra sessão do mesmo processo também");
        assert_eq!(backend.kills.load(Ordering::SeqCst), 1, "o processo mudo foi encerrado antes do aviso");
        assert!(!rec_path.exists(), "o registro do processo mudo saiu antes do aviso");
        io_a.stop().await;
        io_b.stop().await;
        server.abort();

        let next = pool.acquire(key.clone(), test_launch(), &sidecars, &HashSet::new(), None, None).await.unwrap();
        assert_ne!(next.cano.pid, first_pid, "a sessão que religa ganha outro processo");
        assert_eq!(backend.spawns.load(Ordering::SeqCst), 2);
        next.connection.start(1, 32).stop().await;
    }

    #[tokio::test(start_paused = true)]
    async fn mute_app_server_check_spares_a_long_turn_with_every_request_answered() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let (backend, mut connected_rx) = MockBackend::new();
        let pool = CodexSharedPool::with_backend(Duration::from_secs(60), backend.clone());
        let a = pool.acquire(test_key(&home), test_launch(), &sidecars, &HashSet::new(), None, None).await.unwrap();
        let (_pid, stream) = connected_rx.recv().await.unwrap();
        let server = serve_until_silent(stream, |method| method == "turn/start");
        let mut io_a = a.connection.start(1, 32);
        send_rpc(&io_a, "init", 1, "initialize").await;
        let _ = next_line(&mut io_a.events).await;
        send_rpc(&io_a, "turn", 2, "turn/start").await;
        let _ = next_line(&mut io_a.events).await;

        // O turno segue calado por muito mais que o prazo, sem pedido nenhum esperando resposta.
        assert_eq!(exit_seen(&mut io_a.events).await, None, "turno longo não derruba o processo");
        assert_eq!(backend.kills.load(Ordering::SeqCst), 0);
        io_a.stop().await;
        server.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn mute_app_server_check_spares_a_busy_process_that_still_talks() {
        let tmp = tempfile::tempdir().unwrap();
        let sidecars = tmp.path().join("codex-sessions");
        let home = tmp.path().join(".codex");
        let (backend, mut connected_rx) = MockBackend::new();
        let pool = CodexSharedPool::with_backend(Duration::from_secs(60), backend.clone());
        let a = pool.acquire(test_key(&home), test_launch(), &sidecars, &HashSet::new(), None, None).await.unwrap();
        let (_pid, stream) = connected_rx.recv().await.unwrap();
        // Processo ocupado: um pedido lento sem resposta, mas o turno de outra conversa segue mandando notificação.
        let server = tokio::spawn(async move {
            let (r, mut w) = tokio::io::split(stream);
            let mut reader = BufReader::new(r);
            let mut line = String::new();
            let mut talking = tokio::time::interval(Duration::from_secs(60));
            loop {
                tokio::select! {
                    read = reader.read_line(&mut line) => {
                        if !read.is_ok_and(|n| n > 0) { break; }
                        let env: Value = serde_json::from_str(&line).unwrap();
                        line.clear();
                        let (Some(op), Some(raw)) = (env["operation_id"].as_str(), env["frame"].as_str()) else { continue };
                        write_cano_ack(&mut w, op).await;
                        let frame: Value = serde_json::from_str(raw).unwrap();
                        if frame["method"] == "initialize" {
                            write_cano_output(&mut w, json!({"id": frame["id"], "result": {"userAgent": "codex/test"}})).await;
                        }
                    }
                    _ = talking.tick() => {
                        write_cano_output(&mut w, json!({"method": "item/agentMessage/delta", "params": {"threadId": "thr-other", "delta": "."}})).await;
                    }
                }
            }
        });
        let mut io_a = a.connection.start(1, 32);
        send_rpc(&io_a, "init", 1, "initialize").await;
        let _ = next_line(&mut io_a.events).await;
        send_rpc(&io_a, "slow", 2, "thread/read").await;

        assert_eq!(exit_seen(&mut io_a.events).await, None, "processo que ainda fala não é derrubado");
        assert_eq!(backend.kills.load(Ordering::SeqCst), 0);
        io_a.stop().await;
        server.abort();
    }
}
