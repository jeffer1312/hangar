//! O diário dos lotes: o que cada confirmação encontrou nesta máquina antes de mexer, para poder devolver. Os pacotes podem
//! ter chave; nada desta pasta sai da máquina.
use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

use hangar_core::fs::{atomic_write, chmod, lock_file_with_parent, read_replaced, remove_tree};
use serde::{Deserialize, Serialize};

use crate::state::{Entry, Settlement, State, state_path, update_state};

const KEPT: usize = 5;
const KEPT_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// Dos que venceram fica só o nome das entradas, para dizer que já não voltam.
const EXPIRED: usize = 30;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Batch {
    pub id: String,
    pub at: i64,
    /// A principal de quem é o lote.
    pub store: String,
    /// O que havia antes já foi apagado daqui.
    pub expired: bool,
    /// Na ordem em que o lote mexeu nelas.
    pub records: Vec<Record>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    pub entry: Entry,
    pub settlement: Settlement,
    /// `None`: o lote só mudou o acerto.
    pub content: Option<Content>,
    /// Já devolvida, ou já se viu que não volta.
    pub done: bool,
    pub failure: Option<Failed>,
    /// Quantas vezes a volta falhou por algo que pode passar.
    pub tries: u32,
    /// O acerto já voltou num desfazer anterior: repetir o lote não mexe nele.
    pub settled: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Content {
    /// O hash de antes; `None`: não existia.
    pub before: Option<String>,
    /// Os hashes do que o lote deixou; nenhum: apagou.
    pub left: BTreeSet<String>,
    /// Onde a entrada fica, quando ela é um arquivo ou uma pasta.
    pub place: Option<String>,
    /// Para onde a gravação moveu o que estava em `place`.
    pub backup: Option<String>,
    /// O arquivo desta pasta com o valor de antes, quando ele fica dentro de outro arquivo.
    pub pack: Option<String>,
    /// A volta começou: `place` pode estar vazio.
    pub restoring: bool,
    /// O plugin ou a loja já existia fora dos ajustes: a volta só o tira deles.
    pub installed: bool,
    /// As contas que já tinham o valor: a volta não o tira delas.
    pub accounts: BTreeSet<String>,
}

/// O código e o motivo que o programa deu, já sem credencial.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failed {
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

pub fn valid_batch(id: &str) -> bool {
    (1..=32).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn root(home: &Path) -> PathBuf {
    state_path(home).with_file_name("undo")
}

/// Um arquivo da pasta do lote.
pub fn batch_file(home: &Path, id: &str, name: &str) -> PathBuf {
    root(home).join(id).join(name)
}

fn lock(home: &Path) -> io::Result<std::fs::File> {
    lock_file_with_parent(&root(home).with_extension("lock"))
}

fn save(home: &Path, batch: &Batch) -> io::Result<()> {
    let file = private_file(home, &batch.id, "batch.json")?;
    atomic_write(&file, &serde_json::to_vec(batch)?)
}

fn private_file(home: &Path, id: &str, name: &str) -> io::Result<PathBuf> {
    let file = batch_file(home, id, name);
    let (root, folder) = (root(home), root(home).join(id));
    if !folder.is_dir() {
        std::fs::create_dir_all(&folder)?;
        chmod(&root, 0o700)?;
        chmod(&folder, 0o700)?;
    }
    Ok(file)
}

pub fn load_batch(home: &Path, id: &str) -> io::Result<Option<Batch>> {
    if !valid_batch(id) {
        return Ok(None);
    }
    match read_replaced(&batch_file(home, id, "batch.json")) {
        Ok(raw) => serde_json::from_slice(&raw).map(Some).map_err(io::Error::other),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn folders(home: &Path) -> io::Result<Vec<String>> {
    let read = match std::fs::read_dir(root(home)) {
        Ok(read) => read,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let names = read.flatten().filter_map(|entry| entry.file_name().into_string().ok());
    Ok(names.filter(|name| valid_batch(name)).collect())
}

/// Do mais novo ao mais velho.
pub fn list_batches(home: &Path) -> io::Result<Vec<Batch>> {
    let mut batches = Vec::new();
    for id in folders(home)? {
        batches.extend(load_batch(home, &id)?);
    }
    batches.sort_by(|a, b| (b.at, &b.id).cmp(&(a.at, &a.id)));
    Ok(batches)
}

/// `None`: esta máquina não guarda o lote.
pub fn edit_batch<T>(home: &Path, id: &str, change: impl FnOnce(&mut Batch) -> T) -> io::Result<Option<T>> {
    let _lock = lock(home)?;
    let Some(before) = load_batch(home, id)? else { return Ok(None) };
    let mut batch = before.clone();
    let result = change(&mut batch);
    if batch != before {
        save(home, &batch)?;
    }
    Ok(Some(result))
}

/// Antes de o lote `id` mexer em `entries`. O segundo registro da mesma entrada não troca o primeiro.
pub fn note<'a>(home: &Path, id: &str, now: i64, store: &str, state: &State, entries: impl IntoIterator<Item = &'a Entry>) -> io::Result<()> {
    if !valid_batch(id) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "lote inválido"));
    }
    let _lock = lock(home)?;
    let known = load_batch(home, id)?.filter(|batch| batch.store == store);
    let new = known.is_none();
    let mut batch = known.unwrap_or_else(|| Batch { id: id.to_owned(), at: now, store: store.to_owned(), ..Batch::default() });
    let before = batch.records.len();
    for entry in entries {
        if batch.record(entry).is_none() {
            batch.records.push(Record { entry: entry.clone(), settlement: state.settlement(entry), ..Record::default() });
        }
    }
    if new || batch.records.len() != before { save(home, &batch) } else { Ok(()) }
}

/// Num lote que já terminou de ser desfeito, volta a pedir o que falhou por algo que pode passar (`passing`). `false`: não
/// há o que repetir.
pub fn reopen(home: &Path, id: &str, passing: impl Fn(&str) -> bool) -> io::Result<bool> {
    let reopened = edit_batch(home, id, |batch| {
        let mut any = false;
        // O que venceu não tem mais o que devolver.
        if batch.expired {
            return any;
        }
        for record in &mut batch.records {
            let again = !record.done || record.failure.as_ref().is_some_and(|failure| passing(&failure.code));
            if again {
                (record.done, record.failure, record.tries) = (false, None, 0);
            }
            record.settled = !again;
            any |= again;
        }
        any
    });
    Ok(reopened?.unwrap_or(false))
}

/// Guarda um pacote na pasta do lote e devolve o nome dele.
pub fn write_pack(home: &Path, id: &str, raw: &[u8]) -> io::Result<String> {
    let name = format!("{}.pack", hangar_core::ids::random_hex(8));
    atomic_write(&private_file(home, id, &name)?, raw)?;
    Ok(name)
}

/// Limpa os que venceram e os de outra principal. Só depois de saber dela quais foram desfeitos: o que ainda está em
/// `undoing` precisa do que guardou. Sob a trava do estado, como quem aceita desfazer: um lote não vence depois de aceito.
pub fn prune(home: &Path, now: i64, store: &str) -> io::Result<()> {
    if !root(home).exists() {
        return Ok(());
    }
    update_state(home, |state| expire(home, now, store, state))?
}

fn expire(home: &Path, now: i64, store: &str, state: &State) -> io::Result<()> {
    let _lock = lock(home)?;
    for id in folders(home)? {
        if load_batch(home, &id)?.is_none_or(|batch| batch.store != store) {
            remove_tree(&root(home).join(&id))?;
        }
    }
    let (mut kept, mut expired) = (0, 0);
    for mut batch in list_batches(home)? {
        if state.undoing.contains(&batch.id) {
            continue;
        }
        if !batch.expired && kept < KEPT && now - batch.at < KEPT_MS {
            kept += 1;
            continue;
        }
        let folder = root(home).join(&batch.id);
        expired += 1;
        if expired > EXPIRED || (!batch.expired && state.closed(&batch.id)) {
            remove_tree(&folder)?;
            continue;
        }
        if !batch.expired {
            batch.expired = true;
            batch.records.retain(|record| record.content.is_some());
            for record in &mut batch.records {
                record.content = None;
            }
            save(home, &batch)?;
        }
        remove_packs(&folder)?;
    }
    Ok(())
}

/// Todos os da pasta: a gravação recusada deixa um que nenhum registro cita, e uma queda, os de um lote já vencido.
fn remove_packs(folder: &Path) -> io::Result<()> {
    for file in std::fs::read_dir(folder)? {
        let path = file?.path();
        if path.extension().is_some_and(|extension| extension == "pack") {
            std::fs::remove_file(path)?;
        }
    }
    Ok(())
}

/// A principal mudou, ou o papel desta máquina: nenhum lote continua.
pub fn clear_batches(home: &Path) -> io::Result<()> {
    if !root(home).exists() {
        return Ok(());
    }
    let _lock = lock(home)?;
    remove_tree(&root(home))
}

impl Batch {
    pub fn record(&self, entry: &str) -> Option<&Record> {
        self.records.iter().find(|record| record.entry == entry)
    }

    pub fn record_mut(&mut self, entry: &str) -> Option<&mut Record> {
        self.records.iter_mut().find(|record| record.entry == entry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULE: &str = "claude_instructions/AGENTS.md";

    fn state() -> State {
        State { main_store: "a".into(), ..State::default() }
    }

    fn noted(home: &Path, id: &str, at: i64) {
        note(home, id, at, "a", &state(), [&RULE.to_owned()]).unwrap();
        let pack = write_pack(home, id, b"segredo").unwrap();
        let content = Content { before: Some("1".into()), pack: Some(pack), ..Content::default() };
        edit_batch(home, id, |batch| batch.record_mut(RULE).unwrap().content = Some(content)).unwrap().unwrap();
    }

    fn packs(home: &Path, id: &str) -> usize {
        let files = std::fs::read_dir(root(home).join(id)).unwrap().flatten();
        files.filter(|file| file.path().extension().is_some_and(|extension| extension == "pack")).count()
    }

    #[test]
    fn the_first_record_of_an_entry_keeps_what_was_there_before() {
        let home = tempfile::tempdir().unwrap();
        let mut now = state();
        now.held.insert(RULE.into());
        let first = now.settlement(RULE);
        note(home.path(), "lote", 1, "a", &now, [&RULE.to_owned()]).unwrap();
        now.agree(RULE, "2".into(), "2".into());
        note(home.path(), "lote", 2, "a", &now, [&RULE.to_owned(), &"engines/x".to_owned()]).unwrap();
        let batch = load_batch(home.path(), "lote").unwrap().unwrap();
        assert_eq!((batch.at, batch.records.len()), (1, 2));
        assert_eq!(batch.record(RULE).unwrap().settlement, first);
    }

    #[test]
    fn a_batch_name_never_leaves_its_folder() {
        let home = tempfile::tempdir().unwrap();
        for id in ["", "../fora", "a b", &"a".repeat(33)] {
            assert!(note(home.path(), id, 1, "a", &state(), []).is_err(), "{id:?}");
            assert_eq!(load_batch(home.path(), id).unwrap(), None);
        }
        assert!(list_batches(home.path()).unwrap().is_empty());
    }

    #[test]
    fn only_the_newest_batches_keep_what_they_hold_and_an_expired_one_says_so() {
        let home = tempfile::tempdir().unwrap();
        for n in 0..7 {
            noted(home.path(), &format!("l{n}"), n);
        }
        // A gravação do lote foi recusada, e nenhum registro cita o pacote dela.
        write_pack(home.path(), "l1", b"orfao").unwrap();
        update_state(home.path(), |now| now.undoing.insert("l0".into())).unwrap();
        prune(home.path(), 10, "a").unwrap();
        assert_eq!(packs(home.path(), "l0"), 1, "o que está sendo desfeito ainda precisa dele");
        assert_eq!((packs(home.path(), "l1"), packs(home.path(), "l2")), (0, 1));
        let old = load_batch(home.path(), "l1").unwrap().unwrap();
        assert!(old.expired && old.record(RULE).is_some());
        // Uma queda entre marcar o lote como vencido e apagar o que ele guardava.
        write_pack(home.path(), "l1", b"segredo").unwrap();
        prune(home.path(), 10, "a").unwrap();
        assert_eq!(packs(home.path(), "l1"), 0);
        update_state(home.path(), |now| {
            now.undoing.clear();
            now.undone.push("l2".into());
        }).unwrap();
        prune(home.path(), KEPT_MS + 5, "a").unwrap();
        assert!(load_batch(home.path(), "l2").unwrap().is_none(), "desfeito e vencido não diz mais nada");
        assert_eq!((packs(home.path(), "l3"), packs(home.path(), "l6")), (0, 1));
        prune(home.path(), 10, "b").unwrap();
        assert!(list_batches(home.path()).unwrap().is_empty(), "os lotes eram de outra principal");
    }

    #[test]
    fn a_finished_batch_reopens_only_with_what_can_still_return() {
        let home = tempfile::tempdir().unwrap();
        let entries = ["engines/volta", "engines/mudou", "engines/voltou"].map(str::to_owned);
        note(home.path(), "lote", 1, "a", &state(), &entries).unwrap();
        let failed = |code: &str| Some(Failed { code: code.into(), detail: None });
        edit_batch(home.path(), "lote", |batch| {
            for (record, failure) in batch.records.iter_mut().zip([failed("rede"), failed("mudou"), None]) {
                (record.done, record.tries, record.failure) = (true, 3, failure);
            }
        }).unwrap().unwrap();
        let passing = |code: &str| code != "mudou";
        assert!(reopen(home.path(), "lote", passing).unwrap());
        let batch = load_batch(home.path(), "lote").unwrap().unwrap();
        let state = |entry: &str| batch.record(entry).map(|record| (record.done, record.tries, record.settled, record.failure.is_some())).unwrap();
        assert_eq!(state("engines/volta"), (false, 0, false, false));
        assert_eq!(state("engines/mudou"), (true, 3, true, true));
        assert_eq!(state("engines/voltou"), (true, 3, true, false));
        edit_batch(home.path(), "lote", |batch| batch.record_mut("engines/volta").unwrap().done = true).unwrap().unwrap();
        assert!(!reopen(home.path(), "lote", passing).unwrap(), "voltou tudo o que podia");
        assert!(!reopen(home.path(), "outro", passing).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn only_the_owner_reads_what_a_batch_keeps() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        noted(home.path(), "lote", 1);
        let mode = |path: PathBuf| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(root(home.path())), mode(root(home.path()).join("lote"))), (0o700, 0o700));
        for file in std::fs::read_dir(root(home.path()).join("lote")).unwrap() {
            assert_eq!(mode(file.unwrap().path()), 0o600);
        }
    }
}
