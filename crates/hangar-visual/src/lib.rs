//! Prints de antes e depois de uma tela: a diferença de pixels e o registro dos pares por sessão.
#![deny(unsafe_code)]

pub mod diff;
pub mod store;

pub use diff::{Comparison, Options, Rect, compare};
pub use store::{Pair, Store};
