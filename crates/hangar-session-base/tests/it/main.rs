//! Testes de integração da entrada do terminal, com multiplexador falso e de verdade, e do executor de comandos.
mod terminal_input;
mod terminal_input_process;
mod terminal_input_tmux;
mod update_process;

pub use hangar_core::test_support::{assert_ran_one, exact_name};
