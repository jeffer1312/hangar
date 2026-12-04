//! A pasta em que o processo da sessão sem terminal sobe.
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::protocol::RuntimeError;

/// A pasta gravada no sidecar. Apagada, a de onde a worktree da sessão saiu: o `--resume` acha a
/// conversa em qualquer pasta e continua gravando no mesmo arquivo. Sem as duas a recusa é `launch_*`
/// (definitiva): tentar de novo não traz a pasta de volta. Bloqueante.
pub(crate) fn resolve(meta: &Value) -> Result<PathBuf, RuntimeError> {
    let cwd = meta["cwd"].as_str().filter(|cwd| !cwd.is_empty())
        .ok_or_else(|| RuntimeError::new("launch_cwd", "o arquivo da sessão não diz a pasta dela"))?;
    match std::fs::metadata(cwd) {
        Ok(found) if found.is_dir() => return Ok(cwd.into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Ok(_) => return Err(RuntimeError::new("launch_cwd_unreadable", &format!("o caminho da sessão não é uma pasta: {cwd}"))),
        Err(error) => return Err(RuntimeError::new("launch_cwd_unreadable",
            &format!("a pasta da sessão não pôde ser aberta ({:?}): {cwd}", error.kind()))),
    }
    let origin = meta["worktree_origin"].as_str().filter(|origin| !origin.is_empty());
    let Some(origin) = origin.filter(|origin| Path::new(origin).is_dir()) else {
        let detail = match origin {
            Some(origin) => format!("a pasta da sessão foi apagada: {cwd}; a de origem também não existe: {origin}"),
            None => format!("a pasta da sessão foi apagada: {cwd}"),
        };
        return Err(RuntimeError::new("launch_cwd_missing", &detail));
    };
    tracing::warn!(session = meta["name"].as_str().unwrap_or_default(), code = "launch_cwd_moved", gone = cwd, origin,
        "a worktree da sessão foi apagada; o processo sobe na pasta de onde ela saiu");
    Ok(origin.into())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::resolve;

    #[test]
    fn an_existing_folder_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let origin = tempfile::tempdir().unwrap();
        let meta = json!({"cwd": dir.path(), "worktree_origin": origin.path()});
        assert_eq!(resolve(&meta).unwrap(), dir.path());
    }

    #[test]
    fn a_deleted_worktree_goes_back_to_where_it_came_from() {
        let origin = tempfile::tempdir().unwrap();
        let meta = json!({"cwd": origin.path().join("apagada"), "worktree_origin": origin.path()});
        assert_eq!(resolve(&meta).unwrap(), origin.path());
    }

    #[test]
    fn a_deleted_folder_without_origin_is_a_final_refusal() {
        let dir = tempfile::tempdir().unwrap();
        let gone = dir.path().join("apagada");
        for meta in [json!({"cwd": gone}), json!({"cwd": gone, "worktree_origin": dir.path().join("tambem-apagada")})] {
            let error = resolve(&meta).unwrap_err();
            assert_eq!(error.code, "launch_cwd_missing");
            assert!(error.message.contains(gone.to_str().unwrap()), "{}", error.message);
            assert!(crate::runtime::claude_launch::permanent(&error.code), "a religação não fica tentando");
        }
    }
}
