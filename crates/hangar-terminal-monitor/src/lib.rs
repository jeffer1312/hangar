//! Monitor, transições e prévia de sessões Claude com terminal.
#![forbid(unsafe_code)]

mod monitor;

pub mod ask;
pub mod edges;
pub mod facts;
pub mod permission;
pub mod preview;

pub use monitor::{
    CaptureFailed, Exit, FileFacts, Frame, HOOK_GRACE, LoopInfo, Monitor, OBSERVATION_FAILED,
    PERMISSION_FAILED, POLL, RoundFacts, Sources, wall_now,
};
