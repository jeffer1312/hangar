//! Navegador Ardia (Beta): detecção, instalação automática (navegador + CLI + skill) e preferência no servidor.
pub mod detect;
pub mod install;
pub mod routes;
pub mod update;

use serde::{Deserialize, Serialize};
use std::{io, path::{Path, PathBuf}};

/// Preferência do Ardia gravada em `~/.hangar/ardia.json`. Arquivo próprio para não quebrar
/// `session-options.json` em versões anteriores do servidor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArdiaConfig {
    #[serde(default)]
    pub enabled: bool,
    /// Manter atualizado o Ardia já instalado; vale também com o Ardia desligado no Beta.
    #[serde(default)]
    pub auto_update: bool,
}

fn config_path(hangar_dir: &Path) -> PathBuf {
    hangar_dir.join("ardia.json")
}

/// Lê a preferência salva; ausente ou ilegível equivale a desligado (falhas reais vão ao log).
pub fn read_config(hangar_dir: &Path) -> ArdiaConfig {
    let path = config_path(hangar_dir);
    let bytes = match crate::runtime::queue::read_replaced(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return ArdiaConfig::default(),
        Err(error) => {
            tracing::warn!(%error, path = %path.display(), "ardia: erro ao ler ardia.json");
            return ArdiaConfig::default();
        }
    };
    serde_json::from_slice(&bytes).unwrap_or_else(|error| {
        tracing::warn!(%error, path = %path.display(), "ardia: ardia.json inválido, usando padrão desligado");
        ArdiaConfig::default()
    })
}

pub fn is_enabled(hangar_dir: &Path) -> bool {
    read_config(hangar_dir).enabled
}

/// Grava a preferência atomicamente em `~/.hangar/ardia.json`. Ligar o Ardia liga junto a atualização automática;
/// gravar "ligado" de novo respeita quem a desligou depois.
pub fn save_enabled(hangar_dir: &Path, enabled: bool) -> io::Result<ArdiaConfig> {
    save_choice(hangar_dir, Some(enabled), None)
}

/// As duas escolhas de um pedido entram numa gravação só: a tarefa de fundo nunca lê uma sem a outra.
pub fn save_choice(hangar_dir: &Path, enabled: Option<bool>, auto_update: Option<bool>) -> io::Result<ArdiaConfig> {
    let current = read_config(hangar_dir);
    let enabled = enabled.unwrap_or(current.enabled);
    let auto_update = auto_update.unwrap_or(current.auto_update || (enabled && !current.enabled));
    save_config(hangar_dir, ArdiaConfig { enabled, auto_update })
}

fn save_config(hangar_dir: &Path, config: ArdiaConfig) -> io::Result<ArdiaConfig> {
    std::fs::create_dir_all(hangar_dir)?;
    let bytes = serde_json::to_vec(&config).map_err(io::Error::other)?;
    crate::runtime::queue::atomic_write(&config_path(hangar_dir), &bytes)?;
    Ok(config)
}

/// Verdadeiro quando o dono ligou o Ardia no Beta e a CLI `ardia` está pronta para os agentes.
pub fn active_for_agents(home: &Path, hangar_dir: &Path) -> bool {
    is_enabled(hangar_dir) && detect::find_cli(home, std::env::var_os("PATH").as_deref()).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_defaults_to_disabled_and_persists_atomically() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!is_enabled(dir.path()));
        let saved = save_enabled(dir.path(), true).unwrap();
        assert!(saved.enabled);
        assert!(is_enabled(dir.path()));
        let saved = save_enabled(dir.path(), false).unwrap();
        assert!(!saved.enabled);
        assert!(!is_enabled(dir.path()));
    }

    #[test]
    fn turning_ardia_on_turns_updates_on_and_a_later_choice_stays() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!read_config(dir.path()).auto_update);
        save_enabled(dir.path(), true).unwrap();
        assert_eq!(read_config(dir.path()), ArdiaConfig { enabled: true, auto_update: true });
        save_choice(dir.path(), None, Some(false)).unwrap();
        save_enabled(dir.path(), true).unwrap();
        assert_eq!(read_config(dir.path()), ArdiaConfig { enabled: true, auto_update: false });
        save_choice(dir.path(), None, Some(true)).unwrap();
        save_enabled(dir.path(), false).unwrap();
        assert_eq!(read_config(dir.path()), ArdiaConfig { enabled: false, auto_update: true });
    }

    #[test]
    fn turning_ardia_on_with_updates_off_keeps_them_off() {
        let dir = tempfile::tempdir().unwrap();
        let saved = save_choice(dir.path(), Some(true), Some(false)).unwrap();
        assert_eq!(saved, ArdiaConfig { enabled: true, auto_update: false });
        assert_eq!(read_config(dir.path()), saved);
    }
}
