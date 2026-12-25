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
pub use portable::{
    DEFAULT_HISTORY_BUDGET, DossierHeader, MAX_HISTORY_BYTES, claude_has_context, claude_history,
    dossier_text, portable_context, portable_dossier, portable_dossier_snapshot, portable_snapshot,
    render_inline_dossier, render_machine_move_note,
};
pub use hangar_core::handoff::strip_inline_dossier;
pub use sources::{SourceProvider, compose_snapshot, normalize_source};
pub use store::{
    ConversationSource, ImportBoundary, IncompleteScan, MACHINE_MOVE_LIFE, Store, TransferPhase,
    TransferRecord, canonical_id, digest, map_permission, prepare_origin, read_index, verify_source,
};
