//! A identidade das interações no caminho que o código já usava; o HTTP delas fica no servidor.
pub(crate) use hangar_claude_engine::protocol::{mark_unidentified, runtime_error};
pub(crate) use hangar_interactions::{
    ExpectedInteraction, InteractionBinding, InteractionError, InteractionKind, InteractionStore, InteractionTarget, native_target,
};
