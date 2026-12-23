//! Configuração, persistência e decisão de troca automática de conta e harness ao atingir limite.
#![forbid(unsafe_code)]

mod config;
mod decide;
mod order;
mod store;

pub use config::{DEFAULT_ORDER, Harness, LimitSwitchConfig, LimitSwitchError, validate};
pub use decide::{Candidate, Decision, decide};
pub use order::{AccountOrder, AccountOrderError, AccountOrderStore};
pub use store::Store;
