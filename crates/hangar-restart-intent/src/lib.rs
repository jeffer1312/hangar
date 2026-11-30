//! Intenção de reinício e classificação da saída anterior do servidor.
#![forbid(unsafe_code)]

mod intent;

pub use intent::{
    ExitRecord, FILE, Journal, Marked, RestartIntent, UpdateRun, journal_cause, previous_exit, update_run,
};
