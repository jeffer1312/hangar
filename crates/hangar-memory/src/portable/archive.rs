//! Leitura em memória de um pacote de projeto OKF. Nenhum caminho do pacote vira arquivo local.
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path};
use std::sync::LazyLock;

use flate2::read::GzDecoder;
use regex::{Captures, Regex};

use super::{Entry, Preview, decode, finish};
use crate::Error;

const UNPACKED: u64 = 16 * 1024 * 1024;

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
        if !kind.is_file() || file.size() > 256 * 1024 {
            return Err(Error::Invalid);
        }
        if !name.ends_with(".md") || name.starts_with('_') {
            continue;
        }
        let mut text = String::new();
        file.read_to_string(&mut text).map_err(|_| Error::Invalid)?;
        if name == "index.md" {
            if manifest
                || !text
                    .replace("\r\n", "\n")
                    .strip_prefix("---\n")
                    .and_then(|body| body.split_once("\n---"))
                    .is_some_and(|(head, _)| {
                        head.lines().any(|line| {
                            line.strip_prefix("okf_version:")
                                .is_some_and(|v| v.trim().trim_matches(['"', '\'']) == "0.2")
                        })
                    })
            {
                return Err(Error::Invalid);
            }
            manifest = true;
            continue;
        }
        if name.ends_with("/index.md") || name == "log.md" {
            continue;
        }
        let mut notes = decode(&text, Some(name))?;
        if notes.len() != 1 || pages.insert(name.to_owned(), notes.remove(0)).is_some() {
            return Err(Error::Invalid);
        }
    }
    if !manifest {
        return Err(Error::Invalid);
    }
    let mut entries = Vec::new();
    for (file, entry) in &pages {
        let body = links(file, &entry.body, &pages);
        entries.push(Entry {
            id: entry.id.clone(),
            title: entry.title.clone(),
            body,
        });
    }
    finish(entries)
}

fn links(name: &str, body: &str, pages: &BTreeMap<String, Entry>) -> String {
    static LINK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\[([^\]\n]*)\]\(([^()#\n]+\.md)(?:#[^()\n]*)?\)").unwrap());
    LINK.replace_all(body, |caps: &Captures<'_>| {
        let mut base = Path::new(name)
            .parent()
            .unwrap_or(Path::new(""))
            .to_path_buf();
        for part in Path::new(&caps[2]).components() {
            match part {
                Component::Normal(piece) => base.push(piece),
                Component::CurDir => {}
                Component::ParentDir if base.pop() => {}
                _ => return caps[0].to_owned(),
            }
        }
        let key = base.to_string_lossy().replace('\\', "/");
        match pages.get(&key) {
            Some(page) => format!("{} [[{}]]", &caps[1], page.id),
            None => caps[0].to_owned(),
        }
    })
    .into_owned()
}
