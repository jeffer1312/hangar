//! O pedido que a sessão abre ao dono pelo `notify_owner`. Fica em `~/.hangar/owner-asks.json` até o dono escrever na sessão,
//! dispensar ou ela dizer que resolveu: recado de filha não o apaga. O Hangar nunca o abre nem pergunta à sessão por conta própria.
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use hangar_api::chat::{ChatEvent, ChatKind};
use hangar_api::session::{OwnerAsk, SessionRow};
use hangar_delegation::coord_marker;
use serde::{Deserialize, Serialize};

use crate::routes::AppState;
use crate::transcript::Provider;

const HISTORY_LIMIT: usize = 200;
/// Para achar a última mensagem de uma pessoa num turno longo; a leitura tem o teto de bytes da lista.
const PERSON_LIMIT: usize = 50_000;
/// Escritas de convidado lembradas por sessão, e por quanto tempo: a fila pode segurar uma mensagem por horas.
const GUEST_KEEP: usize = 40;
const GUEST_SECS: f64 = 24.0 * 3600.0;
/// O começo do texto que identifica a mensagem do convidado na conversa.
const GUEST_CHARS: usize = 500;
/// A conversa pode guardar a hora sem os milissegundos.
const CLOCK_SLACK: f64 = 1.0;

/// Mensagem que versões antigas mandavam à sessão parada; as conversas gravadas ainda a trazem.
const CHECK_PREFIX: &str = "[painel: parada]";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Ask {
    name: String,
    reason: String,
    at: f64,
    /// A resposta que a sessão sugeriu.
    #[serde(default, skip_serializing_if = "Vec::is_empty")] replies: Vec<String>,
    /// A última vez que a sessão o declarou; repetir com ele aberto não muda `at`.
    #[serde(default)] declared: f64,
    /// Até que hora da conversa as mensagens de pessoas já foram conferidas, e quantas delas são dessa mesma hora.
    #[serde(default)] read: (f64, usize),
}

/// Escrita que não é do dono (convidado, loop, tarefa agendada), à espera da mensagem dela na conversa, que não diz o autor. Sem
/// `text` vale por qualquer mensagem.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct GuestMark { at: f64, text: Option<String> }

/// Mensagem de uma pessoa na conversa, com as formas em que o texto dela aparece.
struct Person {
    at: f64,
    said: Vec<String>,
    /// Entradas que o Claude juntou nela e que nenhuma anotação usou.
    entries: usize,
    guest: bool,
}

impl Person {
    /// A anotação é desta mensagem. O texto usado sai dela: um lote da fila responde por várias anotações, uma vez cada. Linhas
    /// inteiras: "sim" não casa com "sim, pode".
    fn claim(&mut self, text: Option<&str>) -> bool {
        let found = match text {
            None => self.entries > 0,
            Some(text) => {
                let wanted = format!("\n{text}{}", if text.chars().count() < GUEST_CHARS { "\n" } else { "" });
                let found = self.said.iter().any(|form| form.contains(&wanted));
                if found { for form in &mut self.said { *form = form.replacen(&wanted, "\n", 1); } }
                found
            }
        };
        if found {
            self.guest = true;
            self.entries = self.entries.saturating_sub(1);
        }
        found
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind { NeedsYou, Done, Resolved }

/// Por conversa; `guests`, pelo nome da sessão.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Store {
    asks: BTreeMap<String, Ask>,
    guests: BTreeMap<String, Vec<GuestMark>>,
    /// A hora da resposta que estava na tela quando o dono tocou no X: as opções em letras dela não voltam a marcar a sessão.
    dismissed: BTreeMap<String, f64>,
}

/// O que está gravado, por home: a lista consulta a cada rodada, e só este processo escreve.
static STORES: Mutex<BTreeMap<PathBuf, Store>> = Mutex::new(BTreeMap::new());

fn path(home: &Path) -> PathBuf { home.join(".hangar").join("owner-asks.json") }

/// Arquivo ausente = nenhuma pendência; ilegível é erro, para uma pendência nunca sumir calada.
fn load(home: &Path) -> io::Result<Store> {
    match crate::runtime::queue::read_replaced(&path(home)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Store::default()),
        Err(e) => Err(e),
    }
}

fn with_store<T>(home: &Path, run: impl FnOnce(&mut Store) -> io::Result<T>) -> io::Result<T> {
    let mut all = STORES.lock().unwrap_or_else(|e| e.into_inner());
    if !all.contains_key(home) { all.insert(home.to_owned(), load(home)?); }
    run(all.get_mut(home).ok_or_else(|| io::Error::other("pendências sem carga"))?)
}

#[cfg(test)]
fn read(home: &Path) -> io::Result<Store> { with_store(home, |store| Ok(store.clone())) }

/// `change` diz se mexeu; sem mudança, nada é gravado, e sem gravar nada muda na memória.
fn update(home: &Path, change: impl FnOnce(&mut Store) -> bool) -> io::Result<bool> {
    with_store(home, |store| {
        let mut next = store.clone();
        if !change(&mut next) { return Ok(false); }
        let file = path(home);
        std::fs::create_dir_all(file.parent().ok_or_else(|| io::Error::other("pasta ausente"))?)?;
        crate::runtime::queue::atomic_write(&file, &serde_json::to_vec(&next)?)?;
        *store = next;
        Ok(true)
    })
}

/// Abre a pendência. O mesmo pedido repetido guarda a hora; outro texto é outro pedido, que um X atrasado não dispensa.
fn open(home: &Path, sid: &str, name: &str, reason: &str, replies: Vec<String>, now: f64) -> io::Result<bool> {
    update(home, |store| {
        let (at, read) = store.asks.get(sid).map_or((now, (0.0, 0)), |ask| (if ask.reason == reason { ask.at } else { now }, ask.read));
        let ask = Ask { name: name.to_owned(), reason: reason.to_owned(), at, replies, declared: now, read };
        store.asks.insert(sid.to_owned(), ask);
        true
    })
}

fn close(home: &Path, sid: &str) -> io::Result<bool> { update(home, |store| store.asks.remove(sid).is_some()) }

/// Só o pedido que o dono viu: `at` é o da linha. `replies`: a hora da última resposta de cada conversa da lista.
fn dismiss_named(home: &Path, name: &str, at: f64, replies: &BTreeMap<String, f64>) -> io::Result<bool> {
    update(home, |store| {
        let gone: Vec<String> = store.asks.iter().filter(|(_, ask)| ask.name == name && same_time(ask.at, at)).map(|(sid, _)| sid.clone()).collect();
        for sid in &gone {
            store.asks.remove(sid);
            if let Some(reply_at) = replies.get(sid) { store.dismissed.insert(sid.clone(), *reply_at); }
        }
        if !gone.is_empty() { store.dismissed.retain(|sid, _| replies.contains_key(sid)); }
        !gone.is_empty()
    })
}

/// Com folga para o arredondamento do JSON.
fn same_time(a: f64, b: f64) -> bool { (a - b).abs() < 0.001 }

/// Fecha o pedido quando sobra, depois dele, mensagem de pessoa que nenhum convidado escreveu. `start`: onde a conversa lida
/// começa; o Enter de antes dela ficou na anterior ao `/clear`.
fn close_answered(home: &Path, sid: &str, name: &str, people: Vec<Person>, start: f64) -> io::Result<bool> {
    let mut closed = false;
    update(home, |store| {
        let Some(ask) = store.asks.get_mut(sid) else { return false };
        let (read, mut tied) = ask.read;
        let mut fresh: Vec<Person> = people.into_iter().filter(|person| person.at >= read).collect();
        fresh.retain(|person| {
            let seen = person.at == read && tied > 0;
            if seen { tied -= 1; }
            !seen
        });
        let Some(last) = fresh.iter().map(|person| person.at).reduce(f64::max) else { return false };
        if let Some(marks) = store.guests.get_mut(name) {
            // Os textos primeiro: o Enter, que vale por qualquer mensagem, fica com o que sobrar.
            marks.sort_by_key(|mark| mark.text.is_none());
            marks.retain(|mark| {
                if mark.text.is_none() && mark.at + CLOCK_SLACK < start { return false; }
                let window = mark.at - CLOCK_SLACK..mark.at + GUEST_SECS;
                !fresh.iter_mut().any(|person| window.contains(&person.at) && person.claim(mark.text.as_deref()))
            });
            marks.sort_by(|a, b| a.at.total_cmp(&b.at));
            if marks.is_empty() { store.guests.remove(name); }
        }
        closed = fresh.iter().any(|person| !person.guest && person.at > ask.at);
        if closed { store.asks.remove(sid); } else {
            let same = fresh.iter().filter(|person| person.at == last).count();
            ask.read = (last, if last == read { ask.read.1 + same } else { same });
        }
        true
    })?;
    Ok(closed)
}

/// Sem o que muda entre o texto enviado e o da conversa: barra invertida, controle, espaço repetido e linha vazia.
fn plain(text: &str) -> String {
    let kept: String = text.replace('\r', "\n").chars().filter(|c| *c != '\\' && (!c.is_control() || matches!(c, '\n' | '\t'))).collect();
    kept.lines().map(|line| line.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|line| !line.is_empty()).collect::<Vec<_>>().join("\n")
}

fn people_of(events: &[(f64, ChatEvent)]) -> Vec<Person> {
    use crate::transcript::history::chaves_de_commit;
    events.iter().filter(|(_, ev)| ev.kind == ChatKind::UserMsg).filter_map(|(at, ev)| {
        let text = ev.text.as_deref().filter(|text| crate::auto_continue::is_person(text))?;
        let text = &crate::transcript::strip_meta_blocks(text);
        let forms = chaves_de_commit(text).into_iter().chain(ev.commit_blocks.iter().flatten().flat_map(|block| chaves_de_commit(block)));
        Some(Person { at: *at, said: forms.map(|form| format!("\n{}\n", plain(&form))).collect(),
            entries: ev.commit_blocks.as_ref().map_or(1, Vec::len), guest: false })
    }).collect()
}

fn note_guest(home: &Path, name: &str, new: Vec<GuestMark>) -> io::Result<bool> {
    let Some(now) = new.last().map(|mark| mark.at) else { return Ok(false) };
    update(home, |store| {
        store.guests.retain(|_, marks| { marks.retain(|old| now - old.at < GUEST_SECS); !marks.is_empty() });
        let marks = store.guests.entry(name.to_owned()).or_default();
        marks.extend(new);
        // Um limite para cada tipo: Enter repetido não tira o texto que ainda está na fila, nem o contrário.
        for typed in [false, true] {
            let mut over = marks.iter().filter(|mark| mark.text.is_none() == typed).count().saturating_sub(GUEST_KEEP);
            marks.retain(|mark| {
                let old = over > 0 && mark.text.is_none() == typed;
                if old { over -= 1; }
                !old
            });
        }
        true
    })
}

/// Fecha o que a sessão `name` declarou até `until`. O pedido repetido depois disso é outro, com a data dele.
fn close_named(home: &Path, name: &str, until: f64) -> io::Result<bool> {
    update(home, |store| {
        let before = store.asks.len();
        store.asks.retain(|_, ask| ask.name != name || ask.declared > until);
        let mut renewed = false;
        for ask in store.asks.values_mut().filter(|ask| ask.name == name && ask.at <= until) {
            ask.at = ask.declared;
            renewed = true;
        }
        renewed || store.asks.len() != before
    })
}

pub(crate) fn sid_of(row: &SessionRow) -> Option<String> { row.jsonl.as_deref().filter(|j| !j.is_empty()).map(crate::locate::session_key) }

/// Põe a pendência na linha: quem espera o dono fica marcado, com o pedido no lugar da última resposta. A linha que
/// trabalha leva o pedido sem a sugestão, que só aparece na parada.
pub(crate) fn fill_rows(home: &Path, rows: &mut [SessionRow], diag: &crate::diag::DiagClient) {
    let current = with_store(home, |store| {
        // Renomeada fora do Hangar, a sessão ainda é a do pedido: o X e a mensagem do dono o procuram pelo nome.
        if !store.asks.is_empty() {
            for row in rows.iter() {
                if let Some(ask) = sid_of(row).and_then(|sid| store.asks.get_mut(&sid)) && ask.name != row.name { ask.name.clone_from(&row.name); }
            }
        }
        Ok((store.asks.clone(), store.dismissed.clone()))
    });
    let (asks, dismissed) = match current {
        Ok(current) => current,
        Err(e) => {
            if crate::warn_limit::allow(None, "owner_ask_unreadable") {
                tracing::warn!(code = "owner_ask_unreadable", kind = ?e.kind(), "pendências do dono ilegíveis");
                diag.report("rust.owner_ask", "list", "owner_ask_unreadable", "pendências do dono ilegíveis");
            }
            return;
        }
    };
    if asks.is_empty() && dismissed.is_empty() { return; }
    for row in rows {
        let Some(sid) = sid_of(row) else { continue };
        if dismissed.get(&sid).zip(row.last_reply_at).is_some_and(|(seen, at)| same_time(*seen, at)) { row.awaiting_reply = false; }
        let Some(ask) = asks.get(&sid) else { continue };
        // A sugestão só entra com a resposta final escrita, e sem opções em letras nela, que já têm botões na conversa. A gravada por
        // versão anterior ainda não passou pelo filtro.
        let replies = if row.state == "idle" && !row.lettered_options { crate::scheduled_tasks::watch::clean_replies(&ask.replies).unwrap_or_default() } else { Vec::new() };
        row.owner_ask = Some(OwnerAsk { reason: ask.reason.clone(), at: ask.at, replies, behind: (row.last_reply.clone(), row.awaiting_reply) });
        if row.state == "idle" {
            row.awaiting_reply = true;
            row.last_reply = Some(crate::scheduled_tasks::watch::one_line(&ask.reason));
        }
    }
}

/// A sessão espera o dono: opções em letras ou pedido aberto.
pub(crate) fn waits_owner(row: &SessionRow) -> bool { row.awaiting_reply || row.owner_ask.is_some() }

/// O dono dispensou o pedido que esta mesma resposta cobria. Sem conseguir ler, vale como dispensado: quem pergunta quer calar.
pub(crate) fn dismissed(home: &Path, row: &SessionRow) -> bool {
    let Some((sid, at)) = sid_of(row).zip(row.last_reply_at) else { return false };
    with_store(home, |store| Ok(store.dismissed.get(&sid).is_some_and(|seen| same_time(*seen, at)))).unwrap_or(true)
}

/// A linha como o convidado a vê: o pedido é ao dono, e a resposta que ele cobria volta.
pub(crate) fn hide(row: &mut SessionRow) {
    if let Some(ask) = row.owner_ask.take() { (row.last_reply, row.awaiting_reply) = ask.behind; }
}

async fn stored<T: Send + 'static>(st: &AppState, name: &str, run: impl FnOnce(&Path) -> io::Result<T> + Send + 'static) -> Option<T> {
    let home = st.accounts.env.home.clone();
    let done = tokio::task::spawn_blocking(move || run(&home)).await;
    if !matches!(done, Ok(Ok(_))) { store_failed(&st.diag, name); }
    done.ok()?.ok()
}

fn store_failed(diag: &crate::diag::DiagClient, name: &str) {
    diag.report("rust.owner_ask", name, "owner_ask_store_failed", "pendência do dono não gravou");
}

fn in_background(st: &AppState, change: impl FnOnce(&Path) -> io::Result<bool> + Send + 'static) {
    let (home, list, diag) = (st.accounts.env.home.clone(), st.list.clone(), st.diag.clone());
    tokio::task::spawn_blocking(move || match change(&home) {
        Ok(true) => list.invalidate(),
        Ok(false) => {}
        Err(_) => store_failed(&diag, "session"),
    });
}

/// A pessoa respondeu na sessão: a pendência dela acaba. Espera gravar, para o pedido que a sessão abrir em seguida ser outro.
/// `sent_at`: a hora de antes da entrega, porque a sessão pode abrir outro pedido antes de ela voltar.
pub(crate) async fn answered(st: &Arc<AppState>, name: &str, sent_at: f64) {
    let session = name.to_owned();
    if stored(st, name, move |home| close_named(home, &session, sent_at)).await == Some(true) { st.list.invalidate(); }
}

/// O dono tirou o pedido da tela sem responder. `false` quando não gravou.
pub(crate) async fn dismiss(st: &AppState, name: &str, at: f64) -> bool {
    let session = name.to_owned();
    let replies: BTreeMap<String, f64> = st.list.last_rows().map(|rows| rows.iter().filter_map(|row| Some((sid_of(row)?, row.last_reply_at?))).collect()).unwrap_or_default();
    let done = stored(st, name, move |home| dismiss_named(home, &session, at, &replies)).await;
    if done == Some(true) { st.list.invalidate(); }
    done.is_some()
}

/// O que entrou na sessão às `at` não é do dono: a mensagem não responde ao pedido dele. Grava antes da entrega, porque a
/// conversa a recebe sem autor. Sem `text`: o servidor não sabe o texto que vai aparecer.
pub(crate) async fn guest_wrote(st: &AppState, name: &str, text: Option<&str>, at: f64) {
    if text.is_some_and(|text| !crate::auto_continue::is_person(text)) { return; }
    if text.is_some_and(|text| text.trim().is_empty()) { return; }
    // Só o anexo: cada agente mostra o marcador de um jeito.
    let text = text.map(|text| plain(&crate::transcript::history::strip_attach(&crate::transcript::strip_meta_blocks(text))).chars().take(GUEST_CHARS).collect::<String>()).filter(|text| !text.is_empty());
    let session = name.to_owned();
    stored(st, name, move |home| note_guest(home, &session, vec![GuestMark { at, text }])).await;
}

/// A escrita anotada às `at` com certeza não virou mensagem.
pub(crate) async fn guest_unwrote(st: &AppState, name: &str, at: f64) {
    let session = name.to_owned();
    stored(st, name, move |home| update(home, |store| {
        let Some(marks) = store.guests.get_mut(&session) else { return false };
        let before = marks.len();
        marks.retain(|mark| mark.at != at);
        marks.len() != before
    })).await;
}

/// Teclas do terminal que podem enviar uma mensagem.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Typed { pub(crate) enter: usize, pub(crate) alt_enter: usize, pub(crate) tab: usize }

/// O convidado escreveu no terminal. O Enter pode ser a mensagem dele, que o servidor não lê; põem-na na fila também o Tab
/// no Codex e o Alt+Enter no Pi e no omp.
pub(crate) async fn guest_typed(st: &AppState, name: &str, typed: Typed) {
    crate::telemetry_hooks::terminal::guest_input(name);
    let provider = match st.state.runtime.get() {
        Some(runtime) if typed.tab + typed.alt_enter > 0 => runtime.writable(name).await.map(|target| target.provider),
        _ => None,
    };
    let queued = match provider.as_deref() {
        Some("codex") => typed.tab,
        Some("pi" | "omp") => typed.alt_enter,
        _ => 0,
    };
    let sent = (typed.enter + queued).min(GUEST_KEEP);
    if sent == 0 { return; }
    let (session, at) = (name.to_owned(), crate::state::monitor::wall_now());
    stored(st, name, move |home| note_guest(home, &session, vec![GuestMark { at, text: None }; sent])).await;
}

/// A sessão fechou de vez.
pub(crate) fn forget(st: &AppState, name: &str) {
    let name = name.to_owned();
    in_background(st, move |home| {
        update(home, |store| store.guests.remove(&name).is_some())?;
        close_named(home, &name, f64::INFINITY)
    });
}

pub(crate) fn renamed(st: &AppState, old: &str, new: &str) {
    let (old, new) = (old.to_owned(), new.to_owned());
    in_background(st, move |home| update(home, |store| {
        let mut changed = false;
        for ask in store.asks.values_mut().filter(|ask| ask.name == old) { ask.name.clone_from(&new); changed = true; }
        if let Some(marks) = store.guests.remove(&old) { store.guests.entry(new.clone()).or_default().extend(marks); changed = true; }
        changed
    }));
}

/// O `kind` do `notify_owner`: marca ou desmarca a sessão, sem aviso no celular nem na tela.
pub(crate) async fn declare(st: &Arc<AppState>, row: &SessionRow, kind: Kind, reason: Option<String>, replies: Vec<String>) -> Result<(), &'static str> {
    let sid = sid_of(row).ok_or("owner_ask_without_conversation")?;
    if kind != Kind::Resolved && reason.is_none() { return Err("owner_ask_without_reason"); }
    // Respondido pelo terminal no mesmo turno, o pedido anterior acaba aqui, e este é outro.
    if kind == Kind::NeedsYou { settle_ask(st, row).await; }
    let now = crate::state::monitor::wall_now();
    let (name, text) = (row.name.clone(), reason.unwrap_or_default());
    stored(st, &row.name, move |home| match kind {
        Kind::NeedsYou => open(home, &sid, &name, &text, replies, now),
        Kind::Done | Kind::Resolved => close(home, &sid),
    }).await.ok_or("owner_ask_store_failed")?;
    st.list.invalidate();
    Ok(())
}

async fn read_events<T: Send + 'static>(row: &SessionRow, limit: usize, of: fn(&[(f64, ChatEvent)]) -> T) -> Option<T> {
    let (provider, jsonl) = (Provider::parse(&row.provider)?, PathBuf::from(row.jsonl.as_deref()?));
    tokio::task::spawn_blocking(move || {
        Some(of(&crate::list::reply::tail_events(provider, &jsonl, None, limit).ok()?))
    }).await.ok().flatten()
}

/// Fecha a pendência que o dono respondeu pelo terminal, fora do `/input`; a mensagem de convidado não conta. `true`
/// quando fechou: a linha lida antes ainda traz o pedido.
pub(crate) async fn settle_ask(st: &AppState, row: &SessionRow) -> bool {
    let Some(sid) = sid_of(row) else { return false };
    let found = with_store(&st.accounts.env.home, |store| Ok(store.asks.get(&sid).map(|ask| {
        let marks = store.guests.get(&row.name);
        let oldest = marks.into_iter().flatten().map(|mark| mark.at - CLOCK_SLACK).fold(ask.at, f64::min);
        (marks.is_some(), if ask.read.0 > 0.0 { ask.read.0 } else { oldest })
    })));
    let Ok(Some((guests, since))) = found else { return false };
    let read_people = |limit| read_events(row, limit, |events| (events.iter().map(|(at, _)| *at).find(|at| *at > 0.0), people_of(events)));
    let (first, mut people) = read_people(HISTORY_LIMIT).await.unwrap_or_default();
    let mut start = 0.0;
    // Com escrita de convidado anotada, a leitura precisa alcançar todas as mensagens ainda não conferidas.
    let enough = if guests { first.is_some_and(|at| at < since) } else { !people.is_empty() };
    if !enough {
        let (first, all) = read_people(PERSON_LIMIT).await.unwrap_or_default();
        people = all;
        // Conversa maior que o teto da leitura: o começo lido não é o dela.
        let size = tokio::fs::metadata(row.jsonl.as_deref().unwrap_or_default()).await.map(|meta| meta.len());
        if size.is_ok_and(|size| size <= crate::list::reply::MAX_TAIL) { start = first.unwrap_or(0.0); }
    }
    let name = row.name.clone();
    let closed = stored(st, &row.name, move |home| close_answered(home, &sid, &name, people, start)).await == Some(true);
    if closed { st.list.invalidate(); }
    closed
}

/// A conferência, quando é o último pedido da conversa.
fn check_at(events: &[(f64, ChatEvent)]) -> Option<usize> {
    let last_user = events.iter().rposition(|(_, ev)| ev.kind == ChatKind::UserMsg);
    last_user.filter(|&i| events[i].1.text.as_deref().is_some_and(|t| t.trim_start().starts_with(CHECK_PREFIX)))
}

/// A resposta interna à conferência não é a última da conversa: a lista mostra a que veio antes dela. Resposta de verdade
/// depois da conferência vale como qualquer outra.
pub(crate) fn before_check(events: &[(f64, ChatEvent)]) -> usize {
    let internal = |from: usize| events[from..].iter().rev().filter(|(_, ev)| ev.kind == ChatKind::AssistantMsg)
        .find_map(|(_, ev)| ev.text.as_deref().filter(|t| !t.trim().is_empty())).is_none_or(coord_marker::is_coord_only_reply);
    check_at(events).filter(|&i| internal(i)).unwrap_or(events.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ev(kind: ChatKind, text: &str) -> ChatEvent { ChatEvent { text: Some(text.into()), ..crate::transcript::event(kind, text.into()) } }
    fn person(at: f64, text: &str) -> Person { people_of(&[(at, ev(ChatKind::UserMsg, text))]).remove(0) }

    /// A conversa como o Claude a grava: nada nela diz quem escreveu.
    fn conversation(jsonl: &Path, messages: &[(u32, &str)]) {
        let lines: String = messages.iter().map(|(second, text)| json!({"type": "user", "uuid": format!("u{second}"),
            "timestamp": format!("2027-01-15T08:00:{second:02}.000Z"), "message": {"role": "user", "content": text}}).to_string() + "\n").collect();
        std::fs::write(jsonl, lines).unwrap();
    }

    #[tokio::test]
    async fn only_the_owner_reply_closes_the_ask() {
        // O segundo zero de `conversation`.
        const T0: f64 = 1_800_000_000.0;
        let dir = tempfile::tempdir().unwrap();
        let mut st = AppState::new(crate::config::Config { listen: "127.0.0.1:0".parse().unwrap(), internal_secret: "fixture".into(),
            auth_token: "fixture".into(), log_path: None, trusted: crate::auth::TrustedHosts::parse("127.0.0.1") });
        let home = dir.path().to_string_lossy().into_owned();
        st.accounts.env = crate::accounts::environment::AccountEnvironment::from_pairs([("HOME", home.clone()), ("USERPROFILE", home)]);
        let jsonl = dir.path().join("conversa.jsonl");
        let row: SessionRow = serde_json::from_value(json!({"name": "coord", "provider": "claude", "state": "idle", "jsonl": jsonl})).unwrap();
        let sid = sid_of(&row).unwrap();
        let is_open = || read(&st.accounts.env.home).unwrap().asks.contains_key(&sid);

        open(&st.accounts.env.home, &sid, "coord", "Aprova as telas?", vec![], T0 + 10.0).unwrap();
        guest_wrote(&st, "coord", Some("aprovado\npode seguir"), T0 + 20.0).await;
        conversation(&jsonl, &[(5, "faz"), (21, "aprovado\npode seguir")]);
        assert!(!settle_ask(&st, &row).await && is_open(), "o texto do convidado não responde ao dono");
        assert!(!settle_ask(&st, &row).await && is_open(), "nem na parada seguinte, com a anotação já gasta");

        guest_wrote(&st, "coord", None, T0 + 30.0).await;
        conversation(&jsonl, &[(5, "faz"), (21, "aprovado\npode seguir"), (31, "digitado no terminal")]);
        assert!(!settle_ask(&st, &row).await && is_open(), "nem o que ele digita no terminal");

        guest_wrote(&st, "coord", Some("📎 imagem: /up/x.png"), T0 + 35.0).await;
        conversation(&jsonl, &[(5, "faz"), (21, "aprovado\npode seguir"), (31, "digitado no terminal"), (36, "[Image #1]📎 imagem:")]);
        assert!(!settle_ask(&st, &row).await && is_open(), "nem a imagem sem legenda");

        let pasted = "veja\n<system-reminder>x</system-reminder>\ne corrija";
        guest_wrote(&st, "coord", Some(pasted), T0 + 36.5).await;
        conversation(&jsonl, &[(5, "faz"), (21, "aprovado\npode seguir"), (31, "digitado no terminal"), (36, "[Image #1]📎 imagem:"), (37, pasted)]);
        assert!(!settle_ask(&st, &row).await && is_open(), "nem o texto com um bloco que a conversa esconde");

        guest_wrote(&st, "coord", None, T0 + 38.0).await;
        guest_unwrote(&st, "coord", T0 + 38.0).await;
        conversation(&jsonl, &[(5, "faz"), (21, "aprovado\npode seguir"), (31, "digitado no terminal"), (36, "[Image #1]📎 imagem:"), (37, pasted), (41, "aprovado")]);
        assert!(settle_ask(&st, &row).await && !is_open(), "a resposta do dono no terminal fecha");
    }

    #[test]
    fn a_guest_message_is_told_apart_from_the_owner_one() {
        let home = tempfile::tempdir().unwrap();
        let guest = |at, text: Option<&str>| { note_guest(home.path(), "coord", vec![GuestMark { at, text: text.map(plain) }]).unwrap(); };
        let ask = |now| { open(home.path(), "sid", "coord", "Aprova?", vec![], now).unwrap(); };
        let closes_from = |start, people: Vec<Person>| close_answered(home.path(), "sid", "coord", people, start).unwrap();
        let closes = |people| closes_from(0.0, people);

        guest(5.0, Some("sim"));
        ask(10.0);
        assert!(!closes(vec![person(12.0, "sim")]), "escrita antes do pedido, saiu da fila depois dele");
        assert!(closes(vec![person(12.0, "sim"), person(14.0, "sim")]), "o mesmo texto do dono, depois, responde");

        ask(20.0);
        guest(21.0, Some("sim"));
        assert!(closes(vec![person(22.0, "sim, pode")]), "parecido não é o mesmo texto");

        ask(30.0);
        guest(31.0, Some("linha um\nlinha dois"));
        assert!(!closes(vec![person(32.0, "[Image #1] outra\n\nlinha um\nlinha dois")]), "junta a outra no lote da fila");
        for n in 0..(GUEST_KEEP as u32 * 2) {
            let at = 40.0 + f64::from(n);
            guest(at, Some("de novo"));
            assert!(!closes(vec![person(at, "de novo")]), "conversa longa do convidado não fecha o pedido");
        }
        assert!(closes(vec![person(500.0, "aprovado")]));

        ask(600.0);
        guest(601.0, Some("azul"));
        guest(602.0, Some("verde"));
        assert!(!closes(vec![person(603.0, "azul\nverde")]), "duas do convidado no mesmo lote");
        assert!(closes(vec![person(604.0, "verde")]), "e nenhuma sobra para a do dono");

        ask(650.0);
        guest(651.0, Some("na fila"));
        for n in 0..GUEST_KEEP as u32 { guest(652.0 + f64::from(n) / 100.0, None); }
        assert!(read(home.path()).unwrap().guests["coord"].iter().any(|mark| mark.text.as_deref() == Some("na fila")), "Enter repetido não tira o texto");
        for n in 0..GUEST_KEEP as u32 * 2 { guest(653.0 + f64::from(n) / 100.0, Some("do loop")); }
        assert_eq!(read(home.path()).unwrap().guests["coord"].iter().filter(|mark| mark.text.is_none()).count(), GUEST_KEEP, "nem o texto tira o Enter");
        update(home.path(), |store| { store.guests.clear(); store.asks.clear(); true }).unwrap();

        guest(700.0, None);
        ask(710.0);
        assert!(closes_from(705.0, vec![person(712.0, "vale")]), "o Enter de antes do `/clear` não segura a conversa nova");

        ask(720.0);
        guest(721.0, None);
        guest(722.0, None);
        let joined = ChatEvent { commit_blocks: Some(vec!["um".into(), "dois".into()]), ..ev(ChatKind::UserMsg, "um\ndois") };
        assert!(!closes(people_of(&[(723.0, joined)])), "duas do terminal que o Claude juntou");
        assert!(closes(vec![person(724.0, "do dono")]), "gastam os dois Enter");

        ask(750.0);
        guest(751.0, Some("do convidado"));
        assert!(!closes(vec![person(752.0, "do convidado")]));
        assert!(!closes(vec![person(752.0, "do convidado")]), "relida, a mesma mensagem não conta de novo");
        assert!(closes(vec![person(752.0, "do convidado"), person(752.0, "do dono")]), "a do dono pode ter a mesma hora");

        ask(800.0);
        guest(801.0, Some("apro\u{0}vado  já\rsegue"));
        assert!(!closes(vec![person(802.0, "aprovado já\nsegue")]), "o terminal tira o controle antes de digitar");
    }

    #[test]
    fn an_open_ask_survives_updates_and_ends_with_the_owner() {
        let home = tempfile::tempdir().unwrap();
        let ask = || read(home.path()).unwrap().asks["sid"].clone();
        open(home.path(), "sid", "coord", "Aprova as telas?", vec![], 10.0).unwrap();
        open(home.path(), "sid", "coord", "Aprova as telas?", vec!["Aprovo".into()], 20.0).unwrap();
        assert_eq!(ask(), Ask { name: "coord".into(), reason: "Aprova as telas?".into(), at: 10.0, replies: vec!["Aprovo".into()],
            declared: 20.0, read: (0.0, 0) }, "o mesmo pedido, com as respostas novas");
        assert!(!close_answered(home.path(), "sid", "coord", vec![person(5.0, "sim")], 0.0).unwrap(), "a resposta a um pedido anterior não fecha este");
        assert!(!close_named(home.path(), "coord", 9.0).unwrap(), "aberto depois de a resposta sair, o pedido segue de pé");
        assert!(close_named(home.path(), "coord", 15.0).unwrap());
        assert_eq!(ask().at, 20.0, "repetido depois da resposta, é outro pedido");
        assert!(close_named(home.path(), "coord", 21.0).unwrap());
        assert_eq!(read(home.path()).unwrap(), Store::default());
    }

    #[test]
    fn a_dismissed_ask_leaves_the_list_until_the_session_asks_again() {
        let home = tempfile::tempdir().unwrap();
        let shown = || {
            let mut rows = [serde_json::from_value::<SessionRow>(json!({"name": "coord", "provider": "claude", "state": "idle", "jsonl": "/t/abc.jsonl"})).unwrap()];
            fill_rows(home.path(), &mut rows, &crate::diag::DiagClient::new());
            rows[0].owner_ask.as_ref().map(|ask| (ask.at, rows[0].awaiting_reply))
        };
        let sid = crate::locate::session_key("/t/abc.jsonl");
        let replies = BTreeMap::new();
        open(home.path(), &sid, "coord", "Aprova?", vec![], 10.0).unwrap();
        assert_eq!(shown(), Some((10.0, true)));
        open(home.path(), &sid, "coord", "Aprova o PR?", vec![], 12.0).unwrap();
        assert!(!dismiss_named(home.path(), "coord", 10.0, &replies).unwrap(), "o X do pedido anterior não tira o que o dono não viu");
        assert_eq!(shown(), Some((12.0, true)));
        assert!(dismiss_named(home.path(), "coord", 12.0, &replies).unwrap());
        assert_eq!(shown(), None);
        open(home.path(), &sid, "coord", "E o tour?", vec![], 30.0).unwrap();
        assert_eq!(shown(), Some((30.0, true)), "a sessão pediu outra coisa");
        open(home.path(), &sid, "nome antigo", "Posso seguir?", vec![], 40.0).unwrap();
        assert_eq!(shown(), Some((40.0, true)));
        assert!(dismiss_named(home.path(), "coord", 40.0, &replies).unwrap(), "renomeada fora do Hangar, o X ainda acha o pedido");
    }

    #[test]
    fn the_x_also_silences_the_letters_of_the_same_reply() {
        let home = tempfile::tempdir().unwrap();
        let sid = crate::locate::session_key("/t/abc.jsonl");
        let awaits = |reply_at: f64| {
            let mut rows = [serde_json::from_value::<SessionRow>(json!({"name": "coord", "provider": "claude", "state": "idle", "jsonl": "/t/abc.jsonl",
                "last_reply_at": reply_at, "awaiting_reply": true})).unwrap()];
            fill_rows(home.path(), &mut rows, &crate::diag::DiagClient::new());
            rows[0].awaiting_reply
        };
        open(home.path(), &sid, "coord", "Qual caminho?", vec![], 10.0).unwrap();
        assert!(dismiss_named(home.path(), "coord", 10.0, &BTreeMap::from([(sid.clone(), 9.0)])).unwrap());
        assert!(!awaits(9.0), "as letras da resposta dispensada");
        assert!(awaits(20.0), "resposta nova volta a esperar o dono");
    }

    #[test]
    fn the_suggestion_waits_for_the_final_reply_and_yields_to_its_letters() {
        let home = tempfile::tempdir().unwrap();
        let suggested = |state: &str, lettered: bool| {
            let mut rows = [serde_json::from_value::<SessionRow>(json!({"name": "coord", "provider": "claude", "state": state, "jsonl": "/t/abc.jsonl"})).unwrap()];
            rows[0].lettered_options = lettered;
            fill_rows(home.path(), &mut rows, &crate::diag::DiagClient::new());
            rows[0].owner_ask.clone().unwrap().replies
        };
        open(home.path(), &crate::locate::session_key("/t/abc.jsonl"), "coord", "Posso mesclar?", vec!["Pode mesclar".into()], 10.0).unwrap();
        assert_eq!(suggested("idle", false), ["Pode mesclar"]);
        assert!(suggested("idle", true).is_empty(), "as letras já têm botões na conversa");
        assert!(suggested("working", false).is_empty(), "a resposta final ainda pode trazer opções");
        open(home.path(), &crate::locate::session_key("/t/abc.jsonl"), "coord", "Mesclo?", vec!["Não".into(), "A".into()], 20.0).unwrap();
        assert!(suggested("idle", false).is_empty(), "a letra gravada por versão anterior não chega à tela");
    }

    #[test]
    fn the_row_shows_the_ask_only_while_stopped() {
        let home = tempfile::tempdir().unwrap();
        let row = |state: &str| -> SessionRow { serde_json::from_value(json!({"name": "coord", "provider": "claude", "state": state, "jsonl": "/t/abc.jsonl", "last_reply": "boletim"})).unwrap() };
        let sid = sid_of(&row("idle")).unwrap();
        open(home.path(), &sid, "coord", "Aprova as telas?", vec!["Aprovo".into()], 10.0).unwrap();
        let mut rows = [row("idle"), row("working")];
        fill_rows(home.path(), &mut rows, &crate::diag::DiagClient::new());
        assert_eq!((rows[0].awaiting_reply, rows[0].last_reply.as_deref(), rows[0].owner_ask.as_ref().map(|a| a.at)), (true, Some("Aprova as telas?"), Some(10.0)));
        let mut guest = rows[0].clone();
        hide(&mut guest);
        assert_eq!((guest.owner_ask, guest.last_reply.as_deref(), guest.awaiting_reply), (None, Some("boletim"), false), "o convidado não lê o pedido");
        assert_eq!((rows[1].awaiting_reply, rows[1].last_reply.as_deref(), rows[1].owner_ask.as_ref().map(|a| a.at)), (false, Some("boletim"), Some(10.0)));
    }

    #[test]
    fn an_old_check_and_its_internal_reply_are_not_the_last_reply() {
        let dated = |events: Vec<ChatEvent>| -> Vec<(f64, ChatEvent)> { events.into_iter().enumerate().map(|(i, e)| (i as f64, e)).collect() };
        let check = || ev(ChatKind::UserMsg, "[painel: parada] Conferência automática do Hangar");
        let checked = dated(vec![ev(ChatKind::AssistantMsg, "Falta o seu OK."), check(), ev(ChatKind::AssistantMsg, "[coord-interno] conferido")]);
        assert_eq!(before_check(&checked), 1);
        let real = dated(vec![ev(ChatKind::AssistantMsg, "Falta o seu OK."), check(), ev(ChatKind::AssistantMsg, "Achei um erro e corrigi.")]);
        assert_eq!(before_check(&real), 3, "resposta de verdade depois da conferência aparece na lista");
    }
}
