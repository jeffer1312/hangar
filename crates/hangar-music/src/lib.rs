//! Player do que está tocando no PC do servidor, pelo controle de mídia do sistema (MPRIS no Linux,
//! SMTC no Windows), sem login nem integração por app. O servidor só liga o router e guarda o serviço.

use std::sync::{Mutex, MutexGuard, PoisonError};

mod active;
mod clock;
pub mod config;
pub mod feed;
pub mod http;
mod model;
pub mod service;
pub mod system;

pub use clock::{Clock, SystemClock};
pub use model::*;

/// Trava que segue depois de um pânico com ela segura: o estado guardado continua coerente entre escritas.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
