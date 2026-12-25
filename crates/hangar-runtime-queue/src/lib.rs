//! Estado durável, lotes e recibos do runtime.
#![deny(unsafe_code)]

mod queue;
mod receipt;
mod wal;

pub use hangar_codex::proto::RequestId;
pub use hangar_core::{clock::ClockSample, net::MAX_FRAME};
pub use queue::{
    Action, BATCH_SIZE_MESSAGE, BATCH_TOO_LARGE, BatchValidator, CAP, CODEX_LIFE, DeliveryObserver,
    Lease, Operation, QueueActor, State, Status, Store, acquire_lease, acquire_lease_within,
    discard, has_pending_rows, legacy_rows, list_runtime_states, load_state, load_state_sqlite,
    oldest_waiting, projection_path, queue_text_ok, refusal, state_exists, state_generation,
    state_revision, try_state_exists, waiting_ids, waiting_in,
};
pub use receipt::{DispatchCursor, Occurrence, ReceiptIndex, ReceiptProof, image_receipt, opencode_message_id};
pub use wal::{CommitLatencyBuckets, WalDiagnostics, WalStats, wal_db_path, wal_diagnostics, wal_stats};

pub fn queue_problem(state: &mut hangar_api::state::StateEvent, detail: Option<String>) -> bool {
    if state.problema.as_deref().is_some_and(|code| code != BATCH_TOO_LARGE) { return false; }
    let code = detail.as_ref().map(|_| BATCH_TOO_LARGE.to_owned());
    if state.problema == code && state.problema_detalhe == detail { return false; }
    state.problema = code;
    state.problema_detalhe = detail;
    true
}

/// Fila com entrada não entregue (`_has_undelivered_queue`): sem ela o drain não tem o que fazer.
pub fn undelivered(claude: &std::path::Path, name: &str) -> bool {
    std::fs::read(hangar_transcript::location::queue_path(claude, name)).is_ok_and(|raw| raw.split(|b| *b == b'\n')
        .filter_map(|line| serde_json::from_slice::<serde_json::Value>(line).ok())
        .any(|e| e.get("delivered") == Some(&serde_json::Value::Bool(false))))
}
