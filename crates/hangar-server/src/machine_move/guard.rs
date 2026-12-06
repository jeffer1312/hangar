//! A trava única: com a mudança entre `parked` e `closing_source`, nada revive a sessão aqui.
//!
//! Os registros de A ficam numa tabela em memória por casa, lida do disco uma vez (na subida, antes do restore,
//! ou na primeira consulta) e atualizada por `outgoing::save`, o único escritor deles: o disco segue sendo a
//! verdade durável, e a consulta das rotas quentes não varre a pasta.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use hangar_machine_move::record::{OutgoingPhase, RecordError};

use super::outgoing::Outgoing;
use crate::runtime::protocol::RuntimeError;
use crate::session_open::OpenError;

pub const BUSY: &str = "session_machine_move_busy";
/// A sessão já foi para outra máquina: escrever aqui no nome dela não teria quem levasse o texto.
pub const MOVED: &str = "session_moved";

/// O que a trava lê de um registro.
struct Entry { session: String, phase: OutgoingPhase, phase_at: f64, key: String, target: String, late: bool }

impl Entry {
    fn of(rec: &Outgoing) -> Self {
        Self { session: rec.record.session.clone(), phase: rec.record.phase, phase_at: rec.record.phase_at,
            key: rec.origin.key.clone(), target: rec.record.target.clone(), late: rec.late.is_some() }
    }
}

/// Por id, na ordem da pasta. Registro ilegível trava tudo até ser regravado: na dúvida, nenhuma sessão revive.
#[derive(Default)]
struct Table { records: BTreeMap<String, Entry>, unreadable: BTreeSet<String> }

impl Table {
    fn read(records: &[Result<Outgoing, RecordError>]) -> Self {
        let mut table = Self::default();
        for record in records {
            match record {
                Ok(rec) => { table.records.insert(rec.record.id.clone(), Entry::of(rec)); }
                Err(error) => {
                    tracing::error!(kind = error.code(), "registro de mudança de máquina ilegível: nenhuma sessão revive");
                    let id = match error { RecordError::Unreadable { id, .. } | RecordError::Io { id, .. } => id.clone(), _ => String::new() };
                    table.unreadable.insert(id);
                }
            }
        }
        table
    }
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
            Ok(records) => { all.insert(key.clone(), Table::read(&records)); }
            // Pasta que não se lê não fica na memória: a próxima consulta tenta de novo, e esta trava tudo.
            Err(error) => {
                tracing::error!(kind = error.code(), "registros das mudanças de máquina ilegíveis: nenhuma sessão revive");
                return f(&Table { unreadable: BTreeSet::from([String::new()]), ..Table::default() });
            }
        }
    }
    f(&all[&key])
}

/// A tabela da casa a partir da lista que a subida já leu.
pub(crate) fn load(home: &Path, records: &[Result<Outgoing, RecordError>]) {
    tables().insert(home_key(home), Table::read(records));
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
        (!table.unreadable.is_empty()).then_some(None)
    })
}

pub fn blocks(home: &Path, name: &str) -> bool { blocking(home, name).is_some() }

/// Há mudança desta sessão que ainda não terminou.
pub(crate) fn active(home: &Path, name: &str) -> bool {
    with(home, |table| table.records.values().any(|e| e.session == name && !e.phase.is_final()))
}

/// Para onde a sessão foi (`máquina::nome`), enquanto o registro da mudança existir: concluída, ou fechando
/// com as mensagens atrasadas já lidas (o que chega depois disso ficaria numa fila que ninguém repassa).
pub fn moved(home: &Path, name: &str) -> Option<String> {
    let now = super::now();
    with(home, |table| table.records.values().filter(|e| e.session == name).find(|e| match e.phase {
        OutgoingPhase::Complete => now - e.phase_at < super::KEEP_SECS,
        OutgoingPhase::ClosingSource => e.late,
        _ => false,
    }).map(|e| format!("{}::{}", e.target, e.session)))
}

/// A recusa de quem tentaria reviver a sessão travada.
pub(crate) fn busy() -> RuntimeError { RuntimeError::new(BUSY, "a sessão está mudando de máquina") }

pub fn refusal(name: &str) -> OpenError {
    OpenError::new(409, BUSY, format!("a sessão {name} está mudando de máquina"))
}
