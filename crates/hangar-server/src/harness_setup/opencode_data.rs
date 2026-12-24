//! A versão 2 do OpenCode converte o banco da 1 no mesmo lugar, e o serviço dela pode subir (lista de modelos) antes de
//! a pessoa abrir uma conversa: a cópia sai antes de instalar.
use crate::accounts::{claude_config::copy_tree, environment::AccountEnvironment};
use std::path::PathBuf;

/// A cópia dos dados que já existem, feita agora ou numa instalação anterior; `None` sem dado nenhum.
pub fn back_up(env: &AccountEnvironment) -> Result<Option<PathBuf>, String> {
    let root = env.base.get("XDG_DATA_HOME").map(PathBuf::from).filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| env.home.join(".local/share"));
    let data = root.join("opencode");
    if !data.is_dir() { return Ok(None); }
    let copy = root.join("opencode-hangar-backup");
    // A segunda instalação encontraria o banco já convertido.
    if copy.exists() { return Ok(Some(copy)); }
    let failed = |error: String| format!("não instalei: a cópia dos dados do OpenCode ({}) falhou: {error}", data.display());
    let partial = root.join("opencode-hangar-backup.partial");
    if partial.exists() { std::fs::remove_dir_all(&partial).map_err(|error| failed(error.to_string()))?; }
    copy_tree(&data, &partial).map_err(|error| failed(error.to_string()))?;
    std::fs::rename(&partial, &copy).map_err(|error| failed(error.to_string()))?;
    Ok(Some(copy))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_copy_stays_and_a_partial_one_is_redone() {
        let home = tempfile::tempdir().unwrap();
        let env = AccountEnvironment::from_pairs([("HOME", home.path().display().to_string())]);
        assert_eq!(back_up(&env).unwrap(), None);
        let root = home.path().join(".local/share");
        std::fs::create_dir_all(root.join("opencode/storage")).unwrap();
        std::fs::write(root.join("opencode/storage/a.json"), "um").unwrap();
        std::fs::create_dir_all(root.join("opencode-hangar-backup.partial/lixo")).unwrap();
        let copy = back_up(&env).unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(copy.join("storage/a.json")).unwrap(), "um");
        assert!(!copy.join("lixo").exists());
        std::fs::write(root.join("opencode/storage/a.json"), "convertido").unwrap();
        assert_eq!(back_up(&env).unwrap(), Some(copy.clone()));
        assert_eq!(std::fs::read_to_string(copy.join("storage/a.json")).unwrap(), "um");
    }

    #[test]
    fn the_data_folder_follows_xdg() {
        let home = tempfile::tempdir().unwrap();
        let data = home.path().join("dados");
        std::fs::create_dir_all(data.join("opencode")).unwrap();
        let env = AccountEnvironment::from_pairs([("HOME", home.path().display().to_string()), ("XDG_DATA_HOME", data.display().to_string())]);
        assert_eq!(back_up(&env).unwrap(), Some(data.join("opencode-hangar-backup")));
    }
}
