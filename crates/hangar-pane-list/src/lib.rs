//! Leitura dos panes do multiplexador e conferência do transporte direto do psmux.
#![forbid(unsafe_code)]

mod mux;

pub use mux::{LIST_PANES_FORMAT, Mux, MuxUnavailable, Pane, ReadProblem, parse_list_panes, verified_direct};
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use mux::verify_for_test;
