//! A trava que o preparo da conta e a integração do Codex dividem: uma escrita por vez na pasta da conta.
use hangar_codex_instructions::Error;
use std::{fs, io, path::Path};

/// Cria a pasta só para o dono; a que já existe fica como está.
pub fn restricted_directory(path: &Path) -> Result<(), Error> {
    if let Some(parent) = path.parent() { fs::create_dir_all(parent)?; }
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists && path.is_dir() => Ok(()),
        Err(error) => Err(error.into()),
    }
}

pub struct ExclusiveGuard {
    file: fs::File,
}
impl Drop for ExclusiveGuard {
    fn drop(&mut self) {
        // Fechar só o descritor mantém a trava quando um filho herdou a referência.
        if let Err(error) = self.file.unlock() {
            tracing::warn!(
                target: "hangar_server::codex_setup::files",
                code = "codex_integration_unlock_failed",
                io_kind = ?error.kind(),
                "não foi possível liberar a trava da integração; o descritor será fechado"
            );
        }
    }
}
pub async fn exclusive(path: &Path) -> Result<ExclusiveGuard, Error> {
    restricted_directory(
        path.parent()
            .ok_or_else(|| Error::Invalid("lock sem diretório".into()))?,
    )?;
    Ok(ExclusiveGuard {
        file: hangar_core::fs::lock_exclusive(path).await?,
    })
}
