//! Os ajudantes comuns moram no `hangar-orq`; aqui fica só a escrita, que usa a troca atômica dos grupos.
use std::{fs, io, path::Path};
pub use hangar_orq::{
    Integer, array, bounded, coerced_integer, expand, home, increment, integer, kind, literal_integer,
    mtime_meta, positive_mean, py_string, read, read_open, round, sha256, text, truthy,
};
pub fn write(path: &Path, text: &str, expected: Option<f64>) -> Result<f64, String> {
    let current = match fs::metadata(path) {
        Ok(m) => mtime_meta(&m),
        Err(e) if e.kind() == io::ErrorKind::NotFound => 0.,
        Err(e) => return Err(e.to_string()),
    };
    if expected.is_some_and(|n| (current - n).abs() > 1e-6) {
        return Err("o arquivo mudou desde a leitura — recarregue".into());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    crate::groups::store::replace_atomic(path, text.as_bytes()).map_err(|e| e.to_string())?;
    fs::metadata(path)
        .map(|m| mtime_meta(&m))
        .map_err(|e| e.to_string())
}
