//! O interruptor do continuar sozinho, por casa e por chave de registro, e o estado dele em cada linha da lista.
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};

use hangar_api::session::SessionRow;

use crate::diag::DiagClient;
use crate::list::mux::Mux;
use crate::session_open::{SessionSpec, record};

pub const EVENT: &str = "session.auto_continue";

/// O índice do interruptor não se leu: a agenda não decide sem saber se a pessoa desligou.
pub const SWITCH_UNREADABLE: &str = "auto_continue_switch_unreadable";

/// As chaves de registro com o interruptor desligado, por casa: a lista não relê os registros a cada rodada.
/// Lidas uma vez, na primeira consulta da casa que deu certo; a rota mantém o índice.
pub static OFF: LazyLock<Mutex<HashMap<PathBuf, HashSet<String>>>> = LazyLock::new(Mutex::default);

pub const OFF_MARK: &[u8] = b"auto_continue_off";

/// Leitura que falhou não fica guardada: a consulta seguinte lê de novo.
pub fn with_off<R>(home: &Path, change: impl FnOnce(&mut HashSet<String>) -> R) -> io::Result<R> {
    let mut all = OFF.lock().unwrap_or_else(PoisonError::into_inner);
    let keys = match all.entry(home.to_owned()) {
        std::collections::hash_map::Entry::Occupied(found) => found.into_mut(),
        std::collections::hash_map::Entry::Vacant(slot) => slot.insert(scan_off(&record::dir(home))?),
    };
    Ok(change(keys))
}

/// Pasta ausente: nenhuma desligada. Pasta ou registro que não se lê é erro. Registro estragado fica de fora
/// com aviso: reler não o conserta, e travar o índice pararia o continuar de todas as sessões.
pub fn scan_off(dir: &Path) -> io::Result<HashSet<String>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(HashSet::new()),
        Err(error) => return Err(error),
    };
    let mut off = HashSet::new();
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_none_or(|x| x != "json") { continue; }
        let bytes = match crate::runtime::queue::read_replaced(&path) {
            Ok(bytes) => bytes,
            // Apagado entre a listagem e a leitura.
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        if !bytes.windows(OFF_MARK.len()).any(|w| w == OFF_MARK) { continue; }
        match serde_json::from_slice::<SessionSpec>(&bytes) {
            Ok(spec) => { if spec.auto_continue_off { off.insert(spec.key); } }
            Err(error) => tracing::warn!(path = %path.display(), %error, "continuar sozinho: registro ilegível fica fora do índice do interruptor"),
        }
    }
    Ok(off)
}

pub async fn off_keys(home: &Path) -> io::Result<HashSet<String>> {
    let at = home.to_owned();
    let read = crate::groups::link_state::blocking(move || with_off(&at, |off| off.clone())).await;
    if let Err(error) = &read && crate::warn_limit::allow(None, SWITCH_UNREADABLE) {
        tracing::warn!(code = SWITCH_UNREADABLE, %error, "continuar sozinho: o índice do interruptor não se leu");
    }
    read
}

/// O interruptor de cada linha, pelo spec. A chave vem da vida `k:`; a sessão com terminal sem ela pergunta
/// a `CP_SESSION_KEY` ao pane só quando alguma sessão está desligada. Índice que não se lê deixa a linha
/// ligada e vai ao diário; quem decide continuar relê o índice (`switch_off`) e espera.
pub async fn fill_rows(home: &Path, mux: &Mux, rows: &mut [SessionRow], diag: &DiagClient) {
    for row in rows.iter_mut() { row.auto_continue_off = false; }
    let off = match off_keys(home).await {
        Ok(off) => off,
        // A lista roda a cada 1,5 s: o diário recebe uma por minuto, como o log.
        Err(_) => {
            if crate::warn_limit::allow(Some(EVENT), SWITCH_UNREADABLE) {
                diag.report(EVENT, "", SWITCH_UNREADABLE, "continuar sozinho: o indice do interruptor nao se leu");
            }
            return;
        }
    };
    if off.is_empty() { return; }
    for row in rows.iter_mut() {
        let switched_off = crate::session_description::index::row_key(mux, row).await.is_some_and(|key| off.contains(&key));
        row.auto_continue_off = switched_off;
    }
}
