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

pub(super) struct Manifest {
    pub(super) fingerprint: String,
    pub(super) distinct: usize,
    pub(super) bytes: usize,
    pub(super) parts: Vec<Part>,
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
        for entry in store.root.read_dir()? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|name| name.strip_prefix("note-")) else {
                continue;
            };
            let dir = entry.path();
            if !entry.file_type()?.is_dir() {
                return Err(Error::Unavailable);
            }
            if store::deleted(&dir)? {
                continue;
            }
            let Some(&revision) = store::revisions(&dir)?.first() else {
                continue;
            };
            if store::import_undone(&dir, revision)? {
                continue;
            }
            let metadata = dir.join(format!("{revision}.md")).symlink_metadata()?;
            revisions.insert(
                id.to_owned(),
                (revision, metadata.len(), metadata.modified()?),
            );
        }
        let stamp = digest(&(PROFILE, store.project_id()?, &revisions))?;
        Ok(Self {
            stamp,
            ids: revisions.into_keys().collect(),
        })
    }

    pub(super) fn manifest(&self, store: &Store) -> Result<Manifest, Error> {
        let mut parts = Vec::new();
        let mut hashes = HashSet::new();
        let mut bytes = 0;
        let mut content = Vec::new();
        for id in &self.ids {
            let note = store.latest(id)?;
            if note.validity != Validity::Current {
                continue;
            }
            let text = format!("# {}\n{}", note.title, note.body);
            content.push((id, note.revision, fingerprint(text.as_bytes())));
            for (position, part) in segments(&note.title, &note.body).enumerate() {
                let hash = fingerprint(part.as_bytes());
                if hashes.insert(hash.clone()) {
                    bytes += part.len();
                }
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
            bytes,
            parts,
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

fn segments<'a>(title: &'a str, body: &'a str) -> impl Iterator<Item = String> + 'a {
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
