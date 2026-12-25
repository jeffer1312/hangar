//! Runtime exclusivo do Claude terminal/sem terminal, do Codex sem terminal e do Codex com terminal adotado.
pub mod protocol;
pub mod cano;
pub mod cano_reconnect;
pub mod websocket;
pub mod codex_terminal;
pub mod codex_sidecar;
pub mod claude_sidecar;
pub mod native_message;
pub mod codex_launch;
pub mod codex_pool;
pub mod claude_launch;
pub(crate) mod launch_cwd;
pub mod codex_pane;
pub mod codex_plugins;
pub mod codex_relaunch;
pub mod antigravity;
pub mod antigravity_launch;
pub mod antigravity_sidecar;
pub mod opencode;
pub mod opencode_launch;
pub mod opencode_link;
pub mod opencode_sidecar;
pub mod bench_isolation;
pub mod queue {
    use std::{collections::HashMap, io, path::Path, sync::{Arc, LazyLock, Mutex, Once, Weak}};

    pub use hangar_core::fs::{QueueRefusal, read_replaced, read_replaced_to_string};
    pub(crate) use hangar_core::{fs::{atomic_write, replace}, queue_row::row_waits};
    pub(super) use hangar_core::fs::invalid;
    #[cfg(test)]
    pub(crate) use hangar_core::fs::atomic_write_inspected;
    pub use hangar_runtime_queue::{
        Action, CODEX_LIFE, CommitLatencyBuckets, Lease, Operation, QueueActor, State, Status,
        Store, WalDiagnostics, WalStats, acquire_lease, acquire_lease_within, discard,
        has_pending_rows, list_runtime_states, load_state, load_state_sqlite, oldest_waiting,
        refusal, state_exists,
        state_generation, state_revision, try_state_exists, waiting_ids, waiting_in, wal_db_path,
        wal_diagnostics, wal_stats,
    };
    pub(crate) use hangar_runtime_queue::{CAP, legacy_rows, projection_path, queue_text_ok};
    pub(super) use hangar_runtime_queue::{BATCH_SIZE_MESSAGE, BATCH_TOO_LARGE, BatchValidator, queue_problem};

    static INPUTS: LazyLock<Mutex<HashMap<String, Weak<InputReceipt>>>> = LazyLock::new(Default::default);

    /// O ator segura o recibo se o cliente sair antes da gravação. Só o id aleatório liga a entrada ao pedido.
    pub(crate) struct InputReceipt {
        id: String,
        once: Once,
        notify: Box<dyn Fn() + Send + Sync>,
    }

    impl InputReceipt {
        pub(crate) fn register(id: &str, notify: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
            let receipt = Arc::new(Self { id: id.into(), once: Once::new(), notify: Box::new(notify) });
            INPUTS.lock().unwrap().insert(id.into(), Arc::downgrade(&receipt));
            receipt
        }

        pub(crate) fn get(id: &str) -> Option<Arc<Self>> {
            INPUTS.lock().unwrap().get(id).and_then(Weak::upgrade)
        }

        pub(crate) fn accepted(&self) -> bool { self.once.is_completed() }

        fn appended(id: &str) {
            if let Some(receipt) = Self::get(id) { receipt.once.call_once(&receipt.notify); }
        }
    }

    impl Drop for InputReceipt {
        fn drop(&mut self) {
            let mut inputs = INPUTS.lock().unwrap();
            if inputs.get(&self.id).is_some_and(|entry| std::ptr::eq(entry.as_ptr(), self)) {
                inputs.remove(&self.id);
            }
        }
    }

    pub(crate) fn open_observed_store(path: &Path, projection: &Path, initial: State) -> io::Result<Store> {
        Ok(Store::open(path, projection, initial)?.with_delivery_observer(
            hangar_runtime_queue::DeliveryObserver {
                tracks: crate::telemetry_hooks::speed_knows,
                appended: InputReceipt::appended,
                dispatch: crate::telemetry_hooks::terminal::dispatch,
                delivered: crate::telemetry_hooks::speed_delivered,
            },
        ))
    }
}
pub mod receipt {
    pub use hangar_runtime_queue::{DispatchCursor, Occurrence, ReceiptIndex, ReceiptProof};
}
pub mod claude {
    pub use hangar_claude_engine::ClaudeEngine;
}
pub mod codex;
pub mod actor;
pub mod gateway;
pub mod ingress;
pub mod terminal;
pub mod other_terminal;
pub use hangar_core::terminal_status;
pub mod forget_queue;
pub mod local_policy;
pub mod moved_transcript;
mod pane_runtime;
pub mod pool_records;
pub mod process;
pub mod claude_relaunch;
pub mod claude_terminal;
pub mod claude_reopen;
pub mod lifecycle;
pub mod close_name;

pub(crate) use hangar_claude_engine::live_buffer::{LiveBuffer, ended_payload, live_tool_text};
