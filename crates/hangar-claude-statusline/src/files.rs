//! Leitura e troca dos arquivos que renders concorrentes dividem.
use std::io;
use std::path::Path;

use serde_json::Value;

/// `JSON.parse` do arquivo; ausente ou ilegível é `None`.
pub(crate) fn read_json(path: &Path) -> Option<Value> {
    let bytes = hangar_core::fs::read_replaced(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Temporário com o pid e troca: dois renders da mesma sessão se sobrepõem, e com nome fixo a troca
/// podia promover bytes entrelaçados.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut temp = path.as_os_str().to_owned();
    temp.push(format!(".{}.tmp", std::process::id()));
    let temp = std::path::PathBuf::from(temp);
    std::fs::write(&temp, bytes)?;
    hangar_core::fs::replace(&temp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&temp);
    })
}
