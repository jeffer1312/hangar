//! A trava única: com a mudança entre `parked` e `closing_source`, nada revive a sessão aqui.
//!
//! Os registros de A ficam numa tabela em memória por casa, lida do disco uma vez (na subida, antes do restore,
//! ou na primeira consulta) e atualizada por `outgoing::save`, o único escritor deles: o disco segue sendo a
//! verdade durável, e a consulta das rotas quentes não varre a pasta.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use hangar_machine_move::record::{OutgoingPhase, RecordError};

use super::outgoing::Outgoing;
use crate::runtime::protocol::RuntimeError;
use crate::session_open::OpenError;

pub const BUSY: &str = "session_machine_move_busy";
/// A sessão já foi para outra máquina: escrever aqui no nome dela não teria quem levasse o texto.
pub const MOVED: &str = "session_moved";

/// O que a trava lê de um registro. `closed`: a fila daqui já não recebe (o texto vai ao destino).
struct Entry { session: String, phase: OutgoingPhase, phase_at: f64, key: String, target: String, closed: bool, reused: bool }

impl Entry {
    fn of(rec: &Outgoing) -> Self {
        Self { session: rec.record.session.clone(), phase: rec.record.phase, phase_at: rec.record.phase_at, key: rec.origin.key.clone(),
            target: rec.record.target.clone(), closed: rec.late.is_some() || rec.queue_closed, reused: rec.name_reused }
    }
}

/// Por id, na ordem da pasta. Registro ilegível trava a sessão que ele ainda diz (na dúvida, ela não revive) até
/// ser regravado; o que nem isso diz não trava nenhuma.
#[derive(Default)]
struct Table { records: BTreeMap<String, Entry>, unreadable: BTreeMap<String, Option<String>> }

impl Table {
    fn read(home: &Path, records: &[Result<Outgoing, RecordError>]) -> Self {
        let mut table = Self::default();
        for record in records {
            match record {
                Ok(rec) => { table.records.insert(rec.record.id.clone(), Entry::of(rec)); }
                Err(error) => {
                    let id = match error { RecordError::Unreadable { id, .. } | RecordError::Io { id, .. } if !id.is_empty() => id.clone(),
                        // Entrada da pasta que nem o nome deu: o id vazio é o da pasta inteira ilegível, que trava todas.
                        _ => format!("?{}", table.unreadable.len()),
                    };
                    let session = session_of(home, &id);
                    tracing::error!(kind = error.code(), session = session.as_deref().unwrap_or("-"), "registro de mudança de máquina ilegível");
                    table.unreadable.insert(id, session);
                }
            }
        }
        table
    }
}

/// A sessão que o registro ilegível ainda diz, lido sem o resto do formato.
fn session_of(home: &Path, id: &str) -> Option<String> {
    let raw = std::fs::read(super::outgoing::store(home).path(id).ok()?).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&raw).ok()?;
    value["record"]["session"].as_str().filter(|s| !s.is_empty()).map(str::to_owned)
}

static TABLES: Mutex<BTreeMap<PathBuf, Table>> = Mutex::new(BTreeMap::new());

fn tables() -> MutexGuard<'static, BTreeMap<PathBuf, Table>> { TABLES.lock().unwrap_or_else(PoisonError::into_inner) }

/// A mesma casa escrita de dois jeitos é uma tabela só.
fn home_key(home: &Path) -> PathBuf { std::fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf()) }

fn with<T>(home: &Path, f: impl FnOnce(&Table) -> T) -> T {
    let key = home_key(home);
    let mut all = tables();
    if !all.contains_key(&key) {
        match super::outgoing::store(home).list::<Outgoing>() {
            Ok(records) => { all.insert(key.clone(), Table::read(home, &records)); }
            // Pasta que não se lê não fica na memória: a próxima consulta tenta de novo, e esta trava tudo.
            Err(error) => {
                tracing::error!(kind = error.code(), "registros das mudanças de máquina ilegíveis: nenhuma sessão revive");
                return f(&Table { unreadable: BTreeMap::from([(String::new(), None)]), ..Table::default() });
            }
        }
    }
    f(&all[&key])
}

/// A tabela da casa a partir da lista que a subida já leu; devolve os ids ilegíveis que não dizem a sessão.
pub(crate) fn load(home: &Path, records: &[Result<Outgoing, RecordError>]) -> Vec<String> {
    let table = Table::read(home, records);
    let orphans = table.unreadable.iter().filter(|(_, session)| session.is_none()).map(|(id, _)| id.clone()).collect();
    tables().insert(home_key(home), table);
    orphans
}

/// O registro gravado no disco; casa ainda não lida fica para a primeira consulta.
pub(crate) fn note(home: &Path, rec: &Outgoing) {
    if let Some(table) = tables().get_mut(&home_key(home)) {
        table.unreadable.remove(&rec.record.id);
        table.records.insert(rec.record.id.clone(), Entry::of(rec));
    }
}

/// O registro apagado do disco.
pub(crate) fn forget(home: &Path, id: &str) {
    if let Some(table) = tables().get_mut(&home_key(home)) {
        table.unreadable.remove(id);
        table.records.remove(id);
    }
}

/// A sessão pode estar viva na outra máquina. `Some` = travada, com a chave da fila dela quando o registro a diz
/// (o texto que chega vai nela e segue no pacote ou no repasse do fechamento).
pub fn blocking(home: &Path, name: &str) -> Option<Option<String>> {
    with(home, |table| {
        if let Some(entry) = table.records.values().find(|e| e.session == name && e.phase.blocks_revival()) {
            return Some(Some(entry.key.clone()));
        }
        // A pasta que não se leu (id vazio, sem sessão) trava todas até a próxima leitura.
        let unreadable = table.unreadable.iter().any(|(id, session)| session.as_deref() == Some(name) || (id.is_empty() && session.is_none()));
        unreadable.then_some(None)
    })
}

pub fn blocks(home: &Path, name: &str) -> bool { blocking(home, name).is_some() }

/// Há mudança desta sessão que ainda não terminou.
pub(crate) fn active(home: &Path, name: &str) -> bool {
    with(home, |table| table.records.values().any(|e| e.session == name && !e.phase.is_final()))
}

/// Para onde a sessão foi (`máquina::nome`), enquanto o registro da mudança existir: concluída, ou fechando
/// com a fila daqui já fechada (o que chega depois disso ficaria numa fila que ninguém repassa). A concluída
/// deixa de valer quando outra sessão ocupa o nome aqui.
pub fn moved(home: &Path, name: &str) -> Option<String> {
    let now = super::now();
    let (to, complete) = with(home, |table| table.records.values().filter(|e| e.session == name && !e.reused).find_map(|e| {
        let to = || format!("{}::{}", e.target, e.session);
        match e.phase {
            OutgoingPhase::Complete if now - e.phase_at < super::KEEP_SECS => Some((to(), true)),
            OutgoingPhase::ClosingSource if e.closed => Some((to(), false)),
            _ => None,
        }
    }))?;
    // Sessão viva aqui de novo com o nome (voltou ou nasceu sem passar pela abertura do Hangar).
    if complete && crate::session_open::record::live(home, name).ok().flatten().is_some() { return None; }
    Some(to)
}

/// As mudanças concluídas que ainda recusam a escrita no nome.
pub(crate) fn moved_ids(home: &Path, name: &str) -> Vec<String> {
    with(home, |table| table.records.iter().filter(|(_, e)| e.session == name && !e.reused && e.phase == OutgoingPhase::Complete)
        .map(|(id, _)| id.clone()).collect())
}

/// A recusa de quem tentaria reviver a sessão travada.
pub(crate) fn busy() -> RuntimeError { RuntimeError::new(BUSY, "a sessão está mudando de máquina") }

pub fn refusal(name: &str) -> OpenError {
    OpenError::new(409, BUSY, format!("a sessão {name} está mudando de máquina"))
}
