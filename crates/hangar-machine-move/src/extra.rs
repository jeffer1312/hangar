//! Arquivos que o git não leva (ignorados) e a pessoa escolheu mandar: a lista, a cópia no pacote e a chegada na pasta de lá.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hangar_session_open_policy::OpenError;
use serde::{Deserialize, Serialize};

use crate::archive;

/// Pasta dos arquivos fora do git no pacote; dentro dela, o caminho de cada um na worktree.
pub const PACKAGE_FILES: &str = "files";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtraFile {
    /// Relativo à worktree, com `/`.
    pub path: String,
    pub bytes: u64,
    /// Permissões do Unix: o `.env` fechado chega fechado, e o executável, executável.
    #[serde(default)]
    pub mode: Option<u32>,
    /// Atalho: para onde aponta, sem arquivo no pacote.
    #[serde(default)]
    pub link: Option<String>,
}

impl ExtraFile {
    pub fn packed(&self) -> String { format!("{PACKAGE_FILES}/{}", self.path) }
}

fn listed(dir: &Path, args: &[&str]) -> Vec<String> {
    hangar_workspace::process::run(dir, args, Duration::from_secs(30))
        .map(|out| out.stdout.split('\0').filter(|path| !path.is_empty()).map(str::to_owned).collect()).unwrap_or_default()
}

/// O que o git ignora em `dir`, com a pasta inteira ignorada como um item só (`node_modules/`).
pub fn ignored(dir: &Path) -> Vec<String> { listed(dir, &["ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "-z"]) }

pub(crate) fn sorted(items: &[String]) -> Vec<String> {
    let mut items = items.to_vec();
    items.sort();
    items
}

/// Qual de `items` (em ordem) leva `file`. Eles não se contêm: é o próprio arquivo ou a última pasta antes dele.
pub(crate) fn holder(items: &[String], file: &str) -> Option<usize> {
    let at = items.partition_point(|item| item.as_str() <= file).checked_sub(1)?;
    (items[at] == file || items[at].ends_with('/') && file.starts_with(&items[at])).then_some(at)
}

/// Os arquivos novos, sem commit, que o git levaria, com o tamanho, e quantos são: a pasta inteira nova é um item só. Os maiores primeiro.
pub fn fresh(dir: &Path) -> (Vec<(String, u64)>, usize) {
    let items = sorted(&listed(dir, &["ls-files", "--others", "--exclude-standard", "--directory", "--no-empty-directory", "-z"]));
    let files = listed(dir, &["ls-files", "--others", "--exclude-standard", "-z"]);
    let mut sizes = vec![0u64; items.len()];
    for file in &files {
        if let Some(at) = holder(&items, file) { sizes[at] += fs::symlink_metadata(dir.join(file)).map_or(0, |meta| meta.len()); }
    }
    let mut items: Vec<(String, u64)> = items.into_iter().zip(sizes).collect();
    items.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    (items, files.len())
}

/// O que um item escolhido levava: a impressão dos arquivos dele e o peso.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item { pub print: String, pub bytes: u64 }

pub type Items = BTreeMap<String, Item>;

/// Cada um de `chosen` com o que `collect` achou nele. A impressão muda com o nome, o tamanho ou a hora de qualquer arquivo.
pub fn items(chosen: &[String], found: &[(ExtraFile, PathBuf)]) -> Items {
    let chosen = sorted(chosen);
    let mut files: Vec<_> = found.iter().collect();
    files.sort_by(|a, b| a.0.path.cmp(&b.0.path));
    let mut prints: Vec<(crate::archive::Sha256, u64)> = chosen.iter().map(|_| (crate::archive::Sha256::new(), 0)).collect();
    for (file, here) in files {
        let Some((print, bytes)) = holder(&chosen, &file.path).and_then(|at| prints.get_mut(at)) else { continue };
        let at = fs::symlink_metadata(here).and_then(|meta| meta.modified()).ok()
            .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |at| at.as_nanos());
        print.update(format!("{}\0{}\0{at}\0{:?}\0{}\0", file.path, file.bytes, file.mode, file.link.as_deref().unwrap_or_default()).as_bytes());
        *bytes += file.bytes;
    }
    chosen.into_iter().zip(prints).map(|(item, (print, bytes))| (item, Item { print: print.hex(), bytes })).collect()
}

/// Tira de `found` os arquivos dos itens de `there`.
pub fn without(found: Vec<(ExtraFile, PathBuf)>, there: &BTreeSet<String>) -> Vec<(ExtraFile, PathBuf)> {
    let there: Vec<String> = there.iter().cloned().collect();
    found.into_iter().filter(|(file, _)| holder(&there, &file.path).is_none()).collect()
}

/// Caminho comum dentro da pasta: o que a pessoa desmarcou nunca aponta para fora dela.
pub fn inside(path: &str) -> bool { !path.is_empty() && Path::new(path).components().all(|part| matches!(part, std::path::Component::Normal(_))) }

#[cfg(unix)]
fn mode_of(meta: &fs::Metadata) -> Option<u32> { Some(std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o777) }
#[cfg(not(unix))]
fn mode_of(_: &fs::Metadata) -> Option<u32> { None }

fn unread(path: &str) -> impl FnOnce(io::Error) -> OpenError + '_ {
    move |error| OpenError::new(409, "machine_move_file_unreadable", format!("{path} não foi lido: {error}"))
}

/// Os arquivos de `chosen` (itens do `ignored`), com o caminho deles aqui. O que sumiu desde a escolha não vai, e o que não
/// abre recusa já aqui, antes de a sessão parar.
pub fn collect(dir: &Path, chosen: &[String]) -> Result<Vec<(ExtraFile, PathBuf)>, OpenError> {
    let mut found = Vec::new();
    let mut stack: Vec<String> = chosen.iter().map(|path| path.trim_end_matches('/').to_owned()).collect();
    while let Some(path) = stack.pop() {
        // Nome que o outro sistema leria como pasta, unidade ou volta não cabe no pacote.
        let rel = archive::relative(&path).filter(|rel| !rel.as_os_str().is_empty())
            .ok_or_else(|| OpenError::new(409, "machine_move_file_name", format!("{path} tem um nome que a outra máquina não aceita")))?;
        let here = dir.join(rel);
        let meta = match fs::symlink_metadata(&here) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            meta => meta.map_err(unread(&path))?,
        };
        let kind = meta.file_type();
        if kind.is_dir() {
            for entry in fs::read_dir(&here).map_err(unread(&path))? {
                let name = entry.map_err(unread(&path))?.file_name().into_string()
                    .map_err(|_| OpenError::new(409, "machine_move_file_name", format!("{path} tem um arquivo com nome ilegível")))?;
                stack.push(format!("{path}/{name}"));
            }
        } else if kind.is_symlink() {
            let link = fs::read_link(&here).map_err(unread(&path))?.to_string_lossy().into_owned();
            found.push((ExtraFile { path, bytes: 0, mode: None, link: Some(link) }, here));
        } else if kind.is_file() {
            match fs::File::open(&here) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                opened => opened.map_err(unread(&path))?,
            };
            found.push((ExtraFile { path, bytes: meta.len(), mode: mode_of(&meta), link: None }, here));
        }
    }
    found.sort_by(|a, b| a.0.path.cmp(&b.0.path));
    Ok(found)
}

/// O que os arquivos ocupam no pacote antes de compactar.
pub fn weight(files: &[(ExtraFile, PathBuf)]) -> u64 { crate::intake::pieces_bytes(files.iter().map(|(file, _)| file.bytes)) }

/// O manifesto só aponta caminhos comuns, e o pacote traz cada um deles.
pub fn arrived(unpacked: &Path, files: &[ExtraFile]) -> Result<(), OpenError> {
    for file in files {
        let ok = archive::relative(&file.path).is_some_and(|rel| !rel.as_os_str().is_empty())
            && (file.link.is_some() || unpacked.join(file.packed()).is_file());
        if !ok { return Err(OpenError::new(422, "machine_move_files_corrupt", format!("{} não confere com o manifesto", file.path))); }
    }
    Ok(())
}

/// Põe os arquivos na worktree `dest`, sem trocar o que já existe nela, e devolve os atalhos que este sistema não criou.
/// Os atalhos vêm por último, e nenhum caminho passa por um: nada é escrito fora de `dest`.
pub fn place(unpacked: &Path, dest: &Path, files: &[ExtraFile]) -> io::Result<Vec<String>> {
    let mut left = Vec::new();
    for file in files.iter().filter(|file| file.link.is_none()).chain(files.iter().filter(|file| file.link.is_some())) {
        let Some(rel) = archive::relative(&file.path) else { continue };
        let target = dest.join(&rel);
        if fs::symlink_metadata(&target).is_ok() { continue; }
        let mut folder = dest.to_owned();
        for part in rel.parent().into_iter().flat_map(Path::components) {
            folder.push(part);
            if fs::symlink_metadata(&folder).is_ok_and(|meta| meta.file_type().is_symlink()) {
                return Err(io::Error::other(format!("{} passa por um atalho", file.path)));
            }
        }
        fs::create_dir_all(&folder)?;
        match &file.link {
            Some(link) => if !symlink(link, &target)? { left.push(file.path.clone()); },
            None => {
                let from = unpacked.join(file.packed());
                // Antes de sair da pasta fechada do pacote: a cópia leva a permissão junto.
                set_mode(&from, file.mode)?;
                // A worktree pode morar em outro disco.
                if fs::rename(&from, &target).is_err() { fs::copy(&from, &target)?; }
            }
        }
    }
    Ok(left)
}

#[cfg(unix)]
fn symlink(link: &str, target: &Path) -> io::Result<bool> { std::os::unix::fs::symlink(link, target).map(|()| true) }
#[cfg(not(unix))]
fn symlink(_: &str, _: &Path) -> io::Result<bool> { Ok(false) }

#[cfg(unix)]
fn set_mode(path: &Path, mode: Option<u32>) -> io::Result<()> {
    match mode { Some(mode) => fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(mode & 0o777)), None => Ok(()) }
}
#[cfg(not(unix))]
fn set_mode(_: &Path, _: Option<u32>) -> io::Result<()> { Ok(()) }
