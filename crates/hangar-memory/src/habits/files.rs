//! Os arquivos de `memory/habits/`: a escolha do dono, os hábitos de cada projeto, as observações à espera, até onde
//! cada conversa foi lida e o gasto do mês. Arquivo ilegível é erro, nunca vazio: gravar por cima apagaria o aprendido.
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use hangar_core::fs::{atomic_write, lock_file, read_replaced};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::digest::Line;
use super::Book;
use crate::{Error, fingerprint};

pub const DEFAULT_MODEL: &str = "~deepseek/deepseek-flash-latest";
pub const DEFAULT_CAP_USD: f64 = 5.;
/// Lugar dos hábitos que valem em todos os projetos.
pub const GLOBAL: &str = "global";
/// Com o teto do mês atingido a fila para de esvaziar; as mais velhas saem.
const QUEUE_BYTES: u64 = 4 * 1024 * 1024;
const CURSORS_MAX: usize = 2_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Engine {
    #[serde(rename = "openrouter")]
    OpenRouter { model: String },
    /// O Haiku de uma conta Claude desta máquina.
    Claude,
    /// Quem já anota a Memória.
    Writer,
}

impl Default for Engine {
    fn default() -> Self { Self::OpenRouter { model: DEFAULT_MODEL.into() } }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    pub enabled: bool,
    #[serde(default)]
    pub engine: Engine,
    /// `None` = sem limite.
    pub month_cap_usd: Option<f64>,
    /// Quando ligou, em segundos Unix: a conversa anterior não é lida.
    #[serde(default)]
    pub since: i64,
}

impl Default for Choice {
    fn default() -> Self {
        Self { enabled: false, engine: Engine::default(), month_cap_usd: Some(DEFAULT_CAP_USD), since: 0 }
    }
}

/// Até onde uma conversa foi lida. A hora decide o que é novo; `offset` só poupa reler o arquivo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Cursor {
    pub path: String,
    pub offset: u64,
    pub ts: f64,
    /// Eventos já lidos com a mesma hora de `ts`.
    pub ids: Vec<String>,
    /// Na sessão filha, a conversa que a abriu: fica a mesma quando o pai fecha ou limpa a dele.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    /// Já foi compartilhada: a conversa não diz quem escreveu cada mensagem, então não se aprende mais com ela.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shared: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Ledger {
    /// `AAAA-MM` do gasto abaixo.
    pub month: String,
    pub usd: f64,
    /// Última análise de cada projeto.
    #[serde(default)]
    pub analyzed: BTreeMap<String, i64>,
    /// Motivo da última falha; `None` depois de uma análise boa.
    #[serde(default)]
    pub problem: Option<String>,
}

impl Ledger {
    pub fn spent(&self, month: &str) -> f64 { if self.month == month { self.usd } else { 0. } }

    pub fn charge(&mut self, month: &str, usd: f64) {
        self.usd = self.spent(month) + usd.max(0.);
        self.month = month.to_owned();
    }
}

pub fn home(memory_root: &Path) -> PathBuf { memory_root.join("habits") }

fn load<T: DeserializeOwned + Default>(path: &Path) -> Result<T, Error> {
    match read_replaced(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| Error::Unavailable),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e.into()),
    }
}

fn store<T: Serialize>(path: &Path, value: &T) -> Result<(), Error> {
    if let Some(dir) = path.parent() { std::fs::create_dir_all(dir)?; }
    atomic_write(path, &serde_json::to_vec_pretty(value).map_err(|_| Error::Invalid)?)?;
    Ok(())
}

fn place_file(memory_root: &Path, folder: &str, place: &str, ext: &str) -> Result<PathBuf, Error> {
    if place != GLOBAL && !crate::forget::valid(place) { return Err(Error::Invalid); }
    Ok(home(memory_root).join(folder).join(format!("{place}.{ext}")))
}

pub fn choice(memory_root: &Path) -> Result<Choice, Error> { load(&home(memory_root).join("choice.json")) }

pub fn set_choice(memory_root: &Path, value: &Choice) -> Result<(), Error> { store(&home(memory_root).join("choice.json"), value) }

pub fn ledger(memory_root: &Path) -> Result<Ledger, Error> { load(&home(memory_root).join("ledger.json")) }

pub fn set_ledger(memory_root: &Path, value: &Ledger) -> Result<(), Error> { store(&home(memory_root).join("ledger.json"), value) }

pub fn book(memory_root: &Path, place: &str) -> Result<Book, Error> {
    let mut book: Book = load(&place_file(memory_root, "books", place, "json")?)?;
    book.habits.retain(|h| h.dismissed || h.from_owner());
    Ok(book)
}

pub fn set_book(memory_root: &Path, place: &str, value: &Book) -> Result<(), Error> {
    store(&place_file(memory_root, "books", place, "json")?, value)
}

/// Toda leitura seguida de gravação passa por aqui: a tela, a abertura e a análise mexem nos mesmos arquivos.
pub fn locked<T>(memory_root: &Path, action: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    let dir = home(memory_root);
    std::fs::create_dir_all(&dir)?;
    let _guard = lock_file(&dir.join("habits.lock"))?;
    action()
}

/// Os lugares com arquivo em `folder`.
fn places(memory_root: &Path, folder: &str, ext: &str) -> Result<Vec<String>, Error> {
    let entries = match std::fs::read_dir(home(memory_root).join(folder)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut found = Vec::new();
    for entry in entries {
        let name = entry?.file_name();
        if let Some(place) = name.to_str().and_then(|n| n.strip_suffix(ext)).and_then(|n| n.strip_suffix('.'))
            && (place == GLOBAL || crate::forget::valid(place)) { found.push(place.to_owned()); }
    }
    found.sort();
    Ok(found)
}

pub fn books(memory_root: &Path) -> Result<Vec<String>, Error> { places(memory_root, "books", "json") }

pub fn queues(memory_root: &Path) -> Result<Vec<String>, Error> { places(memory_root, "queue", "jsonl") }

pub fn queue(memory_root: &Path, project: &str) -> Result<Vec<Line>, Error> {
    let bytes = match read_replaced(&place_file(memory_root, "queue", project, "jsonl")?) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    // Queda no meio da gravação deixa a última linha partida: só ela se perde.
    Ok(bytes.split(|b| *b == b'\n').filter_map(|line| serde_json::from_slice(line).ok()).collect())
}

fn encode(lines: &[Line]) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    for line in lines {
        serde_json::to_writer(&mut bytes, line).map_err(|_| Error::Invalid)?;
        bytes.push(b'\n');
    }
    Ok(bytes)
}

fn set_queue(memory_root: &Path, project: &str, lines: &[Line]) -> Result<(), Error> {
    let path = place_file(memory_root, "queue", project, "jsonl")?;
    if lines.is_empty() { return crate::settings::remove_if_present(&path); }
    atomic_write(&path, &encode(lines)?)?;
    Ok(())
}

pub fn append(memory_root: &Path, project: &str, lines: &[Line]) -> Result<(), Error> {
    if lines.is_empty() { return Ok(()); }
    let path = place_file(memory_root, "queue", project, "jsonl")?;
    if let Some(dir) = path.parent() { std::fs::create_dir_all(dir)?; }
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(&path)?;
    file.write_all(&encode(lines)?)?;
    if file.metadata()?.len() <= QUEUE_BYTES { return Ok(()); }
    let all = queue(memory_root, project)?;
    // Corta pela metade: cortar só o excesso regravaria a fila inteira a cada nova leitura.
    set_queue(memory_root, project, &all[all.len() / 2..])?;
    Ok(())
}

/// Tira do começo da fila o lote já analisado. A fila que mudou de começo (cortada pelo teto) fica como está.
pub fn consume(memory_root: &Path, project: &str, batch: &[Line]) -> Result<(), Error> {
    let all = queue(memory_root, project)?;
    match all.strip_prefix(batch) {
        Some(rest) => set_queue(memory_root, project, rest),
        None => Ok(()),
    }
}

fn cursor_path(memory_root: &Path, key: &str) -> PathBuf {
    home(memory_root).join("cursors").join(format!("{}.json", fingerprint(key.as_bytes())))
}

pub fn cursor(memory_root: &Path, key: &str) -> Result<Cursor, Error> { load(&cursor_path(memory_root, key)) }

pub fn set_cursor(memory_root: &Path, key: &str, value: &Cursor) -> Result<(), Error> { store(&cursor_path(memory_root, key), value) }

/// Conversa que não existe mais não guarda posição para sempre.
pub fn prune_cursors(memory_root: &Path) -> Result<(), Error> {
    let entries = match std::fs::read_dir(home(memory_root).join("cursors")) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry?;
        files.push((entry.metadata()?.modified()?, entry.path()));
    }
    if files.len() <= CURSORS_MAX { return Ok(()); }
    files.sort();
    for (_, path) in &files[..files.len() - CURSORS_MAX] { crate::settings::remove_if_present(path)?; }
    Ok(())
}

/// O dono desligou: o que esperava análise não fica guardado.
pub fn drop_pending(memory_root: &Path) -> Result<(), Error> {
    for project in queues(memory_root)? { set_queue(memory_root, &project, &[])?; }
    Ok(())
}

/// Projeto esquecido: some o que foi aprendido e observado nele.
pub fn forget(memory_root: &Path, project: &str) -> Result<(), Error> {
    if !home(memory_root).try_exists()? { return Ok(()); }
    locked(memory_root, || {
        crate::settings::remove_if_present(&place_file(memory_root, "books", project, "json")?)?;
        set_queue(memory_root, project, &[])?;
        let mut global = book(memory_root, GLOBAL)?;
        let before = global.habits.len();
        global.habits.retain(|h| h.origin.as_deref() != Some(project));
        if global.habits.len() != before { set_book(memory_root, GLOBAL, &global)?; }
        // Ilegível, não guarda nada do projeto que dê para tirar.
        if let Ok(mut state) = ledger(memory_root) && state.analyzed.remove(project).is_some() { set_ledger(memory_root, &state)?; }
        Ok(())
    })
}
