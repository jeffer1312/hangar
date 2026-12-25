//! As sugestões de nome em aberto, por casa e por chave de registro, e a sugestão de cada linha da lista.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use hangar_api::session::SessionRow;

use crate::list::mux::Mux;
use crate::session_open::resolve::folder_pattern;
use crate::session_open::{SessionSpec, record};

/// Sugestões em aberto por casa e por chave. Só este módulo grava sugestão e recusa: cada gravação
/// atualiza o índice, e os registros são lidos uma vez, na primeira consulta da casa. Guardado em `Arc`
/// para a lista ler a cada 1,5 s sem clonar o mapa inteiro.
pub static OPEN: LazyLock<Mutex<HashMap<PathBuf, Arc<HashMap<String, Open>>>>> = LazyLock::new(Mutex::default);

/// A sugestão em aberto, se ela saiu fraca e a descrição sugerida junto.
pub type Open = (String, bool, Option<String>);

pub fn with_open<R>(home: &Path, change: impl FnOnce(&mut HashMap<String, Open>) -> R) -> R {
    let mut all = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
    let entry = all.entry(home.to_owned()).or_insert_with(|| Arc::new(scan(&record::dir(home))));
    change(Arc::make_mut(entry))
}

/// Remove a sugestão em aberto da sessão encerrada do índice em memória, se a casa já tiver sido carregada.
pub fn forget(home: &Path, key: &str) {
    let mut all = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(index) = all.get_mut(home) && index.contains_key(key) {
        Arc::make_mut(index).remove(key);
    }
}

/// Remove apenas a descrição sugerida do índice em memória `OPEN` (quando a descrição da sessão já foi
/// preenchida ou apagada pelo dono), mantendo o nome sugerido intacto.
pub fn clear_description_suggestion(home: &Path, key: &str) {
    let mut all = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(index) = all.get_mut(home)
        && index.get(key).is_some_and(|(_, _, desc)| desc.is_some())
        && let Some(entry) = Arc::make_mut(index).get_mut(key)
    {
        entry.2 = None;
    }
}

/// Leitura compartilhada do índice: no caminho quente só clona o `Arc`, sem `spawn_blocking` nem cópia do mapa.
pub async fn snapshot_open(home: &Path) -> Arc<HashMap<String, Open>> {
    if let Some(cached) = OPEN.lock().unwrap_or_else(PoisonError::into_inner).get(home).cloned() {
        return cached;
    }
    let at = home.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut all = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(all.entry(at.clone()).or_insert_with(|| Arc::new(scan(&record::dir(&at)))))
    }).await.unwrap_or_default()
}

/// A chave do pane por nome e vida `t:`: a lista não pergunta ao multiplexador a cada tique. A vida
/// sozinha não basta (sessões restauradas nascem no mesmo segundo), e leitura sem chave não fica guardada.
pub static PANE_KEYS: LazyLock<Mutex<HashMap<(String, String), String>>> = LazyLock::new(Mutex::default);

/// Remove as chaves de pane em cache para a sessão encerrada `name`.
pub fn forget_pane_key(name: &str) {
    PANE_KEYS.lock().unwrap_or_else(PoisonError::into_inner).retain(|(session, _), _| session != name);
}

pub async fn pane_key(mux: &Mux, row: &SessionRow) -> Option<String> {
    let id = (row.name.clone(), row.lifecycle_id.clone()?);
    if let Some(known) = PANE_KEYS.lock().unwrap_or_else(PoisonError::into_inner).get(&id) {
        return Some(known.clone());
    }
    let key = mux.session_env(&row.name, "CP_SESSION_KEY").await?;
    let mut keys = PANE_KEYS.lock().unwrap_or_else(PoisonError::into_inner);
    // shortcut: esquece tudo ao passar de 512 vidas; vale até haver centenas de sessões abertas.
    if keys.len() > 512 { keys.clear(); }
    keys.insert(id, key.clone());
    Some(key)
}

/// A sugestão em aberto de cada linha. A chave vem da vida `k:`; a sessão com terminal sem ela só
/// pergunta a `CP_SESSION_KEY` ao pane quando há sugestão em aberto e o nome tem a forma da pasta.
pub async fn fill_rows(home: &Path, mux: &Mux, rows: &mut [SessionRow]) {
    let open = snapshot_open(home).await;
    for row in rows.iter_mut() {
        (row.rename_suggestion, row.rename_weak, row.description_suggestion) = (None, false, None);
        if open.is_empty() { continue; }
        let key = match crate::list::links::runtime_key(row.lifecycle_id.as_deref()) {
            Some(key) => Some(key.to_owned()),
            // shortcut: a pasta é a da linha (a atual do pane); quem saiu da pasta de abertura fica sem a faixa.
            None if !row.headless && folder_pattern(&row.name, row.cwd.as_deref().unwrap_or_default()) => pane_key(mux, row).await,
            None => None,
        };
        if let Some((suggestion, weak, description)) = key.and_then(|key| open.get(&key).cloned()) {
            // Quem já tem descrição não recebe outra pela faixa (`session_description::fill_rows` roda antes).
            let description = description.filter(|_| row.description.is_none());
            (row.rename_suggestion, row.rename_weak, row.description_suggestion) = (Some(suggestion), weak, description);
        }
    }
}

pub fn scan(dir: &Path) -> HashMap<String, Open> {
    let Ok(entries) = std::fs::read_dir(dir) else { return HashMap::new() };
    entries.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json")).filter_map(|entry| {
        let bytes = crate::runtime::queue::read_replaced(&entry.path()).ok()?;
        if !bytes.windows(17).any(|w| w == b"rename_suggestion") { return None; }
        let spec: SessionSpec = serde_json::from_slice(&bytes).ok()?;
        if spec.rename_dismissed { return None; }
        Some((spec.key, (spec.rename_suggestion?, spec.rename_weak_at.is_some(), spec.description_suggestion)))
    }).collect()
}
