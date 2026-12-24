//! A versão 2 do OpenCode converte o banco da 1 no mesmo lugar, e o serviço dela pode subir (lista de modelos) antes de
//! a pessoa abrir uma conversa: a cópia sai antes de instalar.
use crate::accounts::{claude_config::copy_tree, environment::AccountEnvironment};
use std::path::PathBuf;

pub struct Backup { path: PathBuf, fresh: bool }

impl Backup {
    pub fn message(&self) -> String {
        let path = self.path.display();
        if self.fresh { format!("dados do OpenCode copiados para {path}") } else { format!("já havia uma cópia dos dados do OpenCode em {path}; não copiei de novo") }
    }

    /// Sem a versão 2 instalada, a pessoa segue na 1: a próxima tentativa copia de novo, com o que ela fez até lá.
    pub fn discard(self) {
        if !self.fresh { return; }
        if let Err(error) = std::fs::remove_dir_all(&self.path) {
            tracing::warn!(code = "opencode_backup_not_discarded", %error, "a cópia de uma instalação que falhou ficou no disco");
        }
    }
}

/// A cópia dos dados que já existem; `None` sem dado nenhum.
pub fn back_up(env: &AccountEnvironment) -> Result<Option<Backup>, String> {
    let root = env.base.get("XDG_DATA_HOME").map(PathBuf::from).filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| env.home.join(".local/share"));
    let data = root.join("opencode");
    if !data.is_dir() { return Ok(None); }
    let copy = root.join("opencode-hangar-backup");
    // A segunda instalação encontraria o banco já convertido.
    if copy.exists() { return Ok(Some(Backup { path: copy, fresh: false })); }
    let failed = |error: String| format!("não instalei: a cópia dos dados do OpenCode ({}) falhou: {error}", data.display());
    let partial = root.join("opencode-hangar-backup.partial");
    if partial.exists() { std::fs::remove_dir_all(&partial).map_err(|error| failed(error.to_string()))?; }
    copy_tree(&data, &partial).map_err(|error| failed(error.to_string()))?;
    std::fs::rename(&partial, &copy).map_err(|error| failed(error.to_string()))?;
    Ok(Some(Backup { path: copy, fresh: true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_discarded_copy_is_made_again_with_the_newer_data() {
        let home = tempfile::tempdir().unwrap();
        let env = AccountEnvironment::from_pairs([("HOME", home.path().display().to_string())]);
        let file = home.path().join(".local/share/opencode/a.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "um").unwrap();
        back_up(&env).unwrap().unwrap().discard();
        std::fs::write(&file, "dois").unwrap();
        let backup = back_up(&env).unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(backup.path.join("a.json")).unwrap(), "dois");
        // A que já estava lá não é desta tentativa: descartar não a apaga.
        back_up(&env).unwrap().unwrap().discard();
        assert!(backup.path.join("a.json").is_file());
    }

    #[test]
    fn the_first_copy_stays_and_a_partial_one_is_redone() {
        let home = tempfile::tempdir().unwrap();
        let env = AccountEnvironment::from_pairs([("HOME", home.path().display().to_string())]);
        assert!(back_up(&env).unwrap().is_none());
        let root = home.path().join(".local/share");
        std::fs::create_dir_all(root.join("opencode/storage")).unwrap();
        std::fs::write(root.join("opencode/storage/a.json"), "um").unwrap();
        std::fs::create_dir_all(root.join("opencode-hangar-backup.partial/lixo")).unwrap();
        let copy = back_up(&env).unwrap().unwrap().path;
        assert_eq!(std::fs::read_to_string(copy.join("storage/a.json")).unwrap(), "um");
        assert!(!copy.join("lixo").exists());
        std::fs::write(root.join("opencode/storage/a.json"), "convertido").unwrap();
        assert!(!back_up(&env).unwrap().unwrap().fresh);
        assert_eq!(std::fs::read_to_string(copy.join("storage/a.json")).unwrap(), "um");
    }

    #[test]
    fn the_data_folder_follows_xdg() {
        let home = tempfile::tempdir().unwrap();
        let data = home.path().join("dados");
        std::fs::create_dir_all(data.join("opencode")).unwrap();
        let env = AccountEnvironment::from_pairs([("HOME", home.path().display().to_string()), ("XDG_DATA_HOME", data.display().to_string())]);
        assert_eq!(back_up(&env).unwrap().unwrap().path, data.join("opencode-hangar-backup"));
    }
}
