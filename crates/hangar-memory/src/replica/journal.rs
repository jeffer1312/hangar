//! Diário de cabeçalhos. A única cópia persistente do texto continua no Markdown.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use hangar_core::fs::atomic_write;

use super::{Content, Cursor, Frame, Header, Operation, Stats, digest, encode, valid_hash};
use crate::Error;
use crate::store::{self, Note, Store, Validity};

const JOURNAL: &str = "replica.json";
const STAGING: &str = "replica.pending";
const DIRTY: &str = "replica.dirty";

#[derive(Default, Deserialize, Serialize)]
pub(super) struct Journal {
    pub(super) entries: Vec<Entry>,
    notes: BTreeMap<String, State>,
    receipts: BTreeMap<String, Vec<String>>,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Entry {
    pub(super) hash: String,
    chain: String,
    header: Header,
}

#[derive(Default, Deserialize, Serialize)]
struct State {
    revision: u64,
    deleted: bool,
    undone: bool,
    heads: BTreeMap<String, Source>,
}

#[derive(Deserialize, Serialize)]
struct Source {
    revision: u64,
    validity: Validity,
}

#[derive(Deserialize, Serialize)]
enum Publish {
    Write(Note),
    Delete(String, u64),
    Undo(String, u64),
}

impl Publish {
    fn id(&self) -> &str {
        match self {
            Self::Write(note) => &note.id,
            Self::Delete(id, _) | Self::Undo(id, _) => id,
        }
    }

    fn validate(&self, store: &Store) -> Result<(), Error> {
        let _ = store.note_path(self.id())?;
        if let Self::Write(note) = self
            && (store::deleted(store, &note.id)?
                || store::import_undone(store, &note.id, note.revision)?
                || store::git::has_revision(&store.root, &note.id, note.revision)?)
        {
            return Err(Error::Conflict);
        }
        Ok(())
    }
}

impl Journal {
    pub(super) fn open(store: &Store) -> Result<Self, Error> {
        let path = file(store, JOURNAL)?;
        let marker = file(store, DIRTY)?;
        let mut journal = if path.try_exists()? {
            let existing =
                serde_json::from_slice(&fs::read(&path)?).map_err(|_| Error::Unavailable)?;
            if !marker.try_exists()? {
                return Ok(existing);
            }
            existing
        } else {
            Self::default()
        };
        for id in store.known_ids()? {
            journal.capture(store, &id)?;
        }
        atomic_write(&path, &encode(&journal)?)?;
        if marker.try_exists()? {
            fs::remove_file(marker)?;
        }
        Ok(journal)
    }

    pub(super) fn contains(&self, cursor: &Cursor) -> bool {
        if cursor.seq == 0 {
            *cursor == Cursor::default()
        } else {
            usize::try_from(cursor.seq - 1)
                .ok()
                .and_then(|index| self.entries.get(index))
                .is_some_and(|entry| entry.chain == cursor.hash)
        }
    }

    pub(super) fn received(&self, channel: &str) -> Result<Cursor, Error> {
        if !valid_hash(channel) {
            return Err(Error::Invalid);
        }
        Ok(self
            .receipts
            .get(channel)
            .map(|history| Cursor {
                seq: history.len() as u64,
                hash: history.last().cloned().unwrap_or_default(),
            })
            .unwrap_or_default())
    }

    pub(super) fn status(&self) -> Stats {
        Stats {
            head: self.head(),
            notes: self
                .notes
                .values()
                .filter(|state| !state.deleted && !state.undone && !state.heads.is_empty())
                .count(),
        }
    }

    pub(super) fn conflicted(&self) -> bool {
        self.notes.values().any(State::conflicted)
    }

    pub(super) fn frame(&self, store: &Store, entry: &Entry) -> Result<Frame, Error> {
        let header = &entry.header;
        let state = self.notes.get(&header.id).ok_or(Error::Unavailable)?;
        let mut content = None;
        if let Operation::Write(expected) = &header.operation
            && let Some(source) = state.heads.get(&entry.hash)
        {
            let mut data = Content::from_note(&source.read(store, &header.id)?);
            if digest(&data)? != *expected {
                // O arquivo pode ter sido consertado à mão depois de o diário ler a versão do Git.
                data = Content::from_note(&source.committed(store, &header.id)?);
            }
            if digest(&data)? != *expected {
                return Err(Error::Unavailable);
            }
            content = Some(data);
        }
        Ok(Frame {
            header: header.clone(),
            content,
        })
    }

    pub(super) fn matches_prefix(&self, channel: &str, after: &Cursor, chain: &[String]) -> bool {
        let history = self.receipts.get(channel).map_or(&[][..], Vec::as_slice);
        let Ok(start) = usize::try_from(after.seq) else {
            return false;
        };
        let Some((prefix, rest)) = history.split_at_checked(start) else {
            return false;
        };
        prefix.last().map_or("", String::as_str) == after.hash
            && rest.iter().zip(chain).all(|(old, new)| old == new)
    }

    // Um cabeçalho sem texto só foi superado se uma das versões aplicadas descende dele.
    fn covered(&self, id: &str, hash: &str, known: &HashMap<String, usize>) -> Result<bool, Error> {
        let state = self.notes.get(id).ok_or(Error::Unavailable)?;
        if state.deleted || state.heads.contains_key(hash) {
            return Ok(true);
        }
        let mut ancestors: Vec<_> = state.heads.keys().collect();
        // Uma importação independente pode ter substituído o marcador local de desfazer.
        ancestors.extend(
            self.entries
                .iter()
                .filter(|entry| {
                    entry.header.id == id && matches!(entry.header.operation, Operation::Undo)
                })
                .map(|entry| &entry.hash),
        );
        let mut visited = HashSet::new();
        while let Some(candidate) = ancestors.pop() {
            if candidate == hash {
                return Ok(true);
            }
            if visited.insert(candidate) {
                let index = known.get(candidate).ok_or(Error::Unavailable)?;
                ancestors.extend(&self.entries[*index].header.parents);
            }
        }
        Ok(false)
    }

    pub(super) fn accept(
        &mut self,
        store: &Store,
        channel: &str,
        start: u64,
        chain: Vec<String>,
        frames: Vec<Frame>,
    ) -> Result<Vec<String>, Error> {
        let mut known: HashMap<String, usize> = self
            .entries
            .iter()
            .enumerate()
            .map(|(index, entry)| (entry.hash.clone(), index))
            .collect();
        let mut pending = Vec::new();
        for frame in frames {
            let hash = digest(&frame.header)?;
            if known.contains_key(&hash)
                && (frame.content.is_none() || self.covered(&frame.header.id, &hash, &known)?)
            {
                continue;
            }
            let header = frame.header;
            let id = &header.id;
            let _ = store.note_path(id)?;
            if !header.parents.is_sorted()
                || header.parents.windows(2).any(|w| w[0] == w[1])
                || header.parents.iter().any(|parent| {
                    known
                        .get(parent)
                        .is_none_or(|&i| self.entries[i].header.id != *id)
                })
            {
                return Err(Error::Invalid);
            }
            if let Operation::Write(digest) = &header.operation
                && !valid_hash(digest)
            {
                return Err(Error::Invalid);
            }
            let state = self.notes.entry(id.clone()).or_default();
            if !state.deleted
                && !matches!(
                    (&header.operation, &frame.content),
                    (Operation::Write(_), None)
                )
            {
                // Um lote pode pular o texto de várias revisões antigas entre duas pontas.
                let previous = state.heads.len();
                let mut to_visit: Vec<_> = header.parents.iter().collect();
                let mut visited = HashSet::new();
                while let Some(parent) = to_visit.pop() {
                    if visited.insert(parent) && state.heads.remove(parent).is_none() {
                        let index = known.get(parent).ok_or(Error::Unavailable)?;
                        to_visit.extend(&self.entries[*index].header.parents);
                    }
                }
                if matches!((&header.operation, &frame.content), (Operation::Undo, None))
                    && !state.undone
                    && !state.heads.is_empty()
                {
                    if previous != state.heads.len() {
                        state.restore_survivor(store, id, &mut pending)?;
                    }
                } else {
                    state.merge(&header, &hash, frame.content, &mut pending)?;
                }
            }
            // Uma terceira máquina pode já ter confirmado o cabeçalho sem o texto.
            known.insert(hash.clone(), self.entries.len());
            self.append(header, hash)?;
        }
        if chain.is_empty() && pending.is_empty() && start > 0 {
            return Ok(Vec::new());
        }
        let receipt = self.receipts.entry(channel.to_owned()).or_default();
        receipt.truncate(start as usize);
        receipt.extend(chain);
        // Quem aplica apaga o uso das notas excluídas na outra máquina.
        let deleted = pending
            .iter()
            .filter_map(|action| match action {
                Publish::Delete(id, _) => Some(id.clone()),
                _ => None,
            })
            .collect();
        self.commit(store, pending)?;
        Ok(deleted)
    }

    /// Escolhe sozinho entre versões concorrentes: vence a de `updated_at` mais novo, com o
    /// hash desempatando. As duas máquinas aplicam a mesma regra às mesmas versões, gravam a
    /// mesma entrada e convergem; a versão preterida fica no histórico da nota.
    pub(super) fn settle(mut self, store: &Store) -> Result<(), Error> {
        let conflicted: Vec<String> = self
            .notes
            .iter()
            .filter(|(_, state)| state.conflicted())
            .map(|(id, _)| id.clone())
            .collect();
        let mut pending = Vec::new();
        for id in conflicted {
            let state = self.notes.get(&id).ok_or(Error::Unavailable)?;
            let mut chosen: Option<(String, Note)> = None;
            for (hash, source) in &state.heads {
                let note = source.read(store, &id)?;
                let newer = chosen.as_ref().is_none_or(|(best, current)| {
                    (note.updated_at, hash) > (current.updated_at, best)
                });
                if newer {
                    chosen = Some((hash.clone(), note));
                }
            }
            let (_, mut note) = chosen.ok_or(Error::Unavailable)?;
            note.revision = state.revision.checked_add(1).ok_or(Error::Unavailable)?;
            self.record(&id, note.revision, Some(&note), false)?;
            pending.push(Publish::Write(note));
        }
        if pending.is_empty() {
            return Ok(());
        }
        self.commit(store, pending)
    }

    fn head(&self) -> Cursor {
        Cursor {
            seq: self.entries.len() as u64,
            hash: self
                .entries
                .last()
                .map(|e| e.chain.clone())
                .unwrap_or_default(),
        }
    }

    fn capture(&mut self, store: &Store, id: &str) -> Result<(), Error> {
        let state = self.notes.get(id);
        if state.is_some_and(|s| s.deleted) {
            return Ok(());
        }
        let revision = store::revisions(store, id)?
            .first()
            .copied()
            .unwrap_or_default();
        if store::deleted(store, id)? {
            self.record(id, revision, None, true)?;
        } else if revision > 0 {
            let undone = store::import_undone(store, id, revision)?;
            if state.is_none_or(|s| s.revision != revision || s.undone != undone) {
                // Mesmo antes da primeira sincronização, o desfazer tem uma origem específica.
                if undone && state.is_none_or(|s| s.revision != revision) {
                    let original = store::read_committed_revision(store, id, revision)?;
                    self.record(id, revision, Some(&original), false)?;
                }
                // O arquivo ilegível não é exclusão nem prende as outras: vale a versão publicada.
                let note = (!undone)
                    .then(|| {
                        store
                            .latest(id)
                            .or_else(|_| store::read_committed_revision(store, id, revision))
                    })
                    .transpose()?;
                self.record(id, revision, note.as_ref(), false)?;
            }
        }
        Ok(())
    }

    fn record(
        &mut self,
        id: &str,
        revision: u64,
        note: Option<&Note>,
        deleted: bool,
    ) -> Result<(), Error> {
        let state = self.notes.entry(id.to_owned()).or_default();
        let operation = match note {
            Some(note) => Operation::Write(digest(&Content::from_note(note))?),
            None if deleted => Operation::Delete,
            None => Operation::Undo,
        };
        let header = Header {
            id: id.to_owned(),
            parents: state.heads.keys().cloned().collect(),
            operation,
        };
        let hash = digest(&header)?;
        state.revision = revision;
        state.deleted = deleted;
        state.undone = !deleted && note.is_none();
        state.heads.clear();
        state.heads.insert(
            hash.clone(),
            Source {
                revision,
                validity: note.map(|note| note.validity).unwrap_or_default(),
            },
        );
        self.append(header, hash)
    }

    fn append(&mut self, header: Header, hash: String) -> Result<(), Error> {
        let chain = self.head().advance(&hash)?.hash;
        self.entries.push(Entry {
            hash,
            chain,
            header,
        });
        Ok(())
    }

    fn commit(&self, store: &Store, pending: Vec<Publish>) -> Result<(), Error> {
        if pending.is_empty() {
            atomic_write(&file(store, JOURNAL)?, &encode(self)?)?;
        } else {
            for action in &pending {
                action.validate(store)?;
                // Registrado o lote, a nota que não pode ser trocada prenderia o acervo inteiro.
                if let Publish::Write(note) = action {
                    store.replaceable(&note.id)?;
                }
            }
            atomic_write(&file(store, STAGING)?, &encode(&(self, &pending))?)?;
            self.finish(store, &pending, sync_directory)?;
        }
        Ok(())
    }

    fn finish(
        &self,
        store: &Store,
        pending: &[Publish],
        sync: impl Fn(&std::path::Path) -> Result<(), Error>,
    ) -> Result<(), Error> {
        for action in pending {
            match action {
                Publish::Write(note) => {
                    let _ = store.note_path(&note.id)?;
                    // O processo pode cair entre a publicação e a confirmação.
                    if store::git::has_revision(&store.root, &note.id, note.revision)? {
                        let existing =
                            store::read_committed_revision(store, &note.id, note.revision)?;
                        if encode(&existing)? != encode(note)? {
                            return Err(Error::Conflict);
                        }
                        // O rename pode ter ocorrido antes de falhar a sincronização do diretório.
                        sync(&store.root)?;
                    } else {
                        let read = || store::read_uncommitted_file(store, &note.id, note.revision);
                        let ours = encode(note)?;
                        let left = match read() {
                            Ok(Some(existing)) if encode(&existing)? == ours => Some(existing),
                            // Só com o lote registrado: a queda no meio ainda publica a versão nova.
                            _ => {
                                store.set_aside_unreadable(&note.id)?;
                                read()?
                            }
                        };
                        if let Some(existing) = left {
                            if encode(&existing)? != ours {
                                return Err(Error::Conflict);
                            }
                            sync(&store.root)?;
                        }
                        store.publish_replica(note)?;
                    }
                }
                Publish::Delete(id, revision) => store.mark_deleted(id, *revision)?,
                Publish::Undo(id, revision) => store.undo_revision(id, *revision)?,
            }
        }
        atomic_write(&file(store, JOURNAL)?, &encode(self)?)?;
        fs::remove_file(file(store, STAGING)?)?;
        Ok(())
    }
}

impl State {
    fn conflicted(&self) -> bool {
        !self.deleted && !self.undone && self.heads.len() > 1
    }

    // A versão removida pode estar no Markdown mais recente ou ter causado um conflito.
    fn restore_survivor(
        &mut self,
        store: &Store,
        id: &str,
        pending: &mut Vec<Publish>,
    ) -> Result<(), Error> {
        let conflicted = self.heads.len() > 1;
        let source = self
            .heads
            .values_mut()
            .max_by_key(|source| source.revision)
            .ok_or(Error::Unavailable)?;
        if conflicted && source.revision == self.revision {
            return Ok(());
        }
        let mut note = match pending.iter().find_map(|action| match action {
            Publish::Write(note) if note.id == id && note.revision == source.revision => Some(note),
            _ => None,
        }) {
            Some(note) => note.clone(),
            None => source.read(store, id)?,
        };
        self.revision = self.revision.checked_add(1).ok_or(Error::Unavailable)?;
        source.revision = self.revision;
        note.revision = self.revision;
        note.validity = if conflicted {
            Validity::Conflicted
        } else {
            source.validity
        };
        pending.push(Publish::Write(note));
        Ok(())
    }

    fn merge(
        &mut self,
        header: &Header,
        hash: &str,
        data: Option<Content>,
        pending: &mut Vec<Publish>,
    ) -> Result<(), Error> {
        let mut validity = Validity::Current;
        match (&header.operation, data) {
            (Operation::Delete, None) => {
                self.deleted = true;
                self.heads.clear();
                pending.push(Publish::Delete(header.id.clone(), self.revision));
            }
            (Operation::Undo, None) => {
                if !self.undone && self.revision > 0 {
                    pending.push(Publish::Undo(header.id.clone(), self.revision));
                }
                self.undone = true;
                self.heads.clear();
            }
            (Operation::Write(expected), Some(data)) => {
                // O desfazer já cobriu seus ancestrais. Outras linhagens continuam válidas.
                if self.undone {
                    self.heads.clear();
                }
                self.undone = false;
                self.revision = self.revision.checked_add(1).ok_or(Error::Unavailable)?;
                let mut note = data.note(&header.id, self.revision)?;
                if digest(&data)? != *expected || digest(&Content::from_note(&note))? != *expected {
                    return Err(Error::Invalid);
                }
                validity = note.validity;
                if !self.heads.is_empty() {
                    note.validity = Validity::Conflicted;
                }
                pending.push(Publish::Write(note));
            }
            _ => return Err(Error::Invalid),
        }
        self.heads.insert(
            hash.to_owned(),
            Source {
                revision: self.revision,
                validity,
            },
        );
        Ok(())
    }
}

impl Source {
    fn read(&self, store: &Store, id: &str) -> Result<Note, Error> {
        let mut note = store::read_revision(store, id, self.revision)
            .or_else(|_| store::read_committed_revision(store, id, self.revision))?;
        note.validity = self.validity;
        Ok(note)
    }

    fn committed(&self, store: &Store, id: &str) -> Result<Note, Error> {
        let mut note = store::read_committed_revision(store, id, self.revision)?;
        note.validity = self.validity;
        Ok(note)
    }
}

// Uma edição por uma tela antiga não pode resolver versões que o dono ainda não viu.
pub(crate) fn has_conflict(store: &Store, id: &str) -> Result<bool, Error> {
    let path = file(store, JOURNAL)?;
    if !path.try_exists()? {
        return Ok(false);
    }
    let journal: Journal =
        serde_json::from_slice(&fs::read(path)?).map_err(|_| Error::Unavailable)?;
    Ok(journal
        .notes
        .get(id)
        .is_some_and(|state| state.heads.len() > 1))
}

// Marcado antes de alterar o Markdown. Uma queda só exige outra reconciliação.
pub(crate) fn dirty(store: &Store) -> Result<(), Error> {
    if file(store, JOURNAL)?.try_exists()? {
        let marker = file(store, DIRTY)?;
        if !marker.try_exists()? {
            atomic_write(&marker, b"1")?;
        }
    }
    Ok(())
}

// Chamada sob a trava, inclusive antes de uma edição local ou leitura do índice.
pub(crate) fn recover(store: &Store, history: Option<&str>) -> Result<(), Error> {
    recover_with(store, history, sync_directory)
}

fn sync_directory(_dir: &std::path::Path) -> Result<(), Error> {
    #[cfg(unix)]
    fs::File::open(_dir)?.sync_all()?;
    Ok(())
}

pub(super) fn recover_with(
    store: &Store,
    history: Option<&str>,
    sync: impl Fn(&std::path::Path) -> Result<(), Error>,
) -> Result<(), Error> {
    let path = file(store, STAGING)?;
    if path.try_exists()? {
        let (journal, pending): (Journal, Vec<Publish>) =
            serde_json::from_slice(&fs::read(path)?).map_err(|_| Error::Unavailable)?;
        // O histórico lê apenas o Markdown da nota, sem passar pelo índice compartilhado.
        if history.is_some_and(|id| pending.iter().all(|action| action.id() != id)) {
            return Ok(());
        }
        journal.finish(store, &pending, sync)?;
    }
    Ok(())
}

fn file(store: &Store, name: &str) -> Result<PathBuf, Error> {
    store.runtime_path(name)
}
