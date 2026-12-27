//! As descrições em memória, por casa e por chave de registro, e a descrição de cada linha da lista.
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use hangar_api::session::SessionRow;

use crate::diag::DiagClient;
use crate::list::mux::Mux;
use crate::session_open::{SessionSpec, record};

pub const EVENT: &str = "session.description";

pub const UNREADABLE: &str = "description_index_unreadable";

/// As descrições por casa e por chave: a lista não relê os registros a cada rodada. Lidas uma vez, na
/// primeira consulta da casa que deu certo; a rota mantém o índice. Guardado em `Arc` para a lista ler
/// a cada 1,5 s sem clonar o mapa inteiro.
pub static DESCRIPTIONS: LazyLock<Mutex<HashMap<PathBuf, Arc<HashMap<String, String>>>>> = LazyLock::new(Mutex::default);

pub const MARK: &[u8] = b"\"description\"";

/// Leitura que falhou não fica guardada: a consulta seguinte lê de novo.
pub fn with_index<R>(home: &Path, change: impl FnOnce(&mut HashMap<String, String>) -> R) -> io::Result<R> {
    let mut all = DESCRIPTIONS.lock().unwrap_or_else(PoisonError::into_inner);
    let index = match all.entry(home.to_owned()) {
        std::collections::hash_map::Entry::Occupied(found) => found.into_mut(),
        std::collections::hash_map::Entry::Vacant(slot) => slot.insert(Arc::new(scan(&record::dir(home))?)),
    };
    Ok(change(Arc::make_mut(index)))
}

/// Remove a descrição da sessão encerrada do índice em memória, se a casa já tiver sido carregada.
pub fn forget(home: &Path, key: &str) {
    let mut all = DESCRIPTIONS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(index) = all.get_mut(home) && index.contains_key(key) {
        Arc::make_mut(index).remove(key);
    }
}

/// Leitura compartilhada do índice: no caminho quente só clona o `Arc`, sem `spawn_blocking` nem cópia do mapa.
pub async fn snapshot(home: &Path) -> io::Result<Arc<HashMap<String, String>>> {
    if let Some(cached) = DESCRIPTIONS.lock().unwrap_or_else(PoisonError::into_inner).get(home).cloned() {
        return Ok(cached);
    }
    let at = home.to_owned();
    crate::groups::link_state::blocking(move || {
        let mut all = DESCRIPTIONS.lock().unwrap_or_else(PoisonError::into_inner);
        let index = match all.entry(at.clone()) {
            std::collections::hash_map::Entry::Occupied(found) => found.into_mut(),
            std::collections::hash_map::Entry::Vacant(slot) => slot.insert(Arc::new(scan(&record::dir(&at))?)),
        };
        Ok(Arc::clone(index))
    }).await
}

/// Pasta ausente: nenhuma descrição. Registro estragado fica de fora com aviso: reler não o conserta.
pub fn scan(dir: &Path) -> io::Result<HashMap<String, String>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(HashMap::new()),
        Err(error) => return Err(error),
    };
    let mut found = HashMap::new();
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_none_or(|x| x != "json") { continue; }
        let bytes = match crate::runtime::queue::read_replaced(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        if !bytes.windows(MARK.len()).any(|w| w == MARK) { continue; }
        match serde_json::from_slice::<SessionSpec>(&bytes) {
            Ok(spec) => { if let Some(text) = spec.description { found.insert(spec.key, text); } }
            Err(error) => tracing::warn!(path = %path.display(), %error, "descrição: registro ilegível fica fora do índice"),
        }
    }
    Ok(found)
}

/// A chave de registro da linha: a da vida `k:`, ou a `CP_SESSION_KEY` do pane na sessão com terminal.
pub async fn row_key(mux: &Mux, row: &SessionRow) -> Option<String> {
    match crate::list::links::runtime_key(row.lifecycle_id.as_deref()) {
        Some(key) => Some(key.to_owned()),
        None if !row.headless => crate::session_visibility::fill::pane_key(mux, row).await,
        None => None,
    }
}

/// A descrição de cada linha, pelo spec. A sessão com terminal sem vida `k:` só pergunta a chave ao pane
/// quando alguma sessão tem descrição. Índice que não se lê deixa as linhas sem descrição e vai ao diário.
pub async fn fill_rows(home: &Path, mux: &Mux, rows: &mut [SessionRow], diag: &DiagClient) {
    for row in rows.iter_mut() { row.description = None; }
    let index = match snapshot(home).await {
        Ok(index) => index,
        Err(error) => {
            // A lista roda a cada 1,5 s: o log e o diário recebem uma por minuto.
            if crate::warn_limit::allow(Some(EVENT), UNREADABLE) {
                tracing::warn!(code = UNREADABLE, %error, "descrição: o índice não se leu");
                diag.report(EVENT, "", UNREADABLE, "descricao: o indice nao se leu");
            }
            return;
        }
    };
    if index.is_empty() { return; }
    for row in rows.iter_mut() {
        row.description = row_key(mux, row).await.and_then(|key| index.get(&key).cloned());
    }
}
