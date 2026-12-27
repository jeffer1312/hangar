//! O lote guarda só referências locais. O texto sai sempre da revisão vigente.

use std::collections::{BTreeMap, HashSet};

use crate::store::{self, Store, Validity};
use crate::{Error, fingerprint};

use super::{PROFILE, Unit};

const MAX_BYTES: usize = 22_000;
const OVERLAP: usize = 512;
const MAX_GROUPS: usize = 64;

pub(super) struct Source {
    pub(super) stamp: String,
    ids: Vec<String>,
}

/// Id, revisão e hash do trecho que ficou de fora.
pub(super) type Skipped = (String, u64, String);

pub(super) struct Manifest {
    pub(super) fingerprint: String,
    pub(super) distinct: usize,
    pub(super) parts: Vec<Part>,
    /// Os trechos de fora que ainda correspondem a uma nota vigente.
    pub(super) skipped: HashSet<Skipped>,
}

pub(super) struct Part {
    pub(super) id: String,
    pub(super) position: usize,
    pub(super) hash: String,
    pub(super) bytes: usize,
}

impl Source {
    // A revisão publicada é imutável. Conferir também os marcadores fora do SQLite
    // permite reconhecer exclusões e desfazimentos sem reler todos os corpos na busca.
    pub(super) fn read(store: &Store) -> Result<Self, Error> {
        let mut revisions = BTreeMap::new();
        let snapshot = store::current_revisions_snapshot(store)?;
        for id in store.active_ids()? {
            let Some(&revision) = snapshot.get(&id) else {
                continue;
            };
            // A ilegível entra com o carimbo do arquivo, que muda quando ela é consertada.
            revisions.insert(id.clone(), (revision, store.note_stamp(&id)));
        }
        // A falha que passou sozinha não muda o arquivo: a lista de ilegíveis é que traz a nota de volta.
        let left_out: Vec<String> = store
            .unreadable_locked()
            .unwrap_or_default()
            .into_iter()
            .map(|note| note.id)
            .collect();
        let stamp = digest(&(PROFILE, store.project_id()?, &revisions, left_out))?;
        Ok(Self {
            stamp,
            ids: revisions.into_keys().collect(),
        })
    }

    pub(super) fn manifest(
        &self,
        store: &Store,
        skipped: &HashSet<Skipped>,
    ) -> Result<Manifest, Error> {
        let mut parts = Vec::new();
        let mut left_out = HashSet::new();
        let mut hashes = HashSet::new();
        let mut content = Vec::new();
        for id in &self.ids {
            let Some(note) = store
                .latest_or_mark(id)?
                .filter(|note| note.validity == Validity::Current)
            else {
                continue;
            };
            let text = format!("# {}\n{}", note.title, note.body);
            content.push((id, note.revision, fingerprint(text.as_bytes())));
            for (position, part) in segments(&note.title, &note.body).enumerate() {
                let hash = fingerprint(part.as_bytes());
                let key = (id.clone(), note.revision, hash.clone());
                if skipped.contains(&key) {
                    left_out.insert(key);
                    continue;
                }
                hashes.insert(hash.clone());
                parts.push(Part {
                    id: id.clone(),
                    position,
                    hash,
                    bytes: part.len(),
                });
            }
        }
        Ok(Manifest {
            fingerprint: digest(&(PROFILE, store.project_id()?, content))?,
            distinct: hashes.len(),
            parts,
            skipped: left_out,
        })
    }
}

impl Part {
    pub(super) fn load(&self, store: &Store) -> Result<Unit, Error> {
        let note = store.latest(&self.id)?;
        let part = segments(&note.title, &note.body)
            .nth(self.position)
            .ok_or(Error::Conflict)?;
        if note.validity != Validity::Current
            || part.len() != self.bytes
            || fingerprint(part.as_bytes()) != self.hash
        {
            return Err(Error::Conflict);
        }
        Ok(Unit {
            hash: self.hash.clone(),
            text: part,
        })
    }
}

pub(super) fn segments<'a>(title: &'a str, body: &'a str) -> impl Iterator<Item = String> + 'a {
    let header = format!("# {title}\n");
    let limit = MAX_BYTES - header.len();
    sections(body)
        .into_iter()
        .flat_map(move |section| chunks(section, limit))
        .map(move |part| format!("{header}{part}"))
}

fn sections(body: &str) -> Vec<&str> {
    let mut starts = Vec::new();
    let mut offset = 0;
    let mut fence = None;
    for line in body.split_inclusive('\n') {
        let code = line.trim_start_matches(' ');
        if line.len() - code.len() <= 3 {
            if let Some((marker, count)) = fence {
                let rest = code.trim_start_matches(marker);
                if code.len() - rest.len() >= count && rest.trim().is_empty() {
                    fence = None;
                }
            } else if let Some(marker @ ('`' | '~')) = code.chars().next() {
                let rest = code.trim_start_matches(marker);
                let count = code.len() - rest.len();
                if count >= 3 && (marker != '`' || !rest.contains('`')) {
                    fence = Some((marker, count));
                }
            } else if code.starts_with("## ") || code.starts_with("##\t") {
                starts.push(offset);
            }
        }
        offset += line.len();
    }
    if starts.is_empty() {
        return vec![body];
    }
    if !body[..starts[0]].trim().is_empty() {
        starts.insert(0, 0);
    }
    // Muitos títulos curtos repetiriam o título da nota em milhares de entradas.
    let group = starts.len().div_ceil(MAX_GROUPS);
    (0..starts.len())
        .step_by(group)
        .map(|i| {
            let end = starts.get(i + group).copied().unwrap_or(body.len());
            body[starts[i]..end].trim()
        })
        .collect()
}

fn chunks(mut text: &str, limit: usize) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        if text.is_empty() {
            return None;
        }
        let end = text.floor_char_boundary(limit);
        let part = &text[..end];
        text = if end == text.len() {
            ""
        } else {
            &text[text.ceil_char_boundary(end - OVERLAP)..]
        };
        Some(part)
    })
}

fn digest(value: &impl serde::Serialize) -> Result<String, Error> {
    Ok(fingerprint(
        &serde_json::to_vec(value).map_err(|_| Error::Unavailable)?,
    ))
}
