//! Prints de antes e depois de uma tela: a diferença de pixels, o registro dos pares por sessão e o fluxo de captura.
#![deny(unsafe_code)]

pub mod capture;
pub mod diff;
pub mod html_diff;
pub mod page;
pub mod store;

pub use capture::{Browser, Origin, Visual};
pub use diff::{Comparison, Options, Rect, compare};
pub use html_diff::{HtmlCounts, HtmlDiff};
pub use store::{Pair, Store};
