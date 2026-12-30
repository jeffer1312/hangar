//! Diário de cabeçalhos. A única cópia persistente do texto continua no Markdown.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::LazyLock;

use chrono::Utc;
use serde::{Deserialize, Serialize};

use hangar_core::fs::atomic_write;

use super::{Content, Cursor, Frame, Header, Operation, Stats, digest, encode, valid_hash};
use crate::Error;
use crate::store::{self, Note, Store, Validity};

const JOURNAL: &str = "replica.json";
const STAGING: &str = "replica.pending";
const DIRTY: &str = "replica.dirty";
/// Prazo para tentar de novo a versão recusada quando nada mudou nesta máquina.
const RETRY_SECS: i64 = 3600;
/// O mesmo prazo enquanto a falha é de disco, que costuma passar logo.
const PASSING_SECS: i64 = 60;
/// Cabeçalho cuja recusa se perdeu com o diário regravado pela versão anterior do programa.
const LOST: &str = "lost";
/// Versão pulada sem o cabeçalho: o id não é aceito aqui ou ela aponta para uma que foi pulada.
const BAD_ID: &str = "bad_id";

/// Muda a cada partida do servidor: a versão nova pode aceitar o que a anterior recusou.
static RUN: LazyLock<String> = LazyLock::new(|| hangar_core::ids::random_hex(4));

#[derive(Default, Deserialize, Serialize)]
pub(super) struct Journal {
    pub(super) entries: Vec<Entry>,
    notes: BTreeMap<String, State>,
    receipts: BTreeMap<String, Vec<String>>,
    /// Notas cujo texto vigente não pôde ser lido: o resto viaja e elas são tentadas a cada abertura.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    unread: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    held: Vec<Held>,
    /// A partida que já procurou o que a versão anterior do programa esqueceu.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    checked: String,
}

/// Mudança de outra máquina que esta recusou. O cabeçalho entrou sem o efeito dela.
#[derive(Deserialize, Serialize)]
pub(super) struct Held {
    pub(super) id: String,
    pub(super) reason: String,
    hash: String,
    pub(super) channel: String,
    /// Quantas mudanças do remetente vêm antes dela: é dali que ele repete.
    seq: u64,
    stamp: Option<String>,
    at: i64,
    /// Desde quando o motivo é o mesmo.
    #[serde(default)]
    since: i64,
    run: String,
    /// Pedida de novo e ainda não repetida: o pedido se repete em cada recibo até o trecho dela chegar.
    #[serde(default)]
    asked: bool,
}

impl Held {
    /// O pedido do que se perdeu e a versão pulada que não tem mais texto não são recusas: não vão para a
    /// tela.
    pub(super) fn listed(&self) -> bool {
        self.reason != LOST
    }

    /// A falha de disco que dura mais que o prazo passa a esperar como as outras recusas.
    fn passing(&self, now: i64) -> bool {
        self.reason == "io" && (self.since..self.since.saturating_add(RETRY_SECS)).contains(&now)
    }

    fn due(&self, now: i64, stamp: Option<&String>) -> bool {
        // Nestas, só outra versão do programa muda o resultado.
        if matches!(self.reason.as_str(), LOST | BAD_ID) {
            return self.run != *RUN;
        }
        let wait = if self.passing(now) { PASSING_SECS } else { RETRY_SECS };
        self.stamp.as_ref() != stamp
            || self.run != *RUN
            || !(self.at..self.at.saturating_add(wait)).contains(&now)
    }
}

#[derive(Deserialize, Serialize)]
pub(super) struct Entry {
    pub(super) hash: String,
    chain: String,
    header: Header,
}

#[derive(Clone, Default, Deserialize, Serialize)]
struct State {
    revision: u64,
    deleted: bool,
    undone: bool,
    heads: BTreeMap<String, Source>,
}

#[derive(Clone, Deserialize, Serialize)]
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
        let saved = load(store)?;
        let fresh = saved.is_none();
        let mut changed = fresh || marker.try_exists()?;
        let mut journal = saved.unwrap_or_default();
        let ids = if changed {
            store.known_ids()?
        } else {
            journal.unread.iter().cloned().collect()
        };
        for id in ids {
            changed |= journal.capture(store, &id)?;
        }
        // Uma vez por partida: sem ninguém com o texto, o pedido não se repete a cada volta.
        if journal.checked != *RUN {
            let unread = if fresh { Vec::new() } else { journal.recover_lost(store) };
            for id in unread {
                journal.leave_out(store, &id);
                let _ = journal.capture(store, &id)?;
            }
            journal.checked.clone_from(&RUN);
            changed = true;
        }
        if changed {
            atomic_write(&path, &encode(&journal)?)?;
            if marker.try_exists()? {
                fs::remove_file(marker)?;
            }
        }
        Ok(journal)
    }

    /// Anota a nota cujo texto não pôde ser lido; `true` só na primeira vez.
    fn leave_out(&mut self, store: &Store, id: &str) -> bool {
        let new = self.unread.insert(id.to_owned());
        if new {
            tracing::warn!(
                code = "memory_replica_note_unread",
                project = store.project_id().unwrap_or_default(),
                id,
                "texto da nota não pôde ser lido como foi registrado; as outras seguem e ela é tentada de novo"
            );
        }
        new
    }

    /// Como [Self::leave_out] para o que um lote não conseguiu levar, já gravando o diário.
    pub(super) fn leave_out_all(&mut self, store: &Store, ids: &[String]) -> Result<bool, Error> {
        let mut new = false;
        for id in ids {
            new |= self.leave_out(store, id);
        }
        if new {
            atomic_write(&file(store, JOURNAL)?, &encode(self)?)?;
        }
        Ok(new)
    }

    /// A versão anterior do programa regrava o diário sem `held` nem `unread`. A ponta sem texto e a
    /// remoção não aplicada são pedidas de novo a quem as mandou; devolve as notas cujo texto
    /// registrado não se lê, para saírem como revisão nova.
    fn recover_lost(&mut self, store: &Store) -> Vec<String> {
        let known = self.known();
        let parents: HashSet<&String> =
            self.entries.iter().flat_map(|entry| &entry.header.parents).collect();
        let mut unread = Vec::new();
        let mut missing = BTreeMap::new();
        for entry in &self.entries {
            let id = &entry.header.id;
            if !self.unread.contains(id) && self.frame(store, entry).1 {
                unread.push(id.clone());
            }
            // O diário com buraco não deixa de abrir por causa desta procura.
            if !parents.contains(&entry.hash)
                && self.held.iter().all(|held| held.hash != entry.hash)
                && !self.settled(&entry.header, &entry.hash, &known).unwrap_or(true)
            {
                missing.insert(&entry.hash, id);
            }
        }
        let mut found = BTreeMap::new();
        if !missing.is_empty() {
            for (channel, receipt) in &self.receipts {
                let mut position = Cursor::default();
                for chain in receipt {
                    for (hash, id) in &missing {
                        if position.advance(hash).is_ok_and(|next| next.hash == *chain) {
                            found.insert((channel, *hash), (position.seq, *id));
                        }
                    }
                    position = Cursor { seq: position.seq + 1, hash: chain.clone() };
                }
            }
        }
        // Com data zero, o pedido sai no primeiro contato.
        let found: Vec<Held> = found
            .into_iter()
            .map(|((channel, hash), (seq, id))| Held {
                id: id.clone(),
                reason: LOST.to_owned(),
                hash: hash.clone(),
                channel: channel.clone(),
                seq,
                stamp: None,
                at: 0,
                since: 0,
                run: String::new(),
                asked: false,
            })
            .collect();
        if !found.is_empty() {
            tracing::warn!(
                code = "memory_replica_note_lost",
                project = store.project_id().unwrap_or_default(),
                notes = found.len(),
                "mudanças de outra máquina registradas aqui sem o texto; pedidas de novo"
            );
            self.held.extend(found);
        }
        unread
    }

    /// Dá por atendidos os pedidos deste trecho do remetente, venha ou não o texto; `true` quando o
    /// trecho começa na posição pedida.
    pub(super) fn answered(
        &mut self,
        store: &Store,
        channel: &str,
        start: u64,
        end: u64,
    ) -> Result<bool, Error> {
        let mut first: Option<u64> = None;
        let mut changed = false;
        for held in self.held.iter_mut().filter(|held| held.asked && held.channel == channel) {
            first = Some(first.map_or(held.seq, |seq| seq.min(held.seq)));
            if held.seq == start || (start..end).contains(&held.seq) {
                held.asked = false;
                changed = true;
            }
        }
        if changed {
            atomic_write(&file(store, JOURNAL)?, &encode(self)?)?;
        }
        Ok(first == Some(start))
    }

    /// Até onde o remetente deve voltar para repetir o que esta máquina recusou. O recibo gravado não
    /// recua: o que ele já mandou depois dali continua entrando. Com `due`, pede também o que já vale
    /// tentar: o arquivo daqui mudou, o servidor reiniciou ou o prazo venceu. Com `complete`, o histórico
    /// do remetente chegou até o fim, e sai a recusa da versão que não está mais nele.
    pub(super) fn ask(
        &mut self,
        store: &Store,
        channel: &str,
        due: bool,
        complete: bool,
    ) -> Result<Option<Cursor>, Error> {
        if self.held.is_empty() {
            return Ok(None);
        }
        let known = self.known();
        let mut changed = self.release(&known)?;
        let now = Utc::now().timestamp();
        let receipt = self.receipts.get(channel).map_or(&[][..], Vec::as_slice);
        let position = |seq: usize| Cursor {
            seq: seq as u64,
            hash: seq.checked_sub(1).map(|last| receipt[last].clone()).unwrap_or_default(),
        };
        let index = |held: &Held| usize::try_from(held.seq).ok().filter(|seq| *seq < receipt.len());
        if complete {
            let before = self.held.len();
            self.held.retain(|held| {
                held.channel != channel
                    || index(held).is_some_and(|seq| {
                        position(seq).advance(&held.hash).is_ok_and(|next| next.hash == receipt[seq])
                    })
            });
            changed |= self.held.len() != before;
        }
        let mut back: Option<usize> = None;
        for held in self.held.iter_mut().filter(|held| held.channel == channel) {
            if due && !held.asked {
                let stamp = held_stamp(store, &held.id);
                if held.due(now, stamp.as_ref()) {
                    held.stamp = stamp;
                    held.at = now;
                    held.run.clone_from(&RUN);
                    held.asked = true;
                    changed = true;
                }
            }
            if !held.asked {
                continue;
            }
            match index(held) {
                Some(seq) => back = Some(back.map_or(seq, |other| other.min(seq))),
                // O histórico refeito ainda não chegou até aqui.
                None => {
                    held.asked = false;
                    changed = true;
                }
            }
        }
        let back = back.map(position);
        if changed {
            atomic_write(&file(store, JOURNAL)?, &encode(self)?)?;
        }
        Ok(back)
    }

    /// Quantas notas deste canal esperam fora.
    pub(super) fn refused(&self, channel: &str) -> usize {
        self.held
            .iter()
            .filter(|held| held.channel == channel && held.listed())
            .map(|held| &held.id)
            .collect::<BTreeSet<_>>()
            .len()
    }

    fn known(&self) -> HashMap<String, usize> {
        self.entries
            .iter()
            .enumerate()
            .map(|(index, entry)| (entry.hash.clone(), index))
            .collect()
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

    /// A mudança pronta para viajar e se faltou nela o texto vigente, que não está mais nem no
    /// arquivo nem no Git como foi registrado.
    pub(super) fn frame(&self, store: &Store, entry: &Entry) -> (Frame, bool) {
        let header = &entry.header;
        let id = &header.id;
        let mut content = None;
        let mut lost = false;
        if let Operation::Write(expected) = &header.operation
            && let Some(source) = self.notes.get(id).and_then(|s| s.heads.get(&entry.hash))
        {
            let registered = |note: Result<Note, Error>| {
                note.ok()
                    .map(|note| Content::from_note(&note))
                    .filter(|data| digest(data).is_ok_and(|hash| hash == *expected))
            };
            // O arquivo pode ter sido consertado à mão depois de o diário ler a versão do Git.
            content = registered(source.read(store, id))
                .or_else(|| registered(source.committed(store, id)));
            lost = content.is_none();
        }
        let frame = Frame {
            header: header.clone(),
            content,
        };
        (frame, lost)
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

    /// Se a mudança já vale aqui: a versão vigente é ela ou descende dela, ou a remoção já foi feita.
    fn settled(
        &self,
        header: &Header,
        hash: &str,
        known: &HashMap<String, usize>,
    ) -> Result<bool, Error> {
        let Some(state) = self.notes.get(&header.id) else {
            return Ok(false);
        };
        if state.deleted || state.heads.contains_key(hash) {
            return Ok(true);
        }
        match header.operation {
            Operation::Write(_) => {
                let mut from: Vec<_> = state.heads.keys().collect();
                // Uma importação independente pode ter substituído o marcador local de desfazer. O que
                // espera em `held` ainda não cobriu nada.
                from.extend(
                    self.entries
                        .iter()
                        .filter(|entry| {
                            entry.header.id == header.id
                                && matches!(entry.header.operation, Operation::Undo)
                                && self.held.iter().all(|held| held.hash != entry.hash)
                        })
                        .map(|entry| &entry.hash),
                );
                self.reaches(from, known, |candidate| candidate == hash)
            }
            Operation::Delete => Ok(false),
            Operation::Undo => self
                .reaches(header.parents.iter().collect(), known, |candidate| {
                    state.heads.contains_key(candidate)
                })
                .map(|current| !current),
        }
    }

    /// Procura nestas versões e em tudo o que elas substituíram.
    fn reaches<'a>(
        &'a self,
        mut from: Vec<&'a String>,
        known: &HashMap<String, usize>,
        found: impl Fn(&str) -> bool,
    ) -> Result<bool, Error> {
        let mut visited = HashSet::new();
        while let Some(candidate) = from.pop() {
            if found(candidate) {
                return Ok(true);
            }
            if visited.insert(candidate) {
                let index = known.get(candidate).ok_or(Error::Unavailable)?;
                from.extend(&self.entries[*index].header.parents);
            }
        }
        Ok(false)
    }

    /// Tira da espera o que já vale aqui; `true` quando algo saiu.
    fn release(&mut self, known: &HashMap<String, usize>) -> Result<bool, Error> {
        let mut done = HashSet::new();
        for held in &self.held {
            let Some(entry) = known.get(&held.hash).and_then(|index| self.entries.get(*index)) else {
                continue;
            };
            if self.settled(&entry.header, &held.hash, known)? {
                done.insert(held.hash.clone());
            }
        }
        self.held.retain(|held| !done.contains(&held.hash));
        Ok(!done.is_empty())
    }

    /// Põe a mudança na espera, no lugar da recusa anterior dela neste canal.
    fn hold(&mut self, store: &Store, channel: &str, seq: u64, id: &str, hash: &str, reason: &str) {
        let old = self
            .held
            .iter()
            .position(|held| held.channel == channel && held.hash == hash)
            .map(|index| self.held.remove(index));
        // Só na primeira falha: a repetição que falha de novo espera o prazo.
        let asked = old.is_none() && reason == "io";
        let old = old.filter(|old| old.reason == reason);
        if old.is_none() && reason != LOST {
            // O id recusado pode ser qualquer texto: não vai ao diário.
            tracing::warn!(
                code = "memory_replica_note_refused",
                project = store.project_id().unwrap_or_default(),
                id = if reason == BAD_ID { "" } else { id },
                reason,
                "mudança de outra máquina recusada nesta; as outras notas do lote entraram e ela é tentada de novo"
            );
        }
        let now = Utc::now().timestamp();
        self.held.push(Held {
            id: id.to_owned(),
            reason: reason.to_owned(),
            hash: hash.to_owned(),
            channel: channel.to_owned(),
            seq,
            stamp: held_stamp(store, id),
            at: now,
            since: old.map_or(now, |old| old.since),
            run: RUN.clone(),
            asked,
        });
    }

    /// Pula a versão cujo cabeçalho não pode entrar no diário. Cada uma espera na própria posição, também
    /// a que veio sem texto: a seguinte aponta para ela e só entra depois dela.
    fn skip(&mut self, store: &Store, channel: &str, seq: u64, header: &Header, hash: &str, text: bool) {
        let id = &header.id;
        if !matches!(header.operation, Operation::Write(_)) {
            // Excluída ou desfeita lá, a nota não falta mais aqui.
            for held in &mut self.held {
                if held.channel == channel && held.id == *id && held.reason == BAD_ID {
                    held.reason = LOST.to_owned();
                }
            }
        }
        if !text
            && let Some(held) =
                self.held.iter_mut().find(|held| held.channel == channel && held.hash == hash)
        {
            held.seq = seq;
            return;
        }
        // O id passou a ser aceito e as versões de antes ainda vão ser pedidas: esta vai atrás delas.
        let follows = store::valid_id(id)
            && self.held.iter().any(|held| {
                held.channel == channel
                    && held.id == *id
                    && held.seq < seq
                    && matches!(held.reason.as_str(), LOST | BAD_ID)
                    && (held.asked || held.run != *RUN)
            });
        self.hold(store, channel, seq, id, hash, if text { BAD_ID } else { LOST });
        if follows && let Some(held) = self.held.last_mut() {
            held.run.clear();
        }
    }

    /// O remetente repetiu o cabeçalho sem o texto: a recusa continua esperando, na posição de agora,
    /// e o que se perdeu não tem quem mande.
    fn resent(&mut self, channel: &str, hash: &str, seq: u64) -> bool {
        let before = self.held.len();
        self.held
            .retain(|held| held.listed() || held.channel != channel || held.hash != hash);
        let mut changed = self.held.len() != before;
        for held in &mut self.held {
            if held.channel == channel && held.hash == hash && held.seq != seq {
                held.seq = seq;
                changed = true;
            }
        }
        changed
    }

    /// Por que esta versão não entra nesta máquina agora. Nada é alterado aqui.
    fn refusal(
        store: &Store,
        id: &str,
        revision: u64,
        expected: &str,
        data: &Content,
    ) -> Result<Option<&'static str>, Error> {
        let intact = digest(data)? == expected
            && data
                .note(id, revision)
                .and_then(|note| digest(&Content::from_note(&note)))
                .is_ok_and(|hash| hash == expected);
        if !intact {
            return Ok(Some("bad_content"));
        }
        if let Some(reason) = blocked(store, id, revision)? {
            return Ok(Some(reason));
        }
        let taken = store::deleted(store, id)?
            || store::import_undone(store, id, revision)?
            || store::git::has_revision(&store.root, id, revision)?;
        Ok(taken.then_some("taken"))
    }

    /// `first` é a posição do primeiro cabeçalho no histórico do remetente. A versão ou a remoção que
    /// esta máquina não consegue aplicar entra só como cabeçalho, sem prender as outras do lote.
    pub(super) fn accept(
        &mut self,
        store: &Store,
        channel: &str,
        first: u64,
        start: u64,
        chain: Vec<String>,
        frames: Vec<Frame>,
    ) -> Result<Vec<String>, Error> {
        let mut known = self.known();
        let mut changed = false;
        let mut pending = Vec::new();
        let mut absent_deleted = Vec::new();
        for (seq, frame) in (first..).zip(frames) {
            let hash = digest(&frame.header)?;
            let Frame { header, content } = frame;
            let id = &header.id;
            let removal = !matches!(header.operation, Operation::Write(_));
            if !store::valid_id(id) {
                // Guardado, o cabeçalho seguiria daqui para uma terceira máquina, que na versão anterior
                // recusa o lote inteiro por causa dele.
                self.skip(store, channel, seq, &header, &hash, !removal && content.is_some());
                changed = true;
                continue;
            }
            let repeated = known.contains_key(&hash);
            if repeated
                && ((!removal && content.is_none()) || self.settled(&header, &hash, &known)?)
            {
                changed |= self.resent(channel, &hash, seq);
                continue;
            }
            if !header.parents.is_sorted()
                || header.parents.windows(2).any(|w| w[0] == w[1])
                || header.parents.iter().any(|parent| {
                    known
                        .get(parent)
                        .is_some_and(|&i| self.entries[i].header.id != *id)
                })
            {
                return Err(Error::Invalid);
            }
            if let Operation::Write(digest) = &header.operation
                && !valid_hash(digest)
            {
                return Err(Error::Invalid);
            }
            if header.parents.iter().any(|parent| !known.contains_key(parent)) {
                self.skip(store, channel, seq, &header, &hash, !removal && content.is_some());
                changed = true;
                continue;
            }
            let state = self.notes.entry(id.clone()).or_default();
            // O diário pode não ter registrado as revisões da nota que não conseguiu ler.
            let revision = if self.unread.contains(id) && !matches!(header.operation, Operation::Undo) {
                let published = store::revisions(store, id).ok().and_then(|all| all.first().copied());
                state.revision.max(published.unwrap_or_default())
            } else {
                state.revision
            };
            let mut refused = match (&header.operation, &content) {
                _ if state.deleted => None,
                (Operation::Write(_), None) => None,
                (Operation::Write(expected), Some(data)) => {
                    Self::refusal(store, id, revision.checked_add(1).ok_or(Error::Unavailable)?, expected, data)?
                }
                _ => blocked(store, id, revision)?,
            };
            // A nota que nunca entrou aqui não tem arquivo a apagar: basta registrar a remoção. Sem
            // conseguir ler o lugar dela, pode haver ali um texto daqui, e a remoção espera.
            let absent = removal
                && refused.is_some_and(|reason| reason != "io")
                && state.revision == 0
                && store::revisions(store, id)?.is_empty();
            if absent {
                refused = None;
            }
            if refused.is_none() && !state.deleted && (removal || content.is_some()) {
                let before = state.clone();
                state.revision = revision;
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
                if matches!((&header.operation, &content), (Operation::Undo, None))
                    && !state.undone
                    && !state.heads.is_empty()
                {
                    if previous != state.heads.len()
                        && state.restore_survivor(store, id, &mut pending).is_err()
                    {
                        // Sem ler a versão que sobra, desfazer deixaria a nota sem texto nenhum.
                        *state = before;
                        refused = Some("io");
                    }
                } else {
                    let mut unused = Vec::new();
                    let target = if absent { &mut unused } else { &mut pending };
                    state.merge(&header, &hash, content, target)?;
                    if absent && state.deleted {
                        absent_deleted.push(id.clone());
                    }
                    if !state.undone {
                        self.unread.remove(id);
                    }
                }
            }
            if let Some(reason) = refused {
                self.hold(store, channel, seq, id, &hash, reason);
                changed = true;
                if repeated {
                    continue;
                }
            } else {
                let before = self.held.len();
                self.held.retain(|held| held.hash != hash);
                changed |= self.held.len() != before;
                // O cabeçalho da remoção já seguiu para as outras máquinas quando chegou.
                if repeated && removal {
                    changed = true;
                    continue;
                }
            }
            // Uma terceira máquina pode já ter confirmado o cabeçalho sem o texto.
            known.insert(hash.clone(), self.entries.len());
            self.append(header, hash)?;
        }
        changed |= self.release(&known)?;
        if chain.is_empty() && pending.is_empty() && !changed && start > 0 {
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
        if !absent_deleted.is_empty() {
            // Antes do diário: na queda entre os dois, a abertura seguinte lê a exclusão no Git.
            dirty(store)?;
            for id in &absent_deleted {
                store.mark_absent_deleted(id)?;
            }
        }
        self.commit(store, pending)?;
        Ok(deleted)
    }

    /// Escolhe sozinho entre versões concorrentes: vence a de `updated_at` mais novo, com o
    /// hash desempatando. As duas máquinas aplicam a mesma regra às mesmas versões, gravam a
    /// mesma entrada e convergem; a versão preterida fica no histórico da nota.
    pub(super) fn settle(mut self, store: &Store) -> Result<(), Error> {
        // O que um Desfazer na espera já cobre não pode voltar como versão nova: a escolha fica entre as
        // outras, mesmo que ninguém repita esse Desfazer.
        let known = self.known();
        let mut undone = HashSet::new();
        let mut from: Vec<&String> = self
            .entries
            .iter()
            .filter(|entry| {
                matches!(entry.header.operation, Operation::Undo)
                    && self.held.iter().any(|held| held.hash == entry.hash)
            })
            .flat_map(|entry| &entry.header.parents)
            .collect();
        while let Some(hash) = from.pop() {
            if undone.insert(hash.clone())
                && let Some(&index) = known.get(hash)
            {
                from.extend(&self.entries[index].header.parents);
            }
        }
        let conflicted: Vec<String> = self
            .notes
            .iter()
            .filter(|(_, state)| state.conflicted())
            .map(|(id, _)| id.clone())
            .collect();
        let mut pending = Vec::new();
        let mut left_out = false;
        for id in conflicted {
            let state = self.notes.get(&id).ok_or(Error::Unavailable)?;
            let revision = state.revision.checked_add(1).ok_or(Error::Unavailable)?;
            let mut unread = false;
            let mut chosen: Option<(String, Note)> = None;
            for (hash, source) in state.heads.iter().filter(|(hash, _)| !undone.contains(*hash)) {
                let Ok(note) = source.read(store, &id) else {
                    unread = true;
                    continue;
                };
                let newer = chosen.as_ref().is_none_or(|(best, current)| {
                    (note.updated_at, hash) > (current.updated_at, best)
                });
                if newer {
                    chosen = Some((hash.clone(), note));
                }
            }
            // Uma falha passageira não pode dar a vez à versão velha: só a que segue ilegível na
            // volta seguinte fica de fora da escolha.
            if unread && self.leave_out(store, &id) {
                left_out = true;
                continue;
            }
            let Some((_, mut note)) = chosen else { continue };
            if blocked(store, &id, revision)?.is_some() {
                continue;
            }
            note.revision = revision;
            self.record(&id, revision, Some(&note), false)?;
            pending.push(Publish::Write(note));
        }
        if pending.is_empty() && !left_out {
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

    /// Registra a versão vigente da nota; `true` quando o diário mudou. A que não pode ser lida
    /// fica de fora até voltar, sem prender as outras.
    fn capture(&mut self, store: &Store, id: &str) -> Result<bool, Error> {
        let before = self.entries.len();
        if self.observe(store, id).is_err() {
            return Ok(self.leave_out(store, id) || self.entries.len() > before);
        }
        if self.entries.len() > before {
            return Ok(true);
        }
        if !self.unread.contains(id) {
            return Ok(false);
        }
        let written = self.notes.get(id).filter(|state| !state.deleted && !state.undone);
        if let Some(state) = written {
            // O cabeçalho já saiu sem o texto: só uma revisão nova faz o texto viajar.
            if state.conflicted() || !republish(store, id)? || self.observe(store, id).is_err() {
                return Ok(false);
            }
        }
        self.unread.remove(id);
        Ok(true)
    }

    fn observe(&mut self, store: &Store, id: &str) -> Result<(), Error> {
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
        self.unread.remove(id);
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
                if store.obstacle(action.id())?.is_some() {
                    return Err(Error::Unavailable);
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
        let mut displaced = false;
        let mut removed = Vec::new();
        // Relido a cada nota, um lote num acervo grande segurava a trava por minutos.
        let mut catalog = None;
        for action in pending {
            match action {
                Publish::Write(note) => {
                    let _ = store.note_path(&note.id)?;
                    let ours = encode(note)?;
                    // O processo pode cair entre a publicação e a confirmação.
                    let published = store::git::has_revision(&store.root, &note.id, note.revision)?;
                    if published || store::deleted(store, &note.id)? {
                        let same = published
                            && store::read_committed_revision(store, &note.id, note.revision)
                                .and_then(|existing| encode(&existing))
                                .is_ok_and(|existing| existing == ours);
                        if !same {
                            // Recusar aqui prenderia o projeto para sempre num lote já registrado.
                            store.keep_received(note)?;
                            displaced = true;
                        }
                        // O rename pode ter ocorrido antes de falhar a sincronização do diretório.
                        sync(&store.root)?;
                    } else {
                        let left = store::read_uncommitted_file(store, &note.id, note.revision);
                        if matches!(left, Ok(Some(existing)) if encode(&existing)? == ours) {
                            sync(&store.root)?;
                        } else {
                            // Só com o lote registrado: a queda no meio ainda publica a versão nova.
                            store.set_aside(&note.id)?;
                        }
                        store.publish_replica(note, &mut catalog)?;
                    }
                }
                Publish::Delete(id, revision) => {
                    store.set_aside(id)?;
                    if let Some(catalog) = &mut catalog {
                        catalog.remove(id);
                    }
                    removed.push((id.clone(), *revision));
                }
                Publish::Undo(id, revision) => {
                    store.set_aside(id)?;
                    store.undo_revision(id, *revision, &mut catalog)?;
                }
            }
        }
        store.mark_deleted_batch(&removed)?;
        atomic_write(&file(store, JOURNAL)?, &encode(self)?)?;
        if displaced {
            // O diário registrou a versão que não coube: a abertura seguinte confere o que vale.
            dirty(store)?;
        }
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
    Ok(load(store)?.is_some_and(|journal| {
        journal
            .notes
            .get(id)
            .is_some_and(|state| state.heads.len() > 1)
    }))
}

/// As notas mudadas em duas máquinas ao mesmo tempo, à espera do dono.
pub(crate) fn conflicts(store: &Store) -> Result<BTreeSet<String>, Error> {
    Ok(load(store)?.map(|journal| journal.notes.into_iter().filter(|(_, state)| state.heads.len() > 1).map(|(id, _)| id).collect()).unwrap_or_default())
}

/// Mudanças de outras máquinas que esperam fora desta.
pub(super) fn held(store: &Store) -> Result<Vec<Held>, Error> {
    Ok(load(store)?.map(|journal| journal.held).unwrap_or_default())
}

fn load(store: &Store) -> Result<Option<Journal>, Error> {
    let path = file(store, JOURNAL)?;
    if !path.try_exists()? {
        return Ok(None);
    }
    serde_json::from_slice(&fs::read(path)?)
        .map(Some)
        .map_err(|_| Error::Unavailable)
}

/// O que impede trocar ou apagar a nota: o lugar do arquivo ou as referências dela no Git.
fn blocked(store: &Store, id: &str, revision: u64) -> Result<Option<&'static str>, Error> {
    if let Some(reason) = store.obstacle(id)? {
        return Ok(Some(reason));
    }
    let refs = store::revisions(store, id)
        .and_then(|_| store::deleted(store, id))
        .and_then(|_| store::import_undone(store, id, revision))
        .and_then(|_| store::git::has_revision(&store.root, id, revision));
    if refs.is_ok() {
        return Ok(None);
    }
    // O Git inteiro fora do ar não é defeito de uma nota.
    let _ = store::current_revisions_snapshot(store)?;
    Ok(Some("io"))
}

fn held_stamp(store: &Store, id: &str) -> Option<String> {
    store::valid_id(id).then(|| store.place_stamp(id)).flatten()
}

/// Grava o arquivo de agora como revisão nova; `false` quando não deu para ler ou copiar. A data fica
/// a mesma: não houve edição nova.
fn republish(store: &Store, id: &str) -> Result<bool, Error> {
    let Ok(mut note) = store.latest(id) else {
        return Ok(false);
    };
    note.revision = note.revision.checked_add(1).ok_or(Error::Unavailable)?;
    // Sem a cópia, o que só está no arquivo se perderia: a nota espera e é tentada de novo.
    if store.copy_aside(id).is_err() {
        return Ok(false);
    }
    dirty(store)?;
    store.publish_replica(&note, &mut None)?;
    Ok(true)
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
