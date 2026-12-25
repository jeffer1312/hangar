//! Escolha do Ardia nesta máquina e a skill dele no Antigravity: o que o preparo dos agentes também usa.
use serde::{Deserialize, Serialize};
use std::{fs, io, path::{Path, PathBuf}};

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
    let bytes = match hangar_core::fs::read_replaced(&path) {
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
    hangar_core::fs::atomic_write(&config_path(hangar_dir), &bytes)?;
    Ok(config)
}

/// Garante que o Antigravity também enxergue a skill `ardia` instalada pelo CLI do Ardia em `~/.claude/skills/ardia`,
/// sem jamais sobrescrever uma pasta real criada pela pessoa.
pub fn sync_agent_skills(home: &Path) {
    let source = home.join(".claude/skills/ardia");
    if !source.join("SKILL.md").is_file() {
        return;
    }
    let agy = hangar_antigravity::Account::default();
    let agy_root = agy.data_dir(home);
    if !agy_root.is_dir() {
        return;
    }
    let target = agy_root.join("skills/ardia");
    match fs::symlink_metadata(&target) {
        Ok(meta) if meta.file_type().is_symlink() => {
            if fs::read_link(&target).is_ok_and(|link| link == source) {
                return;
            }
            // Só refaz link quebrado; link da pessoa para outra pasta fica intacto.
            if target.try_exists().unwrap_or(true) {
                return;
            }
            #[cfg(windows)]
            let removed = if meta.is_dir() { fs::remove_dir(&target) } else { fs::remove_file(&target) };
            #[cfg(not(windows))]
            let removed = fs::remove_file(&target);
            if let Err(error) = removed {
                tracing::warn!(%error, path = %target.display(), "ardia: não consegui remover link quebrado da skill");
                return;
            }
        }
        Ok(_) => return,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            tracing::warn!(%error, path = %target.display(), "ardia: erro ao inspecionar pasta de skill do Antigravity");
            return;
        }
    }
    if let Some(parent) = target.parent() {
        if let Err(error) = fs::create_dir_all(parent) {
            tracing::warn!(%error, path = %parent.display(), "ardia: não consegui criar pasta de skills do Antigravity");
            return;
        }
    }
    #[cfg(unix)]
    if let Err(error) = std::os::unix::fs::symlink(&source, &target) {
        tracing::warn!(%error, "ardia: não consegui ligar a skill para o Antigravity");
    }
    #[cfg(windows)]
    if let Err(error) = std::os::windows::fs::symlink_dir(&source, &target) {
        tracing::warn!(%error, "ardia: não consegui ligar a skill para o Antigravity");
    }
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

    #[test]
    fn sync_agent_skills_links_to_antigravity_without_overwriting_user_folder() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        fs::create_dir_all(home.join(".claude/skills/ardia")).unwrap();
        fs::write(home.join(".claude/skills/ardia/SKILL.md"), "# Ardia\n").unwrap();
        fs::create_dir_all(home.join(".gemini/antigravity-cli")).unwrap();

        sync_agent_skills(home);
        let agy_skill = home.join(".gemini/antigravity-cli/skills/ardia");
        // No Windows sem Developer Mode, `symlink_dir` falha com permissão e o código só loga.
        #[cfg(windows)]
        if !agy_skill.exists() {
            return;
        }
        assert!(agy_skill.join("SKILL.md").is_file());

        // Se a pessoa tiver uma pasta própria, nunca sobrescreve.
        #[cfg(windows)]
        fs::remove_dir(&agy_skill).unwrap();
        #[cfg(not(windows))]
        fs::remove_file(&agy_skill).unwrap();
        fs::create_dir_all(&agy_skill).unwrap();
        fs::write(agy_skill.join("SKILL.md"), "# Minha skill\n").unwrap();
        sync_agent_skills(home);
        assert_eq!(fs::read_to_string(agy_skill.join("SKILL.md")).unwrap(), "# Minha skill\n");
    }
}
