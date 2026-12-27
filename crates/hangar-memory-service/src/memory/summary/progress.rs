//! Onde a leitura de cada transcript parou, para a volta seguinte não reler o que já leu.
use super::{Error, Path, pending::proof};
use hangar_core::fs::atomic_write;
use hangar_memory::summary::Kept;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io::ErrorKind,
    path::PathBuf,
    sync::{LazyLock, Mutex, MutexGuard, PoisonError},
};

/// Começo de uma linha do transcript, com a prova de que o que vem antes dela não mudou. No disco fica só a do
/// último evento já resumido: o que foi lido depois dele e não chegou a um resumo é lido de novo ao reiniciar.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct Position {
    file: String,
    pub at: u64,
    proof: String,
}

fn file_id(file: &Path) -> String {
    hangar_core::ids::sha256_hex(file.to_string_lossy().as_bytes())
}

fn location(dir: &Path, key: &str) -> Result<PathBuf, Error> {
    let folder = dir.join("memory/positions");
    let path = folder.join(key);
    if folder.is_symlink() || path.is_symlink() {
        return Err(Error::Unavailable);
    }
    Ok(path)
}

impl Position {
    pub fn new(file: &Path, at: u64) -> std::io::Result<Self> {
        Ok(Self { file: file_id(file), at, proof: proof(file, at)? })
    }

    /// O transcript só cresceu desde então. Outro arquivo, cortado ou regravado antes do ponto não vale.
    pub fn holds(&self, file: &Path) -> bool {
        self.file == file_id(file) && proof(file, self.at).is_ok_and(|now| now == self.proof)
    }

    /// Posição ausente ou ilegível vale como nenhuma: a leitura recomeça do início do arquivo.
    pub fn read(dir: &Path, key: &str) -> Option<Self> {
        serde_json::from_slice(&std::fs::read(location(dir, key).ok()?).ok()?).ok()
    }

    pub fn save(&self, dir: &Path, key: &str) -> Result<(), Error> {
        if Self::read(dir, key).as_ref() == Some(self) {
            return Ok(());
        }
        let path = location(dir, key)?;
        std::fs::create_dir_all(dir.join("memory/positions"))?;
        atomic_write(&path, &serde_json::to_vec(self).map_err(|_| Error::Invalid)?)?;
        Ok(())
    }

    pub fn remove(dir: &Path, key: &str) -> Result<(), Error> {
        match std::fs::remove_file(location(dir, key)?) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }
}

/// Um evento que entrou no lote: a linha dele, quantos havia antes e de onde relê-lo.
#[derive(Clone, Copy)]
pub(super) struct Mark {
    pub at: u64,
    pub before: usize,
    pub anchor: u64,
}

/// O que a última leitura deixou pronto até `position`, que fica uma janela do `--resume` antes do fim dela.
#[derive(Clone)]
pub(super) struct Progress {
    pub key: String,
    /// A posição já resumida que a leitura procurava.
    pub cursor: Option<String>,
    pub since: f64,
    pub resumed: u64,
    pub position: Position,
    /// O cursor ficou antes de `position`: o lote continua de `kept`, sem procurá-lo de novo.
    pub passed: bool,
    /// O cursor não está no arquivo até `position`.
    pub missing: bool,
    pub kept: Kept,
    pub marks: Vec<Mark>,
    pub boundary: bool,
    pub internal: bool,
    /// O cursor que o lote deixa quando é gravado e de onde relê-lo.
    pub next: Option<(String, u64)>,
}

/// Cada entrada leva até 16 KB de texto da conversa.
// ponytail: ao encher, esvazia tudo; passando de 256 conversas ativas, despejar uma por vez.
const LIMIT: usize = 256;
static PROGRESS: LazyLock<Mutex<HashMap<PathBuf, Progress>>> = LazyLock::new(Mutex::default);

fn all() -> MutexGuard<'static, HashMap<PathBuf, Progress>> {
    PROGRESS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// O andamento desta sessão no arquivo, se ele só cresceu.
pub(super) fn of(file: &Path, key: &str) -> Option<Progress> {
    let known = all().get(file).filter(|known| known.key == key).cloned()?;
    known.position.holds(file).then_some(known)
}

pub(super) fn set(file: PathBuf, progress: Progress) {
    let mut all = all();
    if all.len() >= LIMIT && !all.contains_key(&file) {
        all.clear();
    }
    all.insert(file, progress);
}

pub(super) fn forget(file: &Path) {
    all().remove(file);
}

/// Com a captura desligada, o texto guardado sai da memória.
pub(super) fn clear() {
    all().clear();
}
