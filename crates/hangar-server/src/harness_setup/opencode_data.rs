//! A versão 2 do OpenCode converte o banco da 1 no mesmo lugar, e o serviço dela pode subir (lista de modelos) antes de
//! a pessoa abrir uma conversa: a cópia sai antes de instalar.
use crate::accounts::{claude_config::copy_tree, environment::AccountEnvironment};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// A pasta com a cópia dos dados de agora; `None` sem dado nenhum. Cópia anterior nunca é apagada nem sobrescrita: pode
/// ser a única de antes da conversão.
pub fn back_up(env: &AccountEnvironment) -> Result<Option<PathBuf>, String> {
    let root = env.base.get("XDG_DATA_HOME").map(PathBuf::from).filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| env.home.join(".local/share"));
    let data = root.join("opencode");
    if !data.is_dir() { return Ok(None); }
    let now = database(&data);
    let mut number = 1;
    let copy = loop {
        let slot = root.join(format!("opencode-hangar-backup-{number}"));
        if !slot.exists() { break slot; }
        if now[0].is_some() && database(&slot) == now { return Ok(Some(slot)); }
        number += 1;
    };
    let failed = |error: String| format!("não instalei: a cópia dos dados do OpenCode ({}) falhou: {error}", data.display());
    let partial = root.join("opencode-hangar-backup.partial");
    if partial.exists() { std::fs::remove_dir_all(&partial).map_err(|error| failed(error.to_string()))?; }
    copy_tree(&data, &partial).map_err(|error| failed(error.to_string()))?;
    std::fs::rename(&partial, &copy).map_err(|error| failed(error.to_string()))?;
    Ok(Some(copy))
}

/// Tamanho e data do banco e do diário dele: mudam quando alguém usa o OpenCode, e a cópia os preserva.
fn database(dir: &Path) -> [Option<(u64, SystemTime)>; 2] {
    ["opencode.db", "opencode.db-wal"].map(|name| {
        let meta = std::fs::metadata(dir.join(name)).ok()?;
        Some((meta.len(), meta.modified().ok()?))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(home: &Path, extra: &[(&str, String)]) -> AccountEnvironment {
        AccountEnvironment::from_pairs([("HOME", home.display().to_string())].into_iter().chain(extra.iter().cloned()))
    }

    #[test]
    fn data_used_since_the_last_copy_gets_another_one_beside_it() {
        let home = tempfile::tempdir().unwrap();
        let env = env(home.path(), &[]);
        assert_eq!(back_up(&env).unwrap(), None);
        let root = home.path().join(".local/share");
        std::fs::create_dir_all(root.join("opencode/storage")).unwrap();
        std::fs::write(root.join("opencode/storage/a.json"), "um").unwrap();
        std::fs::write(root.join("opencode/opencode.db"), "v1").unwrap();
        // Uma cópia interrompida não vale como cópia.
        std::fs::create_dir_all(root.join("opencode-hangar-backup.partial/lixo")).unwrap();
        let first = back_up(&env).unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(first.join("storage/a.json")).unwrap(), "um");
        assert!(!first.join("lixo").exists());
        assert_eq!(back_up(&env).unwrap(), Some(first.clone()), "nada mudou");
        std::fs::write(root.join("opencode/opencode.db"), "v1 com mais conversas").unwrap();
        let second = back_up(&env).unwrap().unwrap();
        assert_ne!(first, second);
        assert_eq!(std::fs::read_to_string(first.join("opencode.db")).unwrap(), "v1");
        assert_eq!(std::fs::read_to_string(second.join("opencode.db")).unwrap(), "v1 com mais conversas");
    }

    #[test]
    fn the_data_folder_follows_xdg() {
        let home = tempfile::tempdir().unwrap();
        let data = home.path().join("dados");
        std::fs::create_dir_all(data.join("opencode")).unwrap();
        let copy = back_up(&env(home.path(), &[("XDG_DATA_HOME", data.display().to_string())])).unwrap().unwrap();
        assert_eq!(copy.parent(), Some(data.as_path()));
    }
}
