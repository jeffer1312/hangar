//! Persistência dos grupos e contratos, compartilhada com os consumidores do servidor.
pub use hangar_group_store::{IdentityChanged, PairDir, StoreError, file_stem};

pub(crate) use hangar_group_store::{OUTBOX_STEM, replace_atomic, replace_durable};
