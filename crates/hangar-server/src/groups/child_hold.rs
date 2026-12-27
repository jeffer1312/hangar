//! O que a filha manda à mãe que espera uma resposta do dono fica em `~/.hangar/child-holds.json`, na máquina da mãe, e entra
//! quando ele responder ou dispensar o pedido. Entregue na hora, abriria um turno por cima da pergunta.
//! O mesmo arquivo guarda os avisos que não acordam a sessão (`notice_hold`), que seguem a mesma identidade.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::http::StatusCode;
use hangar_api::session::SessionRow;
use hangar_delegation::coord_marker::{child_sender, parse_group_header, parse_peer_header};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::link_return::{self, Sent};
use super::{link_state::blocking, notice_hold};
use crate::mods::state::random_hex;
use crate::owner_ask::{settle_ask, sid_of, waits_owner};
use crate::routes::AppState;
use crate::session_write::message_source::MessageContext;
use crate::state::monitor::wall_now;

const TICK: Duration = Duration::from_secs(2);
/// Depois de uma entrega que falhou, e entre as voltas sem ninguém mantendo a lista viva.
const BACKOFF: Duration = Duration::from_secs(10);
/// Mãe fora da lista há tanto tempo acabou por fora do Hangar.
const GONE: Duration = Duration::from_secs(600);
/// Parada sem última resposta lida: a leitura que falha também apaga a marca de espera, e só depois disso vale como livre.
const UNREAD: Duration = Duration::from_secs(30);
/// Recusas seguidas, sem ser por mãe ocupada, antes de descartar: a troca de conversa também recusa assim, e passa.
const REFUSALS: u32 = 30;
const EVENT: &str = "rust.child_hold_failed";
/// Avisos de conversa fechada esperam a reabertura dela por até isto, em segundos.
const CLOSED_KEEP: f64 = 7.0 * 86_400.0;

/// Onde esperam os avisos das conversas fechadas. Nome de sessão não tem `:`.
const CLOSED: &str = "closed:";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Held {
    pub(super) id: String,
    pub(super) text: String,
    /// Retorno automático, e não recado que a filha mandou.
    automatic: bool,
    #[serde(default)]
    parent: Parent,
    /// Conta na telemetria: a autoria foi provada na chegada.
    #[serde(default)]
    counted: bool,
    /// Aviso que não acorda: vai junto da próxima mensagem, e não na vez dele.
    #[serde(default)]
    notice: bool,
    /// Hora de chegada, do servidor.
    #[serde(default)]
    pub(super) at: f64,
    /// De quando o prazo conta, se não da chegada: a conversa foi reaberta.
    #[serde(default)]
    pub(super) since: f64,
    /// Saindo agora: não dá mais para cancelar.
    #[serde(skip)]
    pub(super) leaving: bool,
}

impl Held {
    pub(super) fn notice(text: &str, automatic: bool, counted: bool, row: &SessionRow, at: f64) -> Self {
        Self { id: random_hex(16), text: text.to_owned(), automatic, parent: Parent::of(row), counted, notice: true, at, since: 0.0, leaving: false }
    }
}

/// Quem era a mãe quando o recado chegou: o nome pode mudar, ou passar a outra sessão, fora do Hangar.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Parent { provider: String, conversation: Option<String>, life: Option<String> }

impl Parent {
    fn of(row: &SessionRow) -> Self { Self { provider: row.provider.clone(), conversation: sid_of(row), life: row.lifecycle_id.clone() } }

    /// O que a linha ainda não sabe fica como estava.
    fn refreshed(&self, now: &Self) -> Self {
        Self { provider: now.provider.clone(), conversation: now.conversation.clone().or_else(|| self.conversation.clone()), life: now.life.clone().or_else(|| self.life.clone()) }
    }

    /// Outra sessão com o nome. O `/clear` troca só a conversa, reabrir troca só a vida, e a troca de agente muda o provedor.
    fn replaced_by(&self, row: &SessionRow) -> bool {
        let differ = |a: &Option<String>, b: &Option<String>| a.is_some() && b.is_some() && a != b;
        self.provider == row.provider && differ(&self.conversation, &sid_of(row)) && differ(&self.life, &row.lifecycle_id)
    }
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

fn with_store<T>(dir: &Path, run: impl FnOnce(&mut Store) -> io::Result<T>) -> io::Result<T> {
    let mut all = STORES.lock().unwrap_or_else(PoisonError::into_inner);
    if !all.contains_key(dir) { all.insert(dir.to_owned(), load(dir)?); }
    run(all.get_mut(dir).ok_or_else(|| io::Error::other("recados sem carga"))?)
}

/// `change` devolve `None` quando não mexeu: nada é gravado, e sem gravar nada muda na memória.
fn update<T>(dir: &Path, change: impl FnOnce(&mut Store) -> Option<T>) -> io::Result<Option<T>> {
    with_store(dir, |store| {
        let mut next = store.clone();
        let Some(done) = change(&mut next) else { return Ok(None) };
        next.retain(|_, held| !held.is_empty());
        std::fs::create_dir_all(dir)?;
        crate::runtime::queue::atomic_write(&path(dir), &serde_json::to_vec(&next)?)?;
        *store = next;
        Ok(Some(done))
    })
}

fn read(dir: &Path) -> io::Result<Store> { with_store(dir, |store| Ok(store.clone())) }

/// O que espera em sessão aberta, sem os avisos das conversas fechadas.
fn of_sessions(dir: &Path) -> io::Result<Store> {
    with_store(dir, |store| Ok(store.iter().filter(|(name, _)| *name != CLOSED).map(|(name, held)| (name.clone(), held.clone())).collect()))
}

/// `detail`: o tipo do erro ou o status, nunca texto da conversa.
pub(super) fn failed(st: &AppState, parent: &str, code: &str, reason: &'static str, detail: &str) {
    let code = if detail.is_empty() { code.to_owned() } else { format!("{code}:{detail}") };
    if !crate::warn_limit::allow(Some(parent), &code) { return; }
    tracing::warn!(code, session = %parent, reason, "groups: recado de filha guardado falhou");
    st.diag.report(EVENT, parent, &code, reason);
}

pub(super) fn kind(error: &io::Error) -> String { format!("{:?}", error.kind()) }

/// Quem assina o recado 1:1 ou o aviso de grupo.
fn sender(text: &str) -> Option<&str> { parse_peer_header(text).or_else(|| parse_group_header(text)).map(|(sender, _)| sender) }

async fn from_child(st: &AppState, parent: &str, text: &str, sender: &str) -> bool {
    if child_sender(text).is_some() { return true; }
    let rows = st.hub.observe().rows().or_else(|| st.list.last_rows());
    rows.is_some_and(|rows| rows.iter().any(|row| row.name == sender && row.linked_by.as_deref() == Some(parent)))
        || super::coord_parent::linked_children(st, parent).await.iter().any(|child| child == sender)
}

/// Há recado à espera da resposta do dono; aviso guardado não segura ninguém.
fn waiting(store: &Store, parent: &str) -> bool { store.get(parent).is_some_and(|held| held.iter().any(|item| !item.notice)) }

pub(super) fn has_notices(dir: &Path, name: &str) -> io::Result<bool> {
    with_store(dir, |store| Ok(store.get(name).is_some_and(|held| held.iter().any(|item| item.notice && !item.leaving))))
}

/// Os avisos da sessão que vão junto da mensagem que sai agora, marcados como saindo. Os de outra que teve o mesmo nome ficam.
pub(super) fn take_notices(dir: &Path, name: &str, row: &SessionRow) -> io::Result<Vec<Held>> {
    with_store(dir, |store| Ok(store.get_mut(name).into_iter().flatten()
        .filter(|item| item.notice && !item.leaving && !item.parent.replaced_by(row))
        .map(|item| { item.leaving = true; item.clone() }).collect()))
}

/// Avisos já entregues cuja retirada não gravou: marcados como saindo, não entram em mensagem nenhuma, e só a retirada se repete.
static SPENT: Mutex<Vec<(PathBuf, String)>> = Mutex::new(Vec::new());

/// Entregues, saem do arquivo, já ou na volta em que ele gravar (`retry_drops`).
pub(super) fn drop_notices(dir: &Path, ids: &[String]) -> io::Result<()> {
    let done = update(dir, |store| { store.values_mut().for_each(|held| held.retain(|item| !ids.contains(&item.id))); Some(()) });
    let mut spent = SPENT.lock().unwrap_or_else(PoisonError::into_inner);
    spent.retain(|(at, id)| at != dir || !ids.contains(id));
    if done.is_err() { spent.extend(ids.iter().map(|id| (dir.to_owned(), id.clone()))); }
    done.map(|_| ())
}

fn retry_drops(dir: &Path) -> io::Result<()> {
    let ids: Vec<String> = SPENT.lock().unwrap_or_else(PoisonError::into_inner).iter().filter(|(at, _)| at == dir).map(|(_, id)| id.clone()).collect();
    if ids.is_empty() { Ok(()) } else { drop_notices(dir, &ids) }
}

/// Tira o aviso que não apareceu na conversa, para ele entrar já. `Ok(false)` = outra mensagem o levou. O erro é da gravação: o
/// aviso fica como entregue, e entrar já não o dá em dobro.
pub(super) fn withdraw(dir: &Path, id: &str) -> io::Result<bool> {
    take(dir, id, true).or_else(|error| {
        let free = with_store(dir, |store| Ok(store.values_mut().flatten().find(|item| item.id == id && !item.leaving)
            .map(|item| item.leaving = true).is_some()))?;
        if !free { return Ok(false); }
        SPENT.lock().unwrap_or_else(PoisonError::into_inner).push((dir.to_owned(), id.to_owned()));
        Err(error)
    })
}

/// Não entregues, voltam a esperar.
pub(super) fn return_notices(dir: &Path, ids: &[String]) -> io::Result<()> {
    with_store(dir, |store| { store.values_mut().flatten().filter(|item| ids.contains(&item.id)).for_each(|item| item.leaving = false); Ok(()) })
}

/// Põe na espera; `None` = não é o caso. Com recado já à espera, o seguinte entra atrás dele mesmo que o dono tenha respondido.
pub(super) fn park(dir: &Path, parent: &str, held: Held, waits: bool) -> io::Result<Option<String>> {
    update(dir, |store| {
        if !waits && !waiting(store, parent) { return None; }
        let id = held.id.clone();
        store.entry(parent.to_owned()).or_default().push(held);
        Some(id)
    })
}

/// Guarda o recado da filha quando a mãe espera o dono: a resposta do envio e o id dele. `None` = entregue pelo caminho comum.
pub(crate) async fn hold(st: &AppState, parent: &str, text: &str, automatic: bool, counted: bool) -> Option<((StatusCode, Value), String)> {
    let sender = sender(text)?;
    let (waits, identity) = match tokio::time::timeout(crate::locate::LOCATE_TIMEOUT, st.list.find_row(parent)).await {
        // Fora da lista: quem recusa ou encaminha é o caminho comum.
        Ok(Ok(None)) => return None,
        Ok(Ok(Some(row))) => (waits_owner(&row), Parent::of(&row)),
        // Lista indisponível não prova que a mãe está livre: guarda, e a entrega confere quando a lista voltar.
        Ok(Err(_)) | Err(_) => (true, st.list.recent_row(parent, Duration::MAX).as_ref().map(Parent::of).unwrap_or_default()),
    };
    let (dir, name) = (st.hangar_dir.clone(), parent.to_owned());
    let lost = |error: &io::Error| failed(st, parent, "child_hold_store_failed", "o recado da filha não pôde ser guardado e entrou sem esperar o dono", &kind(error));
    if !waits {
        let (dir, name) = (dir.clone(), name.clone());
        match blocking(move || with_store(&dir, |store| Ok(waiting(store, &name)))).await {
            Ok(true) => {}
            Ok(false) => return None,
            Err(error) => { lost(&error); return None; }
        }
    }
    if !from_child(st, parent, text, sender).await { return None; }
    let held = Held { id: random_hex(16), text: text.to_owned(), automatic, parent: identity, counted, notice: false, at: wall_now(), since: 0.0, leaving: false };
    match blocking(move || park(&dir, &name, held, waits)).await {
        Ok(id) => id.map(|id| ((StatusCode::OK, json!({"ok": true, "delivered": false, "steered": false, "native": false, "held": true})), id)),
        Err(error) => { lost(&error); None }
    }
}

/// O id da linha do recado na fila da sessão: o dele, ou o de uma nova tentativa (`operation`).
pub(crate) fn queued_as(rows: &Value, id: &str) -> String {
    let ids = rows.as_array().map(Vec::as_slice).unwrap_or_default().iter().filter(|row| row["desistiu"] != true).filter_map(|row| row["id"].as_str());
    ids.rev().find(|entry| entry.strip_prefix(id).is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))).unwrap_or(id).to_owned()
}

/// Pelo id em qualquer mãe: ela pode ter mudado de nome no meio da entrega. `waiting`: só o que ainda não está saindo.
fn take(dir: &Path, id: &str, waiting: bool) -> io::Result<bool> {
    update(dir, |store| store.values_mut().find_map(|held| {
        let at = held.iter().position(|item| item.id == id && !(waiting && item.leaving))?;
        held.remove(at);
        Some(())
    })).map(|done| done.is_some())
}

/// Marca que o recado está saindo, ou que voltou a esperar. `false` = não está mais guardado.
fn set_leaving(dir: &Path, id: &str, leaving: bool) -> io::Result<bool> {
    with_store(dir, |store| {
        let Some(item) = store.values_mut().flatten().find(|item| item.id == id) else { return Ok(false) };
        item.leaving = leaving;
        Ok(true)
    })
}

/// Tira o recado que perdeu o sentido antes de entrar. `Ok(false)` = não está guardado, ou o arquivo não se lê e o recado pode
/// estar na fila da sessão; `Err("busy")` = está entrando agora, ou o arquivo não gravou: quem cancela tenta de novo.
pub(crate) async fn cancel(st: &AppState, parent: &str, id: &str) -> Result<bool, &'static str> {
    let (dir, id) = (st.hangar_dir.clone(), id.to_owned());
    let done = blocking(move || {
        if let Err(error) = read(&dir) { return Ok(Err(error)); }
        if take(&dir, &id, true)? { return Ok(Ok(Ok(true))); }
        let leaving = with_store(&dir, |store| Ok(store.values().flatten().any(|item| item.id == id)))?;
        Ok(Ok(if leaving { Err("busy") } else { Ok(false) }))
    }).await;
    match done {
        Ok(Ok(answer)) => answer,
        Ok(Err(error)) => {
            failed(st, parent, "child_hold_unreadable", "child-holds.json ilegível; o recado a cancelar foi procurado só na fila", &kind(&error));
            Ok(false)
        }
        Err(error) => {
            failed(st, parent, "child_hold_store_failed", "recado de filha já resolvido segue guardado", &kind(&error));
            Err("busy")
        }
    }
}

/// A mãe fechou de vez. A que mudou de máquina também fecha aqui, e os recados seguem atrás dela.
/// Chamada com o nome ainda reservado, e espera gravar: depois, ele pode ser de outra sessão.
pub(crate) async fn forget(st: &AppState, parent: &str) {
    if moved_to(st, parent).is_some() { return; }
    let (dir, name, diag) = (st.hangar_dir.clone(), parent.to_owned(), st.diag.clone());
    let _ = tokio::task::spawn_blocking(move || drop_all(&dir, &name, &diag, "child_hold_parent_closed")).await;
}

/// Sessão aberta com o nome: só recebe o que era da mesma conversa, retomada.
pub(crate) async fn reused(st: &AppState, name: &str, conversation: Option<String>) {
    let (dir, owned, diag) = (st.hangar_dir.clone(), name.to_owned(), st.diag.clone());
    let reopen = move || {
        let same = |item: &Held| conversation.is_some() && item.parent.conversation == conversation;
        drop_held(&dir, &owned, &diag, "child_hold_name_reused", same);
        let Some(conversation) = &conversation else { return };
        if take_back(&dir, &owned, conversation, wall_now()).is_err() { diag.report(EVENT, &owned, "child_hold_store_failed", "avisos da conversa reaberta não voltaram"); }
    };
    if tokio::task::spawn_blocking(reopen).await.is_err() {
        failed(st, name, "child_hold_store_failed", "recados guardados da sessão antiga podem entrar na nova", "");
    }
}

/// A sessão acabou. O aviso guardado não abriu turno nenhum: espera a conversa ser reaberta.
fn drop_all(dir: &Path, parent: &str, diag: &crate::diag::DiagClient, code: &'static str) {
    if set_aside(dir, parent, wall_now()).is_err() {
        diag.report(EVENT, parent, "child_hold_store_failed", "avisos guardados da sessão que acabou não ficaram para a reabertura");
        return;
    }
    drop_held(dir, parent, diag, code, |_| false);
}

/// Os avisos da conversa reaberta esperam a primeira mensagem, com o prazo contado de agora.
fn take_back(dir: &Path, name: &str, conversation: &str, now: f64) -> io::Result<()> {
    update(dir, |store| {
        let closed = store.get_mut(CLOSED)?;
        closed.retain(|item| now - item.at < CLOSED_KEEP);
        let back: Vec<Held> = closed.extract_if(.., |item| item.parent.conversation.as_deref() == Some(conversation))
            .map(|item| Held { since: now, ..item }).collect();
        if back.is_empty() { return None; }
        store.entry(name.to_owned()).or_default().extend(back);
        Some(())
    }).map(|_| ())
}

fn set_aside(dir: &Path, name: &str, now: f64) -> io::Result<()> {
    update(dir, |store| {
        // O que está saindo segue marcado: entregue ou não, quem o levou o tira daqui ou o devolve pelo id.
        let aside: Vec<Held> = store.get_mut(name)?.extract_if(.., |item| item.notice && item.parent.conversation.is_some()).collect();
        if aside.is_empty() { return None; }
        let closed = store.entry(CLOSED.to_owned()).or_default();
        closed.extend(aside);
        closed.retain(|item| now - item.at < CLOSED_KEEP);
        Some(())
    }).map(|_| ())
}

fn drop_held(dir: &Path, parent: &str, diag: &crate::diag::DiagClient, code: &'static str, keep: impl Fn(&Held) -> bool) {
    let dropped = update(dir, |store| {
        let held = store.get_mut(parent)?;
        let before = held.len();
        held.retain(|item| keep(item));
        (held.len() < before).then_some(before - held.len())
    });
    match dropped {
        Ok(None) => {}
        Ok(Some(lost)) => {
            tracing::warn!(code, session = %parent, count = lost, "groups: a mãe acabou com recados de filha guardados");
            diag.report(EVENT, parent, code, "a sessão acabou com recados de filha guardados, que não foram entregues");
        }
        Err(_) => diag.report(EVENT, parent, "child_hold_store_failed", "recados guardados da sessão que acabou não saíram do arquivo"),
    }
}

fn moved_to(st: &AppState, parent: &str) -> Option<String> { st.state.runtime.get()?.moved_to(parent) }

fn rename(dir: &Path, old: &str, new: &str, pick: impl Fn(&Held) -> bool) -> io::Result<bool> {
    update(dir, |store| {
        let (moved, kept): (Vec<Held>, Vec<Held>) = store.remove(old)?.into_iter().partition(|item| pick(item));
        if moved.is_empty() { return None; }
        store.insert(old.to_owned(), kept);
        store.entry(new.to_owned()).or_default().extend(moved);
        Some(())
    }).map(|done| done.is_some())
}

/// Quem a mãe é agora, nos recados que são dela: o `/clear` seguido de reabrir trocaria os dois sinais e pareceria outra sessão.
fn refresh(dir: &Path, name: &str, now: &Parent) -> io::Result<bool> {
    update(dir, |store| {
        let mut changed = false;
        for item in store.get_mut(name)? {
            let next = item.parent.refreshed(now);
            changed |= next != item.parent;
            item.parent = next;
        }
        changed.then_some(())
    }).map(|done| done.is_some())
}

pub(crate) async fn renamed(st: &AppState, old: &str, new: &str) {
    let (dir, old, to) = (st.hangar_dir.clone(), old.to_owned(), new.to_owned());
    if let Err(error) = blocking(move || rename(&dir, &old, &to, |_| true)).await {
        failed(st, new, "child_hold_store_failed", "recados guardados não seguiram o nome novo da sessão", &kind(&error));
    }
}

pub fn spawn(st: Arc<AppState>) -> JoinHandle<()> {
    tokio::spawn(async move {
        // Pânico não pode deixar os recados presos e calados.
        loop {
            let mut inner = crate::AbortOnDrop(tokio::spawn(run(st.clone())));
            if !matches!(&(&mut inner.0).await, Err(e) if e.is_panic()) { return; }
            failed(&st, "", "child_hold_panicked", "entrega dos recados guardados caiu; recomeça", "");
            tokio::time::sleep(BACKOFF).await;
        }
    })
}

async fn run(st: Arc<AppState>) {
    let mut releaser = Releaser::default();
    loop {
        // Com a lista viva a leitura é de graça; sem ela, cada volta a produz de novo.
        tokio::time::sleep(if releaser.round(&st).await { TICK } else { BACKOFF }).await;
    }
}

#[derive(Debug, PartialEq)]
enum Step { Wait, Deliver, Gone }

/// `doubt`: há quanto tempo a mãe está fora da lista ou sem última resposta lida.
fn step(row: Option<&SessionRow>, doubt: Duration) -> Step {
    match row {
        None if doubt >= GONE => Step::Gone,
        Some(row) if !waits_owner(row) && (!unread(row) || doubt >= UNREAD) => Step::Deliver,
        _ => Step::Wait,
    }
}

/// O nome novo da mãe que perdeu o antigo: a mesma conversa noutra linha.
fn follow(rows: &[SessionRow], parent: &str, held: &[&Held]) -> Option<String> {
    let conversation = held.iter().rev().find_map(|item| item.parent.conversation.as_deref())?;
    rows.iter().find(|row| row.name != parent && sid_of(row).as_deref() == Some(conversation)).map(|row| row.name.clone())
}

/// A mãe abriu outra pergunta desde a volta.
fn waits_again(st: &AppState, parent: &str) -> bool {
    let rows = st.hub.observe().rows().or_else(|| st.list.last_rows());
    rows.is_some_and(|rows| rows.iter().any(|row| row.name == parent && waits_owner(row)))
}

/// Caída, com o Reabrir à espera do dono: fora da lista, mas não acabou.
fn fallen(st: &AppState, parent: &str) -> bool {
    st.list.env().dirs.as_ref().is_some_and(|dirs| crate::session_open::fallen::get(&dirs.home, parent).is_some())
}

fn unread(row: &SessionRow) -> bool { row.state == "idle" && row.last_reply_at.is_none() }

#[derive(Default)]
struct Releaser {
    /// Entregues cuja retirada não gravou: só a retirada se repete.
    sent: HashSet<String>,
    /// Desde quando a mãe está fora da lista (`true`) ou sem última resposta lida.
    doubt: HashMap<String, (Instant, bool)>,
    /// Recusas de cada recado que já tentou entrar e ainda espera.
    refused: HashMap<String, u32>,
    retry_at: HashMap<String, Instant>,
}

impl Releaser {
    /// `false` = a próxima volta pode esperar mais.
    async fn round(&mut self, st: &AppState) -> bool {
        let dir = st.hangar_dir.clone();
        let spent = dir.clone();
        if let Err(error) = blocking(move || retry_drops(&spent)).await {
            failed(st, "", "child_hold_store_failed", "avisos entregues ainda não saíram do arquivo", &kind(&error));
        }
        let mut store = match blocking(move || of_sessions(&dir)).await {
            Ok(store) => store,
            Err(error) => {
                failed(st, "", "child_hold_unreadable", "child-holds.json ilegível; recados de filha parados", &kind(&error));
                return false;
            }
        };
        self.doubt.retain(|parent, _| store.contains_key(parent));
        self.retry_at.retain(|parent, _| store.contains_key(parent));
        self.refused.retain(|id, _| store.values().flatten().any(|item| &item.id == id));
        if store.is_empty() { return true; }
        let live = st.hub.observe().rows();
        let watched = live.is_some();
        if !watched {
            // Ninguém mantém a lista viva: produzi-la a cada volta só para um aviso que ainda espera sairia caro. O da mãe que
            // mudou de máquina segue já, e lá espera a mensagem dela.
            let names: Vec<String> = store.iter().filter(|(name, held)| held.iter().all(|item| item.notice) && moved_to(st, name).is_none())
                .map(|(name, _)| name.clone()).collect();
            for name in names {
                let turn = notice_hold::in_turn(st, &name).await;
                if notice_hold::flush_for(&store[&name], turn, wall_now()).is_none() { store.remove(&name); }
            }
            if store.is_empty() { return false; }
        }
        let rows = match live {
            Some(rows) => rows,
            None => match tokio::time::timeout(crate::locate::LOCATE_TIMEOUT, st.list.snapshot()).await {
                Ok(Ok(produced)) if !produced.facts.unknown => produced.rows,
                _ => {
                    failed(st, "", "child_hold_list_unavailable", "lista indisponível; recados de filha seguem guardados", "");
                    return false;
                }
            },
        };
        for (parent, held) in store {
            let now = Instant::now();
            if self.retry_at.get(&parent).is_some_and(|at| now < *at) { continue; }
            let row = rows.iter().find(|row| row.name == parent);
            let to = match row { Some(_) => None, None => moved_to(st, &parent) };
            if to.is_none() {
                // Com o nome noutra sessão, só os recados da antiga saem daqui.
                let astray: Vec<&Held> = held.iter().filter(|item| row.is_none_or(|row| item.parent.replaced_by(row))).collect();
                if !astray.is_empty() {
                    let current = row.cloned();
                    if let Some(name) = follow(&rows, &parent, &astray) {
                        let (dir, old) = (st.hangar_dir.clone(), parent.clone());
                        if let Err(error) = blocking(move || rename(&dir, &old, &name, |item| current.as_ref().is_none_or(|row| item.parent.replaced_by(row)))).await {
                            failed(st, &parent, "child_hold_store_failed", "recados guardados não seguiram o nome novo da sessão", &kind(&error));
                        }
                        continue;
                    }
                    if let Some(row) = current {
                        let (dir, name, diag) = (st.hangar_dir.clone(), parent, st.diag.clone());
                        let _ = tokio::task::spawn_blocking(move || drop_held(&dir, &name, &diag, "child_hold_name_reused", |item| !item.parent.replaced_by(&row))).await;
                        continue;
                    }
                    if fallen(st, &parent) { self.doubt.remove(&parent); continue; }
                }
                if let Some(now) = row.map(Parent::of).filter(|now| held.iter().any(|item| item.parent.refreshed(now) != item.parent)) {
                    let (dir, name) = (st.hangar_dir.clone(), parent.clone());
                    if let Err(error) = blocking(move || refresh(&dir, &name, &now)).await {
                        failed(st, &parent, "child_hold_store_failed", "a identidade da sessão não foi atualizada nos recados guardados", &kind(&error));
                    }
                }
                let doubt = if row.is_none_or(unread) {
                    let since = self.doubt.entry(parent.clone()).or_insert((now, row.is_none()));
                    if since.1 != row.is_none() { *since = (now, row.is_none()); }
                    now - since.0
                } else {
                    self.doubt.remove(&parent);
                    Duration::ZERO
                };
                match step(row, doubt) {
                    Step::Deliver => {}
                    Step::Wait => {
                        // Respondido pelo terminal, o pedido só se fecharia quando a sessão parasse.
                        if let Some(row) = row.filter(|row| row.state != "idle" && row.owner_ask.is_some()) && !settle_ask(st, row).await {
                            self.retry_at.insert(parent, now + BACKOFF);
                        }
                        continue;
                    }
                    Step::Gone => {
                        let (dir, name, diag) = (st.hangar_dir.clone(), parent, st.diag.clone());
                        let _ = tokio::task::spawn_blocking(move || drop_all(&dir, &name, &diag, "child_hold_parent_gone")).await;
                        continue;
                    }
                }
            }
            // Mudou de máquina: os avisos seguem com o resto, e a de lá os guarda.
            let (notices, held): (Vec<Held>, Vec<Held>) = held.into_iter().partition(|item| item.notice && to.is_none());
            if held.is_empty() {
                // Parada na lista, não há turno: poupa a pergunta ao ator, que se repete enquanto o aviso espera.
                let turn = row.is_some_and(|row| row.state != "idle") && notice_hold::in_turn(st, &parent).await;
                if let Some(why) = notice_hold::flush_for(&notices, turn, wall_now()) && !notice_hold::flush(st, &parent, why).await {
                    self.retry_at.insert(parent, Instant::now() + BACKOFF);
                }
                continue;
            }
            if !self.release(st, &parent, to.as_deref(), held).await { self.retry_at.insert(parent, Instant::now() + BACKOFF); }
        }
        watched
    }

    /// O id do envio: o do próprio recado. Depois de uma tentativa que falhou ganha um fim novo, porque a sessão responde ao id
    /// repetido com a recusa que gravou; o começo é o que o cancelamento procura na fila.
    fn operation(&self, id: &str) -> String { if self.refused.contains_key(id) { format!("{id}-{}", random_hex(4)) } else { id.to_owned() } }

    /// Na ordem; `false` = parou numa falha passageira. `to`: o endereço da mãe que mudou de máquina.
    async fn release(&mut self, st: &AppState, parent: &str, to: Option<&str>, held: Vec<Held>) -> bool {
        for (at, item) in held.into_iter().enumerate() {
            if at > 0 && to.is_none() && waits_again(st, parent) { return true; }
            let dir = st.hangar_dir.clone();
            let store_failed = |error: &io::Error, reason: &'static str| failed(st, parent, "child_hold_store_failed", reason, &kind(error));
            if !self.sent.contains(&item.id) {
                let (mark_dir, id) = (dir.clone(), item.id.clone());
                match blocking(move || set_leaving(&mark_dir, &id, true)).await {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(error) => { store_failed(&error, "recado guardado não pôde ser lido"); return false; }
                }
                let operation = self.operation(&item.id);
                let outcome = deliver(st, parent, to, &item, &operation).await;
                let refusals = if outcome == Outcome::Done { 0 } else {
                    let count = self.refused.entry(item.id.clone()).or_default();
                    *count += u32::from(outcome == Outcome::Refused);
                    *count
                };
                if refusals >= REFUSALS {
                    failed(st, parent, "child_hold_dropped", "recado guardado da filha recusado várias vezes e descartado", "");
                } else if outcome != Outcome::Done {
                    let id = item.id.clone();
                    if let Err(error) = blocking(move || set_leaving(&dir, &id, false)).await { store_failed(&error, "recado que não entrou não voltou a esperar"); }
                    return false;
                }
                self.sent.insert(item.id.clone());
            }
            let id = item.id.clone();
            if let Err(error) = blocking(move || take(&dir, &id, false)).await {
                store_failed(&error, "recado entregue não saiu do arquivo");
                return false;
            }
            self.sent.remove(&item.id);
        }
        true
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum Outcome {
    /// Entrou, ou pode ter entrado: repetir daria o recado em dobro.
    Done,
    /// Mãe ocupada ou fora do ar.
    Busy,
    Refused,
}

async fn deliver(st: &AppState, parent: &str, to: Option<&str>, item: &Held, operation: &str) -> Outcome {
    let Some((server, name)) = to.and_then(|to| to.split_once("::")) else {
        return enter(st, parent, &item.text, item.automatic, item.counted, operation).await;
    };
    let message = MessageContext::automation(st, item.counted);
    let body = json!({"text": with_machine(&item.text, &st.server_id), "delivery": "conversation"});
    outcome(st, parent, link_return::deliver_remote(st, &message, server, name, &body, item.automatic, item.notice).await)
}

/// Põe o texto na sessão desta máquina.
pub(super) async fn enter(st: &AppState, parent: &str, text: &str, automatic: bool, counted: bool, operation: &str) -> Outcome {
    let (status, answer) = MessageContext::automation(st, counted)
        .scope(crate::session_write::input::deliver_held(st, parent, text, automatic, operation)).await;
    outcome(st, parent, if status.is_success() { Sent::Yes } else if answer["uncertain"] == true { Sent::Maybe } else { Sent::No(status, answer) })
}

fn outcome(st: &AppState, parent: &str, sent: Sent) -> Outcome {
    match sent {
        Sent::Yes | Sent::Held => Outcome::Done,
        Sent::Maybe => {
            failed(st, parent, "child_hold_maybe_delivered", "o recado guardado saiu e a confirmação não veio; talvez entregue, não repete", "");
            Outcome::Done
        }
        Sent::No(status, answer) => {
            let code = answer["detail"]["code"].as_str().unwrap_or("child_hold_refused");
            failed(st, parent, code, "recado guardado ainda não entrou", status.as_str());
            if link_return::transient(status) { Outcome::Busy } else { Outcome::Refused }
        }
    }
}

/// A filha desta máquina, vista de outra, assina com o endereço completo.
fn with_machine(text: &str, server: &str) -> String {
    match sender(text) {
        Some(name) if !name.contains("::") && !server.is_empty() => text.replacen(&format!(" {name}]"), &format!(" {server}::{name}]"), 1),
        _ => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(id: &str) -> Held { Held { id: id.into(), text: format!("[de: filha] {id}"), automatic: true, counted: true, notice: false, at: 0.0, since: 0.0, leaving: false,
        parent: Parent { provider: "claude".into(), conversation: Some("c1".into()), life: Some("k:1".into()) } } }
    fn row(jsonl: &str, life: &str) -> SessionRow {
        serde_json::from_value(json!({"name": "mae", "provider": "claude", "state": "idle", "jsonl": jsonl, "lifecycle_id": life})).unwrap()
    }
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
    fn a_delivered_notice_still_in_the_file_only_repeats_the_removal() {
        let dir = tempfile::tempdir().unwrap();
        for id in ["n1", "n2", "n3", "n4"] { park(dir.path(), "mae", Held { notice: true, ..held(id) }, true).unwrap(); }
        assert!(withdraw(dir.path(), "n3").unwrap(), "sem a nota, entra já");
        take_notices(dir.path(), "mae", &row("/p/c1.jsonl", "k:1")).unwrap();
        assert!(!withdraw(dir.path(), "n4").unwrap(), "outra mensagem o leva");
        return_notices(dir.path(), &["n2".into()]).unwrap();
        // Uma pasta no lugar do arquivo recusa a gravação.
        std::fs::remove_file(path(dir.path())).unwrap();
        std::fs::create_dir(path(dir.path())).unwrap();
        assert!(drop_notices(dir.path(), &["n1".into(), "n4".into()]).is_err());
        assert!(withdraw(dir.path(), "n2").is_err());
        assert!(retry_drops(dir.path()).is_err());
        assert!(!has_notices(dir.path(), "mae").unwrap(), "nenhum entra em outra mensagem");
        std::fs::remove_dir(path(dir.path())).unwrap();
        set_aside(dir.path(), "mae", 1.0).unwrap();
        take_back(dir.path(), "mae", "c1", 1.0).unwrap();
        assert!(!has_notices(dir.path(), "mae").unwrap(), "nem com a conversa fechada e reaberta antes da retirada");
        retry_drops(dir.path()).unwrap();
        assert!(load(dir.path()).unwrap().is_empty(), "o disco voltou, e a retirada se completou");
    }

    #[test]
    fn a_notice_waits_beside_the_messages_and_leaves_with_the_next_one() {
        let dir = tempfile::tempdir().unwrap();
        let notice = |id: &str| Held { notice: true, ..held(id) };
        for id in ["n1", "n2"] { park(dir.path(), "mae", notice(id), true).unwrap(); }
        assert_eq!(park(dir.path(), "mae", held("a"), false).unwrap(), None, "o aviso não segura o recado de verdade");
        let taken = |dir: &Path| take_notices(dir, "mae", &row("/p/c1.jsonl", "k:1")).unwrap().into_iter().map(|item| item.id).collect::<Vec<_>>();
        let ids_out = taken(dir.path());
        assert_eq!(ids_out, ["n1", "n2"], "na ordem de chegada");
        assert!(taken(dir.path()).is_empty(), "outra mensagem ao mesmo tempo não os leva de novo");
        park(dir.path(), "homonima", notice("n3"), true).unwrap();
        assert!(take_notices(dir.path(), "homonima", &row("/p/c9.jsonl", "k:9")).unwrap().is_empty(), "são da sessão que teve o nome antes");
        drop_notices(dir.path(), &["n3".into()]).unwrap();
        return_notices(dir.path(), &ids_out).unwrap();
        assert_eq!(taken(dir.path()), ids_out, "recusada a mensagem, voltam a esperar");
        drop_notices(dir.path(), &ids_out).unwrap();
        assert!(load(dir.path()).unwrap().is_empty());
    }

    #[test]
    fn notices_survive_the_close_and_come_back_with_the_conversation() {
        let dir = tempfile::tempdir().unwrap();
        let diag = crate::diag::DiagClient::new();
        let now = wall_now();
        park(dir.path(), "mae", Held { notice: true, at: now, ..held("n") }, true).unwrap();
        park(dir.path(), "mae", held("a"), true).unwrap();
        drop_all(dir.path(), "mae", &diag, "child_hold_parent_closed");
        assert!(ids(dir.path(), "mae").is_empty());
        assert_eq!(ids(dir.path(), CLOSED), ["n"]);
        assert!(of_sessions(dir.path()).unwrap().is_empty(), "conversa fechada não é sessão");
        take_back(dir.path(), "outra", "c2", now).unwrap();
        assert!(ids(dir.path(), "outra").is_empty(), "só a mesma conversa os recebe");
        take_back(dir.path(), "reaberta", "c1", now).unwrap();
        assert_eq!(read(dir.path()).unwrap()["reaberta"].iter().map(|item| (item.id.as_str(), item.since)).collect::<Vec<_>>(), [("n", now)]);
        park(dir.path(), "velha", Held { notice: true, ..held("velho") }, true).unwrap();
        set_aside(dir.path(), "velha", CLOSED_KEEP + 1.0).unwrap();
        assert!(ids(dir.path(), CLOSED).is_empty(), "passado o prazo, some");
    }

    #[test]
    fn a_cancelled_or_delivered_message_leaves_and_frees_the_parent() {
        let dir = tempfile::tempdir().unwrap();
        for id in ["a", "b"] { park(dir.path(), "mae", held(id), true).unwrap(); }
        assert!(take(dir.path(), "a", true).unwrap());
        assert!(!take(dir.path(), "a", true).unwrap());
        assert_eq!(ids(dir.path(), "mae"), ["b"]);
        assert!(set_leaving(dir.path(), "b", true).unwrap());
        assert!(!take(dir.path(), "b", true).unwrap(), "o que já está entrando não se cancela");
        assert!(take(dir.path(), "b", false).unwrap());
        assert!(!set_leaving(dir.path(), "b", true).unwrap());
        assert_eq!(park(dir.path(), "mae", held("c"), false).unwrap(), None, "vazia, a próxima entra direto");
    }

    #[test]
    fn an_unreadable_file_is_an_error_and_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(path(dir.path()), "quebrado").unwrap();
        assert!(park(dir.path(), "mae", held("a"), true).is_err());
        assert_eq!(std::fs::read_to_string(path(dir.path())).unwrap(), "quebrado");
    }

    #[tokio::test]
    async fn an_unreadable_file_does_not_block_the_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = AppState::new(crate::config::Config { listen: "127.0.0.1:0".parse().unwrap(), internal_secret: "fixture".into(),
            auth_token: "fixture".into(), log_path: None, trusted: crate::auth::TrustedHosts::parse("127.0.0.1") });
        st.hangar_dir = dir.path().to_owned();
        std::fs::write(path(dir.path()), "quebrado").unwrap();
        assert_eq!(cancel(&st, "mae", "a").await, Ok(false), "o recado ainda é procurado na fila");
        std::fs::remove_file(path(dir.path())).unwrap();
        park(dir.path(), "mae", held("a"), true).unwrap();
        set_leaving(dir.path(), "a", true).unwrap();
        assert_eq!(cancel(&st, "mae", "a").await, Err("busy"));
        set_leaving(dir.path(), "a", false).unwrap();
        assert_eq!(cancel(&st, "mae", "a").await, Ok(true));
    }

    #[test]
    fn follows_the_parent_renamed_outside_hangar() {
        let dir = tempfile::tempdir().unwrap();
        let row = |name: &str, jsonl: &str| -> SessionRow { serde_json::from_value(json!({"name": name, "provider": "claude", "state": "idle", "jsonl": jsonl})).unwrap() };
        park(dir.path(), "mae", held("a"), true).unwrap();
        let store = read(dir.path()).unwrap();
        let held_now: Vec<&Held> = store["mae"].iter().collect();
        assert_eq!(follow(&[row("x", "/p/c2.jsonl")], "mae", &held_now), None);
        assert_eq!(follow(&[row("mae", "/p/c1.jsonl")], "mae", &held_now), None, "o próprio nome não é nome novo");
        assert_eq!(follow(&[row("x", "/p/c2.jsonl"), row("nova", "/p/c1.jsonl")], "mae", &held_now).as_deref(), Some("nova"));
        park(dir.path(), "mae", held("b"), true).unwrap();
        assert!(rename(dir.path(), "mae", "nova", |item| item.id == "a").unwrap());
        assert_eq!((ids(dir.path(), "mae"), ids(dir.path(), "nova")), (vec!["b".to_owned()], vec!["a".to_owned()]));
    }

    #[test]
    fn a_failed_try_is_repeated_under_another_id() {
        let mut releaser = Releaser::default();
        assert_eq!(releaser.operation("a"), "a");
        releaser.refused.insert("a".into(), 0);
        let again = releaser.operation("a");
        assert_ne!(again, "a");
        assert_eq!(queued_as(&json!([{"id": "a", "desistiu": true}, {"id": "ab"}, {"id": again}]), "a"), again, "o cancelamento acha a linha da nova tentativa");
        assert_eq!(queued_as(&json!([{"id": "ab"}]), "a"), "a");
        assert_eq!(releaser.operation("b"), "b");
    }

    #[test]
    fn only_another_session_with_the_name_replaces_the_parent() {
        let replaced = |provider: &str, jsonl: Option<&str>, life: Option<&str>| {
            let row: SessionRow = serde_json::from_value(json!({"name": "mae", "provider": provider, "state": "idle", "jsonl": jsonl, "lifecycle_id": life})).unwrap();
            held("a").parent.replaced_by(&row)
        };
        assert!(replaced("claude", Some("/p/c2.jsonl"), Some("k:2")));
        assert!(!replaced("claude", Some("/p/c2.jsonl"), Some("k:1")), "/clear");
        assert!(!replaced("claude", Some("/p/c1.jsonl"), Some("k:2")), "reaberta");
        assert!(!replaced("codex", Some("/p/c2.jsonl"), Some("k:2")), "troca de agente");
        assert!(!replaced("claude", None, Some("k:2")), "conversa ainda desconhecida");
    }

    #[test]
    fn a_clear_followed_by_a_reopen_is_still_the_same_parent() {
        let dir = tempfile::tempdir().unwrap();
        park(dir.path(), "mae", held("a"), true).unwrap();
        assert!(refresh(dir.path(), "mae", &Parent::of(&row("/p/c2.jsonl", "k:1"))).unwrap());
        assert!(!refresh(dir.path(), "mae", &Parent::of(&row("/p/c2.jsonl", "k:1"))).unwrap(), "sem mudança, nada é gravado");
        assert!(!read(dir.path()).unwrap()["mae"][0].parent.replaced_by(&row("/p/c2.jsonl", "k:2")));
    }

    #[test]
    fn a_reopened_conversation_keeps_its_messages_and_a_new_one_does_not_inherit() {
        let dir = tempfile::tempdir().unwrap();
        for id in ["a", "b"] { park(dir.path(), "mae", held(id), true).unwrap(); }
        let diag = crate::diag::DiagClient::new();
        drop_held(dir.path(), "mae", &diag, "child_hold_name_reused", |item| item.parent.conversation.as_deref() == Some("c1"));
        assert_eq!(ids(dir.path(), "mae"), ["a", "b"]);
        drop_held(dir.path(), "mae", &diag, "child_hold_name_reused", |item| item.parent.conversation.as_deref() == Some("c2"));
        assert!(ids(dir.path(), "mae").is_empty());
    }

    #[test]
    fn delivers_only_with_proof_that_the_wait_ended() {
        let row = |extra: Value| -> SessionRow {
            let mut row = json!({"name": "mae", "provider": "claude", "state": "idle"});
            row.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            serde_json::from_value(row).unwrap()
        };
        let after = |extra: Value, doubt: Duration| step(Some(&row(extra)), doubt);
        assert_eq!(after(json!({"awaiting_reply": true, "last_reply_at": 1.0}), GONE), Step::Wait);
        assert_eq!(after(json!({"state": "working", "owner_ask": {"reason": "Aprova?", "at": 1.0}}), GONE), Step::Wait);
        assert_eq!(after(json!({"last_reply_at": 1.0}), Duration::ZERO), Step::Deliver);
        assert_eq!(after(json!({"state": "working"}), Duration::ZERO), Step::Deliver);
        assert_eq!(after(json!({}), Duration::ZERO), Step::Wait, "sem a resposta lida, a marca apagada não prova nada");
        assert_eq!(after(json!({}), UNREAD), Step::Deliver);
        assert_eq!((step(None, UNREAD), step(None, GONE)), (Step::Wait, Step::Gone));
    }

    #[test]
    fn reads_the_sender_of_messages_and_group_notices() {
        assert_eq!(sender("[de: filha] pronto"), Some("filha"));
        assert_eq!(sender("[grupo: casa::filha] marco"), Some("casa::filha"));
        for text in ["oi", "[painel: aviso] x", "[de fora: ana] x"] { assert_eq!(sender(text), None, "{text}"); }
        assert_eq!(with_machine("[de: filha] a filha acabou", "casa"), "[de: casa::filha] a filha acabou");
        assert_eq!(with_machine("[de: de] ok", "casa"), "[de: casa::de] ok");
        assert_eq!(with_machine("[de: vps::filha] ok", "casa"), "[de: vps::filha] ok");
    }
}
