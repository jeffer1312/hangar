//! Modelo e persistência dos grupos, com os formatos de sidecar, registro e contrato existentes.
//! As operações preservam a interoperabilidade entre máquinas. A coordenação e a trava das
//! escritas pertencem ao chamador; o servidor conserva autenticação, rede e ciclo de vida.
#![forbid(unsafe_code)]

mod model;
mod store;

pub use model::{Fed, GroupRecord, GroupTag, Member, OutsideRef, PROTOCOL, Sidecar, is_remote, legacy_gid};
pub use store::{
    IdentityChanged, OUTBOX_STEM, PairDir, StoreError, file_stem, replace_atomic, replace_durable,
};
