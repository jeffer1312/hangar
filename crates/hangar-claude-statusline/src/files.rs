//! Leitura e troca dos arquivos que renders concorrentes dividem.
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// `JSON.parse` do arquivo; ausente ou ilegível é `None`. Leitura simples: os arquivos do render são
/// opcionais (par, spec, caches), e insistir no ausente custaria todo render no Windows. Pegar um
/// cache no instante da troca só deixa um render sem o valor; o render nunca grava cache.
pub(crate) fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Temporário com o pid e troca: dois renders da mesma sessão se sobrepõem, e com nome fixo a troca
/// podia promover bytes entrelaçados.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut temp = path.as_os_str().to_owned();
    temp.push(format!(".{}.tmp", std::process::id()));
    let temp = PathBuf::from(temp);
    std::fs::write(&temp, bytes)?;
    hangar_core::fs::replace(&temp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&temp);
    })
}

/// O marcador `<cache>.pending` de "renovação já disparada", recente (até `ttl_ms`). Só a cópia
/// destacada grava o cache: o render que regravasse o valor velho apagaria o novo dela.
pub(crate) fn recent_pending(cache: &Path, now_ms: i64, ttl_ms: i64) -> Option<Value> {
    let marker = read_json(&pending_path(cache))?;
    let at = marker.get("ts_ms")?.as_i64()?;
    ((now_ms - at).abs() <= ttl_ms).then_some(marker)
}

/// Marca o disparo; `error` é a falha dele, que a barra mostra até a próxima tentativa.
pub(crate) fn mark_pending(cache: &Path, now_ms: i64, error: Option<&str>) {
    let mut body = json!({"ts_ms": now_ms});
    if let Some(error) = error {
        body["erro"] = Value::String(error.to_owned());
    }
    let _ = write_atomic(&pending_path(cache), body.to_string().as_bytes());
}

fn pending_path(cache: &Path) -> PathBuf {
    let mut path = cache.as_os_str().to_owned();
    path.push(".pending");
    PathBuf::from(path)
}
