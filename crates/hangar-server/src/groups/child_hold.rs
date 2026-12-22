//! O que a filha manda à mãe que espera uma resposta do dono fica em `~/.hangar/child-holds.json`, na máquina da mãe, e entra
//! quando ele responder ou dispensar o pedido. Entregue na hora, abriria um turno por cima da pergunta.
use std::collections::{BTreeMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::http::StatusCode;
use hangar_api::session::SessionRow;
use hangar_delegation::coord_marker::{child_sender, parse_peer_header};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::task::JoinHandle;

use super::link_return::{Reply, Sent};
use super::link_state::blocking;
use crate::mods::state::random_hex;
use crate::routes::AppState;
use crate::session_write::message_source::MessageContext;

const TICK: Duration = Duration::from_secs(2);
/// Depois de uma entrega recusada (mãe ocupada, reabrindo).
const BACKOFF: Duration = Duration::from_secs(10);
const EVENT: &str = "rust.child_hold_failed";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Held {
    id: String,
    text: String,
    /// Retorno automático, e não recado que a filha mandou.
    automatic: bool,
}

/// Por sessão mãe, na ordem de chegada.
type Store = BTreeMap<String, Vec<Held>>;

/// O que está gravado, por pasta: só este processo escreve.
static STORES: Mutex<BTreeMap<PathBuf, Store>> = Mutex::new(BTreeMap::new());

fn path(dir: &Path) -> PathBuf { dir.join("child-holds.json") }

/// Arquivo ausente = nada guardado; ilegível é erro, para um recado nunca sumir calado.
fn load(dir: &Path) -> io::Result<Store> {
    match crate::runtime::queue::read_replaced(&path(dir)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Store::new()),
        Err(e) => Err(e),
    }
}

/// `change` devolve `None` quando não mexeu: nada é gravado, e sem gravar nada muda na memória.
fn update<T>(dir: &Path, change: impl FnOnce(&mut Store) -> Option<T>) -> io::Result<Option<T>> {
    let mut all = STORES.lock().unwrap_or_else(PoisonError::into_inner);
    if !all.contains_key(dir) { all.insert(dir.to_owned(), load(dir)?); }
    let mut next = all.get(dir).cloned().unwrap_or_default();
    let Some(done) = change(&mut next) else { return Ok(None) };
    next.retain(|_, held| !held.is_empty());
    std::fs::create_dir_all(dir)?;
    crate::runtime::queue::atomic_write(&path(dir), &serde_json::to_vec(&next)?)?;
    all.insert(dir.to_owned(), next);
    Ok(Some(done))
}

fn read(dir: &Path) -> io::Result<Store> {
    let mut found = Store::new();
    update(dir, |store| { found.clone_from(store); None::<()> })?;
    Ok(found)
}

fn failed(st: &AppState, parent: &str, code: &str, reason: &'static str) {
    if !crate::warn_limit::allow(Some(parent), code) { return; }
    tracing::warn!(code, session = %parent, reason, "groups: recado de filha guardado falhou");
    st.diag.report(EVENT, parent, code, reason);
}

fn waits_owner(row: &SessionRow) -> bool { row.awaiting_reply || row.owner_ask.is_some() }

/// Quem assina o recado 1:1 ou o aviso de grupo.
fn sender(text: &str) -> Option<&str> {
    parse_peer_header(text).map(|(sender, _)| sender).or_else(|| {
        let (sender, _) = text.trim_start().strip_prefix("[grupo: ")?.split_once(']')?;
        Some(sender.trim()).filter(|sender| !sender.is_empty())
    })
}

async fn from_child(st: &AppState, parent: &str, text: &str) -> bool {
    let Some(sender) = sender(text) else { return false };
    if child_sender(text).is_some() { return true; }
    let rows = st.hub.observe().rows().or_else(|| st.list.last_rows());
    rows.is_some_and(|rows| rows.iter().any(|row| row.name == sender && row.linked_by.as_deref() == Some(parent)))
        || super::coord_parent::linked_children(st, parent).await.iter().any(|child| child == sender)
}

/// Põe na espera; `None` = não é o caso. Com recado já à espera, o seguinte entra atrás dele mesmo que o dono tenha respondido.
fn park(dir: &Path, parent: &str, held: Held, waits: bool) -> io::Result<Option<String>> {
    update(dir, |store| {
        if !waits && !store.contains_key(parent) { return None; }
        let id = held.id.clone();
        store.entry(parent.to_owned()).or_default().push(held);
        Some(id)
    })
}

/// Guarda o recado da filha quando a mãe espera o dono: a resposta do envio e o id dele. `None` = entregue pelo caminho comum.
pub(crate) async fn hold(st: &AppState, parent: &str, text: &str, automatic: bool) -> Option<((StatusCode, Value), String)> {
    if !from_child(st, parent, text).await { return None; }
    let waits = match st.list.find_row(parent).await {
        Ok(row) => row.is_some_and(|row| waits_owner(&row)),
        Err(_) => { failed(st, parent, "child_hold_row_unknown", "lista indisponível; o recado da filha entrou sem esperar o dono"); false }
    };
    let (dir, name) = (st.hangar_dir.clone(), parent.to_owned());
    let held = Held { id: random_hex(16), text: text.to_owned(), automatic };
    match blocking(move || park(&dir, &name, held, waits)).await {
        Ok(id) => id.map(|id| ((StatusCode::OK, json!({"ok": true, "delivered": false, "steered": false, "native": false, "held": true})), id)),
        Err(_) => { failed(st, parent, "child_hold_store_failed", "o recado da filha não pôde ser guardado e entrou sem esperar o dono"); None }
    }
}

fn take(dir: &Path, parent: &str, id: &str) -> io::Result<bool> {
    update(dir, |store| {
        let held = store.get_mut(parent)?;
        let at = held.iter().position(|item| item.id == id)?;
        held.remove(at);
        Some(())
    }).map(|done| done.is_some())
}

/// Tira o recado que perdeu o sentido antes de entrar. `false` = não estava guardado.
pub(crate) async fn cancel(st: &AppState, parent: &str, id: &str) -> bool {
    let (dir, name, id) = (st.hangar_dir.clone(), parent.to_owned(), id.to_owned());
    blocking(move || take(&dir, &name, &id)).await.unwrap_or_else(|_| {
        failed(st, parent, "child_hold_store_failed", "recado de filha já resolvido segue guardado");
        false
    })
}

/// A mãe fechou de vez.
pub(crate) fn forget(st: &AppState, parent: &str) {
    let (dir, name, diag) = (st.hangar_dir.clone(), parent.to_owned(), st.diag.clone());
    tokio::task::spawn_blocking(move || match update(&dir, |store| store.remove(&name)) {
        Ok(None) => {}
        Ok(Some(lost)) => {
            tracing::warn!(code = "child_hold_parent_closed", session = %name, count = lost.len(), "groups: a mãe fechou com recados de filha guardados");
            diag.report(EVENT, &name, "child_hold_parent_closed", "a sessão fechou com recados de filha guardados");
        }
        Err(_) => diag.report(EVENT, &name, "child_hold_store_failed", "recados guardados da sessão fechada não saíram do arquivo"),
    });
}

pub(crate) fn renamed(st: &AppState, old: &str, new: &str) {
    let (dir, old, new, diag) = (st.hangar_dir.clone(), old.to_owned(), new.to_owned(), st.diag.clone());
    tokio::task::spawn_blocking(move || {
        let done = update(&dir, |store| { let held = store.remove(&old)?; store.entry(new.clone()).or_default().extend(held); Some(()) });
        if done.is_err() { diag.report(EVENT, &new, "child_hold_store_failed", "recados guardados não seguiram o nome novo da sessão"); }
    });
}

pub fn spawn(st: Arc<AppState>) -> JoinHandle<()> {
    tokio::spawn(async move {
        // Pânico não pode deixar os recados presos e calados.
        loop {
            let mut inner = crate::AbortOnDrop(tokio::spawn(run(st.clone())));
            if !matches!(&(&mut inner.0).await, Err(e) if e.is_panic()) { return; }
            failed(&st, "", "child_hold_panicked", "entrega dos recados guardados caiu; recomeça");
            tokio::time::sleep(BACKOFF).await;
        }
    })
}

async fn run(st: Arc<AppState>) {
    // Entregues cuja retirada não gravou: só a retirada se repete.
    let mut sent = HashSet::new();
    let mut pause = TICK;
    loop {
        tokio::time::sleep(pause).await;
        pause = if round(&st, &mut sent).await { TICK } else { BACKOFF };
    }
}

/// `false` = algo falhou e a próxima volta espera mais.
async fn round(st: &AppState, sent: &mut HashSet<String>) -> bool {
    let dir = st.hangar_dir.clone();
    let Ok(store) = blocking(move || read(&dir)).await else {
        failed(st, "", "child_hold_unreadable", "child-holds.json ilegível; recados de filha parados");
        return false;
    };
    if store.is_empty() { return true; }
    let Ok(produced) = st.list.snapshot().await else { return false };
    let mut fine = true;
    for (parent, held) in store {
        let to = match produced.rows.iter().find(|row| row.name == parent) {
            Some(row) if waits_owner(row) => continue,
            Some(_) => parent.clone(),
            // Mudou de máquina com recado guardado: ele segue atrás dela. Fora da lista sem ter mudado, espera ela voltar.
            None => match st.state.runtime.get().and_then(|runtime| runtime.moved_to(&parent)) { Some(to) => to, None => continue },
        };
        for item in held {
            if !sent.contains(&item.id) {
                if !deliver(st, &to, &item).await { fine = false; break; }
                sent.insert(item.id.clone());
            }
            let (dir, name, id) = (st.hangar_dir.clone(), parent.clone(), item.id.clone());
            if blocking(move || take(&dir, &name, &id)).await.is_err() {
                failed(st, &parent, "child_hold_store_failed", "recado entregue não saiu do arquivo");
                fine = false;
                break;
            }
            sent.remove(&item.id);
        }
    }
    fine
}

async fn deliver(st: &AppState, to: &str, item: &Held) -> bool {
    let outcome = if to.contains("::") {
        let text = with_machine(&item.text, &st.server_id);
        super::link_return::deliver(st, to, &Reply { text, key: item.id.clone(), dropped: None }).await
    } else {
        let message = MessageContext::automation(st, true);
        let (status, answer) = message.scope(crate::session_write::input::deliver_held(st, to, &item.text, item.automatic)).await;
        if status.is_success() { Sent::Yes } else { Sent::No(status, answer) }
    };
    let Sent::No(status, answer) = outcome else { return true };
    let code = answer["detail"]["code"].as_str().unwrap_or("child_hold_refused");
    failed(st, to, &format!("{code}:{}", status.as_u16()), "recado guardado da filha ainda não entrou");
    false
}

/// A filha desta máquina, vista de outra, assina com o endereço completo.
fn with_machine(text: &str, server: &str) -> String {
    match sender(text) {
        Some(name) if !name.contains("::") && !server.is_empty() => text.replacen(name, &format!("{server}::{name}"), 1),
        _ => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(id: &str) -> Held { Held { id: id.into(), text: format!("[de: filha] {id}"), automatic: true } }
    fn ids(dir: &Path, parent: &str) -> Vec<String> { read(dir).unwrap().get(parent).into_iter().flatten().map(|item| item.id.clone()).collect() }

    #[test]
    fn holds_only_while_the_parent_waits_and_keeps_the_order() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(park(dir.path(), "mae", held("a"), false).unwrap(), None);
        assert!(!path(dir.path()).exists(), "sem espera, nada é gravado");
        assert_eq!(park(dir.path(), "mae", held("b"), true).unwrap().as_deref(), Some("b"));
        assert_eq!(park(dir.path(), "mae", held("c"), false).unwrap().as_deref(), Some("c"), "não passa na frente do que já espera");
        assert_eq!(park(dir.path(), "outra", held("d"), false).unwrap(), None);
        assert_eq!(ids(dir.path(), "mae"), ["b", "c"]);
        assert_eq!(load(dir.path()).unwrap(), read(dir.path()).unwrap(), "o disco tem o mesmo que a memória");
    }

    #[test]
    fn a_cancelled_or_delivered_message_leaves_and_frees_the_parent() {
        let dir = tempfile::tempdir().unwrap();
        for id in ["a", "b"] { park(dir.path(), "mae", held(id), true).unwrap(); }
        assert!(take(dir.path(), "mae", "a").unwrap());
        assert!(!take(dir.path(), "mae", "a").unwrap());
        assert_eq!(ids(dir.path(), "mae"), ["b"]);
        assert!(take(dir.path(), "mae", "b").unwrap());
        assert_eq!(park(dir.path(), "mae", held("c"), false).unwrap(), None, "vazia, a próxima entra direto");
    }

    #[test]
    fn an_unreadable_file_is_an_error_and_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(path(dir.path()), "quebrado").unwrap();
        assert!(park(dir.path(), "mae", held("a"), true).is_err());
        assert_eq!(std::fs::read_to_string(path(dir.path())).unwrap(), "quebrado");
    }

    #[test]
    fn both_marks_of_waiting_the_owner_hold_and_a_free_parent_does_not() {
        let row = |extra: Value| -> SessionRow {
            let mut row = json!({"name": "mae", "provider": "claude", "state": "idle"});
            row.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            serde_json::from_value(row).unwrap()
        };
        assert!(waits_owner(&row(json!({"awaiting_reply": true}))));
        assert!(waits_owner(&row(json!({"state": "working", "owner_ask": {"reason": "Aprova?", "at": 1.0}}))));
        assert!(!waits_owner(&row(json!({}))));
    }

    #[test]
    fn reads_the_sender_of_messages_and_group_notices() {
        assert_eq!(sender("[de: filha] pronto"), Some("filha"));
        assert_eq!(sender("[grupo: casa::filha] marco"), Some("casa::filha"));
        for text in ["oi", "[painel: aviso] x", "[de fora: ana] x"] { assert_eq!(sender(text), None, "{text}"); }
        assert_eq!(with_machine("[de: filha] a filha acabou", "casa"), "[de: casa::filha] a filha acabou");
        assert_eq!(with_machine("[de: vps::filha] ok", "casa"), "[de: vps::filha] ok");
    }
}
