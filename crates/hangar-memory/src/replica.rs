//! Sincronização de um projeto já autorizado nas duas pontas.
//! A posição pertence ao diário de uma máquina. A identidade de uma mudança
//! depende do conteúdo e das versões que ela substitui, em qualquer máquina.

mod journal;

use std::sync::LazyLock;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chrono::{DateTime, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::store::{self, Kind, Note, Store, Unreadable, Validity};
use crate::{Error, fingerprint};
use journal::Journal;

pub(crate) use journal::{conflicts, dirty, has_conflict, recover};

const VERSION: u8 = 1;
const MAX_BYTES: usize = 180 * 1024;

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Cursor {
    pub seq: u64,
    pub hash: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    version: u8,
    pub after: Cursor,
    pub end: Cursor,
    replaces: Option<Cursor>,
    pub more: bool,
    frames: Vec<Frame>,
}

impl Batch {
    /// Em dia, o remetente manda o lote vazio a cada volta, só para confirmar a posição.
    pub fn has_changes(&self) -> bool {
        !self.frames.is_empty() || self.replaces.is_some()
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Stats {
    pub head: Cursor,
    pub notes: usize,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Frame {
    header: Header,
    // Revisões superadas levam só a ligação causal, sem o texto antigo.
    content: Option<Content>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Header {
    id: String,
    parents: Vec<String>,
    operation: Operation,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Operation {
    Write(String),
    Delete,
    Undo,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Content {
    title: String,
    // O escape de caracteres de controle no JSON pode estourar o limite do lote.
    body_base64: String,
    kind: Kind,
    evidence: Option<String>,
    pinned: bool,
    validity: Validity,
    updated_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    reviewed_versions: Vec<String>,
}

impl Cursor {
    fn advance(&self, hash: &str) -> Result<Self, Error> {
        Ok(Self {
            seq: self.seq.checked_add(1).ok_or(Error::Invalid)?,
            hash: digest(&(VERSION, &self.hash, hash))?,
        })
    }
}

impl Content {
    fn from_note(note: &Note) -> Self {
        Self {
            title: portable(&note.title),
            body_base64: STANDARD.encode(portable(&note.body)),
            kind: note.kind,
            evidence: note.evidence.as_deref().map(portable),
            pinned: note.pinned,
            validity: note.validity,
            updated_at: note.updated_at,
            reviewed_versions: note.reviewed_versions.clone(),
        }
    }

    fn note(&self, id: &str, revision: u64) -> Result<Note, Error> {
        let bytes = STANDARD
            .decode(&self.body_base64)
            .map_err(|_| Error::Invalid)?;
        let mut note = Note {
            id: id.to_owned(),
            revision,
            title: self.title.clone(),
            body: String::from_utf8(bytes).map_err(|_| Error::Invalid)?,
            kind: self.kind,
            evidence: self.evidence.clone(),
            pinned: self.pinned,
            validity: self.validity,
            updated_at: self.updated_at,
            links: Vec::new(),
            backlinks: Vec::new(),
            reviewed_versions: self.reviewed_versions.clone(),
        };
        store::sanitize(&mut note)?;
        Ok(note)
    }
}

/// Identifica a versão de uma fonte mesmo quando a outra máquina numerou
/// as revisões de modo diferente e recebeu só o conteúdo portátil.
///
/// # Errors
/// [Error::Invalid] se os campos da nota não puderem ser serializados.
pub fn version_hash(note: &Note) -> Result<String, Error> {
    digest(&(VERSION, &note.id, Content::from_note(note)))
}

/// Conta as notas. Versões concorrentes gravadas antes da escolha automática se resolvem aqui.
///
/// # Errors
/// [Error::Unavailable] se o diário ou uma revisão estiver ilegível.
pub fn status(store: &Store) -> Result<Stats, Error> {
    let _guard = store.lock()?;
    let journal = Journal::open(store)?;
    if !journal.conflicted() {
        return Ok(journal.status());
    }
    journal.settle(store)?;
    Ok(Journal::open(store)?.status())
}

/// Confere o prefixo exato, inclusive depois de restaurar um backup.
///
/// # Errors
/// [Error::Unavailable] se o diário não puder ser lido.
pub fn is_current(store: &Store, cursor: &Cursor) -> Result<bool, Error> {
    let _guard = store.lock()?;
    Ok(Journal::open(store)?.contains(cursor))
}

/// Retorna a última posição gravada do remetente neste canal.
///
/// # Errors
/// [Error::Invalid] para canal inválido e [Error::Unavailable] para falha de leitura.
pub fn received(store: &Store, channel: &str) -> Result<Cursor, Error> {
    let _guard = store.lock()?;
    Journal::open(store)?.received(channel)
}

/// Monta um lote que cabe no limite já descontado o envelope de rede.
/// Um cursor de outro histórico reinicia a cópia sem apagar mudanças locais.
/// Se o backup também preservou o cursor de um lote incompleto, reinicie do
/// cursor zero para reenviar o texto das versões que voltaram a ser vigentes.
///
/// # Errors
/// [Error::Invalid] se o teto não comportar a próxima mudança.
/// [Error::Unavailable] se o diário não puder ser lido.
pub fn batch(store: &Store, after: &Cursor, max_bytes: usize) -> Result<Batch, Error> {
    let _guard = store.lock()?;
    let mut journal = Journal::open(store)?;
    let (batch, lost) = assemble(store, &journal, after, max_bytes)?;
    if !journal.leave_out_all(store, &lost)? {
        return Ok(batch);
    }
    // Reabrir publica como revisão nova o arquivo que ainda se lê, e o texto dele já vai agora.
    let mut journal = Journal::open(store)?;
    let (batch, lost) = assemble(store, &journal, after, max_bytes)?;
    let _ = journal.leave_out_all(store, &lost)?;
    Ok(batch)
}

/// O lote e as notas que foram nele sem o texto vigente, por não poderem ser lidas.
fn assemble(
    store: &Store,
    journal: &Journal,
    after: &Cursor,
    max_bytes: usize,
) -> Result<(Batch, Vec<String>), Error> {
    let replaces = (!journal.contains(after)).then(|| after.clone());
    let after = if replaces.is_some() {
        Cursor::default()
    } else {
        after.clone()
    };
    let mut result = Batch {
        version: VERSION,
        replaces,
        after: after.clone(),
        end: after,
        more: true,
        frames: Vec::new(),
    };
    let limit = max_bytes.min(MAX_BYTES);
    let mut used = 0;
    let mut unread = Vec::new();
    for entry in journal.entries.iter().skip(result.after.seq as usize) {
        let (frame, lost) = journal.frame(store, entry);
        let size = encode(&frame)?.len() + usize::from(!result.frames.is_empty());
        let end = result.end.advance(&entry.hash)?;
        let more = end.seq < journal.entries.len() as u64;
        let overhead = encode(&Batch {
            version: VERSION,
            replaces: result.replaces.clone(),
            after: result.after.clone(),
            end: end.clone(),
            more,
            frames: Vec::new(),
        })?
        .len();
        if overhead + used + size > limit {
            if result.frames.is_empty() {
                return Err(Error::Invalid);
            }
            break;
        }
        if lost {
            unread.push(frame.header.id.clone());
        }
        result.frames.push(frame);
        used += size;
        result.end = end;
        result.more = more;
    }
    if result.frames.is_empty() {
        result.more = false;
        if encode(&result)?.len() > limit {
            return Err(Error::Invalid);
        }
    }
    Ok((result, unread))
}

/// Mudanças que vieram por estes canais e esta máquina recusou; sem `channels`, de todos.
///
/// # Errors
/// [Error::Unavailable] se o diário não puder ser lido.
pub fn refused(store: &Store, channels: Option<&[String]>) -> Result<Vec<Unreadable>, Error> {
    let mut seen = std::collections::BTreeSet::new();
    Ok(journal::held(store)?
        .into_iter()
        .filter(|held| held.listed() && channels.is_none_or(|open| open.contains(&held.channel)))
        .filter(|held| seen.insert(held.id.clone()))
        .map(|held| Unreadable {
            id: held.id,
            reason: held.reason,
        })
        .collect())
}

/// Aplica um lote já autenticado. Uma lacuna devolve a posição para reenvio, e a mudança recusada
/// também: na primeira falha de disco e depois quando vale tentar de novo.
/// O cursor só é confirmado após publicar os arquivos e invalidar os índices.
///
/// # Errors
/// [Error::Invalid] se a versão, sequência ou conteúdo não conferir.
/// [Error::Unavailable] em falha de persistência.
pub fn apply(store: &Store, channel: &str, batch: Batch) -> Result<Cursor, Error> {
    apply_reporting(store, channel, batch).map(|applied| applied.cursor)
}

/// O que o remetente e o dono precisam saber de um lote aplicado.
pub struct Applied {
    pub cursor: Cursor,
    /// IDs que o lote excluiu neste store. A exclusão que só se completa na recuperação de uma
    /// publicação interrompida não entra.
    pub deleted: Vec<String>,
    /// Quantas notas deste canal esperam fora, recusadas.
    pub refused: usize,
}

/// Como [apply], com o que ficou de fora.
///
/// # Errors
/// Como em [apply].
pub fn apply_reporting(store: &Store, channel: &str, batch: Batch) -> Result<Applied, Error> {
    if batch.version != VERSION
        || encode(&batch)?.len() > MAX_BYTES
        || (batch.frames.is_empty() && batch.more)
    {
        return Err(Error::Invalid);
    }
    let _guard = store.lock()?;
    let complete = !batch.more;
    let (mut cursor, deleted, answered) = take(store, channel, batch)?;
    let mut journal = Journal::open(store)?;
    // O lote que não encaixou só devolve a posição gravada: pedir por cima prenderia um remetente que
    // refez o histórico.
    if let Some(answered) = answered {
        if answered {
            // Repetida a página pedida, o remetente volta para onde estava em vez de repetir as outras.
            cursor = journal.received(channel)?;
        }
        // Um pedido novo só depois de um lote que não era repetição: as mudanças novas não esperam.
        if let Some(back) = journal.ask(store, channel, !answered, complete)?
            && back.seq < cursor.seq
        {
            cursor = back;
        }
    }
    Ok(Applied {
        cursor,
        deleted,
        refused: journal.refused(channel),
    })
}

/// A posição confirmada, os IDs excluídos e se o lote repetiu a página pedida; `None` no lote que não
/// encaixa, que só devolve a posição.
fn take(store: &Store, channel: &str, batch: Batch) -> Result<(Cursor, Vec<String>, Option<bool>), Error> {
    let mut journal = Journal::open(store)?;
    let cursor = journal.received(channel)?;
    if batch
        .replaces
        .as_ref()
        .is_some_and(|old| *old != cursor || batch.after != Cursor::default())
    {
        return Ok((cursor, Vec::new(), None));
    }
    let start = batch.after.seq;
    let mut end = batch.after.clone();
    let mut chain = Vec::with_capacity(batch.frames.len());
    for frame in &batch.frames {
        end = end.advance(&digest(&frame.header)?)?;
        chain.push(end.hash.clone());
    }
    if end != batch.end {
        return Err(Error::Invalid);
    }
    let fits = batch.replaces.is_some() || journal.matches_prefix(channel, &batch.after, &chain);
    if !fits {
        return Ok((cursor, Vec::new(), None));
    }
    let answered = journal.answered(store, channel, start, end.seq)?;
    if batch.replaces.is_none() {
        // Um backup pode reenviar o mesmo prefixo com texto que antes não era vigente.
        if end.seq <= cursor.seq {
            let mut deleted = Vec::new();
            if batch.frames.is_empty() {
                // Versões que a versão anterior deixou em conflito também se resolvem aqui.
                if journal.conflicted() {
                    journal.settle(store)?;
                }
            } else {
                deleted = journal.accept(store, channel, start, cursor.seq, Vec::new(), batch.frames)?;
                Journal::open(store)?.settle(store)?;
            }
            // Confirme só a página reaplicada. O próximo lote pode completar mais cabeçalhos.
            return Ok((end, deleted, Some(answered)));
        }
    }
    let deleted = journal.accept(store, channel, start, start, chain, batch.frames)?;
    Journal::open(store)?.settle(store)?;
    Ok((end, deleted, Some(answered)))
}

fn portable(text: &str) -> String {
    static PRIVATE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)(?:[a-z]:[\\/]users|/(?:users|home|root|tmp|private|var/folders)|~)[\\/][^\s"'<>()]*"#)
            .expect("expressão de caminho pessoal")
    });
    PRIVATE
        .replace_all(text, |found: &regex::Captures<'_>| {
            if found[0].len() < "…".len() {
                "*"
            } else {
                "…"
            }
        })
        .into_owned()
}

fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>, Error> {
    serde_json::to_vec(value).map_err(|_| Error::Invalid)
}

fn digest<T: Serialize>(value: &T) -> Result<String, Error> {
    Ok(fingerprint(&encode(value)?))
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests;
