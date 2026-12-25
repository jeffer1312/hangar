//! Configuração compartilhada: pacote portável e aplicação com backup no destino.
pub mod after;
pub mod apply;
pub mod apply_http;
pub mod apply_run;
pub use hangar_config_bundle::{bundle, files};
pub use hangar_session_base::cli_probe;
pub use hangar_session_base::command_capture as command;
pub mod describe;
pub mod export;
pub mod http;
pub mod jev;
pub mod jev_startup;
pub mod legacy;
pub mod metadata;
pub use hangar_core::path_markers as paths;
pub mod plugin_publish;
pub mod preferences;
#[cfg(test)]
mod review_tests;
pub mod runtime;
mod runtime_defaults;
pub mod runtime_error;
pub mod runtime_http;
pub(crate) mod state;
pub mod runtime_values;
pub mod value_equality;
