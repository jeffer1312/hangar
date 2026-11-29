//! Histórico comum, seleção portável e registro durável da transferência entre agentes.
#![forbid(unsafe_code)]

mod conversion;
mod error;
mod portable;
mod sources;
mod store;

pub use conversion::{
    ImportedContext, MAX_REQUEST_BYTES, convert_bytes, convert_snapshot, reconstruct_chain,
    serialized_batches,
};
pub use error::TransferError;
pub use store::{
    ConversationSource, ImportBoundary, IncompleteScan, Store, TransferPhase, TransferRecord,
    canonical_id, digest, map_permission, prepare_origin, verify_source,
};

pub use sources::{SourceProvider, compose_snapshot, normalize_source};

pub use portable::{DEFAULT_HISTORY_BUDGET, MAX_HISTORY_BYTES, claude_history, portable_context, portable_snapshot};
