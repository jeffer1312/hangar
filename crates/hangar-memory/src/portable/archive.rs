//! Leitura e empacotamento em memória de um bundle de projeto OKF v0.2.
//! Nenhum caminho do pacote vira arquivo local.

use std::collections::BTreeMap;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use regex::{Captures, Regex};

use super::{Entry, Preview, assign_ids, decode_okf, final_ids, finish};
use crate::Error;
use crate::store::{Store, okf, reject_symlink};

const UNPACKED: u64 = 16 * 1024 * 1024;
const MAX_FILE_BYTES: u64 = 256 * 1024;
const LINK_PASSES: usize = 16;

pub(super) fn parse(bytes: &[u8]) -> Result<Preview, Error> {
    let mut data = Vec::new();
    GzDecoder::new(bytes)
        .take(UNPACKED + 1)
        .read_to_end(&mut data)
        .map_err(|_| Error::Invalid)?;
    if data.len() as u64 > UNPACKED {
        return Err(Error::Invalid);
    }
    let mut tar = tar::Archive::new(data.as_slice());
    let mut pages = BTreeMap::new();
    let mut manifest = false;
    for item in tar.entries().map_err(|_| Error::Invalid)? {
        let mut file = item.map_err(|_| Error::Invalid)?;
        let path = file.path().map_err(|_| Error::Invalid)?.into_owned();
        let name = path
            .to_str()
            .ok_or(Error::Invalid)?
            .trim_start_matches("./");
        if path
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
            || name.contains(['\\', ':'])
            || name.len() > 1024
        {
            return Err(Error::Invalid);
        }
        let kind = file.header().entry_type();
        if kind.is_dir() {
            continue;
        }
        if !kind.is_file() || file.size() > MAX_FILE_BYTES {
            return Err(Error::Invalid);
        }
        if !name.ends_with(".md") || name.starts_with('.') {
            continue;
        }
        let mut text = String::new();
        file.read_to_string(&mut text).map_err(|_| Error::Invalid)?;
        if name == "index.md" {
            if manifest || !okf::has_version_0_2(&text) {
                return Err(Error::Invalid);
            }
            manifest = true;
            continue;
        }
        if name.ends_with("/index.md") || name == "log.md" || name.ends_with("/log.md") {
            continue;
        }
        let entry = decode_okf(&text, name)?;
        if pages.insert(name.to_owned(), entry).is_some() {
            return Err(Error::Invalid);
        }
    }
    if !manifest {
        return Err(Error::Invalid);
    }
    assign_ids(pages.values_mut());
    // Resolver os links muda os corpos, e com eles a desambiguação e a deduplicação dos homônimos:
    // repete até cada arquivo manter o ID para o qual os links dos outros apontam.
    for _ in 0..LINK_PASSES {
        let entries: Vec<Entry> = pages
            .iter()
            .map(|(file, entry)| Entry {
                id: entry.id.clone(),
                title: entry.title.clone(),
                body: rewrite_links(file, &entry.body, |key| {
                    pages.get(key).map(|page| (page.id.as_str(), page.title.as_str()))
                }),
                kind: entry.kind,
                legacy_id: entry.legacy_id.clone(),
                dir: entry.dir.clone(),
            })
            .collect();
        let ids = final_ids(&entries);
        if entries.iter().zip(&ids).all(|(entry, id)| entry.id == *id) {
            return finish(entries);
        }
        for (page, id) in pages.values_mut().zip(ids) {
            page.id = id;
        }
    }
    Err(Error::Invalid)
}

/// Empacota as notas vigentes do projeto em um bundle OKF v0.2 (`.tar.gz`).
pub(super) fn pack(store: &Store) -> Result<Vec<u8>, Error> {
    let notes = store.complete_notes()?;
    if notes.len() > super::MAX_ENTRIES {
        return Err(Error::Invalid);
    }
    let mut archive = tar::Builder::new(Vec::new());
    let indexes = okf::render_indexes(&notes.iter().collect::<Vec<_>>());
    let categories_fit = indexes
        .categories
        .values()
        .all(|cat_md| cat_md.len() as u64 <= MAX_FILE_BYTES);
    // Sem o índice de alguma categoria, a raiz aponta direto para as notas e não deixa link quebrado.
    let index_md = if categories_fit && indexes.root.len() <= MAX_FILE_BYTES as usize {
        indexes.root
    } else {
        okf::render_index_bounded(&notes, MAX_FILE_BYTES as usize)
    };
    append_file(&mut archive, "index.md", index_md.as_bytes())?;
    for (dir, cat_md) in &indexes.categories {
        if cat_md.len() as u64 <= MAX_FILE_BYTES {
            append_file(&mut archive, &format!("{dir}/index.md"), cat_md.as_bytes())?;
        }
    }
    let log_path = store.root.join("log.md");
    reject_symlink(&log_path)?;
    match fs::read(&log_path) {
        Ok(bytes) if bytes.len() as u64 <= MAX_FILE_BYTES => {
            append_file(&mut archive, "log.md", &bytes)?;
        }
        Ok(_) => {}
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(err.into()),
    }
    for note in &notes {
        let content = okf::render_note(note)?;
        if content.len() as u64 > MAX_FILE_BYTES {
            return Err(Error::Invalid);
        }
        append_file(&mut archive, &format!("{}.md", note.id), content.as_bytes())?;
    }
    let tar_bytes = archive.into_inner().map_err(|_| Error::Unavailable)?;
    if tar_bytes.len() as u64 > UNPACKED {
        return Err(Error::Invalid);
    }
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(&tar_bytes).map_err(|_| Error::Unavailable)?;
    gz.finish().map_err(|_| Error::Unavailable)
}

fn append_file(archive: &mut tar::Builder<Vec<u8>>, name: &str, bytes: &[u8]) -> Result<(), Error> {
    let mut header = tar::Header::new_gnu();
    header.set_size(bytes.len() as u64);
    header.set_mode(0o600);
    header.set_cksum();
    archive
        .append_data(&mut header, name, bytes)
        .map_err(|_| Error::Unavailable)
}

/// Troca o destino dos links `.md` que `target` reconhece pelo ID dele. `target` recebe o caminho
/// resolvido a partir de `name` e devolve o ID e o rótulo para link sem texto.
pub(super) fn rewrite_links<'p>(
    name: &str,
    body: &str,
    target: impl Fn(&str) -> Option<(&'p str, &'p str)>,
) -> String {
    static LINK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"\[([^\]\n]*)\]\(([^()#\s\n]+\.md)(?:#[^()\s\n]*)?(?:\s+(?:"[^"\n]*"|'[^'\n]*'))?\)"#,
        )
        .unwrap()
    });
    LINK.replace_all(body, |caps: &Captures<'_>| {
        let dest = &caps[2];
        if dest.contains("://") {
            return caps[0].to_owned();
        }
        let (mut base, rel) = if let Some(stripped) = dest.strip_prefix('/') {
            (PathBuf::new(), stripped)
        } else {
            (
                Path::new(name)
                    .parent()
                    .unwrap_or(Path::new(""))
                    .to_path_buf(),
                dest,
            )
        };
        for part in Path::new(rel).components() {
            match part {
                Component::Normal(piece) => base.push(piece),
                Component::CurDir => {}
                Component::ParentDir if base.pop() => {}
                _ => return caps[0].to_owned(),
            }
        }
        let key = base.to_string_lossy().replace('\\', "/");
        match target(&key) {
            Some((id, title)) => {
                let label = if caps[1].trim().is_empty() {
                    title
                } else {
                    &caps[1]
                };
                format!("[{label}](/{id}.md)")
            }
            None => caps[0].to_owned(),
        }
    })
    .into_owned()
}
