use std::{
    io,
    path::{Path, PathBuf},
};

/// Resolve a identidade da conta mesmo quando os últimos componentes ainda não existem.
///
/// # Errors
/// Retorna falhas de leitura, caminho sem UTF-8 ou caminho sem pai resolvível.
pub fn canonical_account_home(home: &Path) -> io::Result<PathBuf> {
    let absolute = if home.is_absolute() {
        home.to_owned()
    } else {
        std::env::current_dir()?.join(home)
    };
    let canonical = resolve_missing(&absolute)?;
    let text = canonical
        .to_str()
        .ok_or_else(|| io::Error::other("caminho sem UTF-8"))?;
    let canonical_home = if cfg!(windows) {
        normalize_windows_path(text).into()
    } else {
        canonical
    };
    Ok(canonical_home)
}

pub fn normalize_windows_path(value: &str) -> String {
    let value = value.replace('\\', "/");
    let value = if value
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("//?/UNC/"))
    {
        format!("//{}", &value[8..])
    } else {
        value.strip_prefix("//?/").unwrap_or(&value).to_owned()
    };
    value
        .chars()
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .trim_end_matches('/')
        .to_owned()
}

/// Canoniza os ancestrais existentes, preservando os componentes ainda ausentes.
///
/// # Errors
/// Propaga falhas de acesso e recusa um componente ausente sem pai ou nome resolvível.
pub fn resolve_missing(path: &Path) -> io::Result<PathBuf> {
    match path.canonicalize() {
        Ok(path) => Ok(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let parent = path.parent().ok_or(error)?;
            let base = resolve_missing(parent)?;
            if path.ends_with("..") {
                return Ok(base.parent().unwrap_or(&base).to_owned());
            }
            Ok(base.join(
                path.file_name()
                    .ok_or_else(|| io::Error::other("caminho sem nome"))?,
            ))
        }
        Err(error) => Err(error),
    }
}
