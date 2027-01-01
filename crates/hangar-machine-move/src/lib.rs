//! Leva uma sessão aberta para outra máquina do dono: pacote do git, conversa, registro, fases e a condução
//! dos dois lados sobre traits que o servidor implementa.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use hangar_session_open_policy::OpenError;

pub mod archive;
pub mod extra;
pub mod git;
pub mod git_copy;
pub mod guard;
pub mod incoming;
pub mod intake;
pub mod manifest;
pub mod mode;
pub mod outgoing;
pub mod record;

/// Nomes dentro do `tar` do pacote, os mesmos nas duas pontas.
pub const PACKAGE_MANIFEST: &str = "manifest.json";
pub const PACKAGE_BUNDLE: &str = "repo.bundle";
/// Pasta da conversa no pacote; dentro dela, os nomes do `portable::collect`.
pub const PACKAGE_CONVERSATION: &str = "conversation";

/// Registro concluído ou desfeito, dos dois lados, fica este tempo para a tela, a consulta da outra ponta e o diário.
pub const KEEP_SECS: f64 = 7.0 * 24.0 * 3600.0;

/// `~/.hangar/machine-moves`: os registros de A; os de B ficam em `incoming/`.
pub fn records_dir(home: &Path) -> PathBuf { home.join(".hangar").join("machine-moves") }

/// Pacote e extração em disco: `/tmp` costuma ser memória.
pub fn cache_dir(home: &Path) -> PathBuf { home.join(".cache").join("hangar").join("machine-moves") }

/// A `cache_dir` criada e fechada para os outros usuários: o pacote leva `.env` e a conversa.
pub fn private_cache(home: &Path) -> std::io::Result<PathBuf> {
    let dir = cache_dir(home);
    std::fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(dir)
}

pub fn now() -> f64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64()) }

/// O registro que não se lê ou não se grava, na voz das rotas.
pub fn record_error(error: record::RecordError) -> OpenError {
    let status = if matches!(error, record::RecordError::BadId) { 422 } else { 500 };
    OpenError::new(status, error.code(), error.to_string())
}
