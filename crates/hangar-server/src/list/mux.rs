//! Composição da lista com o leitor de panes do multiplexador.
pub use hangar_pane_list::{LIST_PANES_FORMAT, Mux, MuxUnavailable, Pane, parse_list_panes, verified_direct};
pub(crate) use hangar_core::terminal_process::mux_absence as is_absence;
#[cfg(test)]
pub(crate) use hangar_pane_list::verify_for_test;
