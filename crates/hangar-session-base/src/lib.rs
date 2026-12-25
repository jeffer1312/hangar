//! O que a lista, as contas e o runtime usam em comum sobre uma sessão: processos e panes, descoberta, sidecars, o
//! registro da abertura, o cano e a tela do terminal. Nada aqui conhece o estado do servidor.
//!
//! Os módulos têm o nome que tinham no `hangar-server`, que os reexporta no mesmo caminho.
pub mod cli_probe;
pub mod command_capture;
pub mod list;
pub mod loops;
pub mod machine_peers;
pub mod model_picker;
pub mod permission_control;
pub mod plugin_token;
pub mod problem_gate;
pub mod runtime;
pub mod session_open;
pub mod session_write;
pub mod speech;
pub mod state;
pub mod terminal_control;
pub mod terminal_facts;
pub mod terminal_input;
pub mod update;
