//! Intenção de reinício e classificação da saída anterior do servidor.
#![forbid(unsafe_code)]

mod intent;

pub use intent::{
    ExitRecord, FILE, Intent, Journal, Marked, RestartIntent, UpdateRun, VALID_FOR, classify,
    previous_exit, take, update_run,
};
