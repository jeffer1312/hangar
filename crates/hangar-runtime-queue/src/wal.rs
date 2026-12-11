//! Persistência durável da fila em SQLite WAL com writer dedicado e group commit.
//!
//! Todas as sessões da mesma pasta `runtime/` compartilham um único banco `queue.db` em modo WAL.
//! Uma única thread escritora agrupa mutações pendentes de sessões concorrentes dentro de uma mesma
//! transação `BEGIN IMMEDIATE ... COMMIT`, amortizando o `fsync` do WAL entre todas elas.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::OpenOptions;
use std::io;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, ErrorCode, OptionalExtension, TransactionBehavior, params};
use serde::Serialize;
use serde_json::Value;

use hangar_core::fs::invalid;

use crate::queue::{Operation, State, Status, waiting_ids};

/// Nome do arquivo SQLite WAL dentro da pasta `runtime/`.
const DB_FILE_NAME: &str = "queue.db";

/// Versão atual do esquema em `PRAGMA user_version`.
const SCHEMA_VERSION: i64 = 1;

/// Janela de coalescência para mutações secundárias (ms).
const COALESCE_WINDOW: Duration = Duration::from_millis(50);

/// Limite de slots acumulados antes de antecipar um flush coalescido.
const MAX_COALESCED_SLOTS: usize = 64;

/// Teto do tamanho do arquivo `-wal` após checkpoint (8 MiB, mesmo padrão de `search/db.rs`).
const JOURNAL_SIZE_LIMIT: i64 = 8_388_608;

/// Espera de trava entre conexões/processos no SQLite.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

const SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS queue_sessions (
    slot TEXT PRIMARY KEY,
    owner_key TEXT NOT NULL,
    version INTEGER NOT NULL,
    generation INTEGER NOT NULL,
    name TEXT NOT NULL,
    next_seq INTEGER NOT NULL,
    revision INTEGER NOT NULL DEFAULT 1,
    rows_json BLOB NOT NULL,
    ops_json BLOB NOT NULL,
    used_json BLOB NOT NULL,
    waiting_count INTEGER NOT NULL DEFAULT 0,
    delivery_uncertain INTEGER NOT NULL DEFAULT 0,
    updated_at REAL NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS queue_runtime_state (
    slot TEXT PRIMARY KEY,
    runtime_json BLOB NOT NULL
);
CREATE TABLE IF NOT EXISTS queue_meta (
    key TEXT PRIMARY KEY,
    value INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS queue_sessions_owner_key ON queue_sessions(owner_key);
";

enum RegistryEntry {
    Active { handle: Arc<WalHandle>, refs: usize },
    /// Em abertura inicial ou drenagem final (aguardando `join()` da thread escritora).
    Draining,
}

/// Registro global de writers ativos por caminho canônico de `queue.db`.
/// A máquina de estados (`None` <-> `Draining` <-> `Active { refs }`) garante no máximo um writer por
/// banco, evita segurar o lock global durante I/O de abertura/fechamento e faz leitores aguardarem o
/// flush final antes de ler diretamente do disco.
static WRITERS: LazyLock<(Mutex<HashMap<PathBuf, RegistryEntry>>, Condvar)> =
    LazyLock::new(|| (Mutex::new(HashMap::new()), Condvar::new()));

/// Posse referenciada de um `WalHandle` compartilhado; ao soltar o último `Store` da pasta, drena a
/// thread escritora antes de liberar o slot no registro global.
pub(crate) struct WalLease {
    db_path: PathBuf,
    handle: Arc<WalHandle>,
}

impl Deref for WalLease {
    type Target = WalHandle;

    fn deref(&self) -> &Self::Target {
        &self.handle
    }
}

impl WalLease {
    /// Abre ou reutiliza o writer compartilhado da pasta de `state_path`.
    pub(crate) fn open_for(state_path: &Path) -> io::Result<Self> {
        let db_path = canonical_db_path(state_path)?;
        let (lock, cvar) = &*WRITERS;
        {
            let mut entries = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            loop {
                match entries.get_mut(&db_path) {
                    Some(RegistryEntry::Draining) => {
                        entries = cvar
                            .wait(entries)
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                    }
                    Some(RegistryEntry::Active { handle, refs }) => {
                        *refs += 1;
                        return Ok(Self {
                            db_path,
                            handle: Arc::clone(handle),
                        });
                    }
                    None => {
                        entries.insert(db_path.clone(), RegistryEntry::Draining);
                        break;
                    }
                }
            }
        }

        match WalHandle::spawn(db_path.clone()) {
            Ok(handle) => {
                let mut entries = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                entries.insert(
                    db_path.clone(),
                    RegistryEntry::Active {
                        handle: Arc::clone(&handle),
                        refs: 1,
                    },
                );
                cvar.notify_all();
                Ok(Self { db_path, handle })
            }
            Err(err) => {
                let mut entries = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                entries.remove(&db_path);
                cvar.notify_all();
                Err(err)
            }
        }
    }

    /// Retorna uma posse referenciada do writer ativo para a pasta de `state_path`, se houver algum
    /// `Store` aberto. Aguarda se estiver em `Draining` e incrementa `refs` para impedir que o
    /// writer encerre enquanto o leitor/descartador ainda o usa.
    pub(crate) fn existing_for(state_path: &Path) -> Option<Self> {
        let db_path = canonical_db_path_existing(state_path)?;
        let (lock, cvar) = &*WRITERS;
        let mut entries = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            match entries.get_mut(&db_path) {
                Some(RegistryEntry::Draining) => {
                    entries = cvar
                        .wait(entries)
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                }
                Some(RegistryEntry::Active { handle, refs }) => {
                    *refs += 1;
                    return Some(Self {
                        db_path,
                        handle: Arc::clone(handle),
                    });
                }
                None => return None,
            }
        }
    }
}

impl Drop for WalLease {
    fn drop(&mut self) {
        let (lock, cvar) = &*WRITERS;
        let should_shutdown = {
            let mut entries = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            match entries.get_mut(&self.db_path) {
                Some(RegistryEntry::Active { refs, .. }) if *refs > 1 => {
                    *refs -= 1;
                    false
                }
                Some(RegistryEntry::Active { .. }) => {
                    entries.insert(self.db_path.clone(), RegistryEntry::Draining);
                    true
                }
                _ => false,
            }
        };
        if should_shutdown {
            self.handle.shutdown_and_join();
            let mut entries = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            entries.remove(&self.db_path);
            cvar.notify_all();
        }
    }
}

/// Classe de urgência de uma mutação na fila.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Urgency {
    /// Barreira crítica ou caminho quente do envio: dispara commit imediato (sem janela de
    /// coalescência) em WAL `PRAGMA synchronous = NORMAL`, agrupando o que já está enfileirado na
    /// mesma transação.
    Immediate,
    /// Atualização secundária: coalescida na janela curta em WAL `PRAGMA synchronous = NORMAL` ou
    /// levada de carona pelo próximo commit imediato.
    Coalesced,
}

/// Histograma leve de latência de commit SQLite WAL (em milissegundos).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CommitLatencyBuckets {
    pub lt_1ms: u64,
    pub ms_1_to_5: u64,
    pub ms_5_to_20: u64,
    pub ms_20_to_50: u64,
    pub ms_50_to_200: u64,
    pub ge_200ms: u64,
}

/// Contadores de observabilidade do group commit de um banco WAL.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct WalStats {
    pub transactions: u64,
    pub immediate_commits: u64,
    pub coalesced_commits: u64,
    pub writes_enqueued: u64,
    pub writes_coalesced: u64,
    pub slots_written: u64,
    pub max_batch_slots: u64,
    pub failed_batches: u64,
    pub commit_us_total: u64,
    pub commit_us_max: u64,
    pub immediate_us_total: u64,
    pub immediate_us_max: u64,
    pub commit_buckets: CommitLatencyBuckets,
}

/// Retrato operacional do banco WAL da fila (usado em diagnóstico).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct WalDiagnostics {
    pub active_writer: bool,
    pub db_bytes: u64,
    pub wal_bytes: u64,
    pub shm_bytes: u64,
    /// `None` indica que `queue.db` existe mas não pôde ser aberto ou consultado.
    pub sessions: Option<u64>,
    /// `None` indica falha ao ler a pasta `runtime/` ou alguma entrada dela.
    pub legacy_json_count: Option<u64>,
    pub stats: Option<WalStats>,
    pub avg_slots_per_tx: Option<f64>,
    pub commit_ms_avg: Option<f64>,
    pub commit_ms_max: Option<f64>,
    pub immediate_ms_avg: Option<f64>,
    pub immediate_ms_max: Option<f64>,
}

/// Quais colunas JSON mudaram nesta mutação (evita re-serializar `runtime_state` grande sem mudança).
#[derive(Clone, Copy, Debug)]
pub(crate) struct DirtyMask {
    pub(crate) rows: bool,
    pub(crate) ops: bool,
    pub(crate) used: bool,
    pub(crate) runtime: bool,
}

impl DirtyMask {
    pub(crate) const ALL: Self = Self {
        rows: true,
        ops: true,
        used: true,
        runtime: true,
    };
}

/// Estado serializado pronto para entrar na transação do writer.
pub(crate) struct UpsertPatch {
    pub(crate) slot: String,
    pub(crate) owner_key: String,
    pub(crate) version: u32,
    pub(crate) generation: u64,
    pub(crate) name: String,
    pub(crate) next_seq: u64,
    pub(crate) revision: u64,
    pub(crate) rows_json: Option<Vec<u8>>,
    pub(crate) ops_json: Option<Vec<u8>>,
    pub(crate) used_json: Option<Vec<u8>>,
    pub(crate) runtime_json: Option<Vec<u8>>,
    pub(crate) waiting_count: u64,
    pub(crate) delivery_uncertain: bool,
    pub(crate) updated_at: f64,
    pub(crate) full_insert: bool,
    pub(crate) has_coalesced: bool,
    pub(crate) state: Arc<State>,
}

enum PendingOp {
    Upsert(Box<UpsertPatch>),
    Delete(u64),
}

struct SyncWaiter {
    done: Mutex<Option<io::Result<()>>>,
    ready: Condvar,
}

struct WaiterEntry {
    slot: Option<String>,
    /// Quando falso (ex.: `flush_all_if_pending` usado por listagens), erros históricos em
    /// `failed_slots` de outros slots não abortam a barreira; apenas falhas do lote drenado
    /// (ou do lote em voo que a barreira aguardou) valem.
    report_failed_slots: bool,
    /// Erro de um lote já em voo no momento em que esta barreira foi registrada: devolvido ao
    /// waiter mesmo quando `report_failed_slots` é falso.
    in_flight_error: Option<(io::ErrorKind, String)>,
    waiter: Arc<SyncWaiter>,
}

struct CachedSlot {
    revision: u64,
    state: Arc<State>,
}

struct WriterQueue {
    pending: BTreeMap<String, PendingOp>,
    waiters: Vec<WaiterEntry>,
    /// Leitores aguardando apenas visibilidade local de mutações pendentes (sem forçar `synchronous = FULL`).
    visible_waiters: Vec<WaiterEntry>,
    /// Slots sendo gravados no momento por `apply_batch` fora do mutex.
    in_flight_slots: HashSet<String>,
    immediate: bool,
    /// Sincronização explícita no disco (`flush_slot` ou encerramento) via `synchronous = FULL`.
    durable_sync: bool,
    flush_visible: bool,
    coalesce_deadline: Option<Instant>,
    shutdown: bool,
    /// Erros de commits coalescidos ou falhos por slot; bloqueiam patches parciais até `unfence`.
    failed_slots: HashMap<String, (io::ErrorKind, String)>,
    /// Contagem de `Store`s ativos por slot, para despejar `live` quando a sessão fecha.
    active_slots: HashMap<String, usize>,
}

struct WalCounters {
    transactions: AtomicU64,
    immediate_commits: AtomicU64,
    coalesced_commits: AtomicU64,
    writes_enqueued: AtomicU64,
    writes_coalesced: AtomicU64,
    slots_written: AtomicU64,
    max_batch_slots: AtomicU64,
    failed_batches: AtomicU64,
    commit_us_total: AtomicU64,
    commit_us_max: AtomicU64,
    immediate_us_total: AtomicU64,
    immediate_us_max: AtomicU64,
    commit_buckets: [AtomicU64; 6],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SyncMode {
    Normal,
    Full,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileId {
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

struct WriterConn {
    conn: Connection,
    sync_mode: SyncMode,
    file_id: Option<FileId>,
    dirty_normal_since_full: bool,
}

pub(crate) struct WalHandle {
    db_path: PathBuf,
    queue: Arc<(Mutex<WriterQueue>, Condvar)>,
    live: Arc<RwLock<HashMap<String, CachedSlot>>>,
    next_revision: Arc<AtomicU64>,
    counters: Arc<WalCounters>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl SyncWaiter {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            done: Mutex::new(None),
            ready: Condvar::new(),
        })
    }

    fn complete(&self, result: io::Result<()>) {
        let mut guard = self.done.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = Some(result);
        self.ready.notify_all();
    }

    fn wait(&self) -> io::Result<()> {
        let mut guard = self.done.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        while guard.is_none() {
            guard = self.ready.wait(guard).unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        guard.take().expect("resultado preenchido antes de acordar")
    }
}

impl WalCounters {
    fn new() -> Self {
        Self {
            transactions: AtomicU64::new(0),
            immediate_commits: AtomicU64::new(0),
            coalesced_commits: AtomicU64::new(0),
            writes_enqueued: AtomicU64::new(0),
            writes_coalesced: AtomicU64::new(0),
            slots_written: AtomicU64::new(0),
            max_batch_slots: AtomicU64::new(0),
            failed_batches: AtomicU64::new(0),
            commit_us_total: AtomicU64::new(0),
            commit_us_max: AtomicU64::new(0),
            immediate_us_total: AtomicU64::new(0),
            immediate_us_max: AtomicU64::new(0),
            commit_buckets: std::array::from_fn(|_| AtomicU64::new(0)),
        }
    }

    fn record_commit(&self, batch_slots: usize, immediate: bool, elapsed: Duration) {
        let slots = batch_slots as u64;
        let us = elapsed.as_micros().min(u128::from(u64::MAX)) as u64;
        self.transactions.fetch_add(1, Ordering::Relaxed);
        self.slots_written.fetch_add(slots, Ordering::Relaxed);
        self.max_batch_slots.fetch_max(slots, Ordering::Relaxed);
        self.commit_us_total.fetch_add(us, Ordering::Relaxed);
        self.commit_us_max.fetch_max(us, Ordering::Relaxed);
        let bucket = match us {
            0..1_000 => 0,
            1_000..5_000 => 1,
            5_000..20_000 => 2,
            20_000..50_000 => 3,
            50_000..200_000 => 4,
            _ => 5,
        };
        self.commit_buckets[bucket].fetch_add(1, Ordering::Relaxed);
        if immediate {
            self.immediate_commits.fetch_add(1, Ordering::Relaxed);
            self.immediate_us_total.fetch_add(us, Ordering::Relaxed);
            self.immediate_us_max.fetch_max(us, Ordering::Relaxed);
        } else {
            self.coalesced_commits.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn snapshot(&self) -> WalStats {
        WalStats {
            transactions: self.transactions.load(Ordering::Relaxed),
            immediate_commits: self.immediate_commits.load(Ordering::Relaxed),
            coalesced_commits: self.coalesced_commits.load(Ordering::Relaxed),
            writes_enqueued: self.writes_enqueued.load(Ordering::Relaxed),
            writes_coalesced: self.writes_coalesced.load(Ordering::Relaxed),
            slots_written: self.slots_written.load(Ordering::Relaxed),
            max_batch_slots: self.max_batch_slots.load(Ordering::Relaxed),
            failed_batches: self.failed_batches.load(Ordering::Relaxed),
            commit_us_total: self.commit_us_total.load(Ordering::Relaxed),
            commit_us_max: self.commit_us_max.load(Ordering::Relaxed),
            immediate_us_total: self.immediate_us_total.load(Ordering::Relaxed),
            immediate_us_max: self.immediate_us_max.load(Ordering::Relaxed),
            commit_buckets: CommitLatencyBuckets {
                lt_1ms: self.commit_buckets[0].load(Ordering::Relaxed),
                ms_1_to_5: self.commit_buckets[1].load(Ordering::Relaxed),
                ms_5_to_20: self.commit_buckets[2].load(Ordering::Relaxed),
                ms_20_to_50: self.commit_buckets[3].load(Ordering::Relaxed),
                ms_50_to_200: self.commit_buckets[4].load(Ordering::Relaxed),
                ge_200ms: self.commit_buckets[5].load(Ordering::Relaxed),
            },
        }
    }
}

impl WalHandle {
    fn spawn(db_path: PathBuf) -> io::Result<Arc<Self>> {
        let initial_conn = open_sqlite(&db_path)?;
        let max_rev = query_max_revision(&initial_conn).unwrap_or(0);
        let queue = Arc::new((
            Mutex::new(WriterQueue {
                pending: BTreeMap::new(),
                waiters: Vec::new(),
                visible_waiters: Vec::new(),
                in_flight_slots: HashSet::new(),
                immediate: false,
                durable_sync: false,
                flush_visible: false,
                coalesce_deadline: None,
                shutdown: false,
                failed_slots: HashMap::new(),
                active_slots: HashMap::new(),
            }),
            Condvar::new(),
        ));
        let live = Arc::new(RwLock::new(HashMap::new()));
        let next_revision = Arc::new(AtomicU64::new(max_rev + 1));
        let counters = Arc::new(WalCounters::new());

        let t_path = db_path.clone();
        let t_queue = Arc::clone(&queue);
        let t_live = Arc::clone(&live);
        let t_counters = Arc::clone(&counters);
        let handle = thread::Builder::new()
            .name("hangar-queue-wal".into())
            .spawn(move || writer_loop(t_path, Some(initial_conn), t_queue, t_live, t_counters))
            .map_err(io::Error::other)?;

        Ok(Arc::new(Self {
            db_path,
            queue,
            live,
            next_revision,
            counters,
            thread: Mutex::new(Some(handle)),
        }))
    }

    /// Persiste um estado completo ou delta, respeitando a urgência pedida.
    pub(crate) fn persist(
        &self,
        slot: &str,
        state: Arc<State>,
        dirty: DirtyMask,
        full_insert: bool,
        urgency: Urgency,
    ) -> io::Result<()> {
        let revision = self.next_revision.fetch_add(1, Ordering::AcqRel);
        let patch = build_patch(
            slot,
            state,
            dirty,
            full_insert,
            urgency == Urgency::Coalesced,
            revision,
        )?;
        let live_state = Arc::clone(&patch.state);

        let waiter = (urgency == Urgency::Immediate).then(SyncWaiter::new);
        {
            let mut guard = self.queue.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if full_insert {
                // `full_insert` traz o estado completo (abertura/migração): substitui eventual erro anterior.
                guard.failed_slots.remove(slot);
            } else if let Some((kind, msg)) = guard.failed_slots.get(slot) {
                // Falha anterior de commit coalescido ainda não foi curada por `unfence()`:
                // recusar patch parcial evita aplicar `COALESCE` sobre estado anterior não gravado.
                return Err(io::Error::new(*kind, msg.clone()));
            }
            self.counters.writes_enqueued.fetch_add(1, Ordering::Relaxed);
            if let Some(prev) = guard.pending.remove(slot) {
                self.counters.writes_coalesced.fetch_add(1, Ordering::Relaxed);
                let merged = merge_pending(prev, patch);
                guard.pending.insert(slot.to_owned(), PendingOp::Upsert(Box::new(merged)));
            } else {
                guard.pending.insert(slot.to_owned(), PendingOp::Upsert(Box::new(patch)));
            }

            if urgency == Urgency::Immediate {
                guard.immediate = true;
                guard.coalesce_deadline = None;
                if let Some(waiter) = &waiter {
                    guard.waiters.push(WaiterEntry {
                        slot: Some(slot.to_owned()),
                        report_failed_slots: true,
                        in_flight_error: None,
                        waiter: Arc::clone(waiter),
                    });
                }
                self.queue.1.notify_one();
            } else {
                // Atualização coalescida já fica visível no cache vivo para leitores do processo.
                self.update_live_cache(slot, revision, Arc::clone(&live_state));
                if guard.pending.len() >= MAX_COALESCED_SLOTS {
                    guard.coalesce_deadline = Some(Instant::now());
                    self.queue.1.notify_one();
                } else if guard.coalesce_deadline.is_none() && !guard.immediate {
                    guard.coalesce_deadline = Some(Instant::now() + COALESCE_WINDOW);
                    self.queue.1.notify_one();
                }
            }
        }

        if let Some(waiter) = waiter {
            let result = waiter.wait();
            if result.is_ok() {
                self.update_live_cache(slot, revision, live_state);
            } else {
                self.invalidate_live(slot);
            }
            return result;
        }
        Ok(())
    }

    /// Apaga o slot do SQLite WAL de forma imediata e síncrona.
    pub(crate) fn delete(&self, slot: &str) -> io::Result<()> {
        let revision = self.next_revision.fetch_add(1, Ordering::AcqRel);
        let waiter = SyncWaiter::new();
        {
            let mut guard = self.queue.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.failed_slots.remove(slot);
            guard.pending.insert(slot.to_owned(), PendingOp::Delete(revision));
            guard.immediate = true;
            guard.coalesce_deadline = None;
            guard.waiters.push(WaiterEntry {
                slot: Some(slot.to_owned()),
                report_failed_slots: true,
                in_flight_error: None,
                waiter: Arc::clone(&waiter),
            });
            self.queue.1.notify_one();
        }
        let result = waiter.wait();
        self.invalidate_live(slot);
        result
    }

    /// Força o commit síncrono (`PRAGMA synchronous = FULL`) e reporta qualquer erro pendente de `slot`.
    pub(crate) fn flush_slot(&self, slot: &str) -> io::Result<()> {
        let waiter = SyncWaiter::new();
        {
            let mut guard = self.queue.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.immediate = true;
            guard.durable_sync = true;
            guard.coalesce_deadline = None;
            guard.waiters.push(WaiterEntry {
                slot: Some(slot.to_owned()),
                report_failed_slots: true,
                in_flight_error: None,
                waiter: Arc::clone(&waiter),
            });
            self.queue.1.notify_one();
        }
        waiter.wait()
    }

    /// Garante visibilidade local no SQLite somente se `slot` tiver escrita pendente ou em voo,
    /// sem forçar `synchronous = FULL` nem furar a coalescência de outras sessões.
    pub(crate) fn flush_slot_if_pending(&self, slot: &str) -> io::Result<()> {
        let waiter = {
            let mut guard = self.queue.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if !guard.pending.contains_key(slot) && !guard.in_flight_slots.contains(slot) {
                return Ok(());
            }
            let waiter = SyncWaiter::new();
            guard.flush_visible = true;
            guard.visible_waiters.push(WaiterEntry {
                slot: Some(slot.to_owned()),
                report_failed_slots: true,
                in_flight_error: None,
                waiter: Arc::clone(&waiter),
            });
            self.queue.1.notify_one();
            waiter
        };
        waiter.wait()
    }

    /// Garante visibilidade local no SQLite somente se houver qualquer escrita pendente ou em voo.
    pub(crate) fn flush_all_if_pending(&self) -> io::Result<()> {
        let waiter = {
            let mut guard = self.queue.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if guard.pending.is_empty() && guard.in_flight_slots.is_empty() {
                return Ok(());
            }
            let waiter = SyncWaiter::new();
            guard.flush_visible = true;
            guard.visible_waiters.push(WaiterEntry {
                slot: None,
                report_failed_slots: false,
                in_flight_error: None,
                waiter: Arc::clone(&waiter),
            });
            self.queue.1.notify_one();
            waiter
        };
        waiter.wait()
    }

    /// Verifica sem consumir se uma escrita coalescida deste slot falhou em segundo plano.
    pub(crate) fn has_slot_error(&self, slot: &str) -> bool {
        let guard = self.queue.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.failed_slots.contains_key(slot)
    }

    /// Rejeita patches parciais pendentes e aguarda eventual lote em voo para `slot`, mantendo
    /// o erro registrado em `failed_slots` até que o `Store` recarregue a base confirmada do disco.
    pub(crate) fn drain_failed_slot(&self, slot: &str) {
        loop {
            let mut to_fail: Vec<(Arc<SyncWaiter>, io::ErrorKind, String)> = Vec::new();
            let in_flight_waiter = {
                let mut guard =
                    self.queue.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let dropped_partial = matches!(
                    guard.pending.get(slot),
                    Some(PendingOp::Upsert(patch)) if !patch.full_insert
                );
                if dropped_partial {
                    guard.pending.remove(slot);
                    let (kind, msg) = guard.failed_slots.get(slot).cloned().unwrap_or_else(|| {
                        (
                            io::ErrorKind::Other,
                            "escrita anterior da fila falhou".to_owned(),
                        )
                    });
                    self.invalidate_live(slot);
                    let mut remaining = Vec::with_capacity(guard.waiters.len());
                    for entry in guard.waiters.drain(..) {
                        if entry.slot.as_deref() == Some(slot) {
                            to_fail.push((entry.waiter, kind, msg.clone()));
                        } else {
                            remaining.push(entry);
                        }
                    }
                    guard.waiters = remaining;
                }
                if guard.in_flight_slots.contains(slot) {
                    let waiter = SyncWaiter::new();
                    guard.flush_visible = true;
                    guard.visible_waiters.push(WaiterEntry {
                        slot: Some(slot.to_owned()),
                        report_failed_slots: false,
                        in_flight_error: None,
                        waiter: Arc::clone(&waiter),
                    });
                    self.queue.1.notify_one();
                    Some(waiter)
                } else {
                    None
                }
            };
            for (waiter, kind, msg) in to_fail {
                waiter.complete(Err(io::Error::new(kind, msg)));
            }
            if let Some(waiter) = in_flight_waiter {
                let _ = waiter.wait();
                continue;
            }
            break;
        }
    }

    /// Limpa a marca de erro do slot somente após o `Store` recarregar o estado confirmado do disco.
    pub(crate) fn clear_slot_error(&self, slot: &str) {
        let mut guard = self.queue.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.failed_slots.remove(slot);
    }

    /// Registra posse ativa de um `Store` sobre `slot`.
    pub(crate) fn retain_slot(&self, slot: &str) {
        let mut guard = self.queue.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard.active_slots.entry(slot.to_owned()).or_insert(0) += 1;
    }

    /// Libera a posse de um `Store` sobre `slot` e remove o snapshot em `live` se não houver
    /// outro `Store` nem escrita pendente/em voo dependendo dele.
    pub(crate) fn release_slot(&self, slot: &str) {
        let mut guard = self.queue.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(count) = guard.active_slots.get_mut(slot) {
            if *count > 1 {
                *count -= 1;
                return;
            }
            guard.active_slots.remove(slot);
        }
        if !guard.pending.contains_key(slot) && !guard.in_flight_slots.contains(slot) {
            self.invalidate_live(slot);
        }
    }

    /// Semeia o cache em memória com a revisão real lida do SQLite (sem fabricar revisão nova).
    pub(crate) fn seed_live_cache(&self, slot: &str, disk_revision: u64, state: Arc<State>) {
        // Garante que a próxima escrita real gere revisão estritamente maior que `disk_revision`.
        let next = disk_revision.saturating_add(1);
        self.next_revision.fetch_max(next, Ordering::AcqRel);
        self.update_live_cache(slot, disk_revision, state);
    }

    pub(crate) fn invalidate_live(&self, slot: &str) {
        let mut live = self.live.write().unwrap_or_else(std::sync::PoisonError::into_inner);
        live.remove(slot);
    }

    /// Lê o estado em memória se quente.
    pub(crate) fn read_cached(&self, slot: &str) -> Option<(u64, Arc<State>)> {
        let live = self.live.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        let cached = live.get(slot)?;
        Some((cached.revision, Arc::clone(&cached.state)))
    }

    /// Lê diretamente do SQLite (pulando o cache em memória), retornando `(State, revision)`.
    /// Só drena a fila se `slot` estiver pendente ou em voo.
    pub(crate) fn read_from_disk(&self, slot: &str) -> io::Result<Option<(State, u64)>> {
        self.flush_slot_if_pending(slot)?;
        read_state_direct(&self.db_path, slot)
    }

    /// Lê diretamente do SQLite sem enfileirar novo flush (usado por `unfence` após `drain_failed_slot`).
    pub(crate) fn read_direct_no_flush(&self, slot: &str) -> io::Result<Option<(State, u64)>> {
        read_state_direct(&self.db_path, slot)
    }

    pub(crate) fn stats(&self) -> WalStats {
        self.counters.snapshot()
    }

    fn update_live_cache(&self, slot: &str, revision: u64, state: Arc<State>) {
        let mut live = self.live.write().unwrap_or_else(std::sync::PoisonError::into_inner);
        let keep_newer = live.get(slot).is_some_and(|c| c.revision > revision);
        if !keep_newer {
            live.insert(slot.to_owned(), CachedSlot { revision, state });
        }
    }

    fn shutdown_and_join(&self) {
        {
            let mut guard = self.queue.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.shutdown = true;
            guard.immediate = true;
            guard.durable_sync = true;
            guard.coalesce_deadline = None;
            self.queue.1.notify_all();
        }
        if let Some(handle) = self.thread.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
            let _ = handle.join();
        }
    }
}

/// Caminho do banco SQLite WAL correspondente a `state_path` (`<pasta de runtime>/queue.db`).
pub fn wal_db_path(state_path: &Path) -> PathBuf {
    runtime_dir_of(state_path).join(DB_FILE_NAME)
}

/// Estatísticas do writer WAL ativo da pasta de `state_path`, se houver `Store` aberto.
pub fn wal_stats(state_path: &Path) -> Option<WalStats> {
    WalLease::existing_for(state_path).map(|handle| handle.stats())
}

/// Retrato operacional do banco WAL na pasta `runtime_dir` (tamanhos, sessões, legados e métricas do writer).
pub fn wal_diagnostics(runtime_dir: &Path) -> WalDiagnostics {
    let probe = runtime_dir.join("_");
    let stats = WalLease::existing_for(&probe).map(|handle| handle.stats());
    let db_path = runtime_dir.join(DB_FILE_NAME);
    let wal_path = wal_sidecar_path(&db_path);
    let shm_path = shm_sidecar_path(&db_path);
    let db_bytes = std::fs::metadata(&db_path).map_or(0, |m| m.len());
    let wal_bytes = std::fs::metadata(&wal_path).map_or(0, |m| m.len());
    let shm_bytes = std::fs::metadata(&shm_path).map_or(0, |m| m.len());
    let sessions = if db_path.exists() {
        open_sqlite_readonly(&db_path)
            .ok()
            .and_then(|db| match db {
                ReadDb::Ready(conn) => conn
                    .query_row("SELECT COUNT(*) FROM queue_sessions", [], |row| {
                        row.get::<_, i64>(0)
                    })
                    .ok()
                    .map(|n| n.max(0) as u64),
                ReadDb::Uninitialized => Some(0),
            })
    } else {
        Some(0)
    };
    let legacy_json_count = match std::fs::read_dir(runtime_dir) {
        Ok(entries) => {
            let mut count = 0u64;
            let mut unreadable = false;
            for entry in entries {
                match entry {
                    Ok(entry) => {
                        if entry.path().extension().is_some_and(|ext| ext == "json") {
                            count += 1;
                        }
                    }
                    Err(_) => {
                        unreadable = true;
                        break;
                    }
                }
            }
            (!unreadable).then_some(count)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Some(0),
        Err(_) => None,
    };
    let round2 = |v: f64| (v * 100.0).round() / 100.0;
    let avg_slots_per_tx = stats
        .filter(|s| s.transactions > 0)
        .map(|s| round2(s.slots_written as f64 / s.transactions as f64));
    let commit_ms_avg = stats
        .filter(|s| s.transactions > 0)
        .map(|s| round2(s.commit_us_total as f64 / s.transactions as f64 / 1000.0));
    let commit_ms_max = stats
        .filter(|s| s.transactions > 0)
        .map(|s| round2(s.commit_us_max as f64 / 1000.0));
    let immediate_ms_avg = stats
        .filter(|s| s.immediate_commits > 0)
        .map(|s| round2(s.immediate_us_total as f64 / s.immediate_commits as f64 / 1000.0));
    let immediate_ms_max = stats
        .filter(|s| s.immediate_commits > 0)
        .map(|s| round2(s.immediate_us_max as f64 / 1000.0));
    WalDiagnostics {
        active_writer: stats.is_some(),
        db_bytes,
        wal_bytes,
        shm_bytes,
        sessions,
        legacy_json_count,
        stats,
        avg_slots_per_tx,
        commit_ms_avg,
        commit_ms_max,
        immediate_ms_avg,
        immediate_ms_max,
    }
}

/// Chave do slot dentro do banco WAL (nome do arquivo de `state_path`).
pub(crate) fn slot_of(state_path: &Path) -> io::Result<String> {
    state_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .ok_or_else(|| invalid("caminho de estado da fila inválido"))
}

/// Lê um estado diretamente do SQLite (sem depender de `Store` aberto), retornando `Ok(None)` se ausente.
pub(crate) fn read_state_sqlite(state_path: &Path) -> io::Result<Option<State>> {
    let slot = slot_of(state_path)?;
    if let Some(handle) = WalLease::existing_for(state_path) {
        if let Some((_, state)) = handle.read_cached(&slot) {
            return Ok(Some((*state).clone()));
        }
        return Ok(handle.read_from_disk(&slot)?.map(|(state, _)| state));
    }
    let db_path = wal_db_path(state_path);
    if !db_path.exists() {
        return Ok(None);
    }
    Ok(read_state_direct(&db_path, &slot)?.map(|(state, _)| state))
}

/// Verifica se existe registro no SQLite para `state_path`.
pub(crate) fn exists_sqlite(state_path: &Path) -> io::Result<bool> {
    let slot = slot_of(state_path)?;
    if let Some(handle) = WalLease::existing_for(state_path) {
        if handle.read_cached(&slot).is_some() {
            return Ok(true);
        }
        handle.flush_slot_if_pending(&slot)?;
    }
    let db_path = wal_db_path(state_path);
    if !db_path.exists() {
        return Ok(false);
    }
    let ReadDb::Ready(conn) = open_sqlite_readonly(&db_path)? else {
        return Ok(false);
    };
    let found: Option<i64> = conn
        .query_row("SELECT 1 FROM queue_sessions WHERE slot = ?1", params![slot], |row| row.get(0))
        .optional()
        .map_err(map_sqlite_err)?;
    Ok(found.is_some())
}

/// Revisão monotônica do slot no SQLite (ou cache vivo); `Ok(None)` se ausente no SQLite.
pub(crate) fn revision_sqlite(state_path: &Path) -> io::Result<Option<u64>> {
    let slot = slot_of(state_path)?;
    if let Some(handle) = WalLease::existing_for(state_path) {
        if let Some((rev, _)) = handle.read_cached(&slot) {
            return Ok(Some(rev));
        }
        handle.flush_slot_if_pending(&slot)?;
    }
    let db_path = wal_db_path(state_path);
    if !db_path.exists() {
        return Ok(None);
    }
    let ReadDb::Ready(conn) = open_sqlite_readonly(&db_path)? else {
        return Ok(None);
    };
    let rev: Option<i64> = conn
        .query_row(
            "SELECT revision FROM queue_sessions WHERE slot = ?1",
            params![slot],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;
    Ok(rev.map(|value| value.max(0) as u64))
}

/// Lê apenas a coluna `generation` em O(1), sem desserializar o JSON do estado.
pub(crate) fn generation_sqlite(state_path: &Path) -> io::Result<Option<u64>> {
    let slot = slot_of(state_path)?;
    if let Some(handle) = WalLease::existing_for(state_path) {
        if let Some((_, state)) = handle.read_cached(&slot) {
            return Ok(Some(state.generation));
        }
        handle.flush_slot_if_pending(&slot)?;
    }
    let db_path = wal_db_path(state_path);
    if !db_path.exists() {
        return Ok(None);
    }
    let ReadDb::Ready(conn) = open_sqlite_readonly(&db_path)? else {
        return Ok(None);
    };
    let generation: Option<i64> = conn
        .query_row(
            "SELECT generation FROM queue_sessions WHERE slot = ?1",
            params![slot],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;
    Ok(generation.map(|value| value.max(0) as u64))
}

/// Verifica se há linha não entregue lendo apenas `rows_json` (ou o cache vivo), sem tocar `runtime_json`.
pub(crate) fn has_pending_rows_sqlite(state_path: &Path) -> io::Result<Option<bool>> {
    let slot = slot_of(state_path)?;
    if let Some(handle) = WalLease::existing_for(state_path) {
        if let Some((_, state)) = handle.read_cached(&slot) {
            return Ok(Some(state.rows.iter().any(|row| row["delivered"] != true)));
        }
        handle.flush_slot_if_pending(&slot)?;
    }
    let db_path = wal_db_path(state_path);
    if !db_path.exists() {
        return Ok(None);
    }
    let ReadDb::Ready(conn) = open_sqlite_readonly(&db_path)? else {
        return Ok(None);
    };
    let raw: Option<Vec<u8>> = conn
        .query_row(
            "SELECT rows_json FROM queue_sessions WHERE slot = ?1",
            params![slot],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;
    let Some(bytes) = raw else {
        return Ok(None);
    };
    let rows: Vec<Value> = serde_json::from_slice(&bytes).map_err(|_| invalid("estado da fila inválido"))?;
    Ok(Some(rows.iter().any(|row| row["delivered"] != true)))
}

/// Conta mensagens esperando usando o cache vivo ou lendo só `rows_json` + `ops_json` + `generation`
/// (pula `runtime_json`, onde fica o catálogo de comandos).
pub(crate) fn waiting_in_sqlite(state_path: &Path, created: f64) -> io::Result<Option<usize>> {
    let slot = slot_of(state_path)?;
    if let Some(handle) = WalLease::existing_for(state_path) {
        if let Some((_, state)) = handle.read_cached(&slot) {
            return Ok(Some(waiting_ids(&state, created).len()));
        }
        handle.flush_slot_if_pending(&slot)?;
    }
    let db_path = wal_db_path(state_path);
    if !db_path.exists() {
        return Ok(None);
    }
    let ReadDb::Ready(conn) = open_sqlite_readonly(&db_path)? else {
        return Ok(None);
    };
    let record: Option<(i64, Vec<u8>, Vec<u8>)> = conn
        .query_row(
            "SELECT generation, rows_json, ops_json FROM queue_sessions WHERE slot = ?1",
            params![slot],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(map_sqlite_err)?;
    let Some((generation, rows_bytes, ops_bytes)) = record else {
        return Ok(None);
    };
    let rows: Vec<Value> = serde_json::from_slice(&rows_bytes).map_err(|_| invalid("estado da fila inválido"))?;
    let operations: BTreeMap<String, Operation> =
        serde_json::from_slice(&ops_bytes).map_err(|_| invalid("estado da fila inválido"))?;
    let partial = State {
        version: 2,
        owner_key: String::new(),
        generation: generation.max(0) as u64,
        name: String::new(),
        rows,
        operations,
        used_occurrences: BTreeMap::new(),
        runtime_state: Value::Object(serde_json::Map::new()),
        next_seq: 1,
    };
    Ok(Some(waiting_ids(&partial, created).len()))
}

/// Lê apenas o `name` gravado para o slot no SQLite (sem apagar), para que `discard` consiga
/// remover a projeção antes do `DELETE` e permaneça retomável em caso de falha de E/S.
pub(crate) fn read_slot_name_sqlite(state_path: &Path) -> io::Result<Option<String>> {
    let slot = slot_of(state_path)?;
    if let Some(handle) = WalLease::existing_for(state_path) {
        if let Some((_, state)) = handle.read_cached(&slot) {
            return Ok(Some(state.name.clone()));
        }
        handle.flush_slot_if_pending(&slot)?;
        return read_slot_name_direct(&handle.db_path, &slot);
    }
    read_slot_name_direct(&wal_db_path(state_path), &slot)
}

/// Apaga o slot no SQLite e devolve o `name` gravado (se existia), para remover a projeção `.jsonl`.
/// Não desserializa os blobs JSON: consegue descartar mesmo um registro corrompido.
pub(crate) fn delete_sqlite(state_path: &Path) -> io::Result<Option<String>> {
    let slot = slot_of(state_path)?;
    if let Some(handle) = WalLease::existing_for(state_path) {
        let name = if let Some((_, state)) = handle.read_cached(&slot) {
            Some(state.name.clone())
        } else {
            handle.flush_slot_if_pending(&slot)?;
            read_slot_name_direct(&handle.db_path, &slot)?
        };
        if name.is_some() {
            handle.delete(&slot)?;
        }
        return Ok(name);
    }
    let db_path = wal_db_path(state_path);
    if !db_path.exists() {
        return Ok(None);
    }
    let mut writer = open_sqlite(&db_path)?;
    let tx = writer
        .conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(map_sqlite_err)?;
    let record: Option<(String, i64)> = tx
        .query_row(
            "SELECT name, revision FROM queue_sessions WHERE slot = ?1",
            params![slot],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(map_sqlite_err)?;
    let name = record.as_ref().map(|(n, _)| n.clone());
    if let Some((_, rev)) = record {
        tx.execute(
            "INSERT INTO queue_meta (key, value) VALUES ('max_revision', ?1) \
             ON CONFLICT(key) DO UPDATE SET value = MAX(value, excluded.value)",
            params![rev],
        )
        .map_err(map_sqlite_err)?;
    }
    tx.execute("DELETE FROM queue_sessions WHERE slot = ?1", params![slot])
        .map_err(map_sqlite_err)?;
    tx.execute("DELETE FROM queue_runtime_state WHERE slot = ?1", params![slot])
        .map_err(map_sqlite_err)?;
    tx.commit().map_err(map_sqlite_err)?;
    Ok(name)
}

/// Lista todos os estados íntegros gravados no banco SQLite de `runtime_dir` (se existir),
/// devolvendo também o conjunto completo de slots presentes em `queue_sessions` (inclusive os
/// corrompidos) para preservar a precedência do SQLite sobre eventuais `.json` legados residuais.
pub(crate) fn list_states_sqlite(runtime_dir: &Path) -> io::Result<(Vec<(String, State)>, HashSet<String>)> {
    let db_path = runtime_dir.join(DB_FILE_NAME);
    if let Some(handle) = WalLease::existing_for(&runtime_dir.join("_")) {
        handle.flush_all_if_pending()?;
    }
    if !db_path.exists() {
        return Ok((Vec::new(), HashSet::new()));
    }
    let ReadDb::Ready(conn) = open_sqlite_readonly(&db_path)? else {
        return Ok((Vec::new(), HashSet::new()));
    };
    let mut stmt = conn
        .prepare(
            "SELECT s.slot, s.owner_key, s.version, s.generation, s.name, s.next_seq, s.revision, \
             s.rows_json, s.ops_json, s.used_json, r.runtime_json \
             FROM queue_sessions s \
             LEFT JOIN queue_runtime_state r ON r.slot = s.slot",
        )
        .map_err(map_sqlite_err)?;
    let rows = stmt
        .query_map([], |row| {
            let slot: String = match row.get(0) {
                Ok(slot) => slot,
                Err(_) => return Ok(None),
            };
            match RawSessionRow::from_row(row, 1) {
                Ok(raw) => Ok(Some((slot, Some(raw)))),
                Err(_) => {
                    tracing::warn!(slot = %slot, "colunas corrompidas ignoradas ao listar sessões");
                    Ok(Some((slot, None)))
                }
            }
        })
        .map_err(map_sqlite_err)?;

    let mut out = Vec::new();
    let mut all_slots = HashSet::new();
    for item in rows {
        let Some((slot, raw)) = item.map_err(map_sqlite_err)? else {
            continue;
        };
        all_slots.insert(slot.clone());
        let Some(raw) = raw else {
            continue;
        };
        match raw.into_state() {
            Ok((state, _)) => out.push((slot, state)),
            Err(_) => {
                tracing::warn!(slot = %slot, "estado da fila corrompido ignorado ao listar sessões");
            }
        }
    }
    Ok((out, all_slots))
}

fn writer_loop(
    db_path: PathBuf,
    mut conn: Option<WriterConn>,
    queue: Arc<(Mutex<WriterQueue>, Condvar)>,
    live: Arc<RwLock<HashMap<String, CachedSlot>>>,
    counters: Arc<WalCounters>,
) {
    loop {
        let (batch, waiters, rejected_slots, was_immediate, durable_sync, shutting_down) = {
            let mut guard = queue.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            loop {
                let due = guard
                    .coalesce_deadline
                    .is_some_and(|deadline| Instant::now() >= deadline);
                if guard.shutdown
                    || guard.immediate
                    || guard.flush_visible
                    || due
                    || !guard.waiters.is_empty()
                    || !guard.visible_waiters.is_empty()
                {
                    break;
                }
                if let Some(deadline) = guard.coalesce_deadline {
                    let wait = deadline.saturating_duration_since(Instant::now());
                    if wait.is_zero() {
                        break;
                    }
                    let (next, _) = queue
                        .1
                        .wait_timeout(guard, wait)
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard = next;
                } else {
                    guard = queue
                        .1
                        .wait(guard)
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                }
            }
            let due = guard
                .coalesce_deadline
                .is_some_and(|deadline| Instant::now() >= deadline);
            let slot_scoped_visible = !guard.shutdown
                && !guard.immediate
                && !due
                && guard.waiters.is_empty()
                && !guard.visible_waiters.is_empty()
                && guard.visible_waiters.iter().all(|w| w.slot.is_some());
            let raw_batch = if slot_scoped_visible {
                let wanted: HashSet<String> = guard
                    .visible_waiters
                    .iter()
                    .filter_map(|w| w.slot.clone())
                    .collect();
                let mut selected = BTreeMap::new();
                for slot in wanted {
                    if let Some(op) = guard.pending.remove(&slot) {
                        selected.insert(slot, op);
                    }
                }
                selected
            } else {
                std::mem::take(&mut guard.pending)
            };
            let mut batch = BTreeMap::new();
            let mut rejected_slots: HashMap<String, (io::ErrorKind, String)> = HashMap::new();
            for (slot, op) in raw_batch {
                // Jamais aplicar um patch parcial (`!full_insert`) sobre um slot cujo commit anterior
                // falhou e ainda não passou por `unfence()`: isso aplicaria `COALESCE` sobre estado
                // não gravado e corromperia `ops_json` vs `rows_json`/`runtime_json`.
                let blocked_partial = matches!(&op, PendingOp::Upsert(patch) if !patch.full_insert);
                if blocked_partial
                    && let Some(err) = guard.failed_slots.get(&slot).cloned()
                {
                    rejected_slots.insert(slot, err);
                    continue;
                }
                batch.insert(slot, op);
            }
            let mut waiters = std::mem::take(&mut guard.waiters);
            waiters.extend(std::mem::take(&mut guard.visible_waiters));
            let was_immediate = guard.immediate || guard.shutdown;
            let durable_sync = guard.durable_sync || guard.shutdown;
            let shutting_down = guard.shutdown;
            guard.immediate = false;
            guard.durable_sync = false;
            guard.flush_visible = false;
            if guard.pending.is_empty() {
                guard.coalesce_deadline = None;
            }
            guard.in_flight_slots = batch.keys().cloned().collect();
            (batch, waiters, rejected_slots, was_immediate, durable_sync, shutting_down)
        };

        if !rejected_slots.is_empty() {
            let mut live_guard = live.write().unwrap_or_else(std::sync::PoisonError::into_inner);
            for slot in rejected_slots.keys() {
                live_guard.remove(slot);
            }
        }

        let (result, failed_slots_snap) = if !batch.is_empty() {
            let slots: Vec<String> = batch.keys().cloned().collect();
            let coalesced_slots: HashSet<String> = batch
                .iter()
                .filter_map(|(slot, op)| match op {
                    PendingOp::Upsert(patch) if patch.has_coalesced || !was_immediate => {
                        Some(slot.clone())
                    }
                    _ => None,
                })
                .collect();
            let upsert_slots: Vec<String> = batch
                .iter()
                .filter(|(_, op)| matches!(op, PendingOp::Upsert(_)))
                .map(|(slot, _)| slot.clone())
                .collect();
            let outcome = apply_batch(&db_path, &mut conn, batch, was_immediate, durable_sync, &counters);
            let snap = if let Err(ref error) = outcome {
                let mut guard = queue.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                // Barreiras registradas enquanto este lote estava em voo (`visible_waiters`)
                // aguardaram por ele e precisam receber sua falha, mesmo quando ignoram erros
                // históricos de `failed_slots`.
                let in_flight = std::mem::take(&mut guard.in_flight_slots);
                for waiter_entry in &mut guard.visible_waiters {
                    if waiter_entry.slot.is_none()
                        || waiter_entry
                            .slot
                            .as_deref()
                            .is_some_and(|s| in_flight.contains(s))
                    {
                        waiter_entry
                            .in_flight_error
                            .get_or_insert((error.kind(), error.to_string()));
                    }
                }
                {
                    let mut live_guard =
                        live.write().unwrap_or_else(std::sync::PoisonError::into_inner);
                    for slot in &slots {
                        live_guard.remove(slot);
                    }
                }
                for slot in &upsert_slots {
                    // Registra a falha para todo slot com escrita coalescida no lote (seja por timer,
                    // flush ou carona numa transação Immediate de outra sessão) E também para qualquer
                    // slot que já recebeu um próximo patch parcial enquanto este lote estava em voo.
                    let has_queued_partial = matches!(
                        guard.pending.get(slot),
                        Some(PendingOp::Upsert(next)) if !next.full_insert
                    );
                    if coalesced_slots.contains(slot) || has_queued_partial {
                        guard
                            .failed_slots
                            .insert(slot.clone(), (error.kind(), error.to_string()));
                    }
                }
                guard.failed_slots.clone()
            } else {
                let mut guard = queue.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.in_flight_slots.clear();
                {
                    let mut live_guard =
                        live.write().unwrap_or_else(std::sync::PoisonError::into_inner);
                    for slot in &slots {
                        if !guard.active_slots.contains_key(slot)
                            && !guard.pending.contains_key(slot)
                        {
                            live_guard.remove(slot);
                        }
                    }
                }
                guard.failed_slots.clone()
            };
            (outcome, snap)
        } else {
            let outcome = if durable_sync {
                sync_normal_writes_to_disk(&db_path, &mut conn)
            } else {
                Ok(())
            };
            let snap = {
                let mut guard = queue.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.in_flight_slots.clear();
                guard.failed_slots.clone()
            };
            (outcome, snap)
        };

        for entry in waiters {
            if let Some((kind, msg)) = entry.in_flight_error {
                entry.waiter.complete(Err(io::Error::new(kind, msg)));
                continue;
            }
            if let Some(slot) = entry.slot.as_deref()
                && let Some((kind, msg)) = rejected_slots.get(slot)
            {
                entry.waiter.complete(Err(io::Error::new(*kind, msg.clone())));
                continue;
            }
            if entry.report_failed_slots
                && let Some(slot) = entry.slot.as_deref()
                && result.is_ok()
                && let Some((kind, msg)) = failed_slots_snap.get(slot)
            {
                entry.waiter.complete(Err(io::Error::new(*kind, msg.clone())));
                continue;
            }
            if entry.report_failed_slots
                && entry.slot.is_none()
                && result.is_ok()
                && let Some((kind, msg)) = rejected_slots
                    .values()
                    .next()
                    .or_else(|| failed_slots_snap.values().next())
            {
                entry.waiter.complete(Err(io::Error::new(*kind, msg.clone())));
                continue;
            }
            match &result {
                Ok(()) => entry.waiter.complete(Ok(())),
                Err(err) => entry
                    .waiter
                    .complete(Err(io::Error::new(err.kind(), err.to_string()))),
            }
        }

        if shutting_down {
            let drained = {
                let guard = queue.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.pending.is_empty()
                    && guard.waiters.is_empty()
                    && guard.visible_waiters.is_empty()
            };
            if drained {
                // Fecha explicitamente a conexão para liberar handles de arquivo (especialmente no Windows).
                drop(conn);
                break;
            }
        }
    }
}

/// Garante durabilidade no disco para commits anteriores feitos em modo `NORMAL` quando um `flush()`
/// ou encerramento chega sem novas mutações pendentes.
fn sync_normal_writes_to_disk(db_path: &Path, conn_slot: &mut Option<WriterConn>) -> io::Result<()> {
    let Some(writer) = conn_slot.as_mut() else {
        return Ok(());
    };
    if !writer.dirty_normal_since_full {
        return Ok(());
    }
    if let Err(err) = ensure_db_path_matches(db_path, writer.file_id) {
        *conn_slot = None;
        return Err(err);
    }
    if writer.sync_mode != SyncMode::Full {
        if let Err(err) = writer.conn.pragma_update(None, "synchronous", "FULL") {
            *conn_slot = None;
            return Err(map_sqlite_err(err));
        }
        writer.sync_mode = SyncMode::Full;
    }
    let (busy, log, checkpointed): (i64, i64, i64) = writer
        .conn
        .query_row("PRAGMA wal_checkpoint(FULL)", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .map_err(map_sqlite_err)?;
    if busy == 0 && (log <= 0 || checkpointed >= log) {
        writer.dirty_normal_since_full = false;
        return Ok(());
    }
    // Se algum leitor externo segurou o checkpoint, sincroniza o arquivo `-wal` diretamente para
    // garantir durabilidade dos frames já commitados em modo `NORMAL`.
    let wal_path = wal_sidecar_path(db_path);
    match OpenOptions::new().read(true).write(true).open(&wal_path) {
        Ok(file) => {
            file.sync_data()?;
            writer.dirty_normal_since_full = false;
            Ok(())
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            writer.dirty_normal_since_full = false;
            Ok(())
        }
        Err(err) => Err(err),
    }
}

fn wal_sidecar_path(db_path: &Path) -> PathBuf {
    let mut os = db_path.as_os_str().to_os_string();
    os.push("-wal");
    PathBuf::from(os)
}

fn shm_sidecar_path(db_path: &Path) -> PathBuf {
    let mut os = db_path.as_os_str().to_os_string();
    os.push("-shm");
    PathBuf::from(os)
}

fn apply_batch(
    db_path: &Path,
    conn_slot: &mut Option<WriterConn>,
    batch: BTreeMap<String, PendingOp>,
    immediate: bool,
    durable_sync: bool,
    counters: &WalCounters,
) -> io::Result<()> {
    if let Some(writer) = conn_slot.as_ref()
        && let Err(err) = ensure_db_path_matches(db_path, writer.file_id)
    {
        *conn_slot = None;
        return Err(err);
    }
    if conn_slot.is_none() {
        *conn_slot = Some(open_sqlite(db_path)?);
    }
    let writer = conn_slot.as_mut().expect("conexão aberta acima");
    // Em modo WAL, `PRAGMA synchronous = NORMAL` preserva consistência e durabilidade em queda do
    // processo sem pagar `fsync` por commit no caminho quente do envio; `flush_slot()` e o
    // encerramento elevam para `FULL` para sincronizar o WAL no disco.
    let target_sync = if durable_sync { SyncMode::Full } else { SyncMode::Normal };
    if writer.sync_mode != target_sync {
        let mode = match target_sync {
            SyncMode::Full => "FULL",
            SyncMode::Normal => "NORMAL",
        };
        if let Err(err) = writer.conn.pragma_update(None, "synchronous", mode) {
            *conn_slot = None;
            return Err(map_sqlite_err(err));
        }
        writer.sync_mode = target_sync;
    }

    let batch_slots = batch.len();
    let started = Instant::now();
    let exec_result = execute_transaction(&mut writer.conn, &batch);
    match exec_result {
        Ok(()) => {
            counters.record_commit(batch_slots, immediate, started.elapsed());
            writer.dirty_normal_since_full = !durable_sync;
            Ok(())
        }
        Err(err) => {
            counters.failed_batches.fetch_add(1, Ordering::Relaxed);
            if is_connection_broken(&err) {
                *conn_slot = None;
            }
            Err(err)
        }
    }
}

fn execute_transaction(conn: &mut Connection, batch: &BTreeMap<String, PendingOp>) -> io::Result<()> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(map_sqlite_err)?;

    let mut max_rev: i64 = 0;
    for (slot, op) in batch {
        match op {
            PendingOp::Delete(rev) => {
                max_rev = max_rev.max(i64::try_from(*rev).unwrap_or(i64::MAX));
                tx.prepare_cached("DELETE FROM queue_sessions WHERE slot = ?1")
                    .map_err(map_sqlite_err)?
                    .execute(params![slot])
                    .map_err(map_sqlite_err)?;
                tx.prepare_cached("DELETE FROM queue_runtime_state WHERE slot = ?1")
                    .map_err(map_sqlite_err)?
                    .execute(params![slot])
                    .map_err(map_sqlite_err)?;
            }
            PendingOp::Upsert(patch) => {
                max_rev = max_rev.max(patch.revision as i64);
                let updated = if patch.full_insert {
                    0
                } else {
                    tx.prepare_cached(
                        "UPDATE queue_sessions SET \
                         owner_key = ?2, version = ?3, generation = ?4, name = ?5, next_seq = ?6, \
                         revision = ?7, \
                         rows_json = COALESCE(?8, rows_json), \
                         ops_json = COALESCE(?9, ops_json), \
                         used_json = COALESCE(?10, used_json), \
                         waiting_count = ?11, delivery_uncertain = ?12, updated_at = ?13 \
                         WHERE slot = ?1",
                    )
                    .map_err(map_sqlite_err)?
                    .execute(params![
                        patch.slot,
                        patch.owner_key,
                        i64::from(patch.version),
                        patch.generation as i64,
                        patch.name,
                        patch.next_seq as i64,
                        patch.revision as i64,
                        patch.rows_json.as_deref(),
                        patch.ops_json.as_deref(),
                        patch.used_json.as_deref(),
                        patch.waiting_count as i64,
                        i64::from(patch.delivery_uncertain),
                        patch.updated_at,
                    ])
                    .map_err(map_sqlite_err)?
                };
                if updated == 0 {
                    let rows = match &patch.rows_json {
                        Some(bytes) => bytes.clone(),
                        None => serde_json::to_vec(&patch.state.rows)?,
                    };
                    let ops = match &patch.ops_json {
                        Some(bytes) => bytes.clone(),
                        None => serde_json::to_vec(&patch.state.operations)?,
                    };
                    let used = match &patch.used_json {
                        Some(bytes) => bytes.clone(),
                        None => serde_json::to_vec(&patch.state.used_occurrences)?,
                    };
                    tx.prepare_cached(
                        "INSERT INTO queue_sessions ( \
                         slot, owner_key, version, generation, name, next_seq, revision, \
                         rows_json, ops_json, used_json, \
                         waiting_count, delivery_uncertain, updated_at \
                         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13) \
                         ON CONFLICT(slot) DO UPDATE SET \
                         owner_key = excluded.owner_key, version = excluded.version, \
                         generation = excluded.generation, name = excluded.name, \
                         next_seq = excluded.next_seq, revision = excluded.revision, \
                         rows_json = excluded.rows_json, ops_json = excluded.ops_json, \
                         used_json = excluded.used_json, \
                         waiting_count = excluded.waiting_count, \
                         delivery_uncertain = excluded.delivery_uncertain, \
                         updated_at = excluded.updated_at",
                    )
                    .map_err(map_sqlite_err)?
                    .execute(params![
                        patch.slot,
                        patch.owner_key,
                        i64::from(patch.version),
                        patch.generation as i64,
                        patch.name,
                        patch.next_seq as i64,
                        patch.revision as i64,
                        rows,
                        ops,
                        used,
                        patch.waiting_count as i64,
                        i64::from(patch.delivery_uncertain),
                        patch.updated_at,
                    ])
                    .map_err(map_sqlite_err)?;
                }
                if updated == 0 || patch.runtime_json.is_some() {
                    let runtime = match &patch.runtime_json {
                        Some(bytes) => bytes.as_slice(),
                        None => &serde_json::to_vec(&patch.state.runtime_state)?,
                    };
                    tx.prepare_cached(
                        "INSERT INTO queue_runtime_state (slot, runtime_json) VALUES (?1, ?2) \
                         ON CONFLICT(slot) DO UPDATE SET runtime_json = excluded.runtime_json",
                    )
                    .map_err(map_sqlite_err)?
                    .execute(params![patch.slot, runtime])
                    .map_err(map_sqlite_err)?;
                }
            }
        }
    }

    if max_rev > 0 {
        tx.prepare_cached(
            "INSERT INTO queue_meta (key, value) VALUES ('max_revision', ?1) \
             ON CONFLICT(key) DO UPDATE SET value = MAX(value, excluded.value)",
        )
        .map_err(map_sqlite_err)?
        .execute(params![max_rev])
        .map_err(map_sqlite_err)?;
    }

    tx.commit().map_err(map_sqlite_err)
}

fn build_patch(
    slot: &str,
    state: Arc<State>,
    dirty: DirtyMask,
    full_insert: bool,
    has_coalesced: bool,
    revision: u64,
) -> io::Result<UpsertPatch> {
    // Valida inteiros u64 antes de gravar no SQLite (INTEGER assinado de 64 bits) para nunca
    // persistir valor negativo que o leitor rejeitaria após a remoção do legado.
    i64::try_from(state.generation).map_err(|_| invalid("geração da fila fora do intervalo SQLite"))?;
    i64::try_from(state.next_seq).map_err(|_| invalid("sequência da fila fora do intervalo SQLite"))?;
    i64::try_from(revision).map_err(|_| invalid("revisão da fila fora do intervalo SQLite"))?;
    let rows_json = (full_insert || dirty.rows)
        .then(|| serde_json::to_vec(&state.rows))
        .transpose()?;
    let ops_json = (full_insert || dirty.ops)
        .then(|| serde_json::to_vec(&state.operations))
        .transpose()?;
    let used_json = (full_insert || dirty.used)
        .then(|| serde_json::to_vec(&state.used_occurrences))
        .transpose()?;
    let runtime_json = (full_insert || dirty.runtime)
        .then(|| serde_json::to_vec(&state.runtime_state))
        .transpose()?;

    let waiting_count = waiting_ids(&state, 0.0).len() as u64;
    let delivery_uncertain = state.delivery_uncertain();
    let updated_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());

    Ok(UpsertPatch {
        slot: slot.to_owned(),
        owner_key: state.owner_key.clone(),
        version: state.version,
        generation: state.generation,
        name: state.name.clone(),
        next_seq: state.next_seq,
        revision,
        rows_json,
        ops_json,
        used_json,
        runtime_json,
        waiting_count,
        delivery_uncertain,
        updated_at,
        full_insert,
        has_coalesced,
        state,
    })
}

fn merge_pending(prev: PendingOp, mut next: UpsertPatch) -> UpsertPatch {
    match prev {
        PendingOp::Delete(_) => {
            next.full_insert = true;
            next
        }
        PendingOp::Upsert(old) => {
            next.full_insert |= old.full_insert;
            next.has_coalesced |= old.has_coalesced;
            if next.rows_json.is_none() {
                next.rows_json = old.rows_json;
            }
            if next.ops_json.is_none() {
                next.ops_json = old.ops_json;
            }
            if next.used_json.is_none() {
                next.used_json = old.used_json;
            }
            if next.runtime_json.is_none() {
                next.runtime_json = old.runtime_json;
            }
            next
        }
    }
}

fn open_sqlite(db_path: &Path) -> io::Result<WriterConn> {
    let parent = db_path.parent().ok_or_else(|| io::Error::other("caminho do banco sem diretório"))?;
    if !parent.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "diretório da fila não existe",
        ));
    }
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(db_path)?;

    let mut conn = Connection::open(db_path).map_err(map_sqlite_err)?;
    conn.busy_timeout(BUSY_TIMEOUT).map_err(map_sqlite_err)?;
    conn.pragma_update(None, "journal_mode", "WAL").map_err(map_sqlite_err)?;
    conn.pragma_update(None, "synchronous", "NORMAL").map_err(map_sqlite_err)?;
    conn.pragma_update(None, "journal_size_limit", JOURNAL_SIZE_LIMIT)
        .map_err(map_sqlite_err)?;
    conn.pragma_update(None, "temp_store", "MEMORY").map_err(map_sqlite_err)?;

    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(map_sqlite_err)?;
    if version == 0 {
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(map_sqlite_err)?;
        let tx_version: i64 = tx
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(map_sqlite_err)?;
        if tx_version == 0 {
            tx.execute_batch(SCHEMA_SQL).map_err(map_sqlite_err)?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)
                .map_err(map_sqlite_err)?;
        } else if tx_version != SCHEMA_VERSION {
            return Err(invalid("estado da fila incompatível"));
        }
        tx.commit().map_err(map_sqlite_err)?;
    } else if version != SCHEMA_VERSION {
        return Err(invalid("estado da fila incompatível"));
    } else {
        // Bancos v1 criados antes de `queue_meta` ganham a tabela de revisão monotônica na abertura.
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS queue_meta (key TEXT PRIMARY KEY, value INTEGER NOT NULL);",
        )
        .map_err(map_sqlite_err)?;
    }

    let file_id = file_id_of(db_path).ok();
    Ok(WriterConn {
        conn,
        sync_mode: SyncMode::Normal,
        file_id,
        // Um writer anterior pode ter caído com commits `NORMAL` ainda sem fsync: a primeira barreira os sincroniza.
        dirty_normal_since_full: true,
    })
}

enum ReadDb {
    /// Banco existe (ex.: recém-criado por outra abertura em andamento), mas ainda em `user_version = 0`.
    Uninitialized,
    Ready(Connection),
}

fn open_sqlite_readonly(db_path: &Path) -> io::Result<ReadDb> {
    let conn = Connection::open_with_flags(
        db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(map_sqlite_err)?;
    conn.busy_timeout(BUSY_TIMEOUT).map_err(map_sqlite_err)?;
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(map_sqlite_err)?;
    if version == 0 {
        return Ok(ReadDb::Uninitialized);
    }
    if version != SCHEMA_VERSION {
        return Err(invalid("estado da fila incompatível"));
    }
    Ok(ReadDb::Ready(conn))
}

struct RawSessionRow {
    owner_key: String,
    version: i64,
    generation: i64,
    name: String,
    next_seq: i64,
    revision: i64,
    rows_bytes: Vec<u8>,
    ops_bytes: Vec<u8>,
    used_bytes: Vec<u8>,
    runtime_bytes: Vec<u8>,
}

impl RawSessionRow {
    fn from_row(row: &rusqlite::Row<'_>, offset: usize) -> rusqlite::Result<Self> {
        Ok(Self {
            owner_key: row.get(offset)?,
            version: row.get(offset + 1)?,
            generation: row.get(offset + 2)?,
            name: row.get(offset + 3)?,
            next_seq: row.get(offset + 4)?,
            revision: row.get(offset + 5)?,
            rows_bytes: row.get(offset + 6)?,
            ops_bytes: row.get(offset + 7)?,
            used_bytes: row.get(offset + 8)?,
            runtime_bytes: row.get(offset + 9)?,
        })
    }

    fn into_state(self) -> io::Result<(State, u64)> {
        let rows: Vec<Value> =
            serde_json::from_slice(&self.rows_bytes).map_err(|_| invalid("estado da fila inválido"))?;
        let operations: BTreeMap<String, Operation> =
            serde_json::from_slice(&self.ops_bytes).map_err(|_| invalid("estado da fila inválido"))?;
        let used_occurrences: BTreeMap<String, Value> =
            serde_json::from_slice(&self.used_bytes).map_err(|_| invalid("estado da fila inválido"))?;
        let runtime_state: Value =
            serde_json::from_slice(&self.runtime_bytes).map_err(|_| invalid("estado da fila inválido"))?;
        let version = u32::try_from(self.version).map_err(|_| invalid("estado da fila incompatível"))?;
        let generation = u64::try_from(self.generation).map_err(|_| invalid("estado da fila incompatível"))?;
        let next_seq = u64::try_from(self.next_seq).map_err(|_| invalid("estado da fila incompatível"))?;
        let revision = u64::try_from(self.revision).map_err(|_| invalid("estado da fila incompatível"))?;
        if version != 2 || !rows.iter().all(Value::is_object) || !runtime_state.is_object() || next_seq == 0 {
            return Err(invalid("estado da fila incompatível"));
        }
        Ok((
            State {
                version,
                owner_key: self.owner_key,
                generation,
                name: self.name,
                rows,
                operations,
                used_occurrences,
                runtime_state,
                next_seq,
            },
            revision,
        ))
    }
}

fn read_state_direct(db_path: &Path, slot: &str) -> io::Result<Option<(State, u64)>> {
    if !db_path.exists() {
        return Ok(None);
    }
    let ReadDb::Ready(conn) = open_sqlite_readonly(db_path)? else {
        return Ok(None);
    };
    let record = conn
        .query_row(
            "SELECT s.owner_key, s.version, s.generation, s.name, s.next_seq, s.revision, \
             s.rows_json, s.ops_json, s.used_json, r.runtime_json \
             FROM queue_sessions s \
             JOIN queue_runtime_state r ON r.slot = s.slot \
             WHERE s.slot = ?1",
            params![slot],
            |row| RawSessionRow::from_row(row, 0),
        )
        .optional()
        .map_err(map_sqlite_err)?;
    match record {
        Some(raw) => Ok(Some(raw.into_state()?)),
        None => Ok(None),
    }
}

fn read_slot_name_direct(db_path: &Path, slot: &str) -> io::Result<Option<String>> {
    if !db_path.exists() {
        return Ok(None);
    }
    let ReadDb::Ready(conn) = open_sqlite_readonly(db_path)? else {
        return Ok(None);
    };
    conn.query_row(
        "SELECT name FROM queue_sessions WHERE slot = ?1",
        params![slot],
        |row| row.get(0),
    )
    .optional()
    .map_err(map_sqlite_err)
}

fn query_max_revision(writer: &WriterConn) -> io::Result<u64> {
    let sessions_max: Option<i64> = writer
        .conn
        .query_row("SELECT MAX(revision) FROM queue_sessions", [], |row| row.get(0))
        .map_err(map_sqlite_err)?;
    let meta_max: Option<i64> = writer
        .conn
        .query_row(
            "SELECT value FROM queue_meta WHERE key = 'max_revision'",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;
    let max = sessions_max.unwrap_or(0).max(meta_max.unwrap_or(0)).max(0);
    Ok(max as u64)
}

fn runtime_dir_of(state_path: &Path) -> &Path {
    state_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

fn canonical_db_path(state_path: &Path) -> io::Result<PathBuf> {
    let dir = runtime_dir_of(state_path);
    std::fs::create_dir_all(dir)?;
    let canonical = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    Ok(canonical.join(DB_FILE_NAME))
}

fn canonical_db_path_existing(state_path: &Path) -> Option<PathBuf> {
    let dir = runtime_dir_of(state_path);
    let canonical = std::fs::canonicalize(dir).ok()?;
    Some(canonical.join(DB_FILE_NAME))
}

fn file_id_of(path: &Path) -> io::Result<FileId> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::metadata(path)?;
        Ok(FileId {
            dev: meta.dev(),
            ino: meta.ino(),
        })
    }
    #[cfg(not(unix))]
    {
        let _ = std::fs::metadata(path)?;
        Ok(FileId {})
    }
}

fn ensure_db_path_matches(db_path: &Path, expected: Option<FileId>) -> io::Result<()> {
    let current = file_id_of(db_path)?;
    if let Some(expected) = expected && current != expected {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "arquivo do banco da fila foi trocado",
        ));
    }
    Ok(())
}

fn map_sqlite_err(err: rusqlite::Error) -> io::Error {
    match err.sqlite_error_code() {
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => {
            invalid("estado da fila inválido")
        }
        Some(ErrorCode::ReadOnly | ErrorCode::PermissionDenied) => {
            io::Error::new(io::ErrorKind::PermissionDenied, err.to_string())
        }
        Some(ErrorCode::CannotOpen) => io::Error::new(io::ErrorKind::NotFound, err.to_string()),
        _ => io::Error::other(err.to_string()),
    }
}

fn is_connection_broken(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
    )
}

/// Resumo leve extraído da `Action` antes de movê-la para `apply`, sem alocações.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ActionHint {
    rows: RowsTouch,
    used: bool,
    runtime: bool,
    coalesce: CoalesceKind,
}

#[derive(Clone, Copy, Debug)]
enum RowsTouch {
    Never,
    OnLenChange,
    Always,
}

#[derive(Clone, Copy, Debug)]
enum CoalesceKind {
    Immediate,
    UnlessBarrier,
    SameGeneration { target_gen: u64 },
    FinishEntry,
}

impl ActionHint {
    pub(crate) fn of(action: &crate::queue::Action, _before: &State) -> Self {
        use crate::queue::Action;
        let rows = match action {
            Action::Prepare { .. }
            | Action::BindDispatch { .. }
            | Action::BindDispatchIfPrepared { .. }
            | Action::MarkWriting { .. }
            | Action::Rename { .. }
            | Action::SetRuntimeState { .. }
            | Action::BindOpeningConversation { .. } => RowsTouch::Never,
            Action::AdvanceLifecycle { .. } => RowsTouch::OnLenChange,
            _ => RowsTouch::Always,
        };
        let used = matches!(
            action,
            Action::ConfirmOccurrence { .. } | Action::ConfirmLegacy { .. }
        );
        let runtime = matches!(
            action,
            Action::Rename { .. }
                | Action::SetRuntimeState { .. }
                | Action::AdvanceLifecycle { .. }
                | Action::BindOpeningConversation { .. }
        );
        let coalesce = match action {
            Action::Confirm { .. }
            | Action::ConfirmOccurrence { .. }
            | Action::ConfirmLegacy { .. }
            | Action::Prune { .. }
            | Action::Reconcile { .. }
            | Action::GiveUpUnproved { .. }
            | Action::BumpAttempts { .. }
            | Action::LateRpcResolution { .. }
            | Action::SetRuntimeState { .. } => CoalesceKind::UnlessBarrier,
            Action::AdvanceLifecycle { generation, .. } => CoalesceKind::SameGeneration {
                target_gen: *generation,
            },
            Action::Finish { status: Status::Confirmed, .. } => CoalesceKind::FinishEntry,
            _ => CoalesceKind::Immediate,
        };
        Self {
            rows,
            used,
            runtime,
            coalesce,
        }
    }

    pub(crate) fn dirty(self, before: &State, after: &State) -> DirtyMask {
        let rows = match self.rows {
            RowsTouch::Never => false,
            RowsTouch::OnLenChange => before.rows.len() != after.rows.len(),
            RowsTouch::Always => true,
        };
        let used = self.used || before.used_occurrences.len() != after.used_occurrences.len();
        let runtime = self.runtime
            || before.runtime_state.get("terminal_write_barrier")
                != after.runtime_state.get("terminal_write_barrier");
        DirtyMask {
            rows,
            ops: true,
            used,
            runtime,
        }
    }

    pub(crate) fn urgency(self, before: &State, after: &State) -> Urgency {
        // Chaves de `runtime_state` que representam barreiras de escrita, preservação de vínculo ou
        // fechamento/transição de vida: sempre exigem commit imediato (sem janela de coalescência).
        const CRITICAL_RUNTIME_KEYS: &[&str] = &[
            "terminal_write_barrier",
            "clear_barrier",
            "preserve_binding",
            "terminal_lifecycle",
            "claude_lifecycle_intent",
            "conversation_reset",
            "codex_life",
        ];
        let critical_runtime_changed = CRITICAL_RUNTIME_KEYS
            .iter()
            .any(|key| before.runtime_state.get(*key) != after.runtime_state.get(*key));
        if critical_runtime_changed {
            return Urgency::Immediate;
        }
        match self.coalesce {
            CoalesceKind::Immediate => Urgency::Immediate,
            CoalesceKind::UnlessBarrier | CoalesceKind::FinishEntry => Urgency::Coalesced,
            CoalesceKind::SameGeneration { target_gen } => {
                if target_gen == before.generation && before.name == after.name {
                    Urgency::Coalesced
                } else {
                    Urgency::Immediate
                }
            }
        }
    }
}

impl DirtyMask {
    pub(crate) const EMPTY: Self = Self {
        rows: false,
        ops: false,
        used: false,
        runtime: false,
    };

    pub(crate) fn merge(self, other: Self) -> Self {
        Self {
            rows: self.rows || other.rows,
            ops: self.ops || other.ops,
            used: self.used || other.used,
            runtime: self.runtime || other.runtime,
        }
    }
}
