//! Navegador Ardia (Beta): detecção, instalação automática (navegador + CLI + skill) e preferência no servidor.
pub mod detect;
pub mod install;
pub mod routes;
pub mod update;

use std::path::Path;

pub use hangar_harness_setup::ardia::{ArdiaConfig, is_enabled, read_config, save_choice, save_enabled, sync_agent_skills};

/// Verdadeiro quando o dono ligou o Ardia no Beta e a CLI `ardia` está pronta para os agentes.
pub fn active_for_agents(home: &Path, hangar_dir: &Path) -> bool {
    is_enabled(hangar_dir) && detect::find_cli(home, std::env::var_os("PATH").as_deref()).is_some()
}
