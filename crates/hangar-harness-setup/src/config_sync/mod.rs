//! Configuração compartilhada: pacote portável e aplicação com backup no destino.
pub mod after;
pub mod apply;
mod apply_entries;
pub mod apply_run;
pub use hangar_config_bundle::{bundle, files, login_site, rules, source};
pub use hangar_session_base::cli_probe;
pub use hangar_session_base::command_capture as command;
pub mod describe;
pub mod entries;
#[cfg(test)]
mod entries_tests;
pub mod export;
pub mod jev;
pub mod jev_startup;
pub mod legacy;
pub mod metadata;
pub use hangar_core::path_markers as paths;
pub mod plugin_publish;
pub mod portable;
pub mod preferences;
#[cfg(test)]
mod review_tests;
pub mod runtime;
mod runtime_defaults;
pub mod runtime_error;
pub mod runtime_values;
pub mod value_equality;
